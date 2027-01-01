use glam::Vec3;

use crate::instance::object::{ColliderShape, ComponentKind, Pose};
use crate::physics::scene::Element;
use crate::world::model::World;
use crate::world_api::Object;

#[test]
fn collider_friction_edits_update_solver() {
    let mut world = World::new();
    let body = world.spawn(Object::block().size(Vec3::splat(2.0)));
    let before = world.physics_scene().revision();
    world
        .instances_mut()
        .edit_builtin(body, ComponentKind::Collider, |object| {
            let collider = object.collider.as_mut().unwrap();
            let mut physical = collider.physical_properties();
            physical.friction = 0.05;
            collider.custom_physical_properties = Some(physical);
        })
        .unwrap();
    let scene = world.physics_scene();
    assert_eq!(scene.collider(body).unwrap().physical.friction, 0.05);
    assert!(
        scene
            .changed_since(before)
            .unwrap()
            .any(|element| element == Element::Body(body)),
        "the solver is told"
    );
}

#[test]
fn moving_cylinder_or_capsule_keeps_configuration() {
    for shape in [ColliderShape::Cylinder, ColliderShape::Capsule] {
        let mut world = World::new();
        let body = world.spawn(Object::block().collider(shape, Vec3::new(1.0, 3.0, 1.0)));
        let held = world.physics_scene().collider(body).unwrap().clone();
        world
            .instances_mut()
            .set_world_frame(body, Pose::at(Vec3::new(4.0, 2.0, 0.0)));
        let moved = world.physics_scene().collider(body).unwrap().clone();
        assert_eq!(moved.world.position, Vec3::new(4.0, 2.0, 0.0));
        assert!(std::sync::Arc::ptr_eq(
            &moved.shape.exact.as_ref().unwrap().0,
            &held.shape.exact.as_ref().unwrap().0
        ));
        assert_eq!(moved.config, held.config, "{shape:?}");
        assert_eq!(moved.shape, held.shape, "{shape:?}");

        world.instances_mut().get_mut(body);
        let scene = world.physics_scene();
        let rebuilt = scene.collider(body).unwrap();
        assert!(!std::sync::Arc::ptr_eq(
            &rebuilt.shape.exact.as_ref().unwrap().0,
            &held.shape.exact.as_ref().unwrap().0
        ));
        assert_eq!(rebuilt.config, held.config, "{shape:?}");
        assert_eq!(rebuilt.shape, held.shape, "{shape:?}");
    }
}

fn grouped_body(world: &mut World) -> [u64; 3] {
    let body = world.spawn(Object::block());
    let group = world.spawn_under(Object::empty().at(Vec3::Y), body);
    let arm = world.spawn_under(Object::collider(Vec3::ONE).at(Vec3::Y * 3.0), group);
    [body, group, arm]
}

#[test]
fn nested_group_motion_updates_body_collider() {
    let mut world = World::new();
    let [body, group, arm] = grouped_body(&mut world);
    let before = {
        let scene = world.physics_scene();
        assert_eq!(scene.collider(arm).unwrap().body, Some(body));
        assert_eq!(scene.collider(arm).unwrap().local.position, Vec3::Y * 3.0);
        scene.revision()
    };
    world
        .instances_mut()
        .set_local_frame(group, Pose::at(Vec3::new(5.0, 1.0, 0.0)));
    let scene = world.physics_scene();
    let held = scene.collider(arm).unwrap();
    assert_eq!(held.world.position, Vec3::new(5.0, 3.0, 0.0));
    assert_eq!(held.local.position, Vec3::new(5.0, 3.0, 0.0));
    assert!(
        scene
            .changed_since(before)
            .unwrap()
            .any(|element| element == Element::Body(body)),
        "the solver is told"
    );
}

#[test]
fn child_colliders_inherit_climbable_flag() {
    let mut world = World::new();
    let [body, _, arm] = grouped_body(&mut world);
    assert!(!world.physics_scene().collider(arm).unwrap().climbable);
    let climbable = crate::world_api::BuiltinComponent::Climbable(Default::default());
    world.add_builtin(body, climbable).unwrap();
    assert!(world.physics_scene().collider(arm).unwrap().climbable);
}

