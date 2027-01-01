use glam::{Quat, Vec3};

use crate::instance::object::{
    BuiltinComponent, CameraRig, Composer, Dolly, FirstPerson, Follow, LookAt, Orbit, PanTilt,
    ThirdPerson,
};
use crate::instance::{InstanceComponent, InstanceId};
use crate::world::model::World;
use crate::world_api::Object;

const DT: f32 = 1.0 / 60.0;

fn world() -> World {
    World::new()
}

fn rig(world: &mut World, at: Vec3, priority: i32) -> InstanceId {
    let id = world.spawn(Object::empty().at(at));
    world
        .add_builtin(
            id,
            BuiltinComponent::CameraRig(CameraRig {
                priority,
                ..Default::default()
            }),
        )
        .unwrap();
    id
}

fn add(world: &mut World, id: InstanceId, component: BuiltinComponent) {
    world.add_builtin(id, component).unwrap();
}

fn camera(world: &World) -> (Vec3, Quat, f32) {
    let id = world.current_camera().unwrap();
    match &world.node(id).unwrap().component {
        InstanceComponent::Camera(camera) => {
            (camera.position, camera.rotation, camera.field_of_view)
        }
        _ => unreachable!(),
    }
}

fn forward(world: &World) -> Vec3 {
    camera(world).1 * -Vec3::Z
}

fn frames(world: &mut World, count: usize) {
    for _ in 0..count {
        world.step_camera_brain(DT, None);
    }
}

fn edit_rig(world: &mut World, id: InstanceId, edit: impl FnOnce(&mut CameraRig)) {
    world
        .instances_mut()
        .edit_builtin(
            id,
            crate::instance::object::ComponentKind::CameraRig,
            |object| edit(object.camera_rig_mut().unwrap()),
        )
        .unwrap();
}

#[test]
fn rig_without_behaviors_uses_local_frame() {
    let mut world = world();
    frames(&mut world, 1);
    assert_eq!(
        world.live_camera_rig(),
        None,
        "no rig: the camera is left alone"
    );
    let shot = rig(&mut world, Vec3::new(1.0, 2.0, 3.0), 10);
    edit_rig(&mut world, shot, |rig| rig.field_of_view = 50.0);
    frames(&mut world, 1);
    assert_eq!(world.live_camera_rig(), Some(shot));
    let (position, _, fov) = camera(&world);
    assert!(
        position.distance(Vec3::new(1.0, 2.0, 3.0)) < 1e-4,
        "{position}"
    );
    assert_eq!(fov, 50.0);
}

#[test]
fn rig_priority_selects_highest_then_latest() {
    let mut world = world();
    let low = rig(&mut world, Vec3::X, 5);
    let high = rig(&mut world, Vec3::Y, 20);
    frames(&mut world, 1);
    assert_eq!(world.live_camera_rig(), Some(high));
    let tie = rig(&mut world, Vec3::Z, 20);
    frames(&mut world, 1);
    assert_eq!(
        world.live_camera_rig(),
        Some(tie),
        "enabled later, same priority"
    );
    edit_rig(&mut world, tie, |rig| rig.enabled = false);
    edit_rig(&mut world, high, |rig| rig.enabled = false);
    frames(&mut world, 1);
    assert_eq!(world.live_camera_rig(), Some(low), "the rest fall back");
    edit_rig(&mut world, low, |rig| rig.channels = 2);
    let camera_id = world.current_camera().unwrap();
    if let InstanceComponent::Camera(camera) =
        &mut world.instances_mut().get_mut(camera_id).unwrap().component
    {
        camera.channel_mask = 1;
    }
    frames(&mut world, 1);
    assert_eq!(world.live_camera_rig(), None);
}

#[test]
fn camera_blends_between_rigs() {
    let mut world = world();
    let _start = rig(&mut world, Vec3::ZERO, 10);
    frames(&mut world, 1);
    let next = rig(&mut world, Vec3::new(10.0, 0.0, 0.0), 20);
    edit_rig(&mut world, next, |rig| {
        rig.blend_time = 1.0;
        rig.blend_style = 3;
    });
    frames(&mut world, 30);
    let halfway = camera(&world).0.x;
    assert!(
        (halfway - 5.0).abs() < 0.25,
        "half a second into a one-second blend: {halfway}"
    );
    frames(&mut world, 40);
    assert!(
        (camera(&world).0.x - 10.0).abs() < 1e-3,
        "and there when it ends"
    );
    let cut = rig(&mut world, Vec3::new(-10.0, 0.0, 0.0), 30);
    edit_rig(&mut world, cut, |rig| rig.blend_style = 1);
    frames(&mut world, 1);
    assert!((camera(&world).0.x + 10.0).abs() < 1e-3);
}

