use asterune_game_core::embed::EmbedConfig;
use asterune_platform::time::{Duration, Instant};

use crate::render::FrameSink;

pub(super) struct Frames;

impl Frames {
    pub(super) const OFFSCREEN: bool = false;

    pub(super) fn open(_config: &EmbedConfig) -> std::io::Result<(Self, Option<FrameSink>)> {
        Ok((Self, None))
    }

    pub(super) fn max_pixels(&self) -> usize {
        0
    }

    pub(super) fn interval(&self) -> Option<Duration> {
        None
    }

    pub(super) fn next_frame(&self, _frame_start: Instant, _interval: Duration) -> Option<Instant> {
        None
    }
}
