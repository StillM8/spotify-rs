//! Bounded WSOLA-style pitch-preserving tempo for local playback. The decoder,
//! window correlation, and overlap mixer run on a producer thread, never in
//! the audio callback. The callback consumes prepared whole PCM frames.
#[path = "progressive_pcm.rs"]
mod pcm;

use rodio::{Source, source::SeekError};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaybackRate {
    X075,
    #[default]
    X100,
    X125,
    X150,
    X175,
    X200,
}

impl PlaybackRate {
    fn quarters(self) -> u64 {
        match self {
            Self::X075 => 3,
            Self::X100 => 4,
            Self::X125 => 5,
            Self::X150 => 6,
            Self::X175 => 7,
            Self::X200 => 8,
        }
    }
    pub fn as_f32(self) -> f32 {
        self.quarters() as f32 * 0.25
    }
}

pub(super) fn supports(rate: u32, channels: u16) -> bool {
    (8_000..=96_000).contains(&rate) && (1..=2).contains(&channels)
}

struct Wsola<I> {
    input: I,
    window: VecDeque<f32>,
    first: usize,
    input_frames: usize,
    eof: bool,
    channels: usize,
    speed: PlaybackRate,
    hop: usize,
    overlap: usize,
    search: usize,
    tail: Vec<f32>,
    output_frames: usize,
}

impl<I: Iterator<Item = f32>> Wsola<I> {
    fn new(input: I, hz: u32, channels: usize, speed: PlaybackRate) -> Self {
        let hop = hz as usize / 50;
        let overlap = hz as usize / 100;
        let search = hz as usize / 165;
        Self {
            input,
            window: VecDeque::with_capacity((hop * 4 + overlap + 2 * search) * channels),
            first: 0,
            input_frames: 0,
            eof: false,
            channels,
            speed,
            hop,
            overlap,
            search,
            tail: Vec::with_capacity(overlap * channels),
            output_frames: 0,
        }
    }

    fn read_through(&mut self, until: usize, cancelled: &AtomicBool) {
        let mut frame = [0.; 8];
        while !self.eof && self.input_frames < until {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            for sample in &mut frame[..self.channels] {
                let Some(value) = self.input.next() else {
                    self.eof = true;
                    return;
                };
                *sample = value;
            }
            self.window.extend(frame[..self.channels].iter().copied());
            self.input_frames += 1;
        }
    }

    #[inline]
    fn sample(&self, frame: usize, channel: usize) -> f32 {
        if self.input_frames == 0 {
            return 0.;
        }
        let clamped = frame.min(self.input_frames - 1).max(self.first);
        self.window[(clamped - self.first) * self.channels + channel]
    }

    fn score(&self, at: usize, expected: usize) -> f64 {
        let mut xy = 0.;
        let mut xx = 0.;
        let mut yy = 0.;
        for frame in (0..self.overlap).step_by(5) {
            for ch in 0..self.channels {
                let x = f64::from(self.tail[frame * self.channels + ch]);
                let y = f64::from(self.sample(at + frame, ch));
                xy += x * y;
                xx += x * x;
                yy += y * y;
            }
        }
        xy / (xx * yy + 1e-15).sqrt()
            - 0.002 * at.abs_diff(expected) as f64 / self.search.max(1) as f64
    }

    fn emit(&mut self, out: &mut Vec<f32>, cancelled: &AtomicBool) {
        out.clear();
        let expected = (self.output_frames as u64 * self.speed.quarters() / 4) as usize;
        let keep = expected.saturating_sub(self.search + self.hop + self.overlap);
        let discard = keep
            .saturating_sub(self.first)
            .min(self.window.len() / self.channels);
        self.window.drain(..discard * self.channels);
        self.first += discard;
        self.read_through(
            expected.saturating_add(self.search + self.hop + self.overlap),
            cancelled,
        );
        if cancelled.load(Ordering::Relaxed) || self.input_frames == 0 {
            return;
        }
        let mut count = self.hop;
        if self.eof {
            let desired = (self.input_frames as u64 * 4).div_ceil(self.speed.quarters()) as usize;
            count = count.min(desired.saturating_sub(self.output_frames));
        }
        if count == 0 {
            return;
        }
        let start = if self.tail.is_empty() {
            0
        } else {
            let hi = (expected + self.search).min(
                self.input_frames
                    .saturating_sub(self.overlap)
                    .max(self.first),
            );
            let lo = expected.saturating_sub(self.search).max(self.first).min(hi);
            let expected = expected.clamp(lo, hi);
            let mut best = expected;
            let mut score = self.score(best, expected);
            for at in (lo..=hi).step_by(4) {
                let next = self.score(at, expected);
                if next > score {
                    best = at;
                    score = next;
                }
            }
            for at in best.saturating_sub(3).max(lo)..=(best + 3).min(hi) {
                let next = self.score(at, expected);
                if next > score {
                    best = at;
                    score = next;
                }
            }
            best
        };
        for i in 0..count {
            for ch in 0..self.channels {
                let sample = self.sample(start + i, ch);
                let sample = if i < self.overlap && !self.tail.is_empty() {
                    let fraction = (i + 1) as f32 / (self.overlap + 1) as f32;
                    self.tail[i * self.channels + ch] * (1. - fraction) + sample * fraction
                } else {
                    sample
                };
                out.push(sample);
            }
        }
        self.tail.clear();
        for i in 0..self.overlap {
            for ch in 0..self.channels {
                self.tail.push(self.sample(start + self.hop + i, ch));
            }
        }
        self.output_frames += count;
    }
}

