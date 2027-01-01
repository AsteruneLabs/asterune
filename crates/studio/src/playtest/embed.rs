use asterune_platform::time::Duration;

#[cfg(not(target_family = "wasm"))]
mod channel;
#[cfg(target_family = "wasm")]
mod page;

#[cfg(not(target_family = "wasm"))]
pub(super) use channel::EmbedView;
#[cfg(target_family = "wasm")]
pub(super) use page::{EmbedView, show_frame};

const PICTURE_BASE: u64 = u64::MAX - (1 << 20);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EmbedSize {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

pub(super) const HIDDEN_INTERVAL: Duration = Duration::from_millis(50);
