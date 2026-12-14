//! Streaming local EQ. Samples are processed after decode, before Rodio's device mixer.
//! Native device conversion or resampling is separate from this filter stage.

use rodio::{Source, source::SeekError};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum EqPreset {
    #[default]
    Flat,
    Warm,
    Bright,
    Vocal,
}

impl EqPreset {
    fn gains(self) -> [f64; 3] {
        match self {
            Self::Flat => [0.; 3],
            Self::Warm => [3., -0.75, -2.],
            Self::Bright => [-1.5, 0.5, 3.],
            Self::Vocal => [-3., 3., 1.5],
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct EqControl(Arc<AtomicU8>);

const BYPASS_FLAC: u8 = 0b100;

impl EqControl {
    pub(super) fn set(&self, preset: EqPreset, bypass_flac: bool) {
        let bits = preset as u8 | if bypass_flac { BYPASS_FLAC } else { 0 };
        self.0.store(bits, Ordering::Relaxed);
    }

    fn effective(&self, is_flac: bool) -> (EqPreset, bool) {
        let bits = self.0.load(Ordering::Relaxed);
        if is_flac && bits & BYPASS_FLAC != 0 {
            return (EqPreset::Flat, true);
        }
        let preset = match bits & 0b11 {
            1 => EqPreset::Warm,
            2 => EqPreset::Bright,
            3 => EqPreset::Vocal,
            _ => EqPreset::Flat,
        };
        (preset, false)
    }
}

#[derive(Clone, Copy, Default)]
struct History {
    z1: f32,
    z2: f32,
}

#[derive(Clone, Copy)]
struct Coeff {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

#[derive(Clone, Copy)]
enum Band {
    Low,
    Mid,
    High,
}

impl Coeff {
    // RBJ biquad low shelf, peaking mid and high shelf at slope 1 / mid Q 0.8.
    fn design(band: Band, hz: f64, db: f64, fs: u32) -> Self {
        let fs = f64::from(fs.max(1));
        let w = std::f64::consts::TAU * hz.min(fs * 0.44) / fs;
        let (sin, c) = w.sin_cos();
        let a = 10_f64.powf(db / 40.);
        let plus = a + 1.;
        let minus = a - 1.;
        let t = std::f64::consts::SQRT_2 * a.sqrt() * sin;
        let [b0, b1, b2, a0, a1, a2] = match band {
            Band::Low => [
                a * (plus - minus * c + t),
                2. * a * (minus - plus * c),
                a * (plus - minus * c - t),
                plus + minus * c + t,
                -2. * (minus + plus * c),
                plus + minus * c - t,
            ],
            Band::Mid => {
                let alpha = sin / (2. * 0.8);
                [
                    1. + alpha * a,
                    -2. * c,
                    1. - alpha * a,
                    1. + alpha / a,
                    -2. * c,
                    1. - alpha / a,
                ]
            }
            Band::High => [
                a * (plus + minus * c + t),
                -2. * a * (minus + plus * c),
                a * (plus + minus * c - t),
                plus - minus * c + t,
                2. * (minus - plus * c),
                plus - minus * c - t,
            ],
        };
        Self {
            b0: (b0 / a0) as f32,
            b1: (b1 / a0) as f32,
            b2: (b2 / a0) as f32,
            a1: (a1 / a0) as f32,
            a2: (a2 / a0) as f32,
        }
    }

    fn sample(self, state: &mut History, x: f32) -> f32 {
        let y = self.b0 * x + state.z1;
        state.z1 = flush_small(self.b1 * x - self.a1 * y + state.z2);
        state.z2 = flush_small(self.b2 * x - self.a2 * y);
        y
    }
}

fn flush_small(x: f32) -> f32 {
    // Discard only tiny filter residues to avoid denormal slowdowns.
    if x.abs() < 1e-20 { 0. } else { x }
}

// Native MP3 has at most two channels and native FLAC at most eight.
const MAX_CHANNELS: usize = 8;

struct Filter {
    band: [Coeff; 3],
    phase: [[History; 3]; MAX_CHANNELS],
    preamp: f32,
}

impl Filter {
    fn for_preset(preset: EqPreset, sample_rate: u32) -> Option<Self> {
        if preset == EqPreset::Flat {
            return None;
        }
        let gains = preset.gains();
        // The sum of positive gains is conservative headroom for the cascaded filters.
        let headroom = gains.into_iter().map(|g| g.max(0.)).sum::<f64>() + 0.5;
        Some(Self {
            band: [
                Coeff::design(Band::Low, 160., gains[0], sample_rate),
                Coeff::design(Band::Mid, 1_350., gains[1], sample_rate),
                Coeff::design(Band::High, 4_600., gains[2], sample_rate),
            ],
            phase: [[History::default(); 3]; MAX_CHANNELS],
            preamp: 10_f64.powf(-headroom / 20.) as f32,
        })
    }

    fn sample(&mut self, channel: usize, input: f32) -> f32 {
        let Some(history) = self.phase.get_mut(channel) else {
            return input;
        };
        let mut sample = input * self.preamp;
        for (coef, h) in self.band.iter().zip(history) {
            sample = coef.sample(h, sample);
        }
        sample.clamp(-1., 1.)
    }
}

pub(super) struct Equalized<S> {
    source: S,
    controls: EqControl,
    is_flac: bool,
    channels: usize,
    sample_rate: u32,
    channel: usize,
    preset: EqPreset,
    exact_bypass: bool,
    active: Option<Filter>,
    prev: Option<Filter>,
    fade_frames: u32,
    fade_total: u32,
}

impl<S: Source> Equalized<S> {
    pub(super) fn new(source: S, controls: EqControl, is_flac: bool) -> Self {
        let (preset, exact_bypass) = controls.effective(is_flac);
        let sample_rate = source.sample_rate();
        let channels = usize::from(source.channels()).max(1);
        Self {
            source,
            controls,
            is_flac,
            channels,
            sample_rate,
            channel: 0,
            preset,
            exact_bypass,
            active: Filter::for_preset(preset, sample_rate),
            prev: None,
            fade_frames: 0,
            fade_total: 0,
        }
    }

    fn sync_frame(&mut self) {
        let (preset, exact_bypass) = self.controls.effective(self.is_flac);
        let fs = self.source.sample_rate();
        let channels = usize::from(self.source.channels()).max(1);
        let format_changed = fs != self.sample_rate || channels != self.channels;
        if format_changed || (exact_bypass && !self.exact_bypass) {
            self.sample_rate = fs;
            self.channels = channels;
            self.prev = None;
            self.active = Filter::for_preset(preset, fs);
            self.fade_frames = 0;
        } else if !exact_bypass && self.preset != preset {
            // Crossfade for a few milliseconds rather than hard-switching presets.
            self.prev = self.active.take();
            self.active = Filter::for_preset(preset, fs);
            self.fade_total = (fs / 180).max(1);
            self.fade_frames = self.fade_total;
        }
        self.preset = preset;
        self.exact_bypass = exact_bypass;
    }

    fn reset_after_seek(&mut self) {
        let (preset, exact_bypass) = self.controls.effective(self.is_flac);
        self.sample_rate = self.source.sample_rate();
        self.channels = usize::from(self.source.channels()).max(1);
        self.channel = 0;
        self.preset = preset;
        self.exact_bypass = exact_bypass;
        self.active = Filter::for_preset(preset, self.sample_rate);
        self.prev = None;
        self.fade_frames = 0;
    }
}

impl<S: Source> Iterator for Equalized<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        // Take the sample first: a decoder can announce a new format as it enters a span.
        let raw = self.source.next()?;
        if self.channel == 0 {
            self.sync_frame();
        }
        let eq = self
            .active
            .as_mut()
            .map_or(raw, |filter| filter.sample(self.channel, raw));
        let mixed = if self.fade_frames != 0 && !self.exact_bypass {
            let previous = self
                .prev
                .as_mut()
                .map_or(raw, |filter| filter.sample(self.channel, raw));
            let old_amount = self.fade_frames as f32 / self.fade_total as f32;
            previous * old_amount + eq * (1. - old_amount)
        } else {
            eq
        };
        self.channel += 1;
        if self.channel >= self.channels {
            self.channel = 0;
            if self.fade_frames != 0 {
                self.fade_frames -= 1;
                if self.fade_frames == 0 {
                    self.prev = None;
                }
            }
        }
        Some(mixed)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.source.size_hint()
    }
}

impl<S: Source> Source for Equalized<S> {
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

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.source.try_seek(pos)?;
        self.reset_after_seek();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    const RATE: u32 = 48_000;

    struct Seekable {
        input: Vec<f32>,
        cursor: usize,
    }

    impl Iterator for Seekable {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            let sample = self.input.get(self.cursor).copied()?;
            self.cursor += 1;
            Some(sample)
        }
    }

    impl Source for Seekable {
        fn current_span_len(&self) -> Option<usize> {
            Some(self.input.len() - self.cursor)
        }

        fn channels(&self) -> u16 {
            2
        }

        fn sample_rate(&self) -> u32 {
            RATE
        }

        fn total_duration(&self) -> Option<Duration> {
            Some(Duration::from_secs_f64(
                self.input.len() as f64 / f64::from(2 * RATE),
            ))
        }

        fn try_seek(&mut self, position: Duration) -> Result<(), SeekError> {
            self.cursor =
                ((position.as_secs_f64() * f64::from(RATE)) as usize * 2).min(self.input.len());
            Ok(())
        }
    }

    fn sine(hz: f32, count: usize) -> Vec<f32> {
        (0..count)
            .map(|i| 0.25 * (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin())
            .collect()
    }

    fn tail_power(preset: EqPreset, hz: f32) -> f32 {
        let samples = sine(hz, 16_000);
        let controls = EqControl::default();
        controls.set(preset, false);
        let out = Equalized::new(SamplesBuffer::new(1, RATE, samples), controls, false);
        out.skip(8_000).map(|x| x * x).sum::<f32>() / 8_000.
    }

    #[test]
    fn presets_have_distinct_low_mid_high_response() {
        assert!(tail_power(EqPreset::Warm, 70.) > 2. * tail_power(EqPreset::Warm, 9_000.));
        assert!(tail_power(EqPreset::Bright, 9_000.) > 2. * tail_power(EqPreset::Bright, 70.));
        assert!(tail_power(EqPreset::Vocal, 1_350.) > 2. * tail_power(EqPreset::Vocal, 70.));
    }

    #[test]
    fn flat_and_flac_bypass_preserve_exact_decoded_sample_bits() {
        let samples = vec![0.125, -0.0, -0.875, 0.399, 0.001, -0.2];
        let controls = EqControl::default();
        for (preset, bypass, flac) in [
            (EqPreset::Flat, false, false),
            (EqPreset::Bright, true, true),
        ] {
            controls.set(preset, bypass);
            let out = Equalized::new(
                SamplesBuffer::new(2, RATE, samples.clone()),
                controls.clone(),
                flac,
            );
            assert_eq!(
                out.map(f32::to_bits).collect::<Vec<_>>(),
                samples
                    .iter()
                    .copied()
                    .map(f32::to_bits)
                    .collect::<Vec<_>>(),
            );
        }
        let out = Equalized::new(
            SamplesBuffer::new(2, RATE, samples.clone()),
            controls,
            false,
        );
        assert_ne!(out.collect::<Vec<_>>(), samples);
    }

    #[test]
    fn live_changes_and_seek_reset_keep_stereo_channels_independent() {
        let controls = EqControl::default();
        let input = sine(440., 4_000)
            .into_iter()
            .flat_map(|x| [x, 0.])
            .collect::<Vec<_>>();
        let mut out = Equalized::new(
            Seekable {
                input: input.clone(),
                cursor: 0,
            },
            controls.clone(),
            true,
        );
        controls.set(EqPreset::Vocal, false);
        for frame in out.by_ref().take(2_000).collect::<Vec<_>>().chunks_exact(2) {
            assert_eq!(frame[1], 0.);
            assert!(frame[0].is_finite());
        }
        controls.set(EqPreset::Bright, true);
        assert_eq!(out.next().unwrap().to_bits(), input[2_000].to_bits());
        out.try_seek(Duration::ZERO).unwrap();
        assert_eq!(out.next().unwrap().to_bits(), input[0].to_bits());
    }
}
