//! Desktop-only progressive FLAC device. CPAL's callback only reads bounded
//! PCM/atomics, applies gain and channel conversion, and emits silence on
//! underrun. The HTTP lifetime and audio device don't live on the UI thread.
use crate::{
    progressive_decode::{DecodeError, FlacInfo},
    progressive_http::{StreamLifetime, StreamSource},
    progressive_pcm::Consumer,
};
use cpal::{
    BufferSize, FromSample, SampleFormat, SampleRate, SizedSample, StreamConfig,
    SupportedBufferSize, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(8);
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputPhase {
    Buffering,
    Playing,
    Paused,
    Ended,
    Failed,
    Stopped,
}

pub(crate) struct OutputSnapshot {
    pub phase: OutputPhase,
    pub position_ms: u32,
    pub duration_ms: Option<u32>,
    /// The device has started invoking its callback; silence is still possible.
    pub device_ready: bool,
    /// This generation has queued enough audio to start. A paused deck can
    /// reach this point without consuming any of the sought frames.
    pub primed: bool,
    /// This generation has actually supplied PCM to the device callback.
    /// Zero-valued source samples count; synthetic underrun silence does not.
    pub first_pcm: bool,
    pub error: Option<String>,
}

struct Shared {
    paused: AtomicBool,
    stop: AtomicBool,
    starved: AtomicBool,
    primed: AtomicBool,
    frames: AtomicU64,
    gain: AtomicU32,
    // 0 means the callback has not exhausted producer PCM. Otherwise this
    // stores the conservative device drain delay in milliseconds plus one.
    drain: AtomicU32,
    device_failed: AtomicBool,
    callbacks: AtomicU32,
}

impl Shared {
    fn new(volume: f32, paused: bool) -> Self {
        Self {
            paused: AtomicBool::new(paused),
            stop: AtomicBool::new(false),
            starved: AtomicBool::new(true),
            primed: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            gain: AtomicU32::new(gain_bits(volume)),
            drain: AtomicU32::new(0),
            device_failed: AtomicBool::new(false),
            callbacks: AtomicU32::new(0),
        }
    }
}

fn gain_bits(value: f32) -> u32 {
    if value.is_finite() {
        value.clamp(0., 1.).to_bits()
    } else {
        0
    }
}

fn millis(frames: u64, rate: u32) -> u32 {
    if rate == 0 {
        return 0;
    }
    (frames.saturating_mul(1000) / u64::from(rate)).min(u64::from(u32::MAX)) as u32
}

pub(crate) struct ProgressiveOutput {
    info: FlacInfo,
    shared: Arc<Shared>,
    worker: Option<Thread>,
    lifetime: Option<StreamLifetime>,
    result: Receiver<Result<(), String>>,
    terminal: Option<(OutputPhase, Option<String>)>,
}

impl ProgressiveOutput {
    pub fn start(source: StreamSource, volume: f32) -> Self {
        Self::start_paused(source, volume, false)
    }

    pub fn start_paused(source: StreamSource, volume: f32, paused: bool) -> Self {
        let StreamSource {
            info,
            pcm,
            completion,
            lifetime,
            ..
        } = source;
        // Set the pause gate before the worker can create a device callback.
        // A seek while paused must never leak an initial chunk.
        let shared = Arc::new(Shared::new(volume, paused));
        let (sender, result) = mpsc::sync_channel(1);
        let flags = Arc::clone(&shared);
        let launch = thread::Builder::new()
            .name("progressive-flac-output".into())
            .spawn(move || {
                let result = play(info, pcm, completion, &flags);
                let _ = sender.send(result);
            });
        let terminal = launch.as_ref().err().map(|_| {
            (
                OutputPhase::Failed,
                Some("Could not start the progressive audio output worker.".to_owned()),
            )
        });
        Self {
            info,
            shared,
            worker: launch.ok().map(|handle| handle.thread().clone()),
            lifetime: terminal.is_none().then_some(lifetime),
            result,
            terminal,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Release);
    }

    pub fn set_volume(&self, gain: f32) {
        self.shared.gain.store(gain_bits(gain), Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        self.halt();
        self.terminal = Some((OutputPhase::Stopped, None));
    }

    fn halt(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // Drop on the caller now, not after the host finishes opening a device.
        self.lifetime.take();
        if let Some(worker) = self.worker.take() {
            worker.unpark();
        }
    }

    pub fn snapshot(&mut self) -> OutputSnapshot {
        if self.terminal.is_none() {
            let outcome = match self.result.try_recv() {
                Ok(Ok(())) => Some((OutputPhase::Ended, None)),
                Ok(Err(message)) => Some((OutputPhase::Failed, Some(message))),
                Err(TryRecvError::Disconnected) => Some((
                    OutputPhase::Failed,
                    Some("The progressive audio output worker stopped unexpectedly.".into()),
                )),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(outcome) = outcome {
                self.halt();
                self.terminal = Some(outcome);
            }
        }
        let (phase, error) = self.terminal.clone().unwrap_or_else(|| {
            (
                if self.shared.paused.load(Ordering::Acquire) {
                    OutputPhase::Paused
                } else if self.shared.starved.load(Ordering::Acquire) {
                    OutputPhase::Buffering
                } else {
                    OutputPhase::Playing
                },
                None,
            )
        });
        let frames = self.shared.frames.load(Ordering::Acquire);
        OutputSnapshot {
            phase,
            position_ms: millis(frames, self.info.sample_rate),
            duration_ms: self
                .info
                .total_frames
                .map(|frames| millis(frames, self.info.sample_rate)),
            device_ready: self.shared.callbacks.load(Ordering::Relaxed) != 0,
            primed: self.shared.primed.load(Ordering::Acquire),
            first_pcm: frames != 0,
            error,
        }
    }
}

impl Drop for ProgressiveOutput {
    fn drop(&mut self) {
        self.halt();
    }
}

fn play(
    info: FlacInfo,
    pcm: Consumer,
    mut completion: tokio::sync::oneshot::Receiver<Result<(), DecodeError>>,
    shared: &Arc<Shared>,
) -> Result<(), String> {
    if shared.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    if !matches!(info.channels, 1 | 2) || !(1..=192_000).contains(&info.sample_rate) {
        return Err("The FLAC sample format is not supported for progressive output.".into());
    }
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("No desktop audio output device is available.")?;
    let (config, format) = config_for(&device, info)?;
    let stream = make_stream(
        &device,
        &config,
        format,
        Render::new(pcm, info, config.channels, shared),
    )?;
    if shared.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    stream
        .play()
        .map_err(|_| "Could not start the desktop audio output device.")?;
    let mut drained_at = None;
    let mut decoder_result = None;
    let mut callbacks = 0;
    let mut last_callback = Instant::now();
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if shared.device_failed.load(Ordering::Acquire) {
            return Err("The desktop audio output device stopped or was disconnected.".into());
        }
        let observed = shared.callbacks.load(Ordering::Relaxed);
        if observed != callbacks {
            callbacks = observed;
            last_callback = Instant::now();
        } else if last_callback.elapsed() >= CALLBACK_TIMEOUT {
            return Err("The desktop audio output device stopped requesting audio.".into());
        }
        if decoder_result.is_none() {
            use tokio::sync::oneshot::error::TryRecvError;
            decoder_result = match completion.try_recv() {
                Ok(result) => Some(result.map_err(|error| error.to_string())),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Closed) => {
                    return Err("The progressive FLAC decoder stopped unexpectedly.".into());
                }
            };
        }
        let delay = shared.drain.load(Ordering::Acquire);
        if delay > 0
            && drained_at.get_or_insert_with(Instant::now).elapsed()
                >= Duration::from_millis(u64::from(delay - 1))
            && let Some(result) = decoder_result.take()
        {
            return result;
        }
        thread::park_timeout(POLL);
    }
}

fn format_score(format: SampleFormat) -> Option<u8> {
    Some(match format {
        SampleFormat::F32 => 4,
        SampleFormat::I32 | SampleFormat::U32 => 3,
        SampleFormat::I16 | SampleFormat::U16 => 2,
        SampleFormat::F64 | SampleFormat::I64 | SampleFormat::U64 => 1,
        SampleFormat::I8 | SampleFormat::U8 => 0,
        _ => return None,
    })
}

fn config_for(
    device: &cpal::Device,
    info: FlacInfo,
) -> Result<(StreamConfig, SampleFormat), String> {
    let default = device.default_output_config().ok();
    // Prefer the host's normal format if it accepts the source rate unchanged.
    if let Some(config) = &default
        && config.sample_rate().0 == info.sample_rate
        && matches!(config.channels(), 1 | 2)
        && format_score(config.sample_format()).is_some()
    {
        return Ok((low_latency(config), config.sample_format()));
    }
    let rate = SampleRate(info.sample_rate);
    let config = device
        .supported_output_configs()
        .ok()
        .into_iter()
        .flatten()
        .filter(|c| {
            matches!(c.channels(), 1 | 2)
                && c.min_sample_rate() <= rate
                && c.max_sample_rate() >= rate
        })
        .filter_map(|c| {
            Some((
                (
                    c.channels() >= info.channels,
                    format_score(c.sample_format())?,
                    c.channels() == info.channels,
                ),
                c,
            ))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, shape)| shape.with_sample_rate(rate))
        .ok_or_else(|| {
            format!(
                "The desktop audio device does not accept progressive FLAC at {} Hz (mono/stereo).",
                info.sample_rate
            )
        })?;
    Ok((low_latency(&config), config.sample_format()))
}

fn low_latency(config: &SupportedStreamConfig) -> StreamConfig {
    let mut negotiated = config.config();
    if let SupportedBufferSize::Range { min, max } = *config.buffer_size()
        && min <= max
    {
        // About 20 ms, where advertised. Keep device tail small on Stop and
        // avoid a host callback demanding more frames than the bounded ring.
        negotiated.buffer_size =
            BufferSize::Fixed((negotiated.sample_rate.0 / 50).clamp(min.max(1), max.max(1)));
    }
    negotiated
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut render: Render,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let error = Arc::clone(&render.shared);
    device.build_output_stream(
        config,
        move |output: &mut [T], info| {
            let ts = info.timestamp();
            let lead = ts.playback.duration_since(&ts.callback).unwrap_or_default();
            render.write(output, lead);
        },
        move |_device_error| error.device_failed.store(true, Ordering::Release),
        None,
    )
}

fn make_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    render: Render,
) -> Result<cpal::Stream, String> {
    let result = match format {
        SampleFormat::F32 => build::<f32>(device, config, render),
        SampleFormat::F64 => build::<f64>(device, config, render),
        SampleFormat::I8 => build::<i8>(device, config, render),
        SampleFormat::I16 => build::<i16>(device, config, render),
        SampleFormat::I32 => build::<i32>(device, config, render),
        SampleFormat::I64 => build::<i64>(device, config, render),
        SampleFormat::U8 => build::<u8>(device, config, render),
        SampleFormat::U16 => build::<u16>(device, config, render),
        SampleFormat::U32 => build::<u32>(device, config, render),
        SampleFormat::U64 => build::<u64>(device, config, render),
        _ => return Err("The desktop audio device has an unsupported PCM sample format.".into()),
    };
    result
        .map_err(|_| "Could not open the desktop audio output device for progressive FLAC.".into())
}

