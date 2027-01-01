use glam::{Quat, Vec3};

use crate::instance::InstanceId;
use crate::instance::object::{BodyMode, BuiltinComponent, Curve, FollowCurve, Pose, RigidBody};
use crate::world::model::World;
use crate::world_api::Object;
use asterune_geometry::{CurveKind, CurvePoint};

const DT: f32 = 1.0 / 60.0;

fn track(world: &mut World, at: Vec3, turned: Quat) -> InstanceId {
    let id = world.spawn(Object::empty().at(at));
    world
        .instances_mut()
        .set_world_frame(id, Pose::new(at, turned));
    let shape = asterune_geometry::Curve::new(
        CurveKind::CatmullRom,
        false,
        vec![
            CurvePoint::at(Vec3::ZERO),
            CurvePoint::at(Vec3::new(10.0, 0.0, 0.0)),
        ],
    );
    world
        .add_builtin(id, BuiltinComponent::Curve(Curve::of(shape)))
        .unwrap();
    id
}

fn rider(world: &mut World, follow: FollowCurve) -> InstanceId {
    let id = world.spawn(Object::empty());
    world
        .add_builtin(id, BuiltinComponent::FollowCurve(follow))
        .unwrap();
    id
}

fn ride(world: &mut World, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        world.step_follow_curves(DT);
    }
}

fn at(world: &World, id: InstanceId) -> Pose {
    world.world_pose(id).unwrap()
}

#[test]
fn rider_speed_uses_curve_frame() {
    let mut world = World::new();
    let turned = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let curve = track(&mut world, Vec3::new(0.0, 5.0, 0.0), turned);
    let cart = rider(
        &mut world,
        FollowCurve {
            curve: Some(curve),
            speed: 2.0,
            end: 0,
            ..FollowCurve::default()
        },
    );
    ride(&mut world, 1.5);
    let pose = at(&world, cart);
    assert!(
        pose.position.distance(Vec3::new(0.0, 5.0, -3.0)) < 1.0e-2,
        "{}",
        pose.position
    );
    let forward = pose.rotation * Vec3::NEG_Z;
    assert!(
        forward.distance(turned * Vec3::X) < 1.0e-3,
        "it faces along the curve: {forward}"
    );
    ride(&mut world, 10.0);
    assert!(
        at(&world, cart)
            .position
            .distance(Vec3::new(0.0, 5.0, -10.0))
            < 1.0e-2,
        "it stops at the end"
    );
}

#[test]
fn rider_loops_or_turns_back_at_end() {
    let mut world = World::new();
    let curve = track(&mut world, Vec3::ZERO, Quat::IDENTITY);
    let looping = rider(
        &mut world,
        FollowCurve {
            curve: Some(curve),
            speed: 4.0,
            end: 1,
            ..FollowCurve::default()
        },
    );
    let bouncing = rider(
        &mut world,
        FollowCurve {
            curve: Some(curve),
            speed: 4.0,
            end: 2,
            ..FollowCurve::default()
        },
    );
    ride(&mut world, 3.0);
    assert!(
        (at(&world, looping).position.x - 2.0).abs() < 1.0e-2,
        "{}",
        at(&world, looping).position
    );
    assert!(
        (at(&world, bouncing).position.x - 8.0).abs() < 1.0e-2,
        "{}",
        at(&world, bouncing).position
    );
    let back = at(&world, bouncing).rotation * Vec3::NEG_Z;
    assert!(
        back.distance(Vec3::NEG_X) < 1.0e-3,
        "it faces the way it goes: {back}"
    );
    let distance = world
        .object(bouncing)
        .unwrap()
        .follow_curve()
        .unwrap()
        .distance;
    assert!(
        (distance - 8.0).abs() < 1.0e-2,
        "its Distance says where it is: {distance}"
    );
}

#[test]
fn stopped_rider_preserves_position_and_offset() {
    let mut world = World::new();
    let curve = track(&mut world, Vec3::ZERO, Quat::IDENTITY);
    let held = rider(
        &mut world,
        FollowCurve {
            curve: Some(curve),
            playing: false,
            distance: 4.0,
            offset: Vec3::new(0.0, 2.0, 0.0),
            ..FollowCurve::default()
        },
    );
    ride(&mut world, 1.0);
    assert!(
        at(&world, held).position.distance(Vec3::new(4.0, 2.0, 0.0)) < 1.0e-2,
        "{}",
        at(&world, held).position
    );
}

#[test]
fn stationary_paused_rider_skips_writes() {
    let mut world = World::new();
    let curve = track(&mut world, Vec3::ZERO, Quat::IDENTITY);
    let held = rider(
        &mut world,
        FollowCurve {
            curve: Some(curve),
            playing: false,
            distance: 4.0,
            ..FollowCurve::default()
        },
    );
    ride(&mut world, 0.1);
    let settled = world.instances().mutation_revision(held);
    ride(&mut world, 1.0);
    assert_eq!(world.instances().mutation_revision(held), settled);
}

