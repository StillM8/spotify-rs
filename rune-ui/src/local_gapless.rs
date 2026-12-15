//! Same-format local FLAC handoff through one Rodio source. Disk/decoder work
//! is off the mixer callback; the source moves between immutable PCM segments.
use super::{ReplayControl, ReplayFactors, apply_replay_gain};
use rodio::{Decoder, Source, source::SeekError};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

// Bound each prepared track before allocating. 16-bit PCM is compact, and
// longer or higher-rate files transparently use ordinary playback.
const MAX_PCM_BYTES: usize = 48 * 1024 * 1024;
const UNARMED: u8 = 0;
const CLAIMED: u8 = 1;
const CANCELLED: u8 = 2;

enum Samples {
    S16(Vec<i16>),
    F32(Vec<f32>),
}

impl Samples {
    fn get(&self, index: usize) -> Option<f32> {
        match self {
            Self::S16(samples) => samples.get(index).map(|x| f32::from(*x) / 32768.),
            Self::F32(samples) => samples.get(index).copied(),
        }
    }
}

struct Link {
    epoch: u64,
    next: Arc<Segment>,
}

pub(super) struct Segment {
    samples: Samples,
    replay_factors: ReplayFactors,
    len: usize,
    pub rate: u32,
    pub channels: u16,
    cursor: AtomicUsize,
    claim: AtomicU8,
    // Each prepared successor is consumed at most once. Invalidated links
    // cannot be reused; that particular boundary falls back ordinarily.
    next: OnceLock<Link>,
}

impl Segment {
    pub fn duration(&self) -> Duration {
        self.position_for(self.len)
    }

    pub fn position(&self) -> Duration {
        self.position_for(self.cursor.load(Ordering::Acquire))
    }

    fn position_for(&self, sample: usize) -> Duration {
        let frames = sample as u64 / u64::from(self.channels);
        Duration::from_nanos(frames * 1_000_000_000 / u64::from(self.rate))
    }

    fn sample_for(&self, position: Duration) -> usize {
        let frames = self.len / usize::from(self.channels);
        let requested = position.as_nanos().saturating_mul(u128::from(self.rate)) / 1_000_000_000;
        (requested.min(frames as u128) as usize) * usize::from(self.channels)
    }

    pub fn started(&self) -> bool {
        self.cursor.load(Ordering::Acquire) != 0
    }

