use std::sync::Arc;

use asterune_core_types::terrain::edit::Edited;
use asterune_core_types::terrain::features::FeatureKind;
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::sculpt::{Brush, BrushShape, FlattenMode, SculptOp};
use asterune_core_types::terrain::tiles::{
    BRICK_BANDS, BRICK_CELLS, KEEP_MATERIAL, OFFSET_CELL, OffsetTile, TILE_SIDE, Tile, TileKey,
};
use glam::{IVec3, Vec2, Vec3};
use rayon::prelude::*;

use crate::compose::{Columns, Materials, PER_METRE, QUARTER};
use crate::edit::{Here, Idle, Left, Reshape, Touch, level_for, reshape, told};
use crate::wide::wide;

fn rate(brush: &Brush) -> f32 {
    (brush.radius * 0.06).clamp(0.04, 0.6)
}

fn grain(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn rings(spread: i32) -> [[(i32, f32); 3]; 2] {
    let ring = |away: i32| [(-away, 1.0), (0, 2.0), (away, 1.0)];
    [ring(spread), ring((spread + 1) / 2)]
}

fn reach(brush: &Brush) -> (Vec3, Vec3) {
    let reach = match brush.shape {
        BrushShape::Sphere => brush.radius,
        BrushShape::Cube => brush.radius * 3f32.sqrt(),
        BrushShape::Cylinder => brush.radius.hypot(brush.half_height),
    };
    let (min, max) = (brush.center - reach, brush.center + reach);
    match brush.within {
        Some((low, high)) => (min.max(low), max.min(high)),
        None => (min, max),
    }
}

fn is_sound(op: SculptOp, brush: &Brush) -> bool {
    let numbers = [
        brush.radius,
        brush.half_height,
        brush.strength,
        brush.falloff,
    ];
    let plane = match op {
        SculptOp::Flatten { point, normal, .. } => point.is_finite() && normal.is_finite(),
        _ => true,
    };
    plane
        && brush.center.is_finite()
        && brush.rotation.is_finite()
        && numbers.iter().all(|number| number.is_finite())
        && brush.radius > 0.0
}

fn moved(here: &Here, by: f32) -> f32 {
    let now = here.distance;
    let side = now.signum();
    if by * side >= 0.0 || now.abs() < BRICK_BANDS[0] - 0.02 {
        return now + by;
    }
    let cell = here.cell;
    let mut told = f32::INFINITY;
    for y in -LOOK..=LOOK {
        for z in -LOOK..=LOOK {
            for x in -LOOK..=LOOK {
                let beside = IVec3::new(x, y, z);
                if beside != IVec3::ZERO {
                    let away = beside.as_vec3().length() * cell;
                    told = told.min(side * here.beside(beside) + away);
                }
            }
        }
    }
    if told > now.abs() + cell * 0.95 {
        return now;
    }
    side * told.max(now.abs()) + by
}

const LOOK: i32 = 2;

pub fn sculpt(field: &mut TerrainField, op: SculptOp, brush: &Brush) -> Edited {
    let strength = brush.strength.clamp(0.0, 1.0);
    if !is_sound(op, brush) || strength <= 0.0 {
        return Edited::default();
    }
    if matches!(op, SculptOp::Add | SculptOp::Subtract) {
        sculpt_solid(field, op == SculptOp::Add, brush, strength)
    } else if on_landscape(field, op, brush) {
        sculpt_heights(field, op, brush, strength)
    } else {
        sculpt_bricks(field, op, brush, strength)
    }
}

fn on_landscape(field: &TerrainField, op: SculptOp, brush: &Brush) -> bool {
    let suits = match op {
        SculptOp::Grow
        | SculptOp::Erode
        | SculptOp::Smooth
        | SculptOp::Paint
        | SculptOp::Replace { .. } => true,
        SculptOp::Flatten { normal, .. } => normal.normalize_or(Vec3::Y).y > 0.5,
        _ => false,
    };
    if !suits || !field.has_heights() {
        return false;
    }
    let (min, max) = reach(brush);
    if !field.bricks_in(min, max).is_empty() {
        return false;
    }
    let crossed = field.features().over(min, max).iter().any(|feature| {
        let (low, high) = feature.bounds();
        !matches!(feature.kind, FeatureKind::Stamp(_))
            && low.cmple(max).all()
            && high.cmpge(min).all()
    });
    !crossed
        && !crate::compose::HeightSampler::new(field)
            .height_at(brush.center.x, brush.center.z)
            .is_nan()
}

fn sculpt_heights(field: &mut TerrainField, op: SculptOp, brush: &Brush, strength: f32) -> Edited {
    let (min, max) = reach(brush);
    let tile_size = TILE_SIDE as f32 * OFFSET_CELL;
    let tiles =
        |low: f32, high: f32| (low / tile_size).floor() as i32..=(high / tile_size).floor() as i32;
    let keys: Vec<(i32, i32)> = tiles(min.z, max.z)
        .flat_map(|z| tiles(min.x, max.x).map(move |x| (x, z)))
        .collect();
    let spread = ((brush.radius * 0.12 / OFFSET_CELL) as i32).clamp(1, 8);
    let stride = (OFFSET_CELL * PER_METRE as f32) as i32;
    let shared = &*field;
    let written: Vec<_> = keys
        .into_par_iter()
        .filter_map(|(tx, tz)| {
            let corner = (tx * TILE_SIDE, tz * TILE_SIDE);
            let clip = |low: f32, high: f32, corner: i32| {
                (
                    ((low / OFFSET_CELL).ceil() as i32 - corner).max(0),
                    ((high / OFFSET_CELL).floor() as i32 - corner).min(TILE_SIDE - 1),
                )
            };
            let (x0, x1) = clip(min.x, max.x, corner.0);
            let (z0, z1) = clip(min.z, max.z, corner.1);
            if x0 > x1 || z0 > z1 {
                return None;
            }
            let wide = x1 - x0 + 1 + 2 * spread;
            let columns = Columns::new(
                shared,
                (corner.0 + x0 - spread) * stride,
                (corner.1 + z0 - spread) * stride,
                (wide, z1 - z0 + 1 + 2 * spread),
                stride,
            );
            let mut materials =
                matches!(op, SculptOp::Replace { .. }).then(|| Materials::new(shared, min, max));
            let mut tile = shared
                .offset_tile(tx, tz)
                .map_or_else(OffsetTile::empty, |tile| (**tile).clone());
            let mut touched: Option<(Vec2, Vec2)> = None;
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let row = (z - z0 + spread) * wide + x - x0 + spread;
                    let height = columns.height[row as usize];
                    let place = Vec2::new((corner.0 + x) as f32, (corner.1 + z) as f32);
                    let point = Vec3::new(place.x * OFFSET_CELL, height, place.y * OFFSET_CELL);
                    let weight = if height.is_nan() {
                        0.0
                    } else {
                        brush.weight(point)
                    };
                    if weight <= 0.0 {
                        continue;
                    }
                    let share = weight * strength;
                    let painted = share > grain(place.x as i32, 0, place.y as i32);
                    let index = (z * TILE_SIDE + x) as usize;
                    let mut sample = tile.get(index);
                    let shift = match op {
                        SculptOp::Grow => share * rate(brush),
                        SculptOp::Erode => -share * rate(brush),
                        SculptOp::Smooth => {
                            let mut sum = 0.0;
                            for ring in rings(spread) {
                                for (dz, wz) in ring {
                                    for (dx, wx) in ring {
                                        let beside =
                                            columns.height[(row + dz * wide + dx) as usize];
                                        let beside = if beside.is_nan() { height } else { beside };
                                        sum += beside * wx * wz;
                                    }
                                }
                            }
                            (sum / 32.0 - height) * share
                        }
                        SculptOp::Flatten {
                            point: on,
                            normal,
                            mode,
                        } => {
                            let normal = normal.normalize_or(Vec3::Y);
                            let across = normal.x * (point.x - on.x) + normal.z * (point.z - on.z);
                            let to = on.y - across / normal.y - height;
                            match mode {
                                FlattenMode::Both => to * share,
                                FlattenMode::Erode => to.min(0.0) * share,
                                FlattenMode::Grow => to.max(0.0) * share,
                            }
                        }
                        _ => 0.0,
                    };
                    sample.offset += shift;
                    let paints = match op {
                        SculptOp::Paint => painted,
                        SculptOp::Grow => !brush.auto_material && painted,
                        SculptOp::Replace { from } => {
                            painted
                                && materials.as_mut().is_some_and(|materials| {
                                    materials.at(point, 0.0).material() == from.index()
                                })
                        }
                        _ => false,
                    };
                    if paints {
                        sample.paint = brush.material.index();
                    }
                    if tile.set(index, sample) {
                        touched = Some(touched.map_or((place, place), |(low, high)| {
                            (low.min(place), high.max(place))
                        }));
                    }
                }
            }
            let (low, high) = touched?;
            tile.settle();
            let edge = |at: Vec2, past: f32, y: f32| {
                let at = (at + past) * OFFSET_CELL;
                Vec3::new(at.x, y, at.y)
            };
            Some((
                TileKey::Offset { z: tz, x: tx },
                Tile::Offset(Arc::new(tile)),
                edge(low, -2.0, f32::NEG_INFINITY),
                edge(high, 2.0, f32::INFINITY),
            ))
        })
        .collect();
    let mut edited = Edited::default();
    for (key, tile, low, high) in written {
        if field.put(key, Some(tile), Some((low, high))) {
            edited.add(low, high);
        }
    }
    edited
}

