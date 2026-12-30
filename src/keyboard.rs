//! Takes the 🎤 key over from macOS.
//!
//! The system reacts to 🎤 with its own dictation, or an offer to turn it on. So the keyboard is told to send F20
//! instead: a key that Apple keyboards don't have and macOS does nothing with. This is what `hidutil` does. It lasts
//! until the app quits, or the Mac restarts.

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, ns_string};

/// HID usages: page in the upper half, usage in the lower.
const MICROPHONE: i64 = 0x0C_0000_00CF;
const F20: i64 = 0x07_0000_006F;

/// Which key sends what: (source, destination). Everybody's changes are in one list, so ours must keep the others.
type Mapping = Vec<(i64, i64)>;

thread_local! {
    /// What somebody else had made of 🎤 before it was taken.
    static THEIRS: Cell<Option<i64>> = const { Cell::new(None) };
    static CONNECTED: Cell<Option<fn()>> = const { Cell::new(None) };
}

/// Main thread only, as everything here.
pub fn take_microphone_key() {
    change(|mapping| {
        THEIRS.set(replaced(&mapping, THEIRS.get()));
        taken(mapping)
    });
}

pub fn give_microphone_key_back() {
    change(|mapping| given_back(mapping, THEIRS.take()));
}

fn theirs(mapping: &Mapping) -> Option<i64> {
    mapping.iter().find(|(source, destination)| *source == MICROPHONE && *destination != F20).map(|(_, destination)| *destination)
}

/// What to give back later. `before` is only good while our change is still there: without it somebody has set the list
/// anew.
fn replaced(mapping: &Mapping, before: Option<i64>) -> Option<i64> {
    let ours_is_there = mapping.contains(&(MICROPHONE, F20));
    theirs(mapping).or(before.filter(|_| ours_is_there))
}

fn taken(mut mapping: Mapping) -> Mapping {
    mapping.retain(|(source, _)| *source != MICROPHONE);
    mapping.push((MICROPHONE, F20));
    mapping
}

fn given_back(mut mapping: Mapping, theirs: Option<i64>) -> Mapping {
    if let Some(ours) = mapping.iter().position(|pair| *pair == (MICROPHONE, F20)) {
        mapping.remove(ours);
        mapping.extend(theirs.map(|destination| (MICROPHONE, destination)));
    }
    mapping
}

/// Calls `connected` whenever a keyboard, or any other input device, appears: it doesn't have the mapping yet. One
/// device may cause several calls.
pub fn watch(connected: fn()) {
    CONNECTED.set(Some(connected));
    let mut devices = 0;
    unsafe {
        let port = IONotificationPortCreate(0);
        IONotificationPortSetDispatchQueue(port, DispatchQueue::main());
        let matching = IOServiceMatching(c"IOHIDEventService".as_ptr());
        if IOServiceAddMatchingNotification(port, MATCHED.as_ptr(), matching, on_connected, null_mut(), &mut devices) != 0 {
            eprintln!("cannot watch for new keyboards");
            return;
        }
    }
    skip(devices); // those that are already here
}

extern "C" fn on_connected(_: *mut c_void, devices: u32) {
    skip(devices);
    if let Some(connected) = CONNECTED.get() {
        connected();
    }
}

/// macOS reports the next devices only after these have been read.
fn skip(devices: u32) {
    loop {
        let device = unsafe { IOIteratorNext(devices) };
        if device == 0 {
            break;
        }
        unsafe { IOObjectRelease(device) };
    }
}

type Entry = NSDictionary<NSString, NSNumber>;

fn change(edit: impl FnOnce(Mapping) -> Mapping) {
    let (key, source, destination) =
        (ns_string!("UserKeyMapping"), ns_string!("HIDKeyboardModifierMappingSrc"), ns_string!("HIDKeyboardModifierMappingDst"));
    unsafe {
        let Some(client) = Retained::from_raw(IOHIDEventSystemClientCreateSimpleClient(null())) else { return };
        let current = Retained::from_raw(IOHIDEventSystemClientCopyProperty(&client, key));
        let current = current.map(|entries| entries.to_vec()).unwrap_or_default();
        let read = |entry: &Entry| Some((entry.objectForKey(source)?.as_i64(), entry.objectForKey(destination)?.as_i64()));

        let mapping = edit(current.iter().filter_map(|entry| read(entry)).collect());
        let write = |(from, to): &(i64, i64)| {
            Entry::from_retained_objects(&[source, destination], &[NSNumber::new_i64(*from), NSNumber::new_i64(*to)])
        };
        let entries: Vec<Retained<Entry>> = mapping.iter().map(write).collect();
        if IOHIDEventSystemClientSetProperty(&client, key, &NSArray::from_retained_slice(&entries)) == 0 {
            eprintln!("cannot change the keyboard mapping");
        }
    }
}

/// kIOMatchedNotification
const MATCHED: &CStr = c"IOServiceMatched";

// CoreFoundation types here are the same objects as their Foundation counterparts.
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDEventSystemClientCreateSimpleClient(allocator: *const c_void) -> *mut AnyObject;
    fn IOHIDEventSystemClientCopyProperty(client: &AnyObject, key: &NSString) -> *mut NSArray<Entry>;
    fn IOHIDEventSystemClientSetProperty(client: &AnyObject, key: &NSString, value: &NSArray<Entry>) -> u8;

    fn IONotificationPortCreate(main_port: u32) -> *mut c_void;
    fn IONotificationPortSetDispatchQueue(port: *mut c_void, queue: &DispatchQueue);
    fn IOServiceMatching(class: *const c_char) -> *mut c_void;
    /// Consumes `matching`.
    fn IOServiceAddMatchingNotification(
        port: *mut c_void, kind: *const c_char, matching: *mut c_void, callback: extern "C" fn(*mut c_void, u32), context: *mut c_void,
        found: *mut u32,
    ) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS_LOCK_TO_ESCAPE: (i64, i64) = (0x07_0000_0039, 0x07_0000_0029);

    #[test]
    fn other_remapped_keys_are_kept() {
        let mapping = taken(vec![CAPS_LOCK_TO_ESCAPE]);
        assert_eq!(mapping, [CAPS_LOCK_TO_ESCAPE, (MICROPHONE, F20)]);
        assert_eq!(taken(mapping.clone()), mapping);
        assert_eq!(given_back(mapping, None), [CAPS_LOCK_TO_ESCAPE]);
    }

    #[test]
    fn somebody_elses_microphone_key_is_left_alone() {
        let theirs = vec![(MICROPHONE, 0x07_0000_003E)];
        assert_eq!(given_back(theirs.clone(), None), theirs);
    }

    #[test]
    fn a_replaced_mapping_of_the_microphone_key_is_restored() {
        let before = vec![(MICROPHONE, 0x07_0000_003E), CAPS_LOCK_TO_ESCAPE];
        let after = taken(before.clone());
        let theirs = replaced(&before, None);
        assert_eq!(theirs, Some(0x07_0000_003E));
        assert_eq!(replaced(&after, theirs), theirs); // taken again, for a new keyboard
        assert_eq!(given_back(after, theirs), [CAPS_LOCK_TO_ESCAPE, (MICROPHONE, 0x07_0000_003E)]);
    }

    #[test]
    fn a_mapping_removed_by_its_owner_is_not_restored() {
        assert_eq!(replaced(&vec![CAPS_LOCK_TO_ESCAPE], Some(0x07_0000_003E)), None);
    }
}
