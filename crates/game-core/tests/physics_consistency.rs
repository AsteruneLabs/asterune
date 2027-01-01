use asterune_game_core::instance::geometry::combine;
use asterune_game_core::instance::object::Shape;
use asterune_game_core::instance::{
    BooleanOp, ClassId, ConstraintBody, GeometryComponent, InstanceComponent, PartLinkComponent,
    PartLinkKind,
};
use asterune_game_core::world::{QueryShape, WorldQueryFilter};
use asterune_game_core::{NetworkOwner, PartContactState, World};
use glam::{Quat, Vec3};

fn part(world: &mut World, position: Vec3, size: Vec3, anchored: bool) -> u64 {
    shaped(world, Shape::Block, position, size, anchored)
}

fn shaped(world: &mut World, shape: Shape, position: Vec3, size: Vec3, anchored: bool) -> u64 {
    let mut spec = asterune_game_core::world_api::Object::block()
        .shape(shape)
        .size(size)
        .at(position);
    if anchored {
        spec = spec.anchored();
    }
    world.spawn(spec)
}

fn archway(world: &mut World, position: Vec3, anchored: bool) -> u64 {
    use asterune_game_core::instance::object::{Geometry, GeometrySource, Pose};
    let wall = Geometry::primitive(Shape::Block, Vec3::new(2.8, 2.8, 0.56));
    let hole = Geometry::primitive(Shape::Block, Vec3::new(1.12, 1.68, 1.12));
    let combined = combine(
        (&wall, Pose::new(position, Quat::IDENTITY)),
        &[(&hole, Pose::new(position - Vec3::Y * 0.56, Quat::IDENTITY))],
        BooleanOp::Difference,
        None,
    )
    .unwrap();
    let id = part(world, position + combined.offset, combined.size, anchored);
    world
        .object_mut(id)
        .unwrap()
        .geometry
        .as_mut()
        .unwrap()
        .source = GeometrySource::Mesh(Box::new(GeometryComponent::from_mesh(combined.mesh)));
    id
}

fn attachment(world: &mut World, parent: u64, position: Vec3) -> u64 {
    let id = world.create_instance(ClassId::Object).unwrap();
    world.set_instance_parent(id, Some(parent));
    world.instances_mut().set_local_frame(
        id,
        asterune_game_core::instance::object::Pose::new(position, Quat::IDENTITY),
    );
    id
}

fn weld_constraint(world: &mut World, object0: u64, object1: u64) -> u64 {
    let id = world.create_instance(ClassId::Weld).unwrap();
    world.set_instance_parent(id, Some(object0));
    world.node_mut(id).unwrap().component = InstanceComponent::PartLink(PartLinkComponent {
        kind: PartLinkKind::Weld,
        object0: Some(object0),
        object1: Some(object1),
        enabled: true,
        captured: None,
    });
    id
}

fn constraint(world: &mut World, class: ClassId, parent: u64, a0: u64, a1: u64) -> u64 {
    let id = world.create_instance(class).unwrap();
    world.set_instance_parent(id, Some(parent));
    if let InstanceComponent::Constraint(constraint) = &mut world.node_mut(id).unwrap().component {
        constraint.base.attachment0 = Some(a0);
        constraint.base.attachment1 = Some(a1);
    }
    id
}

fn edit_constraint(world: &mut World, id: u64, edit: impl FnOnce(&mut ConstraintBody)) {
    if let InstanceComponent::Constraint(constraint) = &mut world.node_mut(id).unwrap().component {
        edit(&mut constraint.body);
    }
}

fn step(world: &mut World, seconds: f32) {
    for _ in 0..(seconds * 240.0) as usize {
        world.step(1.0 / 240.0);
    }
}

#[test]
fn ray_through_archway_matches_body() {
    let mut world = World::new();
    world.add_floor();
    let arch = archway(&mut world, Vec3::new(0.0, 2.8, 0.0), true);
    world.step(1.0 / 240.0);
    let filter = WorldQueryFilter::default();
    let through = world.raycast(
        Vec3::new(0.0, 2.24, 2.8),
        Vec3::new(0.0, 0.0, -5.6),
        &filter,
    );
    assert!(
        through.is_none(),
        "a ray through the arch's opening hit {through:?}"
    );
    let pillar = world.raycast(
        Vec3::new(1.12, 2.24, 2.8),
        Vec3::new(0.0, 0.0, -5.6),
        &filter,
    );
    assert_eq!(pillar.map(|hit| hit.instance), Some(arch));

    let ball = shaped(
        &mut world,
        Shape::Ball,
        Vec3::new(0.0, 2.24, 0.0),
        Vec3::splat(0.28),
        false,
    );
    step(&mut world, 1.0);
    assert!(
        world.world_pose(ball).unwrap().position.y < 0.84,
        "the ball sat on the box the mesh was cut from"
    );

    let probe = part(
        &mut world,
        Vec3::new(0.0, 2.38, 0.0),
        Vec3::splat(0.28),
        true,
    );
    let inside = world.parts_in_part(probe, &WorldQueryFilter::ignoring([ball]));
    assert!(
        !inside.contains(&arch),
        "a probe in the opening overlapped the arch"
    );
    let probe_in_pillar = part(
        &mut world,
        Vec3::new(1.12, 2.38, 0.0),
        Vec3::splat(0.28),
        true,
    );
    let inside = world.parts_in_part(probe_in_pillar, &WorldQueryFilter::ignoring([ball, probe]));
    assert!(inside.contains(&arch));
}

