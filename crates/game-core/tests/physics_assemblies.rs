use asterune_game_core::WorldRef;
use asterune_game_core::instance::{
    ClassId, ExplosionComponent, InstanceComponent, JointComponent, JointKind, PartLinkComponent,
    PartLinkKind,
};

use asterune_game_core::{NetworkOwner, NetworkOwnershipRule, PartContactState, ScriptHost, World};
use glam::{Quat, Vec3};

fn part(world: &mut World, position: Vec3, size: Vec3, anchored: bool) -> u64 {
    let spec = asterune_game_core::world_api::Object::block()
        .size(size)
        .at(position);
    world.spawn(if anchored { spec.anchored() } else { spec })
}
fn attach(world: &mut World, class: ClassId, parent: u64) -> u64 {
    let id = world.create_instance(class).unwrap();
    world.set_instance_parent(id, Some(parent));
    id
}
fn weld(world: &mut World, object0: u64, object1: u64, parent: u64) -> u64 {
    let id = attach(world, ClassId::Weld, parent);
    world.node_mut(id).unwrap().component = InstanceComponent::PartLink(PartLinkComponent {
        kind: PartLinkKind::Weld,
        object0: Some(object0),
        object1: Some(object1),
        enabled: true,
        captured: None,
    });
    id
}

#[test]
fn weld_builds_assembly() {
    let mut world = World::new();
    let anchor = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::splat(2.0), true);
    let child = part(
        &mut world,
        Vec3::new(0.0, 8.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    let world_root = world.world_root_id();
    weld(&mut world, anchor, child, world_root);
    for _ in 0..480 {
        world.step(1.0 / 240.0);
    }
    let assembly = world
        .assemblies()
        .iter()
        .find(|a| a.parts.contains(&anchor))
        .unwrap();
    assert_eq!(assembly.root, anchor);
    assert!(assembly.anchored);
    assert_eq!(assembly.parts, vec![anchor, child]);
    assert!(
        world
            .world_pose(child)
            .unwrap()
            .position
            .abs_diff_eq(Vec3::new(0.0, 8.0, 0.0), 0.08)
    );
}

#[test]
fn explosion_impulse_and_joint_breaks() {
    let mut world = World::new();
    world.gravity = 0.0;
    let anchor = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::splat(2.0), true);
    let loose = part(
        &mut world,
        Vec3::new(3.0, 5.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    let world_root = world.world_root_id();
    let joint = weld(&mut world, anchor, loose, world_root);
    let explosion = attach(&mut world, ClassId::Explosion, world_root);
    world.node_mut(explosion).unwrap().component =
        InstanceComponent::Explosion(ExplosionComponent {
            position: Vec3::new(1.0, 5.0, 0.0),
            blast_radius: 6.0,
            blast_pressure: 50_000.0,
            ..Default::default()
        });
    world.step(1.0 / 60.0);
    world.step(1.0 / 60.0);
    assert!(world.node(joint).is_none());
    assert!(
        world
            .object(loose)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity
            .x
            > 0.0
    );
}

fn blown(blast: ExplosionComponent) -> (f32, f32) {
    let mut world = World::new();
    world.gravity = 0.0;
    let block = part(&mut world, Vec3::X * 3.0, Vec3::splat(2.0), false);
    let root = world.world_root_id();
    let explosion = attach(&mut world, ClassId::Explosion, root);
    world.node_mut(explosion).unwrap().component = InstanceComponent::Explosion(blast);
    world.step(1.0 / 60.0);
    let body = world.object(block).unwrap().body.as_ref().unwrap();
    (
        body.linear_velocity.length(),
        body.angular_velocity.length(),
    )
}

#[test]
fn explosion_spins_by_tumble_up_to_max_spin() {
    let blast = |tumble, max_spin| ExplosionComponent {
        blast_radius: 6.0,
        blast_pressure: 500_000.0,
        tumble,
        max_spin,
        ..Default::default()
    };
    let (speed, spin) = blown(blast(1.5, 1000.0));
    let expected = 1.5 * speed / 3.0_f32.sqrt();
    assert!(speed > 1.0, "{speed}");
    assert!(
        (spin / expected - 1.0).abs() < 0.05,
        "{spin}, not {expected}"
    );

    let (pushed, still) = blown(blast(0.0, 1000.0));
    assert!(
        (pushed - speed).abs() < 1e-3 && still < 1e-3,
        "{pushed} {still}"
    );

    let limit = expected * 0.5;
    let (_, capped) = blown(blast(1.5, limit));
    assert!((capped / limit - 1.0).abs() < 0.05, "{capped}, not {limit}");
}

#[test]
fn touching_parts_excludes_ground() {
    let mut world = World::new();
    let bottom = part(&mut world, Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0), true);
    let top = part(
        &mut world,
        Vec3::new(0.0, 3.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    for _ in 0..120 {
        world.step(1.0 / 240.0);
    }
    assert_eq!(world.touching_objects(bottom), vec![top]);
    assert_eq!(world.touching_objects(top), vec![bottom]);
}

#[test]
fn part_contacts_begin_and_end_once() {
    let mut world = World::new();
    let first = part(&mut world, Vec3::new(0.0, 1.0, 0.0), Vec3::splat(2.0), true);
    let second = part(
        &mut world,
        Vec3::new(0.0, 3.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    for _ in 0..10 {
        world.step(1.0 / 240.0);
    }
    let events = world.drain_part_contact_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].state, PartContactState::Began);
    let contact = events[0].contact;
    assert_eq!(
        (contact.object0, contact.object1),
        (first.min(second), first.max(second))
    );
    assert!(contact.position.is_finite());
    assert!(contact.normal.is_finite());
    let current = world.contact_geometry(first, second).unwrap();
    assert_eq!(
        (current.object0, current.object1),
        (contact.object0, contact.object1)
    );

    world.step(1.0 / 240.0);
    assert!(world.drain_part_contact_events().is_empty());
    {
        let mut at = world.world_pose(second).unwrap();
        at.position = Vec3::new(20.0, 5.0, 0.0);
        world
            .set_object_world_frame(second, "Transform", at)
            .unwrap();
    }
    world.step(1.0 / 240.0);
    let events = world.drain_part_contact_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].state, PartContactState::Ended);
    assert!(world.contact_geometry(first, second).is_none());
}

#[test]
fn network_ownership_is_per_assembly() {
    let mut world = World::new();
    world.set_physics_authority(asterune_game_core::world::PhysicsAuthority::Proximity);
    world.gravity = 0.0;
    world.add_player_standing(42, "owner", Vec3::new(2.0, 5.0, 0.0));
    let first = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::ONE, false);
    let second = part(&mut world, Vec3::new(1.0, 5.0, 0.0), Vec3::ONE, false);
    let world_root = world.world_root_id();
    weld(&mut world, first, second, world_root);
    world.step(1.0 / 60.0);
    assert_eq!(world.body_owner(first).unwrap(), NetworkOwner::Player(42));
    assert_eq!(world.body_owner(second).unwrap(), NetworkOwner::Player(42));

    assert!(world.set_network_owner(second, None));
    world.step(1.0 / 60.0);
    for id in [first, second] {
        let body = world.object(id).unwrap().body.as_deref().unwrap();
        assert_eq!(body.network_owner, NetworkOwner::Server);
        assert_eq!(body.ownership_rule, NetworkOwnershipRule::Manual);
    }
    assert!(world.set_network_ownership_auto(first));
    world.step(1.0 / 60.0);
    assert_eq!(world.body_owner(first).unwrap(), NetworkOwner::Player(42));
}

