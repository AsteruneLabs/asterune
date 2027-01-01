use std::collections::BTreeMap;

use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{
    BRICK_BANDS, BRICK_LEVELS, BRICK_SIDE, Brick, Layer, STEPS_PER_METRE,
};
use glam::{IVec3, Vec3};

use super::{Samples, Until};

pub fn brick_cell(level: usize) -> i32 {
    1 << level
}

const PADDED: usize = BRICK_SIDE as usize + 1;

pub fn lay(field: &TerrainField, samples: &mut Samples, layer: Layer, until: Until) {
    if !field.has_bricks() {
        return;
    }
    let (min, max) = samples.bounds();
    let mut levels: [BTreeMap<(i32, i32, i32), &Brick>; BRICK_LEVELS] = Default::default();
    for (of, level, at, brick) in field.bricks_in(min - Vec3::ONE, max + Vec3::ONE) {
        if of == layer && until.includes(layer, level) {
            levels[level].insert((at.y, at.z, at.x), brick);
        }
    }
    for level in (0..BRICK_LEVELS).rev() {
        if !levels[level].is_empty() {
            lay_level(samples, level, &levels[level]);
        }
    }
}

fn lay_level(samples: &mut Samples, level: usize, bricks: &BTreeMap<(i32, i32, i32), &Brick>) {
    let cell = brick_cell(level);
    let side = BRICK_SIDE * cell;
    let band = BRICK_BANDS[level];
    let on_its_samples = samples.stride % cell == 0 && samples.origin % cell == IVec3::ZERO;
    if on_its_samples {
        for ((y, z, x), brick) in bricks {
            let corner = IVec3::new(*x, *y, *z) * side;
            each_point(samples, corner, side, |at, distance| {
                let local = (at - corner) / cell;
                let offset = brick.offset[Brick::index(local)];
                *distance = shift(*distance, band, f32::from(offset));
            });
        }
        return;
    }
    let mut places: Vec<(i32, i32, i32)> = bricks
        .keys()
        .flat_map(|(y, z, x)| {
            (0..8).map(move |corner| (y - (corner >> 2), z - ((corner >> 1) & 1), x - (corner & 1)))
        })
        .collect();
    places.sort_unstable();
    places.dedup();
    let mut padded = [0i16; PADDED * PADDED * PADDED];
    for place in places {
        gather(bricks, place, &mut padded);
        if padded.iter().all(|offset| *offset == 0) && !bricks.contains_key(&place) {
            continue;
        }
        let corner = IVec3::new(place.2, place.0, place.1) * side;
        each_point(samples, corner, side, |at, distance| {
            let local = at - corner;
            let low = local / cell;
            let t = (local - low * cell).as_vec3() / cell as f32;
            let index = (low.y as usize * PADDED + low.z as usize) * PADDED + low.x as usize;
            let row = |base: usize| {
                let (a, b) = (f32::from(padded[base]), f32::from(padded[base + 1]));
                a + (b - a) * t.x
            };
            let plane = |base: usize| {
                let (a, b) = (row(base), row(base + PADDED));
                a + (b - a) * t.z
            };
            let (a, b) = (plane(index), plane(index + PADDED * PADDED));
            let offset = a + (b - a) * t.y;
            if offset != 0.0 || bricks.contains_key(&place) {
                *distance = shift(*distance, band, offset);
            }
        });
    }
}

fn shift(distance: f32, band: f32, offset: f32) -> f32 {
    distance.clamp(-band, band) + offset / STEPS_PER_METRE
}

fn gather(
    bricks: &BTreeMap<(i32, i32, i32), &Brick>,
    (y, z, x): (i32, i32, i32),
    out: &mut [i16; PADDED * PADDED * PADDED],
) {
    out.fill(0);
    let side = BRICK_SIDE as usize;
    for corner in 0..8usize {
        let (dy, dz, dx) = (corner >> 2, (corner >> 1) & 1, corner & 1);
        let Some(brick) = bricks.get(&(y + dy as i32, z + dz as i32, x + dx as i32)) else {
            continue;
        };
        let count = |past: usize| if past == 1 { 1 } else { side };
        for ly in 0..count(dy) {
            for lz in 0..count(dz) {
                let from = (ly * side + lz) * side;
                let to = ((ly + dy * side) * PADDED + lz + dz * side) * PADDED + dx * side;
                out[to..to + count(dx)].copy_from_slice(&brick.offset[from..from + count(dx)]);
            }
        }
    }
}

fn each_point(
    samples: &mut Samples,
    corner: IVec3,
    side: i32,
    mut each: impl FnMut(IVec3, &mut f32),
) {
    let stride = samples.stride;
    let up = |value: i32| -(-value).div_euclid(stride);
    let from = (corner - samples.origin).map(up).max(IVec3::ZERO);
    let to = (corner + side - samples.origin).map(up).min(samples.size);
    for y in from.y..to.y {
        for z in from.z..to.z {
            let start = samples.index(IVec3::new(0, y, z));
            for x in from.x..to.x {
                let at = samples.origin + IVec3::new(x, y, z) * stride;
                each(at, &mut samples.distance[start + x as usize]);
            }
        }
    }
}
