pub const MAX_VOLUME_EDGE: u32 = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DensityVolume {
    pub size: [u32; 3],
    pub density: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VolumeError {
    NotKtx2,
    Truncated,
    NotVolume,
    UnsupportedFormat(u32),
    UnsupportedSupercompression(u32),
    TooLarge([u32; 3]),
    Zstd(String),
    NotAnAtlas { width: u32, height: u32 },
}

impl std::fmt::Display for VolumeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotKtx2 => write!(formatter, "not a KTX2 file"),
            Self::Truncated => write!(formatter, "the KTX2 file ends early"),
            Self::NotVolume => write!(
                formatter,
                "the KTX2 file holds a 2D texture, not a 3D one (export it with a depth)"
            ),
            Self::UnsupportedFormat(format) => write!(
                formatter,
                "KTX2 format {format} is not read: use R8, RG8, RGBA8, BGRA8, R16F, RGBA16F, R32F or RGBA32F"
            ),
            Self::UnsupportedSupercompression(scheme) => write!(
                formatter,
                "KTX2 supercompression {scheme} is not read: save it uncompressed or with Zstandard"
            ),
            Self::TooLarge([x, y, z]) => write!(formatter, "a {x}×{y}×{z} volume is too large"),
            Self::Zstd(error) => write!(formatter, "the KTX2 level does not decompress: {error}"),
            Self::NotAnAtlas { width, height } => write!(
                formatter,
                "a {width}×{height} picture is no flipbook of square slices: name it with its layout (smoke_8x8.png)"
            ),
        }
    }
}

impl std::error::Error for VolumeError {}

const IDENTIFIER: [u8; 12] = [
    0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
];
const HEADER_BYTES: usize = 80;
const MAX_SOURCE_BYTES: u64 = 256 << 20;
const MAX_SOURCE_VOXELS: u64 = MAX_SOURCE_BYTES;

#[derive(Clone, Copy)]
enum Channel {
    Unorm8,
    Half,
    Float,
}

impl Channel {
    fn bytes(self) -> usize {
        match self {
            Self::Unorm8 => 1,
            Self::Half => 2,
            Self::Float => 4,
        }
    }
}

