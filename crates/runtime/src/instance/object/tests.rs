use glam::{Quat, Vec3};

use super::*;
use crate::instance::{BuiltinError, ClassId, InstanceArena, InstanceComponent, InstanceId};

fn object(
    arena: &mut InstanceArena,
    name: &str,
    parent: Option<InstanceId>,
    local: Pose,
) -> InstanceId {
    let id = arena.allocate(
        ClassId::Object,
        name,
        InstanceComponent::Object(ObjectComponent::at(local)),
    );
    if let Some(parent) = parent {
        arena.set_parent_keeping_local(id, Some(parent)).unwrap();
    }
    id
}

fn close(a: Pose, b: Pose) -> bool {
    a.position.distance(b.position) < 1e-4 && 1.0 - a.rotation.dot(b.rotation).abs() < 1e-6
}

fn turn(degrees: f32) -> Quat {
    Quat::from_rotation_y(degrees.to_radians())
}

#[test]
fn world_frames_compose_down_tree_through_folders() {
    let mut arena = InstanceArena::new();
    let root = object(
        &mut arena,
        "Root",
        None,
        Pose::new(Vec3::new(10.0, 0.0, 0.0), turn(90.0)),
    );
    let folder = arena.allocate(ClassId::Folder, "Folder", InstanceComponent::None);
    arena.set_parent(folder, Some(root)).unwrap();
    let leaf = object(
        &mut arena,
        "Leaf",
        Some(folder),
        Pose::at(Vec3::new(0.0, 0.0, -2.0)),
    );
    let expected = Pose::new(Vec3::new(10.0 - 2.0, 0.0, 0.0), turn(90.0));
    assert!(close(arena.world_pose(leaf).unwrap(), expected));
    assert_eq!(
        arena.parent_object(leaf),
        Some(root),
        "the Folder is passed over"
    );
    arena.flush_poses();
    assert!(
        close(arena.world_pose(leaf).unwrap(), expected),
        "and from the table"
    );
    assert!(close(
        arena.local_frame(leaf).unwrap(),
        Pose::at(Vec3::new(0.0, 0.0, -2.0))
    ));
}

#[test]
fn moving_parent_moves_followers_but_not_bodies() {
    let mut arena = InstanceArena::new();
    let group = object(&mut arena, "Group", None, Pose::IDENTITY);
    let follower = object(&mut arena, "Follower", Some(group), Pose::at(Vec3::X));
    let body = object(&mut arena, "Body", Some(group), Pose::at(Vec3::Z));
    arena
        .add_builtin(body, BuiltinComponent::RigidBody(Box::default()))
        .unwrap();
    let below_body = object(&mut arena, "Wheel", Some(body), Pose::at(Vec3::Y));
    arena.flush_poses();
    let start = arena.pose_revision();

    arena.set_world_frame(group, Pose::at(Vec3::new(5.0, 0.0, 0.0)));
    assert!(close(
        arena.world_pose(follower).unwrap(),
        Pose::at(Vec3::new(6.0, 0.0, 0.0))
    ));
    assert!(
        close(arena.world_pose(body).unwrap(), Pose::at(Vec3::Z)),
        "a body is world-authoritative"
    );
    assert!(close(
        arena.world_pose(below_body).unwrap(),
        Pose::at(Vec3::new(0.0, 1.0, 1.0))
    ));
    arena.flush_poses();
    let changed: Vec<InstanceId> = arena.poses_changed_since(start).unwrap().collect();
    assert_eq!(
        changed,
        vec![group, follower],
        "propagation stops at the body"
    );
    assert!(close(
        arena.local_frame(body).unwrap(),
        Pose::at(Vec3::new(-5.0, 0.0, 1.0))
    ));
}

#[test]
fn transform_flush_processes_only_dirty_leaf() {
    let mut arena = InstanceArena::new();
    let group = object(&mut arena, "Group", None, Pose::IDENTITY);
    let leaves: Vec<InstanceId> = (0..100)
        .map(|index| {
            object(
                &mut arena,
                "Leaf",
                Some(group),
                Pose::at(Vec3::X * index as f32),
            )
        })
        .collect();
    arena.flush_poses();
    let start = arena.pose_revision();
    arena.flush_poses();
    assert_eq!(
        arena.pose_revision(),
        start,
        "nothing written, nothing worked out"
    );
    arena.set_local_frame(leaves[7], Pose::at(Vec3::new(7.0, 1.0, 0.0)));
    arena.flush_poses();
    let changed: Vec<InstanceId> = arena.poses_changed_since(start).unwrap().collect();
    assert_eq!(changed, vec![leaves[7]]);
}

