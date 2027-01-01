use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use asterune_game_core::embed::{EmbedConfig, FrameChannel, clock_nanos};
use asterune_platform::time::{Duration, Instant};

use crate::render::FrameSink;

const DEFAULT_INTERVAL: Duration = Duration::from_nanos(16_666_667);

const TAKE_MARGIN: u64 = 1_500_000;

const LATENCY_FRAMES: usize = 32;

const LATENCY_PERCENTILE: usize = 95;

pub(super) struct Frames {
    channel: FrameChannel,
    latency: Arc<AtomicU64>,
    ideal: std::cell::Cell<Option<i128>>,
}

impl Frames {
    pub(super) const OFFSCREEN: bool = true;

    pub(super) fn open(config: &EmbedConfig) -> std::io::Result<(Self, Option<FrameSink>)> {
        let channel = FrameChannel::open(&config.frames)?;
        let writer = FrameChannel::open(&config.frames)?;
        let latency = Arc::new(AtomicU64::new(0));
        let sink = frame_sink(writer, Arc::clone(&latency));
        let frames = Self {
            channel,
            latency,
            ideal: std::cell::Cell::new(None),
        };
        Ok((frames, Some(sink)))
    }

    pub(super) fn max_pixels(&self) -> usize {
        self.channel.max_pixels()
    }

    pub(super) fn interval(&self) -> Option<Duration> {
        Some(self.channel.interval().unwrap_or(DEFAULT_INTERVAL))
    }

    pub(super) fn next_frame(&self, frame_start: Instant, interval: Duration) -> Option<Instant> {
        let take = i128::from(self.channel.next_take()?);
        let now = i128::from(clock_nanos());
        let every = self
            .channel
            .interval()
            .unwrap_or(DEFAULT_INTERVAL)
            .as_nanos() as i128;
        let spacing = (interval.as_nanos() as i128).max(every);
        if every <= 0 || take + 4 * every < now {
            return None;
        }
        let lead = i128::from(self.latency.load(Ordering::Relaxed) + TAKE_MARGIN);
        let ideal = next_ideal(self.ideal.get(), now, spacing, every);
        self.ideal.set(Some(ideal));
        let start = aligned_start(now, ideal, take, every, lead);
        Some(frame_start + Duration::from_nanos((start - now).max(0) as u64))
    }
}

fn next_ideal(previous: Option<i128>, now: i128, spacing: i128, every: i128) -> i128 {
    match previous {
        Some(previous) => (previous + spacing).max(now + spacing - every),
        None => now + spacing,
    }
}

fn aligned_start(now: i128, ideal: i128, take: i128, every: i128, lead: i128) -> i128 {
    let earliest = (ideal - every / 2).max(now + every / 2);
    let mut start = take - lead;
    start += (earliest - start).div_euclid(every) * every;
    if start < earliest {
        start += every;
    }
    start
}

fn frame_sink(mut channel: FrameChannel, latency: Arc<AtomicU64>) -> FrameSink {
    let mut frames = 0u64;
    let mut recent = [0u64; LATENCY_FRAMES];
    Box::new(move |frame| {
        if !channel.write_rows(
            frame.width,
            frame.height,
            frame.stamp,
            frame.rows,
            frame.stride,
        ) {
            return;
        }
        recent[frames as usize % LATENCY_FRAMES] = clock_nanos().saturating_sub(frame.stamp);
        frames += 1;
        let mut sorted = recent;
        let known = &mut sorted[..(frames as usize).min(LATENCY_FRAMES)];
        known.sort_unstable();
        latency.store(
            known[(known.len() * LATENCY_PERCENTILE / 100).min(known.len() - 1)],
            Ordering::Relaxed,
        );
        if frames == 1 {
            tracing::info!("Embedded in Studio's viewport: first frame handed over");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{aligned_start, next_ideal};

    #[test]
    fn frame_start_targets_studio_read_deadline() {
        const MS: i128 = 1_000_000;
        let every = 16 * MS;
        let start = aligned_start(90 * MS, 90 * MS + every, 100 * MS, every, 10 * MS);
        assert_eq!(start, 106 * MS, "ready at 116, the take after next");
        let later = aligned_start(
            90 * MS,
            90 * MS + every,
            100 * MS - 5 * every,
            every,
            10 * MS,
        );
        assert_eq!(later, start);
        let ahead = aligned_start(
            90 * MS,
            90 * MS + every,
            100 * MS + 5 * every,
            every,
            10 * MS,
        );
        assert_eq!(ahead, start);
        let slow = aligned_start(90 * MS, 90 * MS + every, 100 * MS, every, 30 * MS);
        assert!(slow >= 90 * MS + every / 2);
        assert_eq!((slow + 30 * MS - 100 * MS).rem_euclid(every), 0);
        let capped = aligned_start(90 * MS, 90 * MS + 2 * every, 100 * MS, every, 10 * MS);
        assert!(capped >= 90 * MS + 2 * every - every / 2);
        assert_eq!((capped + 10 * MS - 100 * MS).rem_euclid(every), 0);
    }

    #[test]
    fn frame_rate_cap_holds_below_studio_rate() {
        const MS: i128 = 1_000_000;
        let every = 1_000 * MS / 144;
        let spacing = 1_000 * MS / 120;
        let (mut now, mut ideal, mut frames) = (0, None, 0);
        while now < 1_000 * MS {
            let next = next_ideal(ideal, now, spacing, every);
            ideal = Some(next);
            let start = aligned_start(now, next, 0, every, 0);
            assert!(start - now >= every / 2, "one frame a take at most");
            now = start;
            frames += 1;
        }
        assert!((118..=121).contains(&frames), "{frames} frames in a second");
    }
}