fn layout(format: u32) -> Option<(Channel, usize, usize, Option<usize>)> {
    Some(match format {
        9 | 15 => (Channel::Unorm8, 1, 0, None),
        16 | 22 => (Channel::Unorm8, 2, 0, None),
        37 | 43 => (Channel::Unorm8, 4, 0, Some(3)),
        44 | 50 => (Channel::Unorm8, 4, 2, Some(3)),
        76 => (Channel::Half, 1, 0, None),
        97 => (Channel::Half, 4, 0, Some(3)),
        100 => (Channel::Float, 1, 0, None),
        109 => (Channel::Float, 4, 0, Some(3)),
        _ => return None,
    })
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, VolumeError> {
    bytes
        .get(at..at + 4)
        .map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
        .ok_or(VolumeError::Truncated)
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64, VolumeError> {
    bytes
        .get(at..at + 8)
        .map(|word| u64::from_le_bytes(word.try_into().expect("eight bytes")))
        .ok_or(VolumeError::Truncated)
}

pub fn is_ktx2(bytes: &[u8]) -> bool {
    bytes.starts_with(&IDENTIFIER)
}

struct Header {
    format: u32,
    size: [u32; 3],
    supercompression: u32,
    level: (u64, u64),
}

fn header(bytes: &[u8]) -> Result<Header, VolumeError> {
    if !is_ktx2(bytes) {
        return Err(VolumeError::NotKtx2);
    }
    if bytes.len() < HEADER_BYTES + 24 {
        return Err(VolumeError::Truncated);
    }
    let format = u32_at(bytes, 12)?;
    let size = [u32_at(bytes, 20)?, u32_at(bytes, 24)?, u32_at(bytes, 28)?];
    let layers = u32_at(bytes, 32)?;
    let faces = u32_at(bytes, 36)?;
    if size[2] == 0 || layers > 1 || faces > 1 {
        return Err(VolumeError::NotVolume);
    }
    if size.contains(&0)
        || size.iter().map(|&edge| u64::from(edge)).product::<u64>() > MAX_SOURCE_VOXELS
    {
        return Err(VolumeError::TooLarge(size));
    }
    Ok(Header {
        format,
        size,
        supercompression: u32_at(bytes, 44)?,
        level: (
            u64_at(bytes, HEADER_BYTES)?,
            u64_at(bytes, HEADER_BYTES + 8)?,
        ),
    })
}

pub fn probe_ktx2_volume(bytes: &[u8]) -> Result<[u32; 3], VolumeError> {
    let header = header(bytes)?;
    let Some((channel, channels, _, _)) = layout(header.format) else {
        return Err(VolumeError::UnsupportedFormat(header.format));
    };
    let voxels = header
        .size
        .iter()
        .map(|&edge| u64::from(edge))
        .product::<u64>();
    if voxels * channels as u64 * channel.bytes() as u64 > MAX_SOURCE_BYTES {
        return Err(VolumeError::TooLarge(header.size));
    }
    if !matches!(header.supercompression, 0 | 2) {
        return Err(VolumeError::UnsupportedSupercompression(
            header.supercompression,
        ));
    }
    Ok(header.size)
}

pub fn read_ktx2_volume(bytes: &[u8]) -> Result<DensityVolume, VolumeError> {
    let size = probe_ktx2_volume(bytes)?;
    let header = header(bytes)?;
    let (channel, channels, value, coverage) = layout(header.format).expect("probed");
    let (offset, length) = header.level;
    let stored = usize::try_from(offset)
        .ok()
        .zip(usize::try_from(length).ok())
        .and_then(|(offset, length)| bytes.get(offset..offset.checked_add(length)?))
        .ok_or(VolumeError::Truncated)?;
    let voxels = size.iter().map(|&edge| edge as usize).product::<usize>();
    let channel_bytes = channel.bytes();
    let expected = voxels * channels * channel_bytes;
    let decompressed;
    let texels = if header.supercompression == 2 {
        decompressed = zstd::bulk::decompress(stored, expected)
            .map_err(|error| VolumeError::Zstd(error.to_string()))?;
        &decompressed[..]
    } else {
        stored
    };
    if texels.len() < expected {
        return Err(VolumeError::Truncated);
    }
    let read = |voxel: usize, index: usize| -> f32 {
        let at = (voxel * channels + index) * channel_bytes;
        match channel {
            Channel::Unorm8 => f32::from(texels[at]) / 255.0,
            Channel::Half => half_to_f32(u16::from_le_bytes([texels[at], texels[at + 1]])),
            Channel::Float => {
                f32::from_le_bytes(texels[at..at + 4].try_into().expect("four bytes"))
            }
        }
    };
    let amount = |voxel: usize| {
        let amount = read(voxel, value) * coverage.map_or(1.0, |alpha| read(voxel, alpha));
        if amount.is_finite() {
            amount.max(0.0)
        } else {
            0.0
        }
    };
    let densest = if matches!(channel, Channel::Unorm8) {
        1.0
    } else {
        (0..voxels).map(amount).fold(1.0f32, f32::max)
    };
    Ok(fit(size, |voxel| amount(voxel) / densest))
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

pub fn atlas_layout_from_name(name: &str) -> Option<(u32, u32)> {
    let stem = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = stem.split_once('.').map_or(stem, |(stem, _)| stem);
    let (_, layout) = stem.rsplit_once('_')?;
    let (columns, rows) = layout.split_once(['x', 'X'])?;
    let columns: u32 = columns.parse().ok()?;
    let rows: u32 = rows.parse().ok()?;
    (columns > 0 && rows > 0).then_some((columns, rows))
}

pub fn volume_from_atlas(
    rgba: &[u8],
    width: u32,
    height: u32,
    layout: Option<(u32, u32)>,
) -> Result<DensityVolume, VolumeError> {
    let not_atlas = VolumeError::NotAnAtlas { width, height };
    if rgba.len() < width as usize * height as usize * 4 {
        return Err(VolumeError::Truncated);
    }
    let (columns, rows) = match layout {
        Some(layout) => layout,
        None => cubic_layout(width, height).ok_or(not_atlas.clone())?,
    };
    if columns == 0 || rows == 0 || !width.is_multiple_of(columns) || !height.is_multiple_of(rows) {
        return Err(not_atlas);
    }
    let size = [width / columns, height / rows, columns * rows];
    let voxels = size.iter().map(|&edge| edge as usize).product::<usize>();
    let mut density = Vec::with_capacity(voxels);
    for z in 0..size[2] {
        let (column, row) = (z % columns, z / columns);
        for y in 0..size[1] {
            for x in 0..size[0] {
                let px = column * size[0] + x;
                let py = row * size[1] + y;
                let at = (py as usize * width as usize + px as usize) * 4;
                density.push(f32::from(rgba[at]) * f32::from(rgba[at + 3]) / (255.0 * 255.0));
            }
        }
    }
    Ok(fit(size, |voxel| density[voxel]))
}

fn cubic_layout(width: u32, height: u32) -> Option<(u32, u32)> {
    let pixels = u64::from(width) * u64::from(height);
    let edge = (pixels as f64).cbrt().round() as u64;
    let edge = (edge.saturating_sub(1)..=edge + 1)
        .find(|edge| *edge > 0 && edge * edge * edge == pixels)? as u32;
    (width.is_multiple_of(edge) && height.is_multiple_of(edge))
        .then(|| (width / edge, height / edge))
}

fn fit(size: [u32; 3], density: impl Fn(usize) -> f32) -> DensityVolume {
    let target = size.map(|edge| edge.min(MAX_VOLUME_EDGE));
    let span = |axis: usize, index: u32| {
        let from = u64::from(index) * u64::from(size[axis]) / u64::from(target[axis]);
        let to = (u64::from(index) + 1) * u64::from(size[axis]) / u64::from(target[axis]);
        from as usize..(to as usize).max(from as usize + 1)
    };
    let (sx, sy) = (size[0] as usize, size[1] as usize);
    let mut out = Vec::with_capacity(target.iter().map(|&edge| edge as usize).product());
    for z in 0..target[2] {
        let zs = span(2, z);
        for y in 0..target[1] {
            let ys = span(1, y);
            for x in 0..target[0] {
                let xs = span(0, x);
                let mut sum = 0.0;
                for zz in zs.clone() {
                    for yy in ys.clone() {
                        let row = (zz * sy + yy) * sx;
                        sum += (row + xs.start..row + xs.end).map(&density).sum::<f32>();
                    }
                }
                let count = (zs.len() * ys.len() * xs.len()) as f32;
                out.push((sum / count * 255.0).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    DensityVolume {
        size: target,
        density: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ktx2(format: u32, size: [u32; 3], texels: &[u8], zstd_level: Option<i32>) -> Vec<u8> {
        let stored = match zstd_level {
            Some(level) => zstd::bulk::compress(texels, level).unwrap(),
            None => texels.to_vec(),
        };
        let mut bytes = IDENTIFIER.to_vec();
        let type_size = match format {
            76 | 97 => 2,
            100 | 109 => 4,
            _ => 1,
        };
        let supercompression = if zstd_level.is_some() { 2 } else { 0 };
        for word in [
            format,
            type_size,
            size[0],
            size[1],
            size[2],
            0,
            1,
            1,
            supercompression,
        ] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend([0u8; 32]);
        let offset = (HEADER_BYTES + 24) as u64;
        bytes.extend(offset.to_le_bytes());
        bytes.extend((stored.len() as u64).to_le_bytes());
        bytes.extend((texels.len() as u64).to_le_bytes());
        bytes.extend(stored);
        bytes
    }

    #[test]
    fn ktx2_r8_volume_reads_voxels_in_order() {
        let texels: Vec<u8> = (0..24).map(|index| index * 10).collect();
        let volume = read_ktx2_volume(&ktx2(9, [2, 3, 4], &texels, None)).unwrap();
        assert_eq!(volume.size, [2, 3, 4]);
        assert_eq!(volume.density, texels);
    }

    #[test]
    fn ktx2_zstd_rgba8_multiplies_red_by_alpha() {
        let texels = [255, 9, 9, 255, 255, 9, 9, 0, 102, 9, 9, 255, 255, 9, 9, 51];
        let volume = read_ktx2_volume(&ktx2(37, [2, 2, 1], &texels, Some(3))).unwrap();
        assert_eq!(volume.density, [255, 0, 102, 51]);
    }

    #[test]
    fn ktx2_float_volume_normalizes_to_densest() {
        let texels: Vec<u8> = [0.0f32, 2.0, 4.0, 1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let volume = read_ktx2_volume(&ktx2(100, [2, 1, 2], &texels, None)).unwrap();
        assert_eq!(volume.density, [0, 128, 255, 64]);
    }

    #[test]
    fn ktx2_half_volume_reads_halves() {
        let texels: Vec<u8> = [0x3800u16, 0x3c00, 0x3400, 0x0000]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let volume = read_ktx2_volume(&ktx2(76, [1, 2, 2], &texels, None)).unwrap();
        assert_eq!(volume.density, [128, 255, 64, 0]);
    }

    #[test]
    fn ktx2_rejects_2d_textures_and_unknown_formats() {
        let flat = ktx2(9, [2, 2, 0], &[0; 4], None);
        assert_eq!(read_ktx2_volume(&flat), Err(VolumeError::NotVolume));
        let bc7 = ktx2(145, [4, 4, 4], &[0; 64], None);
        assert_eq!(
            read_ktx2_volume(&bc7),
            Err(VolumeError::UnsupportedFormat(145))
        );
        let short = ktx2(9, [4, 4, 4], &[0; 10], None);
        assert_eq!(read_ktx2_volume(&short), Err(VolumeError::Truncated));
        assert_eq!(
            read_ktx2_volume(b"not a texture at all"),
            Err(VolumeError::NotKtx2)
        );
    }

    #[test]
    fn ktx2_rejects_levels_over_byte_budget() {
        let huge = ktx2(109, [1024, 1024, 1024], &[0; 64], Some(3));
        assert_eq!(
            read_ktx2_volume(&huge),
            Err(VolumeError::TooLarge([1024, 1024, 1024]))
        );
        let r8 = ktx2(9, [512, 512, 512], &[0; 4], None);
        assert_eq!(probe_ktx2_volume(&r8), Ok([512, 512, 512]));
        let rgba32f = ktx2(109, [512, 512, 512], &[0; 4], None);
        assert_eq!(
            probe_ktx2_volume(&rgba32f),
            Err(VolumeError::TooLarge([512, 512, 512]))
        );
    }

    #[test]
    fn large_volume_averages_down() {
        let edge = MAX_VOLUME_EDGE * 2;
        let voxels = (edge * edge * 2) as usize;
        let texels: Vec<u8> = (0..voxels)
            .map(|index| if index % 2 == 0 { 0 } else { 255 })
            .collect();
        let volume = read_ktx2_volume(&ktx2(9, [edge, edge, 2], &texels, None)).unwrap();
        assert_eq!(volume.size, [MAX_VOLUME_EDGE, MAX_VOLUME_EDGE, 2]);
        assert!(volume.density.iter().all(|&value| value == 128));
    }

    fn atlas(
        width: u32,
        height: u32,
        slice: impl Fn(u32, u32, u32) -> u8,
        edge: [u32; 2],
    ) -> Vec<u8> {
        let columns = width / edge[0];
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let z = (y / edge[1]) * columns + x / edge[0];
                rgba.extend([slice(x % edge[0], y % edge[1], z), 0, 0, 255]);
            }
        }
        rgba
    }

    #[test]
    fn named_atlas_layout_reads_slices_row_by_row() {
        assert_eq!(
            atlas_layout_from_name("Volumes/smoke_4x2.png"),
            Some((4, 2))
        );
        assert_eq!(atlas_layout_from_name("smoke.png"), None);
        assert_eq!(atlas_layout_from_name("smoke_0x2.png"), None);
        let rgba = atlas(8, 4, |_, _, z| z as u8 * 30, [2, 2]);
        let volume = volume_from_atlas(&rgba, 8, 4, Some((4, 2))).unwrap();
        assert_eq!(volume.size, [2, 2, 8]);
        for z in 0..8 {
            let slice = &volume.density[z * 4..z * 4 + 4];
            assert!(
                slice.iter().all(|&value| value == z as u8 * 30),
                "slice {z}: {slice:?}"
            );
        }
    }

    #[test]
    fn atlas_without_layout_defaults_to_cubes() {
        let rgba = atlas(8, 8, |x, y, z| (x + 4 * y + 16 * z) as u8, [4, 4]);
        let volume = volume_from_atlas(&rgba, 8, 8, None).unwrap();
        assert_eq!(volume.size, [4, 4, 4]);
        let expected: Vec<u8> = (0..64).collect();
        assert_eq!(volume.density, expected);
        assert!(matches!(
            volume_from_atlas(&[0; 10 * 10 * 4], 10, 10, None),
            Err(VolumeError::NotAnAtlas { .. })
        ));
    }
}