#[test]
fn reparent_keeps_world_frame() {
    let mut arena = InstanceArena::new();
    let root = arena.allocate(ClassId::World, "World", InstanceComponent::None);
    let a = object(
        &mut arena,
        "A",
        Some(root),
        Pose::new(Vec3::new(3.0, 0.0, 0.0), turn(45.0)),
    );
    let b = object(
        &mut arena,
        "B",
        Some(root),
        Pose::at(Vec3::new(-4.0, 2.0, 0.0)),
    );
    let child = object(
        &mut arena,
        "Child",
        Some(a),
        Pose::at(Vec3::new(1.0, 0.0, 0.0)),
    );
    let grandchild = object(&mut arena, "Grandchild", Some(child), Pose::at(Vec3::Y));
    let world = arena.world_pose(child).unwrap();
    let below = arena.world_pose(grandchild).unwrap();
    arena.set_parent(child, Some(b)).unwrap();
    assert!(close(arena.world_pose(child).unwrap(), world));
    assert!(
        close(arena.world_pose(grandchild).unwrap(), below),
        "its subtree with it"
    );
    assert!(close(
        arena.local_frame(grandchild).unwrap(),
        Pose::at(Vec3::Y)
    ));
    arena.set_parent(child, None).unwrap();
    assert!(
        close(arena.object(child).unwrap().frame, world),
        "detached: frame is the world"
    );

    let fresh = arena.allocate(
        ClassId::Object,
        "Point",
        InstanceComponent::Object(Default::default()),
    );
    arena.set_parent(fresh, Some(b)).unwrap();
    assert!(close(
        arena.world_pose(fresh).unwrap(),
        arena.world_pose(b).unwrap()
    ));
    arena.set_parent(fresh, Some(a)).unwrap();
    assert!(close(
        arena.world_pose(fresh).unwrap(),
        arena.world_pose(b).unwrap()
    ));

    let moved = arena.allocate(
        ClassId::Object,
        "Moved",
        InstanceComponent::Object(Default::default()),
    );
    arena.set_world_frame(moved, Pose::at(Vec3::new(9.0, 9.0, 9.0)));
    arena.set_parent(moved, Some(b)).unwrap();
    assert!(close(
        arena.world_pose(moved).unwrap(),
        Pose::at(Vec3::new(9.0, 9.0, 9.0))
    ));

    let offset = arena.allocate(
        ClassId::Object,
        "Offset",
        InstanceComponent::Object(Default::default()),
    );
    arena.set_local_frame(offset, Pose::at(Vec3::Y));
    arena.set_parent(offset, Some(b)).unwrap();
    assert!(close(arena.local_frame(offset).unwrap(), Pose::at(Vec3::Y)));
}

#[test]
fn body_keeps_world_frame_when_added_removed_and_reparented() {
    let mut arena = InstanceArena::new();
    let parent = object(
        &mut arena,
        "Parent",
        None,
        Pose::at(Vec3::new(0.0, 10.0, 0.0)),
    );
    let crate_ = object(&mut arena, "Crate", Some(parent), Pose::at(Vec3::X));
    let world = arena.world_pose(crate_).unwrap();
    arena
        .add_builtin(crate_, BuiltinComponent::RigidBody(Box::default()))
        .unwrap();
    assert!(
        close(arena.object(crate_).unwrap().frame, world),
        "its frame is now the world's"
    );
    let other = object(
        &mut arena,
        "Other",
        None,
        Pose::at(Vec3::new(100.0, 0.0, 0.0)),
    );
    arena.set_parent(crate_, Some(other)).unwrap();
    assert!(close(arena.world_pose(crate_).unwrap(), world));
    arena
        .remove_builtin(crate_, ComponentKind::RigidBody)
        .unwrap();
    assert!(close(arena.world_pose(crate_).unwrap(), world));
    assert!(close(
        arena.object(crate_).unwrap().frame,
        Pose::at(Vec3::new(-99.0, 10.0, 0.0))
    ));
}

#[test]
fn pivot_to_moves_group_and_bodies_once() {
    let mut arena = InstanceArena::new();
    let car = object(&mut arena, "Car", None, Pose::IDENTITY);
    arena
        .add_builtin(car, BuiltinComponent::RigidBody(Box::default()))
        .unwrap();
    let wheel = object(
        &mut arena,
        "Wheel",
        Some(car),
        Pose::at(Vec3::new(2.0, -1.0, 3.0)),
    );
    arena
        .add_builtin(wheel, BuiltinComponent::RigidBody(Box::default()))
        .unwrap();
    let panel = object(&mut arena, "Panel", Some(car), Pose::at(Vec3::Y));
    let target = Pose::new(Vec3::new(50.0, 0.0, 0.0), turn(180.0));
    arena.pivot_to(car, target);
    assert!(close(arena.world_pose(car).unwrap(), target));
    assert!(close(
        arena.world_pose(wheel).unwrap(),
        target.mul(Pose::at(Vec3::new(2.0, -1.0, 3.0)))
    ));
    assert!(close(
        arena.world_pose(panel).unwrap(),
        target.mul(Pose::at(Vec3::Y))
    ));
}

