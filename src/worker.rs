//! The thread that owns the microphone and the models, so the interface never waits for them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use crate::audio::Recording;
use crate::engine::{Engine, Language, resources};

/// The last syllable is still on its way through the audio buffers when the key is released.
const TAIL: Duration = Duration::from_millis(150);

pub enum Command {
    /// Begins the dictation with this number; the replies about it carry the same one.
    Start(u64),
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

    let mut session = NO_SESSION;
    let mut recording = None;
    for command in commands {
        match command {
            Command::Start(new) => {
                session = new;
                let start = || Recording::start(move || reply(new, Reply::Listening), move || reply(new, Reply::MicrophoneLost));
                match engine.as_ref().map_err(String::clone).and_then(|_| start()) {
                    Ok(started) => recording = Some(started),
                    Err(e) => reply(session, Reply::Failed(e)),
                }
            }
            Command::Finish(language) => {
                let (Some(recording), Ok(engine)) = (recording.take(), &engine) else { continue };
                thread::sleep(TAIL);
                let (audio, rate) = recording.finish();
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