#[test]
fn kinematic_platform_rides_with_velocity() {
    let mut world = World::new();
    let curve = track(&mut world, Vec3::ZERO, Quat::IDENTITY);
    let platform = world.spawn(Object::block());
    world.object_mut(platform).unwrap().body = Some(Box::new(RigidBody {
        mode: BodyMode::Kinematic,
        ..RigidBody::default()
    }));
    world
        .add_builtin(
            platform,
            BuiltinComponent::FollowCurve(FollowCurve {
                curve: Some(curve),
                speed: 3.0,
                align: false,
                end: 0,
                ..FollowCurve::default()
            }),
        )
        .unwrap();
    ride(&mut world, 0.5);
    let body = world.object(platform).unwrap().body.as_deref().unwrap();
    assert!(
        body.linear_velocity.distance(Vec3::new(3.0, 0.0, 0.0)) < 0.05,
        "carries riders at 3 m/s: {}",
        body.linear_velocity
    );
}

#[test]
fn curve_mesh_follows_parent_curve() {
    use crate::instance::object::{ComponentKind, CurveMesh, curve_mesh};
    let mut world = World::new();
    let road_line = track(&mut world, Vec3::new(0.0, 5.0, 0.0), Quat::IDENTITY);
    let road = world.spawn(Object::block().at(Vec3::new(50.0, 50.0, 50.0)));
    assert!(world.set_instance_parent(road, Some(road_line)));
    world
        .add_builtin(
            road,
            BuiltinComponent::CurveMesh(CurveMesh {
                width: 4.0,
                height: 0.2,
                ..CurveMesh::default()
            }),
        )
        .unwrap();
    let (made, failed) = curve_mesh::sync(world.instances_mut());
    assert_eq!((made, failed), (vec![road], vec![]));
    let (pose, size) = world.object_box(road).unwrap();
    assert!(
        (size - Vec3::new(10.0, 0.2, 4.0)).abs().max_element() < 1e-3,
        "{size}"
    );
    assert!(
        pose.position.distance(Vec3::new(5.0, 4.9, 0.0)) < 1e-3,
        "on the curve, its top at it: {}",
        pose.position
    );
    assert_eq!(
        curve_mesh::sync(world.instances_mut()).0,
        Vec::<InstanceId>::new(),
        "nothing changed, nothing made"
    );

    world
        .instances_mut()
        .edit_builtin(road_line, ComponentKind::Curve, |object| {
            object
                .curve_mut()
                .unwrap()
                .edit(|curve| curve.points[1].position = Vec3::new(20.0, 0.0, 0.0));
        })
        .unwrap();
    world.step_as(DT, crate::world::SimulationAuthority::Server);
    let (_, size) = world.object_box(road).unwrap();
    assert!(
        (size.x - 20.0).abs() < 1e-3,
        "made again as the curve grew: {size}"
    );

    world
        .instances_mut()
        .edit_builtin(road, ComponentKind::CurveMesh, |object| {
            object.curve_mesh_mut().unwrap().profile = 1
        })
        .unwrap();
    assert_eq!(curve_mesh::sync(world.instances_mut()).0, vec![road]);
    let (_, size) = world.object_box(road).unwrap();
    assert!(
        (size.y - 4.0).abs() < 1e-3 && (size.z - 4.0).abs() < 1e-3,
        "a pipe 4 m round: {size}"
    );
}

#[test]
fn curve_scatter_keeps_copies_along_curve() {
    use crate::instance::object::{ComponentKind, CurveScatter, curve_scatter};
    let mut world = World::new();
    let line = track(&mut world, Vec3::new(0.0, 2.0, 0.0), Quat::IDENTITY);
    let tree = world.spawn(Object::block().at(Vec3::new(0.0, -50.0, 0.0)));
    let row = world.spawn(Object::empty());
    assert!(world.set_instance_parent(row, Some(line)));
    world
        .add_builtin(
            row,
            BuiltinComponent::CurveScatter(CurveScatter {
                template: Some(tree),
                spacing: 2.5,
                ..CurveScatter::default()
            }),
        )
        .unwrap();
    assert_eq!(
        curve_scatter::sync(world.instances_mut()),
        (vec![row], vec![])
    );
    let copies = world.instances().children(row);
    let xs: Vec<f32> = copies
        .iter()
        .map(|copy| at(&world, *copy).position.x)
        .collect();
    assert_eq!(xs.len(), 5, "every 2.5 m over 10 m, both ends");
    for (index, x) in xs.iter().enumerate() {
        assert!((x - index as f32 * 2.5).abs() < 1e-3, "copy {index} at {x}");
    }
    assert!(
        copies
            .iter()
            .all(|copy| (at(&world, *copy).position.y - 2.0).abs() < 1e-3),
        "on the curve"
    );
    assert!(world.object_box(copies[0]).is_some(), "a copy of the block");

    world
        .instances_mut()
        .edit_builtin(row, ComponentKind::CurveScatter, |object| {
            object.curve_scatter_mut().unwrap().spacing = 5.0
        })
        .unwrap();
    world.step_as(DT, crate::world::SimulationAuthority::Server);
    let fewer = world.instances().children(row);
    assert_eq!(
        fewer,
        copies[..3].to_vec(),
        "the first copies stay, the rest go"
    );
    assert!((at(&world, fewer[1]).position.x - 5.0).abs() < 1e-3);
    assert!(
        world.instances().get(copies[4]).is_none(),
        "an extra copy is destroyed"
    );
}