#[test]
fn components_are_added_removed_and_journaled_by_kind() {
    let mut arena = InstanceArena::new();
    let block = object(&mut arena, "Block", None, Pose::IDENTITY);
    let start = arena.global_mutation_revision();
    arena.drain_events();
    let geometry = arena
        .add_builtin(block, BuiltinComponent::Geometry(Geometry::default()))
        .unwrap();
    arena
        .add_builtin(block, BuiltinComponent::Renderable(Renderable::default()))
        .unwrap();
    arena
        .add_builtin(block, BuiltinComponent::Collider(Collider::default()))
        .unwrap();
    assert_eq!(
        arena.add_builtin(block, BuiltinComponent::Collider(Collider::default())),
        Err(BuiltinError::AlreadyPresent(ComponentKind::Collider))
    );
    assert_eq!(&*arena.builtin_ids(ComponentKind::Renderable), &[block]);
    assert!(arena.builtin_ids(ComponentKind::RigidBody).is_empty());
    for kind in [
        ComponentKind::Geometry,
        ComponentKind::Renderable,
        ComponentKind::Collider,
    ] {
        let written: Vec<_> = arena.builtin_written_since(kind, start).unwrap().collect();
        assert_eq!(written, [block], "{kind:?}");
    }
    assert!(arena.drain_events().is_empty());

    let painted = arena.global_mutation_revision();
    arena.edit_builtin(block, ComponentKind::Renderable, |object| {
        object.renderable.as_mut().unwrap().color = [1.0, 0.0, 0.0, 1.0];
    });
    assert_eq!(
        arena
            .builtin_written_since(ComponentKind::Renderable, painted)
            .unwrap()
            .collect::<Vec<_>>(),
        [block]
    );
    assert_eq!(
        arena
            .builtin_written_since(ComponentKind::Collider, painted)
            .unwrap()
            .count(),
        0,
        "a paint edit leaves collision untouched"
    );
    assert!(
        arena
            .builtin_written_since(ComponentKind::Collider, start)
            .unwrap()
            .count()
            > 0
    );

    assert_eq!(
        arena.add_builtin(block, BuiltinComponent::default_of(ComponentKind::WalkMode)),
        Err(BuiltinError::Requires {
            kind: ComponentKind::WalkMode,
            needs: ComponentKind::Movement
        })
    );
    arena
        .add_builtin(block, BuiltinComponent::default_of(ComponentKind::Movement))
        .unwrap();
    arena
        .add_builtin(block, BuiltinComponent::default_of(ComponentKind::WalkMode))
        .unwrap();
    assert!(matches!(
        arena.remove_builtin(block, ComponentKind::Movement),
        Err(BuiltinError::Required { .. })
    ));

    arena
        .remove_builtin(block, ComponentKind::Collider)
        .unwrap();
    arena
        .remove_builtin(block, ComponentKind::Geometry)
        .unwrap();
    let again = arena
        .add_builtin(block, BuiltinComponent::Geometry(Geometry::default()))
        .unwrap();
    assert_ne!(geometry, again);
    assert_eq!(
        arena.object(block).unwrap().stamp(ComponentKind::Geometry),
        Some(again)
    );

    let folder = arena.allocate(ClassId::Folder, "Folder", InstanceComponent::None);
    assert_eq!(
        arena.add_builtin(folder, BuiltinComponent::Collider(Collider::default())),
        Err(BuiltinError::NotAnObject)
    );
}

#[test]
fn copy_preserves_world_root_and_local_child_frames() {
    let mut arena = InstanceArena::new();
    let base = object(&mut arena, "Base", None, Pose::at(Vec3::new(0.0, 5.0, 0.0)));
    let prop = object(
        &mut arena,
        "Prop",
        Some(base),
        Pose::new(Vec3::X, turn(30.0)),
    );
    arena
        .add_builtin(prop, BuiltinComponent::Geometry(Geometry::default()))
        .unwrap();
    let part = object(&mut arena, "Part", Some(prop), Pose::at(Vec3::Z));
    let copy = arena.clone_subtree(prop).unwrap();
    assert!(close(
        arena.world_pose(copy).unwrap(),
        arena.world_pose(prop).unwrap()
    ));
    let copy_part = arena.child_ids(copy)[0];
    assert!(close(
        arena.local_frame(copy_part).unwrap(),
        arena.local_frame(part).unwrap()
    ));
    arena.set_parent(copy, Some(base)).unwrap();
    assert!(
        close(
            arena.local_frame(copy).unwrap(),
            arena.local_frame(prop).unwrap()
        ),
        "put back where it came from, it is where the original is"
    );
    assert!(arena.object(copy).unwrap().geometry.is_some());
}

