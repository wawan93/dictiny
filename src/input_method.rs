//! Puts text where the cursor is, the way Apple's own dictation does it.
//!
//! macOS calls this kind of input method a palette: like the emoji panel, it works next to the keyboard layout rather
//! than instead of it. It may type into the focused text field and nothing more, so it needs no control over the Mac.
//! macOS starts it by itself after login, but only from ~/Library/Input Methods.

use std::cell::RefCell;
use std::panic::AssertUnwindSafe;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType, Message, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSNotFound, NSNumber, NSRange, NSString, NSURL, ns_string};
use objc2_input_method_kit::{IMKInputController, IMKServer};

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

thread_local! {
    /// The session with the text field that has the focus.
    static ACTIVE: RefCell<Option<Retained<InputController>>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: the overridden methods call super, and InputController does not implement Drop.
    #[unsafe(super(IMKInputController))]
    #[name = "TGWisprInputController"]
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

/// Accepts connections from text fields; keep the result. None outside of an app bundle.
pub fn serve() -> Option<Retained<IMKServer>> {
    let bundle = NSBundle::mainBundle();
    let name = bundle.objectForInfoDictionaryKey(ns_string!("InputMethodConnectionName"))?.downcast::<NSString>().ok()?;
    InputController::class(); // macOS looks the class up by the name in Info.plist
    let server: Allocated<IMKServer> = IMKServer::alloc();
    unsafe { IMKServer::initWithName_bundleIdentifier(server, Some(&name), bundle.bundleIdentifier().as_deref()) }
}

/// Types `text` at the cursor. False if no text field has the focus.
pub fn insert(text: &str) -> bool {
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

// Being switched on in the system

/// Asks macOS to enable this input method; it may ask the user. False if the app is not where input methods live.
pub fn enable() -> bool {
    if source().is_none() {
        unsafe { TISRegisterInputSource(&NSBundle::mainBundle().bundleURL()) };
    }
    source().is_some_and(|source| unsafe { TISEnableInputSource(&source) } == 0)
}

/// Starts receiving text fields. False until the input method is enabled.
pub fn select() -> bool {
    source().is_some_and(|source| unsafe {
        TISGetInputSourceProperty(&source, kTISPropertyInputSourceIsEnabled).as_ref().is_some_and(NSNumber::as_bool)
            && TISSelectInputSource(&source) == 0
    })
}

/// The argument that makes the app only call `select` and quit.
pub const SELECT_ARGUMENT: &str = "--select-input-method";

/// `select` in a new process: a running one doesn't notice that its input method has been enabled.
pub fn select_in_new_process() -> bool {
    let app = std::env::current_exe().and_then(|app| std::process::Command::new(app).arg(SELECT_ARGUMENT).status());
    app.is_ok_and(|status| status.success())
}

/// Stops it, so macOS doesn't start the app again.
pub fn deselect() {
    if let Some(source) = source() {
        unsafe { TISDeselectInputSource(&source) };
    }
}

fn source() -> Option<Retained<AnyObject>> {
    let id = NSBundle::mainBundle().bundleIdentifier()?;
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
