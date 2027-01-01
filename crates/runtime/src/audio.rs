use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const MAX_PCM_SAMPLES: usize = 48_000 * 2 * 600;

#[derive(Clone, Debug, PartialEq)]
pub struct PcmSamples {
    pub sample_rate: u32,
    pub channels: u8,
    pub samples: Arc<[f32]>,
}

impl PcmSamples {
    pub fn duration(&self) -> f64 {
        let channels = usize::from(self.channels.max(1));
        (self.samples.len() / channels) as f64 / f64::from(self.sample_rate.max(1))
    }
}

#[derive(Debug)]
pub struct AudioStream {
    pub sample_rate: u32,
    pub channels: u8,
    pending: Mutex<PendingSamples>,
    queued: AtomicU64,
    played: AtomicU64,
    starved: AtomicU64,
}

#[derive(Debug, Default)]
struct PendingSamples {
    samples: Vec<f32>,
    clear: bool,
}

impl AudioStream {
    pub fn new(sample_rate: u32, channels: u8) -> Arc<Self> {
        Arc::new(Self {
            sample_rate: sample_rate.clamp(8_000, 192_000),
            channels: channels.clamp(1, 2),
            pending: Mutex::new(PendingSamples::default()),
            queued: AtomicU64::new(0f64.to_bits()),
            played: AtomicU64::new(0f64.to_bits()),
            starved: AtomicU64::new(0f64.to_bits()),
        })
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, PendingSamples> {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn push(&self, samples: &[f32]) -> f64 {
        let mut pending = self.pending();
        pending.samples.extend(samples.iter().map(|sample| {
            if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        }));
        let limit = self.sample_rate as usize * usize::from(self.channels) * 10;
        if pending.samples.len() > limit {
            let channels = usize::from(self.channels);
            let cut = (pending.samples.len() - limit).div_ceil(channels) * channels;
            pending.samples.drain(..cut);
        }
        drop(pending);
        self.queued_seconds()
    }

    pub fn clear(&self) {
        let mut pending = self.pending();
        pending.samples.clear();
        pending.clear = true;
        self.queued.store(0f64.to_bits(), Ordering::Relaxed);
    }

    pub fn take_pending(&self) -> Vec<f32> {
        self.take_update().1
    }

    pub fn take_update(&self) -> (bool, Vec<f32>) {
        let mut pending = self.pending();
        let count = pending.samples.len() / usize::from(self.channels) * usize::from(self.channels);
        let samples = pending.samples.drain(..count).collect();
        (std::mem::take(&mut pending.clear), samples)
    }

    pub fn report(&self, queued: f64, played: f64, starved: f64) {
        self.queued.store(queued.to_bits(), Ordering::Relaxed);
        self.played.store(played.to_bits(), Ordering::Relaxed);
        self.starved.store(starved.to_bits(), Ordering::Relaxed);
    }

    pub fn queued_seconds(&self) -> f64 {
        let waiting = self.pending().samples.len() as f64
            / (f64::from(self.sample_rate) * f64::from(self.channels));
        waiting + f64::from_bits(self.queued.load(Ordering::Relaxed))
    }

    pub fn played_seconds(&self) -> f64 {
        f64::from_bits(self.played.load(Ordering::Relaxed))
    }

    pub fn starved_seconds(&self) -> f64 {
        f64::from_bits(self.starved.load(Ordering::Relaxed))
    }
}

#[derive(Clone, Debug)]
pub struct StreamRef(pub Arc<AudioStream>);

impl PartialEq for StreamRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_pushes_preserve_partial_frames() {
        let stream = AudioStream::new(48_000, 2);
        stream.push(&[0.25]);
        assert!(stream.take_pending().is_empty());
        stream.push(&[0.5, 0.75]);
        assert_eq!(stream.take_pending(), [0.25, 0.5]);
        stream.push(&[1.0]);
        assert_eq!(stream.take_pending(), [0.75, 1.0]);
    }

    #[test]
    fn clear_notifies_mixer_and_preserves_subsequent_pushes() {
        let stream = AudioStream::new(48_000, 1);
        stream.report(2.0, 1.0, 0.0);
        stream.push(&[0.25]);
        stream.clear();
        assert_eq!(stream.queued_seconds(), 0.0);
        stream.push(&[0.5]);
        assert_eq!(stream.take_update(), (true, vec![0.5]));
        assert_eq!(stream.take_update(), (false, vec![]));
    }
}