#[test]
fn shared_copy_restores_frames_and_components() {
    let mut arena = InstanceArena::new();
    let block = object(&mut arena, "Block", None, Pose::IDENTITY);
    let leaf = object(&mut arena, "Leaf", Some(block), Pose::at(Vec3::X));
    arena.flush_poses();
    let before = arena.share();
    arena
        .add_builtin(
            block,
            BuiltinComponent::Collider(Collider::primitive(ColliderShape::Box, Vec3::ONE)),
        )
        .unwrap();
    arena.set_world_frame(block, Pose::at(Vec3::new(9.0, 0.0, 0.0)));
    arena.flush_poses();
    assert!(close(
        arena.world_pose(leaf).unwrap(),
        Pose::at(Vec3::new(10.0, 0.0, 0.0))
    ));
    assert!(before.object(block).unwrap().collider.is_none());
    assert!(close(before.world_pose(leaf).unwrap(), Pose::at(Vec3::X)));
}

#[test]
fn object_destruction_clears_all_indexes() {
    let mut arena = InstanceArena::new();
    let block = object(&mut arena, "Block", None, Pose::IDENTITY);
    arena
        .add_builtin(
            block,
            BuiltinComponent::Collider(Collider::primitive(ColliderShape::Box, Vec3::ONE)),
        )
        .unwrap();
    assert_eq!(arena.builtin_ids(ComponentKind::Collider).len(), 1);
    arena.destroy(block).unwrap();
    assert!(arena.builtin_ids(ComponentKind::Collider).is_empty());
    assert!(arena.object(block).is_none());
}

fn full_block() -> ObjectComponent {
    let mut object = ObjectComponent::at(Pose::new(Vec3::new(1.0, 2.0, 3.0), turn(10.0)));
    object.insert(
        BuiltinComponent::Geometry(Geometry::primitive(Shape::Wedge, Vec3::new(2.0, 3.0, 4.0))),
        0,
    );
    object.insert(
        BuiltinComponent::Renderable(Renderable {
            color: [0.5, 0.25, 0.125, 1.0],
            material: 7,
            transparency: 0.25,
            material_variant: optional_text("Mossy"),
            ..Renderable::default()
        }),
        0,
    );
    object.insert(
        BuiltinComponent::Collider(Collider {
            sensor: true,
            source: ColliderSource::Primitive {
                shape: ColliderShape::Capsule,
                size: Vec3::new(1.0, 0.5, 0.5),
            },
            collision_group: optional_text("Pickups"),
            ..Collider::default()
        }),
        0,
    );
    object.insert(BuiltinComponent::Trigger(Trigger::default()), 0);
    object.insert(BuiltinComponent::Climbable(Climbable::default()), 0);
    object
}

fn without_stamps(mut object: ObjectComponent) -> ObjectComponent {
    for kind in ComponentKind::ALL {
        if let Some(builtin) = object.take(kind) {
            object.insert(builtin, 0);
        }
    }
    object.in_world = false;
    object
}

#[test]
fn object_round_trips_through_props_and_place_document() {
    let mut arena = InstanceArena::new();
    let id = arena.allocate(
        ClassId::Object,
        "Block",
        InstanceComponent::Object(full_block()),
    );
    let body = arena.allocate(
        ClassId::Object,
        "Body",
        InstanceComponent::Object(full_block()),
    );
    arena
        .add_builtin(
            body,
            BuiltinComponent::RigidBody(Box::new(RigidBody::kinematic())),
        )
        .unwrap();
    let text = crate::place::save_place(&arena).unwrap();
    let loaded = crate::place::load_place(&text).unwrap();
    for id in [id, body] {
        assert_eq!(
            without_stamps(loaded.object(id).unwrap().clone()),
            without_stamps(arena.object(id).unwrap().clone()),
        );
    }
    let saved = crate::serialize::save_astx(&arena).unwrap();
    let read = crate::serialize::load_astx(&saved).unwrap();
    assert_eq!(
        without_stamps(read.object(body).unwrap().clone()),
        without_stamps(arena.object(body).unwrap().clone()),
    );
}

