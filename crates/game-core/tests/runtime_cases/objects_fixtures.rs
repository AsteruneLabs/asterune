use glam::Vec3;

use crate::World;
use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::instance::object::{ComponentKind, NetworkOwner};
use crate::instance::{ClassId, InstanceId};
use crate::scripting::{ScriptHost, ScriptLogLevel};
use crate::serialize::{instance_ids, load_astx_numbered, save_astx};
use crate::world::{MotionInbox, Received};

const FIXTURE: &str = r#"
local floor = Instance.new("Object")
floor.Name = "Floor"
floor.Position = Vector3.new(0, -0.5, 0)
floor:AddComponent(Collider, { Shape = Enum.ColliderShape.Box, Size = Vector3.new(400, 1, 400) })
floor.Parent = world

local sign = Instance.new("Object")
sign.Name = "Sign"
sign.Position = Vector3.new(0, 1, -30)
sign:AddComponent(Geometry, { Shape = "Block", Size = Vector3.new(4, 2, 0.2) })
sign:AddComponent(Renderable, { Color = Color.fromRGB(200, 60, 60) })
sign.Parent = world

local crate = Instance.new("Object")
crate.Name = "Crate"
crate.Position = Vector3.new(30, 0.52, 0)
crate:AddComponent(RigidBody)
crate.Parent = world
for i, x in { -0.6, 0.6 } do
    local half = Instance.new("Object")
    half.Name = "Half" .. i
    half.Parent = crate
    half.LocalPosition = Vector3.new(x, 0, 0)
    half:AddComponent(Collider, { Shape = Enum.ColliderShape.Box, Size = Vector3.new(1, 1, 1) })
end
local aura = Instance.new("Object")
aura.Name = "Aura"
aura.Parent = crate
aura:AddComponent(Collider, { Shape = Enum.ColliderShape.Ball, Size = Vector3.new(3, 3, 3), Sensor = true, CanQuery = false })

local car = Instance.new("Object")
car.Name = "Car"
car.Parent = world
local chassis = Object.block({ Name = "Chassis", Size = Vector3.new(4, 1, 8), Position = Vector3.new(0, 2, 0) })
chassis.Parent = car
local roof = Object.block({ Name = "Roof", Size = Vector3.new(3, 1, 4), Physics = "Static" })
roof.Parent = chassis
roof.LocalPosition = Vector3.new(0, 1, -1)
local bumper = Instance.new("Object")
bumper.Name = "Bumper"
bumper.Parent = chassis
bumper.LocalPosition = Vector3.new(0, 0, 4.5)
bumper:AddComponent(Collider, { Shape = Enum.ColliderShape.Box, Size = Vector3.new(4, 1, 1), Sensor = true })
local seat = Object.block({ Name = "Seat", Size = Vector3.new(2, 0.4, 2), Physics = "Static" })
seat.Parent = chassis
seat.LocalPosition = Vector3.new(0, 0.7, 1.5)
for wheel = 0, 3 do
    local side = if wheel % 2 == 0 then -1 else 1
    local axle = if wheel < 2 then -3 else 3
    local tire = Object.cylinder({
        Name = "Wheel" .. wheel,
        Size = Vector3.new(0.8, 2, 2),
        Position = Vector3.new(side * 2.6, 1, axle),
    })
    tire.Parent = car
    local onChassis = Instance.new("Object", chassis)
    onChassis.Name = "Axle" .. wheel
    onChassis.LocalPosition = Vector3.new(side * 2.6, -1, axle)
    local onWheel = Instance.new("Object", tire)
    onWheel.Name = "Hub"
    local hinge = Instance.new("HingeConstraint")
    hinge.Name = "Hinge" .. wheel
    hinge.Attachment0 = onChassis
    hinge.Attachment1 = onWheel
    hinge.Parent = chassis
end
"#;

fn run_checked(host: &ScriptHost, source: &str, chunk: &str) {
    host.run(source, chunk).unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{chunk}: {errors:?}");
}

