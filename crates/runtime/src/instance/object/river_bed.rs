use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use glam::{Vec2, Vec3, Vec3Swizzles};
use rustc_hash::FxHashMap;

use asterune_core_types::terrain::features::{
    Feature, FeatureKind, Ribbon, RibbonMode, RibbonPoint,
};
use asterune_core_types::terrain::water::RiverPoint;
use asterune_core_types::terrain::{TerrainField, TerrainMaterial, algorithms};

use crate::instance::{InstanceArena, InstanceId};
use crate::world::ground::without_beds;
use crate::world::water::{river_course, river_source, under_curve};

use super::curve_terrain::{layer_or, warn_of_missing};
use super::{ComponentKind, Water, WaterForm};

pub(crate) const BED_ORDER: i32 = 1000;

fn bed_of(arena: &InstanceArena, id: InstanceId) -> Option<&Water> {
    arena
        .object(id)?
        .water()
        .filter(|water| water.enabled && water.form == WaterForm::River && water.depth > 0.0)
}

fn made_of(water: &Water, field: &TerrainField) -> TerrainMaterial {
    layer_or(
        field.palette(),
        &water.bed_layer,
        water.bed,
        TerrainMaterial::GROUND,
    )
}

#[derive(Clone, Copy)]
struct Lake {
    seed: Vec3,
    reach: f32,
}

fn still_water(arena: &InstanceArena) -> (f32, Vec<Lake>) {
    let mut sea = f32::NEG_INFINITY;
    let mut lakes = Vec::new();
    for id in arena.builtin_ids(ComponentKind::Water).iter() {
        let water = arena.object(*id).and_then(|object| object.water());
        let Some(water) = water.filter(|water| water.enabled) else {
            continue;
        };
        let Some(pose) = arena.world_pose(*id) else {
            continue;
        };
        match water.form {
            WaterForm::Sea => sea = sea.max(pose.position.y),
            WaterForm::Lake => lakes.push(Lake {
                seed: pose.position,
                reach: water.reach,
            }),
            WaterForm::River | WaterForm::Pool => {}
        }
    }
    (sea, lakes)
}

type Levels = Arc<[f32]>;

fn cover(field: &TerrainField, lake: Lake, course: &[RiverPoint], levels: &mut [f32]) {
    let Some(algorithms) = algorithms() else {
        return;
    };
    let level = lake.seed.y;
    let seed = lake.seed.xz();
    let open = |at: Vec2| {
        let point = Vec3::new(at.x, level, at.y);
        at.distance(seed) <= lake.reach && (algorithms.sample)(field, point).distance > 0.0
    };
    let clear = |from: Vec2, to: Vec2| {
        let steps = from.distance(to).ceil().max(1.0) as u32;
        (0..=steps).all(|step| open(from.lerp(to, step as f32 / steps as f32)))
    };
    let at = |index: usize| course[index].position.xz();
    let mut wet = vec![false; course.len()];
    for index in 0..course.len() {
        if wet[index] || course[index].position.y > level + course[index].depth {
            continue;
        }
        if !clear(at(index), seed) {
            continue;
        }
        wet[index] = true;
        for next in index + 1..course.len() {
            if wet[next] || !clear(at(next - 1), at(next)) {
                break;
            }
            wet[next] = true;
        }
        for next in (0..index).rev() {
            if wet[next] || !clear(at(next + 1), at(next)) {
                break;
            }
            wet[next] = true;
        }
    }
    for (stands, wet) in levels.iter_mut().zip(wet) {
        if wet {
            *stands = stands.max(level);
        }
    }
}

type Found = FxHashMap<(u64, InstanceId), (u64, Levels)>;

fn levels(
    arena: &InstanceArena,
    field: &TerrainField,
    id: InstanceId,
    asked: u64,
) -> Option<Levels> {
    static FOUND: Mutex<Option<Found>> = Mutex::new(None);
    const KEPT: usize = 256;
    let found = || FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    let (sea, lakes) = still_water(arena);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (asked, sea.to_bits()).hash(&mut hasher);
    for Lake { seed, reach } in &lakes {
        for value in seed.to_array().into_iter().chain([*reach]) {
            value.to_bits().hash(&mut hasher);
        }
    }
    if !lakes.is_empty() {
        field.revision().hash(&mut hasher);
    }
    let asked = hasher.finish();
    let place = (field.generation(), id);
    if let Some((with, levels)) = found().as_ref().and_then(|found| found.get(&place))
        && *with == asked
    {
        return Some(Arc::clone(levels));
    }
    let course = river_course(arena, id)?;
    let mut levels = vec![sea; course.len()];
    if !lakes.is_empty() {
        let natural = without_beds(field);
        for lake in lakes {
            cover(&natural, lake, &course, &mut levels);
        }
    }
    let levels: Levels = levels.into();
    let mut found = found();
    let found = found.get_or_insert_default();
    if found.len() >= KEPT {
        found.clear();
    }
    found.insert(place, (asked, Arc::clone(&levels)));
    Some(levels)
}

fn shape(arena: &InstanceArena, id: InstanceId) -> Option<u64> {
    let water = bed_of(arena, id)?;
    let source = river_source(arena, id)?;
    let curve = arena.object(source)?.curve()?;
    let pose = arena.world_pose(source)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    curve.fingerprint().hash(&mut hasher);
    for value in pose
        .position
        .to_array()
        .into_iter()
        .chain(pose.rotation.to_array())
        .chain([water.width, water.depth, water.bank])
    {
        value.to_bits().hash(&mut hasher);
    }
    BED_ORDER.hash(&mut hasher);
    Some(hasher.finish())
}

pub(super) fn key(arena: &InstanceArena, field: &TerrainField, id: InstanceId) -> Option<u64> {
    let shape = shape(arena, id)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (shape, made_of(bed_of(arena, id)?, field)).hash(&mut hasher);
    for level in levels(arena, field, id, shape)?.iter() {
        level.to_bits().hash(&mut hasher);
    }
    Some(hasher.finish())
}

pub(super) fn feature(
    arena: &InstanceArena,
    field: &TerrainField,
    id: InstanceId,
    stamp: u64,
) -> Option<Feature> {
    let water = bed_of(arena, id)?;
    warn_of_missing(field.palette(), &water.bed_layer);
    let under = under_curve(water);
    let levels = levels(arena, field, id, shape(arena, id)?)?;
    let mut points: Vec<RibbonPoint> = river_course(arena, id)?
        .into_iter()
        .zip(levels.iter())
        .map(|(point, level)| {
            let drowned = ((level - point.position.y + under) / point.depth).clamp(0.0, 1.0);
            let mut position = point.position;
            if drowned >= 1.0 {
                position.y = position.y.max(*level);
            }
            RibbonPoint {
                position,
                half_width: point.half_width,
                depth: (point.depth + under) * (1.0 - drowned),
            }
        })
        .collect();
    let end = points.iter().rposition(|point| point.depth > 0.0);
    points.truncate(end.map_or(1, |end| end + 2));
    Some(Feature {
        stamp,
        order: BED_ORDER,
        material: made_of(water, field).index(),
        ..Feature::new(
            id,
            FeatureKind::Ribbon(Ribbon::new(RibbonMode::Carve, points.into(), water.bank)),
        )
    })
}
