use crate::Format;

pub fn decode_level(format: Format, width: u32, height: u32, data: &[u8]) -> Option<Vec<u8>> {
    if !format.decodable() || data.len() < format.level_bytes(width, height) {
        return None;
    }
    let (width, height) = (width.max(1) as usize, height.max(1) as usize);
    let mut out = vec![0u8; width * height * 4];
    match format {
        Format::Rgba8 | Format::Rgbx8 => {
            let length = out.len();
            out.copy_from_slice(&data[..length]);
        }
        Format::Bgra8 | Format::Bgrx8 => {
            for (texel, source) in out
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<4>().0)
            {
                texel.copy_from_slice(&[source[2], source[1], source[0], source[3]]);
            }
        }
        _ => {
            let block_bytes = format.block_bytes().expect("compressed");
            let across = width.div_ceil(4);
            for (index, block) in data.chunks_exact(block_bytes).enumerate() {
                let (bx, by) = (index % across, index / across);
                if by * 4 >= height {
                    break;
                }
                let texels = decode_block(format, block);
                for y in 0..4 {
                    for x in 0..4 {
                        let (px, py) = (bx * 4 + x, by * 4 + y);
                        if px < width && py < height {
                            let at = (py * width + px) * 4;
                            out[at..at + 4].copy_from_slice(&texels[y * 4 + x]);
                        }
                    }
                }
            }
        }
    }
    if matches!(format, Format::Rgbx8 | Format::Bgrx8) {
        for pixel in out.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    Some(out)
}

pub fn flip_green(format: Format, data: &mut [u8]) -> bool {
    match format {
        Format::Rgba8 | Format::Bgra8 | Format::Rgbx8 | Format::Bgrx8 => {
            for texel in data.as_chunks_mut::<4>().0 {
                texel[1] = 255 - texel[1];
            }
        }
        Format::Bc1 => {
            for block in data.as_chunks_mut::<8>().0 {
                flip_colour_green(block, true);
            }
        }
        Format::Bc2 | Format::Bc3 => {
            for block in data.as_chunks_mut::<16>().0 {
                flip_colour_green(&mut block[8..], false);
            }
        }
        Format::Bc5 => {
            for block in data.as_chunks_mut::<16>().0 {
                invert_channel_block(&mut block[8..]);
            }
        }
        Format::Bc4 | Format::Bc6hUfloat | Format::Bc7 => return false,
    }
    true
}

fn flip_colour_green(block: &mut [u8], bc1: bool) {
    let flip = |colour: u16| (colour & !0x07e0) | ((63 - ((colour >> 5) & 63)) << 5);
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (mut f0, mut f1) = (flip(c0), flip(c1));
    let mut indices = u32::from_le_bytes(block[4..8].try_into().expect("four bytes"));
    if bc1 && (c0 > c1) != (f0 > f1) {
        if f0 == f1 {
            indices = 0;
        } else {
            std::mem::swap(&mut f0, &mut f1);
            let four_colour = c0 > c1;
            let mut swapped = 0u32;
            for texel in 0..16 {
                let index = (indices >> (texel * 2)) & 3;
                let new = match index {
                    0 => 1,
                    1 => 0,
                    2 if four_colour => 3,
                    3 if four_colour => 2,
                    other => other,
                };
                swapped |= new << (texel * 2);
            }
            indices = swapped;
        }
    }
    block[0..2].copy_from_slice(&f0.to_le_bytes());
    block[2..4].copy_from_slice(&f1.to_le_bytes());
    block[4..8].copy_from_slice(&indices.to_le_bytes());
}

fn invert_channel_block(block: &mut [u8]) {
    let (a, b) = (block[0], block[1]);
    let eight = a > b;
    block[0] = 255 - b;
    block[1] = 255 - a;
    let mut bits = 0u64;
    for (shift, byte) in block[2..8].iter().enumerate() {
        bits |= u64::from(*byte) << (shift * 8);
    }
    let mut out = 0u64;
    for texel in 0..16 {
        let index = (bits >> (texel * 3)) & 7;
        let new = match (index, eight) {
            (0, _) => 1,
            (1, _) => 0,
            (index, true) => 9 - index,
            (6, false) => 7,
            (7, false) => 6,
            (index, false) => 7 - index,
        };
        out |= new << (texel * 3);
    }
    for (shift, byte) in block[2..8].iter_mut().enumerate() {
        *byte = (out >> (shift * 8)) as u8;
    }
}

