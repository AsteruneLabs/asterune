use glam::{Quat, Vec3};

use crate::datamodel::RuntimeContext;
use crate::enums::MATERIAL_WATER;
use crate::instance::{ClassId, InstanceComponent};
use crate::world::NetworkOwner;
use crate::world::SimulationAuthority;
use crate::world::World;

fn loose_part(world: &mut World, position: Vec3) -> u64 {
    world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::splat(2.0))
            .at(position),
    )
}

#[test]
fn client_simulates_owned_parts_only() {
    let mut world = World::new_with_context(RuntimeContext::Client);
    world.add_floor();
    let owned =
        world.spawn(asterune_game_core::world_api::Object::block().at(Vec3::new(0.0, 1.4, 0.0)));
    let remote =
        world.spawn(asterune_game_core::world_api::Object::block().at(Vec3::new(2.8, 1.4, 0.0)));
    world.set_body_owner(owned, NetworkOwner::Player(101));
    world.set_body_owner(remote, NetworkOwner::Player(102));
    for _ in 0..30 {
        world.step_owned(1.0 / 60.0, 101);
    }
    assert!(world.world_pose(owned).unwrap().position.y < 1.0);
    assert_eq!(world.world_pose(remote).unwrap().position.y, 1.4);
    assert_eq!(world.body_owner(remote).unwrap(), NetworkOwner::Player(102));
    world.set_body_owner(remote, NetworkOwner::Player(101));
    for _ in 0..30 {
        world.step_owned(1.0 / 60.0, 101);
    }
    assert!(world.world_pose(remote).unwrap().position.y < 1.4);
    world.set_body_owner(owned, NetworkOwner::Server);
    let position = world.world_pose(owned).unwrap().position;
    for _ in 0..10 {
        world.step_owned(1.0 / 60.0, 101);
    }
    assert_eq!(world.world_pose(owned).unwrap().position, position);
}

#[test]
fn server_relays_player_assemblies() {
    let mut server = World::new();
    server.set_physics_authority(asterune_game_core::world::PhysicsAuthority::Proximity);
    server.add_player_standing(7, "Owner", Vec3::new(0.84, 0.0, 0.0));
    let id = loose_part(&mut server, Vec3::new(0.0, 8.4, 0.0));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(id).unwrap(), NetworkOwner::Player(7));
    let reported = Vec3::new(0.0, 8.4, 0.0);
    for _ in 0..60 {
        server.step_server(1.0 / 60.0);
    }
    assert_eq!(server.world_pose(id).unwrap().position, reported);

    {
        let mut at = server.world_pose(id).unwrap();
        at.position = Vec3::new(0.0, 3.36, 1.4);
        server.set_object_world_frame(id, "Transform", at).unwrap();
        server
            .object_mut(id)
            .unwrap()
            .body
            .as_mut()
            .unwrap()
            .linear_velocity = Vec3::new(0.0, -5.6, 0.0);
    }
    server.step_server(1.0 / 60.0);
    assert_eq!(
        server.world_pose(id).unwrap().position,
        Vec3::new(0.0, 3.36, 1.4)
    );
    let mut sandbox = World::new();
    sandbox.add_player_standing(7, "Owner", Vec3::new(0.84, 0.0, 0.0));
    let falling = loose_part(&mut sandbox, Vec3::new(0.0, 8.4, 0.0));
    for _ in 0..60 {
        sandbox.step(1.0 / 60.0);
    }
    assert!(sandbox.world_pose(falling).unwrap().position.y < 5.6);
}

