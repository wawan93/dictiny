//! Looks after the input method, the small program that types for the app; it is in `bin/dictiny-input-method.rs`.
//!
//! macOS looks for input methods only in ~/Library/Input Methods, so the app carries a copy and puts it there. The input
//! method runs while it is selected, which is while the app runs.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use std::{fs, thread};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSURL};

use crate::engine::resources;
use crate::link;

/// Versions up to 0.1.0 were an input method as a whole and had this identifier. macOS keeps the permission by it.
pub const IDENTIFIER: &str = "com.wawan93.inputmethod.dictiny";

/// Its signature covers the whole bundle, so bundles with the same executable are the same.
const EXECUTABLE: &str = "Contents/MacOS/dictiny-input-method";

/// How long the input method may take to type.
const PATIENCE: Duration = Duration::from_secs(2);

/// Half of this is enough, none is not.
const RESELECTING: Duration = Duration::from_millis(600);

/// Types `text` at the cursor. False if no text field has the focus.
pub fn insert(text: &str) -> io::Result<bool> {
    let mut stream = UnixStream::connect(link::socket())?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.write_all(text.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    let mut answer = [link::NOT_TYPED];
    stream.read_exact(&mut answer)?;
    Ok(answer[0] == link::TYPED)
}

fn is_running() -> bool {
    UnixStream::connect(link::socket()).is_ok()
}

// Installation

/// Puts the input method where macOS looks for it, if it isn't there or is of another version.
pub fn install() -> io::Result<()> {
    let ours = resources().join("InputMethod");
    let folder = link::home().join("Library/Input Methods");
    // The same place as version 0.1.0, which this replaces.
    let installed = folder.join("Dictiny.app");
    let executable = fs::read(ours.join(EXECUTABLE))?;
    if fs::read(installed.join(EXECUTABLE)).is_ok_and(|installed| installed == executable) {
        return Ok(());
    }

    let new = folder.join(".Dictiny.new");
    remove(&new)?;
    copy(&ours, &new)?;
    deselect(); // or macOS would start it again before the new one is in place
    remove(&installed)?;
    fs::rename(&new, &installed)?;
    stop_and_wait();
    unsafe { TISRegisterInputSource(&NSURL::fileURLWithPath(&NSString::from_str(&installed.to_string_lossy()))) };
    if !is_enabled() {
        refresh_system_settings();
    }
    Ok(())
}

fn remove(bundle: &Path) -> io::Result<()> {
    match fs::remove_dir_all(bundle) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Leaves extended attributes behind: a downloaded app has a quarantine, which the user has already lifted.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            copy(&from, &to)?;
        } else {
            fs::write(&to, fs::read(&from)?)?;
            fs::set_permissions(&to, entry.metadata()?.permissions())?;
        }
    }
    Ok(())
}

/// Asks the input method to quit. Returns its processes.
pub fn stop() -> Vec<libc::pid_t> {
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(IDENTIFIER));
    let processes: Vec<_> = running.to_vec().iter().map(|app| app.processIdentifier()).filter(|pid| *pid > 0).collect();
    for pid in &processes {
        unsafe { libc::kill(*pid, libc::SIGTERM) };
    }
    processes
}

/// Version 0.1.0 has to give 🎤 back before the app takes it.
fn stop_and_wait() {
    for pid in stop() {
        if !wait(|| unsafe { libc::kill(pid, 0) } != 0) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

/// System Settings ask the user to allow a new input method, but may have an outdated list without it. Then they open
/// the Keyboard page and ask nothing. Without the file macOS builds the list anew.
fn refresh_system_settings() {
    let run = |program: &str, arguments: &[&str]| Command::new(program).args(arguments).output().is_ok_and(|o| o.status.success());
    let user = unsafe { libc::getuid() }.to_string();
    run("/usr/bin/pkill", &["-x", "-U", &user, "System Settings"]);
    wait(|| !run("/usr/bin/pgrep", &["-qf", "-U", &user, "KeyboardSettings.appex/"]));
    let list = caches().join("com.apple.Keyboard-Settings.extension/com.apple.IntlDataCache.le");
    let _ = fs::remove_file(&list);
    let _ = fs::remove_file(list.with_extension("le.kbdx"));
}

fn caches() -> PathBuf {
    let mut path = [0u8; libc::PATH_MAX as usize];
    let size = unsafe { libc::confstr(libc::_CS_DARWIN_USER_CACHE_DIR, path.as_mut_ptr().cast(), path.len()) };
    PathBuf::from(OsStr::from_bytes(&path[..size.saturating_sub(1).min(path.len())]))
}

/// False if it hasn't happened in five seconds.
fn wait(happened: impl Fn() -> bool) -> bool {
    (0..50).any(|_| happened() || {
        thread::sleep(Duration::from_millis(100));
        false
    })
}

// Being switched on in the system

/// Asks macOS to enable the input method; it may ask the user.
pub fn enable() -> bool {
    source().is_some_and(|source| unsafe { TISEnableInputSource(&source) } == 0)
}

fn is_enabled() -> bool {
    source().is_some_and(|source| unsafe {
        TISGetInputSourceProperty(&source, kTISPropertyInputSourceIsEnabled).as_ref().is_some_and(NSNumber::as_bool)
    })
}

/// Starts the input method. False until it is enabled.
pub fn select() -> bool {
    if !is_enabled() {
        return false;
    }
    if !is_running() {
        // If it has crashed, macOS doesn't start it until it is selected anew, and doesn't notice that without a pause.
        deselect();
        thread::sleep(RESELECTING);
    }
    source().is_some_and(|source| unsafe { TISSelectInputSource(&source) } == 0)
}

/// The argument that makes the app only call `select` and quit.
pub const SELECT_ARGUMENT: &str = "--select-input-method";

/// `select` in a new process: a running one doesn't notice that its input method has been enabled.
pub fn select_in_new_process() -> bool {
    let app = std::env::current_exe().and_then(|app| Command::new(app).arg(SELECT_ARGUMENT).status());
    app.is_ok_and(|status| status.success())
}

/// Lets the input method quit: macOS starts a selected one again.
pub fn deselect() {
    if let Some(source) = source() {
        unsafe { TISDeselectInputSource(&source) };
    }
}

fn source() -> Option<Retained<AnyObject>> {
    let id = NSString::from_str(IDENTIFIER);
    unsafe {
        let properties = NSDictionary::from_slices(&[kTISPropertyBundleID], &[&*id]);
        Retained::from_raw(TISCreateInputSourceList(&properties, 1))?.firstObject()
    }
}

// CoreFoundation types here are the same objects as their Foundation counterparts.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyBundleID: &'static NSString;
    static kTISPropertyInputSourceIsEnabled: &'static NSString;
    fn TISRegisterInputSource(location: &NSURL) -> i32;
    fn TISCreateInputSourceList(properties: &NSDictionary<NSString, NSString>, include_all: u8) -> *mut NSArray<AnyObject>;
    fn TISGetInputSourceProperty(source: &AnyObject, key: &NSString) -> *const NSNumber;
    fn TISEnableInputSource(source: &AnyObject) -> i32;
    fn TISSelectInputSource(source: &AnyObject) -> i32;
    fn TISDeselectInputSource(source: &AnyObject) -> i32;
}