#[test]
fn stretched_scatter_lays_copies_end_to_end_and_follows_template() {
    use crate::instance::object::{ComponentKind, CurveScatter, curve_scatter};
    let mut world = World::new();
    let line = track(&mut world, Vec3::ZERO, Quat::IDENTITY);
    let water = world.spawn(
        Object::block()
            .size(Vec3::new(6.0, 2.0, 1.0))
            .at(Vec3::new(0.0, -50.0, 0.0)),
    );
    let river = world.spawn(Object::empty());
    assert!(world.set_instance_parent(river, Some(line)));
    let scatter = CurveScatter {
        template: Some(water),
        spacing: 4.0,
        stretch: true,
        ..CurveScatter::default()
    };
    world
        .add_builtin(river, BuiltinComponent::CurveScatter(scatter))
        .unwrap();
    curve_scatter::sync(world.instances_mut());
    let copies = world.instances().children(river);
    let boxes: Vec<(Pose, Vec3)> = copies
        .iter()
        .map(|copy| world.object_box(*copy).unwrap())
        .collect();
    assert_eq!(boxes.len(), 3, "4 + 4 + 2 m over 10 m");
    for ((pose, size), (centre, length)) in boxes.iter().zip([(2.0, 4.0), (6.0, 4.0), (9.0, 2.0)]) {
        assert!(
            (pose.position.x - centre).abs() < 1e-3,
            "{} centred at {centre}",
            pose.position
        );
        assert!(
            (size.z - length * 1.04).abs() < 1e-3 && (size.x - 6.0).abs() < 1e-3,
            "{size}: {length} m along, as wide as the template"
        );
        let along = pose.rotation * Vec3::Z;
        assert!(
            along.x.abs() > 0.999,
            "its length lies along the curve: {along}"
        );
    }

    let template_color = |world: &World, id| world.instances().object(id).unwrap().color();
    world
        .instances_mut()
        .edit_builtin(water, ComponentKind::Renderable, |object| {
            object.renderable.as_mut().unwrap().color = [0.0, 0.3, 1.0, 1.0]
        })
        .unwrap();
    curve_scatter::sync(world.instances_mut());
    let again = world.instances().children(river);
    assert_eq!(again.len(), 3);
    assert!(
        again
            .iter()
            .all(|copy| template_color(&world, *copy) == [0.0, 0.3, 1.0, 1.0]),
        "copied again from the edited template"
    );
}

#[test]
fn disabling_stretch_restores_template_size() {
    use crate::instance::object::{ComponentKind, CurveScatter, curve_scatter};
    let mut world = World::new();
    let line = track(&mut world, Vec3::ZERO, Quat::IDENTITY);
    let board = world.spawn(
        Object::block()
            .size(Vec3::new(0.5, 1.0, 1.0))
            .at(Vec3::new(0.0, -50.0, 0.0)),
    );
    let fence = world.spawn(Object::empty());
    assert!(world.set_instance_parent(fence, Some(line)));
    let scatter = CurveScatter {
        template: Some(board),
        spacing: 3.0,
        stretch: true,
        ..CurveScatter::default()
    };
    world
        .add_builtin(fence, BuiltinComponent::CurveScatter(scatter))
        .unwrap();
    curve_scatter::sync(world.instances_mut());
    world
        .instances_mut()
        .edit_builtin(fence, ComponentKind::CurveScatter, |object| {
            object.curve_scatter_mut().unwrap().stretch = false
        })
        .unwrap();
    curve_scatter::sync(world.instances_mut());
    let copies = world.instances().children(fence);
    assert_eq!(copies.len(), 4, "one every 3 m over 10 m");
    for copy in copies {
        let object = world.instances().object(copy).unwrap();
        assert_eq!(
            object.size(),
            Vec3::new(0.5, 1.0, 1.0),
            "the board's own size"
        );
        assert_eq!(
            object.collider_size(),
            Some(Vec3::new(0.5, 1.0, 1.0)),
            "and its collider's"
        );
    }
}
