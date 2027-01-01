use std::fmt;
use std::ops::Range;

use crate::{Format, level_size};

const MAGIC: &[u8; 4] = b"DDS ";
const HEADER_END: usize = 128;
const DX10_END: usize = HEADER_END + 20;
const PIXEL_FORMAT_FOURCC: u32 = 0x4;
const PIXEL_FORMAT_RGB: u32 = 0x40;
const CAPS2_CUBEMAP: u32 = 0x200;
const CAPS2_VOLUME: u32 = 0x20_0000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DdsError {
    NotDds,
    Truncated,
    Unsupported(String),
    NotFlat,
}

impl fmt::Display for DdsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotDds => write!(f, "not a DDS file"),
            Self::Truncated => write!(f, "the DDS file is shorter than its header says"),
            Self::Unsupported(format) => write!(f, "DDS pixel format {format} is not supported"),
            Self::NotFlat => write!(f, "cube, volume and array DDS files are not supported"),
        }
    }
}

impl std::error::Error for DdsError {}

pub fn is_dds(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

#[derive(Clone, Debug)]
pub struct Dds<'a> {
    pub format: Format,
    pub srgb: Option<bool>,
    pub width: u32,
    pub height: u32,
    levels: Vec<Range<usize>>,
    bytes: &'a [u8],
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

impl<'a> Dds<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, DdsError> {
        if !is_dds(bytes) {
            return Err(DdsError::NotDds);
        }
        if bytes.len() < HEADER_END {
            return Err(DdsError::Truncated);
        }
        let height = word(bytes, 12);
        let width = word(bytes, 16);
        let mip_count = word(bytes, 28).max(1);
        let pixel_flags = word(bytes, 80);
        let four_cc = &bytes[84..88];
        let caps2 = word(bytes, 112);
        if caps2 & (CAPS2_CUBEMAP | CAPS2_VOLUME) != 0 {
            return Err(DdsError::NotFlat);
        }
        if width == 0 || height == 0 {
            return Err(DdsError::Truncated);
        }
        let (format, srgb, start) = if pixel_flags & PIXEL_FORMAT_FOURCC != 0 {
            match four_cc {
                b"DXT1" => (Format::Bc1, None, HEADER_END),
                b"DXT2" | b"DXT3" => (Format::Bc2, None, HEADER_END),
                b"DXT4" | b"DXT5" => (Format::Bc3, None, HEADER_END),
                b"ATI1" | b"BC4U" => (Format::Bc4, None, HEADER_END),
                b"ATI2" | b"BC5U" => (Format::Bc5, None, HEADER_END),
                b"DX10" => {
                    if bytes.len() < DX10_END {
                        return Err(DdsError::Truncated);
                    }
                    let dimension = word(bytes, 132);
                    let misc = word(bytes, 136);
                    let array = word(bytes, 140);
                    if dimension != 3 || misc & 0x4 != 0 || array != 1 {
                        return Err(DdsError::NotFlat);
                    }
                    let (format, srgb) = dxgi(word(bytes, 128))?;
                    (format, Some(srgb), DX10_END)
                }
                other => {
                    return Err(DdsError::Unsupported(
                        String::from_utf8_lossy(other).into_owned(),
                    ));
                }
            }
        } else if pixel_flags & PIXEL_FORMAT_RGB != 0 && word(bytes, 88) == 32 {
            let alpha = pixel_flags & 1 != 0;
            match word(bytes, 92) {
                0x0000_00ff
                    if word(bytes, 96) == 0x0000_ff00 && word(bytes, 100) == 0x00ff_0000 =>
                {
                    (
                        if alpha { Format::Rgba8 } else { Format::Rgbx8 },
                        None,
                        HEADER_END,
                    )
                }
                0x00ff_0000
                    if word(bytes, 96) == 0x0000_ff00 && word(bytes, 100) == 0x0000_00ff =>
                {
                    (
                        if alpha { Format::Bgra8 } else { Format::Bgrx8 },
                        None,
                        HEADER_END,
                    )
                }
                mask => return Err(DdsError::Unsupported(format!("RGB mask {mask:#x}"))),
            }
        } else {
            return Err(DdsError::Unsupported(format!(
                "pixel flags {pixel_flags:#x}"
            )));
        };
        let mut levels = Vec::with_capacity(mip_count.min(32) as usize);
        let mut at = start;
        for level in 0..mip_count.min(32) {
            let (w, h) = level_size(width, height, level);
            let end = at
                .checked_add(format.level_bytes(w, h))
                .ok_or(DdsError::Truncated)?;
            if end > bytes.len() {
                break;
            }
            levels.push(at..end);
            at = end;
            if w == 1 && h == 1 {
                break;
            }
        }
        if levels.is_empty() {
            return Err(DdsError::Truncated);
        }
        Ok(Self {
            format,
            srgb,
            width,
            height,
            levels,
            bytes,
        })
    }

    pub fn level_count(&self) -> u32 {
        self.levels.len() as u32
    }

    pub fn level(&self, level: u32) -> &'a [u8] {
        &self.bytes[self.levels[level as usize].clone()]
    }

    pub fn level_size(&self, level: u32) -> (u32, u32) {
        level_size(self.width, self.height, level)
    }

    pub fn levels_from(&self, first: u32) -> &'a [u8] {
        let start = self.levels[first as usize].start;
        let end = self.levels.last().map_or(start, |range| range.end);
        &self.bytes[start..end]
    }

    pub fn data_range(&self) -> Range<usize> {
        let start = self.levels.first().map_or(0, |range| range.start);
        start..self.levels.last().map_or(start, |range| range.end)
    }

    pub fn level_at_most(&self, side: u32) -> u32 {
        (0..self.level_count())
            .find(|&level| {
                let (w, h) = self.level_size(level);
                w.max(h) <= side
            })
            .unwrap_or(self.level_count() - 1)
    }

    pub fn decode(&self, level: u32) -> Option<Vec<u8>> {
        let (w, h) = self.level_size(level);
        crate::decode_level(self.format, w, h, self.level(level))
    }
}

