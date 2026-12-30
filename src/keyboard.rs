//! Takes the 🎤 key over from macOS.
//!
//! The system reacts to 🎤 with its own dictation, or an offer to turn it on. So the keyboard is told to send F20
//! instead: a key that Apple keyboards don't have and macOS does nothing with. This is what `hidutil` does. It lasts
//! until the app quits, or the Mac restarts.

use std::ffi::c_void;
use std::ptr::null;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, ns_string};

/// HID usages: page in the upper half, usage in the lower.
const MICROPHONE: i64 = 0x0C_0000_00CF;
const F20: i64 = 0x07_0000_006F;

/// Which key sends what: (source, destination). Everybody's changes are in one list, so ours must keep the others.
type Mapping = Vec<(i64, i64)>;

pub fn take_microphone_key() {
    change(taken);
}

pub fn give_microphone_key_back() {
    change(given_back);
}

fn taken(mut mapping: Mapping) -> Mapping {
    mapping.retain(|(source, _)| *source != MICROPHONE);
    mapping.push((MICROPHONE, F20));
    mapping
}

fn given_back(mut mapping: Mapping) -> Mapping {
    mapping.retain(|pair| *pair != (MICROPHONE, F20));
    mapping
}

type Entry = NSDictionary<NSString, NSNumber>;

fn change(edit: fn(Mapping) -> Mapping) {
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

// CoreFoundation types here are the same objects as their Foundation counterparts.
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDEventSystemClientCreateSimpleClient(allocator: *const c_void) -> *mut AnyObject;
    fn IOHIDEventSystemClientCopyProperty(client: &AnyObject, key: &NSString) -> *mut NSArray<Entry>;
    fn IOHIDEventSystemClientSetProperty(client: &AnyObject, key: &NSString, value: &NSArray<Entry>) -> u8;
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
        assert_eq!(given_back(mapping), [CAPS_LOCK_TO_ESCAPE]);
    }

    #[test]
    fn somebody_elses_microphone_key_is_left_alone() {
        let theirs = vec![(MICROPHONE, 0x07_0000_003E)];
        assert_eq!(given_back(theirs.clone()), theirs);
    }
}
