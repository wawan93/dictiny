//! The global hotkey. Registering one needs no permission, and the app sees no other keys.
//!
//! 🌐 (fn) is a modifier and can't be registered. It is watched instead, which needs no permission either: macOS shows
//! changes of modifiers to everybody, unlike the other keys.

use std::cell::Cell;
use std::ffi::c_void;
use std::ops::RangeInclusive;
use std::ptr::{NonNull, null_mut};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};

/// Where `keyboard` moves the 🎤 key.
const F20: u32 = 90;
const SPACE: u32 = 49;
const ESCAPE: u32 = 53;
const GLOBE: u16 = 63;

const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;
const FN: u32 = 1 << 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    /// 🎤 on F5 of Apple keyboards.
    Dictation,
    OptionSpace,
    ControlOptionSpace,
    /// 🌐 (fn), only while it is held: macOS has its own use for a short press.
    HoldGlobe,
}

impl Hotkey {
    pub const ALL: [Hotkey; 4] = [Hotkey::Dictation, Hotkey::OptionSpace, Hotkey::ControlOptionSpace, Hotkey::HoldGlobe];

    pub fn title(self) -> &'static str {
        match self {
            Hotkey::Dictation => "🎤 (F5)",
            Hotkey::OptionSpace => "⌥ Пробел",
            Hotkey::ControlOptionSpace => "⌃⌥ Пробел",
            Hotkey::HoldGlobe => "Удерживать 🌐 (fn)",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Hotkey::Dictation => "dictation",
            Hotkey::OptionSpace => "option-space",
            Hotkey::ControlOptionSpace => "control-option-space",
            Hotkey::HoldGlobe => "hold-globe",
        }
    }

    pub fn from_code(code: &str) -> Option<Hotkey> {
        Hotkey::ALL.into_iter().find(|h| h.code() == code)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Down,
    Up,
    /// Its release has to be checked with `globe_is_down`.
    GlobeDown,
    Escape,
}

/// Keys work for as long as this value lives.
pub enum Registration {
    /// Taken from all the other apps.
    Taken(*mut c_void),
    /// The other apps see it too.
    Watched(Retained<AnyObject>),
}

impl Drop for Registration {
    fn drop(&mut self) {
        match self {
            Registration::Taken(hotkey) => unsafe {
                UnregisterEventHotKey(*hotkey);
            },
            Registration::Watched(monitor) => unsafe { NSEvent::removeMonitor(monitor) },
        }
    }
}

const HOTKEY_ID: u32 = 1;
const ESCAPE_ID: u32 = 2;

pub fn register(hotkey: Hotkey) -> Option<Registration> {
    match hotkey {
        Hotkey::Dictation => register_key(F20, 0, HOTKEY_ID),
        Hotkey::OptionSpace => register_key(SPACE, OPTION, HOTKEY_ID),
        Hotkey::ControlOptionSpace => register_key(SPACE, CONTROL | OPTION, HOTKEY_ID),
        Hotkey::HoldGlobe => watch_globe(),
    }
}

/// Also with 🌐, which is down while it is used to dictate: Esc alone wouldn't work then.
pub fn register_escape() -> Vec<Registration> {
    [0, FN].into_iter().filter_map(|modifiers| register_key(ESCAPE, modifiers, ESCAPE_ID)).collect()
}

fn register_key(code: u32, modifiers: u32, id: u32) -> Option<Registration> {
    let mut hotkey = null_mut();
    let id = HotKeyId { signature: four_chars(b"tgwi"), id };
    let status = unsafe { RegisterEventHotKey(code, modifiers, id, GetApplicationEventTarget(), 0, &mut hotkey) };
    (status == 0).then(|| Registration::Taken(hotkey))
}

fn watch_globe() -> Option<Registration> {
    let changed = RcBlock::new(|event: NonNull<NSEvent>| {
        let event = unsafe { event.as_ref() };
        // The flag alone isn't enough: arrows set it as well.
        if event.keyCode() == GLOBE && event.modifierFlags().contains(NSEventModifierFlags::Function) {
            handle(Key::GlobeDown);
        }
    });
    NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::FlagsChanged, &changed).map(Registration::Watched)
}

/// Some key is down, modifiers aside. macOS also counts key presses, but updates the counter only twice a second.
pub fn another_key_is_down() -> bool {
    (0..128).filter(|code| !MODIFIER_KEYS.contains(code)).any(|code| unsafe { CGEventSourceKeyState(SESSION, code) } != 0)
}

pub fn globe_is_down() -> bool {
    unsafe { CGEventSourceFlagsState(SESSION) & GLOBE_FLAG != 0 }
}

/// ⇧, ⌃, ⌥ or ⌘ is down.
pub fn modifier_is_down() -> bool {
    unsafe { CGEventSourceFlagsState(SESSION) & MODIFIERS != 0 }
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
    handle(key);
    0
}

fn handle(key: Key) {
    if let Some(handler) = HANDLER.get() {
        handler(key);
    }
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

/// kCGEventSourceStateCombinedSessionState
const SESSION: i32 = 0;
/// From the right ⌘ to 🌐.
const MODIFIER_KEYS: RangeInclusive<u16> = 54..=63;
/// kCGEventFlagMask: Shift, Control, Alternate, Command
const MODIFIERS: u64 = 0xF << 17;
/// kCGEventFlagMaskSecondaryFn
const GLOBE_FLAG: u64 = 1 << 23;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceKeyState(state: i32, code: u16) -> u8;
    fn CGEventSourceFlagsState(state: i32) -> u64;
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
