use asterune_core_types::terrain::TerrainMaterial;
use asterune_core_types::terrain::features::FeatureKind;
use asterune_core_types::terrain::field::{BLOCK_SIZE, TerrainField};
use asterune_core_types::terrain::query::{Floor, GroundHit, GroundSample};
use glam::{IVec2, IVec3, Vec2, Vec3, Vec3Swizzles};
use rayon::prelude::*;

use crate::compose::{
    HeightSampler, Materials, Probe, QUARTER, Samples, compose, distance_at, within_reach,
};
use crate::surface::surface_spans;

pub fn normal_at(field: &TerrainField, point: Vec3) -> Vec3 {
    let at = within_reach(point) / QUARTER;
    let low = at.floor();
    let samples = compose(field, low.as_ivec3() - 1, IVec3::splat(4), 1);
    let across = |axis: IVec3| {
        samples.between(IVec3::ONE + axis, at - low) - samples.between(IVec3::ONE - axis, at - low)
    };
    Vec3::new(across(IVec3::X), across(IVec3::Y), across(IVec3::Z)).normalize_or(Vec3::Y)
}

fn material_at(field: &TerrainField, point: Vec3) -> TerrainMaterial {
    let material = Materials::new(field, point, point)
        .at(point, 0.0)
        .material();
    TerrainMaterial::from_index(material).unwrap_or_default()
}

pub fn sample(field: &TerrainField, point: Vec3) -> GroundSample {
    let point = within_reach(point);
    let distance = distance_at(field, point);
    let normal = normal_at(field, point);
    let near = if distance.abs() < 2.0 {
        point - normal * distance
    } else {
        point
    };
    GroundSample {
        distance,
        normal,
        material: material_at(field, near),
    }
}

pub fn surface_height(field: &TerrainField, x: f32, z: f32, top: f32, bottom: f32) -> Option<f32> {
    let mut found = None;
    walk_down(field, Vec2::new(x, z), bottom, top, |height| {
        found = Some(height);
        false
    });
    found
}

pub fn extents(field: &TerrainField) -> Option<(Vec3, Vec3)> {
    const LOOKS: i32 = 24;
    let stored = field.bounds()?;
    let mut heights = HeightSampler::new(field).remembering();
    let mut found = stored;
    let mut hold = |low: Vec3, high: Vec3| found = (found.0.min(low), found.1.max(high));
    for feature in field.features().iter() {
        let (min, max) = feature.bounds();
        match &feature.kind {
            FeatureKind::Stamp(_) => {
                let min = min.xz().max(stored.0.xz());
                let step = (max.xz().min(stored.1.xz()) - min) / LOOKS as f32;
                if step.cmplt(Vec2::ZERO).any() {
                    continue;
                }
                for at in 0..(LOOKS + 1) * (LOOKS + 1) {
                    let place = IVec2::new(at % (LOOKS + 1), at / (LOOKS + 1));
                    let place = min + place.as_vec2() * step;
                    let ground = heights.height_at(place.x, place.y);
                    if ground.is_finite() {
                        let ground = Vec3::new(place.x, ground, place.y);
                        hold(ground, ground);
                    }
                }
            }
            FeatureKind::Solid { cut: false, .. } if min.is_finite() && max.is_finite() => {
                hold(min, max);
            }
            _ => {}
        }
    }
    Some(found)
}

pub fn overview(
    field: &TerrainField,
    corner: Vec2,
    step: f32,
    cols: usize,
    rows: usize,
) -> Vec<Option<(f32, TerrainMaterial)>> {
    (0..cols * rows)
        .into_par_iter()
        .with_min_len(64)
        .map(|at| {
            let place = corner + Vec2::new((at % cols) as f32, (at / cols) as f32) * step;
            let height = surface_height(field, place.x, place.y, f32::MAX, f32::MIN)?;
            Some((
                height,
                material_at(field, Vec3::new(place.x, height, place.y)),
            ))
        })
        .collect()
}

pub fn floors(field: &TerrainField, x: f32, z: f32, bottom: f32, top: f32) -> Vec<Floor> {
    let mut floors = Vec::new();
    walk_down(field, Vec2::new(x, z), bottom, top, |height| {
        floors.push(Floor {
            height,
            normal: normal_at(field, Vec3::new(x, height, z)),
        });
        true
    });
    floors.reverse();
    floors
}

fn walk_down(
    field: &TerrainField,
    column: Vec2,
    bottom: f32,
    top: f32,
    mut found: impl FnMut(f32) -> bool,
) {
    if !(column.is_finite() && top.is_finite() && bottom.is_finite()) {
        return;
    }
    let column = within_reach(Vec3::new(column.x, 0.0, column.y)).xz();
    for (low, high) in surface_spans(field, column, column).into_iter().rev() {
        let from = ((low.max(bottom) / QUARTER).floor() as i32) - 1;
        let to = ((high.min(top) / QUARTER).ceil() as i32) + 1;
        if from >= to {
            continue;
        }
        let corner = (column / QUARTER).floor();
        let t = column / QUARTER - corner;
        let samples = compose(
            field,
            IVec3::new(corner.x as i32, from, corner.y as i32),
            IVec3::new(2, to - from + 1, 2),
            1,
        );
        let mut above = across(&samples, to - from, t);
        for row in (0..to - from).rev() {
            let below = across(&samples, row, t);
            if below < 0.0 && above >= 0.0 {
                let y = ((from + row) as f32 + below / (below - above)) * QUARTER;
                if (bottom..=top).contains(&y) && !found(y) {
                    return;
                }
            }
            above = below;
        }
    }
}