#[test]
fn relayed_assembly_explosion_forwarded_as_impulse() {
    let mut server = World::new();
    server.set_physics_authority(asterune_game_core::world::PhysicsAuthority::Proximity);
    server.gravity = 0.0;
    server.add_player_standing(7, "Owner", Vec3::new(30.0, 0.0, 0.0));
    let relayed = loose_part(&mut server, Vec3::new(4.0, 10.0, 0.0));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(relayed).unwrap(), NetworkOwner::Player(7));
    let explosion = server.create_instance(ClassId::Explosion).unwrap();
    if let Some(node) = server.node_mut(explosion)
        && let InstanceComponent::Explosion(value) = &mut node.component
    {
        value.position = Vec3::new(0.0, 10.0, 0.0);
        value.blast_radius = 12.0;
        value.blast_pressure = 500_000.0;
    }
    let world_root = server.world_root_id();
    server
        .instances_mut()
        .set_parent(explosion, Some(world_root))
        .unwrap();
    server.step_server(1.0 / 60.0);
    let impulses = server.drain_remote_impulses();
    assert_eq!(impulses.len(), 1, "{impulses:?}");
    assert_eq!(impulses[0].body, relayed);
    assert_eq!(impulses[0].owner, NetworkOwner::Player(7));
    assert!(impulses[0].delta_velocity.x > 1.0, "{impulses:?}");
    assert!(
        server
            .object(relayed)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity
            .x
            > 1.0
    );
    server.step_server(1.0 / 60.0);
    assert!(server.drain_remote_impulses().is_empty());

    let mut client = World::new_with_context(RuntimeContext::Client);
    client.gravity = 0.0;
    let mine = loose_part(&mut client, Vec3::new(4.0, 10.0, 0.0));
    client.set_body_owner(mine, NetworkOwner::Player(7));
    client.step_owned(1.0 / 60.0, 7);
    assert!(client.apply_impulse(
        mine,
        impulses[0].delta_velocity,
        impulses[0].delta_rot_velocity
    ));
    for _ in 0..30 {
        client.step_owned(1.0 / 60.0, 7);
    }
    assert!(client.world_pose(mine).unwrap().position.x > 5.0);
}

#[test]
fn relayed_copy_pushes_local_bodies() {
    let mut client = World::new_with_context(RuntimeContext::Client);
    client.gravity = 0.0;
    let mine = loose_part(&mut client, Vec3::new(0.0, 5.0, 0.0));
    client.set_body_owner(mine, NetworkOwner::Player(1));
    let theirs = loose_part(&mut client, Vec3::new(-6.0, 5.0, 0.0));
    client.set_body_owner(theirs, NetworkOwner::Player(2));
    client.step_owned(1.0 / 60.0, 1);
    let mut x = -6.0;
    for broadcast in 0..40u64 {
        x += 20.0 / 20.0;
        client.push_remote_motion(
            theirs,
            broadcast * 3,
            Vec3::new(x, 5.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(20.0, 0.0, 0.0),
            Vec3::ZERO,
        );
        for _ in 0..3 {
            client.interpolate_remote(1.0 / 60.0, Some(1));
            client.step_owned(1.0 / 60.0, 1);
        }
        if client
            .object(mine)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity
            .x
            > 5.0
        {
            return;
        }
    }
    panic!(
        "local body was not pushed with momentum: velocity {:?}, position {:?}",
        client
            .object(mine)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity,
        client.world_pose(mine).unwrap().position
    );
}

#[test]
fn respawn_removes_previous_solver_body() {
    let mut world = World::new();
    let feet = Vec3::new(0.0, 4.0, 0.0);
    let mut body = world.add_player_with_body(1, "alice", feet).unwrap();
    world.step_as(1.0 / 60.0, SimulationAuthority::Server);
    let settled = world.physics_body_count();
    for _ in 0..20 {
        let limbs: Vec<u64> = world
            .instances()
            .descendants(body)
            .into_iter()
            .filter(|id| world.object(*id).is_some())
            .collect();
        assert!(!limbs.is_empty(), "the body has parts");
        world.instances_mut().destroy(body).unwrap();
        world.step_as(1.0 / 60.0, SimulationAuthority::Server);
        let leaked: Vec<u64> = limbs
            .into_iter()
            .filter(|id| world.has_physics_body(*id))
            .collect();
        assert!(leaked.is_empty(), "respawn left bodies behind: {leaked:?}");
        body = world.add_body("alice", feet, false).unwrap();
        world.control(1, Some(body)).unwrap();
        world.step_as(1.0 / 60.0, SimulationAuthority::Server);
    }
    assert_eq!(
        world.physics_body_count(),
        settled,
        "twenty respawns changed the solver's resident body count"
    );
}

#[test]
fn sleeping_part_falls_after_reanchor() {
    let mut world = World::new();
    world.add_floor();
    let id = world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::splat(1.5))
            .at(Vec3::new(0.0, 5.0, 0.0)),
    );
    for _ in 0..(6 * 60) {
        world.step(1.0 / 60.0);
    }
    let rested = world.world_pose(id).unwrap().position.y;
    assert!((rested - 0.75).abs() < 0.05, "settled at {rested}");
    {
        world
            .remove_builtin(
                id,
                asterune_game_core::instance::object::ComponentKind::RigidBody,
            )
            .unwrap();
        let mut at = world.world_pose(id).unwrap();
        at.position = Vec3::new(0.0, 28.0, 0.0);
        world.set_object_world_frame(id, "Transform", at).unwrap();
    }
    world.step(1.0 / 60.0);
    let _ = world.add_builtin(
        id,
        asterune_game_core::instance::object::BuiltinComponent::default_of(
            asterune_game_core::instance::object::ComponentKind::RigidBody,
        ),
    );
    for _ in 0..30 {
        world.step(1.0 / 60.0);
    }
    let (at, velocity) = (
        world.world_pose(id).unwrap().position,
        world
            .object(id)
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .linear_velocity,
    );
    assert!(
        at.y < 27.0 && velocity.y < -1.0,
        "did not fall: {at:?} {velocity:?}"
    );
}

