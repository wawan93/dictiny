//! What the app and its input method have in common. The app sends a text through a socket, closes its side, and gets one
//! byte back: whether the text has been typed.

use std::path::PathBuf;

pub const TYPED: u8 = 1;
pub const NOT_TYPED: u8 = 0;

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// In the user's own folder, closed to the other users. Not in the temporary one: macOS removes old files from there.
pub fn socket() -> PathBuf {
    home().join("Library/Application Support/Dictiny/input-method.sock")
}
