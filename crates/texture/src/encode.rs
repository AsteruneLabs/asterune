use crate::{Format, level_size};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effort {
    Quick,
    Fine,
    Best,
}

pub fn mip_chain(rgba: &[u8], width: u32, height: u32) -> Vec<(u32, u32, Vec<u8>)> {
    let mut levels = vec![(width, height, rgba.to_vec())];
    while let Some((w, h, above)) = levels.last()
        && (*w > 1 || *h > 1)
    {
        let (w, h) = (*w as usize, *h as usize);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for channel in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                        sum += u32::from(above[(sy * w + sx) * 4 + channel]);
                    }
                    next[(y * nw + x) * 4 + channel] = ((sum + 2) / 4) as u8;
                }
            }
        }
        levels.push((nw as u32, nh as u32, next));
    }
    levels
}

pub fn encode_level(format: Format, width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let (width, height) = (width.max(1) as usize, height.max(1) as usize);
    if rgba.len() < width * height * 4 {
        return None;
    }
    if format == Format::Rgba8 {
        return Some(rgba[..width * height * 4].to_vec());
    }
    let block_bytes = match format {
        Format::Bc1 | Format::Bc3 | Format::Bc4 | Format::Bc5 => format.block_bytes()?,
        _ => return None,
    };
    let (across, down) = (width.div_ceil(4), height.div_ceil(4));
    let mut out = Vec::with_capacity(across * down * block_bytes);
    for by in 0..down {
        for bx in 0..across {
            let mut texels = [[0u8; 4]; 16];
            for (index, texel) in texels.iter_mut().enumerate() {
                let (x, y) = (
                    (bx * 4 + index % 4).min(width - 1),
                    (by * 4 + index / 4).min(height - 1),
                );
                let at = (y * width + x) * 4;
                texel.copy_from_slice(&rgba[at..at + 4]);
            }
            match format {
                Format::Bc1 => out.extend_from_slice(&colour_block(&texels)),
                Format::Bc3 => {
                    out.extend_from_slice(&value_block(&texels.map(|texel| texel[3])));
                    out.extend_from_slice(&colour_block(&texels));
                }
                Format::Bc4 => out.extend_from_slice(&value_block(&texels.map(|texel| texel[0]))),
                _ => {
                    out.extend_from_slice(&value_block(&texels.map(|texel| texel[0])));
                    out.extend_from_slice(&value_block(&texels.map(|texel| texel[1])));
                }
            }
        }
    }
    Some(out)
}

fn to_565(colour: [f32; 3]) -> u16 {
    let r = (colour[0].clamp(0.0, 255.0) * 31.0 / 255.0).round() as u16;
    let g = (colour[1].clamp(0.0, 255.0) * 63.0 / 255.0).round() as u16;
    let b = (colour[2].clamp(0.0, 255.0) * 31.0 / 255.0).round() as u16;
    (r << 11) | (g << 5) | b
}

fn from_565(value: u16) -> [f32; 3] {
    let r = f32::from((value >> 11) & 31) * 255.0 / 31.0;
    let g = f32::from((value >> 5) & 63) * 255.0 / 63.0;
    let b = f32::from(value & 31) * 255.0 / 31.0;
    [r, g, b]
}