#[test]
fn velocity_only_write_reaches_physics_scene() {
    let mut world = World::new();
    let body = world.spawn(Object::block());
    let frame = world.instances().object(body).unwrap().frame;
    assert_eq!(
        world.physics_scene().body(body).unwrap().linear_velocity,
        Vec3::ZERO
    );
    world
        .instances_mut()
        .set_body_motion(body, frame, Vec3::new(3.0, 0.0, 0.0), Vec3::ZERO);
    assert_eq!(
        world.physics_scene().body(body).unwrap().linear_velocity.x,
        3.0
    );
    world
        .instances_mut()
        .set_body_motion(body, frame, Vec3::ZERO, Vec3::ZERO);
    assert_eq!(
        world.physics_scene().body(body).unwrap().linear_velocity,
        Vec3::ZERO
    );
}

#[test]
fn reparented_follower_preserves_world_position() {
    use crate::instance::object::{BodyMode, KinematicTarget};
    let mut world = World::new();
    world.gravity = 0.0;
    let first = world.spawn(Object::block().anchored().at(Vec3::new(10.0, 0.0, 0.0)));
    let second = world.spawn(Object::block().anchored().at(Vec3::new(40.0, 0.0, 0.0)));
    let rider = world.spawn(Object::block().at(Vec3::new(13.0, 0.0, 0.0)));
    world.set_instance_parent(rider, Some(first));
    world
        .instances_mut()
        .edit_builtin(rider, ComponentKind::RigidBody, |object| {
            let body = object.body.as_deref_mut().unwrap();
            body.mode = BodyMode::Kinematic;
            body.target = KinematicTarget::Parent;
        })
        .unwrap();
    world.step(1.0 / 60.0);
    world.set_instance_parent(rider, Some(second));
    world.step(1.0 / 60.0);
    let at = world.instances().world_pose(rider).unwrap().position;
    assert!(
        at.distance(Vec3::new(13.0, 0.0, 0.0)) < 1e-3,
        "jumped to {at}"
    );
}

#[test]
fn adopted_scene_matches_fresh_load() {
    use crate::datamodel::RuntimeContext;
    let colliders = |world: &World| {
        let scene = world.physics_scene();
        let mut all: Vec<_> = scene.colliders().cloned().collect();
        all.sort_by_key(|desc| desc.id);
        all
    };
    let mut world = World::new();
    let group = world.spawn(Object::empty().at(Vec3::new(5.0, 0.0, 0.0)));
    let inner = world.spawn_under(
        Object::block().anchored().at(Vec3::new(6.0, 0.0, 0.0)),
        group,
    );
    let gone = world.spawn(Object::block().anchored().at(Vec3::new(-5.0, 0.0, 0.0)));
    let moved = world.spawn(Object::block().at(Vec3::new(0.0, 3.0, 0.0)));
    let held = colliders(&world);
    assert_eq!(held.len(), 3);

    let fresh = |world: &World| {
        World::from_instance_arena(RuntimeContext::Studio, world.instances().share()).unwrap()
    };
    let mut next = fresh(&world);
    next.instances_mut()
        .set_world_frame(group, Pose::at(Vec3::new(5.0, 9.0, 0.0)));
    next.instances_mut()
        .set_world_frame(moved, Pose::at(Vec3::new(1.0, 3.0, 0.0)));
    next.instances_mut().destroy(gone).unwrap();
    let added = next.spawn(Object::block().anchored().at(Vec3::new(0.0, -4.0, 0.0)));
    next.adopt_physics_scene(&mut world);
    let adopted = colliders(&next);
    assert_eq!(adopted, colliders(&fresh(&next)));
    let at = |id| {
        adopted
            .iter()
            .find(|desc| desc.id == id)
            .map(|desc| desc.primitive().position)
    };
    assert_eq!(
        at(inner),
        Some(Vec3::new(6.0, 9.0, 0.0)),
        "the group's member followed it"
    );
    assert_eq!(at(gone), None);
    assert!(at(added).is_some());

    let mut last = fresh(&next);
    let root = last.world_root_id();
    last.instances_mut().set_parent(inner, Some(root)).unwrap();
    last.instances_mut()
        .set_world_frame(group, Pose::at(Vec3::ZERO));
    last.adopt_physics_scene(&mut next);
    assert_eq!(colliders(&last), colliders(&fresh(&last)));
    assert!(last.instances().shares_nodes_with(next.instances()));

    let mut other = World::new();
    let far = other.spawn(Object::block().anchored().at(Vec3::new(40.0, 0.0, 0.0)));
    let mut other = fresh(&other);
    assert!(!other.instances().shares_nodes_with(last.instances()));
    other.adopt_physics_scene(&mut last);
    let carried = colliders(&other);
    assert_eq!(carried, colliders(&fresh(&other)));
    assert_eq!(
        carried.iter().map(|desc| desc.id).collect::<Vec<_>>(),
        vec![far]
    );
}

