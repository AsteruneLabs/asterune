use std::hash::{Hash, Hasher};

use glam::{Quat, Vec3};

use crate::instance::{InstanceArena, InstanceId};

use super::{ComponentKind, CurveScatter, Pose};

pub const MAX_COPIES: usize = 2000;

pub fn source(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let scatter = arena.object(id)?.curve_scatter()?;
    super::curve_source(arena, id, scatter.curve)
}

pub fn key(arena: &InstanceArena, id: InstanceId) -> Option<u64> {
    let settings = arena.object(id)?.curve_scatter()?;
    let source = source(arena, id)?;
    let curve = arena.object(source)?.curve()?;
    let pose = arena.world_pose(source)?;
    let template = settings.template?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let revision = arena.mutation_revision(template)?;
    (
        curve.fingerprint(),
        template,
        revision,
        settings.align,
        settings.seed,
        settings.stretch,
    )
        .hash(&mut hasher);
    let CurveScatter {
        spacing,
        jitter,
        spread,
        turn,
        offset,
        ..
    } = settings;
    for value in pose
        .position
        .to_array()
        .into_iter()
        .chain(pose.rotation.to_array())
        .chain(offset.to_array())
        .chain([*spacing, *jitter, *spread, *turn])
    {
        value.to_bits().hash(&mut hasher);
    }
    Some(hasher.finish().max(1))
}

fn random(seed: u32, index: usize, draw: u32) -> f32 {
    let mut state = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((index as u32).wrapping_mul(0x85EB_CA6B))
        .wrapping_add(draw.wrapping_mul(0xC2B2_AE35))
        | 1;
    for _ in 0..3 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
    }
    (state >> 8) as f32 / (1u32 << 24) as f32
}

pub fn rebuild(arena: &mut InstanceArena, id: InstanceId) -> Result<usize, String> {
    let placed = place(arena, id);
    if let Some(key) = key(arena, id) {
        mark(arena, id, key);
    }
    placed
}

fn mark(arena: &mut InstanceArena, id: InstanceId, key: u64) {
    arena.edit_builtin(id, ComponentKind::CurveScatter, |object| {
        if let Some(scatter) = object.curve_scatter_mut() {
            scatter.built = key;
        }
    });
}

