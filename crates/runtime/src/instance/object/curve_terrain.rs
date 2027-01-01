use std::hash::{Hash, Hasher};

use rustc_hash::FxHashMap;

use asterune_core_types::terrain::features::{
    Feature, FeatureKind, Ribbon, RibbonMode, RibbonPoint,
};

use asterune_core_types::terrain::{Palette, PaletteEntry, TerrainField, TerrainMaterial};

use crate::instance::{InstanceArena, InstanceComponent, InstanceId};

use super::{ComponentKind, CurveTerrain, river_bed, terrain_stamp};

pub(super) fn layer_or(
    palette: &Palette,
    name: &str,
    wire: u8,
    otherwise: TerrainMaterial,
) -> TerrainMaterial {
    layer(palette, name)
        .or_else(|| TerrainMaterial::from_wire(wire))
        .unwrap_or(otherwise)
}

fn layer(palette: &Palette, name: &str) -> Option<TerrainMaterial> {
    let named =
        |(_, entry): &(TerrainMaterial, &PaletteEntry)| entry.name.as_deref() == Some(name.trim());
    palette.layers().find(named).map(|(layer, _)| layer)
}

pub(super) fn warn_of_missing(palette: &Palette, name: &str) {
    if !name.trim().is_empty() && layer(palette, name).is_none() {
        tracing::warn!("The terrain has no layer {name:?}; the material is used instead");
    }
}

pub fn source(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let terrain = arena.object(id)?.curve_terrain()?;
    super::curve_source(arena, id, terrain.curve)
}

fn key(arena: &InstanceArena, field: &TerrainField, id: InstanceId) -> Option<u64> {
    let settings = arena
        .object(id)?
        .curve_terrain()
        .filter(|settings| settings.enabled)?;
    let source = source(arena, id)?;
    let curve = arena.object(source)?.curve()?;
    let pose = arena.world_pose(source)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    curve.fingerprint().hash(&mut hasher);
    for value in pose
        .position
        .to_array()
        .into_iter()
        .chain(pose.rotation.to_array())
        .chain([
            settings.width,
            settings.depth,
            settings.shoulder,
            settings.softness,
            settings.breakup,
        ])
    {
        value.to_bits().hash(&mut hasher);
    }
    (settings.mode, made_of(settings, field), settings.order).hash(&mut hasher);
    Some(hasher.finish())
}

fn made_of(settings: &CurveTerrain, field: &TerrainField) -> TerrainMaterial {
    layer_or(
        field.palette(),
        &settings.layer,
        settings.material,
        TerrainMaterial::ASPHALT,
    )
}

fn feature(
    arena: &InstanceArena,
    field: &TerrainField,
    id: InstanceId,
    stamp: u64,
) -> Option<Feature> {
    let settings = arena.object(id)?.curve_terrain()?;
    warn_of_missing(field.palette(), &settings.layer);
    let source = source(arena, id)?;
    let pose = arena.world_pose(source)?;
    let radius = settings.radius();
    let points = arena
        .object(source)?
        .curve()?
        .table()
        .samples((radius * 0.5).clamp(0.5, 4.0))
        .into_iter()
        .map(|sample| RibbonPoint {
            position: pose.transform_point(sample.position),
            half_width: radius * sample.scale.max(0.0),
            depth: settings.depth,
        })
        .collect();
    let mode = match settings.mode {
        0 => RibbonMode::Flatten,
        1 => RibbonMode::Carve,
        2 => RibbonMode::Raise,
        3 => RibbonMode::Paint,
        _ => RibbonMode::Tunnel,
    };
    Some(Feature {
        stamp,
        order: settings.order,
        material: made_of(settings, field).index(),
        ..Feature::new(
            id,
            FeatureKind::Ribbon(
                Ribbon::new(mode, points, settings.shoulder)
                    .worn(settings.softness, settings.breakup),
            ),
        )
    })
}

type Key = fn(&InstanceArena, &TerrainField, InstanceId) -> Option<u64>;
type Make = fn(&InstanceArena, &TerrainField, InstanceId, u64) -> Option<Feature>;

const SHAPERS: [(ComponentKind, Key, Make); 3] = [
    (ComponentKind::CurveTerrain, key, feature),
    (ComponentKind::Water, river_bed::key, river_bed::feature),
    (
        ComponentKind::TerrainStamp,
        terrain_stamp::key,
        terrain_stamp::feature,
    ),
];

fn field(arena: &InstanceArena, terrain: InstanceId) -> Option<&TerrainField> {
    match &arena.get(terrain)?.component {
        InstanceComponent::Terrain(terrain) => Some(&terrain.field),
        _ => None,
    }
}

pub fn sync(arena: &mut InstanceArena, terrain: InstanceId) -> bool {
    if !arena.builtin_ids(ComponentKind::TerrainStamp).is_empty() {
        terrain_stamp::look_again();
    }
    let changed = lay(arena, terrain);
    if changed && !arena.builtin_ids(ComponentKind::Water).is_empty() {
        lay(arena, terrain);
    }
    changed
}

fn lay(arena: &mut InstanceArena, terrain: InstanceId) -> bool {
    let shared = &*arena;
    let Some(field) = field(shared, terrain) else {
        return false;
    };
    let wanted: Vec<(InstanceId, u64, Make)> = SHAPERS
        .iter()
        .flat_map(|(kind, key, make)| {
            shared
                .builtin_ids(*kind)
                .iter()
                .filter_map(|id| Some((*id, key(shared, field, *id)?, *make)))
                .collect::<Vec<_>>()
        })
        .collect();
    let laid = field.features();
    let known: FxHashMap<(InstanceId, u64), &Feature> = laid
        .iter()
        .map(|feature| ((feature.owner, feature.stamp), feature))
        .collect();
    let same = laid.len() == wanted.len()
        && wanted
            .iter()
            .all(|(id, stamp, _)| known.contains_key(&(*id, *stamp)));
    if same {
        return false;
    }
    let features = wanted
        .into_iter()
        .filter_map(|(id, stamp, make)| {
            known
                .get(&(id, stamp))
                .map(|feature| Feature::clone(feature))
                .or_else(|| make(shared, field, id, stamp))
        })
        .collect();
    match arena.get_mut(terrain).map(|node| &mut node.component) {
        Some(InstanceComponent::Terrain(terrain)) => terrain.field.set_features(features),
        _ => false,
    }
}
