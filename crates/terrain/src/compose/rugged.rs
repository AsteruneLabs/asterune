use asterune_core_types::terrain::field::TerrainField;
use glam::{IVec2, Vec2, Vec3};

use super::QUARTER;
use super::columns::Columns;
use super::material::Landscape;
use crate::noise::Noise;
use crate::wide::wide;

const STEEP: (f32, f32) = (0.85, 0.64);
pub(super) const MOST_ALONG: f32 = 2.5;

pub(super) fn reaches(field: &TerrainField, columns: &Columns) -> Vec<f32> {
    let mut reaches = Vec::new();
    if field.palette().most_rugged() <= 0.0 {
        return reaches;
    }
    let mut land = None;
    for (index, slope) in columns.slope.iter().enumerate() {
        if *slope >= STEEP.0 || columns.height[index].is_nan() {
            continue;
        }
        let index_ = index as i32;
        let at = Vec2::new(
            (columns.origin.0 + index_ % columns.size.0 * columns.stride) as f32,
            (columns.origin.1 + index_ / columns.size.0 * columns.stride) as f32,
        ) * QUARTER;
        let land = land.get_or_insert_with(|| {
            let low = IVec2::new(columns.origin.0, columns.origin.1);
            let across = IVec2::new(columns.size.0, columns.size.1) * columns.stride;
            let (low, high) = (low.as_vec2() * QUARTER, (low + across).as_vec2() * QUARTER);
            Landscape::new(field, low, high)
        });
        let rugged = reach(ruggedness(land, at), *slope);
        if rugged > 0.0 {
            if reaches.is_empty() {
                reaches = vec![0.0; columns.slope.len()];
            }
            reaches[index] = rugged;
        }
    }
    reaches
}

pub(super) fn reach(rugged: f32, slope: f32) -> f32 {
    let steep = smooth((STEEP.0 - slope) / (STEEP.0 - STEEP.1));
    rugged * steep * (slope * MOST_ALONG).min(1.0)
}

fn ruggedness(land: &mut Landscape<'_>, at: Vec2) -> f32 {
    let low = at.floor();
    let part = at - low;
    let low = low.as_ivec2();
    let mut sum = 0.0;
    for corner in 0..4 {
        let corner = IVec2::new(corner & 1, corner >> 1);
        let share = Vec2::select(corner.cmpeq(IVec2::ONE), part, 1.0 - part).element_product();
        if share > 0.0 {
            sum += land.ruggedness(low + corner) * share;
        }
    }
    sum
}

pub(super) const FELT: f32 = 2.0;

pub(super) fn shape(noise: Noise, point: Vec3, distance: f32, reach: f32) -> f32 {
    let far = distance.abs() / reach - 1.0;
    if far >= FELT - 1.0 {
        return distance;
    }
    let near = 1.0 - far.max(0.0);
    let mut relief_here = 0.0;
    wide(
        #[inline(always)]
        || relief_here = relief(noise, point),
    );
    distance + reach * near * relief_here
}

#[inline(always)]
fn relief(noise: Noise, point: Vec3) -> f32 {
    let bend = noise.perlin3(point / 11.0);
    let bed = (point.y + 0.21 * point.x - 0.13 * point.z) / 1.6 + 1.5 * bend;
    let (lower, into) = (bed.floor(), bed - bed.floor());
    let strength = |bed: f32| noise.value2(bed as i32, 0);
    let edge = smooth((into - 0.7) / 0.3);
    let beds = strength(lower) + (strength(lower + 1.0) - strength(lower)) * edge;
    let leaning = point + Vec3::new(1.6, 0.0, -1.1) * bend;
    let masses = blocks(noise.layer(1), leaning / Vec3::new(3.4, 5.2, 3.4));
    let pieces = blocks(noise.layer(2), leaning / Vec3::new(1.25, 1.6, 1.25));
    (masses * 0.75 + (0.5 - beds) * 0.7 + pieces * 0.3).clamp(-1.0, 1.0)
}

#[inline(always)]
fn blocks(noise: Noise, point: Vec3) -> f32 {
    let (inside, from_middle, number) = noise.cell3(point);
    let part = |shift: u32| (number >> shift & 0xff) as f32 / 127.5 - 1.0;
    let face = Vec3::new(part(0), part(8), part(16));
    let crack = 1.0 - smooth(inside / 0.16);
    part(24) * 0.55 + face.dot(from_middle) * 0.7 + crack * 0.45
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