fn place(arena: &mut InstanceArena, id: InstanceId) -> Result<usize, String> {
    let settings = arena
        .object(id)
        .and_then(|object| object.curve_scatter())
        .ok_or("no CurveScatter")?
        .clone();
    let template = settings
        .template
        .ok_or("set its Template: the Object it copies")?;
    if template == id
        || arena.is_descendant_of(template, id)
        || arena.is_descendant_of(id, template)
    {
        return Err("its Template can't hold it or be inside it".into());
    }
    let template_pose = arena
        .world_pose(template)
        .ok_or("its Template is not an Object")?;
    let source = source(arena, id)
        .ok_or("nothing to scatter along: set its Curve, or put it under an Object with one")?;
    let pose = arena.world_pose(source).ok_or("its curve is gone")?;
    let table = arena
        .object(source)
        .and_then(|object| object.curve())
        .ok_or("its Curve Object has no Curve")?
        .table()
        .clone();
    let length = table.length();
    let spacing = settings.spacing.max(0.1);
    let closed = table.curve().closed;
    let count = if length <= 1e-4 {
        0
    } else if settings.stretch {
        (length / spacing).ceil() as usize
    } else if closed {
        (length / spacing).floor().max(1.0) as usize
    } else {
        (length / spacing).floor() as usize + 1
    }
    .min(MAX_COPIES);

    let revision = arena.mutation_revision(template).unwrap_or(0);
    let mut copies = arena.children(id);
    if settings.cloned != 0 && settings.cloned != revision {
        for copy in copies.drain(..) {
            arena.destroy(copy).map_err(|error| format!("{error:?}"))?;
        }
    }
    arena.edit_builtin(id, ComponentKind::CurveScatter, |object| {
        if let Some(scatter) = object.curve_scatter_mut() {
            scatter.cloned = revision;
        }
    });
    let template_size = arena
        .object(template)
        .map_or(Vec3::ONE, |object| object.size());
    let template_collider = arena
        .object(template)
        .and_then(primitive_collider_size)
        .unwrap_or(template_size);
    while copies.len() > count {
        let extra = copies.pop().expect("more than count");
        arena.destroy(extra).map_err(|error| format!("{error:?}"))?;
    }
    while copies.len() < count {
        let copy = arena
            .clone_subtree(template)
            .map_err(|error| format!("can't copy its Template: {error:?}"))?;
        arena
            .set_parent(copy, Some(id))
            .map_err(|error| format!("{error:?}"))?;
        copies.push(copy);
    }
    for (index, copy) in copies.iter().enumerate() {
        let jitter =
            (random(settings.seed, index, 0) - 0.5) * settings.jitter.clamp(0.0, 1.0) * spacing;
        let start = index as f32 * spacing;
        let along = if settings.stretch {
            let span = spacing.min(length - start);
            let size = Vec3::new(template_size.x, template_size.y, span * 1.04);
            resize(arena, *copy, size, size);
            start + span * 0.5
        } else {
            resize(arena, *copy, template_size, template_collider);
            (start + jitter).clamp(0.0, length)
        };
        let Some(sample) = table.sample(along) else {
            continue;
        };
        let side = (random(settings.seed, index, 1) * 2.0 - 1.0) * settings.spread.max(0.0);
        let offset = sample.right() * (side + settings.offset.x)
            + sample.normal * settings.offset.y
            + sample.tangent * settings.offset.z;
        let at = pose.transform_point(sample.position + offset);
        let facing = if settings.align {
            pose.rotation * sample.rotation()
        } else {
            Quat::IDENTITY
        };
        let turn = Quat::from_axis_angle(
            Vec3::Y,
            (random(settings.seed, index, 2) * 2.0 - 1.0) * settings.turn.to_radians(),
        );
        arena.set_world_frame(
            *copy,
            Pose::new(at, (facing * turn * template_pose.rotation).normalize()),
        );
    }
    Ok(count)
}

fn primitive_collider_size(object: &super::ObjectComponent) -> Option<Vec3> {
    match object.collider.as_ref().map(|collider| &collider.source) {
        Some(super::ColliderSource::Primitive { size, .. }) => Some(*size),
        _ => None,
    }
}

fn resize(arena: &mut InstanceArena, copy: InstanceId, geometry: Vec3, collider: Vec3) {
    use super::ColliderSource;
    if arena
        .object(copy)
        .and_then(|object| object.geometry.as_ref())
        .is_some_and(|held| held.size != geometry)
    {
        arena.edit_builtin(copy, ComponentKind::Geometry, |object| {
            if let Some(held) = object.geometry.as_mut() {
                held.size = geometry;
            }
        });
    }
    if arena
        .object(copy)
        .and_then(primitive_collider_size)
        .is_some_and(|held| held != collider)
    {
        arena.edit_builtin(copy, ComponentKind::Collider, |object| {
            if let Some(ColliderSource::Primitive { size: held, .. }) = object
                .collider
                .as_mut()
                .map(|collider| &mut collider.source)
            {
                *held = collider;
            }
        });
    }
}

pub fn sync(arena: &mut InstanceArena) -> (Vec<InstanceId>, Vec<(InstanceId, String)>) {
    let mut placed = Vec::new();
    let mut failed = Vec::new();
    for id in arena
        .builtin_ids(ComponentKind::CurveScatter)
        .iter()
        .copied()
    {
        let Some(key) = key(arena, id) else {
            continue;
        };
        if arena
            .object(id)
            .and_then(|object| object.curve_scatter())
            .is_some_and(|scatter| scatter.built == key)
        {
            continue;
        }
        match place(arena, id) {
            Ok(_) => placed.push(id),
            Err(problem) => failed.push((id, problem)),
        }
        mark(arena, id, key);
    }
    (placed, failed)
}
