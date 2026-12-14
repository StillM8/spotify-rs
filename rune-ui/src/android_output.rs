//! Android's shared output is paused at the device, not fed an endless silent stream.
use rodio::{
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait, StreamTrait},
    },
    mixer::{self, Mixer},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub struct Output {
    stream: cpal::Stream,
    mixer: Mixer,
    failed: Arc<AtomicBool>,
}

impl Output {
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No Android audio output")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config(); // Android's shared default rate, channels and buffer.
        let (mixer, mut source) = mixer::mixer(config.channels, config.sample_rate.0);
        let failed = Arc::new(AtomicBool::new(false));
        let err = failed.clone();
        let on_error = move |_| err.store(true, Ordering::Release);
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                &config,
                move |out: &mut [f32], _| {
                    for sample in out {
                        *sample = source.next().unwrap_or(0.0).clamp(-1.0, 1.0);
                    }
                },
                on_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                &config,
                move |out: &mut [i16], _| {
                    for sample in out {
                        *sample = (source.next().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                on_error,
                None,
            ),
            _ => return Err("Unsupported Android output format".into()),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            stream,
            mixer,
            failed,
        })
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }
    pub fn running(&self, value: bool) -> bool {
        if value {
            self.stream.play().is_ok()
        } else {
            self.stream.pause().is_ok()
        }
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}
