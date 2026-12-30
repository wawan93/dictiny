//! The thread that owns the microphone and the models, so the interface never waits for them.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use crate::audio::Recording;
use crate::engine::{Engine, Language, models_dir};

/// The last syllable is still on its way through the audio buffers when the key is released.
const TAIL: Duration = Duration::from_millis(150);

pub enum Command {
    Start,
    Finish(Language),
    Cancel,
}

pub enum Reply {
    /// Sound is arriving: what is said from now on is recorded.
    Listening,
    /// The recognized text; empty if nobody spoke.
    Text(String),
    Failed(String),
}

pub fn spawn(reply: fn(Reply)) -> Sender<Command> {
    let (sender, receiver) = channel();
    thread::Builder::new().name("worker".into()).spawn(move || run(receiver, reply)).expect("cannot start a thread");
    sender
}

fn run(commands: Receiver<Command>, reply: fn(Reply)) {
    // Keeps recognition on the performance cores.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INITIATED, 0) };

    let engine = Engine::load(&models_dir()).map_err(|e| format!("Модель не загрузилась: {e}"));
    if let Err(e) = &engine {
        reply(Reply::Failed(e.clone()));
    }

    let mut recording = None;
    for command in commands {
        match command {
            Command::Start => match engine.as_ref().map_err(String::clone).and_then(|_| Recording::start(move || reply(Reply::Listening))) {
                Ok(started) => recording = Some(started),
                Err(e) => reply(Reply::Failed(e)),
            },
            Command::Finish(language) => {
                let (Some(recording), Ok(engine)) = (recording.take(), &engine) else { continue };
                thread::sleep(TAIL);
                let (audio, rate) = recording.finish();
                reply(match engine.transcribe(&audio, rate, language) {
                    Ok(text) => Reply::Text(text),
                    Err(e) => Reply::Failed(e),
                });
            }
            Command::Cancel => recording = None,
        }
    }
}
