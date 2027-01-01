use glam::{Quat, Vec3};

use super::{InstanceArena, InstanceComponent, InstanceId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Option<Vec3>,
}

pub fn placement_target(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let node = arena.get(id)?;
    match &node.component {
        InstanceComponent::Object(_) | InstanceComponent::Camera(_) => Some(id),
        InstanceComponent::Light(_)
        | InstanceComponent::Sound(_)
        | InstanceComponent::Particle(_) => {
            let parent = node.parent?;
            arena.is_object(parent).then_some(parent)
        }
        _ => None,
    }
}

fn object_size(object: &crate::instance::object::ObjectComponent) -> Option<Vec3> {
    if object.geometry.is_none()
        && let Some(stamp) = object.terrain_stamp()
    {
        return Some(stamp.size);
    }
    let size = object.size();
    (object.geometry.is_some() || size != Vec3::ZERO).then_some(size)
}

pub fn stored_placement(component: &InstanceComponent) -> Option<Placement> {
    Some(match component {
        InstanceComponent::Object(object) => Placement {
            position: object.frame.position,
            rotation: object.frame.rotation,
            size: object_size(object),
        },
        InstanceComponent::Camera(camera) => Placement {
            position: camera.position,
            rotation: camera.rotation,
            size: None,
        },
        _ => return None,
    })
}

fn set_object_size(object: &mut crate::instance::object::ObjectComponent, size: Vec3) {
    use crate::instance::object::ColliderSource;
    if let Some(geometry) = &mut object.geometry {
        geometry.size = size;
    } else if let Some(stamp) = object.terrain_stamp_mut() {
        stamp.size = size;
    } else if let Some(collider) = &mut object.collider
        && let ColliderSource::Primitive { size: own, .. } = &mut collider.source
    {
        *own = size;
    }
}

pub fn set_stored_placement(component: &mut InstanceComponent, placement: &Placement) -> bool {
    let rotation = placement.rotation.normalize();
    match component {
        InstanceComponent::Object(object) => {
            object.frame = crate::instance::object::Pose::new(placement.position, rotation);
            if let Some(size) = placement.size {
                set_object_size(object, size);
            }
        }
        InstanceComponent::Camera(camera) => {
            camera.position = placement.position;
            camera.rotation = rotation;
        }
        _ => return false,
    }
    true
}

pub fn world_placement(arena: &InstanceArena, id: InstanceId) -> Option<Placement> {
    if let Some(object) = arena.object(id) {
        let world = arena.world_pose(id)?;
        return Some(Placement {
            position: world.position,
            rotation: world.rotation,
            size: object_size(object),
        });
    }
    stored_placement(&arena.get(id)?.component)
}

pub fn stored_from_world(
    arena: &InstanceArena,
    id: InstanceId,
    placement: &Placement,
) -> Placement {
    match arena.object(id) {
        Some(object) if !object.world_authoritative() => {
            let local = arena
                .parent_world(id)
                .relative(crate::instance::object::Pose::new(
                    placement.position,
                    placement.rotation,
                ));
            Placement {
                position: local.position,
                rotation: local.rotation,
                size: placement.size,
            }
        }
        _ => *placement,
    }
}

pub fn set_world_placement(
    arena: &mut InstanceArena,
    id: InstanceId,
    placement: &Placement,
) -> bool {
    if arena.is_object(id) {
        let moved = arena.set_world_frame(
            id,
            crate::instance::object::Pose::new(placement.position, placement.rotation.normalize()),
        );
        if let Some(size) = placement.size {
            use crate::instance::object::ComponentKind;
            let kind = match arena.object(id) {
                Some(object) if object.geometry.is_some() => ComponentKind::Geometry,
                Some(object) if object.terrain_stamp().is_some() => ComponentKind::TerrainStamp,
                _ => ComponentKind::Collider,
            };
            arena.edit_builtin(id, kind, |object| set_object_size(object, size));
        }
        return moved;
    }
    let local = stored_from_world(arena, id, placement);
    arena
        .get_mut(id)
        .is_some_and(|node| set_stored_placement(&mut node.component, &local))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;
    use crate::instance::ClassId;
    use crate::instance::object::{BuiltinComponent, Geometry, ObjectComponent, Pose};

    fn world_with_object() -> (World, InstanceId) {
        let mut world = World::new();
        let root = world.world_root_id();
        let arena = world.instances_mut();
        let id = arena.allocate(
            ClassId::Object,
            "Block",
            InstanceComponent::Object(ObjectComponent::at(Pose::new(
                Vec3::new(10.0, 0.0, 0.0),
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            ))),
        );
        arena
            .add_builtin(id, BuiltinComponent::Geometry(Geometry::default()))
            .unwrap();
        arena.set_parent(id, Some(root)).unwrap();
        (world, id)
    }

    fn child(world: &mut World, class: ClassId, parent: Option<InstanceId>) -> InstanceId {
        let id = world.create_instance(class).unwrap();
        assert!(world.set_instance_parent(id, parent));
        id
    }

    #[test]
    fn gizmo_on_light_moves_object() {
        let (mut world, object) = world_with_object();
        let light = child(&mut world, ClassId::PointLight, Some(object));
        assert_eq!(placement_target(world.instances(), light), Some(object));
    }

    #[test]
    fn child_transform_is_relative_to_parent() {
        let (mut world, object) = world_with_object();
        let socket = child(&mut world, ClassId::Object, Some(object));
        let arena = world.instances_mut();
        let target = Placement {
            position: Vec3::new(10.0, 3.0, -2.0),
            rotation: Quat::IDENTITY,
            size: None,
        };
        assert!(set_world_placement(arena, socket, &target));
        let back = world_placement(arena, socket).unwrap();
        assert!(back.position.distance(target.position) < 1e-4);
        assert!(back.rotation.angle_between(Quat::IDENTITY) < 1e-4);
        let local = arena.object(socket).unwrap().frame.position;
        assert!(local.distance(Vec3::new(2.0, 3.0, 0.0)) < 1e-4, "{local}");
    }
}