fn span(brush: &Brush) -> f32 {
    match brush.shape {
        BrushShape::Cylinder => brush.radius.min(brush.half_height),
        _ => brush.radius,
    }
}

fn toward(now: f32, goal: f32, share: f32, band: f32) -> f32 {
    let (now, goal) = (told(now, band), told(goal, band));
    now + (goal - now) * share
}

fn sculpt_solid(field: &mut TerrainField, adds: bool, brush: &Brush, strength: f32) -> Edited {
    let level = level_for(brush.radius * 2.0);
    let (cell, band) = (BRICK_CELLS[level], BRICK_BANDS[level]);
    let span = span(brush);
    let whole = Brush {
        within: None,
        ..*brush
    };
    let edge = |point: Vec3| (whole.reach(point) - 1.0) * span;
    let (min, max) = reach(brush);
    let past = band + cell;
    let material = brush.material.index();
    let lays = adds && !brush.auto_material && material != KEEP_MATERIAL;
    reshape(
        field,
        &Reshape {
            min: min - past,
            max: max + past,
            level,
            margin: 0.0,
            touches: &|middle, radius| {
                let cut = brush.within.is_some_and(|(low, high)| {
                    (middle - radius).cmplt(low).any() || (middle + radius).cmpgt(high).any()
                });
                match Touch::of_form(edge(middle), radius, band) {
                    Touch::Same if cut => Touch::Some,
                    touch => touch,
                }
            },
            solid: Some(&|from, step, out| {
                wide(
                    #[inline(always)]
                    || {
                        brush.reach_along(from, step, out);
                        for out in out {
                            *out = (*out - 1.0) * span;
                        }
                    },
                );
            }),
            idle: if adds {
                Idle {
                    ground: if lays { Left::Of(material) } else { Left::All },
                    air: Left::None,
                }
            } else {
                Idle {
                    ground: Left::None,
                    air: Left::All,
                }
            },
            distance: move |here: &Here| {
                let now = here.distance;
                let goal = if adds {
                    now.min(here.solid)
                } else {
                    now.max(-here.solid)
                };
                toward(now, goal, strength, band)
            },
            material: move |here: &Here, after: f32| {
                let new = (after < here.cell) & (here.solid < here.cell);
                if lays & new { material } else { here.laid }
            },
        },
    )
}

