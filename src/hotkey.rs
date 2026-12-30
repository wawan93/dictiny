//! The global hotkey. Registering one needs no permission, and the app sees no other keys.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

/// Where `keyboard` moves the 🎤 key.
const F20: u32 = 90;
const SPACE: u32 = 49;
const ESCAPE: u32 = 53;

const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    /// 🎤 on F5 of Apple keyboards.
    Dictation,
    OptionSpace,
    ControlOptionSpace,
}

impl Hotkey {
    pub const ALL: [Hotkey; 3] = [Hotkey::Dictation, Hotkey::OptionSpace, Hotkey::ControlOptionSpace];

    pub fn title(self) -> &'static str {
        match self {
            Hotkey::Dictation => "🎤 (F5)",
            Hotkey::OptionSpace => "⌥ Пробел",
            Hotkey::ControlOptionSpace => "⌃⌥ Пробел",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Hotkey::Dictation => "dictation",
            Hotkey::OptionSpace => "option-space",
            Hotkey::ControlOptionSpace => "control-option-space",
        }
    }

    pub fn from_code(code: &str) -> Option<Hotkey> {
        Hotkey::ALL.into_iter().find(|h| h.code() == code)
    }

    fn key(self) -> (u32, u32) {
        match self {
            Hotkey::Dictation => (F20, 0),
            Hotkey::OptionSpace => (SPACE, OPTION),
            Hotkey::ControlOptionSpace => (SPACE, CONTROL | OPTION),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Down,
    Up,
    Escape,
}

/// A key taken from all the other apps for as long as this value lives.
pub struct Registration(*mut c_void);

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe { UnregisterEventHotKey(self.0) };
    }
}

const HOTKEY_ID: u32 = 1;
const ESCAPE_ID: u32 = 2;

pub fn register(hotkey: Hotkey) -> Option<Registration> {
    let (code, modifiers) = hotkey.key();
    register_key(code, modifiers, HOTKEY_ID)
}

pub fn register_escape() -> Option<Registration> {
    register_key(ESCAPE, 0, ESCAPE_ID)
}

fn register_key(code: u32, modifiers: u32, id: u32) -> Option<Registration> {
    let mut hotkey = null_mut();
    let id = HotKeyId { signature: four_chars(b"tgwi"), id };
    let status = unsafe { RegisterEventHotKey(code, modifiers, id, GetApplicationEventTarget(), 0, &mut hotkey) };
    (status == 0).then_some(Registration(hotkey))
}

thread_local! {
    static HANDLER: Cell<Option<fn(Key)>> = const { Cell::new(None) };
}

/// Calls `handler` for the registered keys. Main thread only, as everything here.
pub fn listen(handler: fn(Key)) {
    HANDLER.set(Some(handler));
    let kinds = [PRESSED, RELEASED].map(|kind| EventKind { class: four_chars(b"keyb"), kind });
    unsafe { InstallEventHandler(GetApplicationEventTarget(), on_event, kinds.len(), kinds.as_ptr(), null_mut(), null_mut()) };
}

extern "C" fn on_event(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = HotKeyId { signature: 0, id: 0 };
    let kind = unsafe {
        let (name, class) = (four_chars(b"----"), four_chars(b"hkid"));
        GetEventParameter(event, name, class, null_mut(), size_of::<HotKeyId>(), null_mut(), (&raw mut id).cast());
        GetEventKind(event)
    };
    let key = match (id.id, kind) {
        (HOTKEY_ID, PRESSED) => Key::Down,
        (HOTKEY_ID, RELEASED) => Key::Up,
        (ESCAPE_ID, PRESSED) => Key::Escape,
        _ => return 0,
    };
    if let Some(handler) = HANDLER.get() {
        handler(key);
    }
    0
}

// Carbon's hotkeys have no modern replacement and no bindings.

const PRESSED: u32 = 5;
const RELEASED: u32 = 6;

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}

const fn four_chars(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void, handler: Handler, count: usize, kinds: *const EventKind, user: *mut c_void, installed: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(code: u32, modifiers: u32, id: HotKeyId, target: *mut c_void, options: u32, hotkey: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(hotkey: *mut c_void) -> i32;
    fn GetEventKind(event: *mut c_void) -> u32;
    fn GetEventParameter(
        event: *mut c_void, name: u32, class: u32, actual_class: *mut u32, size: usize, actual_size: *mut usize, data: *mut c_void,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_codes_round_trip() {
        for hotkey in Hotkey::ALL {
            assert_eq!(Hotkey::from_code(hotkey.code()), Some(hotkey));
        }
        assert_eq!(Hotkey::from_code("f5"), None);
    }
}