#[derive(Default)]
struct Shared {
    cancelled: AtomicBool,
    paused: AtomicBool,
    rendered: AtomicU64,
}

pub(super) struct TempoClock {
    shared: Arc<Shared>,
    worker: thread::Thread,
    rate: PlaybackRate,
    hz: u32,
}

impl TempoClock {
    pub fn running(&self, value: bool) {
        self.shared.paused.store(!value, Ordering::Release);
        if value {
            self.worker.unpark();
        }
    }

    pub fn elapsed(&self) -> Duration {
        let output = self.shared.rendered.load(Ordering::Acquire);
        let nanos = (u128::from(output) * u128::from(self.rate.quarters()) * 1_000_000_000)
            / (u128::from(self.hz) * 4);
        Duration::from_nanos(nanos.min(u128::from(u64::MAX)) as u64)
    }
}

impl Drop for TempoClock {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Release);
        self.worker.unpark();
    }
}

pub(super) struct PreparedSource {
    pcm: pcm::Consumer,
    shared: Arc<Shared>,
    hz: u32,
    channels: u16,
    pending: [f32; 8],
    index: usize,
    has_pcm: bool,
    primed: bool,
}

pub(super) fn start(
    source: impl Source + Send + 'static,
    rate: PlaybackRate,
) -> Result<(PreparedSource, TempoClock), String> {
    let hz = source.sample_rate();
    let channels = source.channels();
    if rate == PlaybackRate::X100 || !supports(hz, channels) {
        return Err("Pitch-preserving speed is unavailable for this audio format.".into());
    }
    let (mut producer, pcm) =
        pcm::bridge(channels.into(), 8192).ok_or("Can’t allocate the speed buffer.")?;
    let shared = Arc::new(Shared {
        paused: AtomicBool::new(true),
        ..Shared::default()
    });
    let worker = Arc::clone(&shared);
    let task = thread::Builder::new()
        .name("local-tempo".into())
        .spawn(move || {
            let mut tempo = Wsola::new(source, hz, channels.into(), rate);
            let mut block = Vec::with_capacity(tempo.hop * usize::from(channels));
            let initial_lead = (hz / 25).min(4096) as usize;
            let mut sent = 0usize;
            loop {
                while sent >= initial_lead
                    && worker.paused.load(Ordering::Acquire)
                    && !worker.cancelled.load(Ordering::Acquire)
                {
                    thread::park();
                }
                tempo.emit(&mut block, &worker.cancelled);
                if block.is_empty() {
                    break;
                }
                let mut first = 0;
                while first < block.len()
                    && !worker.cancelled.load(Ordering::Acquire)
                    && !producer.cancelled()
                {
                    let n = producer.push(&block[first..]);
                    first += n * usize::from(channels);
                    sent = sent.saturating_add(n);
                    if n == 0 {
                        if worker.paused.load(Ordering::Acquire) {
                            thread::park();
                        } else {
                            thread::park_timeout(Duration::from_millis(4));
                        }
                    }
                }
                if worker.cancelled.load(Ordering::Acquire) || producer.cancelled() {
                    break;
                }
            }
            producer.finish();
        })
        .map_err(|_| "Couldn’t start the playback speed processor.".to_owned())?;
    let reader = PreparedSource {
        pcm,
        shared: Arc::clone(&shared),
        hz,
        channels,
        pending: [0.; 8],
        index: usize::from(channels),
        has_pcm: false,
        primed: false,
    };
    Ok((
        reader,
        TempoClock {
            shared,
            worker: task.thread().clone(),
            rate,
            hz,
        },
    ))
}