#[test]
fn follow_offset_rotates_with_target() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(5.0, 0.0, 0.0)));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Follow(Follow {
            target: Some(target),
            offset: Vec3::new(0.0, 2.0, 6.0),
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(camera(&world).0.distance(Vec3::new(5.0, 2.0, 6.0)) < 1e-4);
    let mut pose = world.world_pose(target).unwrap();
    pose.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    world
        .set_object_world_frame(target, "Transform", pose)
        .unwrap();
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(Vec3::new(11.0, 2.0, 0.0)) < 1e-3,
        "{}",
        camera(&world).0
    );
}

#[test]
fn damping_catches_up_over_time() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::ZERO));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Follow(Follow {
            target: Some(target),
            offset: Vec3::ZERO,
            damping: 0.5,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    let mut pose = world.world_pose(target).unwrap();
    pose.position = Vec3::new(10.0, 0.0, 0.0);
    world
        .set_object_world_frame(target, "Transform", pose)
        .unwrap();
    frames(&mut world, 6);
    let x = camera(&world).0.x;
    assert!(x > 0.5 && x < 9.0, "on its way: {x}");
    frames(&mut world, 300);
    assert!((camera(&world).0.x - 10.0).abs() < 0.01);
}

#[test]
fn orbit_faces_target() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(0.0, 0.0, 0.0)));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Orbit(Orbit {
            target: Some(target),
            distance: 10.0,
            yaw: 0.0,
            pitch: 0.0,
            height: 1.0,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(Vec3::new(0.0, 1.0, 10.0)) < 1e-3,
        "behind it: {}",
        camera(&world).0
    );
    assert!(forward(&world).distance(-Vec3::Z) < 1e-3, "looking at it");
    add(
        &mut world,
        shot,
        BuiltinComponent::PanTilt(PanTilt {
            yaw: 90.0,
            pitch: -30.0,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    let at = camera(&world).0;
    assert!(at.x > 8.0 && at.y > 5.0, "{at}");
    let to_focus = (Vec3::new(0.0, 1.0, 0.0) - at).normalize();
    assert!(forward(&world).dot(to_focus) > 0.999);
}

#[test]
fn first_and_third_person_track_target() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(0.0, 0.0, 0.0)));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::ThirdPerson(ThirdPerson {
            target: Some(target),
            distance: 4.0,
            shoulder_offset: Vec3::new(0.5, 1.5, 0.0),
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(Vec3::new(0.5, 1.5, 4.0)) < 1e-3,
        "behind the right shoulder: {}",
        camera(&world).0
    );
    let eyes = rig(&mut world, Vec3::ZERO, 20);
    add(
        &mut world,
        eyes,
        BuiltinComponent::FirstPerson(FirstPerson {
            target: Some(target),
            height: 1.7,
            ..Default::default()
        }),
    );
    edit_rig(&mut world, eyes, |rig| rig.blend_style = 1);
    frames(&mut world, 1);
    assert!(camera(&world).0.distance(Vec3::new(0.0, 1.7, 0.0)) < 1e-3);
}

#[test]
fn dolly_tracks_target_along_rail() {
    let mut world = world();
    let rail =
        crate::instance::object::Curve::through([0.0, 10.0, 20.0].map(|x| Vec3::new(x, 0.0, 0.0)));
    let path = world.spawn(Object::empty().at(Vec3::new(0.0, 0.0, 5.0)));
    world
        .add_builtin(path, BuiltinComponent::Curve(rail))
        .unwrap();
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Dolly(Dolly {
            path: Some(path),
            position: 0.5,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(Vec3::new(10.0, 0.0, 5.0)) < 1e-2,
        "halfway along, where the Object put it: {}",
        camera(&world).0
    );
    let runner = world.spawn(Object::empty().at(Vec3::new(15.0, 3.0, 2.0)));
    world
        .instances_mut()
        .edit_builtin(
            shot,
            crate::instance::object::ComponentKind::Dolly,
            |object| {
                object.dolly_mut().unwrap().track = Some(runner);
            },
        )
        .unwrap();
    frames(&mut world, 1);
    assert!(
        (camera(&world).0.x - 15.0).abs() < 0.5,
        "nearest the runner: {}",
        camera(&world).0
    );
}

#[test]
fn dolly_follows_loaded_child_point_rail() {
    let mut world = world();
    let turned =
        crate::world_api::Transform::new(Vec3::new(0.0, 0.0, 5.0), Quat::from_rotation_y(0.5));
    let path = world.spawn(Object::empty().transform(turned));
    let points: Vec<InstanceId> = [0.0, 10.0, 20.0]
        .into_iter()
        .map(|x| world.spawn_under(Object::empty().at(Vec3::new(x, 2.0, 0.0)), path))
        .collect();
    let middle = world.world_pose(points[1]).unwrap().position;
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Dolly(Dolly {
            path: Some(path),
            position: 0.5,
            ..Default::default()
        }),
    );
    let arena = world.instances().share();
    let mut world =
        World::from_instance_arena(crate::datamodel::RuntimeContext::Client, arena).unwrap();
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(middle) < 1e-2,
        "halfway along, at {middle}: {}",
        camera(&world).0
    );
    assert_eq!(
        world
            .object(path)
            .unwrap()
            .curve()
            .unwrap()
            .shape()
            .points
            .len(),
        3
    );
}