#[test]
fn scene_round_trip_preserves_object_components() {
    use crate::layout;
    let root = crate::layout::tests::new_project("objects-layout");
    let (mut world, files) = layout::read_scene_world(&root, "main").unwrap();
    let world_root = crate::layout::tests::scene_root(&world);
    let arena = world.instances_mut();
    let block = arena.allocate(
        ClassId::Object,
        "Block",
        InstanceComponent::Object(full_block()),
    );
    arena
        .set_parent_keeping_local(block, Some(world_root))
        .unwrap();
    let wheel = arena.allocate(
        ClassId::Object,
        "Wheel",
        InstanceComponent::Object(ObjectComponent::at(Pose::at(Vec3::new(0.0, -1.0, 0.0)))),
    );
    arena.set_parent_keeping_local(wheel, Some(block)).unwrap();
    arena
        .add_builtin(wheel, BuiltinComponent::RigidBody(Box::default()))
        .unwrap();
    let empty = arena.allocate(
        ClassId::Object,
        "Socket",
        InstanceComponent::Object(ObjectComponent::at(Pose::at(Vec3::Y))),
    );
    arena.set_parent_keeping_local(empty, Some(block)).unwrap();
    let expected: Vec<(String, ObjectComponent, Pose)> = [block, wheel, empty]
        .into_iter()
        .map(|id| {
            (
                arena.get(id).unwrap().name.clone(),
                without_stamps(arena.object(id).unwrap().clone()),
                arena.world_pose(id).unwrap(),
            )
        })
        .collect();
    layout::write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let text = std::fs::read_to_string(root.join("scenes/main/Block.json")).unwrap();
    assert!(text.contains("\"@Geometry\""), "{text}");
    assert!(text.contains("\"LocalTransform\""), "{text}");
    assert!(text.contains("\"Shape\": \"Wedge\""), "{text}");
    assert!(text.contains("\"@Climbable\": {}"), "{text}");
    assert!(!text.contains("Renderable.Color"), "{text}");

    let (read, _) = layout::read_scene_world(&root, "main").unwrap();
    let arena = read.instances();
    for (name, object, world) in expected {
        let id = arena
            .iter()
            .find(|node| node.name == name)
            .unwrap_or_else(|| panic!("{name} read back"))
            .id;
        let mut read_object = without_stamps(arena.object(id).unwrap().clone());
        read_object.in_world = false;
        assert_eq!(read_object, object, "{name}");
        assert!(close(arena.world_pose(id).unwrap(), world), "{name}");
    }
}

#[test]
fn collider_from_geometry_depends_on_geometry() {
    let mut arena = InstanceArena::new();
    let block = object(&mut arena, "Block", None, Pose::IDENTITY);
    assert_eq!(
        arena.add_builtin(block, BuiltinComponent::Collider(Collider::default())),
        Err(BuiltinError::Requires {
            kind: ComponentKind::Collider,
            needs: ComponentKind::Geometry
        })
    );
    arena
        .add_builtin(block, BuiltinComponent::Geometry(Geometry::default()))
        .unwrap();
    arena
        .add_builtin(block, BuiltinComponent::Collider(Collider::default()))
        .unwrap();
    assert_eq!(
        arena.remove_builtin(block, ComponentKind::Geometry),
        Err(BuiltinError::Required {
            kind: ComponentKind::Geometry,
            by: ComponentKind::Collider
        })
    );
    arena
        .remove_builtin(block, ComponentKind::Collider)
        .unwrap();
    arena
        .add_builtin(
            block,
            BuiltinComponent::Collider(Collider::primitive(ColliderShape::Box, Vec3::ONE)),
        )
        .unwrap();
    arena
        .remove_builtin(block, ComponentKind::Geometry)
        .unwrap();
}

#[test]
fn object_replacement_rewrites_before_removal() {
    let mut arena = InstanceArena::new();
    let block = ObjectComponent::block(Pose::IDENTITY, Vec3::splat(2.0), [1.0; 4]);
    assert!(block.geometry.is_some() && block.collider.is_some());
    let id = arena.allocate(
        ClassId::Object,
        "Wall",
        InstanceComponent::Object(block.clone()),
    );
    let mut next = block;
    next.geometry = None;
    next.renderable = None;
    next.collider = Some(Collider::primitive(ColliderShape::Box, Vec3::splat(2.0)));
    arena.replace_object(id, next).unwrap();
    let now = arena.object(id).unwrap();
    assert!(now.geometry.is_none() && now.renderable.is_none());
    assert!(matches!(
        now.collider.as_ref().unwrap().source,
        ColliderSource::Primitive { .. }
    ));
}