#[test]
fn moving_stage_tracks_assemblies() {
    let mut world = World::new();
    world.gravity = 0.0;
    let first = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::ONE, false);
    let second = part(&mut world, Vec3::new(1.0, 5.0, 0.0), Vec3::ONE, false);
    world
        .object_mut(first)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .linear_velocity = Vec3::X;
    let world_root = world.world_root_id();
    let joint = attach(&mut world, ClassId::Motor6D, world_root);
    world.node_mut(joint).unwrap().component = InstanceComponent::Joint(JointComponent {
        object0: Some(first),
        object1: Some(second),
        transform_rotation: Quat::from_rotation_z(0.25),
        ..JointComponent::new(JointKind::Motor6D)
    });
    world.step(1.0 / 240.0);
    let root = world.assembly_root(first).unwrap();
    assert!(
        world
            .moving_assembly_stage()
            .moving_dynamic()
            .contains(&root)
    );
    assert!(
        world
            .moving_assembly_stage()
            .moving_animated()
            .contains(&root)
    );
}

#[test]
fn rig_driven_body_is_kinematic() {
    use asterune_game_core::instance::object::{BodyMode, KinematicTarget};
    let mut world = World::new();
    let id = part(
        &mut world,
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    {
        let body = world.object_mut(id).unwrap().body.as_mut().unwrap();
        body.mode = BodyMode::Kinematic;
        body.target = KinematicTarget::Rig;
    }
    for _ in 0..240 {
        world.step(1.0 / 240.0);
    }
    let body = world.object(id).unwrap().body.as_deref().unwrap();
    assert_eq!(
        (body.mode, body.target),
        (BodyMode::Kinematic, KinematicTarget::Rig)
    );
    assert!(
        world
            .world_pose(id)
            .unwrap()
            .position
            .abs_diff_eq(Vec3::new(0.0, 10.0, 0.0), 1e-4)
    );
}

#[test]
fn truss_collides_and_weighs_as_box() {
    let mut world = World::new();
    let truss = world.spawn(asterune_game_core::world_api::Object::truss());
    world.set_instance_parent(truss, Some(world.world_root_id()));
    let block = world.spawn(asterune_game_core::world_api::Object::block());
    world.set_instance_parent(block, Some(world.world_root_id()));
    let size = world.object(truss).unwrap().size();
    world
        .object_mut(block)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .size = size;
    assert_eq!(
        world
            .object(truss)
            .unwrap()
            .geometry
            .as_ref()
            .unwrap()
            .shape(),
        Some(asterune_game_core::instance::object::Shape::Truss)
    );
    let (truss_mass, block_mass) = (
        world.body_of(truss).unwrap().mass,
        world.body_of(block).unwrap().mass,
    );
    assert!((truss_mass - block_mass).abs() < 1e-4);
    let truss_at = world.world_pose(truss).unwrap().position;
    let colliders = world.primitive_colliders();
    let collider = colliders
        .iter()
        .find(|collider| collider.object == Some(truss))
        .unwrap();
    for probe in [
        asterune_game_core::Aabb::from_center_size(truss_at, Vec3::splat(0.05)),
        asterune_game_core::Aabb::from_center_size(truss_at + size * 0.45, Vec3::splat(0.05)),
    ] {
        assert!(
            collider.overlaps_aabb(&probe),
            "a truss is solid at {probe:?}"
        );
    }
    assert!(
        !collider.overlaps_aabb(&asterune_game_core::Aabb::from_center_size(
            truss_at + size * 0.6,
            Vec3::splat(0.05),
        ))
    );
}

#[test]
fn part_stack_settles() {
    let mut world = World::new();
    world.add_floor();
    let mut ids = Vec::new();
    for i in 0..50 {
        let x = (i % 5) as f32 - 2.0;
        let z = ((i / 5) % 5) as f32 - 2.0;
        let layer = (i / 25) as f32;
        ids.push(part(
            &mut world,
            Vec3::new(x * 1.01, 0.5 + layer, z * 1.01),
            Vec3::splat(1.0),
            false,
        ));
    }
    for _ in 0..(30 * 240) {
        world.step(1.0 / 240.0);
    }
    for id in ids {
        let position = world.world_pose(id).unwrap().position;
        let velocity = world
            .object(id)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity;
        assert!(position.is_finite() && velocity.is_finite());
        assert!(position.x.abs() < 4.0 && position.z.abs() < 4.0);
        assert!(position.y > -1.0 && position.y < 60.0);
        assert!(velocity.length() < 0.2);
    }
}

#[test]
fn joint_tracks_static_collider() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Static joint").unwrap();
    host.run(
        r#"
        local ceiling = Object.block({
            Name = "Ceiling",
            Size = Vector3.new(4, 1, 4),
            Position = Vector3.new(0, 20, 0),
            Physics = "Static",
        })
        ceiling.Parent = world
        local ball = Object.ball({
            Name = "Ball",
            Size = Vector3.new(1, 1, 1),
            Position = Vector3.new(0, 18, 0),
        })
        ball.Parent = world
        local onCeiling = Instance.new("Object", ceiling)
        onCeiling.LocalPosition = Vector3.new(0, -2, 0)
        local onBall = Instance.new("Object", ball)
        local socket = Instance.new("BallSocketConstraint")
        socket.Attachment0 = onCeiling
        socket.Attachment1 = onBall
        socket.Parent = ceiling
        "#,
        "build",
    )
    .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::scripting::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let ball_at = |world: &World| {
        let ball = world
            .instances()
            .iter()
            .find(|node| node.name == "Ball")
            .map(|node| node.id)
            .unwrap();
        world.world_pose(ball).unwrap().position
    };
    for _ in 0..120 {
        world.borrow_mut().step(1.0 / 60.0);
    }
    let hanging = ball_at(&world.borrow());
    assert!(
        (hanging - Vec3::new(0.0, 18.0, 0.0)).length() < 0.25,
        "the ball hangs from the ceiling: {hanging}"
    );
    let ceiling = world
        .borrow()
        .instances()
        .iter()
        .find(|node| node.name == "Ceiling")
        .map(|node| node.id)
        .unwrap();
    world
        .borrow_mut()
        .set_object_world_frame(
            ceiling,
            "Position",
            asterune_game_core::instance::object::Pose::new(
                Vec3::new(6.0, 20.0, 0.0),
                Quat::IDENTITY,
            ),
        )
        .unwrap();
    for _ in 0..180 {
        world.borrow_mut().step(1.0 / 60.0);
    }
    let carried = ball_at(&world.borrow());
    assert!(
        (carried - Vec3::new(6.0, 18.0, 0.0)).length() < 0.5,
        "the ball follows the moved ceiling: {carried}"
    );
}