#[test]
fn look_at_faces_target() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(10.0, 0.0, 0.0)));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::LookAt(LookAt {
            target: Some(target),
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        forward(&world).distance(Vec3::X) < 1e-3,
        "{}",
        forward(&world)
    );
}

#[test]
fn composer_reframes_only_outside_dead_zone() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(0.0, 0.0, -10.0)));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Composer(Composer {
            target: Some(target),
            damping: 0.0,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(forward(&world).distance(-Vec3::Z) < 1e-3);
    let mut pose = world.world_pose(target).unwrap();
    pose.position = Vec3::new(0.2, 0.0, -10.0);
    world
        .set_object_world_frame(target, "Transform", pose)
        .unwrap();
    frames(&mut world, 1);
    assert!(
        forward(&world).distance(-Vec3::Z) < 1e-3,
        "inside the dead zone"
    );
    pose.position = Vec3::new(6.0, 0.0, -10.0);
    world
        .set_object_world_frame(target, "Transform", pose)
        .unwrap();
    frames(&mut world, 1);
    let local = camera(&world).1.inverse() * (pose.position - camera(&world).0);
    let across = local.x.atan2(-local.z);
    assert!(forward(&world).x > 0.2, "turned toward it");
    assert!(
        across > 0.0 && across < 0.15,
        "at the dead zone's edge: {across}"
    );
}

#[test]
fn camera_collision_clamps_distance_and_eases_recovery() {
    use crate::instance::object::CameraCollision;
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::ZERO));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Orbit(Orbit {
            target: Some(target),
            distance: 10.0,
            pitch: 0.0,
            height: 0.0,
            ..Default::default()
        }),
    );
    add(
        &mut world,
        shot,
        BuiltinComponent::CameraCollision(CameraCollision {
            radius: 0.2,
            damping: 0.2,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        (camera(&world).0.z - 10.0).abs() < 1e-3,
        "nothing in the way"
    );
    let wall = world.spawn(
        Object::block()
            .anchored()
            .size(Vec3::new(10.0, 10.0, 1.0))
            .at(Vec3::new(0.0, 0.0, 5.0)),
    );
    frames(&mut world, 1);
    let z = camera(&world).0.z;
    assert!(z < 4.6 && z > 4.0, "in front of the wall: {z}");
    world.instances_mut().destroy(wall).unwrap();
    frames(&mut world, 2);
    let z = camera(&world).0.z;
    assert!(z > 4.6 && z < 9.5, "easing back out: {z}");
    frames(&mut world, 120);
    assert!((camera(&world).0.z - 10.0).abs() < 0.01);
}

#[test]
fn collision_defers_zoom_out_to_zoom_behavior() {
    use crate::instance::object::{CameraCollision, ComponentKind};
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::ZERO));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Orbit(Orbit {
            target: Some(target),
            distance: 2.0,
            pitch: 0.0,
            height: 0.0,
            ..Default::default()
        }),
    );
    add(
        &mut world,
        shot,
        BuiltinComponent::CameraCollision(CameraCollision {
            radius: 0.2,
            damping: 0.2,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    world
        .instances_mut()
        .edit_builtin(shot, ComponentKind::Orbit, |object| {
            object.orbit_mut().unwrap().distance = 10.0
        })
        .unwrap();
    frames(&mut world, 1);
    assert!(
        (camera(&world).0.z - 10.0).abs() < 1e-3,
        "out at once: {}",
        camera(&world).0.z
    );
}

#[test]
fn capture_view_overrides_then_restores_active_rig() {
    let mut world = world();
    rig(&mut world, Vec3::new(5.0, 2.0, 0.0), 1000);
    frames(&mut world, 1);
    world.set_capture_view(Some((
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, 10.0, -5.0),
    )));
    assert_eq!(
        camera(&world).0,
        Vec3::new(0.0, 10.0, 0.0),
        "written at once"
    );
    frames(&mut world, 3);
    assert_eq!(camera(&world).0, Vec3::new(0.0, 10.0, 0.0));
    assert!(forward(&world).abs_diff_eq(-Vec3::Z, 1e-5));
    world.set_capture_view(None);
    frames(&mut world, 1);
    assert_eq!(
        camera(&world).0,
        Vec3::new(5.0, 2.0, 0.0),
        "the rig has it again"
    );
}

#[test]
fn state_rig_blends_between_named_modes() {
    use crate::instance::object::StateDrivenRig;
    let mut world = world();
    let body = world
        .add_body("Walker", Vec3::new(0.0, 0.0, -50.0), false)
        .unwrap();
    let parent = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        parent,
        BuiltinComponent::StateDrivenRig(StateDrivenRig {
            target: Some(body),
            ..Default::default()
        }),
    );
    let child = |world: &mut World, name: &str, at: Vec3| {
        let id = world.spawn_under(Object::empty().named(name).at(at), parent);
        world
            .add_builtin(
                id,
                BuiltinComponent::CameraRig(CameraRig {
                    blend_time: 1.0,
                    blend_style: 3,
                    ..Default::default()
                }),
            )
            .unwrap();
        id
    };
    let falling = child(&mut world, "Fall", Vec3::new(0.0, 5.0, 0.0));
    let _default = child(&mut world, "Default", Vec3::new(10.0, 5.0, 0.0));
    frames(&mut world, 1);
    assert_eq!(
        world.live_camera_rig(),
        Some(parent),
        "its children are never live on their own"
    );
    assert!(
        camera(&world).0.distance(Vec3::new(0.0, 5.0, 0.0)) < 1e-4,
        "falling: {}",
        camera(&world).0
    );
    assert_eq!(world.shown_rig(parent), falling);
    world.controller_mut(body).unwrap().runtime.custom_mode = Some("Glide".into());
    frames(&mut world, 30);
    let x = camera(&world).0.x;
    assert!((x - 5.0).abs() < 0.2, "halfway there: {x}");
    frames(&mut world, 31);
    assert!(camera(&world).0.distance(Vec3::new(10.0, 5.0, 0.0)) < 1e-4);
    world.controller_mut(body).unwrap().runtime.custom_mode = None;
    frames(&mut world, 61);
    assert!(camera(&world).0.distance(Vec3::new(0.0, 5.0, 0.0)) < 1e-4);
}