fn colour_block(texels: &[[u8; 4]; 16]) -> [u8; 8] {
    let points: Vec<[f32; 3]> = texels
        .iter()
        .map(|t| [f32::from(t[0]), f32::from(t[1]), f32::from(t[2])])
        .collect();
    let mean = points
        .iter()
        .fold([0.0f32; 3], |sum, p| {
            [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]]
        })
        .map(|v| v / 16.0);
    let mut covariance = [[0.0f32; 3]; 3];
    for p in &points {
        let d = [p[0] - mean[0], p[1] - mean[1], p[2] - mean[2]];
        for i in 0..3 {
            for j in 0..3 {
                covariance[i][j] += d[i] * d[j];
            }
        }
    }
    let mut axis = [1.0f32, 1.0, 1.0];
    for _ in 0..8 {
        let next = [0, 1, 2].map(|i| {
            covariance[i][0] * axis[0] + covariance[i][1] * axis[1] + covariance[i][2] * axis[2]
        });
        let length = (next[0] * next[0] + next[1] * next[1] + next[2] * next[2]).sqrt();
        if length < 1.0e-6 {
            break;
        }
        axis = next.map(|v| v / length);
    }
    let along = |p: &[f32; 3]| {
        (p[0] - mean[0]) * axis[0] + (p[1] - mean[1]) * axis[1] + (p[2] - mean[2]) * axis[2]
    };
    let (low, high) = points.iter().fold((f32::MAX, f32::MIN), |(low, high), p| {
        (low.min(along(p)), high.max(along(p)))
    });
    let at = |t: f32| [0, 1, 2].map(|i| mean[i] + axis[i] * t);
    let (mut c0, mut c1) = (to_565(at(high)), to_565(at(low)));
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let mut indices = 0u32;
    if c0 != c1 {
        let (e0, e1) = (from_565(c0), from_565(c1));
        let palette = [
            e0,
            e1,
            [0, 1, 2].map(|i| (2.0 * e0[i] + e1[i]) / 3.0),
            [0, 1, 2].map(|i| (e0[i] + 2.0 * e1[i]) / 3.0),
        ];
        for (index, p) in points.iter().enumerate() {
            let nearest = (0..4)
                .min_by(|a, b| {
                    let distance =
                        |entry: &[f32; 3]| (0..3).map(|i| (entry[i] - p[i]).powi(2)).sum::<f32>();
                    distance(&palette[*a]).total_cmp(&distance(&palette[*b]))
                })
                .unwrap_or(0) as u32;
            indices |= nearest << (index * 2);
        }
    }
    let mut block = [0u8; 8];
    block[0..2].copy_from_slice(&c0.to_le_bytes());
    block[2..4].copy_from_slice(&c1.to_le_bytes());
    block[4..8].copy_from_slice(&indices.to_le_bytes());
    block
}

