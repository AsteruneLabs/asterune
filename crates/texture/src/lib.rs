mod bc;
mod dds;
mod encode;
pub mod equirect;
pub mod view;
pub mod volume;

pub use bc::{decode_level, flip_green};
pub use dds::{Dds, DdsError, flip_dds_green, is_dds};
pub use encode::{Effort, dds_with_mips, encode_level, mip_chain, write_dds};

pub type Bc7Encoder = fn(u32, u32, &[u8], bool, Effort) -> Vec<u8>;

std::cfg_select! {
    all(
        feature = "bc7-encoder",
        any(target_arch = "x86_64", target_arch = "aarch64"),
        any(
            target_os = "macos",
            all(target_os = "linux", target_env = "gnu"),
            all(windows, target_env = "msvc")
        )
    ) => {
        mod bc7;
        pub const BC7_ENCODER: Option<Bc7Encoder> = Some(bc7::encode);
    }
    _ => {
        pub const BC7_ENCODER: Option<Bc7Encoder> = None;
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Format {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    Bc6hUfloat,
    Bc7,
    Rgba8,
    Bgra8,
    Rgbx8,
    Bgrx8,
}

impl Format {
    pub fn block_bytes(self) -> Option<usize> {
        match self {
            Self::Bc1 | Self::Bc4 => Some(8),
            Self::Bc2 | Self::Bc3 | Self::Bc5 | Self::Bc6hUfloat | Self::Bc7 => Some(16),
            Self::Rgba8 | Self::Bgra8 | Self::Rgbx8 | Self::Bgrx8 => None,
        }
    }

    pub fn is_compressed(self) -> bool {
        self.block_bytes().is_some()
    }

    pub fn level_bytes(self, width: u32, height: u32) -> usize {
        let (width, height) = (width.max(1) as usize, height.max(1) as usize);
        match self.block_bytes() {
            Some(block) => width
                .div_ceil(4)
                .saturating_mul(height.div_ceil(4))
                .saturating_mul(block),
            None => width.saturating_mul(height).saturating_mul(4),
        }
    }

    pub fn decodable(self) -> bool {
        !matches!(self, Self::Bc6hUfloat)
    }

    pub fn channels(self) -> u8 {
        match self {
            Self::Bc4 => 1,
            Self::Bc5 => 2,
            Self::Bc6hUfloat => 3,
            _ => 4,
        }
    }
}

pub fn level_size(width: u32, height: u32, level: u32) -> (u32, u32) {
    (
        (width.checked_shr(level).unwrap_or(0)).max(1),
        (height.checked_shr(level).unwrap_or(0)).max(1),
    )
}
