//! The thread that owns the microphone and the models, so the interface never waits for them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::{Recording, has_sound};
use crate::engine::{Engine, Language, resources};

/// The last syllable is still on its way through the audio buffers when the key is released.
const TAIL: Duration = Duration::from_millis(150);

/// How long the microphone may take to switch on. A headset usually needs about half a second.
pub const SWITCHING_ON: Duration = Duration::from_millis(1500);

pub enum Command {
    /// Begins the dictation with this number; the replies about it carry the same one.
    Start(u64),
    /// Switches the microphone off and on, if this dictation is still being recorded and there has been no sound.
    Restart(u64),
    Finish(Language),
    Cancel,
}

pub enum Reply {
    /// Sound is arriving: what is said from now on is recorded.
    Listening,
    /// The microphone is gone; what it has recorded can still be finished.
    MicrophoneLost,
    /// The recognized text; empty if nobody spoke.
    Text(String),
    Failed(String),
}

/// The number of no dictation: replies with it are about the worker itself.
pub const NO_SESSION: u64 = 0;

pub fn spawn(reply: fn(u64, Reply)) -> Sender<Command> {
    let (sender, receiver) = channel();
    thread::Builder::new().name("worker".into()).spawn(move || run(receiver, reply)).expect("cannot start a thread");
    sender
}

fn run(commands: Receiver<Command>, reply: fn(u64, Reply)) {
    // Keeps recognition on the performance cores.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INITIATED, 0) };

    let engine = Engine::load(&resources().join("models")).map_err(|e| format!("Модель не загрузилась: {e}"));
    if let Err(e) = &engine {
        reply(NO_SESSION, Reply::Failed(e.clone()));
    }

    let start = |session| Recording::start(move || reply(session, Reply::Listening), move || reply(session, Reply::MicrophoneLost));
    let mut session = NO_SESSION;
    // With the time when the dictation began; a restart of the microphone doesn't change it.
    let mut recording: Option<(Recording, Instant)> = None;
    for command in commands {
        match command {
            Command::Start(new) => {
                session = new;
                let since = Instant::now();
                match engine.as_ref().map_err(String::clone).and_then(|_| start(session)) {
                    Ok(started) => recording = Some((started, since)),
                    Err(e) => reply(session, Reply::Failed(e)),
                }
            }
            Command::Restart(old) => {
                let Some((silent, since)) = recording.take_if(|(recording, _)| old == session && !recording.has_sound()) else {
                    continue;
                };
                eprintln!("no sound from the microphone, restarting it");
                drop(silent); // before the new one starts, or macOS wouldn't switch the microphone off
                match start(session) {
                    Ok(started) => recording = Some((started, since)),
                    Err(e) => reply(session, Reply::Failed(e)),
                }
            }
            Command::Finish(language) => {
                let (Some((recording, since)), Ok(engine)) = (recording.take(), &engine) else { continue };
                let length = since.elapsed();
                thread::sleep(TAIL);
                let (audio, rate) = recording.finish();
                if microphone_is_silent(&audio, length) {
                    reply(session, Reply::Failed("Микрофон не передаёт звук".into()));
                    continue;
                }
                // Without a reply the app would wait for the text forever.
                let text = catch_unwind(AssertUnwindSafe(|| engine.transcribe(&audio, rate, language)));
                reply(session, match text.unwrap_or_else(|_| Err("Не удалось распознать речь".into())) {
                    Ok(text) => Reply::Text(text),
                    Err(e) => Reply::Failed(e),
                });
            }
            Command::Cancel => recording = None,
        }
    }
}

/// Not after a short press: the microphone may have had no time to switch on.
fn microphone_is_silent(audio: &[f32], length: Duration) -> bool {
    length >= SWITCHING_ON && !has_sound(audio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_microphone_without_sound_is_noticed() {
        assert!(microphone_is_silent(&[], SWITCHING_ON));
        assert!(microphone_is_silent(&[0.0; 480], SWITCHING_ON));
        assert!(!microphone_is_silent(&[0.0, 0.0001, 0.0], SWITCHING_ON));
    }

    #[test]
    fn a_short_press_is_not_a_problem() {
        assert!(!microphone_is_silent(&[], Duration::from_millis(300)));
    }
}