fn built() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "objects fixture").unwrap();
    run_checked(&host, FIXTURE, "fixture");
    (world, host)
}

fn named(world: &World, path: &str) -> InstanceId {
    let mut at = world.world_root_id();
    for name in path.split('.') {
        at = world
            .instances()
            .find_first_child(at, name, false)
            .unwrap_or_else(|| panic!("no {name} in {path}"));
    }
    at
}

fn at(world: &World, id: InstanceId) -> Vec3 {
    world.world_pose(id).unwrap().position
}

fn step(world: &WorldRef, frames: usize) {
    for _ in 0..frames {
        world.borrow_mut().step(1.0 / 60.0);
    }
}

#[test]
fn basic_fixture_collides_as_built() {
    let (world, _host) = built();
    step(&world, 60);
    let world = world.borrow();
    let crate_ = named(&world, "Crate");
    assert!(
        (at(&world, crate_).y - 0.5).abs() < 0.05,
        "{}",
        at(&world, crate_)
    );
    let body = world.body_of(crate_).unwrap();
    let plastic = world.body_of(crate_).unwrap().mass / 2.0;
    assert!(plastic > 0.0 && (body.mass - 2.0 * plastic).abs() < 1e-3);
    assert_eq!(
        world.physics_scene().body(crate_).unwrap().colliders.len(),
        3
    );
    let filter = Default::default();
    let hit = world
        .raycast(
            Vec3::new(0.0, 5.0, -30.0),
            Vec3::new(0.0, -10.0, 0.0),
            &filter,
        )
        .unwrap();
    assert_eq!(hit.instance, named(&world, "Floor"));
    assert_eq!(hit.body, None, "the floor is static");
    let hit = world
        .raycast(
            Vec3::new(30.6, 5.0, 0.0),
            Vec3::new(0.0, -10.0, 0.0),
            &filter,
        )
        .unwrap();
    assert_eq!(hit.instance, named(&world, "Crate.Half2"));
    assert_eq!(hit.body, Some(crate_));
    assert!(
        world
            .object(named(&world, "Sign"))
            .unwrap()
            .collider
            .is_none()
    );
}

#[test]
fn vehicle_is_one_chassis_body_on_four_hinged_wheels() {
    let (world, host) = built();
    {
        let world = world.borrow();
        let chassis = named(&world, "Car.Chassis");
        let desc = world.physics_scene().body(chassis).unwrap().clone();
        assert_eq!(desc.colliders.len(), 4);
        let roof = world.object(named(&world, "Car.Chassis.Roof")).unwrap();
        assert!(
            roof.body.is_none(),
            "an anchored preset under a body is one of its colliders"
        );
        let scene = world.physics_scene();
        assert_eq!(
            scene
                .collider(named(&world, "Car.Chassis.Bumper"))
                .unwrap()
                .body,
            Some(chassis)
        );
        let density = world.body_of(named(&world, "Crate")).unwrap().mass / 2.0;
        assert!(
            (desc.mass - 45.6 * density).abs() < 0.01 * desc.mass,
            "{} vs {}",
            desc.mass,
            45.6 * density
        );
        for wheel in 0..4 {
            let tire = named(&world, &format!("Car.Wheel{wheel}"));
            assert!(
                world.body_of(tire).is_some(),
                "each wheel claims its own branch"
            );
        }
    }
    run_checked(
        &host,
        r#"
        for _, hinge in world.Car.Chassis:GetChildren() do
            if hinge:IsA("HingeConstraint") then
                hinge.ActuatorType = Enum.ActuatorType.Motor
                hinge.AngularVelocity = 6
                hinge.MotorMaxTorque = 1e6
            end
        end
        "#,
        "motors",
    );
    let start = at(&world.borrow(), named(&world.borrow(), "Car.Chassis"));
    step(&world, 240);
    let world = world.borrow();
    let chassis = named(&world, "Car.Chassis");
    let pose = world.world_pose(chassis).unwrap();
    for wheel in 0..4 {
        let axle = at(&world, named(&world, &format!("Car.Chassis.Axle{wheel}")));
        let hub = at(&world, named(&world, &format!("Car.Wheel{wheel}.Hub")));
        assert!(
            axle.distance(hub) < 0.1,
            "wheel {wheel} left its axle: {axle} vs {hub}"
        );
    }
    let roof = world.world_pose(named(&world, "Car.Chassis.Roof")).unwrap();
    assert!(
        roof.position
            .distance(pose.transform_point(Vec3::new(0.0, 1.0, -1.0)))
            < 1e-3
    );
    assert!(
        pose.position.distance(start) > 1.0,
        "the car drove: {start} -> {}",
        pose.position
    );
    assert!(
        pose.position.y > 0.5 && pose.position.y < 3.0,
        "on its wheels: {}",
        pose.position
    );
}

