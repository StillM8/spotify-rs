//! Fixed-capacity, single-producer/single-consumer PCM bridge.
//! Positions are counted in real frames; a consumer pads underruns separately.
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
};

struct Ring {
    data: Box<[AtomicU32]>,
    channels: usize,
    capacity: usize,
    write: AtomicUsize,
    read: AtomicUsize,
    cancelled: AtomicBool,
    finished: AtomicBool,
}

// No Clone: there must be exactly one writer and one reader.
pub struct Producer(Arc<Ring>);
pub struct Consumer(Arc<Ring>);

pub fn bridge(channels: usize, frames: usize) -> Option<(Producer, Consumer)> {
    if !(1..=8).contains(&channels) || !(2..=32768).contains(&frames) || !frames.is_power_of_two() {
        return None;
    }
    let ring = Arc::new(Ring {
        data: (0..frames * channels).map(|_| AtomicU32::new(0)).collect(),
        channels,
        capacity: frames,
        write: AtomicUsize::new(0),
        read: AtomicUsize::new(0),
        cancelled: AtomicBool::new(false),
        finished: AtomicBool::new(false),
    });
    Some((Producer(Arc::clone(&ring)), Consumer(ring)))
}

impl Producer {
    /// Copy as many whole frames as fit, without waiting. A return value of 0
    /// means backpressure or closure; the producer must check cancellation.
    pub fn push(&mut self, audio: &[f32]) -> usize {
        let ring = &self.0;
        if audio.len() % ring.channels != 0 || self.cancelled() {
            return 0;
        }
        let write = ring.write.load(Ordering::Relaxed);
        let read = ring.read.load(Ordering::Acquire);
        let count = (audio.len() / ring.channels).min(ring.capacity - write.wrapping_sub(read));
        for frame in 0..count {
            let index = (write.wrapping_add(frame) & (ring.capacity - 1)) * ring.channels;
            for channel in 0..ring.channels {
                ring.data[index + channel].store(
                    audio[frame * ring.channels + channel].to_bits(),
                    Ordering::Relaxed,
                );
            }
        }
        ring.write
            .store(write.wrapping_add(count), Ordering::Release);
        count
    }

    pub fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    pub fn finish(self) {
        self.0.finished.store(true, Ordering::Release);
    }
}

impl Consumer {
    /// Wait for a small lead before initial playback or after an underrun,
    /// without holding a short final buffer hostage when the producer ends.
    pub(crate) fn ready(&self, min_frames: usize) -> bool {
        let ring = &self.0;
        ring.finished.load(Ordering::Acquire)
            || ring
                .write
                .load(Ordering::Acquire)
                .wrapping_sub(ring.read.load(Ordering::Relaxed))
                >= min_frames.min(ring.capacity / 2)
    }

    /// Copy only real frames into a caller-provided frame-aligned slice;
    /// counter/clock advancement is exactly the returned frame count.
    pub fn pop(&mut self, output: &mut [f32]) -> usize {
        let ring = &self.0;
        if output.len() % ring.channels != 0 || ring.cancelled.load(Ordering::Acquire) {
            return 0;
        }
        let read = ring.read.load(Ordering::Relaxed);
        let write = ring.write.load(Ordering::Acquire);
        let count = (output.len() / ring.channels).min(write.wrapping_sub(read));
        for frame in 0..count {
            let index = (read.wrapping_add(frame) & (ring.capacity - 1)) * ring.channels;
            for channel in 0..ring.channels {
                output[frame * ring.channels + channel] =
                    f32::from_bits(ring.data[index + channel].load(Ordering::Relaxed));
            }
        }
        ring.read.store(read.wrapping_add(count), Ordering::Release);
        count
    }

    pub fn drained(&self) -> bool {
        let ring = &self.0;
        ring.finished.load(Ordering::Acquire)
            && ring.read.load(Ordering::Relaxed) == ring.write.load(Ordering::Acquire)
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        self.0.cancelled.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_frames_wrap_and_underrun_is_not_eof() {
        assert!(bridge(0, 2).is_none());
        assert!(bridge(2, 3).is_none());
        let (mut producer, mut consumer) = bridge(2, 2).unwrap();
        let mut output = [0.; 4];
        assert_eq!(consumer.pop(&mut output), 0);
        assert!(!consumer.drained());
        assert_eq!(producer.push(&[999.]), 0);
        assert_eq!(producer.push(&[1., 2., 3., 4., 5., 6.]), 2);
        assert_eq!(producer.push(&[5., 6.]), 0);
        assert_eq!(consumer.pop(&mut output[..2]), 1);
        assert_eq!(&output[..2], &[1., 2.]);
        assert_eq!(producer.push(&[5., 6.]), 1);
        producer.finish();
        assert!(!consumer.drained());
        assert_eq!(consumer.pop(&mut output), 2);
        assert_eq!(output, [3., 4., 5., 6.]);
        assert!(consumer.drained());
    }

    #[test]
    fn consumer_drop_signals_stop_even_when_ring_is_full() {
        let (mut producer, consumer) = bridge(1, 2).unwrap();
        assert_eq!(producer.push(&[1., 2.]), 2);
        drop(consumer);
        assert!(producer.cancelled());
        assert_eq!(producer.push(&[3.]), 0);
    }

    #[test]
    fn concurrent_frames_are_never_torn_or_reordered() {
        let (mut producer, mut consumer) = bridge(2, 64).unwrap();
        let writer = std::thread::spawn(move || {
            for sample in 1..=100_000 {
                let value = sample as f32;
                while producer.push(&[value, -value]) == 0 {
                    assert!(!producer.cancelled());
                    std::thread::yield_now();
                }
            }
            producer.finish();
        });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut read = 0;
        let mut frame = [0.; 2];
        while !consumer.drained() {
            if consumer.pop(&mut frame) != 0 {
                read += 1;
                assert_eq!(frame, [read as f32, -(read as f32)]);
            }
            assert!(
                std::time::Instant::now() < until,
                "PCM bridge did not drain"
            );
        }
        assert_eq!(read, 100_000);
        writer.join().unwrap();
    }
}
