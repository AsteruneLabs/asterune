use super::pack::MaterialPack;
use super::{
    BlockFormat, MapChunk, MapKind, MaterialAttribution, MaterialDefinition, MaterialManifest,
    MaterialParams,
};
use crate::assets::MaterialTuning;

pub const LAYER_SIZE: u32 = 1024;
pub const MIP_LEVELS: u32 = 11;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        (pixels.len() == (width as usize) * (height as usize) * 4 && width > 0 && height > 0)
            .then_some(Self {
                width,
                height,
                pixels,
            })
    }

    fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let x = x.min(self.width - 1) as usize;
        let y = y.min(self.height - 1) as usize;
        let at = (y * self.width as usize + x) * 4;
        [
            self.pixels[at],
            self.pixels[at + 1],
            self.pixels[at + 2],
            self.pixels[at + 3],
        ]
    }
}

fn to_565(color: [f32; 3]) -> u16 {
    let r = (color[0].clamp(0.0, 255.0) * 31.0 / 255.0 + 0.5) as u16;
    let g = (color[1].clamp(0.0, 255.0) * 63.0 / 255.0 + 0.5) as u16;
    let b = (color[2].clamp(0.0, 255.0) * 31.0 / 255.0 + 0.5) as u16;
    (r.min(31) << 11) | (g.min(63) << 5) | b.min(31)
}