#[test]
fn limbs_are_sensor_hitboxes() {
    let (world, host) = built();
    let model = world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::new(-20.0, 3.0, 0.0))
        .unwrap();
    for _ in 0..30 {
        host.step(1.0 / 60.0);
        world.borrow_mut().step(1.0 / 60.0);
    }
    let limbs: Vec<InstanceId> = {
        let world = world.borrow();
        world
            .instances()
            .descendants(model)
            .into_iter()
            .filter(|id| {
                world
                    .object(*id)
                    .is_some_and(|object| object.collider.is_some() && object.body.is_some())
            })
            .collect()
    };
    assert!(limbs.len() >= 6, "{} limbs", limbs.len());
    {
        let world = world.borrow();
        for &limb in &limbs {
            let collider = world.physics_scene().collider(limb).unwrap().clone();
            assert!(
                collider.sensor || collider.massless,
                "{} is a hitbox",
                world.node(limb).unwrap().name
            );
        }
        let hits = world.parts_bounds_in(
            crate::world::QueryShape::Sphere(2.0),
            at(&world, limbs[0]),
            glam::Quat::IDENTITY,
            &Default::default(),
        );
        assert!(
            limbs.iter().any(|limb| hits.contains(limb)),
            "the limbs are queryable: {hits:?}"
        );
    }
}

#[test]
fn fixture_round_trip_preserves_state() {
    let (world, _host) = built();
    step(&world, 30);
    let world = world.borrow();
    let bytes = save_astx(world.instances()).unwrap();
    let ids = instance_ids(world.instances());
    let reopened = World::from_instance_arena(
        RuntimeContext::Server,
        load_astx_numbered(&bytes, &ids).unwrap(),
    )
    .unwrap();
    let mut objects = 0;
    for id in world
        .instances()
        .builtin_ids(ComponentKind::Collider)
        .iter()
        .copied()
    {
        let (Some(a), Some(b)) = (world.object(id), reopened.object(id)) else {
            panic!("{id} missing after reopening");
        };
        objects += 1;
        assert_eq!(a.kinds().collect::<Vec<_>>(), b.kinds().collect::<Vec<_>>());
        let unstamped = |object: &crate::instance::object::ObjectComponent| {
            let object = object.clone();
            let collider = object.collider.map(|mut c| {
                c.stamp = 0;
                c
            });
            let geometry = object.geometry.map(|mut g| {
                g.stamp = 0;
                g
            });
            let renderable = object.renderable.map(|mut r| {
                r.stamp = 0;
                r
            });
            (
                collider,
                geometry,
                renderable,
                object.body.map(|body| body.mode),
            )
        };
        assert_eq!(
            unstamped(a),
            unstamped(b),
            "{}",
            world.node(id).unwrap().name
        );
        let (pa, pb) = (
            world.world_pose(id).unwrap(),
            reopened.world_pose(id).unwrap(),
        );
        assert!(
            pa.position.distance(pb.position) < 1e-4,
            "{id}: {pa:?} vs {pb:?}"
        );
    }
    assert!(objects >= 12, "{objects}");
    assert_eq!(
        reopened
            .physics_scene()
            .body(named(&reopened, "Car.Chassis"))
            .unwrap()
            .colliders
            .len(),
        4
    );
}