fn sculpt_bricks(field: &mut TerrainField, op: SculptOp, brush: &Brush, strength: f32) -> Edited {
    let level = level_for(brush.radius * 2.0);
    let cell = BRICK_CELLS[level];
    let band = BRICK_BANDS[level];
    let spread = ((brush.radius * 0.12 / cell) as i32).clamp(1, 3);
    let whole = Brush {
        within: None,
        ..*brush
    };
    let away = |point: Vec3| (whole.reach(point) - 1.0) * span(brush);
    let (min, max) = reach(brush);
    let weight = |here: &Here| brush.weight(here.point) * strength;
    let from = match op {
        SculptOp::Replace { from } => Some((from.index(), field.clone())),
        _ => None,
    };
    reshape(
        field,
        &Reshape {
            min,
            max,
            level,
            margin: match op {
                SculptOp::Smooth => spread as f32 * cell,
                SculptOp::Grow | SculptOp::Erode => LOOK as f32 * cell,
                _ => 0.0,
            },
            touches: &|middle, radius| {
                if away(middle) > radius {
                    Touch::Nothing
                } else {
                    Touch::Some
                }
            },
            solid: None,
            idle: match op {
                SculptOp::Paint | SculptOp::Replace { .. } => Idle {
                    ground: Left::All,
                    air: Left::All,
                },
                _ => Idle::NONE,
            },
            distance: |here: &Here| {
                let now = here.distance;
                match op {
                    SculptOp::Grow => moved(here, -weight(here) * rate(brush)),
                    SculptOp::Erode => moved(here, weight(here) * rate(brush)),
                    SculptOp::Smooth => {
                        let share = weight(here);
                        if share <= 0.0 {
                            return now;
                        }
                        let spread = (spread as f32 * cell / here.cell) as i32;
                        let mut sum = 0.0;
                        for ring in rings(spread) {
                            for (dy, wy) in ring {
                                for (dz, wz) in ring {
                                    for (dx, wx) in ring {
                                        let beside = here.beside(IVec3::new(dx, dy, dz));
                                        sum += beside.clamp(-band, band) * wx * wy * wz;
                                    }
                                }
                            }
                        }
                        toward(now, sum / 128.0, share, band)
                    }
                    SculptOp::Flatten {
                        point,
                        normal,
                        mode,
                    } => {
                        let over = (here.point - point).dot(normal.normalize_or(Vec3::Y));
                        let goal = match mode {
                            FlattenMode::Both => over,
                            FlattenMode::Erode => now.max(over),
                            FlattenMode::Grow => now.min(over),
                        };
                        toward(now, goal, weight(here), band)
                    }
                    _ => now,
                }
            },
            material: |here: &Here, after: f32| {
                let near = after.abs() < here.cell * 1.5;
                let painted = || {
                    let at = (here.point / QUARTER).as_ivec3();
                    weight(here) > grain(at.x, at.y, at.z)
                };
                let lays = match op {
                    SculptOp::Grow => !brush.auto_material && near && painted(),
                    SculptOp::Paint => near && painted(),
                    SculptOp::Replace { .. } => {
                        near && painted()
                            && from.as_ref().is_some_and(|(from, before)| {
                                let point = here.point;
                                Materials::new(before, point, point)
                                    .at(point, 0.0)
                                    .material()
                                    == *from
                            })
                    }
                    _ => false,
                };
                if lays && brush.material.index() != KEEP_MATERIAL {
                    brush.material.index()
                } else {
                    here.laid
                }
            },
        },
    )
}

#[cfg(test)]
mod tests;
