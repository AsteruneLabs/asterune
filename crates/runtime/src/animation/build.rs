use glam::{Quat, Vec3};

use crate::instance::{InstanceComponent, InstanceId, JointKind};
use crate::world::World;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuiltRig {
    pub model: InstanceId,
    pub root: InstanceId,
    pub parts: usize,
    pub joints: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigOptions {
    pub scene: &'static str,
    pub origin: Vec3,
}

pub fn build_rig(world: &mut World, parent: InstanceId, options: &RigOptions) -> Option<BuiltRig> {
    let model = world
        .instantiate_scene(
            options.scene,
            Some(parent),
            Some((options.origin, Quat::IDENTITY)),
        )
        .ok()?;
    let _ = world.instances_mut().set_name(model, "Rig".to_owned());
    let root = world
        .object(model)
        .and_then(|object| object.animator())
        .and_then(|animator| animator.skeleton_root)
        .unwrap_or(model);
    let descendants = world.instances().descendants(model);
    let parts = descendants
        .iter()
        .filter(|id| {
            world
                .object(**id)
                .is_some_and(|object| object.geometry.is_some())
        })
        .count();
    let joints = descendants
        .iter()
        .filter(|id| {
            world.node(**id).is_some_and(|node| {
                matches!(&node.component, InstanceComponent::Joint(joint) if joint.kind == JointKind::Motor6D)
            })
        })
        .count();
    Some(BuiltRig {
        model,
        root,
        parts,
        joints,
    })
}
