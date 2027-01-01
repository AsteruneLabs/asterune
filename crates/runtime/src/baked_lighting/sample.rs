use glam::{Quat, Vec2, Vec3};

use super::ScenarioWeights;
use super::format::{IRRADIANCE_TEXELS, ProbeGridBake, VISIBILITY_TEXELS};
use super::half::f16_value;
use super::octahedral::{IRRADIANCE_INTERIOR, VISIBILITY_INTERIOR, oct_encode};

#[derive(Clone, Copy, Debug)]
pub struct GridFrame {
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub blend_distance: f32,
    pub normal_bias: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IndirectSample {
    pub light: Vec3,
    pub sky: f32,
    pub weight: f32,
}

pub fn box_weight(local: Vec3, half: Vec3, blend: f32) -> f32 {
    let outside = (local.abs() - half).max(Vec3::ZERO).length();
    (1.0 - outside / blend.max(1e-3)).clamp(0.0, 1.0)
}

pub fn grid_weight(local: Vec3, half: Vec3, blend: f32, spacing: f32, seen: f32) -> f32 {
    let outside = (local.abs() - half).max(Vec3::ZERO).length();
    let ramp = (outside / (spacing * 0.5).max(1e-3)).clamp(0.0, 1.0);
    box_weight(local, half, blend) * (1.0 + (seen - 1.0) * ramp)
}

fn bilinear<const N: usize>(texels: &[[u16; N]], interior: u32, direction: Vec3) -> [f32; N] {
    let point = (oct_encode(direction) + Vec2::ONE) * 0.5 * interior as f32 - Vec2::splat(0.5);
    let base = point.floor();
    let fraction = point - base;
    let last = interior as i32 - 1;
    let fetch = |x: i32, y: i32| {
        let index = (y.clamp(0, last) * interior as i32 + x.clamp(0, last)) as usize;
        texels[index].map(f16_value)
    };
    let (x, y) = (base.x as i32, base.y as i32);
    let corners = [
        (fetch(x, y), (1.0 - fraction.x) * (1.0 - fraction.y)),
        (fetch(x + 1, y), fraction.x * (1.0 - fraction.y)),
        (fetch(x, y + 1), (1.0 - fraction.x) * fraction.y),
        (fetch(x + 1, y + 1), fraction.x * fraction.y),
    ];
    std::array::from_fn(|channel| {
        corners
            .iter()
            .map(|(texel, weight)| texel[channel] * weight)
            .sum()
    })
}

impl ProbeGridBake {
    pub fn probe_local(&self, coordinate: [u32; 3], size: Vec3) -> Vec3 {
        let steps = Vec3::new(
            (self.resolution[0] - 1).max(1) as f32,
            (self.resolution[1] - 1).max(1) as f32,
            (self.resolution[2] - 1).max(1) as f32,
        );
        let corner = Vec3::new(
            coordinate[0] as f32,
            coordinate[1] as f32,
            coordinate[2] as f32,
        ) / steps
            * size
            - size * 0.5;
        let offset = self.probes[self.probe_index(coordinate)];
        corner + Vec3::new(offset[0], offset[1], offset[2])
    }

    pub fn probe_light(&self, index: usize, direction: Vec3) -> [f32; 4] {
        self.probe_light_with(index, direction, &ScenarioWeights::default())
    }

    pub fn probe_light_with(
        &self,
        index: usize,
        direction: Vec3,
        weights: &ScenarioWeights,
    ) -> [f32; 4] {
        let range = index * IRRADIANCE_TEXELS..(index + 1) * IRRADIANCE_TEXELS;
        let base = bilinear(
            &self.irradiance[range.clone()],
            IRRADIANCE_INTERIOR,
            direction,
        );
        let mut light = base;
        for layer in &self.scenarios {
            let weight = weights.get(&layer.scenario);
            if weight == 0.0 {
                continue;
            }
            let lit = bilinear(&layer.data[range.clone()], IRRADIANCE_INTERIOR, direction);
            for channel in 0..3 {
                light[channel] += weight * (lit[channel] - base[channel]);
            }
        }
        light.map(|value| value.max(0.0))
    }

