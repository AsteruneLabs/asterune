use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::InstanceId;
use asterune_game_core::native::{App, Role, Stage, WorldEdit};
use asterune_game_core::world::World;
use asterune_game_core::world_api::{Handle, Object, Quat, RaycastParams, RigidBody, Vec2, Vec3};

use super::control_module;
use crate::test_support::{Bare, D, W};

const SCENE: &str = "@asterune/character:VehicleSample";
const SCENE_JSON: &str =
    include_str!("../../../../engine/packages/asterune/character/tests/VehicleSample.json");

fn with_sample(world: &mut World) {
    use asterune_game_core::scene::SceneTemplate;
    use asterune_game_core::scene::live::MemoryScenes;
    let blobs = asterune_game_core::blobs::MemoryBlobs::default();
    world.set_scene_source(std::sync::Arc::new(
        MemoryScenes::new().with(SceneTemplate::from_json(SCENE, SCENE_JSON, &blobs).unwrap()),
    ));
}

const MASS: f32 = 200.0;
const REACH: f32 = 0.8;
const STIFFNESS: f32 = MASS * 9.81 / 4.0 / 0.3;
const DAMPING: f32 = 0.5 * 2.0 * 404.4;
const DRIVE: f32 = MASS * 5.0;
const STEER: f32 = 0.5;
const GRIP: f32 = 8.0;

fn drive(mut scene: WorldEdit) -> asterune_game_core::native::Result {
    let dt = 1.0 / 60.0;
    let (car, pushes) = {
        let world: &World = scene.world();
        let read = asterune_game_core::world_api::WorldRead::new(world);
        let Some(me) = read.local_player_id() else {
            return Ok(());
        };
        let Some(car) = read.player(me).ok().and_then(|player| player.controlled()) else {
            return Ok(());
        };
        let intent = world.control_intent();
        let (throttle, steer) = (intent.direction.z, intent.direction.x);
        let frame = read.object(car)?.transform();
        let up = frame.rotation * Vec3::Y;
        let params = RaycastParams {
            exclude: vec![car.upcast()],
            ..RaycastParams::default()
        };
        let mut pushes: Vec<(Vec3, Vec3)> = Vec::new();
        for wheel in world.instances().children(car.id()) {
            let Some(name) = world.node(wheel).map(|node| node.name.clone()) else {
                continue;
            };
            if !name.starts_with("Wheel ") {
                continue;
            }
            let Some(at) = world.world_pose(wheel).map(|pose| pose.position) else {
                continue;
            };
            let Some(hit) = read.raycast(at, -up * REACH, &params) else {
                continue;
            };
            let velocity = world.part_velocity_at(car.id(), at).unwrap_or_default();
            let compression = REACH - hit.distance;
            let spring = (STIFFNESS * compression - DAMPING * velocity.dot(up)).max(0.0);
            let front = name.ends_with("FL") || name.ends_with("FR");
            let turn = if front {
                Quat::from_axis_angle(up, -steer * STEER)
            } else {
                Quat::IDENTITY
            };
            let forward = turn * (frame.rotation * -Vec3::Z);
            let side = forward.cross(up);
            let slide = velocity.dot(side);
            let grip = (slide * GRIP * MASS / 4.0).clamp(-spring, spring);
            let mut along = -side * grip;
            if !front {
                along += forward * (throttle * DRIVE / 2.0);
            }
            let level = at + up * up.dot(frame.position - at);
            pushes.push((up * spring * dt, hit.position));
            pushes.push((along * dt, level));
        }
        (car, pushes)
    };
    for (impulse, at) in pushes {
        scene
            .object_mut(car)?
            .component_mut::<RigidBody>()?
            .apply_impulse_at_position(impulse, at)?;
    }
    Ok(())
}

fn game(app: &mut App) -> asterune_game_core::native::Result {
    app.add_system("VehicleSample.Drive", Stage::BeforeSimulation, drive)?;
    Ok(())
}

fn sample() -> (Bare, InstanceId) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let car = {
        let mut world = world.borrow_mut();
        with_sample(&mut world);
        let root = world.world_root_id();
        let sample = world.instantiate_scene(SCENE, Some(root), None).unwrap();
        let car = world
            .instances()
            .find_first_child(sample, "Car", false)
            .unwrap();
        world.add_player(1, "Driver");
        world.set_local_player_id(Some(1));
        world.control(1, Some(car)).unwrap();
        car
    };
    world
        .borrow_mut()
        .install_game(Role::Solo, &[control_module::SCRIPT], game)
        .unwrap();
    (Bare(world, Role::Solo), car)
}

fn pose(host: &Bare, car: InstanceId) -> (Vec3, Vec3, Vec3) {
    let pose = host.0.borrow().world_pose(car).unwrap();
    (
        pose.position,
        pose.rotation * Vec3::Y,
        pose.rotation * -Vec3::Z,
    )
}

#[test]
fn car_suspension_and_steering() {
    let (mut host, car) = sample();
    host.frames(120);
    let (rest, up, facing) = pose(&host, car);
    assert!(up.y > 0.98, "upright: {up}");
    assert!(
        rest.y > 0.4 && rest.y < 1.2,
        "held up on its springs, not on its belly: {rest}"
    );
    assert!(flat(rest).length() < 0.2, "and still: {rest}");

    host.key(W, true);
    host.frames(180);
    let (driven, up, _) = pose(&host, car);
    let gone = driven - rest;
    assert!(gone.dot(facing) > 4.0, "W drives it forward: {gone}");
    assert!(up.y > 0.95, "still upright: {up}");

    host.key(D, true);
    host.frames(120);
    let (_, up, turned) = pose(&host, car);
    let angle = flat(facing).angle_to(flat(turned)).abs();
    assert!(angle > 0.3, "W and D turn it: {angle} rad");
    assert!(turned.x > 0.0, "to the right: {turned}");
    assert!(up.y > 0.9, "without rolling over: {up}");
}

#[test]
fn controlled_car_is_simulated_by_driver() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    world.set_serving(true);
    with_sample(&mut world);
    let root = world.world_root_id();
    let sample = world.instantiate_scene(SCENE, Some(root), None).unwrap();
    let car = world
        .instances()
        .find_first_child(sample, "Car", false)
        .unwrap();
    world.add_player(1, "Driver");
    world.control(1, Some(car)).unwrap();
    let read = asterune_game_core::world_api::WorldRead::new(&world);
    let handle: Handle<Object> = Handle::new(world.scene_id(), car);
    let object = read.object(handle).unwrap();
    let owner = object
        .component::<RigidBody>()
        .unwrap()
        .network_owner_player();
    assert_eq!(owner.map(|player| player.0), Some(1));
}

fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}