fn from_565(color: u16) -> [f32; 3] {
    let r = ((color >> 11) & 31) as f32;
    let g = ((color >> 5) & 63) as f32;
    let b = (color & 31) as f32;
    [
        (r * 255.0 / 31.0).round(),
        (g * 255.0 / 63.0).round(),
        (b * 255.0 / 31.0).round(),
    ]
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn encode_color_block(texels: &[[u8; 4]; 16], out: &mut Vec<u8>) {
    let colors: Vec<[f32; 3]> = texels
        .iter()
        .map(|t| [f32::from(t[0]), f32::from(t[1]), f32::from(t[2])])
        .collect();
    let mut mean = [0.0f32; 3];
    for color in &colors {
        for channel in 0..3 {
            mean[channel] += color[channel] / 16.0;
        }
    }
    let mut covariance = [0.0f32; 6];
    for color in &colors {
        let d = [color[0] - mean[0], color[1] - mean[1], color[2] - mean[2]];
        covariance[0] += d[0] * d[0];
        covariance[1] += d[0] * d[1];
        covariance[2] += d[0] * d[2];
        covariance[3] += d[1] * d[1];
        covariance[4] += d[1] * d[2];
        covariance[5] += d[2] * d[2];
    }
    let mut axis = [1.0f32, 1.0, 1.0];
    for _ in 0..8 {
        let next = [
            covariance[0] * axis[0] + covariance[1] * axis[1] + covariance[2] * axis[2],
            covariance[1] * axis[0] + covariance[3] * axis[1] + covariance[4] * axis[2],
            covariance[2] * axis[0] + covariance[4] * axis[1] + covariance[5] * axis[2],
        ];
        let length = (next[0] * next[0] + next[1] * next[1] + next[2] * next[2]).sqrt();
        if length < 1e-6 {
            break;
        }
        axis = [next[0] / length, next[1] / length, next[2] / length];
    }
    let project = |color: &[f32; 3]| {
        (color[0] - mean[0]) * axis[0]
            + (color[1] - mean[1]) * axis[1]
            + (color[2] - mean[2]) * axis[2]
    };
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for color in &colors {
        let t = project(color);
        low = low.min(t);
        high = high.max(t);
    }
    let inset = (high - low) / 16.0;
    let (low, high) = (low + inset, high - inset);
    let point = |t: f32| {
        [
            mean[0] + axis[0] * t,
            mean[1] + axis[1] * t,
            mean[2] + axis[2] * t,
        ]
    };
    let mut first = to_565(point(high));
    let mut second = to_565(point(low));
    if first < second {
        std::mem::swap(&mut first, &mut second);
    }
    if first == second {
        out.extend_from_slice(&first.to_le_bytes());
        out.extend_from_slice(&second.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        return;
    }
    let a = from_565(first);
    let b = from_565(second);
    let palette = [
        a,
        b,
        [
            (2.0 * a[0] + b[0]) / 3.0,
            (2.0 * a[1] + b[1]) / 3.0,
            (2.0 * a[2] + b[2]) / 3.0,
        ],
        [
            (a[0] + 2.0 * b[0]) / 3.0,
            (a[1] + 2.0 * b[1]) / 3.0,
            (a[2] + 2.0 * b[2]) / 3.0,
        ],
    ];
    let mut selectors = 0u32;
    for (index, color) in colors.iter().enumerate() {
        let best = (0..4)
            .min_by(|x, y| {
                distance(*color, palette[*x])
                    .partial_cmp(&distance(*color, palette[*y]))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(0);
        selectors |= (best as u32) << (index * 2);
    }
    out.extend_from_slice(&first.to_le_bytes());
    out.extend_from_slice(&second.to_le_bytes());
    out.extend_from_slice(&selectors.to_le_bytes());
}

fn encode_green_block(texels: &[[u8; 4]; 16], out: &mut Vec<u8>) {
    let greens: [f32; 16] = std::array::from_fn(|index| f32::from(texels[index][1]));
    let (low, high) = greens
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), &green| {
            (low.min(green), high.max(green))
        });
    let step = |green: f32| green * 63.0 / 255.0;
    let near = |value: f32| (value.floor() as i32 - 1).max(0)..=(value.ceil() as i32 + 1).min(63);
    let expand = |green: i32| (green as f32 * 255.0 / 63.0).round();
    let mut best = (f32::INFINITY, 0i32, 0i32);
    for first in near(step(high)) {
        for second in near(step(low)) {
            if second > first {
                continue;
            }
            let (a, b) = (expand(first), expand(second));
            let palette = [a, b, (2.0 * a + b) / 3.0, (a + 2.0 * b) / 3.0];
            let error: f32 = greens
                .iter()
                .map(|green| {
                    palette
                        .iter()
                        .map(|shade| (green - shade).powi(2))
                        .fold(f32::INFINITY, f32::min)
                })
                .sum();
            if error < best.0 {
                best = (error, first, second);
            }
        }
    }
    let (_, first, second) = best;
    let (a, b) = (expand(first), expand(second));
    let palette = [a, b, (2.0 * a + b) / 3.0, (a + 2.0 * b) / 3.0];
    let mut selectors = 0u32;
    if first != second {
        for (index, green) in greens.iter().enumerate() {
            let pick = (0..4)
                .min_by(|x, y| {
                    (green - palette[*x])
                        .abs()
                        .total_cmp(&(green - palette[*y]).abs())
                })
                .unwrap_or(0);
            selectors |= (pick as u32) << (index * 2);
        }
    }
    let pack = |green: i32| {
        let five = ((expand(green) * 31.0 / 255.0) + 0.5) as u16;
        (five.min(31) << 11) | ((green as u16) << 5) | five.min(31)
    };
    let (mut c0, mut c1) = (pack(first), pack(second));
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
        let mut swapped = 0u32;
        for index in 0..16 {
            let pick = (selectors >> (index * 2)) & 3;
            let pick = match pick {
                0 => 1,
                1 => 0,
                2 => 3,
                _ => 2,
            };
            swapped |= pick << (index * 2);
        }
        selectors = swapped;
    }
    out.extend_from_slice(&c0.to_le_bytes());
    out.extend_from_slice(&c1.to_le_bytes());
    out.extend_from_slice(&selectors.to_le_bytes());
}

fn encode_alpha_block(texels: &[[u8; 4]; 16], channel: usize, out: &mut Vec<u8>) {
    let high = texels.iter().map(|t| t[channel]).max().unwrap_or(255);
    let low = texels.iter().map(|t| t[channel]).min().unwrap_or(255);
    if high == low {
        out.extend_from_slice(&[high, low]);
        out.extend_from_slice(&[0; 6]);
        return;
    }
    let (a, b) = (f32::from(high), f32::from(low));
    let palette: [f32; 8] = [
        a,
        b,
        (6.0 * a + b) / 7.0,
        (5.0 * a + 2.0 * b) / 7.0,
        (4.0 * a + 3.0 * b) / 7.0,
        (3.0 * a + 4.0 * b) / 7.0,
        (2.0 * a + 5.0 * b) / 7.0,
        (a + 6.0 * b) / 7.0,
    ];
    let mut selectors = 0u64;
    for (index, texel) in texels.iter().enumerate() {
        let value = f32::from(texel[channel]);
        let best = (0..8)
            .min_by(|x, y| {
                (value - palette[*x])
                    .abs()
                    .partial_cmp(&(value - palette[*y]).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(0);
        selectors |= (best as u64) << (index * 3);
    }
    out.extend_from_slice(&[high, low]);
    out.extend_from_slice(&selectors.to_le_bytes()[..6]);
}

pub fn encode_level(image: &Rgba, format: BlockFormat) -> Vec<u8> {
    encode_level_of(image, format, super::mips::MipContent::Color)
}

pub fn encode_level_of(
    image: &Rgba,
    format: BlockFormat,
    content: super::mips::MipContent,
) -> Vec<u8> {
    let packed_normal = content == super::mips::MipContent::PackedNormal;
    let blocks_x = image.width.div_ceil(4).max(1);
    let blocks_y = image.height.div_ceil(4).max(1);
    let mut out = Vec::with_capacity((blocks_x * blocks_y * format.block_bytes()) as usize);
    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let mut texels = [[0u8; 4]; 16];
            for y in 0..4 {
                for x in 0..4 {
                    texels[(y * 4 + x) as usize] = image.texel(bx * 4 + x, by * 4 + y);
                }
            }
            match format {
                BlockFormat::Bc3 => {
                    encode_alpha_block(&texels, 3, &mut out);
                    if packed_normal {
                        encode_green_block(&texels, &mut out);
                    } else {
                        encode_color_block(&texels, &mut out);
                    }
                }
                BlockFormat::Bc1 => encode_color_block(&texels, &mut out),
                BlockFormat::Bc4 => encode_alpha_block(&texels, 0, &mut out),
            }
        }
    }
    out
}

pub fn encode_mip_chain(
    image: &Rgba,
    format: BlockFormat,
    levels: u32,
    content: super::mips::MipContent,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(format.mip_chain_bytes(image.width, levels));
    out.extend(encode_level_of(image, format, content));
    out.extend(encode_lower_levels(image, format, levels, content));
    out
}

pub fn encode_lower_levels(
    image: &Rgba,
    format: BlockFormat,
    levels: u32,
    content: super::mips::MipContent,
) -> Vec<u8> {
    let below = levels.saturating_sub(1);
    let smaller = super::mips::mip_levels(
        image.width,
        image.height,
        &image.pixels,
        content,
        Some(below),
    );
    encode_smaller(image, smaller, format, below, content)
}

fn encode_smaller(
    image: &Rgba,
    smaller: Vec<super::mips::MipLevel>,
    format: BlockFormat,
    count: u32,
    content: super::mips::MipContent,
) -> Vec<u8> {
    let mut smaller = smaller.into_iter();
    let mut out = Vec::new();
    let mut last = image.clone();
    for _ in 0..count {
        if let Some(level) = smaller.next() {
            last = Rgba::new(level.width, level.height, level.pixels).expect("a whole level");
        }
        out.extend(encode_level_of(&last, format, content));
    }
    out
}

pub fn encode_surface_chain(
    surface: &Rgba,
    normal: &Rgba,
    normal_strength: f32,
    roughness: f32,
    levels: u32,
) -> Vec<u8> {
    let content = super::mips::MipContent::Linear;
    let below = levels.saturating_sub(1);
    let smaller = super::mips::surface_mip_levels(
        surface.width,
        &surface.pixels,
        &normal.pixels,
        normal_strength,
        roughness,
        below,
    );
    let mut out = encode_level_of(surface, BlockFormat::Bc1, content);
    out.extend(encode_smaller(
        surface,
        smaller,
        BlockFormat::Bc1,
        below,
        content,
    ));
    out
}

pub fn decode_level(bytes: &[u8], size: u32, format: BlockFormat) -> Vec<[u8; 4]> {
    let blocks = size.div_ceil(4).max(1) as usize;
    let size = size as usize;
    let mut out = vec![[0u8, 0, 0, 255]; size * size];
    let block_bytes = format.block_bytes() as usize;
    for by in 0..blocks {
        for bx in 0..blocks {
            let at = (by * blocks + bx) * block_bytes;
            let Some(block) = bytes.get(at..at + block_bytes) else {
                return out;
            };
            let (alpha, color) = match format {
                BlockFormat::Bc3 => (
                    Some(decode_alpha_block(&block[..8])),
                    Some(decode_color_block(&block[8..])),
                ),
                BlockFormat::Bc1 => (None, Some(decode_color_block(block))),
                BlockFormat::Bc4 => (Some(decode_alpha_block(block)), None),
            };
            for y in 0..4 {
                for x in 0..4 {
                    let (px, py) = (bx * 4 + x, by * 4 + y);
                    if px >= size || py >= size {
                        continue;
                    }
                    let texel = &mut out[py * size + px];
                    let index = y * 4 + x;
                    if let Some(color) = &color {
                        texel[0] = color[index][0];
                        texel[1] = color[index][1];
                        texel[2] = color[index][2];
                    }
                    match (format, &alpha) {
                        (BlockFormat::Bc4, Some(values)) => {
                            texel[0] = values[index];
                            texel[1] = values[index];
                            texel[2] = values[index];
                        }
                        (_, Some(values)) => texel[3] = values[index],
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

fn decode_color_block(block: &[u8]) -> [[u8; 3]; 16] {
    let first = u16::from_le_bytes([block[0], block[1]]);
    let second = u16::from_le_bytes([block[2], block[3]]);
    let selectors = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let (a, b) = (from_565(first), from_565(second));
    let mix = |wa: f32, wb: f32| {
        [
            (a[0] * wa + b[0] * wb).round(),
            (a[1] * wa + b[1] * wb).round(),
            (a[2] * wa + b[2] * wb).round(),
        ]
    };
    let palette = if first > second {
        [a, b, mix(2.0 / 3.0, 1.0 / 3.0), mix(1.0 / 3.0, 2.0 / 3.0)]
    } else {
        [a, b, mix(0.5, 0.5), [0.0; 3]]
    };
    std::array::from_fn(|index| {
        let entry = palette[((selectors >> (index * 2)) & 3) as usize];
        [entry[0] as u8, entry[1] as u8, entry[2] as u8]
    })
}

fn decode_alpha_block(block: &[u8]) -> [u8; 16] {
    let (a, b) = (f32::from(block[0]), f32::from(block[1]));
    let palette: [f32; 8] = if block[0] > block[1] {
        [
            a,
            b,
            (6.0 * a + b) / 7.0,
            (5.0 * a + 2.0 * b) / 7.0,
            (4.0 * a + 3.0 * b) / 7.0,
            (3.0 * a + 4.0 * b) / 7.0,
            (2.0 * a + 5.0 * b) / 7.0,
            (a + 6.0 * b) / 7.0,
        ]
    } else {
        [
            a,
            b,
            (4.0 * a + b) / 5.0,
            (3.0 * a + 2.0 * b) / 5.0,
            (2.0 * a + 3.0 * b) / 5.0,
            (a + 4.0 * b) / 5.0,
            0.0,
            255.0,
        ]
    };
    let mut bits = [0u8; 8];
    bits[..6].copy_from_slice(&block[2..8]);
    let selectors = u64::from_le_bytes(bits);
    std::array::from_fn(|index| palette[((selectors >> (index * 3)) & 7) as usize].round() as u8)
}

pub const HEIGHT_SIZE: u32 = LAYER_SIZE / 2;

pub fn encode_height_chain(height: &[f32], size: u32) -> Vec<u8> {
    let levels = size.max(1).ilog2() + 1;
    let mut out = Vec::with_capacity(BlockFormat::Bc4.mip_chain_bytes(size, levels));
    let mut level = height.to_vec();
    let mut edge = size as usize;
    for index in 0..levels {
        if index > 0 {
            level = super::height::halve(&level, edge);
            edge = (edge / 2).max(1);
        }
        let pixels = level
            .iter()
            .flat_map(|value| {
                let byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                [byte, byte, byte, 255]
            })
            .collect();
        let image = Rgba::new(edge as u32, edge as u32, pixels).expect("square level");
        out.extend(encode_level(&image, BlockFormat::Bc4));
    }
    out
}

pub fn height_from_packed_normals(texels: &[[u8; 4]], size: u32) -> Vec<f32> {
    let normals: Vec<[f32; 2]> = texels
        .iter()
        .map(|texel| {
            [
                f32::from(texel[3]) / 255.0 * 2.0 - 1.0,
                f32::from(texel[1]) / 255.0 * 2.0 - 1.0,
            ]
        })
        .collect();
    let mut height = super::height::derive_height(&normals, size as usize);
    let mut edge = size;
    while edge > HEIGHT_SIZE {
        height = super::height::halve(&height, edge as usize);
        edge /= 2;
    }
    height
}

fn height_from_picture(picture: &Rgba) -> Vec<f32> {
    let texels = picture.pixels.as_chunks::<4>().0;
    let mut height: Vec<f32> = texels
        .iter()
        .map(|texel| f32::from(texel[0]) / 255.0)
        .collect();
    let mut edge = picture.width;
    while edge > HEIGHT_SIZE {
        height = super::height::halve(&height, edge as usize);
        edge /= 2;
    }
    let mut sorted = height.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let past = sorted.len() / 200;
    let (low, high) = (sorted[past], sorted[sorted.len() - 1 - past]);
    if high - low < 1.0 / 255.0 {
        return vec![0.5; height.len()];
    }
    for value in &mut height {
        *value = ((*value - low) / (high - low)).clamp(0.0, 1.0);
    }
    height
}

#[derive(Clone, Debug, Default)]
pub struct ProjectMaps {
    pub color: Option<Rgba>,
    pub normal: Option<Rgba>,
    pub roughness: Option<Rgba>,
    pub metalness: Option<Rgba>,
    pub occlusion: Option<Rgba>,
    pub height: Option<Rgba>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError(pub String);

impl std::fmt::Display for CompileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl std::error::Error for CompileError {}

pub fn compile_project_material(
    id: &str,
    display_name: &str,
    base: &str,
    tuning: MaterialTuning,
    maps: &ProjectMaps,
) -> Result<MaterialPack, CompileError> {
    let size = LAYER_SIZE;
    let check = |label: &str, map: &Option<Rgba>| -> Result<(), CompileError> {
        match map {
            Some(image) if image.width != size || image.height != size => {
                Err(CompileError(format!(
                    "the {label} map is {}x{}, not {size}x{size}",
                    image.width, image.height
                )))
            }
            _ => Ok(()),
        }
    };
    check("color", &maps.color)?;
    check("normal", &maps.normal)?;
    check("roughness", &maps.roughness)?;
    check("metalness", &maps.metalness)?;
    check("occlusion", &maps.occlusion)?;
    check("height", &maps.height)?;
    let color = maps
        .color
        .as_ref()
        .ok_or_else(|| CompileError("a material needs a color map".into()))?;

    let texels = (size * size) as usize;
    let mut payload = Vec::new();
    let mut definition = MaterialDefinition::new(base);
    let mut push = |kind: MapKind, chain: Vec<u8>, format: BlockFormat, layer: Option<u32>| {
        definition.maps.push(kind);
        definition.chunks.push(MapChunk {
            map: kind,
            offset: payload.len() as u64,
            length: chain.len() as u64,
            format,
            size: layer,
        });
        payload.extend(chain);
    };
    use super::mips::MipContent;
    let chain = |image: &Rgba, format: BlockFormat, content: MipContent| {
        encode_mip_chain(image, format, MIP_LEVELS, content)
    };
    let tuning = tuning.clamped();

    let mut opaque = color.pixels.clone();
    for texel in opaque.as_chunks_mut::<4>().0 {
        texel[3] = 255;
    }
    push(
        MapKind::Color,
        chain(
            &Rgba::new(size, size, opaque).expect("sized above"),
            BlockFormat::Bc1,
            MipContent::Color,
        ),
        BlockFormat::Bc1,
        None,
    );

    let packed_normal = maps.normal.as_ref().map(|normal| {
        let packed = normal
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[x, y, ..]| [y, y, y, x])
            .collect();
        Rgba::new(size, size, packed).expect("sized above")
    });
    if let Some(packed) = &packed_normal {
        push(
            MapKind::Normal,
            chain(packed, BlockFormat::Bc3, MipContent::PackedNormal),
            BlockFormat::Bc3,
            None,
        );
    }
    let height = match (&maps.height, &packed_normal) {
        (Some(height), _) => Some(height_from_picture(height)),
        (None, Some(packed)) => Some(height_from_packed_normals(
            packed.pixels.as_chunks::<4>().0,
            size,
        )),
        (None, None) => None,
    };
    if let Some(height) = height {
        push(
            MapKind::Height,
            encode_height_chain(&height, HEIGHT_SIZE),
            BlockFormat::Bc4,
            Some(HEIGHT_SIZE),
        );
    }

    let mut roughness_factor = tuning.roughness;
    let glossy_bumps = packed_normal.is_some() && tuning.roughness < 1.0;
    if maps.occlusion.is_some()
        || maps.roughness.is_some()
        || maps.metalness.is_some()
        || glossy_bumps
    {
        roughness_factor = 1.0;
        let channel = |map: &Option<Rgba>, index: usize, fallback: u8| {
            map.as_ref()
                .map_or(fallback, |image| image.pixels[index * 4])
        };
        let mut surface = Vec::with_capacity(texels * 4);
        for index in 0..texels {
            let roughness = f32::from(channel(&maps.roughness, index, 255)) * tuning.roughness;
            surface.extend_from_slice(&[
                channel(&maps.occlusion, index, 255),
                roughness.round() as u8,
                channel(&maps.metalness, index, 0),
                255,
            ]);
        }
        let surface = Rgba::new(size, size, surface).expect("sized above");
        let surface = match &packed_normal {
            Some(normal) => encode_surface_chain(
                &surface,
                normal,
                tuning.normal_strength,
                roughness_factor,
                MIP_LEVELS,
            ),
            None => chain(&surface, BlockFormat::Bc1, MipContent::Linear),
        };
        push(MapKind::Surface, surface, BlockFormat::Bc1, None);
    }

    definition.params = MaterialParams {
        tiling: tuning.tiling,
        normal_strength: tuning.normal_strength,
        roughness: roughness_factor,
        metallic: maps.metalness.as_ref().map_or(0.0, |_| tuning.metallic),
        color_influence: tuning.color_influence,
        brightness: tuning.brightness,
        ..MaterialParams::default()
    };

    let manifest = MaterialManifest {
        id: id.to_owned(),
        name: display_name.to_owned(),
        description: String::new(),
        attribution: MaterialAttribution {
            author: "This project".to_owned(),
            license: "Project".to_owned(),
            ..Default::default()
        },
        layer_size: size,
        mip_levels: MIP_LEVELS,
        format: BlockFormat::Bc3,
        materials: vec![definition],
    };
    let bytes = MaterialPack::encode(&manifest, &payload)
        .map_err(|error| CompileError(error.to_string()))?;
    MaterialPack::parse(&bytes).map_err(|error| CompileError(error.to_string()))
}

#[cfg(test)]
mod tests;