pub fn flip_dds_green(bytes: &mut [u8]) -> Result<bool, DdsError> {
    let (format, range) = {
        let dds = Dds::parse(bytes)?;
        (dds.format, dds.data_range())
    };
    Ok(crate::flip_green(format, &mut bytes[range]))
}

fn dxgi(number: u32) -> Result<(Format, bool), DdsError> {
    Ok(match number {
        28 => (Format::Rgba8, false),
        29 => (Format::Rgba8, true),
        87 => (Format::Bgra8, false),
        88 => (Format::Bgrx8, false),
        91 => (Format::Bgra8, true),
        93 => (Format::Bgrx8, true),
        70 | 71 => (Format::Bc1, false),
        72 => (Format::Bc1, true),
        73 | 74 => (Format::Bc2, false),
        75 => (Format::Bc2, true),
        76 | 77 => (Format::Bc3, false),
        78 => (Format::Bc3, true),
        79 | 80 => (Format::Bc4, false),
        82 | 83 => (Format::Bc5, false),
        94 | 95 => (Format::Bc6hUfloat, false),
        97 | 98 => (Format::Bc7, false),
        99 => (Format::Bc7, true),
        other => return Err(DdsError::Unsupported(format!("DXGI format {other}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn legacy(four_cc: &[u8; 4], width: u32, height: u32, mips: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; HEADER_END];
        bytes[..4].copy_from_slice(MAGIC);
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&height.to_le_bytes());
        bytes[16..20].copy_from_slice(&width.to_le_bytes());
        bytes[28..32].copy_from_slice(&mips.to_le_bytes());
        bytes[80..84].copy_from_slice(&PIXEL_FORMAT_FOURCC.to_le_bytes());
        bytes[84..88].copy_from_slice(four_cc);
        let block = if four_cc == b"DXT1" || four_cc == b"ATI1" {
            8
        } else {
            16
        };
        for level in 0..mips {
            let (w, h) = level_size(width, height, level);
            bytes.extend(std::iter::repeat_n(
                0,
                w.div_ceil(4) as usize * h.div_ceil(4) as usize * block,
            ));
        }
        bytes
    }

    #[test]
    fn reads_legacy_mip_chain() {
        let bytes = legacy(b"ATI2", 16, 8, 5);
        let dds = Dds::parse(&bytes).expect("parses");
        assert_eq!(dds.format, Format::Bc5);
        assert_eq!(dds.level_count(), 5);
        assert_eq!(dds.level(0).len(), 4 * 2 * 16);
        assert_eq!(dds.level_size(4), (1, 1));
        assert_eq!(dds.level_at_most(4), 2);
        assert_eq!(dds.levels_from(1).len(), (2 + 1 + 1 + 1) * 16);
    }

    #[test]
    fn truncated_mip_chain_preserves_available_levels() {
        let mut bytes = legacy(b"DXT1", 8, 8, 4);
        bytes.truncate(bytes.len() - 8);
        let dds = Dds::parse(&bytes).expect("parses");
        assert_eq!(dds.level_count(), 3);
    }

    #[test]
    fn dds_rejects_invalid_magic_and_unsupported_formats() {
        assert_eq!(Dds::parse(b"PNG").unwrap_err(), DdsError::NotDds);
        let bytes = legacy(b"ABCD", 4, 4, 1);
        assert!(matches!(Dds::parse(&bytes), Err(DdsError::Unsupported(_))));
    }

    #[test]
    fn invalid_header_counts_do_not_cause_large_allocations() {
        let mut bytes = legacy(b"DXT1", 4, 4, 1);
        bytes[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Dds::parse(&bytes).unwrap().level_count(), 1);
        bytes[12..20].fill(255);
        assert!(Dds::parse(&bytes).is_err());
        assert_eq!(level_size(4, 8, 32), (1, 1));
    }

    #[test]
    fn unused_rgbx_byte_is_opaque() {
        let mut bytes = vec![0; HEADER_END + 4];
        bytes[..4].copy_from_slice(MAGIC);
        for (at, value) in [
            (12, 1u32),
            (16, 1),
            (80, PIXEL_FORMAT_RGB),
            (88, 32),
            (92, 0x00ff_0000),
            (96, 0x0000_ff00),
            (100, 0x0000_00ff),
        ] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[HEADER_END..].copy_from_slice(&[30, 20, 10, 0]);
        let dds = Dds::parse(&bytes).unwrap();
        assert_eq!(dds.decode(0).unwrap(), [10, 20, 30, 255]);
    }
}