impl Iterator for PreparedSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.shared.cancelled.load(Ordering::Acquire) {
            return None;
        }
        let channels = usize::from(self.channels);
        if self.index == channels {
            if !self.primed && self.pcm.ready((self.hz / 50) as usize) {
                self.primed = true;
            }
            self.has_pcm = self.primed && self.pcm.pop(&mut self.pending[..channels]) == 1;
            if !self.has_pcm && self.pcm.drained() {
                return None;
            }
            if !self.has_pcm {
                self.primed = false;
            }
            self.index = 0;
        }
        let sample = if self.has_pcm {
            self.pending[self.index]
        } else {
            0.
        };
        self.index += 1;
        if self.index == channels && self.has_pcm {
            self.shared.rendered.fetch_add(1, Ordering::Release);
        }
        Some(sample)
    }
}

impl Source for PreparedSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.hz
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
    fn try_seek(&mut self, _: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported {
            underlying_source: "tempo",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_worker_prefills_a_bounded_head_then_parks_and_can_resume() {
        use rodio::buffer::SamplesBuffer;
        use std::time::Instant;
        struct Count {
            source: SamplesBuffer,
            seen: Arc<AtomicU64>,
        }
        impl Iterator for Count {
            type Item = f32;
            fn next(&mut self) -> Option<f32> {
                let value = self.source.next()?;
                self.seen.fetch_add(1, Ordering::Relaxed);
                Some(value)
            }
        }
        impl Source for Count {
            fn current_span_len(&self) -> Option<usize> {
                self.source.current_span_len()
            }
            fn channels(&self) -> u16 {
                self.source.channels()
            }
            fn sample_rate(&self) -> u32 {
                self.source.sample_rate()
            }
            fn total_duration(&self) -> Option<Duration> {
                self.source.total_duration()
            }
        }
        let seen = Arc::new(AtomicU64::new(0));
        let sample = || Count {
            source: SamplesBuffer::new(1, 24_000, vec![0.25; 24_000 * 4]),
            seen: seen.clone(),
        };
        assert!(start(sample(), PlaybackRate::X100).is_err());
        let (mut pcm, clock) = start(sample(), PlaybackRate::X150).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while !pcm.pcm.ready(960) {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(4));
        }
        thread::sleep(Duration::from_millis(40));
        let parked = seen.load(Ordering::Relaxed);
        thread::sleep(Duration::from_millis(60));
        assert_eq!(seen.load(Ordering::Relaxed), parked);
        assert_eq!(clock.elapsed(), Duration::ZERO);
        assert!(parked < 4_000);
        clock.running(true);
        assert!(pcm.by_ref().take(120).all(|x| (x - 0.25).abs() < 0.001));
        assert_eq!(clock.elapsed(), Duration::from_micros(7_500));
        drop(clock);
        assert_eq!(pcm.next(), None);
    }

    #[test]
    fn all_rates_preserve_pitch_and_scale_exact_frame_count() {
        let hz = 24_000;
        let frames = hz as usize * 2;
        for rate in [
            PlaybackRate::X075,
            PlaybackRate::X125,
            PlaybackRate::X150,
            PlaybackRate::X175,
            PlaybackRate::X200,
        ] {
            let input =
                (0..frames).map(|i| (i as f32 * 440. * std::f32::consts::TAU / hz as f32).sin());
            let mut tempo = Wsola::new(input, hz, 1, rate);
            let stop = AtomicBool::new(false);
            let mut block = Vec::new();
            let mut out = Vec::new();
            loop {
                tempo.emit(&mut block, &stop);
                if block.is_empty() {
                    break;
                }
                out.extend_from_slice(&block);
            }
            assert_eq!(
                out.len(),
                (frames as u64 * 4).div_ceil(rate.quarters()) as usize
            );
            let body = &out[3000..out.len() - 3000];
            let crossings = body
                .windows(2)
                .filter(|pair| pair[0] <= 0. && pair[1] > 0.)
                .count();
            let pitch = crossings as f32 * hz as f32 / body.len() as f32;
            assert!((pitch - 440.).abs() < 3., "{rate:?} {pitch}");
        }
    }
}
