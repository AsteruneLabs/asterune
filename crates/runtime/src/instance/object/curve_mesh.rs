use std::hash::{Hash, Hasher};

use crate::instance::{InstanceArena, InstanceId};

use super::{ComponentKind, CurveMesh, Pose};

pub fn source(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let mesh = arena.object(id)?.curve_mesh()?;
    super::curve_source(arena, id, mesh.curve)
}

pub fn key(arena: &InstanceArena, id: InstanceId) -> Option<u64> {
    let settings = arena.object(id)?.curve_mesh()?;
    let source = source(arena, id)?;
    let curve = arena.object(source)?.curve()?;
    let pose = arena.world_pose(source)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    curve.fingerprint().hash(&mut hasher);
    let mut floats = |values: &[f32]| {
        values
            .iter()
            .for_each(|value| value.to_bits().hash(&mut hasher))
    };
    floats(&pose.position.to_array());
    floats(&pose.rotation.to_array());
    let CurveMesh {
        profile,
        width,
        height,
        sides,
        spacing,
        texture_length,
        ..
    } = settings;
    floats(&[
        f32::from(*profile),
        *width,
        *height,
        *sides as f32,
        *spacing,
        *texture_length,
    ]);
    Some(hasher.finish().max(1))
}

pub fn rebuild(arena: &mut InstanceArena, id: InstanceId) -> Result<(), String> {
    let made = make(arena, id);
    if let Some(key) = key(arena, id) {
        mark(arena, id, key);
    }
    made
}

fn mark(arena: &mut InstanceArena, id: InstanceId, key: u64) {
    arena.edit_builtin(id, ComponentKind::CurveMesh, |object| {
        if let Some(mesh) = object.curve_mesh_mut() {
            mesh.built = key;
        }
    });
}

fn make(arena: &mut InstanceArena, id: InstanceId) -> Result<(), String> {
    let settings = arena
        .object(id)
        .and_then(|object| object.curve_mesh())
        .ok_or("no CurveMesh")?
        .clone();
    if !arena
        .object(id)
        .is_some_and(|object| object.geometry.is_some())
    {
        return Err("a CurveMesh needs a Geometry".into());
    }
    let source = source(arena, id)
        .ok_or("nothing to sweep: set its Curve, or put it under an Object with one")?;
    let curve = arena
        .object(source)
        .and_then(|object| object.curve())
        .ok_or("its Curve Object has no Curve")?;
    let mut mesh = asterune_geometry::sweep(curve.table(), &settings.sweep());
    if mesh.face_count() == 0 {
        return Err("its curve is too short to sweep".into());
    }
    if mesh.triangle_count() > crate::instance::geometry::TRIANGLE_BUDGET {
        return Err(format!(
            "the sweep is over {} triangles",
            crate::instance::geometry::TRIANGLE_BUDGET
        ));
    }
    let (from, at) = (
        arena.world_pose(source).ok_or("its curve is gone")?,
        arena.world_pose(id).ok_or("it is gone")?,
    );
    let frame = Pose::new(at.position, at.rotation);
    let relative = frame.relative(from);
    mesh.transform(glam::Affine3A::from_rotation_translation(
        relative.rotation,
        relative.position,
    ));
    let offset = arena
        .edit_builtin(id, ComponentKind::Geometry, |object| {
            let geometry = object.geometry.as_mut()?;
            crate::instance::geometry::fit_geometry_to_mesh(geometry, mesh).ok()
        })
        .flatten()
        .ok_or("the sweep made no mesh")?;
    if offset != glam::Vec3::ZERO {
        arena.set_world_frame(
            id,
            Pose::new(frame.position + frame.rotation * offset, frame.rotation),
        );
    }
    Ok(())
}

pub fn sync(arena: &mut InstanceArena) -> (Vec<InstanceId>, Vec<(InstanceId, String)>) {
    let mut made = Vec::new();
    let mut failed = Vec::new();
    for id in arena.builtin_ids(ComponentKind::CurveMesh).iter().copied() {
        let Some(key) = key(arena, id) else {
            continue;
        };
        if arena
            .object(id)
            .and_then(|object| object.curve_mesh())
            .is_some_and(|mesh| mesh.built == key)
        {
            continue;
        }
        match make(arena, id) {
            Ok(()) => made.push(id),
            Err(problem) => failed.push((id, problem)),
        }
        mark(arena, id, key);
    }
    (made, failed)
}