#[test]
fn collider_queries_resolve_per_instance() {
    let mut world = World::new();
    let spot = |i: usize| Vec3::new((i % 40) as f32 * 3.0, 0.0, (i / 40) as f32 * 3.0);
    let blocks: Vec<_> = (0..600)
        .map(|i| world.spawn(Object::block().anchored().at(spot(i))))
        .collect();
    let body = world.spawn(Object::empty().at(Vec3::new(0.0, 50.0, 0.0)));
    let member = world.spawn_under(Object::block().at(Vec3::new(2.0, 50.0, 0.0)), body);
    let scene = world.physics_scene();
    assert_eq!(scene.colliders().count(), 601);
    for (i, id) in blocks.iter().enumerate() {
        let desc = scene.collider(*id).unwrap();
        assert_eq!(desc.primitive().position, spot(i), "block {i}");
        assert_eq!(desc.body, None);
    }
    assert_eq!(
        scene.collider(member).unwrap().primitive().position,
        Vec3::new(2.0, 50.0, 0.0)
    );
}

fn adopted_and_fresh(
    build: impl Fn(&mut World) -> Vec<crate::instance::InstanceId>,
    on_held: impl Fn(&mut World, &[crate::instance::InstanceId]),
    on_next: impl Fn(&mut World, &[crate::instance::InstanceId]),
) -> (
    Vec<crate::physics::scene::ColliderDesc>,
    Vec<crate::physics::scene::ColliderDesc>,
) {
    use crate::datamodel::RuntimeContext;
    let colliders = |world: &World| {
        let mut all: Vec<_> = world.physics_scene().colliders().cloned().collect();
        all.sort_by_key(|desc| desc.id);
        all
    };
    let fresh = |world: &World| {
        World::from_instance_arena(RuntimeContext::Studio, world.instances().share()).unwrap()
    };
    let mut base = World::new();
    let ids = build(&mut base);
    let mut held = fresh(&base);
    drop(held.physics_scene());
    let mut next = fresh(&base);
    on_held(&mut held, &ids);
    drop(held.physics_scene());
    on_next(&mut next, &ids);
    assert_eq!(
        held.instances().topology_revision(),
        next.instances().topology_revision()
    );
    next.adopt_physics_scene(&mut held);
    (colliders(&next), colliders(&fresh(&next)))
}

#[test]
fn cross_branch_body_creation_rebinds_child_collider() {
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    let body = |world: &mut World, id| {
        world
            .instances_mut()
            .add_builtin(id, BuiltinComponent::default_of(ComponentKind::RigidBody))
            .unwrap();
    };
    let (adopted, fresh) = adopted_and_fresh(
        |world| {
            let group = world.spawn(Object::empty().at(Vec3::new(5.0, 0.0, 0.0)));
            let inner = world.spawn_under(
                Object::block().anchored().at(Vec3::new(6.0, 0.0, 0.0)),
                group,
            );
            let other = world.spawn(Object::empty().at(Vec3::new(-5.0, 0.0, 0.0)));
            vec![group, inner, other]
        },
        |world, ids| body(world, ids[2]),
        |world, ids| body(world, ids[0]),
    );
    assert_eq!(adopted, fresh);
}

#[test]
fn cross_branch_reparent_attaches_collider_to_rig() {
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    let (adopted, fresh) = adopted_and_fresh(
        |world| {
            let rig = world.spawn(Object::empty().at(Vec3::ZERO));
            world
                .instances_mut()
                .add_builtin(rig, BuiltinComponent::default_of(ComponentKind::Animator))
                .unwrap();
            let group = world.spawn(Object::empty().at(Vec3::new(5.0, 0.0, 0.0)));
            let inner = world.spawn_under(
                Object::block().anchored().at(Vec3::new(6.0, 0.0, 0.0)),
                group,
            );
            let a = world.spawn(Object::empty().at(Vec3::new(-5.0, 0.0, 0.0)));
            let b = world.spawn(Object::empty().at(Vec3::new(-9.0, 0.0, 0.0)));
            vec![rig, group, inner, a, b]
        },
        |world, ids| {
            world
                .instances_mut()
                .set_parent(ids[3], Some(ids[4]))
                .unwrap()
        },
        |world, ids| {
            world
                .instances_mut()
                .set_parent(ids[1], Some(ids[0]))
                .unwrap()
        },
    );
    assert_eq!(adopted, fresh);
}