    /// If the callback has already claimed the first sample, it is guaranteed
    /// to supply it in that iteration; bind the published cursor before
    /// applying any seek or queue mutation. Otherwise cancel the branch.
    pub fn cancel_or_claimed(&self) -> bool {
        self.claim
            .compare_exchange(UNARMED, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            == Err(CLAIMED)
    }

    pub fn occupied(&self) -> bool {
        self.next.get().is_some()
    }

    pub fn link(&self, next: Arc<Segment>, epoch: u64) -> bool {
        self.rate == next.rate
            && self.channels == next.channels
            && self.next.set(Link { epoch, next }).is_ok()
    }
}

pub(super) fn prepare(
    path: &Path,
    epoch: &AtomicU64,
    expected: u64,
    deadline: Instant,
) -> Option<Arc<Segment>> {
    if !path.metadata().ok()?.is_file() || epoch.load(Ordering::Acquire) != expected {
        return None;
    }
    let mut file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut header = [0; 42];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"fLaC" || header[4] & 0x7f != 0 || header[5..8] != [0, 0, 34] {
        return None;
    }
    let packed = u64::from_be_bytes(header[18..26].try_into().ok()?);
    let rate = (packed >> 44) as u32;
    let channels = (((packed >> 41) & 7) + 1) as u16;
    let bits = ((packed >> 36) & 31) + 1;
    let frames = usize::try_from(packed & ((1 << 36) - 1)).ok()?;
    if !(1..=192_000).contains(&rate) || !(1..=2).contains(&channels) || frames == 0 {
        return None;
    }
    let len = frames.checked_mul(usize::from(channels))?;
    if len > MAX_PCM_BYTES / if bits <= 16 { 2 } else { 4 } {
        return None;
    }
    // The parser rewinds/restores the same descriptor; tags and decoded
    // samples cannot come from separately reopened versions of the file.
    let replay_factors = ReplayFactors::from_file(&mut file);
    file.rewind().ok()?;
    let mut decoder = Decoder::try_from(file).ok()?;
    if decoder.sample_rate() != rate || decoder.channels() != channels {
        return None;
    }
    let mut samples = if bits <= 16 {
        let mut data = Vec::new();
        data.try_reserve_exact(len).ok()?;
        Samples::S16(data)
    } else {
        let mut data = Vec::new();
        data.try_reserve_exact(len).ok()?;
        Samples::F32(data)
    };
    for i in 0..len {
        if i % 4096 == 0
            && (epoch.load(Ordering::Acquire) != expected || Instant::now() >= deadline)
        {
            return None;
        }
        let sample = decoder.next()?;
        if !sample.is_finite() || !(-1. ..=1.).contains(&sample) {
            return None;
        }
        match &mut samples {
            Samples::S16(data) => data.push((sample * 32768.) as i16),
            Samples::F32(data) => data.push(sample),
        }
    }
    if decoder.next().is_some() || epoch.load(Ordering::Acquire) != expected {
        return None;
    }
    Some(Arc::new(Segment {
        samples,
        replay_factors,
        len,
        rate,
        channels,
        cursor: AtomicUsize::new(0),
        claim: AtomicU8::new(UNARMED),
        next: OnceLock::new(),
    }))
}

/// A continuous device source: same channel configuration and resampling
/// phase across the boundary. No queue mutex, disk I/O, decode, silence or
/// overlap is introduced at an accepted handoff.
pub(super) struct Continuous {
    segment: Arc<Segment>,
    index: usize,
    terminal: bool,
    epoch: Arc<AtomicU64>,
    replay_gain: ReplayControl,
    gain: Option<f32>,
}

impl Continuous {
    pub fn new(
        segment: Arc<Segment>,
        position: Duration,
        epoch: Arc<AtomicU64>,
        replay_gain: ReplayControl,
    ) -> Self {
        let index = segment.sample_for(position);
        segment.cursor.store(index, Ordering::Release);
        Self {
            segment,
            index,
            epoch,
            terminal: false,
            replay_gain,
            gain: None,
        }
    }
}

impl Iterator for Continuous {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.terminal {
            return None;
        }
        if self.index == self.segment.len {
            if let Some(link) = self.segment.next.get()
                && self.epoch.load(Ordering::Acquire) == link.epoch
                && link
                    .next
                    .claim
                    .compare_exchange(UNARMED, CLAIMED, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                self.segment = Arc::clone(&link.next);
                self.index = 0;
                self.gain = None;
            } else {
                self.terminal = true;
                return None;
            }
        }
        let sample = self.segment.samples.get(self.index)?;
        self.index += 1;
        self.segment.cursor.store(self.index, Ordering::Release);
        let gain = *self
            .gain
            .get_or_insert_with(|| self.replay_gain.factor(self.segment.replay_factors));
        Some(apply_replay_gain(sample, gain))
    }
}

