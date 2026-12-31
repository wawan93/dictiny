//! Puts text where the cursor is, the way Apple's own dictation does it.
//!
//! macOS calls this kind of input method a palette: like the emoji panel, it works next to the keyboard layout rather
//! than instead of it. It may type into the focused text field and nothing more, so it needs no control over the Mac.
//!
//! It is a separate program, because macOS decides when an input method runs. The app installs it, switches it on and
//! off, and tells it what to type; see `input_method.rs`.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::AssertUnwindSafe;
use std::time::Duration;
use std::{fs, thread};

use dispatch2::DispatchQueue;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType, MainThreadMarker, Message, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{NSBundle, NSNotFound, NSRange, NSString, ns_string};
use objc2_input_method_kit::{IMKInputController, IMKServer};

#[path = "../link.rs"]
mod link;

/// A line break here is Enter, which would run half of a dictated text as a command.
const TERMINALS: [&str; 7] = [
    "com.apple.Terminal",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "net.kovidgoyal.kitty",
    "org.alacritty",
    "com.github.wez.wezterm",
    "dev.warp.Warp-Stable",
];

/// The app sends its text at once, so somebody who doesn't isn't waited for.
const PATIENCE: Duration = Duration::from_secs(1);

thread_local! {
    /// The session with the text field that has the focus.
    static ACTIVE: RefCell<Option<Retained<InputController>>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: the overridden methods call super, and InputController does not implement Drop.
    #[unsafe(super(IMKInputController))]
    #[name = "DictinyInputController"]
    struct InputController;

    impl InputController {
        #[unsafe(method(activateServer:))]
        fn activate(&self, client: Option<&AnyObject>) {
            let _: () = unsafe { msg_send![super(self), activateServer: client] };
            ACTIVE.replace(Some(self.retain()));
        }

        #[unsafe(method(deactivateServer:))]
        fn deactivate(&self, client: Option<&AnyObject>) {
            // The next field may have become active before this one is told to stop.
            let is_active = ACTIVE.with_borrow(|active| active.as_deref().is_some_and(|active| std::ptr::eq(active, self)));
            if is_active {
                ACTIVE.replace(None);
            }
            let _: () = unsafe { msg_send![super(self), deactivateServer: client] };
        }
    }
);

fn main() {
    let mtm = MainThreadMarker::new().expect("not on the main thread");
    let application = NSApplication::sharedApplication(mtm);
    application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let _server = serve_text_fields().expect("not in an app bundle");
    let listener = listen().expect("cannot listen to the app");
    thread::spawn(move || {
        for app in listener.incoming().flatten() {
            if let Err(e) = answer(app) {
                eprintln!("the app has not got an answer: {e}");
            }
        }
    });
    application.run();
}

/// Accepts connections from text fields for as long as the result is kept.
fn serve_text_fields() -> Option<Retained<IMKServer>> {
    let bundle = NSBundle::mainBundle();
    let name = bundle.objectForInfoDictionaryKey(ns_string!("InputMethodConnectionName"))?.downcast::<NSString>().ok()?;
    InputController::class(); // macOS looks the class up by the name in Info.plist
    let server: Allocated<IMKServer> = IMKServer::alloc();
    unsafe { IMKServer::initWithName_bundleIdentifier(server, Some(&name), bundle.bundleIdentifier().as_deref()) }
}

fn listen() -> io::Result<UnixListener> {
    let socket = link::socket();
    if let Some(folder) = socket.parent() {
        fs::create_dir_all(folder)?;
    }
    // The previous process leaves its socket behind.
    match fs::remove_file(&socket) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => UnixListener::bind(&socket),
    }
}

fn answer(mut app: UnixStream) -> io::Result<()> {
    app.set_read_timeout(Some(PATIENCE))?;
    let mut text = String::new();
    app.read_to_string(&mut text)?;
    if text.is_empty() {
        return Ok(()); // the app has only checked that somebody is here
    }
    let mut typed = false;
    DispatchQueue::main().exec_sync(|| typed = insert(&text));
    app.write_all(&[if typed { link::TYPED } else { link::NOT_TYPED }])
}

/// Types `text` at the cursor. False if no text field has the focus.
fn insert(text: &str) -> bool {
    let Some(controller) = ACTIVE.with_borrow(Clone::clone) else { return false };
    // The text field is in another process, which may quit at any moment.
    let typed = objc2::exception::catch(AssertUnwindSafe(|| {
        let client: Option<Retained<AnyObject>> = unsafe { msg_send![&*controller, client] };
        let Some(client) = client else { return false };
        let app: Option<Retained<NSString>> = unsafe { msg_send![&*client, bundleIdentifier] };
        let text = for_app(text, &app.map(|app| app.to_string()).unwrap_or_default());
        let at_the_cursor = NSRange::new(NSNotFound as usize, NSNotFound as usize);
        let _: () = unsafe { msg_send![&*client, insertText: &*NSString::from_str(&text), replacementRange: at_the_cursor] };
        true
    }));
    typed.unwrap_or(false)
}

fn for_app(text: &str, app: &str) -> String {
    if TERMINALS.contains(&app) { text.split_whitespace().collect::<Vec<_>>().join(" ") + " " } else { text.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_get_no_line_breaks() {
        let text = "Первый абзац.\n\nВторой. ";
        assert_eq!(for_app(text, "com.apple.Terminal"), "Первый абзац. Второй. ");
        assert_eq!(for_app(text, "ru.keepcoder.Telegram"), text);
    }
}
