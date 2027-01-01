use glam::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Blend2DMode {
    #[default]
    Cartesian,
    Directional,
}

impl Blend2DMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cartesian => "Cartesian",
            Self::Directional => "Directional",
        }
    }
}

pub fn weights_1d(thresholds: &[f32], x: f32) -> Vec<f32> {
    let mut weights = vec![0.0; thresholds.len()];
    if thresholds.is_empty() {
        return weights;
    }
    let mut order: Vec<usize> = (0..thresholds.len()).collect();
    order.sort_by(|a, b| thresholds[*a].total_cmp(&thresholds[*b]));
    let x = if x.is_finite() {
        x
    } else {
        thresholds[order[0]]
    };
    let first = order[0];
    let last = order[order.len() - 1];
    if x <= thresholds[first] {
        share(&mut weights, &order, thresholds, thresholds[first], 1.0);
        return weights;
    }
    if x >= thresholds[last] {
        share(&mut weights, &order, thresholds, thresholds[last], 1.0);
        return weights;
    }
    for pair in order.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (low, high) = (thresholds[a], thresholds[b]);
        if x < low || x > high {
            continue;
        }
        let span = high - low;
        if span <= f32::EPSILON {
            continue;
        }
        let alpha = (x - low) / span;
        share(&mut weights, &order, thresholds, low, 1.0 - alpha);
        share(&mut weights, &order, thresholds, high, alpha);
        break;
    }
    weights
}

fn share(weights: &mut [f32], order: &[usize], thresholds: &[f32], at: f32, weight: f32) {
    let same: Vec<usize> = order
        .iter()
        .copied()
        .filter(|index| (thresholds[*index] - at).abs() <= f32::EPSILON)
        .collect();
    let each = weight / same.len().max(1) as f32;
    for index in same {
        weights[index] += each;
    }
}

pub fn weights_2d(samples: &[Vec2], point: Vec2, mode: Blend2DMode) -> Vec<f32> {
    let count = samples.len();
    let mut weights = vec![0.0; count];
    if count == 0 {
        return weights;
    }
    if count == 1 {
        weights[0] = 1.0;
        return weights;
    }
    let point = if point.is_finite() { point } else { Vec2::ZERO };
    if let Some(on) = samples
        .iter()
        .position(|sample| sample.distance_squared(point) <= 1.0e-10)
    {
        let twins: Vec<usize> = (0..count)
            .filter(|index| samples[*index].distance_squared(samples[on]) <= 1.0e-10)
            .collect();
        for index in &twins {
            weights[*index] = 1.0 / twins.len() as f32;
        }
        return weights;
    }
    let mut total = 0.0;
    for i in 0..count {
        let mut influence = f32::INFINITY;
        for j in 0..count {
            if i == j {
                continue;
            }
            let (between, toward) = match mode {
                Blend2DMode::Cartesian => (samples[j] - samples[i], point - samples[i]),
                Blend2DMode::Directional => polar(samples[i], samples[j], point),
            };
            let length = between.length_squared();
            if length <= 1.0e-10 {
                continue;
            }
            influence = influence.min(1.0 - toward.dot(between) / length);
        }
        let influence = if influence.is_finite() {
            influence.max(0.0)
        } else {
            0.0
        };
        weights[i] = influence;
        total += influence;
    }
    if total <= 1.0e-8 {
        let nearest = (0..count)
            .min_by(|a, b| {
                samples[*a]
                    .distance_squared(point)
                    .total_cmp(&samples[*b].distance_squared(point))
            })
            .unwrap_or(0);
        weights.iter_mut().for_each(|weight| *weight = 0.0);
        weights[nearest] = 1.0;
        return weights;
    }
    for weight in &mut weights {
        *weight /= total;
    }
    weights
}

const ANGLE_WEIGHT: f32 = 2.0;

fn polar(i: Vec2, j: Vec2, point: Vec2) -> (Vec2, Vec2) {
    let (mi, mj, mp) = (i.length(), j.length(), point.length());
    let mean = (mi + mj) * 0.5;
    if mean <= 1.0e-6 {
        return (j - i, point - i);
    }
    let radial = |m: f32| (m - mi) / mean;
    if mi <= 1.0e-6 || mj <= 1.0e-6 {
        let angle = if mi > 1.0e-6 && mp > 1.0e-6 {
            signed_angle(i, point) * ANGLE_WEIGHT
        } else {
            0.0
        };
        return (Vec2::new(radial(mj), 0.0), Vec2::new(radial(mp), angle));
    }
    let across = signed_angle(i, j) * ANGLE_WEIGHT;
    let toward = if mp > 1.0e-6 {
        signed_angle(i, point) * ANGLE_WEIGHT
    } else {
        0.0
    };
    (Vec2::new(radial(mj), across), Vec2::new(radial(mp), toward))
}

fn signed_angle(from: Vec2, to: Vec2) -> f32 {
    (from.x * to.y - from.y * to.x).atan2(from.dot(to))
}