fn value_block(values: &[u8; 16]) -> [u8; 8] {
    let (low, high) = values.iter().fold((u8::MAX, u8::MIN), |(low, high), v| {
        (low.min(*v), high.max(*v))
    });
    let mut block = [0u8; 8];
    block[0] = high;
    block[1] = low;
    if high == low {
        return block;
    }
    let (e0, e1) = (f32::from(high), f32::from(low));
    let palette: [f32; 8] = std::array::from_fn(|index| match index {
        0 => e0,
        1 => e1,
        i => ((8 - i) as f32 * e0 + (i - 1) as f32 * e1) / 7.0,
    });
    let mut bits = 0u64;
    for (index, value) in values.iter().enumerate() {
        let nearest = (0..8)
            .min_by(|a, b| {
                (palette[*a] - f32::from(*value))
                    .abs()
                    .total_cmp(&(palette[*b] - f32::from(*value)).abs())
            })
            .unwrap_or(0) as u64;
        bits |= nearest << (index * 3);
    }
    block[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    block
}

pub fn write_dds(format: Format, width: u32, height: u32, levels: &[Vec<u8>]) -> Option<Vec<u8>> {
    let four_cc: Option<&[u8; 4]> = match format {
        Format::Bc1 => Some(b"DXT1"),
        Format::Bc3 => Some(b"DXT5"),
        Format::Bc4 => Some(b"ATI1"),
        Format::Bc5 => Some(b"ATI2"),
        Format::Bc7 => Some(b"DX10"),
        Format::Rgba8 => None,
        _ => return None,
    };
    for (level, data) in levels.iter().enumerate() {
        let (w, h) = level_size(width, height, level as u32);
        if data.len() != format.level_bytes(w, h) {
            return None;
        }
    }
    let mut out = Vec::with_capacity(148 + levels.iter().map(Vec::len).sum::<usize>());
    let mut word = |value: u32| out.extend_from_slice(&value.to_le_bytes());
    const CAPS: u32 = 0x1 | 0x2 | 0x4 | 0x1000 | 0x2_0000;
    let linear = format.level_bytes(width, height) as u32;
    word(124);
    word(
        CAPS | if format.is_compressed() {
            0x8_0000
        } else {
            0x8
        },
    );
    word(height);
    word(width);
    word(if format.is_compressed() {
        linear
    } else {
        width * 4
    });
    word(0);
    word(levels.len().max(1) as u32);
    for _ in 0..11 {
        word(0);
    }
    word(32);
    match four_cc {
        Some(code) => {
            word(0x4);
            word(u32::from_le_bytes(*code));
            for _ in 0..5 {
                word(0);
            }
        }
        None => {
            word(0x40 | 0x1);
            word(0);
            word(32);
            word(0x0000_00ff);
            word(0x0000_ff00);
            word(0x00ff_0000);
            word(0xff00_0000);
        }
    }
    word(0x1000 | if levels.len() > 1 { 0x40_0008 } else { 0 });
    for _ in 0..4 {
        word(0);
    }
    if format == Format::Bc7 {
        for value in [98, 3, 0, 1, 0] {
            word(value);
        }
    }
    let mut file = b"DDS ".to_vec();
    file.extend_from_slice(&out);
    for data in levels {
        file.extend_from_slice(data);
    }
    Some(file)
}

pub fn dds_with_mips(format: Format, width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let levels: Option<Vec<Vec<u8>>> = mip_chain(rgba, width, height)
        .into_iter()
        .map(|(w, h, level)| encode_level(format, w, h, &level))
        .collect();
    write_dds(format, width, height, &levels?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dds, decode_level};

    fn picture(width: u32, height: u32) -> Vec<u8> {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let edge = if x > width / 2 { 200 } else { 30 };
                rgba.extend_from_slice(&[
                    (x * 255 / width) as u8,
                    (y * 255 / height) as u8,
                    edge,
                    (255 - x * 255 / width) as u8,
                ]);
            }
        }
        rgba
    }

    fn worst(a: &[u8], b: &[u8], channels: &[usize]) -> u8 {
        a.chunks(4)
            .zip(b.chunks(4))
            .map(|(a, b)| {
                channels
                    .iter()
                    .map(|c| a[*c].abs_diff(b[*c]))
                    .max()
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn block_formats_round_trip_close_to_source() {
        let (width, height) = (16, 12);
        let rgba = picture(width, height);
        for (format, channels, most) in [
            (Format::Bc1, vec![0, 1, 2], 40),
            (Format::Bc3, vec![0, 1, 2, 3], 40),
            (Format::Bc4, vec![0], 12),
            (Format::Bc5, vec![0, 1], 12),
        ] {
            let block = encode_level(format, width, height, &rgba).unwrap();
            assert_eq!(block.len(), format.level_bytes(width, height));
            let back = decode_level(format, width, height, &block).unwrap();
            let error = worst(&rgba, &back, &channels);
            assert!(error <= most, "{format:?}: worst texel off by {error}");
        }
    }

    #[test]
    fn flat_blocks_are_exact() {
        let rgba = [10u8, 200, 30, 128].repeat(16);
        let back = decode_level(
            Format::Bc3,
            4,
            4,
            &encode_level(Format::Bc3, 4, 4, &rgba).unwrap(),
        )
        .unwrap();
        assert!(worst(&rgba, &back, &[0, 1, 2]) <= 4);
        assert_eq!(worst(&rgba, &back, &[3]), 0, "alpha is exact");
    }

    #[test]
    fn dds_round_trip_preserves_all_mip_levels() {
        let (width, height) = (8, 4);
        let rgba = picture(width, height);
        for format in [
            Format::Rgba8,
            Format::Bc1,
            Format::Bc3,
            Format::Bc4,
            Format::Bc5,
        ] {
            let file = dds_with_mips(format, width, height, &rgba).unwrap();
            let dds = Dds::parse(&file).unwrap_or_else(|error| panic!("{format:?}: {error}"));
            assert_eq!((dds.format, dds.width, dds.height), (format, width, height));
            assert_eq!(dds.level_count(), 4, "8×4, 4×2, 2×1, 1×1");
            if format == Format::Rgba8 {
                assert_eq!(dds.decode(0).unwrap(), rgba, "uncompressed is exact");
            }
        }
    }

    #[test]
    fn bc7_file_round_trip() {
        let levels = [vec![7u8; 32], vec![8; 16], vec![9; 16], vec![10; 16]];
        let file = write_dds(Format::Bc7, 8, 4, &levels).unwrap();
        let dds = Dds::parse(&file).unwrap();
        assert_eq!((dds.format, dds.width, dds.height), (Format::Bc7, 8, 4));
        assert_eq!(dds.level_count(), 4);
        for (level, blocks) in levels.iter().enumerate() {
            assert_eq!(dds.level(level as u32), blocks);
        }
        assert!(write_dds(Format::Bc7, 8, 4, &[vec![7; 16]]).is_none());
    }

    #[test]
    fn mips_average_squares() {
        let rgba = [
            0u8, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0,
        ]
        .to_vec();
        let chain = mip_chain(&rgba, 2, 2);
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[1].2, vec![128, 128, 128, 128]);
    }
}
