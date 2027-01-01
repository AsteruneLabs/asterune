use std::sync::Arc;

use asterune_core_types::terrain::water::WaterSurface;
use asterune_runtime::world::water::waves::Waves;
use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
use rapier3d::parry::query::Ray;
use rapier3d::prelude::{Isometry, Point, SharedShape, Vector};

use crate::instance::object::Shape;
use crate::physics::bodies::isometry;

const UNDER_BED: f32 = 0.5;

#[derive(Clone)]
pub(super) struct WaterRegion {
    form: Form,
    waves: Option<Waves>,
    min: Vec3,
    max: Vec3,
}

#[derive(Clone)]
enum Form {
    Volume {
        center: Vec3,
        rotation: Quat,
        half: Vec3,
        velocity: Vec3,
        shape: Option<(SharedShape, Isometry<f32>)>,
    },
    Surface(Arc<WaterSurface>),
}

struct Column {
    bottom: f32,
    top: f32,
    velocity: Vec3,
}

pub(super) fn rotated_box_bounds(center: Vec3, rotation: Quat, half: Vec3) -> (Vec3, Vec3) {
    let axes = glam::Mat3::from_quat(rotation);
    let reach =
        axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z;
    (center - reach, center + reach)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct WaterBounds {
    pub(super) min: Vec3,
    pub(super) max: Vec3,
}

impl WaterBounds {
    fn overlaps(&self, min: Vec3, max: Vec3) -> bool {
        self.min.cmple(max).all() && min.cmple(self.max).all()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BuoyancySample {
    pub(super) point: Vec3,
    pub(super) ratio: f32,
    pub(super) cut: f32,
    pub(super) water_velocity: Vec3,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct BuoyancySamples {
    samples: [BuoyancySample; 8],
    len: usize,
}

impl BuoyancySamples {
    fn push(&mut self, sample: BuoyancySample) {
        self.samples[self.len] = sample;
        self.len += 1;
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &BuoyancySample> {
        self.samples[..self.len].iter()
    }
}

#[cfg(test)]
fn submerged_fraction(
    center: Vec3,
    rotation: Quat,
    shape: Shape,
    size: Vec3,
    regions: &[WaterRegion],
) -> f32 {
    buoyancy_samples(center, rotation, shape, size, regions)
        .iter()
        .map(|sample| sample.ratio)
        .sum::<f32>()
        .clamp(0.0, 1.0)
}

pub(super) fn buoyancy_samples(
    center: Vec3,
    rotation: Quat,
    shape: Shape,
    size: Vec3,
    regions: &[WaterRegion],
) -> BuoyancySamples {
    let half = size.abs() * 0.5;
    let mut samples = BuoyancySamples::default();
    let (low, high) = rotated_box_bounds(center, rotation, half);
    let near = regions
        .iter()
        .filter(|region| region.bounds().overlaps(low, high));
    let near: Vec<&WaterRegion> = near.collect();
    if near.is_empty() {
        return samples;
    }
    if shape == Shape::Ball {
        let radius = half.max_element().max(5.0e-4);
        let (linear_ratio, velocity) = sample_vertical_band(center, radius, &near);
        let ratio = linear_ratio * linear_ratio * (3.0 - 2.0 * linear_ratio);
        samples.push(BuoyancySample {
            point: center,
            ratio,
            cut: cut(ratio, 1.0),
            water_velocity: velocity,
        });
        return samples;
    }

    let weights: [f32; 8] = match shape {
        Shape::Wedge => [1.0, 2.0, 0.0, 1.0, 1.0, 2.0, 0.0, 1.0],
        Shape::CornerWedge => [1.5, 1.0, 0.0, 0.0, 3.0, 1.5, 1.0, 0.0],
        Shape::Truss => [1.0; 8],
        _ => [1.0; 8],
    };
    let cell_half = half * 0.5;
    let vertical_half = ((rotation * Vec3::X).y.abs() * cell_half.x
        + (rotation * Vec3::Y).y.abs() * cell_half.y
        + (rotation * Vec3::Z).y.abs() * cell_half.z)
        .max(5.0e-4);
    for (index, weight) in weights.into_iter().enumerate() {
        let sign = Vec3::new(
            if index & 4 == 0 { -1.0 } else { 1.0 },
            if index & 2 == 0 { -1.0 } else { 1.0 },
            if index & 1 == 0 { -1.0 } else { 1.0 },
        );
        let point = center + rotation * (sign * cell_half);
        let (ratio, velocity) = sample_vertical_band(point, vertical_half, &near);
        samples.push(BuoyancySample {
            point,
            ratio: ratio * weight / 8.0,
            cut: cut(ratio, weight / 8.0),
            water_velocity: velocity,
        });
    }
    if shape == Shape::Cylinder {
        let verticality = (rotation * Vec3::X).dot(Vec3::Y).abs();
        for range in [0..4, 4..8] {
            let normalized_height = (samples.samples[range.clone()]
                .iter()
                .map(|sample| sample.ratio * 8.0)
                .sum::<f32>()
                * 0.5
                - 1.0)
                .clamp(-1.0, 1.0);
            let circular_ratio = 0.5
                + (normalized_height.asin()
                    + normalized_height * (1.0 - normalized_height.powi(2)).sqrt())
                    / std::f32::consts::PI;
            for sample in &mut samples.samples[range] {
                let linear_ratio = sample.ratio * 8.0;
                sample.ratio =
                    (verticality * linear_ratio + (1.0 - verticality) * circular_ratio) / 8.0;
            }
        }
    }
    samples
}

fn cut(ratio: f32, share: f32) -> f32 {
    if ratio > 0.0 && ratio < 1.0 {
        share
    } else {
        0.0
    }
}

fn sample_vertical_band(point: Vec3, half_height: f32, regions: &[&WaterRegion]) -> (f32, Vec3) {
    let bottom = point.y - half_height;
    let top = point.y + half_height;
    let mut best = (0.0, Vec3::ZERO);
    for region in regions {
        if point.x < region.min.x
            || point.x > region.max.x
            || point.z < region.min.z
            || point.z > region.max.z
            || top < region.min.y
            || bottom > region.max.y
        {
            continue;
        }
        let Some(mut water) = region.column(point.x, point.z) else {
            continue;
        };
        if let Some(waves) = &region.waves
            && top > water.top - waves.reach()
        {
            let (lift, rise) = region.lift(waves, point.xz(), water.top - water.bottom);
            water.top += lift;
            water.velocity.y += rise;
        }
        let overlap = (top.min(water.top) - bottom.max(water.bottom)).max(0.0);
        let ratio = (overlap / (half_height * 2.0)).clamp(0.0, 1.0);
        if ratio > best.0 {
            best = (ratio, water.velocity);
        }
    }
    best
}

impl WaterRegion {
    pub(super) fn new(
        center: Vec3,
        rotation: Quat,
        half: Vec3,
        velocity: Vec3,
        shape: Option<(SharedShape, Isometry<f32>)>,
        waves: Option<Waves>,
    ) -> Self {
        let (min, mut max) = match &shape {
            Some((shape, local)) => {
                let reach = half.length() + 1.0;
                let bounds = shape.compute_aabb(&(isometry(center, rotation) * local));
                (
                    Vec3::new(
                        bounds.mins.x,
                        bounds.mins.y.max(center.y - reach),
                        bounds.mins.z,
                    ),
                    Vec3::new(
                        bounds.maxs.x,
                        bounds.maxs.y.min(center.y + reach),
                        bounds.maxs.z,
                    ),
                )
            }
            None => rotated_box_bounds(center, rotation, half),
        };
        max.y += waves.as_ref().map_or(0.0, Waves::reach);
        Self {
            waves,
            form: Form::Volume {
                center,
                rotation,
                half,
                velocity,
                shape,
            },
            min,
            max,
        }
    }

    pub(super) fn over_ground(surface: Arc<WaterSurface>, waves: Option<Waves>) -> Self {
        let reach = waves.as_ref().map_or(0.0, Waves::reach);
        Self {
            min: surface.min - Vec3::Y * UNDER_BED,
            max: surface.max + Vec3::Y * reach,
            waves,
            form: Form::Surface(surface),
        }
    }

    pub(super) fn bounds(&self) -> WaterBounds {
        WaterBounds {
            min: self.min,
            max: self.max,
        }
    }

    fn lift(&self, waves: &Waves, at: Vec2, depth: f32) -> (f32, f32) {
        match &self.form {
            Form::Surface(_) => {
                let depth = depth - UNDER_BED;
                (waves.lift(at, depth), waves.rise(at, depth))
            }
            Form::Volume {
                center,
                rotation,
                half,
                ..
            } => {
                let local = rotation.inverse() * (Vec3::new(at.x, center.y, at.y) - center);
                let (local, half) = (local.xz(), half.xz());
                (
                    waves.lift_in(at, local, half),
                    waves.rise_in(at, local, half),
                )
            }
        }
    }

    fn column(&self, x: f32, z: f32) -> Option<Column> {
        match &self.form {
            Form::Surface(surface) => {
                let water = surface.at(x, z)?;
                Some(Column {
                    bottom: water.bed - UNDER_BED,
                    top: water.surface,
                    velocity: water.velocity,
                })
            }
            Form::Volume {
                center,
                rotation,
                half,
                velocity,
                shape,
            } => {
                let (bottom, top) = match shape {
                    Some((shape, local)) => {
                        let pose = isometry(*center, *rotation) * local;
                        through_shape(shape, &pose, *center, half.length() + 1.0, x, z)?
                    }
                    None => through_box(*center, *rotation, *half, x, z)?,
                };
                Some(Column {
                    bottom,
                    top,
                    velocity: *velocity,
                })
            }
        }
    }
}

fn through_box(center: Vec3, rotation: Quat, half: Vec3, x: f32, z: f32) -> Option<(f32, f32)> {
    let inverse = rotation.inverse();
    let origin = inverse * (Vec3::new(x, 0.0, z) - center);
    let direction = inverse * Vec3::Y;
    let mut enter = f32::NEG_INFINITY;
    let mut exit = f32::INFINITY;
    for axis in 0..3 {
        let o = origin[axis];
        let d = direction[axis];
        let h = half[axis];
        if d.abs() < 1.0e-6 {
            if o.abs() > h {
                return None;
            }
            continue;
        }
        let first = (-h - o) / d;
        let second = (h - o) / d;
        enter = enter.max(first.min(second));
        exit = exit.min(first.max(second));
        if enter > exit {
            return None;
        }
    }
    Some((enter, exit))
}

fn through_shape(
    shape: &SharedShape,
    pose: &Isometry<f32>,
    center: Vec3,
    reach: f32,
    x: f32,
    z: f32,
) -> Option<(f32, f32)> {
    let bottom = center.y - reach;
    let top = center.y + reach;
    let up = Ray::new(Point::new(x, bottom, z), Vector::new(0.0, 1.0, 0.0));
    let enter = shape.cast_ray(pose, &up, reach * 2.0, true)?;
    let down = Ray::new(Point::new(x, top, z), Vector::new(0.0, -1.0, 0.0));
    let exit = shape.cast_ray(pose, &down, reach * 2.0, true)?;
    let (low, high) = (bottom + enter, top - exit);
    (low <= high).then_some((low, high))
}

#[cfg(test)]
mod tests {
    use glam::{Quat, Vec3};

    use super::{WaterRegion, submerged_fraction};
    use crate::instance::object::Shape;

    #[test]
    fn buoyancy_uses_rotated_vertical_extent() {
        let water = [WaterRegion::new(
            Vec3::new(0.0, 5.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(20.0, 5.0, 20.0),
            Vec3::ZERO,
            None,
            None,
        )];
        let size = Vec3::new(8.0, 2.0, 2.0);
        let flat = submerged_fraction(
            Vec3::new(0.0, 11.0, 0.0),
            Quat::IDENTITY,
            Shape::Block,
            size,
            &water,
        );
        let tilted = submerged_fraction(
            Vec3::new(0.0, 11.0, 0.0),
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Shape::Block,
            size,
            &water,
        );
        assert_eq!(flat, 0.0);
        assert!(tilted > 0.3, "tilted fraction {tilted}");
    }

    #[test]
    fn rotated_water_footprint() {
        let water = WaterRegion::new(
            Vec3::new(0.0, 5.0, 0.0),
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            Vec3::new(8.0, 5.0, 2.0),
            Vec3::ZERO,
            None,
            None,
        );
        assert!(water.column(0.0, 0.0).is_some());
        assert!(water.column(6.0, 0.0).is_none());
    }
}