#[test]
fn shapecast_uses_part_shape() {
    let mut world = World::new();
    let wedge = shaped(
        &mut world,
        Shape::Wedge,
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(2.0, 4.0, 8.0),
        true,
    );
    let post = part(
        &mut world,
        Vec3::new(0.0, 16.0, -3.5),
        Vec3::new(1.0, 4.0, 0.5),
        true,
    );
    let filter = WorldQueryFilter::ignoring([wedge]);
    let wedge_pose = world.world_pose(wedge).unwrap();
    let wedge_size = world.object(wedge).unwrap().size();
    let boxed = world.shapecast(
        QueryShape::Box(wedge_size),
        wedge_pose.position,
        wedge_pose.rotation,
        Vec3::new(0.0, 10.0, 0.0),
        &filter,
    );
    let swept = world.shapecast(
        asterune_game_core::world::query_shape_for_part(
            &world.physics_scene().collider(wedge).unwrap().clone(),
        ),
        wedge_pose.position,
        wedge_pose.rotation,
        Vec3::new(0.0, 10.0, 0.0),
        &filter,
    );
    assert_eq!(
        boxed.map(|hit| hit.instance),
        Some(post),
        "the box does meet the post"
    );
    let boxed = boxed.unwrap();
    assert!(
        (boxed.distance - 2.0).abs() < 0.05,
        "box at {}",
        boxed.distance
    );
    assert!(
        (boxed.position.y - 14.0).abs() < 0.05 && boxed.position.z < -3.0,
        "{boxed:?}"
    );
    assert!(boxed.normal.dot(-Vec3::Y) > 0.99, "{boxed:?}");
    let swept = swept.expect("the wedge reaches the post too");
    assert!(
        swept.distance > boxed.distance + 3.0,
        "the wedge swept as its box: {swept:?} vs box at {}",
        boxed.distance
    );
}

#[test]
fn weld_constraint_forms_one_assembly() {
    let mut world = World::new();
    world.set_physics_authority(asterune_game_core::world::PhysicsAuthority::Proximity);
    world.gravity = 0.0;
    world.add_player_standing(7, "owner", Vec3::new(2.0, 5.0, 0.0));
    let first = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::ONE, false);
    let second = part(&mut world, Vec3::new(1.0, 5.0, 0.0), Vec3::ONE, false);
    weld_constraint(&mut world, first, second);
    world.step(1.0 / 60.0);
    let root = world.assembly_root(first).unwrap();
    assert_eq!(world.assembly_root(second).unwrap(), root);
    let assembly = world.assemblies().iter().find(|a| a.root == root).unwrap();
    assert_eq!(assembly.parts, vec![first.min(second), first.max(second)]);
    assert_eq!(world.body_owner(first).unwrap(), NetworkOwner::Player(7));
    assert_eq!(world.body_owner(second).unwrap(), NetworkOwner::Player(7));
}

