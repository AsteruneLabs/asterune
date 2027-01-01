use rayon::prelude::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MipContent {
    Color,
    Linear,
    Normal,
    PackedNormal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MipLevel {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

const LOBES: f32 = 3.0;

const PARALLEL_TEXELS: usize = 64 * 1024;

const BAND_ROWS: usize = 32;

const COVERAGE_CUTOFF: f32 = 0.5;

const NORMAL_NOISE: f32 = 1e-4;

fn normal_variance_levels(size: u32, packed: &[u8], strength: f32, levels: u32) -> Vec<Vec<f32>> {
    let size = size as usize;
    let mut normals: Vec<glam::Vec3> = packed
        .as_chunks::<4>()
        .0
        .iter()
        .take(size * size)
        .map(|texel| {
            let x = (f32::from(texel[3]) / 127.5 - 1.0) * strength;
            let y = (f32::from(texel[1]) / 127.5 - 1.0) * strength;
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            glam::Vec3::new(x, y, z).normalize_or(glam::Vec3::Z)
        })
        .collect();
    let mut side = size;
    let mut out = Vec::with_capacity(levels as usize);
    for level in 0..levels {
        if level > 0 && side > 1 {
            let half = side / 2;
            normals = (0..half * half)
                .map(|index| {
                    let at = index / half * 2 * side + index % half * 2;
                    (normals[at] + normals[at + 1] + normals[at + side] + normals[at + side + 1])
                        * 0.25
                })
                .collect();
            side = half;
        }
        out.push(
            normals
                .iter()
                .map(|mean| {
                    let length = mean.length().clamp(0.05, 1.0);
                    ((1.0 - length) / length - NORMAL_NOISE).max(0.0)
                })
                .collect(),
        );
    }
    out
}

pub fn surface_mip_levels(
    size: u32,
    surface: &[u8],
    normal: &[u8],
    normal_strength: f32,
    roughness: f32,
    levels: u32,
) -> Vec<MipLevel> {
    let mut chain = mip_levels(size, size, surface, MipContent::Linear, Some(levels));
    let spreads = normal_variance_levels(size, normal, normal_strength, chain.len() as u32 + 1);
    let scale = roughness.max(1e-3);
    for (level, spread) in chain.iter_mut().zip(&spreads[1..]) {
        for (texel, spread) in level.pixels.as_chunks_mut::<4>().0.iter_mut().zip(spread) {
            let alpha = (f32::from(texel[1]) / 255.0 * scale).powi(2);
            let widened = (alpha * alpha + 2.0 * spread).sqrt().sqrt();
            texel[1] = ((widened / scale).min(1.0) * 255.0).round() as u8;
        }
    }
    chain
}

struct Plane {
    width: usize,
    height: usize,
    texels: Vec<[f32; 4]>,
}

pub fn mip_levels(
    width: u32,
    height: u32,
    pixels: &[u8],
    content: MipContent,
    levels: Option<u32>,
) -> Vec<MipLevel> {
    let all = width.max(height).max(1).ilog2();
    let levels = levels.map_or(all, |levels| levels.min(all)) as usize;
    if levels == 0 {
        return Vec::new();
    }
    let texels = pixels.as_chunks::<4>().0;
    let coverage =
        (content == MipContent::Color && is_cut_out(pixels)).then(|| stored_alpha_coverage(texels));
    let mut chain = Vec::with_capacity(levels);
    let table = decode_table();
    let (width, height) = (width as usize, height as usize);
    let mut plane = downsample(width, height, |y, row| {
        for (out, texel) in row.iter_mut().zip(&texels[y * width..]) {
            *out = decode(table, texel, content);
        }
    });
    for level in 0..levels {
        if level > 0 {
            plane = downsample(plane.width, plane.height, |y, row| {
                row.copy_from_slice(&plane.texels[y * plane.width..][..plane.width]);
            });
        }
        let scale = coverage.map_or(1.0, |target| coverage_scale(&plane.texels, target));
        chain.push(encode(&plane, content, scale));
    }
    chain
}

fn srgb_to_linear(code: u8) -> f32 {
    let value = f32::from(code) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn decode_table() -> &'static [f32; 256] {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|code| srgb_to_linear(code as u8)))
}

fn encode_table() -> &'static [u8] {
    static TABLE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=u16::MAX)
            .map(|step| {
                let light = f32::from(step) / f32::from(u16::MAX);
                (linear_to_srgb(light) * 255.0).round().clamp(0.0, 255.0) as u8
            })
            .collect()
    })
}