struct Render {
    pcm: Consumer,
    info: FlacInfo,
    channels: usize,
    shared: Arc<Shared>,
    starved: bool,
}

impl Render {
    fn new(pcm: Consumer, info: FlacInfo, channels: u16, shared: &Arc<Shared>) -> Self {
        Self {
            pcm,
            info,
            channels: channels as usize,
            shared: Arc::clone(shared),
            starved: true,
        }
    }

    fn write<T: SizedSample + FromSample<f32>>(&mut self, output: &mut [T], lead: Duration) {
        let shared = &self.shared;
        shared.callbacks.fetch_add(1, Ordering::Relaxed);
        if shared.stop.load(Ordering::Acquire)
            || shared.device_failed.load(Ordering::Acquire)
            || shared.drain.load(Ordering::Relaxed) > 0
        {
            output.fill(T::from_sample(0.));
            return;
        }

        // A little rebuffer hysteresis avoids alternating one decoded block
        // with silence while a slow server stalls. EOF always releases it.
        let paused = shared.paused.load(Ordering::Acquire);
        if self.starved && (!paused || !shared.primed.load(Ordering::Relaxed)) {
            if !self.pcm.ready((self.info.sample_rate / 12).max(1) as usize) {
                output.fill(T::from_sample(0.));
                return;
            }
            // ready() also accepts an ended producer. An empty ended ring is
            // not proof of having the desired frames buffered after a seek.
            if !shared.primed.load(Ordering::Relaxed) && !self.pcm.drained() {
                shared.primed.store(true, Ordering::Release);
            }
        }
        if paused {
            output.fill(T::from_sample(0.));
            return;
        }

        const FRAMES: usize = 128;
        let src = self.info.channels as usize;
        let rate = self.info.sample_rate;
        let gain = f32::from_bits(shared.gain.load(Ordering::Relaxed));
        let mut scratch = [0.; 2 * FRAMES];
        let mut rendered = 0;
        let total = output.len() / self.channels;
        // CPAL buffers are frame-aligned. Explicitly silence any remainder.
        let (output, rem) = output.split_at_mut(total * self.channels);
        rem.fill(T::from_sample(0.));
        let mut depleted = false;
        for chunk in output.chunks_mut(FRAMES * self.channels) {
            if depleted {
                chunk.fill(T::from_sample(0.));
                continue;
            }
            let asked = chunk.len() / self.channels;
            let count = self.pcm.pop(&mut scratch[..asked * src]);
            for (i, frame) in chunk.chunks_exact_mut(self.channels).enumerate() {
                if i >= count {
                    frame.fill(T::from_sample(0.));
                    continue;
                }
                let l = scratch[i * src];
                let r = scratch[i * src + src - 1];
                if self.channels == 1 {
                    frame[0] = T::from_sample(((l + r) * 0.5 * gain).clamp(-1., 1.));
                } else {
                    frame[0] = T::from_sample((l * gain).clamp(-1., 1.));
                    frame[1] = T::from_sample((r * gain).clamp(-1., 1.));
                }
            }
            rendered += count;
            if count < asked {
                // Do not splice new arriving audio after zeros in this same
                // callback. Resume from that unconsumed frame next callback.
                depleted = true;
            }
        }
        if shared.stop.load(Ordering::Acquire) || shared.device_failed.load(Ordering::Acquire) {
            output.fill(T::from_sample(0.));
            return;
        }
        shared.frames.fetch_add(rendered as u64, Ordering::Release);
        let drained = self.pcm.drained();
        if drained {
            // When EOF is discovered in a wholly silent callback, still allow
            // the preceding callback's hardware tail to play. No UI/thread
            // operation or timestamp estimation requests the device callback.
            let submitted_ms = (total as u64 * 1000).div_ceil(u64::from(rate));
            let delay = lead
                .as_millis()
                .saturating_add(u128::from(submitted_ms))
                .clamp(20, 2000);
            shared.drain.store(delay as u32 + 1, Ordering::Release);
        }
        self.starved = rendered < total && !drained;
        shared.starved.store(self.starved, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progressive_pcm::bridge;

    fn setup(src: u16, dst: u16) -> (crate::progressive_pcm::Producer, Arc<Shared>, Render) {
        let (producer, pcm) = bridge(src as usize, 8).unwrap();
        let shared = Arc::new(Shared::new(1., false));
        let info = FlacInfo {
            sample_rate: 48_000,
            channels: src,
            total_frames: None,
        };
        (
            producer,
            Arc::clone(&shared),
            Render::new(pcm, info, dst, &shared),
        )
    }

    #[test]
    fn render_underrun_never_advances_the_clock_and_actual_zero_counts() {
        let (mut producer, shared, mut render) = setup(1, 2);
        let mut out = [2.; 12];
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 12]);
        assert_eq!(shared.frames.load(Ordering::Relaxed), 0);
        assert_eq!(producer.push(&[0.25, 0., -0.5, 0.75]), 4);
        render.write(&mut out, Duration::ZERO);
        assert_eq!(
            out,
            [0.25, 0.25, 0., 0., -0.5, -0.5, 0.75, 0.75, 0., 0., 0., 0.]
        );
        assert_eq!(shared.frames.load(Ordering::Relaxed), 4);
        assert!(shared.starved.load(Ordering::Relaxed));
        assert_eq!(shared.drain.load(Ordering::Relaxed), 0);
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 12]);
        assert_eq!(shared.frames.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn pause_keeps_pcm_queued_short_tail_drains_once_and_stop_silences() {
        let (mut producer, shared, mut render) = setup(2, 1);
        let mut out = [9.; 4];
        producer.push(&[0.5, -0.25, 0., 0.5]);
        // A short tail may never satisfy the rebuffer lead.
        producer.finish();
        shared.paused.store(true, Ordering::Relaxed);
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 4]);
        assert_eq!(shared.frames.load(Ordering::Relaxed), 0);
        assert_eq!(shared.drain.load(Ordering::Relaxed), 0);
        shared.gain.store(gain_bits(0.5), Ordering::Relaxed);
        shared.paused.store(false, Ordering::Relaxed);
        render.write(&mut out, Duration::from_millis(50));
        assert_eq!(out, [0.0625, 0.125, 0., 0.]);
        assert_eq!(shared.frames.load(Ordering::Relaxed), 2);
        let terminal = shared.drain.load(Ordering::Relaxed);
        assert!(terminal > 50);
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 4]);
        assert_eq!(shared.drain.load(Ordering::Relaxed), terminal);
        shared.stop.store(true, Ordering::Relaxed);
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 4]);
        assert_eq!(shared.frames.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn initial_pause_allows_priming_without_advancing_or_emitting_pcm() {
        let (mut producer, pcm) = bridge(1, 8).unwrap();
        let shared = Arc::new(Shared::new(1., true));
        let info = FlacInfo {
            sample_rate: 48_000,
            channels: 1,
            total_frames: None,
        };
        let mut render = Render::new(pcm, info, 2, &shared);
        let mut out = [9.; 8];
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 8]);
        assert_eq!(shared.callbacks.load(Ordering::Relaxed), 1);
        assert!(!shared.primed.load(Ordering::Acquire));
        assert_eq!(producer.push(&[0., 0.75, -0.5, 0.25]), 4);
        render.write(&mut out, Duration::ZERO);
        assert!(shared.primed.load(Ordering::Acquire));
        assert_eq!(shared.frames.load(Ordering::Acquire), 0);
        assert_eq!(out, [0.; 8]);

        shared.paused.store(false, Ordering::Release);
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0., 0., 0.75, 0.75, -0.5, -0.5, 0.25, 0.25]);
        assert_eq!(shared.frames.load(Ordering::Acquire), 4);
        assert_eq!(
            millis(shared.frames.load(Ordering::Acquire), info.sample_rate),
            0
        );
    }

    #[test]
    fn an_empty_finished_ring_does_not_count_as_seek_ready() {
        let (producer, pcm) = bridge(1, 8).unwrap();
        producer.finish();
        let shared = Arc::new(Shared::new(1., true));
        let info = FlacInfo {
            sample_rate: 48_000,
            channels: 1,
            total_frames: None,
        };
        let mut render = Render::new(pcm, info, 2, &shared);
        let mut out = [9.; 8];
        render.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 8]);
        assert!(!shared.primed.load(Ordering::Acquire));
        assert_eq!(shared.frames.load(Ordering::Acquire), 0);
    }

    #[test]
    fn stop_never_reads_sequence_and_generations_are_disjoint() {
        let (mut old, old_flags, mut writer) = setup(1, 1);
        let (mut new, new_flags, mut next_writer) = setup(1, 1);
        old.push(&[0.75; 8]);
        old_flags.stop.store(true, Ordering::Release);
        let mut out = [9.; 4];
        writer.write(&mut out, Duration::ZERO);
        assert_eq!(out, [0.; 4]);
        assert_eq!(old_flags.frames.load(Ordering::Relaxed), 0);
        assert_eq!(old.push(&[0.75; 4]), 0);
        drop(writer);
        assert!(old.cancelled());
        new.push(&[-0.25; 4]);
        next_writer.write(&mut out, Duration::ZERO);
        assert_eq!(out, [-0.25; 4]);
        assert_eq!(new_flags.frames.load(Ordering::Relaxed), 4);
    }
}