    pub fn probe_distance(&self, index: usize, direction: Vec3) -> [f32; 2] {
        let start = index * VISIBILITY_TEXELS;
        bilinear(
            &self.visibility[start..start + VISIBILITY_TEXELS],
            VISIBILITY_INTERIOR,
            direction,
        )
    }

    pub fn sample(
        &self,
        frame: &GridFrame,
        world_position: Vec3,
        world_normal: Vec3,
    ) -> Option<IndirectSample> {
        self.sample_with(
            frame,
            world_position,
            world_normal,
            &ScenarioWeights::default(),
        )
    }

    pub fn sample_with(
        &self,
        frame: &GridFrame,
        world_position: Vec3,
        world_normal: Vec3,
        weights: &ScenarioWeights,
    ) -> Option<IndirectSample> {
        let inverse = frame.rotation.inverse();
        let local = inverse * (world_position - frame.position);
        let half = frame.size.max(Vec3::splat(1e-3)) * 0.5;
        if box_weight(local, half, frame.blend_distance) <= 0.0 {
            return None;
        }
        let normal = (inverse * world_normal).normalize_or(Vec3::Y);
        let biased = local + normal * frame.normal_bias;
        let steps = Vec3::new(
            (self.resolution[0] - 1) as f32,
            (self.resolution[1] - 1) as f32,
            (self.resolution[2] - 1) as f32,
        );
        let grid = ((biased + half) / (half * 2.0) * steps).clamp(Vec3::ZERO, steps);
        let base = grid.floor().min(steps - Vec3::ONE).max(Vec3::ZERO);
        let alpha = grid - base;
        let mut light = Vec3::ZERO;
        let mut sky = 0.0;
        let mut total = 0.0;
        let mut seen = 0.0;
        let mut near = 0.0;
        for corner in 0..8_u32 {
            let offset = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let coordinate = [
                base.x as u32 + offset[0],
                base.y as u32 + offset[1],
                base.z as u32 + offset[2],
            ];
            let index = self.probe_index(coordinate);
            if self.probes[index][3] < 0.5 {
                continue;
            }
            let trilinear = (0..3)
                .map(|axis| {
                    if offset[axis] == 1 {
                        alpha[axis]
                    } else {
                        1.0 - alpha[axis]
                    }
                })
                .product::<f32>();
            let probe = self.probe_local(coordinate, frame.size);
            let to_probe = probe - biased;
            let distance = to_probe.length().max(1e-4);
            let direction = to_probe / distance;
            let wrap = (direction.dot(normal) + 1.0) * 0.5;
            let mut probe_weight = wrap * wrap + 0.2;
            let mut visible = 1.0;
            let [mean, mean_squared] = self.probe_distance(index, -direction);
            if distance > mean {
                let variance = (mean_squared - mean * mean).abs();
                let difference = distance - mean;
                let chebyshev = variance / (variance + difference * difference).max(1e-6);
                visible = chebyshev.powi(3);
                probe_weight *= visible.max(0.05);
            }
            probe_weight = probe_weight.max(1e-6);
            if probe_weight < 0.2 {
                probe_weight = probe_weight.powi(3) / 0.04;
            }
            probe_weight *= trilinear;
            let [r, g, b, a] = self.probe_light_with(index, normal, weights);
            light += Vec3::new(r, g, b) * probe_weight;
            sky += a * probe_weight;
            total += probe_weight;
            seen += visible * trilinear;
            near += trilinear;
        }
        if total <= 1e-6 {
            return None;
        }
        let spacing = (frame.size / steps.max(Vec3::ONE)).max_element();
        let weight = grid_weight(
            local,
            half,
            frame.blend_distance,
            spacing,
            seen / near.max(1e-6),
        );
        Some(IndirectSample {
            light: light / total,
            sky: (sky / total).clamp(0.0, 1.0),
            weight,
        })
    }
}
