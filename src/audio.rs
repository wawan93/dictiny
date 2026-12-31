//! Microphone capture.

use std::sync::{Arc, Mutex};

use cpal::ErrorKind;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub struct Recording {
    stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
}

impl Recording {
    /// Records from the default input. `on_audio` runs once, when sound really starts to arrive: a Bluetooth headset
    /// needs a second or so to switch its microphone on, and what is said before that is lost. `on_lost` runs when the
    /// microphone is gone and nothing more will be recorded.
    ///
    /// Sometimes sound never arrives, though macOS reports no error: AirPods may be busy with another device.
    pub fn start(on_audio: impl FnOnce() + Send + 'static, on_lost: impl Fn() + Send + 'static) -> Result<Recording, String> {
        let device = cpal::default_host().default_input_device().ok_or("Микрофон не найден")?;
        let config = device.default_input_config().map_err(|e| format!("Микрофон недоступен: {e}"))?.config();
        let (channels, rate) = (config.channels as usize, config.sample_rate);

        let samples = Arc::new(Mutex::new(Vec::with_capacity(rate as usize * 60)));
        let sink = samples.clone();
        let mut on_audio = Some(on_audio);
        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _: &_| {
                    if let Some(on_audio) = on_audio.take_if(|_| has_sound(data)) {
                        on_audio();
                    }
                    let mono = data.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32);
                    sink.lock().unwrap().extend(mono);
                },
                move |e| {
                    eprintln!("microphone: {e}");
                    // cpal has stopped the stream: the device was unplugged or changed its sample rate.
                    if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated) {
                        on_lost();
                    }
                },
                None,
            )
            .map_err(|e| format!("Микрофон недоступен: {e}"))?;
        stream.play().map_err(|e| format!("Микрофон недоступен: {e}"))?;
        Ok(Recording { stream, samples, rate })
    }

    pub fn has_sound(&self) -> bool {
        has_sound(&self.samples.lock().unwrap())
    }

    /// Stops the microphone; mono samples and their rate.
    pub fn finish(self) -> (Vec<f32>, u32) {
        drop(self.stream);
        (std::mem::take(&mut *self.samples.lock().unwrap()), self.rate)
    }
}

/// A microphone that works gives some noise even in a quiet room. One that doesn't gives nothing, or only zeros.
pub fn has_sound(samples: &[f32]) -> bool {
    samples.iter().any(|sample| *sample != 0.0)
}