#[test]
fn late_join_orders_motion_records_and_ownership() {
    let (server, _host) = built();
    step(&server, 30);
    let client = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let chassis = named(&server.borrow(), "Car.Chassis");
    let motion = server.borrow().body_state(chassis).unwrap().to_motion();
    let mut inbox = MotionInbox::new();
    let local = NetworkOwner::Player(1);
    assert_eq!(
        inbox.receive(&mut client.borrow_mut(), local, true, 10, &motion),
        Received::Waiting,
        "no body yet: the motion waits"
    );
    let bytes = save_astx(server.borrow().instances()).unwrap();
    let ids = instance_ids(server.borrow().instances());
    *client.borrow_mut() = World::from_instance_arena(
        RuntimeContext::Client,
        load_astx_numbered(&bytes, &ids).unwrap(),
    )
    .unwrap();
    assert!(
        inbox
            .retry(&mut client.borrow_mut(), local, true)
            .is_empty()
    );
    assert_eq!(inbox.waiting(), 0, "applied once the body is whole");
    run_checked(
        &_host,
        r#"
        local fin = Instance.new("Object")
        fin.Name = "Fin"
        fin.Parent = world.Car.Chassis
        fin.LocalPosition = Vector3.new(0, 1, 3)
        fin:AddComponent(Collider, { Shape = Enum.ColliderShape.Box, Size = Vector3.new(0.2, 1, 1) })
        "#,
        "fin",
    );
    let newer = server.borrow().body_state(chassis).unwrap().to_motion();
    assert_ne!(newer.topology, motion.topology);
    assert_eq!(
        inbox.receive(&mut client.borrow_mut(), local, true, 11, &newer),
        Received::Waiting
    );
    server.borrow_mut().set_body_owner(chassis, local);
    let handed = server.borrow().body_state(chassis).unwrap().to_motion();
    let bytes = save_astx(server.borrow().instances()).unwrap();
    let ids = instance_ids(server.borrow().instances());
    *client.borrow_mut() = World::from_instance_arena(
        RuntimeContext::Client,
        load_astx_numbered(&bytes, &ids).unwrap(),
    )
    .unwrap();
    client
        .borrow_mut()
        .set_body_owner(chassis, NetworkOwner::Server);
    inbox.retry(&mut client.borrow_mut(), local, true);
    assert_eq!(inbox.waiting(), 0);
    assert_eq!(
        inbox.receive(&mut client.borrow_mut(), local, true, 12, &handed),
        Received::TookOwnership
    );
    assert_eq!(client.borrow().body_owner(chassis), Some(local));
    assert_eq!(
        handed.epoch,
        motion.epoch + 1,
        "the handoff started a new epoch"
    );
    assert_eq!(
        client.borrow().body_epoch(chassis),
        Some(handed.epoch),
        "the client keeps the server's count"
    );
    let mut later = handed;
    later.epoch = handed.epoch + 4;
    client
        .borrow_mut()
        .set_body_owner(chassis, NetworkOwner::Server);
    client.borrow_mut().set_body_epoch(chassis, handed.epoch);
    assert_eq!(
        inbox.receive(&mut client.borrow_mut(), local, true, 13, &later),
        Received::TookOwnership
    );
    assert_eq!(client.borrow().body_epoch(chassis), Some(later.epoch));
    let mut stale = newer;
    stale.network_owner = None;
    client
        .borrow_mut()
        .set_body_owner(chassis, NetworkOwner::Server);
    client.borrow_mut().set_body_epoch(chassis, handed.epoch);
    assert_eq!(
        inbox.receive(&mut client.borrow_mut(), local, true, 14, &stale),
        Received::Dropped
    );
    let mut early = MotionInbox::new();
    client
        .borrow_mut()
        .set_body_owner(chassis, NetworkOwner::Server);
    assert_eq!(
        early.receive(&mut client.borrow_mut(), local, false, 13, &handed),
        Received::Applied
    );
    assert_eq!(
        client.borrow().body_owner(chassis),
        Some(NetworkOwner::Server)
    );
    let _ = ClassId::Object;
}