#[test]
fn follower_walk_skips_animation_data() {
    use crate::instance::{
        ClassId, InstanceComponent, KeyframeComponent, KeyframeSequenceComponent, PoseComponent,
    };
    let mut world = World::new();
    let body = world.spawn(Object::block());
    let limb = world.spawn_under(
        Object::block().anchored().at(Vec3::new(0.0, 2.0, 0.0)),
        body,
    );
    let arena = world.instances_mut();
    let clip = arena.allocate(
        ClassId::KeyframeSequence,
        "Clip",
        InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
    );
    arena.set_parent(clip, Some(body)).unwrap();
    for index in 0..500 {
        let key = arena.allocate(
            ClassId::Keyframe,
            format!("Keyframe{index}"),
            InstanceComponent::Keyframe(KeyframeComponent { time: index as f32 }),
        );
        arena.set_parent(key, Some(clip)).unwrap();
        let pose = arena.allocate(
            ClassId::Pose,
            "Torso",
            InstanceComponent::Pose(PoseComponent::default()),
        );
        arena.set_parent(pose, Some(key)).unwrap();
    }
    drop(world.physics_scene());
    world
        .instances_mut()
        .set_world_frame(body, Pose::at(Vec3::new(5.0, 0.0, 0.0)));
    let scene = world.physics_scene();
    assert_eq!(scene.last_follower_walk(), 2);
    let followed = scene.collider(limb).unwrap().world.position;
    assert!(
        followed.distance(Vec3::new(5.0, 2.0, 0.0)) < 1e-4,
        "limb at {followed}"
    );
}

#[test]
fn follower_walk_enters_nested_writes_once() {
    let mut world = World::new();
    let body = world.spawn(Object::block());
    let mut chain = vec![body];
    for level in 1..=4 {
        let limb = Object::block()
            .anchored()
            .at(Vec3::new(0.0, level as f32, 0.0));
        let parent = chain[level - 1];
        chain.push(world.spawn_under(limb, parent));
    }
    drop(world.physics_scene());
    for (level, id) in chain.iter().enumerate() {
        world
            .instances_mut()
            .set_world_frame(*id, Pose::at(Vec3::new(5.0, level as f32, 0.0)));
    }
    let scene = world.physics_scene();
    assert!(
        scene.last_follower_walk() <= 4,
        "{} nodes looked at below a chain of 4",
        scene.last_follower_walk()
    );
    for (level, id) in chain.iter().enumerate().skip(1) {
        let at = scene.collider(*id).unwrap().world.position;
        assert!(at.distance(Vec3::new(5.0, level as f32, 0.0)) < 1e-4);
    }
}

#[test]
fn unbodied_movement_warns_once() {
    use crate::instance::object::BuiltinComponent;
    let mut world = World::new();
    let id = world.spawn(Object::block().anchored().named("Statue"));
    world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::Movement(Box::default()))
        .unwrap();
    let ((), warnings) = crate::test_warnings::capture(|| {
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
    });
    let about: Vec<_> = warnings
        .iter()
        .filter(|w| w.contains("Statue") && w.contains("RigidBody"))
        .collect();
    assert_eq!(about.len(), 1, "{warnings:?}");
}

#[test]
fn late_body_skips_movement_warning() {
    use crate::instance::object::BuiltinComponent;
    let mut world = World::new();
    let id = world.spawn(Object::block().anchored().named("Walker"));
    world
        .instances_mut()
        .add_builtin(id, BuiltinComponent::Movement(Box::default()))
        .unwrap();
    let ((), warnings) = crate::test_warnings::capture(|| {
        for _ in 0..3 {
            world.step(1.0 / 60.0);
        }
        world
            .instances_mut()
            .add_builtin(id, BuiltinComponent::RigidBody(Box::default()))
            .unwrap();
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
    });
    assert!(
        !warnings.iter().any(|w| w.contains("Walker")),
        "{warnings:?}"
    );
}
