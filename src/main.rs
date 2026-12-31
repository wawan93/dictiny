//! Dictation for macOS: press a key, speak, and the text appears at the cursor. Everything runs on the device.

mod app;
mod audio;
mod engine;
mod hotkey;
mod input_method;
mod keyboard;
mod link;
mod login_item;
mod worker;

use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some(input_method::SELECT_ARGUMENT) {
        return if input_method::select() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    app::run();
    ExitCode::SUCCESS
}