impl Source for Continuous {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.segment.channels
    }
    fn sample_rate(&self) -> u32 {
        self.segment.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
    fn try_seek(&mut self, position: Duration) -> Result<(), SeekError> {
        self.index = self.segment.sample_for(position);
        self.segment.cursor.store(self.index, Ordering::Release);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(samples: Vec<i16>, channels: u16) -> Arc<Segment> {
        Arc::new(Segment {
            len: samples.len(),
            samples: Samples::S16(samples),
            replay_factors: ReplayFactors::default(),
            rate: 48_000,
            channels,
            cursor: AtomicUsize::new(0),
            claim: AtomicU8::new(UNARMED),
            next: OnceLock::new(),
        })
    }

    fn pcm(sample: i16) -> f32 {
        f32::from(sample) / 32768.
    }

    #[test]
    fn exact_boundary_acknowledges_first_real_sample_and_preserves_intentional_zero() {
        let a = segment(vec![123, -124, 125, -126], 2);
        let b = segment(vec![0, 0, 321, -322], 2);
        let epoch = Arc::new(AtomicU64::new(7));
        assert!(a.link(b.clone(), 7));
        let mut source = Continuous::new(a, Duration::ZERO, epoch, ReplayControl::default());
        assert_eq!(
            source.by_ref().take(4).collect::<Vec<_>>(),
            [123, -124, 125, -126].map(pcm)
        );
        assert!(!b.started());
        assert_eq!(source.next(), Some(0.));
        assert!(b.started());
        assert_eq!(source.collect::<Vec<_>>(), [0, 321, -322].map(pcm));
    }

    #[test]
    fn cancellation_linearizes_against_first_sample_claim() {
        let epoch = Arc::new(AtomicU64::new(1));
        let a = segment(vec![1], 1);
        let b = segment(vec![2], 1);
        assert!(a.link(b.clone(), 1));
        let mut source =
            Continuous::new(a, Duration::ZERO, epoch.clone(), ReplayControl::default());
        assert_eq!(source.next(), Some(pcm(1)));
        assert!(!b.cancel_or_claimed());
        assert_eq!(source.next(), None);
        assert!(!b.started());

        let a = segment(vec![3], 1);
        let b = segment(vec![4], 1);
        assert!(a.link(b.clone(), 1));
        let mut source = Continuous::new(a, Duration::ZERO, epoch, ReplayControl::default());
        assert_eq!(source.next(), Some(pcm(3)));
        assert_eq!(source.next(), Some(pcm(4)));
        assert!(b.cancel_or_claimed());
        assert!(b.started());
    }

    #[test]
    fn prepared_successor_latches_mode_on_its_first_sample_without_a_live_jump() {
        use crate::replay_gain::Mode;
        let mut a = segment(vec![1000, 2000], 1);
        Arc::get_mut(&mut a).unwrap().replay_factors = ReplayFactors {
            track: 0.5,
            album: 0.125,
        };
        let mut b = segment(vec![4000, 8000], 1);
        Arc::get_mut(&mut b).unwrap().replay_factors = ReplayFactors {
            track: 0.875,
            album: 0.25,
        };
        assert!(a.link(b, 1));
        let control = ReplayControl::default();
        control.set(Mode::Track);
        let mut source = Continuous::new(
            a,
            Duration::ZERO,
            Arc::new(AtomicU64::new(1)),
            control.clone(),
        );
        assert_eq!(source.next(), Some(pcm(500)));
        control.set(Mode::Album);
        assert_eq!(source.next(), Some(pcm(1000))); // A keeps Track factor
        assert_eq!(source.next(), Some(pcm(1000))); // first B sample uses Album factor
        control.set(Mode::Off);
        assert_eq!(source.next(), Some(pcm(2000))); // B keeps Album factor after setting change
        assert_eq!(source.next(), None);
    }

    #[test]
    fn stale_link_cannot_emit_and_unsupported_layout_is_not_armed() {
        let a = segment(vec![4, 5], 1);
        let b = segment(vec![6, 7], 1);
        assert!(!a.link(segment(vec![8, 9], 2), 1));
        assert!(a.link(b.clone(), 1));
        let epoch = Arc::new(AtomicU64::new(1));
        let mut source =
            Continuous::new(a, Duration::ZERO, epoch.clone(), ReplayControl::default());
        assert_eq!(source.next(), Some(pcm(4)));
        epoch.store(2, Ordering::Release);
        assert_eq!(source.next(), Some(pcm(5)));
        assert_eq!(source.next(), None);
        assert!(!b.started());
    }
}