#[test]
fn allow_sleep_follows_physics_settings() {
    let mut world = World::new();
    world.add_floor();
    world.spawn(
        asterune_game_core::world_api::Object::block()
            .size(Vec3::splat(1.5))
            .at(Vec3::new(0.0, 5.0, 0.0)),
    );
    for _ in 0..(6 * 60) {
        world.step(1.0 / 60.0);
    }
    assert!(world.sleeping_body_count() > 0, "it settled and slept");

    let settings = world
        .data_model
        .get_service(ClassId::Physics)
        .expect("the DataModel has a PhysicsSettings");
    let Some(InstanceComponent::PhysicsSettings(physics)) =
        world.node_mut(settings).map(|node| &mut node.component)
    else {
        panic!("PhysicsSettings has its component");
    };
    physics.allow_sleep = false;
    world.step(1.0 / 60.0);
    assert_eq!(
        world.sleeping_body_count(),
        0,
        "turning sleeping off wakes what had already slept"
    );
    for _ in 0..(6 * 60) {
        world.step(1.0 / 60.0);
    }
    assert_eq!(world.sleeping_body_count(), 0, "and it stays awake");
}

#[test]
fn water_viscosity_follows_physics_settings() {
    fn drift(viscosity: f32) -> f32 {
        let mut world = World::new();
        let water = world.spawn(
            asterune_game_core::world_api::Object::block()
                .anchored()
                .ghost()
                .material(asterune_game_core::world_api::Material::from_index(
                    MATERIAL_WATER,
                ))
                .size(Vec3::new(80.0, 20.0, 80.0))
                .at(Vec3::new(0.0, 0.0, 0.0)),
        );
        world
            .object_mut(water)
            .unwrap()
            .collider
            .as_mut()
            .unwrap()
            .surface_velocity = Vec3::new(8.0, 0.0, 0.0);
        let float = world.spawn(
            asterune_game_core::world_api::Object::block()
                .size(Vec3::splat(2.0))
                .at(Vec3::new(0.0, 6.0, 0.0)),
        );
        let settings = world
            .data_model
            .get_service(ClassId::Physics)
            .expect("the DataModel has a PhysicsSettings");
        if let Some(InstanceComponent::PhysicsSettings(physics)) =
            world.node_mut(settings).map(|node| &mut node.component)
        {
            physics.water_viscosity = viscosity;
        }
        for _ in 0..(4 * 60) {
            world.step(1.0 / 60.0);
        }
        world.world_pose(float).unwrap().position.x
    }

    let thin = drift(0.05);
    let thick = drift(1.2);
    assert!(
        thick > thin + 0.5,
        "thicker water should carry the part further: {thin} vs {thick}"
    );
}
