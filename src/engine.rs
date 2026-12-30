//! Speech in, text out: TinyASR plus its language detector.

use std::path::{Path, PathBuf};

use tinyasr::{DEFAULT_BEAM, Models, Transcription, lid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Auto,
    Russian,
    English,
    Ukrainian,
}

impl Language {
    pub const ALL: [Language; 4] = [Language::Auto, Language::Russian, Language::English, Language::Ukrainian];

    pub fn code(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            Language::Russian => "ru",
            Language::English => "en",
            Language::Ukrainian => "uk",
        }
    }

    pub fn from_code(code: &str) -> Option<Language> {
        Language::ALL.into_iter().find(|l| l.code() == code)
    }

    pub fn title(self) -> &'static str {
        match self {
            Language::Auto => "Авто: русский или английский",
            Language::Russian => "Русский",
            Language::English => "English",
            Language::Ukrainian => "Українська",
        }
    }
}

/// Seconds of silence put around a recording. The voice detector needs some before the first word, or it misses a
/// short phrase spoken right after the key press; the end-of-turn model needs some after the last one, or it takes the
/// sentence for an unfinished one and ends it with "...".
const SILENCE_BEFORE: f32 = 0.5;
const SILENCE_AFTER: f32 = 0.8;

pub struct Engine {
    models: Models,
    lid: lid::Model,
}

impl Engine {
    pub fn load(dir: &Path) -> Result<Engine, String> {
        let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"));
        let threads = performance_cores();

        let mut models = Models::load_file(dir.join("en-ru-uk.tzf"), dir.join("silero_vad.onnx"))?;
        models.set_threads(threads);
        models.set_para(Some(&read("tinypar.tpar")?))?;

        let mut lid = lid::Model::from_bytes(&read("tinylid.bin")?)?;
        lid.set_vad(&read("silero_vad.onnx")?)?;
        lid.set_threads(threads);

        Ok(Engine { models, lid })
    }

    /// Text of a whole recording (mono, any sample rate). Empty if nobody spoke.
    pub fn transcribe(&self, audio: &[f32], rate: u32, language: Language) -> Result<String, String> {
        let silence = |seconds: f32| vec![0.0; (seconds * tinyasr::SAMPLE_RATE as f32) as usize];
        let audio = [silence(SILENCE_BEFORE), lid::resample(audio, rate, tinyasr::SAMPLE_RATE), silence(SILENCE_AFTER)].concat();

        // TinyASR recognizes in exactly one language, so "auto" has to be settled first.
        let code = match language {
            Language::Auto => match self.lid.detect(&audio, &["ru", "en"]) {
                Some((code, _)) => code,
                None => return Ok(String::new()),
            },
            fixed => fixed.code().to_string(),
        };

        let mut pieces = Transcription::new(&self.models, &code, DEFAULT_BEAM)?;
        pieces.push(&audio);
        pieces.finish();

        let mut text = String::new();
        for word in pieces.flatten() {
            if !text.is_empty() && !word.join && !text.ends_with('\n') {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        Ok(text.trim().to_string())
    }
}

/// `Contents/Resources/models` inside the app bundle.
pub fn models_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.ancestors().nth(2).unwrap_or(&exe).join("Resources/models")
}

/// TinyASR's steps wait for their slowest task, so efficiency cores only slow it down.
fn performance_cores() -> usize {
    let mut cores: libc::c_int = 0;
    let mut size = size_of_val(&cores);
    let ok = unsafe {
        libc::sysctlbyname(c"hw.perflevel0.physicalcpu".as_ptr(), (&raw mut cores).cast(), &mut size, std::ptr::null_mut(), 0)
    };
    if ok == 0 && cores > 0 { cores as usize } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::LazyLock;

    static ENGINE: LazyLock<Engine> =
        LazyLock::new(|| Engine::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("models")).expect("run scripts/fetch-models.sh"));

    /// Speaks `text` with a macOS voice and recognizes it. 48 kHz, as the built-in microphone, so resampling is covered.
    fn round_trip(voice: &str, text: &str, language: Language) -> String {
        let name = format!("dictiny-{}-{:?}.wav", std::process::id(), std::thread::current().id());
        let path = std::env::temp_dir().join(name);
        let status = Command::new("say")
            .args(["-v", voice, "--file-format=WAVE", "--data-format=LEI16@48000", "-o"])
            .arg(&path)
            .arg(text)
            .status()
            .unwrap();
        assert!(status.success(), "no voice {voice}");
        let samples = hound::WavReader::open(&path).unwrap().into_samples::<i16>();
        let audio: Vec<f32> = samples.map(|sample| f32::from(sample.unwrap()) / 32_768.0).collect();
        std::fs::remove_file(&path).unwrap();
        ENGINE.transcribe(&audio, 48_000, language).unwrap()
    }

    #[test]
    fn russian_is_detected_and_punctuated() {
        let text = round_trip("Milena", "Привет! Сегодня хорошая погода, пойдём гулять в парк.", Language::Auto);
        assert!(text.to_lowercase().contains("сегодня хорошая погода, пойдём гулять в парк."), "{text}");
    }

    #[test]
    fn english_is_detected() {
        let text = round_trip("Samantha", "Please send me the report before the meeting tomorrow.", Language::Auto);
        assert!(text.to_lowercase().contains("send me the report before the meeting tomorrow"), "{text}");
    }

    /// `say` starts and stops without any pause, like somebody quick with the key.
    #[test]
    fn short_phrases_are_not_lost_or_left_open() {
        assert_eq!(round_trip("Milena", "Привет", Language::Auto), "Привет!");
        assert_eq!(round_trip("Milena", "Нет", Language::Auto), "Нет.");
        assert_eq!(round_trip("Samantha", "Yes, okay.", Language::Auto), "Yes, okay.");
    }

    #[test]
    fn a_fixed_language_is_used_as_is() {
        let text = round_trip("Lesya", "Сьогодні чудова погода, ходімо гуляти.", Language::Ukrainian);
        assert!(text.to_lowercase().contains("сьогодні чудова погода"), "{text}");
    }

    #[test]
    fn silence_and_noise_give_no_text() {
        for language in Language::ALL {
            assert_eq!(ENGINE.transcribe(&[], 48_000, language).unwrap(), "");
            assert_eq!(ENGINE.transcribe(&vec![0.0; 96_000], 48_000, language).unwrap(), "");
        }
    }

    #[test]
    fn language_codes_round_trip() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
        }
        assert_eq!(Language::from_code("de"), None);
    }
}
