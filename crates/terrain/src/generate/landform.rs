use asterune_core_types::terrain::generate::{Biome, GenerateOptions};
use glam::Vec2;

use crate::noise::Noise;

pub(super) const TUNING: f32 = 0.25;

#[derive(Clone, Copy, Debug)]
pub(super) struct Nature {
    pub(super) soft: f32,
    pub(super) steepest: f32,
    pub(super) rough: f32,
}

fn nature(biome: Biome) -> Nature {
    let (soft, steepest, rough) = match biome {
        Biome::Water => (0.15, 0.5, 0.5),
        Biome::Plains => (0.3, 0.7, 0.35),
        Biome::Dunes => (0.0, 0.62, 0.12),
        Biome::Mountains => (1.0, 1.3, 2.4),
        Biome::Arctic => (0.75, 1.1, 1.1),
        Biome::Marsh => (0.1, 0.5, 0.4),
        Biome::Hills => (0.4, 0.8, 0.45),
        Biome::Canyons => (1.0, 2.4, 0.7),
        Biome::Lavascape => (0.3, 1.0, 1.6),
    };
    Nature {
        soft,
        steepest,
        rough,
    }
}

pub(super) struct Landforms<'a> {
    options: &'a GenerateOptions,
    pub(super) noise: Noise,
    biomes: Vec<Biome>,
    pub(super) sea: f32,
    pub(super) span: f32,
}

pub(super) type Weights = ([(Biome, f32); 9], usize);

impl<'a> Landforms<'a> {
    pub(super) fn new(options: &'a GenerateOptions) -> Self {
        let mut biomes = options.biomes.clone();
        biomes.sort();
        biomes.dedup();
        if biomes.is_empty() {
            biomes.push(Biome::Plains);
        }
        Self {
            options,
            noise: Noise::new(options.seed),
            biomes,
            sea: options.sea() / TUNING,
            span: options.height() / TUNING * options.amplitude.clamp(0.25, 2.0),
        }
    }

    fn biome_of(&self, id: (i32, i32)) -> Biome {
        let pick = self.noise.layer(3).value2(id.0, id.1);
        self.biomes[((pick * self.biomes.len() as f32) as usize).min(self.biomes.len() - 1)]
    }