pub fn fills(field: &TerrainField, min: Vec3, max: Vec3) -> bool {
    if !(min.is_finite() && max.is_finite()) || min.cmpgt(max).any() {
        return false;
    }
    let (min, max) = (within_reach(min), within_reach(max));
    let spans = surface_spans(field, Vec2::new(min.x, min.z), Vec2::new(max.x, max.z));
    if spans.last().is_none_or(|(_, top)| *top < min.y) {
        return false;
    }
    let low = (min / QUARTER).floor().as_ivec3();
    let high = (max / QUARTER).ceil().as_ivec3();
    let widest = (high - low).max_element();
    let mut stride = 1;
    while widest / stride > 32 {
        stride *= 2;
    }
    let samples = compose(field, low, (high - low + stride - 1) / stride + 1, stride);
    samples
        .distance
        .iter()
        .enumerate()
        .any(|(index, distance)| {
            let index = index as i32;
            let point = samples.position(IVec3::new(
                index % samples.size.x,
                index / (samples.size.x * samples.size.z),
                index / samples.size.x % samples.size.z,
            ));
            -distance > point.distance(point.clamp(min, max))
        })
}

fn across(samples: &Samples, row: i32, t: Vec2) -> f32 {
    let at = |x: i32, z: i32| samples.get(IVec3::new(x, row, z));
    let near = at(0, 0) + (at(1, 0) - at(0, 0)) * t.x;
    let far = at(0, 1) + (at(1, 1) - at(0, 1)) * t.x;
    near + (far - near) * t.y
}

pub fn raycast(
    field: &TerrainField,
    origin: Vec3,
    direction: Vec3,
    reach: f32,
) -> Option<GroundHit> {
    let direction = direction.normalize_or_zero();
    if !origin.is_finite() || direction == Vec3::ZERO || reach.is_nan() || reach <= 0.0 {
        return None;
    }
    const COLUMN: f32 = BLOCK_SIZE / 4.0;
    let reach = reach.min(100_000.0);
    let mut probe = Probe::new(field);
    let mut travelled = 0.0f32;
    let mut last: Option<(f32, f32)> = None;
    while travelled <= reach {
        let point = origin + direction * travelled;
        let cell = (Vec2::new(point.x, point.z) / COLUMN).floor();
        let past = (point.abs().max_element().max(travelled) * 4.0 * f32::EPSILON).max(1e-3);
        let leaves = travelled + exit(point, direction, cell * COLUMN, COLUMN) + past;
        let end = leaves.min(reach);
        let among = surface_spans(field, cell * COLUMN, (cell + 1.0) * COLUMN)
            .into_iter()
            .filter_map(|(low, high)| within(origin.y, direction.y, low, high))
            .map(|(enters, exits)| (enters.max(travelled), exits.min(end)))
            .filter(|(enters, exits)| enters <= exits)
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        let Some((enters, exits)) = among else {
            travelled = leaves;
            last = None;
            continue;
        };
        if enters > travelled {
            travelled = enters;
            last = None;
        }
        while travelled <= exits {
            let distance = probe.distance(origin + direction * travelled);
            if distance < 0.0
                && let Some((before, outside)) = last
            {
                return Some(settle(
                    field,
                    &mut probe,
                    origin,
                    direction,
                    (before, outside),
                    travelled,
                ));
            }
            last = (distance >= 0.0).then_some((travelled, distance));
            let next = travelled + (distance.abs() * 0.6).clamp(0.06, 1.0);
            travelled = if travelled < reach && next > reach {
                reach
            } else {
                next
            };
        }
        if travelled < leaves && exits < end {
            travelled = leaves;
            last = None;
        }
    }
    None
}

fn within(from: f32, rise: f32, low: f32, high: f32) -> Option<(f32, f32)> {
    const MARGIN: f32 = 0.5;
    let (low, high) = (low - MARGIN, high + MARGIN);
    if rise.abs() < 1e-6 {
        return (low..=high).contains(&from).then_some((0.0, f32::INFINITY));
    }
    let (a, b) = ((low - from) / rise, (high - from) / rise);
    (a.max(b) >= 0.0).then_some((a.min(b), a.max(b)))
}

fn exit(point: Vec3, direction: Vec3, corner: Vec2, size: f32) -> f32 {
    let along = |at: f32, step: f32, low: f32| {
        if step > 0.0 {
            (low + size - at) / step
        } else if step < 0.0 {
            (low - at) / step
        } else {
            f32::INFINITY
        }
    };
    along(point.x, direction.x, corner.x)
        .min(along(point.z, direction.z, corner.y))
        .max(0.0)
}

fn settle(
    field: &TerrainField,
    probe: &mut Probe,
    origin: Vec3,
    direction: Vec3,
    (mut out, _): (f32, f32),
    mut inside: f32,
) -> GroundHit {
    for _ in 0..16 {
        let middle = (out + inside) * 0.5;
        if probe.distance(origin + direction * middle) < 0.0 {
            inside = middle;
        } else {
            out = middle;
        }
    }
    let point = origin + direction * out;
    GroundHit {
        distance: out,
        point,
        normal: normal_at(field, point),
        material: material_at(field, point),
    }
}

#[cfg(test)]
mod tests;