fn decode_block(format: Format, block: &[u8]) -> [[u8; 4]; 16] {
    let mut texels = [[0u8, 0, 0, 255]; 16];
    match format {
        Format::Bc1 => colour_block(block, true, &mut texels),
        Format::Bc2 => {
            colour_block(&block[8..], false, &mut texels);
            let bits = u64::from_le_bytes(block[..8].try_into().expect("eight bytes"));
            for (index, texel) in texels.iter_mut().enumerate() {
                texel[3] = ((bits >> (index * 4)) & 0xf) as u8 * 17;
            }
        }
        Format::Bc3 => {
            colour_block(&block[8..], false, &mut texels);
            let alpha = channel_block(&block[..8]);
            for (texel, value) in texels.iter_mut().zip(alpha) {
                texel[3] = value;
            }
        }
        Format::Bc4 => {
            for (texel, value) in texels.iter_mut().zip(channel_block(&block[..8])) {
                *texel = [value, value, value, 255];
            }
        }
        Format::Bc5 => {
            let red = channel_block(&block[..8]);
            let green = channel_block(&block[8..16]);
            for ((texel, r), g) in texels.iter_mut().zip(red).zip(green) {
                let x = f32::from(r) / 127.5 - 1.0;
                let y = f32::from(g) / 127.5 - 1.0;
                let z = (1.0 - x * x - y * y).max(0.0).sqrt();
                *texel = [r, g, ((z * 0.5 + 0.5) * 255.0).round() as u8, 255];
            }
        }
        Format::Bc7 => {
            let mut rgba = [0u8; 64];
            bcdec_rs::bc7(block, &mut rgba, 16);
            texels.copy_from_slice(rgba.as_chunks::<4>().0);
        }
        Format::Bc6hUfloat | Format::Rgba8 | Format::Bgra8 | Format::Rgbx8 | Format::Bgrx8 => {
            unreachable!("not block-decoded here")
        }
    }
    texels
}

fn expand_565(colour: u16) -> [u8; 3] {
    let r = ((colour >> 11) & 31) as u8;
    let g = ((colour >> 5) & 63) as u8;
    let b = (colour & 31) as u8;
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

fn colour_block(block: &[u8], punch_through: bool, texels: &mut [[u8; 4]; 16]) {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (a, b) = (expand_565(c0), expand_565(c1));
    let mix = |wa: u16, wb: u16, total: u16| -> [u8; 4] {
        let channel =
            |i: usize| ((u16::from(a[i]) * wa + u16::from(b[i]) * wb + total / 2) / total) as u8;
        [channel(0), channel(1), channel(2), 255]
    };
    let palette = if c0 > c1 || !punch_through {
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            mix(2, 1, 3),
            mix(1, 2, 3),
        ]
    } else {
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            mix(1, 1, 2),
            [0, 0, 0, 0],
        ]
    };
    let indices = u32::from_le_bytes(block[4..8].try_into().expect("four bytes"));
    for (index, texel) in texels.iter_mut().enumerate() {
        let alpha = texel[3];
        let colour = palette[((indices >> (index * 2)) & 3) as usize];
        *texel = colour;
        if !punch_through {
            texel[3] = alpha;
        }
    }
}