    pub(super) fn weights(&self, metres: Vec2) -> Weights {
        let p = metres / TUNING;
        let mut weights = [(Biome::Plains, 0.0); 9];
        if self.biomes.len() == 1 {
            weights[0] = (self.biomes[0], 1.0);
            return (weights, 1);
        }
        let size = (self.options.biome_size / TUNING).max(32.0);
        let warp = Vec2::new(
            self.noise.layer(40).fbm2(p / (size * 0.6), 3),
            self.noise.layer(41).fbm2(p / (size * 0.6), 3),
        ) * 0.35;
        let q = p / size + warp;
        let cell = q.floor();
        let (ix, iy) = (cell.x as i32, cell.y as i32);
        let mut points = [(0.0, Biome::Plains); 9];
        let mut point_count = 0;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy) = (ix + dx, iy + dy);
                let offset = Vec2::new(
                    self.noise.layer(1).value2(cx, cy),
                    self.noise.layer(2).value2(cx, cy),
                ) * 0.8
                    + Vec2::splat(0.1);
                let point = Vec2::new(cx as f32, cy as f32) + offset;
                points[point_count] = (point.distance(q), self.biome_of((cx, cy)));
                point_count += 1;
            }
        }
        let nearest = points.iter().map(|(d, _)| *d).fold(f32::MAX, f32::min);
        let blend = 0.22;
        let mut count = 0;
        for (distance, biome) in points {
            let w = (1.0 - (distance - nearest) / blend).max(0.0);
            let w = w * w * (3.0 - 2.0 * w);
            if w <= 0.0 {
                continue;
            }
            match weights[..count]
                .iter_mut()
                .find(|(known, _)| *known == biome)
            {
                Some(entry) => entry.1 += w,
                None => {
                    weights[count] = (biome, w);
                    count += 1;
                }
            }
        }
        let total: f32 = weights[..count].iter().map(|(_, w)| w).sum();
        for entry in &mut weights[..count] {
            entry.1 /= total.max(1e-6);
        }
        (weights, count)
    }

    fn landform(&self, biome: Biome, p: Vec2) -> f32 {
        let n = self.noise;
        let span = self.span;
        let sea = self.sea;
        match biome {
            Biome::Water => sea - span * 0.16 + n.layer(10).fbm2(p / 260.0, 4) * span * 0.06,
            Biome::Marsh => {
                let pools = n.layer(11).fbm2(p / 70.0, 4);
                sea + 1.0 + pools * 4.5 + n.layer(12).fbm2(p / 300.0, 2) * 2.0
            }
            Biome::Plains => {
                sea + 7.0
                    + (n.layer(13).fbm2(p / 420.0, 3) * 0.5 + 0.5) * span * 0.07
                    + n.layer(14).fbm2(p / 90.0, 4) * 2.5
            }
            Biome::Hills => {
                let rolling = n.layer(15).fbm2(p / 640.0, 3) * 0.6 + 0.5;
                let knolls = n.layer(48).fbm2(p / 210.0, 2) * 0.5 + 0.5;
                sea + 12.0 + rolling.max(0.0).powf(1.4) * span * 0.26 + knolls * span * 0.045
            }
            Biome::Mountains => {
                let bend = Vec2::new(
                    n.layer(42).fbm2(p / 300.0, 2),
                    n.layer(43).fbm2(p / 300.0, 2),
                ) * 70.0;
                let mass = smooth(n.layer(17).fbm2((p + bend) / 1100.0, 3) * 0.62 + 0.45);
                let ridges = n.layer(16).ridged2((p + bend) / 900.0, 2);
                sea + 16.0 + span * (0.2 + 0.62 * mass) * (0.5 + 0.5 * ridges)
            }
            Biome::Arctic => {
                let rolling = n.layer(18).fbm2(p / 260.0, 5) * 0.5 + 0.5;
                let ridges = n.layer(19).ridged2(p / 380.0, 4);
                sea + 8.0 + rolling * span * 0.18 + ridges * span * 0.12
            }
            Biome::Dunes => {
                let bend = n.layer(20).fbm2(p / 780.0, 2) * 1.7;
                let along = (p.x * 0.8 + p.y * 0.6) / 170.0 + bend;
                let at = along - along.floor();
                let crest = if at < 0.72 {
                    smooth(at / 0.72)
                } else {
                    1.0 - (at - 0.72) / 0.28
                };
                let tall = (n.layer(27).fbm2(p / 300.0, 2) * 0.9 + 0.62).clamp(0.12, 1.2);
                let ground = n.layer(21).fbm2(p / 700.0, 2) * 0.5 + 0.5;
                sea + 9.0 + crest * tall * 34.0 + ground * span * 0.09
            }
            Biome::Canyons => {
                let plateau = sea + span * 0.4 + n.layer(22).fbm2(p / 500.0, 3) * span * 0.05;
                let channel = n.layer(23).fbm2(p / 1000.0, 4).abs();
                let cut = 1.0 - smooth((channel - 0.025) / 0.075);
                let floor = sea + 6.0 + span * 0.05 + n.layer(24).fbm2(p / 60.0, 2) * 2.0;
                plateau + (floor - plateau) * cut
            }
            Biome::Lavascape => {
                let rough = n.layer(25).fbm2(p / 180.0, 5) * 0.5 + 0.5;
                let cells = n.layer(26).cells2(p / 140.0, 0.9);
                let crater = (1.0 - (cells[0].0 / 0.35).min(1.0)).powf(2.0);
                sea + 8.0 + rough * span * 0.16 - crater * 18.0
                    + (1.0 - ((cells[0].0 - 0.35).abs() / 0.08).min(1.0)) * 6.0
            }
        }
    }

    fn blended(&self, weights: &Weights, value: impl Fn(Biome) -> f32) -> f32 {
        weights.0[..weights.1]
            .iter()
            .map(|(biome, weight)| value(*biome) * weight)
            .sum()
    }

    pub(super) fn height(&self, metres: Vec2) -> f32 {
        let p = metres / TUNING;
        self.blended(&self.weights(metres), |biome| self.landform(biome, p)) * TUNING
    }

    pub(super) fn nature(&self, metres: Vec2) -> Nature {
        let weights = self.weights(metres);
        let steepest = self.blended(&weights, |biome| nature(biome).steepest);
        let hard = self.noise.layer(44).fbm2(metres / 70.0, 3);
        Nature {
            soft: self.blended(&weights, |biome| nature(biome).soft),
            steepest: steepest * (1.0 + (hard * 2.4 - 0.35).clamp(-0.15, 0.9)),
            rough: self.blended(&weights, |biome| nature(biome).rough),
        }
    }

    pub(super) fn roughness(&self, metres: Vec2, rough: f32) -> f32 {
        let broad = self.noise.layer(45).ridged2(metres / 38.0, 3) - 0.55;
        let fine = self.noise.layer(46).fbm2(metres / 11.0, 3);
        rough * (broad * 1.1 + fine * 0.35)
    }

    pub(super) fn terraced(&self, metres: Vec2, height: f32) -> f32 {
        let weights = self.weights(metres);
        let share = self.blended(&weights, |biome| f32::from(biome == Biome::Canyons));
        if share <= 0.0 {
            return height;
        }
        let bed = (self.span * TUNING * 0.075).max(1.5);
        let tilt = self.noise.layer(47).fbm2(metres / 160.0, 2) * bed * 0.8;
        let level = (height + tilt) / bed;
        let level = level + 0.32 * (level * 2.3).sin();
        let into = level - level.floor();
        let stepped = level.floor() + smooth((into - 0.5) / 0.42);
        let back = (stepped - 0.32 * (stepped * 2.3).sin()) * bed - tilt;
        height + (back - height) * share * 0.85
    }
}

pub(super) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