#[test]
fn massless_welded_child_excluded_from_root() {
    let mut world = World::new();
    let heavy = part(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    let light = part(
        &mut world,
        Vec3::new(2.0, 5.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    world
        .object_mut(light)
        .unwrap()
        .collider
        .as_mut()
        .unwrap()
        .massless = true;
    weld_constraint(&mut world, heavy, light);
    world.step(1.0 / 60.0);
    assert_eq!(world.assembly_root(light).unwrap(), heavy);
    assert_eq!(world.assembly_root(heavy).unwrap(), heavy);
}

#[test]
fn hinged_door_on_anchored_frame_is_server_owned() {
    let mut world = World::new();
    world.gravity = 0.0;
    world.add_player_standing(7, "owner", Vec3::new(2.0, 5.0, 0.0));
    let frame = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::ONE, true);
    let door = part(&mut world, Vec3::new(1.0, 5.0, 0.0), Vec3::ONE, false);
    let a0 = attachment(&mut world, frame, Vec3::ZERO);
    let a1 = attachment(&mut world, door, Vec3::new(-1.0, 0.0, 0.0));
    constraint(&mut world, ClassId::HingeConstraint, frame, a0, a1);
    world.step(1.0 / 60.0);
    assert_ne!(
        world.assembly_root(door).unwrap(),
        world.assembly_root(frame).unwrap()
    );
    let door_root = world.assembly_root(door).unwrap();
    let door_assembly = world
        .assemblies()
        .iter()
        .find(|a| a.root == door_root)
        .unwrap();
    assert!(!door_assembly.anchored);
    assert!(door_assembly.grounded);
    assert_eq!(world.body_owner(door).unwrap(), NetworkOwner::Server);
}

#[test]
fn substep_contact_reports_began_and_ended() {
    let mut world = World::new();
    world.gravity = 0.0;
    let sheet = part(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(10.0, 10.0, 0.2),
        true,
    );
    world
        .object_mut(sheet)
        .unwrap()
        .collider
        .as_mut()
        .unwrap()
        .sensor = !(false);
    let bullet = part(
        &mut world,
        Vec3::new(0.0, 5.0, 1.5),
        Vec3::splat(0.4),
        false,
    );
    world
        .object_mut(bullet)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .linear_velocity = Vec3::new(0.0, 0.0, -100.0);
    world.step(1.0 / 240.0);
    world.drain_part_contact_events();
    world.step(1.0 / 60.0);
    let events = world.drain_part_contact_events();
    let states: Vec<_> = events
        .iter()
        .filter(|event| {
            (event.contact.object0, event.contact.object1) == (sheet.min(bullet), sheet.max(bullet))
        })
        .map(|event| event.state)
        .collect();
    assert_eq!(
        states,
        vec![PartContactState::Began, PartContactState::Ended],
        "events: {events:?}"
    );
    assert!(world.world_pose(bullet).unwrap().position.z < -0.4);
}

#[test]
fn resting_contact_begins_and_ends_once() {
    let mut world = World::new();
    let floor = part(
        &mut world,
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(10.0, 2.0, 10.0),
        true,
    );
    let block = part(
        &mut world,
        Vec3::new(0.0, 3.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    step(&mut world, 1.0);
    let events = world.drain_part_contact_events();
    let ours: Vec<_> = events
        .iter()
        .filter(|event| {
            event.contact.object0 == floor.min(block) && event.contact.object1 == floor.max(block)
        })
        .map(|event| event.state)
        .collect();
    assert_eq!(ours, vec![PartContactState::Began]);
    {
        let mut at = world.world_pose(block).unwrap();
        at.position = Vec3::new(30.0, 30.0, 0.0);
        world
            .set_object_world_frame(block, "Transform", at)
            .unwrap();
    }
    world.step(1.0 / 60.0);
    let ended = world
        .drain_part_contact_events()
        .into_iter()
        .filter(|event| event.state == PartContactState::Ended)
        .count();
    assert_eq!(ended, 1);
}

#[test]
fn rope_winch_retracts_at_speed() {
    let mut world = World::new();
    world.gravity = 0.0;
    let anchor = part(&mut world, Vec3::new(0.0, 20.0, 0.0), Vec3::ONE, true);
    let load = part(&mut world, Vec3::new(0.0, 12.0, 0.0), Vec3::ONE, false);
    let a0 = attachment(&mut world, anchor, Vec3::ZERO);
    let a1 = attachment(&mut world, load, Vec3::ZERO);
    let rope = constraint(&mut world, ClassId::RopeConstraint, anchor, a0, a1);
    edit_constraint(&mut world, rope, |body| {
        if let ConstraintBody::Rope {
            length,
            winch_enabled,
            winch_target,
            winch_speed,
            winch_force,
            ..
        } = body
        {
            *length = 8.0;
            *winch_enabled = true;
            *winch_target = 2.0;
            *winch_speed = 2.0;
            *winch_force = 1.0e6;
        }
    });
    step(&mut world, 1.0);
    let after_one_second = world.world_pose(load).unwrap().position.y;
    assert!(
        (after_one_second - 14.0).abs() < 1.5,
        "at 2 m/s the load should be near y=14 after a second, was {after_one_second}"
    );
    step(&mut world, 4.0);
    let settled = world.world_pose(load).unwrap().position.y;
    assert!(
        (settled - 18.0).abs() < 1.0,
        "the winch should stop at its target, load at {settled}"
    );
}

#[test]
fn overloaded_winch_stalls() {
    let mut world = World::new();
    let anchor = part(&mut world, Vec3::new(0.0, 20.0, 0.0), Vec3::ONE, true);
    let load = part(
        &mut world,
        Vec3::new(0.0, 12.0, 0.0),
        Vec3::splat(4.0),
        false,
    );
    let a0 = attachment(&mut world, anchor, Vec3::ZERO);
    let a1 = attachment(&mut world, load, Vec3::ZERO);
    let rope = constraint(&mut world, ClassId::RopeConstraint, anchor, a0, a1);
    edit_constraint(&mut world, rope, |body| {
        if let ConstraintBody::Rope {
            length,
            winch_enabled,
            winch_target,
            winch_speed,
            winch_force,
            ..
        } = body
        {
            *length = 8.0;
            *winch_enabled = true;
            *winch_target = 2.0;
            *winch_speed = 4.0;
            *winch_force = 1.0;
        }
    });
    step(&mut world, 2.0);
    let y = world.world_pose(load).unwrap().position.y;
    assert!(y < 13.0, "a one-unit winch hauled a heavy load up to {y}");
}

#[test]
fn reaction_force_applies_to_both_attachments() {
    let mut world = World::new();
    world.gravity = 0.0;
    let left = part(&mut world, Vec3::new(-5.0, 10.0, 0.0), Vec3::ONE, false);
    let right = part(&mut world, Vec3::new(5.0, 10.0, 0.0), Vec3::ONE, false);
    let a0 = attachment(&mut world, left, Vec3::ZERO);
    let a1 = attachment(&mut world, right, Vec3::ZERO);
    let align = constraint(&mut world, ClassId::AlignPosition, left, a0, a1);
    edit_constraint(&mut world, align, |body| {
        if let ConstraintBody::AlignPosition {
            reaction_force_enabled,
            max_force,
            responsiveness,
            ..
        } = body
        {
            *reaction_force_enabled = true;
            *max_force = 1.0e5;
            *responsiveness = 20.0;
        }
    });
    step(&mut world, 0.5);
    let (l, r) = (
        world.world_pose(left).unwrap().position.x,
        world.world_pose(right).unwrap().position.x,
    );
    assert!(
        l > -4.5,
        "the aligned part should move toward the goal, x = {l}"
    );
    assert!(
        r < 4.5,
        "the reaction should move the goal's part too, x = {r}"
    );
}

#[test]
fn align_orientation_modes_are_distinct() {
    let mut world = World::new();
    world.gravity = 0.0;
    let target = part(&mut world, Vec3::new(0.0, 10.0, 10.0), Vec3::ONE, true);
    let a_target = attachment(&mut world, target, Vec3::ZERO);
    let mut spin = |align_type: asterune_game_core::instance::OrientationAlignType| {
        let body = part(
            &mut world,
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(4.0, 1.0, 1.0),
            false,
        );
        let a0 = attachment(&mut world, body, Vec3::ZERO);
        let align = constraint(&mut world, ClassId::AlignOrientation, body, a0, a_target);
        edit_constraint(&mut world, align, |b| {
            if let ConstraintBody::AlignOrientation {
                align_type: t,
                max_torque,
                responsiveness,
                ..
            } = b
            {
                *t = align_type;
                *max_torque = 1.0e6;
                *responsiveness = 30.0;
            }
        });
        step(&mut world, 2.0);
        let rotation = world.world_pose(body).unwrap().rotation;
        world.instances_mut().destroy(body).unwrap();
        rotation * Vec3::X
    };
    use asterune_game_core::instance::OrientationAlignType::*;
    let parallel = spin(PrimaryAxisParallel);
    let perpendicular = spin(PrimaryAxisPerpendicular);
    let look_at = spin(PrimaryAxisLookAt);
    assert!(parallel.dot(Vec3::X) > 0.98, "parallel: {parallel}");
    assert!(
        perpendicular.dot(Vec3::X).abs() < 0.1,
        "perpendicular: {perpendicular}"
    );
    assert!(
        look_at.dot(Vec3::Z) > 0.98,
        "look-at should point +Z at the target: {look_at}"
    );
}

#[test]
fn angular_velocity_uses_inertia() {
    let mut world = World::new();
    world.gravity = 0.0;
    let mut spin_of = |size: Vec3| {
        let body = part(&mut world, Vec3::new(0.0, 10.0, 0.0), size, false);
        let a0 = attachment(&mut world, body, Vec3::ZERO);
        let constraint_id = world.create_instance(ClassId::AngularVelocity).unwrap();
        world.set_instance_parent(constraint_id, Some(body));
        if let InstanceComponent::Constraint(constraint) =
            &mut world.node_mut(constraint_id).unwrap().component
        {
            constraint.base.attachment0 = Some(a0);
            if let ConstraintBody::AngularVelocity {
                vector, max_torque, ..
            } = &mut constraint.body
            {
                *vector = Vec3::new(0.0, 10.0, 0.0);
                *max_torque = 20.0;
            }
        }
        step(&mut world, 0.25);
        let spin = world
            .object(body)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .angular_velocity
            .y;
        world.instances_mut().destroy(body).unwrap();
        spin
    };
    let cube = spin_of(Vec3::new(2.0, 2.0, 2.0));
    let rod = spin_of(Vec3::new(8.0, 1.0, 1.0));
    assert!(
        cube > rod * 2.0,
        "cube {cube} rad/s vs rod {rod} rad/s under the same torque cap"
    );
}

#[test]
fn motor_acceleration_limit_is_force() {
    let mut world = World::new();
    world.gravity = 0.0;
    let mut spin_after = |max_acceleration: f32| {
        let base = part(
            &mut world,
            Vec3::new(0.0, 60.0, 0.0),
            Vec3::splat(2.0),
            true,
        );
        let arm = part(
            &mut world,
            Vec3::new(0.0, 60.0, 0.0),
            Vec3::new(8.0, 1.0, 1.0),
            false,
        );
        let a0 = attachment(&mut world, base, Vec3::ZERO);
        let a1 = attachment(&mut world, arm, Vec3::ZERO);
        let hinge = constraint(&mut world, ClassId::HingeConstraint, base, a0, a1);
        edit_constraint(&mut world, hinge, |body| {
            if let ConstraintBody::Hinge { actuator, .. } = body {
                actuator.actuator_type = asterune_game_core::instance::ActuatorType::Motor;
                actuator.velocity = 6.0;
                actuator.max_force = 1.0e6;
                actuator.max_acceleration = max_acceleration;
            }
        });
        step(&mut world, 2.0);
        let spin = world
            .object(arm)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .angular_velocity
            .length();
        world.instances_mut().destroy(base).unwrap();
        world.instances_mut().destroy(arm).unwrap();
        spin
    };
    let unlimited = spin_after(f32::INFINITY);
    let limited = spin_after(2.0);
    assert!(
        unlimited > 5.0,
        "an unlimited motor reaches its velocity: {unlimited}"
    );
    assert!(
        (3.0..4.6).contains(&limited),
        "2 rad/s² for 2 s should give ~4 rad/s, got {limited}"
    );
}

#[test]
fn rigid_align_position_respects_walls() {
    let mut world = World::new();
    world.gravity = 0.0;
    let wall = part(
        &mut world,
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(1.0, 10.0, 10.0),
        true,
    );
    let mover = part(
        &mut world,
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    let a0 = attachment(&mut world, mover, Vec3::ZERO);
    let align = world.create_instance(ClassId::AlignPosition).unwrap();
    world.set_instance_parent(align, Some(mover));
    if let InstanceComponent::Constraint(constraint) = &mut world.node_mut(align).unwrap().component
    {
        constraint.base.attachment0 = Some(a0);
        if let ConstraintBody::AlignPosition {
            mode,
            position,
            rigidity_enabled,
            ..
        } = &mut constraint.body
        {
            *mode = asterune_game_core::instance::AlignMode::OneAttachment;
            *position = Vec3::new(30.0, 10.0, 0.0);
            *rigidity_enabled = true;
        }
    }
    step(&mut world, 1.0);
    let x = world.world_pose(mover).unwrap().position.x;
    assert!(
        x < 10.0,
        "a rigid goal behind a wall teleported the part through it to x = {x}"
    );
    assert!(
        x > 5.0,
        "the part should press against the wall, not sit still at x = {x}"
    );
    let _ = wall;
}

#[test]
fn unregistered_collision_group_is_default() {
    let mut world = World::new();
    let floor = part(
        &mut world,
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(20.0, 2.0, 20.0),
        true,
    );
    let cube = part(
        &mut world,
        Vec3::new(0.0, 6.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    world
        .collision_groups_mut()
        .create_group("Ghosts".to_owned())
        .unwrap();
    world
        .collision_groups_mut()
        .set_collidable("Ghosts".to_owned(), "Default".to_owned(), false)
        .unwrap();
    assert!(world.set_collision_group(cube, "Ghots"));
    step(&mut world, 1.0);
    assert!(
        world.world_pose(cube).unwrap().position.y > 2.5,
        "the cube fell through the floor"
    );
    let ghosts = WorldQueryFilter {
        collision_group: "Ghosts".to_owned(),
        ..WorldQueryFilter::default()
    };
    let hit = world.raycast(
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, -20.0, 0.0),
        &ghosts,
    );
    assert_eq!(
        hit, None,
        "a Ghosts query saw a part that is Default to the solver"
    );
    let hit = world.raycast(
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, -20.0, 0.0),
        &WorldQueryFilter::default(),
    );
    assert_eq!(hit.map(|hit| hit.instance), Some(cube));
    let _ = floor;
}

#[test]
fn collision_group_limit_is_32() {
    let mut world = World::new();
    for index in 1..32 {
        world
            .collision_groups_mut()
            .create_group(format!("Group{index}"))
            .unwrap();
    }
    assert_eq!(world.collision_groups().group_names().len(), 32);
    assert!(
        world
            .collision_groups_mut()
            .create_group("OneTooMany".to_owned())
            .is_err()
    );
    assert!(
        world
            .collision_groups_mut()
            .create_group("Group3".to_owned())
            .is_ok()
    );
    assert!(
        world
            .collision_groups_mut()
            .set_collidable("Group1".to_owned(), "Nope".to_owned(), false)
            .is_err()
    );
}

#[test]
fn destroyed_constraint_applies_no_final_frame() {
    let mut world = World::new();
    world.gravity = 0.0;
    let left = part(&mut world, Vec3::new(-5.0, 10.0, 0.0), Vec3::ONE, false);
    let right = part(&mut world, Vec3::new(5.0, 10.0, 0.0), Vec3::ONE, false);
    let holder = part(&mut world, Vec3::new(0.0, 30.0, 0.0), Vec3::ONE, true);
    let a0 = attachment(&mut world, left, Vec3::ZERO);
    let a1 = attachment(&mut world, right, Vec3::ZERO);
    let align = constraint(&mut world, ClassId::AlignPosition, holder, a0, a1);
    edit_constraint(&mut world, align, |body| {
        if let ConstraintBody::AlignPosition {
            max_force,
            responsiveness,
            ..
        } = body
        {
            *max_force = 1.0e6;
            *responsiveness = 50.0;
        }
    });
    world.instances_mut().destroy(holder).unwrap();
    world.step(1.0 / 60.0);
    assert!(world.node(align).is_none());
    let v = world
        .object(left)
        .unwrap()
        .body
        .as_ref()
        .unwrap()
        .linear_velocity;
    assert_eq!(
        v,
        Vec3::ZERO,
        "the dead constraint pulled for one frame: {v}"
    );
}

#[test]
fn are_parts_touching_others_uses_shapes() {
    let mut world = World::new();
    let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
    let a = part(
        &mut world,
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(8.0, 1.0, 0.2),
        true,
    );
    let b = part(
        &mut world,
        Vec3::new(1.5, 10.0, 1.5),
        Vec3::new(8.0, 1.0, 0.2),
        true,
    );
    {
        let mut at = world.world_pose(a).unwrap();
        at.rotation = turn;
        world.set_object_world_frame(a, "Transform", at).unwrap();
    }
    {
        let mut at = world.world_pose(b).unwrap();
        at.rotation = turn;
        world.set_object_world_frame(b, "Transform", at).unwrap();
    }
    world.step(1.0 / 240.0);
    let (bounds_a, bounds_b) = (
        world.drawable(a).unwrap().bounds(),
        world.drawable(b).unwrap().bounds(),
    );
    assert!(
        bounds_a.overlaps(&bounds_b),
        "the fixture needs crossing bounds"
    );
    assert!(!world.are_touching_others(&[a], 0.5));
    assert!(world.are_touching_others(&[a], 3.0));
    let ball = shaped(
        &mut world,
        Shape::Ball,
        Vec3::new(50.0, 10.0, 0.0),
        Vec3::splat(4.0),
        true,
    );
    let corner = part(
        &mut world,
        Vec3::new(51.9, 11.9, 0.0),
        Vec3::splat(0.5),
        true,
    );
    world.step(1.0 / 240.0);
    assert!(
        world
            .drawable(ball)
            .unwrap()
            .bounds()
            .overlaps(&world.drawable(corner).unwrap().bounds())
    );
    assert!(!world.are_touching_others(&[ball], 0.0));
    assert!(world.are_touching_others(&[ball], 2.0));
}

#[test]
fn break_joints_breaks_welds_not_hinges() {
    let mut world = World::new();
    let a = part(&mut world, Vec3::new(0.0, 10.0, 0.0), Vec3::ONE, true);
    let b = part(&mut world, Vec3::new(2.0, 10.0, 0.0), Vec3::ONE, false);
    let c = part(&mut world, Vec3::new(4.0, 10.0, 0.0), Vec3::ONE, false);
    let d = part(&mut world, Vec3::new(6.0, 10.0, 0.0), Vec3::ONE, false);
    let weld = weld_constraint(&mut world, a, b);
    let other = weld_constraint(&mut world, b, c);
    let a3 = attachment(&mut world, c, Vec3::ZERO);
    let a4 = attachment(&mut world, d, Vec3::ZERO);
    let hinge = constraint(&mut world, ClassId::HingeConstraint, c, a3, a4);
    world.step(1.0 / 60.0);
    assert_eq!(world.break_joints(b), 2);
    assert!(world.node(weld).is_none());
    assert!(world.node(other).is_none());
    assert!(world.node(hinge).is_some(), "a hinge is not a rigid joint");
}

#[test]
fn round_water_excludes_box_corners() {
    let mut world = World::new();
    let pool = shaped(
        &mut world,
        Shape::Ball,
        Vec3::new(0.0, 2.8, 0.0),
        Vec3::splat(5.6),
        true,
    );
    {
        let object = world.object_mut(pool).unwrap();
        object.renderable.as_mut().unwrap().material = asterune_game_core::enums::MATERIAL_WATER;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = asterune_game_core::enums::MATERIAL_WATER;
        }
    }
    let corner = part(
        &mut world,
        Vec3::new(2.38, 5.04, 2.38),
        Vec3::splat(0.28),
        false,
    );
    let middle = part(
        &mut world,
        Vec3::new(0.0, 5.04, 0.0),
        Vec3::splat(0.28),
        false,
    );
    let (corner_start, middle_start) = (
        world.world_pose(corner).unwrap().position.y,
        world.world_pose(middle).unwrap().position.y,
    );
    step(&mut world, 0.4);
    let corner_drop = corner_start - world.world_pose(corner).unwrap().position.y;
    let middle_drop = middle_start - world.world_pose(middle).unwrap().position.y;
    assert!(
        corner_drop > 0.7,
        "the corner cork fell only {corner_drop}: buoyed by water that is not there"
    );
    assert!(middle_drop < 0.25, "the middle cork sank {middle_drop}");
}

#[test]
fn mesh_part_buoyancy_uses_mesh_volume() {
    let mut world = World::new();
    let pool = part(
        &mut world,
        Vec3::new(0.0, 1.4, 0.0),
        Vec3::new(16.8, 2.8, 16.8),
        true,
    );
    {
        let object = world.object_mut(pool).unwrap();
        object.renderable.as_mut().unwrap().material = asterune_game_core::enums::MATERIAL_WATER;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = asterune_game_core::enums::MATERIAL_WATER;
        }
    }
    let solid = part(
        &mut world,
        Vec3::new(-5.6, 2.52, 0.0),
        Vec3::new(2.8, 2.8, 0.56),
        false,
    );
    let arch = archway(&mut world, Vec3::new(5.6, 2.52, 0.0), false);
    step(&mut world, 4.0);
    let solid_y = world.world_pose(solid).unwrap().position.y;
    let arch_y = world.world_pose(arch).unwrap().position.y;
    assert!(
        solid_y > 0.84 && solid_y < 3.36,
        "the solid block should float, y = {solid_y}"
    );
    assert!(
        (arch_y - solid_y).abs() < 0.05,
        "the arch floats like the solid: {arch_y} vs {solid_y}"
    );
}

#[test]
fn spinning_rod_no_tunneling() {
    let mut world = World::new();
    world.gravity = 0.0;
    let wall = part(
        &mut world,
        Vec3::new(0.0, 10.0, 6.0),
        Vec3::new(20.0, 20.0, 0.2),
        true,
    );
    let rod = part(
        &mut world,
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(10.0, 0.4, 0.4),
        false,
    );
    world
        .object_mut(rod)
        .unwrap()
        .body
        .as_mut()
        .unwrap()
        .angular_velocity = Vec3::new(0.0, 150.0, 0.0);
    step(&mut world, 0.25);
    let rod_part = world.world_pose(rod).unwrap();
    let tip = rod_part.position + rod_part.rotation * Vec3::new(5.0, 0.0, 0.0);
    let other_tip = rod_part.position - rod_part.rotation * Vec3::new(5.0, 0.0, 0.0);
    assert!(
        tip.z < 6.2 && other_tip.z < 6.2 && rod_part.position.z < 6.0,
        "the rod's tips are past the wall: {tip} / {other_tip}"
    );
    let _ = wall;
}

#[test]
fn fast_thin_bodies_stop_at_thin_walls() {
    for (size, speed) in [
        (Vec3::new(2.0, 2.0, 0.1), 20.0),
        (Vec3::new(2.0, 2.0, 0.1), 60.0),
        (Vec3::new(2.0, 2.0, 0.1), 110.0),
        (Vec3::new(0.3, 0.3, 0.3), 90.0),
        (Vec3::new(0.3, 0.3, 0.3), 400.0),
    ] {
        let mut world = World::new();
        world.gravity = 0.0;
        part(
            &mut world,
            Vec3::new(0.0, 10.0, 8.0),
            Vec3::new(20.0, 20.0, 0.2),
            true,
        );
        let body = part(&mut world, Vec3::new(0.0, 10.0, 0.0), size, false);
        world
            .object_mut(body)
            .unwrap()
            .body
            .as_mut()
            .unwrap()
            .linear_velocity = Vec3::new(0.0, 0.0, speed);
        step(&mut world, 0.5);
        let z = world.world_pose(body).unwrap().position.z;
        assert!(
            z < 8.0,
            "a {size} body at {speed} m/s went through the wall (z = {z})"
        );
    }
}

#[test]
fn prismatic_position_and_hinge_angle_are_signed() {
    let mut world = World::new();
    world.gravity = 0.0;
    let base = part(&mut world, Vec3::new(0.0, 10.0, 0.0), Vec3::ONE, true);
    let a0 = attachment(&mut world, base, Vec3::ZERO);
    let mut position_of = |offset: Vec3| {
        let slider = part(
            &mut world,
            Vec3::new(0.0, 10.0, 0.0) + offset,
            Vec3::ONE,
            false,
        );
        let a1 = attachment(&mut world, slider, Vec3::ZERO);
        let prismatic = constraint(&mut world, ClassId::PrismaticConstraint, base, a0, a1);
        world.step(1.0 / 240.0);
        let reading = world.constraint_reading(prismatic).unwrap();
        world.instances_mut().destroy(slider).unwrap();
        reading.position
    };
    assert!((position_of(Vec3::new(3.0, 0.0, 0.0)) - 3.0).abs() < 0.1);
    assert!((position_of(Vec3::new(-3.0, 0.0, 0.0)) + 3.0).abs() < 0.1);

    let mut angle_of = |turn: f32, axis: Vec3| {
        let arm = part(&mut world, Vec3::new(0.0, 10.0, 0.0), Vec3::ONE, false);
        {
            let mut at = world.world_pose(arm).unwrap();
            at.rotation = Quat::from_axis_angle(axis, turn);
            world.set_object_world_frame(arm, "Transform", at).unwrap();
        }
        let a1 = attachment(&mut world, arm, Vec3::ZERO);
        let hinge = constraint(&mut world, ClassId::HingeConstraint, base, a0, a1);
        world.step(1.0 / 240.0);
        let reading = world.constraint_reading(hinge).unwrap();
        world.instances_mut().destroy(arm).unwrap();
        reading.angle
    };
    assert!((angle_of(0.5, Vec3::X) - 0.5).abs() < 0.05);
    assert!((angle_of(-0.5, Vec3::X) + 0.5).abs() < 0.05);
    assert!(angle_of(0.5, Vec3::Y).abs() < 0.05);
}

#[test]
fn buoyancy_and_vector_force_combine() {
    let mut world = World::new();
    let pool = part(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(60.0, 10.0, 60.0),
        true,
    );
    {
        let object = world.object_mut(pool).unwrap();
        object.renderable.as_mut().unwrap().material = asterune_game_core::enums::MATERIAL_WATER;
        if let Some(collider) = object.collider.as_mut() {
            collider.material = asterune_game_core::enums::MATERIAL_WATER;
        }
    }
    let block = part(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    world
        .object_mut(block)
        .unwrap()
        .collider
        .as_mut()
        .unwrap()
        .custom_physical_properties = Some(asterune_game_core::PhysicalProperties::custom(
        2.0, 0.3, 0.5, 1.0, 1.0,
    ));
    let a0 = attachment(&mut world, block, Vec3::ZERO);
    let force = world.create_instance(ClassId::VectorForce).unwrap();
    world.set_instance_parent(force, Some(block));
    if let InstanceComponent::Constraint(constraint) = &mut world.node_mut(force).unwrap().component
    {
        constraint.base.attachment0 = Some(a0);
        if let ConstraintBody::VectorForce {
            force, relative_to, ..
        } = &mut constraint.body
        {
            *force = Vec3::new(0.0, 2800.0, 0.0);
            *relative_to = asterune_game_core::instance::ConstraintFrame::World;
        }
    }
    step(&mut world, 1.0);
    let y = world.world_pose(block).unwrap().position.y;
    assert!(
        y > 5.5,
        "with every force adding the block should rise, y = {y}"
    );
}

#[test]
fn weld_between_offset_children_preserves_body_offset() {
    let mut world = World::new();
    world.gravity = 0.0;
    let first = part(&mut world, Vec3::new(0.0, 5.0, 0.0), Vec3::ONE, false);
    let second = part(&mut world, Vec3::new(10.0, 5.0, 0.0), Vec3::ONE, false);
    let end0 = attachment(&mut world, first, Vec3::new(1.0, 0.0, 0.0));
    let end1 = attachment(&mut world, second, Vec3::new(-1.0, 0.0, 0.0));
    weld_constraint(&mut world, end0, end1);
    step(&mut world, 0.5);
    let apart = world
        .instances()
        .world_pose(first)
        .unwrap()
        .position
        .distance(world.instances().world_pose(second).unwrap().position);
    assert!((apart - 10.0).abs() < 0.05, "{apart} m apart");
}

#[test]
fn buoyancy_follows_colliders_not_pivot() {
    let mut world = World::new();
    let pool = part(
        &mut world,
        Vec3::new(0.0, 5.0, 0.0),
        Vec3::new(60.0, 10.0, 60.0),
        true,
    );
    {
        let object = world.object_mut(pool).unwrap();
        object.renderable.as_mut().unwrap().material = asterune_game_core::enums::MATERIAL_WATER;
        object.collider.as_mut().unwrap().material = asterune_game_core::enums::MATERIAL_WATER;
    }
    let body = part(&mut world, Vec3::new(0.0, 14.0, 0.0), Vec3::ONE, false);
    {
        let object = world.object_mut(body).unwrap();
        object.collider = None;
        object.geometry = None;
        object.renderable = None;
    }
    let float = part(
        &mut world,
        Vec3::new(0.0, 4.0, 0.0),
        Vec3::splat(2.0),
        false,
    );
    {
        let object = world.object_mut(float).unwrap();
        object.body = None;
        object.collider.as_mut().unwrap().custom_physical_properties = Some(
            asterune_game_core::PhysicalProperties::custom(0.2, 0.3, 0.5, 1.0, 1.0),
        );
    }
    world.set_instance_parent(float, Some(body));
    let start = world.world_pose(body).unwrap().position.y;
    step(&mut world, 0.5);
    let end = world.world_pose(body).unwrap().position.y;
    assert!(
        end > start,
        "the submerged block lifts its body: {start} -> {end}"
    );
}

#[test]
fn player_pushes_toggle_ball_motion() {
    let distance = |pushes| {
        let mut world = World::new();
        world.add_floor();
        world.set_serving(true);
        let mut settings = world.simulation_settings();
        settings.player_pushes = pushes;
        world.set_simulation_settings(settings).unwrap();
        let pawn = world
            .add_player_with_body(7, "Alice", -Vec3::Z * 1.6)
            .unwrap();
        let ball = world.spawn(asterune_game_core::world_api::Object::ball(0.8).at(Vec3::Y * 0.4));
        for tick in 1..=60 {
            let mut input = world.sample_tick_input(pawn, tick).unwrap();
            input.direction = [0, 0, 127];
            assert!(world.step_predicted(pawn, &input, 1.0 / 60.0));
            world.step_server(1.0 / 60.0);
        }
        world.object_position(ball).unwrap().z
    };
    let pushed = distance(true);
    assert!(pushed > 0.2, "ball moved {pushed} m");
    assert!(distance(false).abs() < 0.01);
}

#[test]
fn server_players_hold_contact_under_sustained_input() {
    let mut world = World::new();
    world.add_floor();
    world.set_serving(true);
    let alice = world.add_player_with_body(1, "Alice", -Vec3::Z).unwrap();
    let bob = world.add_player_with_body(2, "Bob", Vec3::Z).unwrap();
    for tick in 1..=120 {
        for (pawn, direction) in [(alice, 127), (bob, -127)] {
            let mut input = world.sample_tick_input(pawn, tick).unwrap();
            input.direction = [0, 0, direction];
            assert!(world.step_predicted(pawn, &input, 1.0 / 60.0));
        }
        world.step_server(1.0 / 60.0);
        let gap = world.object_position(bob).unwrap().z - world.object_position(alice).unwrap().z;
        assert!(gap > 0.275, "players crossed at tick {tick} with gap {gap}");
        if tick >= 40 {
            assert!(gap < 0.30, "lost contact at tick {tick} with gap {gap}");
        }
    }
}

#[test]
fn kinematic_contact_uses_frame_velocity() {
    use asterune_game_core::instance::object::Pose;
    use asterune_game_core::world_api::Object;

    let mut world = World::new();
    world.gravity = 0.0;
    let start = Vec3::Y * 2.0;
    let pusher = world.spawn(Object::block().cube(1.0).kinematic().at(start));
    let ball = world.spawn(Object::ball(1.0).at(start + Vec3::X));
    world.step_server(1.0 / 60.0);
    world
        .pivot_object(pusher, Pose::at(start + Vec3::X * 0.05))
        .unwrap();
    world.step_server(1.0 / 60.0);
    let speed = world.body_state(ball).unwrap().linear.x;
    assert!((2.8..=6.1).contains(&speed), "ball speed {speed}");
}

fn settle(world: &mut World, bodies: usize) {
    for _ in 0..240 * 20 {
        if world.sleeping_body_count() == bodies {
            return step(world, 0.1);
        }
        world.step(1.0 / 240.0);
    }
    panic!("{} of {bodies} asleep", world.sleeping_body_count());
}

fn moved_by(world: &mut World, block: u64, change: impl FnOnce(&mut World)) -> f32 {
    settle(world, 1);
    let height = |world: &World| world.world_pose(block).unwrap().position.y;
    let before = height(world);
    change(world);
    world.step(1.0e-5);
    step(world, 0.5);
    height(world) - before
}

fn block_on_floor() -> (World, u64, u64) {
    let mut world = World::new();
    let groups = world.collision_groups_mut();
    groups.create_group("Floor".into()).unwrap();
    let floor = part(&mut world, Vec3::ZERO, Vec3::new(8.0, 1.0, 8.0), true);
    assert!(world.set_collision_group(floor, "Floor"));
    let block = part(&mut world, Vec3::Y * 1.01, Vec3::ONE, false);
    (world, floor, block)
}

#[test]
fn floor_removal_wakes_resting_block() {
    let (mut world, floor, block) = block_on_floor();
    let moved = moved_by(&mut world, block, |world| {
        world.instances_mut().destroy(floor).unwrap();
    });
    assert!(moved < -0.5, "moved {moved}");

    let (mut world, _, block) = block_on_floor();
    let moved = moved_by(&mut world, block, |world| {
        let groups = world.collision_groups_mut();
        groups
            .set_collidable("Floor".into(), "Default".into(), false)
            .unwrap();
    });
    assert!(moved < -0.5, "moved {moved} through another group");
}

#[test]
fn resting_block_falls_when_ground_is_dug_out() {
    use asterune_game_core::instance::terrain::TerrainMaterial;
    use asterune_game_core::instance::terrain::shapes::Shape as Dug;
    use asterune_game_core::terrain::{edit::fill, landscape};
    let mut world = World::new();
    let half = glam::IVec2::splat(40);
    let field = &mut world.terrain_mut().unwrap().field;
    landscape::flat(field, -half, half, 6.0, TerrainMaterial::GRASS);
    let block = part(&mut world, Vec3::new(2.5, 6.51, 2.5), Vec3::ONE, false);
    let moved = moved_by(&mut world, block, |world| {
        let hole = Dug::Ball {
            center: Vec3::new(2.5, 6.0, 2.5),
            radius: 4.0,
        };
        fill(&mut world.terrain_mut().unwrap().field, &hole, None);
    });
    assert!(moved < -0.5, "moved {moved}");
}

#[test]
fn resting_block_answers_impulses_and_forces() {
    let (mut world, _, block) = block_on_floor();
    let mass = world.physics_scene().collider(block).unwrap().mass();
    let moved = moved_by(&mut world, block, |world| {
        assert!(world.queue_part_impulse(block, Vec3::Y * mass * 6.0, None, Vec3::ZERO));
    });
    assert!(moved > 0.5, "moved {moved} by an impulse");

    let (mut world, _, block) = block_on_floor();
    let end = attachment(&mut world, block, Vec3::ZERO);
    let moved = moved_by(&mut world, block, |world| {
        let lift = world.create_instance(ClassId::VectorForce).unwrap();
        world.set_instance_parent(lift, Some(block));
        let node = world.node_mut(lift).unwrap();
        if let InstanceComponent::Constraint(constraint) = &mut node.component {
            constraint.base.attachment0 = Some(end);
            if let ConstraintBody::VectorForce { force, .. } = &mut constraint.body {
                *force = Vec3::Y * mass * 20.0;
            }
        }
    });
    assert!(moved > 0.5, "moved {moved} by a force");
}

#[test]
fn hanging_block_falls_when_rope_is_cut() {
    let mut world = World::new();
    let anchor = part(&mut world, Vec3::Y * 20.0, Vec3::ONE, true);
    let block = part(&mut world, Vec3::Y * 16.0, Vec3::ONE, false);
    let a0 = attachment(&mut world, anchor, Vec3::ZERO);
    let a1 = attachment(&mut world, block, Vec3::ZERO);
    let rope = constraint(&mut world, ClassId::RopeConstraint, anchor, a0, a1);
    edit_constraint(&mut world, rope, |body| {
        if let ConstraintBody::Rope { length, .. } = body {
            *length = 4.0;
        }
    });
    let moved = moved_by(&mut world, block, |world| {
        world.instances_mut().destroy(rope).unwrap();
    });
    assert!(moved < -0.5, "moved {moved}");
}