fn decode(table: &[f32; 256], &[r, g, b, a]: &[u8; 4], content: MipContent) -> [f32; 4] {
    let alpha = f32::from(a) / 255.0;
    match content {
        MipContent::Color => [
            table[r as usize] * alpha,
            table[g as usize] * alpha,
            table[b as usize] * alpha,
            alpha,
        ],
        MipContent::Linear => [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            alpha,
        ],
        MipContent::Normal => {
            let n = glam::Vec3::new(
                f32::from(r) / 127.5 - 1.0,
                f32::from(g) / 127.5 - 1.0,
                f32::from(b) / 127.5 - 1.0,
            )
            .normalize_or(glam::Vec3::Z);
            [n.x, n.y, n.z, alpha]
        }
        MipContent::PackedNormal => {
            let (x, y) = (f32::from(a) / 127.5 - 1.0, f32::from(g) / 127.5 - 1.0);
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let n = glam::Vec3::new(x, y, z).normalize_or(glam::Vec3::Z);
            [n.x, n.y, n.z, 1.0]
        }
    }
}

fn encode(plane: &Plane, content: MipContent, alpha_scale: f32) -> MipLevel {
    let encode = encode_table();
    let unit = |value: f32| (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut raw = vec![0u8; plane.texels.len() * 4];
    let work = |(out, texel): (&mut [u8; 4], &[f32; 4])| {
        let alpha = unit(texel[3] * alpha_scale);
        *out = match content {
            MipContent::Color => {
                let weight = if texel[3] > 1.0 / 512.0 {
                    texel[3]
                } else {
                    1.0
                };
                let light = |value: f32| {
                    encode[((value / weight).clamp(0.0, 1.0) * f32::from(u16::MAX) + 0.5) as usize]
                };
                [light(texel[0]), light(texel[1]), light(texel[2]), alpha]
            }
            MipContent::Linear => [unit(texel[0]), unit(texel[1]), unit(texel[2]), alpha],
            MipContent::Normal => {
                let mut n = glam::Vec3::new(texel[0], texel[1], texel[2]);
                if n.length_squared() > 1.0 {
                    n = n.normalize();
                }
                let code = |value: f32| unit(value * 0.5 + 0.5);
                [code(n.x), code(n.y), code(n.z), alpha]
            }
            MipContent::PackedNormal => {
                let n = glam::Vec3::new(texel[0], texel[1], texel[2]).normalize_or(glam::Vec3::Z);
                let code = |value: f32| unit(value * 0.5 + 0.5);
                let (x, y) = (code(n.x), code(n.y));
                [y, y, y, x]
            }
        };
    };
    let out = raw.as_chunks_mut::<4>().0;
    if plane.texels.len() >= PARALLEL_TEXELS {
        out.par_iter_mut()
            .zip(plane.texels.par_iter())
            .for_each(work);
    } else {
        out.iter_mut().zip(plane.texels.iter()).for_each(work);
    }
    MipLevel {
        width: plane.width as u32,
        height: plane.height as u32,
        pixels: raw,
    }
}

fn lanczos(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-6 {
        return 1.0;
    }
    if x >= LOBES {
        return 0.0;
    }
    let pi_x = std::f32::consts::PI * x;
    LOBES * pi_x.sin() * (pi_x / LOBES).sin() / (pi_x * pi_x)
}

fn taps(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f32 / to as f32;
    let last = from as isize - 1;
    (0..to)
        .map(|out| {
            if from == to {
                return (out, vec![1.0]);
            }
            let centre = (out as f32 + 0.5) * scale - 0.5;
            let reach = LOBES * scale;
            let first = (centre - reach).ceil() as isize;
            let end = (centre + reach).floor() as isize;
            let start = first.clamp(0, last);
            let mut weights = vec![0.0f32; (end.clamp(0, last) - start + 1) as usize];
            let mut sum = 0.0;
            for at in first..=end {
                let weight = lanczos((at as f32 - centre) / scale);
                weights[(at.clamp(0, last) - start) as usize] += weight;
                sum += weight;
            }
            for weight in &mut weights {
                *weight /= sum;
            }
            (start as usize, weights)
        })
        .collect()
}

fn gather(row: &[[f32; 4]], start: usize, weights: &[f32]) -> [f32; 4] {
    let mut sum = glam::Vec4::ZERO;
    for (texel, weight) in row[start..start + weights.len()].iter().zip(weights) {
        sum += glam::Vec4::from_array(*texel) * *weight;
    }
    sum.to_array()
}

fn downsample(width: usize, height: usize, read: impl Fn(usize, &mut [[f32; 4]]) + Sync) -> Plane {
    let (half_width, half_height) = ((width / 2).max(1), (height / 2).max(1));
    let across = taps(width, half_width);
    let down = taps(height, half_height);
    let mut texels = vec![[0.0f32; 4]; half_width * half_height];
    let band = |(index, out): (usize, &mut [[f32; 4]])| {
        let rows = &down[index * BAND_ROWS..][..out.len() / half_width];
        let first = rows.iter().map(|(start, _)| *start).min().unwrap_or(0);
        let end = rows
            .iter()
            .map(|(start, weights)| start + weights.len())
            .max()
            .unwrap_or(0);
        let mut source = vec![[0.0f32; 4]; width];
        let mut wide = vec![[0.0f32; 4]; half_width * (end - first)];
        for (y, out) in wide.chunks_mut(half_width).enumerate() {
            read(first + y, &mut source);
            for (texel, (start, weights)) in out.iter_mut().zip(&across) {
                *texel = gather(&source, *start, weights);
            }
        }
        for (out, (start, weights)) in out.chunks_mut(half_width).zip(rows) {
            for (row, weight) in wide[(start - first) * half_width..]
                .chunks(half_width)
                .zip(weights)
            {
                for (sum, texel) in out.iter_mut().zip(row) {
                    *sum = (glam::Vec4::from_array(*sum)
                        + glam::Vec4::from_array(*texel) * *weight)
                        .to_array();
                }
            }
        }
    };
    let bands = texels.chunks_mut(half_width * BAND_ROWS);
    if width * height >= PARALLEL_TEXELS {
        bands.enumerate().par_bridge().for_each(band);
    } else {
        bands.enumerate().for_each(band);
    }
    Plane {
        width: half_width,
        height: half_height,
        texels,
    }
}

pub fn is_cut_out(pixels: &[u8]) -> bool {
    let mut clear = 0usize;
    let mut between = 0usize;
    let texels = pixels.as_chunks::<4>().0;
    for texel in texels {
        match texel[3] {
            0..=15 => clear += 1,
            16..=239 => between += 1,
            _ => {}
        }
    }
    let total = texels.len().max(1);
    clear > 0 && clear * 1000 >= total && between * 10 < total
}

fn stored_alpha_coverage(texels: &[[u8; 4]]) -> f32 {
    let passing = texels
        .iter()
        .filter(|texel| f32::from(texel[3]) / 255.0 >= COVERAGE_CUTOFF)
        .count();
    passing as f32 / texels.len().max(1) as f32
}

fn alpha_coverage(texels: &[[f32; 4]], scale: f32) -> f32 {
    let passing = texels
        .iter()
        .filter(|texel| texel[3] * scale >= COVERAGE_CUTOFF)
        .count();
    passing as f32 / texels.len().max(1) as f32
}

fn coverage_scale(texels: &[[f32; 4]], target: f32) -> f32 {
    let (mut low, mut high) = (0.0f32, 4.0f32);
    for _ in 0..12 {
        let middle = 0.5 * (low + high);
        if alpha_coverage(texels, middle) < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_1_SQRT_2;

    use super::*;

    fn picture(width: u32, height: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| texel(x, y))
            .collect()
    }

    fn texel(level: &MipLevel, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * level.width + x) * 4) as usize;
        level.pixels[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn chain_runs_to_one_texel_on_both_axes() {
        let chain = mip_levels(16, 4, &[0; 16 * 4 * 4], MipContent::Linear, None);
        let sizes: Vec<_> = chain
            .iter()
            .map(|level| (level.width, level.height))
            .collect();
        assert_eq!(sizes, [(8, 2), (4, 1), (2, 1), (1, 1)]);
        let odd = mip_levels(5, 3, &[0; 5 * 3 * 4], MipContent::Color, None);
        assert_eq!(
            odd.iter()
                .map(|level| (level.width, level.height))
                .collect::<Vec<_>>(),
            [(2, 1), (1, 1)]
        );
        assert_eq!(
            mip_levels(16, 4, &[0; 16 * 4 * 4], MipContent::Linear, Some(2)).len(),
            2
        );
    }

    #[test]
    fn colour_is_averaged_as_light() {
        let checker = picture(8, 8, |x, y| {
            if (x + y) % 2 == 0 {
                [0, 0, 0, 255]
            } else {
                [255; 4]
            }
        });
        let chain = mip_levels(8, 8, &checker, MipContent::Color, None);
        assert!((185..=191).contains(&texel(chain.last().unwrap(), 0, 0)[0]));
        let linear = mip_levels(8, 8, &checker, MipContent::Linear, None);
        assert!((126..=129).contains(&texel(linear.last().unwrap(), 0, 0)[0]));
    }

    #[test]
    fn flat_pictures_stay_flat() {
        let flat = picture(32, 16, |_, _| [90, 140, 200, 255]);
        for level in mip_levels(32, 16, &flat, MipContent::Color, None) {
            assert!(
                level
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|t| *t == [90, 140, 200, 255])
            );
        }
    }

    #[test]
    fn mip_rows_align_across_bands() {
        let ramp = picture(4, 512, |_, y| [(y / 2) as u8; 4]);
        let half = &mip_levels(4, 512, &ramp, MipContent::Linear, None)[0];
        assert!(half.height as usize > 2 * BAND_ROWS);
        for y in 4..half.height - 4 {
            let code = u32::from(texel(half, 1, y)[0]);
            assert!(code.abs_diff(y) <= 1, "{code} in row {y}");
        }
    }

    #[test]
    fn mip_normals_keep_averaged_length() {
        let code = |value: f32| ((value * 0.5 + 0.5) * 255.0).round() as u8;
        let tilted = picture(8, 8, |x, _| {
            let x = if x.is_multiple_of(2) {
                FRAC_1_SQRT_2
            } else {
                -FRAC_1_SQRT_2
            };
            [code(x), code(0.0), code(FRAC_1_SQRT_2), 255]
        });
        let level = &mip_levels(8, 8, &tilted, MipContent::Normal, None)[2];
        let [r, g, b, _] = texel(level, 0, 0);
        let n = glam::Vec3::new(r as f32, g as f32, b as f32) / 127.5 - glam::Vec3::ONE;
        assert!(n.x.abs() < 0.05, "{n}");
        assert!((n.length() - FRAC_1_SQRT_2).abs() < 0.05, "{n}");
    }

    #[test]
    fn packed_normals_keep_layout_and_average_as_vectors() {
        let code = |value: f32| ((value * 0.5 + 0.5) * 255.0).round() as u8;
        let same = picture(8, 8, |_, _| [code(0.3), code(0.3), code(0.3), code(0.5)]);
        let level = &mip_levels(8, 8, &same, MipContent::PackedNormal, None)[1];
        let [r, g, b, a] = texel(level, 1, 1);
        assert!(r == g && g == b);
        assert!(
            (i32::from(a) - i32::from(code(0.5))).abs() <= 1
                && (i32::from(r) - i32::from(code(0.3))).abs() <= 1
        );
        let opposite = picture(8, 8, |x, _| {
            let x = if x.is_multiple_of(2) { 0.6 } else { -0.6 };
            [128, 128, 128, code(x)]
        });
        let level = &mip_levels(8, 8, &opposite, MipContent::PackedNormal, None)[2];
        assert!((i32::from(texel(level, 0, 0)[3]) - 128).abs() <= 2);
    }

    #[test]
    fn cut_outs_keep_coverage() {
        let sparse = picture(64, 64, |x, y| {
            let hash = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 1000;
            [200, 200, 200, if hash < 300 { 255 } else { 0 }]
        });
        assert!(is_cut_out(&sparse));
        let coverage = |pixels: &[u8]| {
            let texels = pixels.as_chunks::<4>().0;
            texels.iter().filter(|t| t[3] >= 128).count() as f32 / texels.len() as f32
        };
        let target = coverage(&sparse);
        for level in mip_levels(64, 64, &sparse, MipContent::Color, Some(4)) {
            assert!(
                (coverage(&level.pixels) - target).abs() < 0.1,
                "{} vs {target}",
                coverage(&level.pixels)
            );
        }
        let plain = mip_levels(64, 64, &sparse, MipContent::Linear, None);
        assert!(coverage(&plain[2].pixels) < target * 0.5);
    }

    #[test]
    fn blended_alpha_is_not_cut_out() {
        assert!(!is_cut_out(&picture(16, 16, |x, _| [
            0,
            0,
            0,
            (x * 16) as u8
        ])));
        assert!(!is_cut_out(&picture(4, 4, |_, _| [0, 0, 0, 255])));
    }

    fn ridges() -> (Vec<u8>, Vec<u8>) {
        let normal = picture(8, 8, |x, _| {
            let lean = if x % 2 == 0 { 37 } else { 218 };
            [128, 128, 128, lean]
        });
        (normal, picture(8, 8, |_, _| [200, 51, 30, 255]))
    }

    #[test]
    fn averaged_bumps_become_roughness() {
        let (normal, surface) = ridges();
        let levels = surface_mip_levels(8, &surface, &normal, 1.0, 1.0, 3);
        assert_eq!(
            levels.iter().map(|level| level.width).collect::<Vec<_>>(),
            [4, 2, 1]
        );
        for texel in levels.iter().flat_map(|level| level.pixels.as_chunks().0) {
            let [occlusion, roughness, metalness, _]: [u8; 4] = *texel;
            assert_eq!((occlusion, metalness), (200, 30));
            assert!((242..=245).contains(&roughness), "{roughness}");
        }
    }

    #[test]
    fn normal_averaging_respects_material_scale() {
        let (normal, surface) = ridges();
        let roughness = |strength, scale| {
            surface_mip_levels(8, &surface, &normal, strength, scale, 1)[0].pixels[1]
        };
        assert_eq!(roughness(0.0, 1.0), 51, "bumps turned off");
        assert!((71..=74).contains(&roughness(0.1, 1.0)));
        assert!((134..=138).contains(&roughness(0.1, 0.5)));
    }

    #[test]
    fn rounding_noise_preserves_polished_surface() {
        let surface = picture(16, 16, |_, _| [255, 8, 0, 255]);
        let normal = picture(16, 16, |x, y| {
            let wobble = |seed: u32| 127 + ((x * 7 + y * 13 + seed) % 3) as u8;
            let y = wobble(1);
            [y, y, y, wobble(5)]
        });
        for level in surface_mip_levels(16, &surface, &normal, 1.0, 1.0, 4) {
            for texel in level.pixels.as_chunks::<4>().0 {
                assert_eq!(texel[1], 8, "at {}", level.width);
            }
        }
    }

    #[test]
    fn transparent_texels_preserve_edge_brightness() {
        let sprite = picture(64, 64, |x, _| {
            if x < 32 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        for level in mip_levels(64, 64, &sprite, MipContent::Color, None) {
            for texel in level.pixels.as_chunks::<4>().0 {
                if texel[3] > 25 {
                    assert!(
                        texel[0] >= 250,
                        "{texel:?} at {}x{}",
                        level.width,
                        level.height
                    );
                }
            }
        }
    }
}