fn squad(world: &mut World) -> InstanceId {
    for x in [-5.0, 0.0, 5.0] {
        let id = world.spawn(Object::empty().at(Vec3::new(x, 0.0, 0.0)));
        world.instances_mut().add_tag(id, "Squad").unwrap();
    }
    let group = world.spawn(Object::empty());
    add(
        world,
        group,
        BuiltinComponent::TargetGroup(crate::instance::object::TargetGroup {
            tag: "Squad".into(),
            padding: 0.0,
            ..Default::default()
        }),
    );
    group
}

#[test]
fn group_composer_keeps_whole_group_in_view() {
    use crate::instance::object::GroupComposer;
    let mut world = world();
    let group = squad(&mut world);
    let shot = rig(&mut world, Vec3::new(0.0, 0.0, 40.0), 10);
    edit_rig(&mut world, shot, |rig| rig.field_of_view = 70.0);
    add(
        &mut world,
        shot,
        BuiltinComponent::GroupComposer(GroupComposer {
            target: Some(group),
            framing: 0.5,
            damping: 0.0,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    let distance = 5.0 / (0.5 * 35f32.to_radians().tan());
    let (position, _, fov) = camera(&world);
    assert!(
        position.distance(Vec3::new(0.0, 0.0, distance)) < 1e-3,
        "{position}"
    );
    assert!(forward(&world).abs_diff_eq(-Vec3::Z, 1e-4));
    assert_eq!(fov, 70.0);
    world
        .instances_mut()
        .edit_builtin(
            shot,
            crate::instance::object::ComponentKind::GroupComposer,
            |object| object.group_composer_mut().unwrap().adjust_field_of_view = true,
        )
        .unwrap();
    frames(&mut world, 1);
    let (position, _, fov) = camera(&world);
    assert!(position.distance(Vec3::new(0.0, 0.0, 40.0)) < 1e-3);
    let wanted = (2.0 * (5.0f32 / 20.0).atan()).to_degrees();
    assert!((fov - wanted).abs() < 1e-3, "{fov} {wanted}");
    let follow = rig(&mut world, Vec3::ZERO, 20);
    add(
        &mut world,
        follow,
        BuiltinComponent::Follow(Follow {
            target: Some(group),
            offset: Vec3::new(0.0, 2.0, 0.0),
            ..Default::default()
        }),
    );
    edit_rig(&mut world, follow, |rig| rig.blend_style = 1);
    frames(&mut world, 1);
    assert!(camera(&world).0.distance(Vec3::new(0.0, 2.0, 0.0)) < 1e-3);
}

#[test]
fn confiner_keeps_shot_inside_box() {
    use crate::instance::object::Confiner;
    let mut world = world();
    let bounds = world.spawn(
        Object::block()
            .anchored()
            .size(Vec3::splat(10.0))
            .at(Vec3::ZERO),
    );
    let shot = rig(&mut world, Vec3::new(20.0, 2.0, 0.0), 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Confiner(Confiner {
            bounds: Some(bounds),
            padding: 1.0,
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(Vec3::new(4.0, 2.0, 0.0)) < 1e-4,
        "{}",
        camera(&world).0
    );
}

#[test]
fn noise_perturbs_camera_pose() {
    use crate::instance::object::CameraNoise;
    let mut world = world();
    let shot = rig(&mut world, Vec3::new(0.0, 2.0, 0.0), 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::CameraNoise(CameraNoise {
            amplitude: 2.0,
            frequency: 1.0,
            ..Default::default()
        }),
    );
    let mut turns = Vec::new();
    for _ in 0..120 {
        frames(&mut world, 1);
        let (position, rotation, _) = camera(&world);
        assert_eq!(position, Vec3::new(0.0, 2.0, 0.0), "it turns only");
        turns.push(rotation.angle_between(Quat::IDENTITY).to_degrees());
    }
    let most = turns.iter().copied().fold(0.0f32, f32::max);
    assert!(most > 0.5 && most < 3.5, "{most}");
    assert!(turns.windows(2).all(|pair| (pair[1] - pair[0]).abs() < 0.5));
}

#[test]
fn impulse_reaches_matching_channels_after_delay() {
    use crate::instance::object::{ImpulseListener, ImpulseSource};
    let mut world = world();
    let source = world.spawn(Object::empty().at(Vec3::ZERO));
    add(
        &mut world,
        source,
        BuiltinComponent::ImpulseSource(ImpulseSource {
            strength: 1.0,
            duration: 0.5,
            radius: 0.0,
            ..Default::default()
        }),
    );
    let shot = rig(&mut world, Vec3::new(0.0, 2.0, 10.0), 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::ImpulseListener(ImpulseListener::default()),
    );
    frames(&mut world, 1);
    assert!(!world.generate_impulse(shot, 1.0), "not a source");
    assert!(world.generate_impulse(source, 1.0));
    frames(&mut world, 15);
    let y = camera(&world).0.y;
    assert!((y - 1.0).abs() < 0.05, "a bump down, at its peak: {y}");
    frames(&mut world, 20);
    assert_eq!(camera(&world).0, Vec3::new(0.0, 2.0, 10.0), "and over");
    world
        .instances_mut()
        .edit_builtin(
            shot,
            crate::instance::object::ComponentKind::ImpulseListener,
            |object| object.impulse_listener_mut().unwrap().channels = 2,
        )
        .unwrap();
    world.generate_impulse(source, 1.0);
    frames(&mut world, 15);
    assert_eq!(camera(&world).0, Vec3::new(0.0, 2.0, 10.0));
    world
        .instances_mut()
        .edit_builtin(
            shot,
            crate::instance::object::ComponentKind::ImpulseListener,
            |object| object.impulse_listener_mut().unwrap().channels = 1,
        )
        .unwrap();
    world
        .instances_mut()
        .edit_builtin(
            source,
            crate::instance::object::ComponentKind::ImpulseSource,
            |object| {
                let source = object.impulse_source_mut().unwrap();
                source.propagation_speed = 10.0;
                source.radius = 100.0;
            },
        )
        .unwrap();
    frames(&mut world, 60);
    world.generate_impulse(source, 1.0);
    frames(&mut world, 15);
    assert_eq!(camera(&world).0, Vec3::new(0.0, 2.0, 10.0), "not there yet");
    frames(&mut world, 61);
    let falloff = (1.0 - Vec3::new(0.0, 2.0, 10.0).length() / 100.0).powi(2);
    let y = camera(&world).0.y;
    assert!((2.0 - y - falloff).abs() < 0.1, "{y} {falloff}");
}

fn replicate(
    publisher: &mut crate::world::instance_replica::InstancePublisher,
    server: &World,
    clients: &mut [(i64, &mut World)],
) {
    let players: Vec<i64> = clients.iter().map(|(player, _)| *player).collect();
    for (player, batches) in publisher.pass(server, &players) {
        let Some((_, client)) = clients.iter_mut().find(|(id, _)| *id == player) else {
            continue;
        };
        for batch in batches {
            let problems =
                client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }
}

fn client() -> World {
    World::new_with_context(crate::datamodel::RuntimeContext::Client)
}

#[test]
fn server_controls_camera_rig_and_shake_recipients() {
    use crate::instance::object::{ImpulseListener, ImpulseSource};
    let mut server = world();
    server.set_serving(true);
    server.add_player(1, "Alice");
    server.add_player(2, "Bob");
    let (mut alice, mut bob) = (client(), client());
    let mut publisher = crate::world::instance_replica::InstancePublisher::new();
    replicate(
        &mut publisher,
        &server,
        &mut [(1, &mut alice), (2, &mut bob)],
    );
    let own = rig(&mut alice, Vec3::new(0.0, 50.0, 0.0), 10);
    rig(&mut bob, Vec3::new(0.0, 50.0, 0.0), 10);
    let cam = rig(&mut server, Vec3::new(7.0, 3.0, 0.0), 100);
    edit_rig(&mut server, cam, |rig| rig.blend_style = 1);
    add(
        &mut server,
        cam,
        BuiltinComponent::ImpulseListener(ImpulseListener::default()),
    );
    server.set_replication_audience(cam, Some([1].into()));
    replicate(
        &mut publisher,
        &server,
        &mut [(1, &mut alice), (2, &mut bob)],
    );
    frames(&mut alice, 1);
    frames(&mut bob, 1);
    assert_eq!(
        alice.live_camera_rig(),
        Some(cam),
        "the server's rig takes Alice's camera"
    );
    assert!(bob.node(cam).is_none(), "Bob is never sent it");
    assert_eq!(camera(&bob).0, Vec3::new(0.0, 50.0, 0.0));
    edit_rig(&mut alice, cam, |rig| rig.priority = 1);
    frames(&mut alice, 1);
    assert_eq!(alice.live_camera_rig(), Some(own), "the client lowered it");
    edit_rig(&mut server, cam, |rig| rig.priority = 200);
    replicate(
        &mut publisher,
        &server,
        &mut [(1, &mut alice), (2, &mut bob)],
    );
    frames(&mut alice, 1);
    assert_eq!(alice.live_camera_rig(), Some(cam));
    let source = server.spawn(Object::empty().at(Vec3::ZERO));
    add(
        &mut server,
        source,
        BuiltinComponent::ImpulseSource(ImpulseSource {
            strength: 1.0,
            duration: 0.5,
            radius: 0.0,
            ..Default::default()
        }),
    );
    replicate(
        &mut publisher,
        &server,
        &mut [(1, &mut alice), (2, &mut bob)],
    );
    assert!(server.generate_impulse(source, 1.0));
    let sent = server.drain_camera_impulses();
    assert_eq!(
        sent,
        vec![(source, 1.0)],
        "kept for the clients, not shaken here"
    );
    for (source, force) in sent {
        assert!(alice.generate_impulse(source, force));
    }
    frames(&mut alice, 15);
    assert!(
        camera(&alice).0.distance(Vec3::new(7.0, 2.0, 0.0)) < 0.05,
        "{}",
        camera(&alice).0
    );
    assert!(server.drain_camera_impulses().is_empty());
}

#[test]
fn custom_behaviors_modify_camera_at_assigned_stage() {
    use crate::instance::ecs::{ComponentDef, FieldDef};
    use crate::world::{CameraBehaviourLogic, CameraShot, CameraStage, RigContext};

    struct Lift;
    impl CameraBehaviourLogic for Lift {
        fn update(&mut self, rig: &RigContext<'_>, shot: &mut CameraShot) {
            assert_eq!(rig.stage, CameraStage::Position);
            shot.position.y += 5.0;
        }
    }
    struct Down;
    impl CameraBehaviourLogic for Down {
        fn update(&mut self, _: &RigContext<'_>, shot: &mut CameraShot) {
            shot.rotation = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        }
    }
    struct Nudge;
    impl CameraBehaviourLogic for Nudge {
        fn update(&mut self, _: &RigContext<'_>, shot: &mut CameraShot) {
            shot.position.x += 1.0;
            shot.field_of_view = 40.0;
        }
    }
    struct Broken;
    impl CameraBehaviourLogic for Broken {
        fn update(&mut self, _: &RigContext<'_>, shot: &mut CameraShot) {
            shot.position = Vec3::NAN;
        }
    }

    let mut world = world();
    for name in ["Lift", "Down", "Nudge", "Broken"] {
        world
            .instances_mut()
            .define_component(ComponentDef::new(name).field(FieldDef::number("Amount", 1.0)))
            .unwrap();
    }
    let mut app = crate::native::App::new(crate::schedule::Role::Solo);
    app.define_camera_behaviour("Lift", CameraStage::Position, Lift)
        .define_camera_behaviour("Down", CameraStage::Aim, Down)
        .define_camera_behaviour("Nudge", CameraStage::Extension, Nudge)
        .define_camera_behaviour("Broken", CameraStage::Extension, Broken);
    world.install_native(app.finish().unwrap());

    let target = world.spawn(Object::empty().at(Vec3::ZERO));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Follow(Follow {
            target: Some(target),
            offset: Vec3::new(0.0, 0.0, 10.0),
            ..Default::default()
        }),
    );
    add(
        &mut world,
        shot,
        BuiltinComponent::LookAt(LookAt {
            target: Some(target),
            ..Default::default()
        }),
    );
    frames(&mut world, 1);
    assert!(
        camera(&world).0.distance(Vec3::new(0.0, 0.0, 10.0)) < 1e-4,
        "no component, no behaviour"
    );

    let key = |world: &World, name: &str| world.instances().component_key(name).unwrap();
    let lift = key(&world, "Lift");
    world
        .instances_mut()
        .add_component(shot, lift, &[])
        .unwrap();
    frames(&mut world, 1);
    let (position, _, _) = camera(&world);
    assert!(
        position.distance(Vec3::new(0.0, 5.0, 10.0)) < 1e-4,
        "lifted after the follow: {position}"
    );
    assert!(
        forward(&world).y < -0.3,
        "and the look-at aims from where it stands: {}",
        forward(&world)
    );

    let down = key(&world, "Down");
    world
        .instances_mut()
        .add_component(shot, down, &[])
        .unwrap();
    frames(&mut world, 1);
    assert!(
        forward(&world).distance(-Vec3::Y) < 1e-3,
        "aimed after the look-at: {}",
        forward(&world)
    );

    let nudge = key(&world, "Nudge");
    world
        .instances_mut()
        .add_component(shot, nudge, &[])
        .unwrap();
    let broken = key(&world, "Broken");
    world
        .instances_mut()
        .add_component(shot, broken, &[])
        .unwrap();
    frames(&mut world, 1);
    let (position, _, fov) = camera(&world);
    assert!(
        position.distance(Vec3::new(1.0, 5.0, 10.0)) < 1e-4,
        "an extension last; a broken one changes nothing: {position}"
    );
    assert_eq!(fov, 40.0);
    assert_eq!(
        world.camera_rig_shot(shot).map(|shot| shot.field_of_view),
        Some(40.0),
        "the rig remembers its shot"
    );
}

#[test]
fn pilot_writes_camera_pose_to_rig() {
    use crate::world::RigWrite;
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(2.0, 1.0, -3.0)));
    let eye = Vec3::new(6.0, 4.0, 5.0);
    let look = Quat::from_rotation_y(0.4) * Quat::from_rotation_x(-0.2);
    let apply = |world: &mut World, rig: InstanceId, writes: Vec<(&'static str, RigWrite)>| {
        for (name, value) in writes {
            let kind = name.split_once('.').map(|(kind, _)| kind);
            match (name, value) {
                ("Position", RigWrite::Vector(at)) => {
                    let mut pose = world.world_pose(rig).unwrap();
                    pose.position = at;
                    world
                        .set_object_world_frame(rig, "Transform", pose)
                        .unwrap();
                }
                ("Rotation", RigWrite::Vector(degrees)) => {
                    let mut pose = world.world_pose(rig).unwrap();
                    let r = degrees * (std::f32::consts::PI / 180.0);
                    pose.rotation = Quat::from_euler(glam::EulerRot::XYZ, r.x, r.y, r.z);
                    world
                        .set_object_world_frame(rig, "Transform", pose)
                        .unwrap();
                }
                _ => {
                    let kind =
                        crate::instance::object::ComponentKind::from_name(kind.unwrap()).unwrap();
                    world
                        .instances_mut()
                        .edit_builtin(rig, kind, |object| match (name, value) {
                            ("Follow.Offset", RigWrite::Vector(v)) => {
                                object.follow_mut().unwrap().offset = v
                            }
                            ("Orbit.Distance", RigWrite::Number(n)) => {
                                object.orbit_mut().unwrap().distance = n
                            }
                            ("Orbit.Yaw", RigWrite::Number(n)) => {
                                object.orbit_mut().unwrap().yaw = n
                            }
                            ("Orbit.Pitch", RigWrite::Number(n)) => {
                                object.orbit_mut().unwrap().pitch = n
                            }
                            other => panic!("unexpected write {other:?}"),
                        })
                        .unwrap();
                }
            }
        }
    };
    let orbit = rig(&mut world, Vec3::ZERO, 1);
    add(
        &mut world,
        orbit,
        BuiltinComponent::Orbit(Orbit {
            target: Some(target),
            height: 0.5,
            max_distance: 100.0,
            ..Default::default()
        }),
    );
    let writes = world.pilot_rig_writes(orbit, eye, look);
    apply(&mut world, orbit, writes);
    let shot = world.preview_rig_shot(orbit).unwrap();
    assert!(
        shot.position.distance(eye) < 1e-3,
        "orbit: {}",
        shot.position
    );

    let follow = rig(&mut world, Vec3::ZERO, 1);
    add(
        &mut world,
        follow,
        BuiltinComponent::Follow(Follow {
            target: Some(target),
            ..Default::default()
        }),
    );
    let writes = world.pilot_rig_writes(follow, eye, look);
    apply(&mut world, follow, writes);
    let shot = world.preview_rig_shot(follow).unwrap();
    assert!(
        shot.position.distance(eye) < 1e-3,
        "follow: {}",
        shot.position
    );
    assert!(
        shot.rotation.angle_between(look) < 1e-3,
        "nothing aims a follow: it looks as the camera did"
    );

    let fixed = rig(&mut world, Vec3::ZERO, 1);
    let writes = world.pilot_rig_writes(fixed, eye, look);
    apply(&mut world, fixed, writes);
    let shot = world.preview_rig_shot(fixed).unwrap();
    assert!(
        shot.position.distance(eye) < 1e-3 && shot.rotation.angle_between(look) < 1e-3,
        "fixed: {shot:?}"
    );
}

#[test]
fn solo_and_debugger_record() {
    let mut world = world();
    let low = rig(&mut world, Vec3::new(0.0, 1.0, 0.0), 5);
    let high = rig(&mut world, Vec3::new(0.0, 9.0, 0.0), 20);
    edit_rig(&mut world, low, |rig| {
        rig.enabled = false;
        rig.blend_time = 1.0;
    });
    let camera_id = world.current_camera().unwrap();
    assert!(
        world.camera_debug_json().is_null(),
        "nothing kept unwatched"
    );
    world.watch_camera(Some(low));
    assert!(world.watching_camera(), "a rig is watched");
    frames(&mut world, 30);
    assert_eq!(world.live_camera_rig(), Some(high));
    world.solo_camera_rig(Some(low));
    frames(&mut world, 1);
    assert_eq!(
        world.live_camera_rig(),
        Some(low),
        "solo shows it, though it is off and lower"
    );
    frames(&mut world, 120);
    let debug = world.camera_debug_json();
    assert_eq!(debug["camera"], serde_json::json!(camera_id));
    assert_eq!(debug["solo"], serde_json::json!(low));
    let rigs = debug["rigs"].as_array().unwrap();
    assert_eq!(rigs[0]["id"], serde_json::json!(high), "by priority");
    assert_eq!(rigs[1]["live"], serde_json::json!(true));
    let history = debug["history"].as_array().unwrap();
    assert!(
        history.len() >= 25,
        "a sample every tenth of a second: {}",
        history.len()
    );
    assert!(
        history
            .iter()
            .any(|sample| sample["live"] == serde_json::json!(high))
    );
    assert!(
        history
            .iter()
            .any(|sample| sample["from"] == serde_json::json!(high)
                && sample["weight"]
                    .as_f64()
                    .is_some_and(|w| w > 0.0 && w < 1.0)),
        "the blend from the high rig was recorded on its way"
    );
    let early = history[1]["time"].as_f64().unwrap();
    assert!(world.scrub_camera(Some(early)));
    assert!(
        (camera(&world).0.y - 9.0).abs() < 1e-3,
        "{}",
        camera(&world).0
    );
    assert!(world.camera_debug_json()["scrubbed"].as_f64().is_some());
    assert!(world.scrub_camera(None));
    assert!(
        (camera(&world).0.y - 1.0).abs() < 1e-3,
        "back to the brain's own shot"
    );
    world.solo_camera_rig(None);
    frames(&mut world, 1);
    assert_eq!(world.live_camera_rig(), Some(high));
    world.watch_camera(None);
    assert!(world.camera_debug_json().is_null());
}

#[test]
fn paused_world_allows_look_and_blends_back() {
    let mut world = world();
    let target = world.spawn(Object::empty().at(Vec3::new(0.0, 1.0, 0.0)));
    let shot = rig(&mut world, Vec3::ZERO, 10);
    add(
        &mut world,
        shot,
        BuiltinComponent::Follow(Follow {
            target: Some(target),
            offset: Vec3::new(0.0, 2.0, 10.0),
            ..Default::default()
        }),
    );
    add(
        &mut world,
        shot,
        BuiltinComponent::LookAt(LookAt {
            target: Some(target),
            ..Default::default()
        }),
    );
    frames(&mut world, 5);
    let start = camera(&world).0;
    assert!(start.distance(Vec3::new(0.0, 3.0, 10.0)) < 1e-3, "{start}");
    assert!(!world.camera_held());
    world.turn_held_camera(300.0, 0.0);
    assert!(world.camera_held());
    let (turned, rotation, _) = camera(&world);
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    assert!(turned.distance(start) > 1.0, "it turned: {turned}");
    assert!(
        (turned.distance(pivot) - start.distance(pivot)).abs() < 1e-3,
        "about the target"
    );
    assert!(
        (rotation * -Vec3::Z).dot((pivot - turned).normalize()) > 0.999,
        "still looking at it"
    );
    world.zoom_held_camera(2.0);
    assert!(
        camera(&world).0.distance(pivot) < turned.distance(pivot),
        "the wheel brings it nearer"
    );
    world.release_held_camera();
    assert!(!world.camera_held());
    frames(&mut world, 1);
    let blending = camera(&world).0;
    assert!(blending.distance(start) > 0.5, "not a cut: {blending}");
    frames(&mut world, 60);
    assert!(
        camera(&world).0.distance(start) < 1e-3,
        "back on the rig: {}",
        camera(&world).0
    );
}