fn channel_block(block: &[u8]) -> [u8; 16] {
    let (a, b) = (u32::from(block[0]), u32::from(block[1]));
    let mut palette = [0u8; 8];
    palette[0] = a as u8;
    palette[1] = b as u8;
    if a > b {
        for step in 1..7u32 {
            palette[step as usize + 1] = ((a * (7 - step) + b * step + 3) / 7) as u8;
        }
    } else {
        for step in 1..5u32 {
            palette[step as usize + 1] = ((a * (5 - step) + b * step + 2) / 5) as u8;
        }
        palette[6] = 0;
        palette[7] = 255;
    }
    let mut bits = 0u64;
    for (shift, byte) in block[2..8].iter().enumerate() {
        bits |= u64::from(*byte) << (shift * 8);
    }
    std::array::from_fn(|index| palette[((bits >> (index * 3)) & 7) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc7_constant_colour_and_partial_blocks_decode() {
        let colour = [64u8, 128, 192, 254];
        let mut block = [0u8; 16];
        let mut cursor = 0;
        let mut write = |value: u8, count: usize| {
            for bit in 0..count {
                block[cursor / 8] |= ((value >> bit) & 1) << (cursor % 8);
                cursor += 1;
            }
        };
        write(64, 7);
        for channel in colour {
            write(channel >> 1, 7);
            write(channel >> 1, 7);
        }
        let pixels = decode_level(Format::Bc7, 3, 2, &block).unwrap();
        assert_eq!(pixels.len(), 24);
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == colour)
        );
        assert!(decode_level(Format::Bc7, 4, 4, &block[..15]).is_none());
    }

    #[test]
    fn bc1_four_colour_block() {
        let mut block = Vec::new();
        block.extend_from_slice(&0xf800u16.to_le_bytes());
        block.extend_from_slice(&0x001fu16.to_le_bytes());
        block.extend_from_slice(&0xaaaa_aaaau32.to_le_bytes());
        let texels = decode_level(Format::Bc1, 4, 4, &block).expect("decodes");
        assert_eq!(&texels[..4], &[170, 0, 85, 255]);
    }

    #[test]
    fn bc1_three_colour_block_has_transparent_black() {
        let mut block = Vec::new();
        block.extend_from_slice(&0x001fu16.to_le_bytes());
        block.extend_from_slice(&0xf800u16.to_le_bytes());
        block.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
        let texels = decode_level(Format::Bc1, 4, 4, &block).expect("decodes");
        assert_eq!(&texels[..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn bc5_rebuilds_normal_z() {
        let half = [128u8, 128, 0, 0, 0, 0, 0, 0];
        let block: Vec<u8> = half.iter().chain(half.iter()).copied().collect();
        let texels = decode_level(Format::Bc5, 4, 4, &block).expect("decodes");
        assert_eq!(&texels[..4], &[128, 128, 255, 255]);
    }

    #[test]
    fn bc4_six_value_mode_has_extremes() {
        let mut block = [10u8, 20, 0, 0, 0, 0, 0, 0];
        block[2] = 0b0011_0111;
        let texels = decode_level(Format::Bc4, 4, 4, &block).expect("decodes");
        assert_eq!(texels[0], 255);
        assert_eq!(texels[4], 0);
    }

    #[test]
    fn green_channel_flip_inverts_all_formats() {
        let mut seed = 0x2545_f491_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        };
        for format in [Format::Bc1, Format::Bc3, Format::Bc5, Format::Rgba8] {
            for _ in 0..200 {
                let mut data: Vec<u8> = (0..format.level_bytes(4, 4)).map(|_| next()).collect();
                let before = decode_level(format, 4, 4, &data).expect("decodes");
                assert!(flip_green(format, &mut data));
                let after = decode_level(format, 4, 4, &data).expect("decodes");
                for (old, new) in before
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(after.as_chunks::<4>().0)
                {
                    if format == Format::Bc1 && old[3] == 0 {
                        continue;
                    }
                    let green = (255 - i32::from(old[1]) - i32::from(new[1])).abs();
                    assert!(green <= 3, "{format:?}: {old:?} -> {new:?}");
                    if format != Format::Bc5 {
                        assert_eq!((old[0], old[2]), (new[0], new[2]), "{format:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn partial_blocks_clip_to_picture() {
        let block = [0u8; 16];
        let texels = decode_level(Format::Bc3, 2, 1, &block).expect("decodes");
        assert_eq!(texels.len(), 8);
    }
}
