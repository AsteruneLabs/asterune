use glam::{Vec2, Vec4};
use rayon::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<Vec4>,
}

impl Picture {
    pub fn filled(width: u32, height: u32, value: Vec4) -> Self {
        Self {
            width,
            height,
            texels: vec![value; (width * height) as usize],
        }
    }

    pub fn from_fn(width: u32, height: u32, make: impl Fn(Vec2, u32, u32) -> Vec4 + Sync) -> Self {
        let mut texels = vec![Vec4::ZERO; (width * height) as usize];
        texels
            .par_chunks_mut(width as usize)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, texel) in row.iter_mut().enumerate() {
                    let uv = Vec2::new(
                        (x as f32 + 0.5) / width as f32,
                        (y as f32 + 0.5) / height as f32,
                    );
                    *texel = make(uv, x as u32, y as u32);
                }
            });
        Self {
            width,
            height,
            texels,
        }
    }

    pub fn at(&self, x: i64, y: i64) -> Vec4 {
        let x = x.rem_euclid(i64::from(self.width)) as usize;
        let y = y.rem_euclid(i64::from(self.height)) as usize;
        self.texels[y * self.width as usize + x]
    }

    pub fn sample(&self, uv: Vec2) -> Vec4 {
        let x = uv.x * self.width as f32 - 0.5;
        let y = uv.y * self.height as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let top = self.at(x0, y0).lerp(self.at(x0 + 1, y0), fx);
        let bottom = self.at(x0, y0 + 1).lerp(self.at(x0 + 1, y0 + 1), fx);
        top.lerp(bottom, fy)
    }

    pub fn resized(&self, width: u32, height: u32) -> Self {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        if width < self.width / 2 || height < self.height / 2 {
            let half = Self::from_fn(
                (self.width / 2).max(1),
                (self.height / 2).max(1),
                |_, x, y| {
                    let (x, y) = (i64::from(x) * 2, i64::from(y) * 2);
                    (self.at(x, y) + self.at(x + 1, y) + self.at(x, y + 1) + self.at(x + 1, y + 1))
                        * 0.25
                },
            );
            return half.resized(width, height);
        }
        Self::from_fn(width, height, |uv, _, _| self.sample(uv))
    }

    pub fn to_rgba8(&self) -> Vec<u8> {
        self.texels
            .iter()
            .flat_map(|texel| {
                texel
                    .to_array()
                    .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
            })
            .collect()
    }

    pub fn from_rgba8(width: u32, height: u32, rgba: &[u8]) -> Self {
        let texels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| {
                Vec4::new(
                    texel[0] as f32,
                    texel[1] as f32,
                    texel[2] as f32,
                    texel[3] as f32,
                ) / 255.0
            })
            .collect();
        Self {
            width,
            height,
            texels,
        }
    }
}

pub fn luminance(texel: Vec4) -> f32 {
    texel.x * 0.2126 + texel.y * 0.7152 + texel.z * 0.0722
}

fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

pub fn random(x: i32, y: i32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

pub fn gradient_noise(p: Vec2, period: i32, seed: u32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let (cx, cy) = (cell.x as i32, cell.y as i32);
    let corner = |dx: i32, dy: i32| {
        let (x, y) = ((cx + dx).rem_euclid(period), (cy + dy).rem_euclid(period));
        let angle = random(x, y, seed) * std::f32::consts::TAU;
        Vec2::new(angle.cos(), angle.sin()).dot(f - Vec2::new(dx as f32, dy as f32))
    };
    let (u, v) = (fade(f.x), fade(f.y));
    let bottom = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * u;
    let top = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * u;
    (bottom + (top - bottom) * v) * std::f32::consts::SQRT_2
}

pub fn fractal_noise(uv: Vec2, scale: i32, octaves: u32, roughness: f32, seed: u32) -> f32 {
    let (mut sum, mut weight, mut total) = (0.0, 1.0, 0.0);
    let mut period = scale.max(1);
    for octave in 0..octaves.clamp(1, 12) {
        sum +=
            gradient_noise(uv * period as f32, period, seed.wrapping_add(octave * 7919)) * weight;
        total += weight;
        weight *= roughness;
        period *= 2;
    }
    (sum / total * 0.5 + 0.5).clamp(0.0, 1.0)
}

pub fn cells(uv: Vec2, scale: i32, jitter: f32, seed: u32) -> (f32, f32, f32) {
    let scale = scale.max(1);
    let p = uv * scale as f32;
    let cell = p.floor();
    let (mut first, mut second, mut id) = (f32::MAX, f32::MAX, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (x, y) = (cell.x as i32 + dx, cell.y as i32 + dy);
            let (wx, wy) = (x.rem_euclid(scale), y.rem_euclid(scale));
            let offset = Vec2::new(random(wx, wy, seed), random(wx, wy, seed ^ 0x5bd1_e995))
                * jitter
                + Vec2::splat((1.0 - jitter) * 0.5);
            let distance = p.distance(Vec2::new(x as f32, y as f32) + offset);
            if distance < first {
                second = first;
                first = distance;
                id = random(wx, wy, seed ^ 0x2545_f491);
            } else if distance < second {
                second = distance;
            }
        }
    }
    (first, second, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_tiles_across_period() {
        for (a, b) in [
            (Vec2::new(0.0, 0.3), Vec2::new(1.0, 0.3)),
            (Vec2::new(0.42, 0.0), Vec2::new(0.42, 1.0)),
        ] {
            let (na, nb) = (
                fractal_noise(a, 4, 5, 0.5, 9),
                fractal_noise(b, 4, 5, 0.5, 9),
            );
            assert!((na - nb).abs() < 1e-4, "matching edges: {na} {nb}");
            let (ca, cb) = (cells(a, 5, 1.0, 3), cells(b, 5, 1.0, 3));
            assert!((ca.0 - cb.0).abs() < 1e-4 && ca.2 == cb.2, "cells tile");
        }
    }

    #[test]
    fn noise_varies_and_follows_seed() {
        let values: Vec<f32> = (0..64)
            .map(|i| fractal_noise(Vec2::new(i as f32 / 64.0, 0.37), 8, 4, 0.5, 1))
            .collect();
        let (low, high) = values
            .iter()
            .fold((1.0f32, 0.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!(high - low > 0.3, "it is not flat: {low}..{high}");
        assert!(values.iter().all(|v| (0.0..=1.0).contains(v)));
        let other = fractal_noise(Vec2::new(0.37, 0.37), 8, 4, 0.5, 2);
        assert_ne!(
            other,
            fractal_noise(Vec2::new(0.37, 0.37), 8, 4, 0.5, 1),
            "another seed, another texture"
        );
    }

    #[test]
    fn sampling_wraps_and_resizing_keeps_average() {
        let picture = Picture::from_fn(4, 4, |_, x, _| {
            Vec4::splat(if x % 2 == 0 { 0.0 } else { 1.0 })
        });
        assert_eq!(picture.at(-1, 0), picture.at(3, 0));
        let small = picture.resized(1, 1);
        assert!(
            (small.texels[0].x - 0.5).abs() < 1e-6,
            "{}",
            small.texels[0]
        );
        let bytes = picture.to_rgba8();
        assert_eq!(Picture::from_rgba8(4, 4, &bytes), picture);
    }
}
