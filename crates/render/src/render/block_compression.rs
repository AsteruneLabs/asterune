pub const BC1_BLOCK_BYTES: usize = 8;
pub const BC3_BLOCK_BYTES: usize = 16;

pub fn decode_bc1(blocks: &[u8], width: u32, height: u32) -> Vec<u8> {
    decode(blocks, width, height, BC1_BLOCK_BYTES, |block, texels| {
        decode_color_block(block, texels);
    })
}

pub fn decode_bc3(blocks: &[u8], width: u32, height: u32) -> Vec<u8> {
    decode(blocks, width, height, BC3_BLOCK_BYTES, |block, texels| {
        decode_color_block(&block[8..], texels);
        decode_alpha_block(&block[..8], texels);
    })
}

fn decode(
    blocks: &[u8],
    width: u32,
    height: u32,
    block_bytes: usize,
    mut decode_block: impl FnMut(&[u8], &mut [[u8; 4]; 16]),
) -> Vec<u8> {
    let width = width.max(1) as usize;
    let height = height.max(1) as usize;
    let blocks_x = width.div_ceil(4);
    let blocks_y = height.div_ceil(4);
    let mut pixels = vec![0u8; width * height * 4];

    for block_y in 0..blocks_y {
        for block_x in 0..blocks_x {
            let offset = (block_y * blocks_x + block_x) * block_bytes;
            let Some(block) = blocks.get(offset..offset + block_bytes) else {
                return pixels;
            };
            let mut texels = [[0, 0, 0, 255]; 16];
            decode_block(block, &mut texels);
            for row in 0..4 {
                let y = block_y * 4 + row;
                if y >= height {
                    break;
                }
                for column in 0..4 {
                    let x = block_x * 4 + column;
                    if x >= width {
                        break;
                    }
                    let start = (y * width + x) * 4;
                    pixels[start..start + 4].copy_from_slice(&texels[row * 4 + column]);
                }
            }
        }
    }
    pixels
}

fn rgb565(value: u16) -> [u8; 3] {
    let r = ((value >> 11) & 0x1f) as u32;
    let g = ((value >> 5) & 0x3f) as u32;
    let b = (value & 0x1f) as u32;
    [
        ((r << 3) | (r >> 2)) as u8,
        ((g << 2) | (g >> 4)) as u8,
        ((b << 3) | (b >> 2)) as u8,
    ]
}

fn decode_color_block(block: &[u8], texels: &mut [[u8; 4]; 16]) {
    let low = u16::from_le_bytes([block[0], block[1]]);
    let high = u16::from_le_bytes([block[2], block[3]]);
    let first = rgb565(low);
    let second = rgb565(high);
    let opaque = low > high;

    let mut palette = [[0u8; 4]; 4];
    palette[0] = [first[0], first[1], first[2], 255];
    palette[1] = [second[0], second[1], second[2], 255];
    for channel in 0..3 {
        let a = u32::from(first[channel]);
        let b = u32::from(second[channel]);
        if opaque {
            palette[2][channel] = ((2 * a + b) / 3) as u8;
            palette[3][channel] = ((a + 2 * b) / 3) as u8;
        } else {
            palette[2][channel] = ((a + b) / 2) as u8;
            palette[3][channel] = 0;
        }
    }
    palette[2][3] = 255;
    palette[3][3] = if opaque { 255 } else { 0 };

    let selectors = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    for (index, texel) in texels.iter_mut().enumerate() {
        *texel = palette[((selectors >> (index * 2)) & 0b11) as usize];
    }
}

fn decode_alpha_block(block: &[u8], texels: &mut [[u8; 4]; 16]) {
    let first = u32::from(block[0]);
    let second = u32::from(block[1]);
    let mut palette = [0u8; 8];
    palette[0] = first as u8;
    palette[1] = second as u8;
    if first > second {
        for step in 1..=6u32 {
            palette[(step + 1) as usize] = (((7 - step) * first + step * second) / 7) as u8;
        }
    } else {
        for step in 1..=4u32 {
            palette[(step + 1) as usize] = (((5 - step) * first + step * second) / 5) as u8;
        }
        palette[6] = 0;
        palette[7] = 255;
    }

    let bits = u64::from(block[2])
        | u64::from(block[3]) << 8
        | u64::from(block[4]) << 16
        | u64::from(block[5]) << 24
        | u64::from(block[6]) << 32
        | u64::from(block[7]) << 40;
    for (index, texel) in texels.iter_mut().enumerate() {
        texel[3] = palette[((bits >> (index * 3)) & 0b111) as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_bc1(color: u16) -> [u8; 8] {
        let [low, high] = color.to_le_bytes();
        [low, high, low, high, 0, 0, 0, 0]
    }

    #[test]
    fn solid_bc1_block_decodes() {
        let pixels = decode_bc1(&solid_bc1(0xF800), 4, 4);
        assert_eq!(pixels.len(), 4 * 4 * 4);
        for texel in pixels.as_chunks::<4>().0 {
            assert_eq!(*texel, [255, 0, 0, 255]);
        }
    }

    #[test]
    fn bc1_interpolation_modes() {
        let opaque = [0xFF, 0xFF, 0x00, 0x00, 0b1110_0100, 0, 0, 0];
        let pixels = decode_bc1(&opaque, 4, 1);
        assert_eq!(&pixels[0..4], [255, 255, 255, 255]);
        assert_eq!(&pixels[4..8], [0, 0, 0, 255]);
        assert_eq!(&pixels[8..12], [170, 170, 170, 255]);
        assert_eq!(&pixels[12..16], [85, 85, 85, 255]);

        let punch = [0x00, 0x00, 0xFF, 0xFF, 0b1110_0100, 0, 0, 0];
        let pixels = decode_bc1(&punch, 4, 1);
        assert_eq!(&pixels[8..12], [127, 127, 127, 255]);
        assert_eq!(&pixels[12..16], [0, 0, 0, 0]);
    }

    #[test]
    fn bc3_alpha_independent_of_colour() {
        let mut block = [0u8; 16];
        block[0] = 255;
        block[1] = 0;
        let selectors: u64 = (1 << 3) | (2 << 6);
        block[2..8].copy_from_slice(&selectors.to_le_bytes()[..6]);
        block[8..16].copy_from_slice(&solid_bc1(0x07E0));

        let pixels = decode_bc3(&block, 4, 1);
        assert_eq!(pixels[3], 255);
        assert_eq!(pixels[7], 0);
        assert_eq!(pixels[11], (6 * 255 / 7) as u8);
        assert_eq!(&pixels[0..3], [0, 255, 0]);
    }

    #[test]
    fn sub_block_mip_is_cropped() {
        let pixels = decode_bc1(&solid_bc1(0xFFFF), 2, 2);
        assert_eq!(pixels.len(), 2 * 2 * 4);
        assert!(pixels.iter().all(|byte| *byte == 255));

        let pixels = decode_bc1(&solid_bc1(0xFFFF), 1, 1);
        assert_eq!(pixels, vec![255, 255, 255, 255]);
    }

    #[test]
    fn truncated_bc_payload_safe() {
        let pixels = decode_bc1(&[0u8; 8], 8, 8);
        assert_eq!(pixels.len(), 8 * 8 * 4);
    }
}
