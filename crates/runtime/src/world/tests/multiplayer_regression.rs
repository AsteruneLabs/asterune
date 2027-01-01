use glam::{Quat, Vec3};

use crate::datamodel::RuntimeContext;
use crate::instance::object::NetworkOwner;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::world::model::World;
use crate::world_api::Object;

fn replicate(server: &World, client: &mut World) {
    let mut publisher = crate::world::instance_replica::InstancePublisher::new();
    for (_, batches) in publisher.pass(server, &[1]) {
        for batch in batches {
            let problems =
                client.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
            assert!(problems.is_empty(), "{problems:?}");
        }
    }
}

fn loose_part(world: &mut World, position: Vec3) -> u64 {
    world.spawn(Object::block().cube(2.0).at(position))
}

#[test]
fn ownership_requires_whole_mechanism() {
    use crate::instance::{PartLinkComponent, PartLinkKind};
    let mut server = World::new();
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    server.add_player_standing(1, "Near", Vec3::ZERO);
    server.add_player_standing(2, "Far", Vec3::X * 20.0);
    let a = loose_part(&mut server, Vec3::Y * 4.0);
    let b = loose_part(&mut server, Vec3::Y * 7.0);
    let weld = server.create_instance(ClassId::Weld).unwrap();
    server.set_instance_parent(weld, Some(a));
    server.node_mut(weld).unwrap().component = InstanceComponent::PartLink(PartLinkComponent {
        kind: PartLinkKind::Weld,
        object0: Some(a),
        object1: Some(b),
        enabled: true,
        captured: None,
    });
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(a), Some(NetworkOwner::Player(1)));
    server.set_replication_audience(b, Some([2].into()));
    server.step_server(1.0 / 60.0);
    for part in [a, b] {
        assert_eq!(server.body_owner(part), Some(NetworkOwner::Player(2)));
    }
    server.set_replication_audience(a, Some([1].into()));
    server.step_server(1.0 / 60.0);
    for part in [a, b] {
        assert_eq!(server.body_owner(part), Some(NetworkOwner::Server));
    }
}

#[test]
fn ownership_distance_uses_per_body_hitbox() {
    let mut server = World::new();
    server.add_floor();
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    let wide = server.add_player_with_body(1, "Wide", Vec3::ZERO).unwrap();
    server.add_player_with_body(2, "Usual", Vec3::X * 4.9);
    server.controller_mut(wide).unwrap().tuning.hitbox = Vec3::new(4.0, 1.4, 4.0);
    let body = loose_part(&mut server, Vec3::new(3.1, 1.0, 0.0));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(body), Some(NetworkOwner::Player(1)));
}

#[test]
fn player_body_bounds_enclose_standing_body() {
    let mut world = World::new();
    world.add_player_with_body(1, "Alice", Vec3::Y * 2.0);
    let bounds = world.player_body_bounds(1).unwrap();
    assert!(
        bounds.min.abs_diff_eq(Vec3::new(-0.28, 2.0, -0.14), 0.02)
            && bounds.max.abs_diff_eq(Vec3::new(0.28, 3.4, 0.14), 0.02),
        "{bounds:?}"
    );
}

#[test]
fn player_body_bounds_reach_feet_below_hips() {
    let mut world = World::new();
    let body = world
        .add_player_with_body(1, "Alice", Vec3::Y * 2.0)
        .unwrap();
    world.controller_mut(body).unwrap().tuning.hip_height = 0.5;
    let bounds = world.player_body_bounds(1).unwrap();
    assert!((bounds.min.y - 1.5).abs() < 0.02, "{bounds:?}");
    assert!((bounds.max.y - 3.4).abs() < 0.02, "{bounds:?}");
}

#[test]
fn hidden_collider_prevents_ownership() {
    let mut server = World::new();
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    server.add_player_standing(1, "Alice", Vec3::ZERO);
    let body = loose_part(&mut server, Vec3::Y * 4.0);
    let child = server.spawn(Object::block().anchored().at(Vec3::Y * 6.0));
    server.set_instance_parent(child, Some(body));
    assert!(server.colliders_of(body).contains(&child));
    server.set_replication_audience(child, Some(Default::default()));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(body), Some(NetworkOwner::Server));
    assert!(server.set_network_owner(body, Some(1)));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(body), Some(NetworkOwner::Server));
}

#[test]
fn ownership_hysteresis() {
    let mut server = World::new();
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    server.add_player_standing(1, "A", Vec3::new(0.0, 0.0, 0.0));
    server.add_player_standing(2, "B", Vec3::new(0.0, 0.0, 0.0));
    let id = loose_part(&mut server, Vec3::new(50.0, 1.0, 0.0));
    server.step_server(1.0 / 60.0);
    let first = server.body_owner(id).unwrap();
    assert!(matches!(first, NetworkOwner::Player(_)));
    for tick in 0..300 {
        let wobble = ((tick as f32) * 0.37).sin() * 0.5;
        for (player, sign) in [(1, 1.0), (2, -1.0)] {
            server.move_player_to(player, Vec3::new(wobble * sign, 0.0, wobble));
        }
        server.step_server(1.0 / 60.0);
        assert_eq!(
            server.body_owner(id).unwrap(),
            first,
            "owner flipped at tick {tick}"
        );
    }
    let NetworkOwner::Player(current) = first else {
        unreachable!()
    };
    let other = if current == 1 { 2 } else { 1 };
    server.move_player_to(other, Vec3::new(48.0, 0.0, 0.0));
    for _ in 0..120 {
        server.step_server(1.0 / 60.0);
    }
    assert_eq!(server.body_owner(id).unwrap(), NetworkOwner::Player(other));
}

#[test]
fn contact_transfers_ownership() {
    let mut server = World::new();
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    server.add_player_standing(1, "A", Vec3::new(0.0, 0.0, 1.68));
    server.add_player_standing(2, "B", Vec3::new(0.0, 0.0, 16.8));
    let domino = loose_part(&mut server, Vec3::new(0.0, 1.0, 0.0));
    server.step_server(1.0 / 60.0);
    assert_eq!(
        server.body_owner(domino).unwrap(),
        NetworkOwner::Player(1),
        "the only nearby player should own it"
    );
    for _ in 0..10 {
        server.step_server(1.0 / 60.0);
    }
    server.move_player_to(2, Vec3::new(0.0, 0.0, -0.448));
    server.step_server(1.0 / 60.0);
    assert_eq!(
        server.body_owner(domino).unwrap(),
        NetworkOwner::Player(2),
        "the player touching it must be the one simulating it"
    );
}

#[test]
fn ownership_uses_assembly_surface_distance() {
    let mut server = World::new();
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    server.add_player_standing(1, "Near the origin", Vec3::new(0.0, 0.0, 14.0));
    server.add_player_standing(2, "Standing on it", Vec3::new(90.0, 4.0, 0.0));
    let id = server.spawn(
        Object::block()
            .size(Vec3::new(200.0, 4.0, 20.0))
            .at(Vec3::new(0.0, 2.0, 0.0)),
    );
    server.step_server(1.0 / 60.0);
    assert_eq!(
        server.body_owner(id).unwrap(),
        NetworkOwner::Player(2),
        "the player standing on the platform should simulate it"
    );
}

fn relayed_speed_trial(deliver: impl Fn(u64) -> Vec<u64>, frames: u64, warmup: u64) -> (u32, f32) {
    const SPEED: f32 = 12.0;
    let mut client = World::new_with_context(RuntimeContext::Client);
    client.gravity = 0.0;
    let id = loose_part(&mut client, Vec3::ZERO);
    client.set_body_owner(id, NetworkOwner::Player(2));
    let frame = 1.0 / 60.0;
    let mut previous = client.world_pose(id).unwrap().position.x;
    let mut frozen = 0;
    let mut worst: f32 = 0.0;
    for tick in 0..frames {
        for sent in deliver(tick) {
            let at = sent as f32 / 60.0;
            client.push_remote_motion(
                id,
                sent,
                Vec3::new(SPEED * at, 0.0, 0.0),
                Quat::IDENTITY,
                Vec3::new(SPEED, 0.0, 0.0),
                Vec3::ZERO,
            );
        }
        client.interpolate_remote(frame, Some(1));
        let x = client.world_pose(id).unwrap().position.x;
        let moved = x - previous;
        previous = x;
        if tick < warmup {
            continue;
        }
        if moved.abs() < 1e-5 {
            frozen += 1;
        }
        worst = worst.max((moved - SPEED * frame).abs());
    }
    (frozen, worst)
}

#[test]
fn relayed_part_speed_stable() {
    let (frozen, worst) = relayed_speed_trial(
        |tick| {
            if tick.is_multiple_of(3) {
                vec![tick]
            } else {
                Vec::new()
            }
        },
        240,
        30,
    );
    assert_eq!(
        frozen, 0,
        "the relayed copy stopped dead on {frozen} frames"
    );
    assert!(
        worst < 0.02,
        "frame-to-frame speed wandered by {worst} metres"
    );
}

#[test]
fn relayed_part_speed_ignores_jitter() {
    const LATENESS: [u64; 4] = [0, 2, 1, 3];
    let (frozen, worst) = relayed_speed_trial(
        |tick| {
            (0..=tick / 3)
                .map(|index| index * 3)
                .filter(|sent| sent + LATENESS[(sent / 3) as usize % 4] == tick)
                .collect()
        },
        360,
        60,
    );
    assert_eq!(
        frozen, 0,
        "jittered arrival stalled the copy on {frozen} frames"
    );
    assert!(
        worst < 0.04,
        "jitter reached the drawn speed: {worst} metres off"
    );
}

#[test]
fn predicted_body_ignores_stale_remote_track() {
    let mut client = World::new_with_context(RuntimeContext::Client);
    let id = loose_part(&mut client, Vec3::ZERO);
    client.push_remote_motion(id, 0, Vec3::ZERO, Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
    client.interpolate_remote(1.0 / 60.0, Some(1));
    client.set_predicted_movement(id, true);
    let walked = Vec3::new(12.0, 0.0, 0.0);
    assert!(client.apply_body_motion(
        id,
        crate::instance::object::Pose::new(walked, Quat::IDENTITY),
        Vec3::ZERO,
        Vec3::ZERO,
    ));

    client.interpolate_remote(1.0 / 75.0, Some(1));
    assert_eq!(client.world_pose(id).unwrap().position, walked);
    assert!(client.remote_motion_track(id).is_none());
}

#[test]
fn remote_motion_interpolates_extrapolates_holds() {
    let mut client = World::new_with_context(RuntimeContext::Client);
    let id = loose_part(&mut client, Vec3::ZERO);
    client.set_body_owner(id, NetworkOwner::Player(2));
    let step = 1.0 / 20.0;
    for broadcast in 0..4u64 {
        let tick = broadcast * 3;
        client.push_remote_motion(
            id,
            tick,
            Vec3::new(broadcast as f32 * 0.5, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::ZERO,
        );
        client.interpolate_remote(step, Some(1));
    }
    let shown = client.world_pose(id).unwrap().position.x;
    assert!(shown > 0.6 && shown < 1.5, "interpolated x = {shown}");
    assert_eq!(
        client.body_state(id).unwrap().linear,
        Vec3::new(10.0, 0.0, 0.0)
    );
    assert!(!client.push_remote_motion(
        id,
        3,
        Vec3::new(-50.0, 0.0, 0.0),
        Quat::IDENTITY,
        Vec3::ZERO,
        Vec3::ZERO
    ));
    let mut last = shown;
    for _ in 0..6 {
        client.interpolate_remote(step, Some(1));
        let x = client.world_pose(id).unwrap().position.x;
        assert!(x >= last, "went backwards: {last} -> {x}");
        last = x;
    }
    assert!(
        last > 1.5,
        "dead reckoning should pass the last sample, got {last}"
    );
    for _ in 0..40 {
        client.interpolate_remote(step, Some(1));
    }
    let held = client.body_state(id).unwrap();
    assert!(
        held.world.position.x <= 1.5 + 10.0 * 0.25 + 1e-3,
        "extrapolation is bounded: {}",
        held.world.position.x
    );
    assert_eq!(
        held.linear,
        Vec3::ZERO,
        "a held copy must stop pushing things"
    );
    let track = client.clear_remote_motion(id).unwrap();
    let (position, ..) = track.predict_now(client.remote_playback());
    assert!(position.x >= 1.5);
    client.interpolate_remote(step, Some(1));
    assert!(client.remote_motion_track(id).is_none());
}

#[test]
fn scene_round_trip_lights() {
    let mut server = World::new();
    let part = server.spawn(Object::block().anchored());
    let mut ids = Vec::new();
    for class in [
        ClassId::PointLight,
        ClassId::SpotLight,
        ClassId::SurfaceLight,
    ] {
        let id = server.create_instance(class).unwrap();
        server.instances_mut().set_parent(id, Some(part)).unwrap();
        ids.push(id);
    }
    let mut client = World::new_with_context(RuntimeContext::Client);
    client.instances_mut().use_client_ids();
    replicate(&server, &mut client);
    client.apply_scene_snapshot(&server.scene_snapshot(), &[]);
    assert_eq!(client.scene_snapshot(), server.scene_snapshot());
    let lit: Vec<_> = client
        .visual_effects()
        .filter(|node| matches!(node.component, InstanceComponent::Light(_)))
        .filter(|node| node.parent.and_then(|id| client.world_object(id)).is_some())
        .map(|node| node.id)
        .collect();
    assert_eq!(
        lit, ids,
        "replicated lights must reach the renderer's index"
    );
    assert!(
        client
            .primitive_colliders()
            .iter()
            .all(|collider| collider.object.is_some())
    );
    let InstanceComponent::Light(light) = &mut server.node_mut(ids[0]).unwrap().component else {
        panic!()
    };
    light.brightness = 4.0;
    light.enabled = false;
    server.instances_mut().destroy(ids[1]).unwrap();
    client.apply_scene_snapshot(&server.scene_snapshot(), &ids);
    assert!(client.node(ids[1]).is_none());
    assert_eq!(client.scene_snapshot(), server.scene_snapshot());
}

#[test]
fn shader_replication_preserves_local_variant_edits() {
    let mut server = World::new();
    let storage = server.data_model.get_service(ClassId::Shared).unwrap();
    let materials = server.data_model.get_service(ClassId::Materials).unwrap();
    let shader = server.create_instance(ClassId::SurfaceShader).unwrap();
    server
        .instances_mut()
        .set_parent(shader, Some(storage))
        .unwrap();
    let variant = server.create_instance(ClassId::MaterialVariant).unwrap();
    server
        .instances_mut()
        .set_parent(variant, Some(materials))
        .unwrap();
    let set_shader = |world: &mut World, to: Option<InstanceId>| {
        let InstanceComponent::MaterialVariant(component) =
            &mut world.node_mut(variant).unwrap().component
        else {
            panic!()
        };
        component.shader = to;
    };
    set_shader(&mut server, Some(shader));
    let light = server.create_instance(ClassId::PointLight).unwrap();
    let part = server.spawn(Object::block().anchored());
    server
        .instances_mut()
        .set_parent(light, Some(part))
        .unwrap();

    let mut client = World::new_with_context(RuntimeContext::Client);
    client.instances_mut().use_client_ids();
    replicate(&server, &mut client);
    let shader_on = |world: &World| match &world.node(variant).unwrap().component {
        InstanceComponent::MaterialVariant(component) => component.shader,
        _ => panic!(),
    };
    client.apply_scene_snapshot(&server.scene_snapshot(), &[]);
    assert_eq!(
        shader_on(&client),
        Some(shader),
        "the client reads the server's Shader"
    );
    assert_eq!(client.scene_snapshot(), server.scene_snapshot());

    set_shader(&mut client, None);
    let InstanceComponent::Light(lamp) = &mut server.node_mut(light).unwrap().component else {
        panic!()
    };
    lamp.brightness = 3.0;
    let ids: Vec<u64> = vec![light, variant];
    client.apply_scene_snapshot(&server.scene_snapshot(), &ids);
    assert_eq!(
        shader_on(&client),
        None,
        "a local edit holds while the server's is unchanged"
    );
    let InstanceComponent::Light(lamp) = &client.node(light).unwrap().component else {
        panic!()
    };
    assert_eq!(lamp.brightness, 3.0, "the changed light still arrives");

    let InstanceComponent::MaterialVariant(component) =
        &mut server.node_mut(variant).unwrap().component
    else {
        panic!()
    };
    component.roughness = 0.25;
    client.apply_scene_snapshot(&server.scene_snapshot(), &ids);
    assert_eq!(shader_on(&client), Some(shader));
}

#[test]
fn drawing_limited_to_world() {
    let mut world = World::new();
    let world_root = world.world_root_id();
    let storage = world.data_model.get_service(ClassId::Shared).unwrap();
    let part = world.spawn_under(Object::block().anchored(), world_root);
    assert!(world.world_object(part).is_some());
    world.try_set_instance_parent(part, Some(storage)).unwrap();
    assert!(world.object(part).is_some(), "the Object still exists");
    assert!(
        world.world_object(part).is_none(),
        "but it is not in the world"
    );
    world.try_set_instance_parent(part, None).unwrap();
    assert!(world.world_object(part).is_none());
}

fn environment(world: &mut World) -> crate::instance::InstanceId {
    let root = world.world_root_id();
    let id = world.instances_mut().allocate(
        ClassId::Environment,
        "Environment",
        crate::instance::InstanceComponent::Environment(Default::default()),
    );
    world.instances_mut().set_parent(id, Some(root)).unwrap();
    id
}

#[test]
fn camera_post_effect_overrides_matching_lighting_effect() {
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    use crate::instance::{Environment, EnvironmentComponent, PostEffectComponent};
    let bloom = |threshold: f32| {
        let mut effect = PostEffectComponent::default_of(ComponentKind::Bloom).unwrap();
        if let PostEffectComponent::Bloom {
            threshold: held, ..
        } = &mut effect
        {
            *held = threshold;
        }
        BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(Environment::Post(
            effect,
        ))))
    };
    let threshold = |world: &World| -> Vec<f32> {
        world
            .post_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                PostEffectComponent::Bloom { threshold, .. } => Some(threshold),
                _ => None,
            })
            .collect()
    };
    let mut world = World::new();
    assert!(
        world.post_effects().is_empty(),
        "a world without an Environment has no post effects"
    );
    let lighting = environment(&mut world);
    assert!(
        world.post_effects().is_empty(),
        "nor does a bare Environment"
    );
    world.add_builtin(lighting, bloom(2.0)).unwrap();
    assert_eq!(threshold(&world), [2.0], "Lighting's bloom draws");
    let camera = world.current_camera().expect("the World's camera");
    world.add_builtin(camera, bloom(5.0)).unwrap();
    assert_eq!(
        threshold(&world),
        [5.0],
        "the camera's bloom takes over its view"
    );
    let vignette = BuiltinComponent::default_of(ComponentKind::Vignette);
    world.add_builtin(camera, vignette).unwrap();
    assert_eq!(
        world.post_effects().len(),
        2,
        "its other kinds add to Lighting's"
    );
    world.remove_builtin(camera, ComponentKind::Bloom).unwrap();
    assert_eq!(
        threshold(&world),
        [2.0],
        "and without one, Lighting's is back"
    );
    assert!(
        world
            .add_builtin(camera, BuiltinComponent::default_of(ComponentKind::Sky))
            .is_err(),
        "a Sky is not a Camera's"
    );
}

#[test]
fn active_lighting_scenario_supplies_sky() {
    use crate::instance::object::{BuiltinComponent, ComponentKind};
    use crate::instance::{
        Environment, EnvironmentComponent, LightingScenarioComponent, SkyComponent,
    };
    let sky = |star_count: u16| {
        BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(Environment::Sky(
            SkyComponent {
                star_count,
                ..SkyComponent::default()
            },
        ))))
    };
    let mut world = World::new();
    let lighting = environment(&mut world);
    world.add_builtin(lighting, sky(100)).unwrap();
    let root = world.world_root_id();
    let night = world.instances_mut().allocate(
        crate::instance::ClassId::LightingScenario,
        "Night",
        crate::instance::InstanceComponent::LightingScenario(LightingScenarioComponent {
            enabled: false,
            ..LightingScenarioComponent::default()
        }),
    );
    world.instances_mut().set_parent(night, Some(root)).unwrap();
    world.add_builtin(night, sky(9000)).unwrap();
    assert_eq!(
        world.sky().unwrap().star_count,
        100,
        "off, it brings nothing"
    );
    if let Some(crate::instance::InstanceComponent::LightingScenario(scenario)) = world
        .instances_mut()
        .get_mut(night)
        .map(|node| &mut node.component)
    {
        scenario.enabled = true;
    }
    assert_eq!(
        world.sky().unwrap().star_count,
        9000,
        "on, its sky is the place's"
    );
    assert_eq!(world.sky_snapshot().unwrap().id, night);
    world.remove_builtin(night, ComponentKind::Sky).unwrap();
    assert_eq!(
        world.sky().unwrap().star_count,
        100,
        "without one, Lighting's is back"
    );
    assert!(
        world
            .add_builtin(night, BuiltinComponent::default_of(ComponentKind::Bloom))
            .is_err(),
        "post effects are an Environment's, a Volume's and a Camera's"
    );
}

#[test]
fn environment_blend_tracks_camera_position() {
    use crate::instance::object::{BuiltinComponent, ComponentKind, Volume};
    use crate::instance::{
        Environment, EnvironmentComponent, InstanceComponent, PostEffectComponent,
    };
    let bloom = |intensity: f32| {
        let mut effect = PostEffectComponent::default_of(ComponentKind::Bloom).unwrap();
        if let PostEffectComponent::Bloom {
            intensity: held, ..
        } = &mut effect
        {
            *held = intensity;
        }
        BuiltinComponent::Environment(Box::new(EnvironmentComponent::new(Environment::Post(
            effect,
        ))))
    };
    let intensity = |world: &World| -> Option<f32> {
        world
            .post_effects()
            .into_iter()
            .find_map(|effect| match effect {
                PostEffectComponent::Bloom { intensity, .. } => Some(intensity),
                _ => None,
            })
    };
    let mut world = World::new();
    let lighting = environment(&mut world);
    world.add_builtin(lighting, bloom(1.0)).unwrap();
    let volume = |world: &mut World, priority: i32, reverb: u8| {
        world.spawn(Object::empty().size(Vec3::splat(10.0)).with(Volume {
            blend_distance: 10.0,
            priority,
            reverb,
            ..Volume::default()
        }))
    };
    let cave = volume(&mut world, 0, 8);
    world.add_builtin(cave, bloom(3.0)).unwrap();
    let camera = world.current_camera().unwrap();
    let place_camera = |world: &mut World, x: f32| {
        if let Some(InstanceComponent::Camera(view)) = world
            .instances_mut()
            .get_mut(camera)
            .map(|node| &mut node.component)
        {
            view.position = glam::Vec3::new(x, 0.0, 0.0);
        }
    };
    place_camera(&mut world, 100.0);
    assert_eq!(intensity(&world), Some(1.0), "far away, the Environment's");
    assert_eq!(world.environment_blend().reverb, None);
    place_camera(&mut world, 0.0);
    assert_eq!(intensity(&world), Some(3.0), "inside, the volume's");
    assert_eq!(world.environment_blend().reverb, Some(8));
    place_camera(&mut world, 10.0);
    let halfway = intensity(&world).unwrap();
    assert!(
        (halfway - 2.0).abs() < 1e-3,
        "half way through its blend: {halfway}"
    );
    place_camera(&mut world, 0.0);
    let top = volume(&mut world, 5, 0);
    world.add_builtin(top, bloom(7.0)).unwrap();
    assert_eq!(intensity(&world), Some(7.0));
    assert_eq!(
        world.environment_blend().reverb,
        Some(8),
        "the echo is the one that sets it"
    );
    world
        .add_builtin(top, BuiltinComponent::default_of(ComponentKind::Atmosphere))
        .unwrap();
    assert!(world.atmosphere().is_some());
    world.instances_mut().replace_builtin(top, bloom(9.0));
    assert_eq!(intensity(&world), Some(9.0));
    let away = crate::instance::object::Pose::new(Vec3::X * 100.0, glam::Quat::IDENTITY);
    world.set_object_world_frame(top, "Position", away).unwrap();
    assert_eq!(intensity(&world), Some(3.0));
    assert!(
        world
            .add_builtin(top, BuiltinComponent::default_of(ComponentKind::Sky))
            .is_err(),
        "a Sky is the Environment's"
    );
}

#[test]
fn automatic_authority_switch_preserves_manual_owners() {
    let mut server = World::new();
    server.add_player_standing(7, "Alice", Vec3::ZERO);
    let ball = server.spawn(Object::ball(0.8).at(Vec3::Y * 2.0));
    let vehicle = loose_part(&mut server, Vec3::X * 5.0);
    assert!(server.set_network_owner(vehicle, Some(7)));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(ball), Some(NetworkOwner::Server));
    assert_eq!(server.body_owner(vehicle), Some(NetworkOwner::Player(7)));
    server.set_physics_authority(crate::world::PhysicsAuthority::Proximity);
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(ball), Some(NetworkOwner::Player(7)));
    server.set_physics_authority(crate::world::PhysicsAuthority::Server);
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(ball), Some(NetworkOwner::Server));
    assert_eq!(server.body_owner(vehicle), Some(NetworkOwner::Player(7)));
}

#[test]
fn control_resolves_after_join_records() {
    let mut server = World::new();
    let object = server.spawn(Object::block().at(Vec3::X));
    let mut client = World::new_with_context(RuntimeContext::Client);
    client.instances_mut().use_client_ids();
    client.add_player(1, "Alice");
    client.apply_replicated_control(1, Some(object), None);
    client.settle_control();
    assert_eq!(client.controlled_by(1), None);
    replicate(&server, &mut client);
    client.settle_control();
    assert_eq!(client.controlled_by(1), Some(object));
}

#[test]
fn control_release_cancels_pending_target() {
    let mut server = World::new();
    let object = server.spawn(Object::block().at(Vec3::X));
    let mut client = World::new_with_context(RuntimeContext::Client);
    client.instances_mut().use_client_ids();
    client.add_player(1, "Alice");
    client.apply_replicated_control(1, Some(object), None);
    client.apply_replicated_control(1, None, None);
    replicate(&server, &mut client);
    client.settle_control();
    assert_eq!(client.controlled_by(1), None);
}

#[test]
fn manual_owner_does_not_require_character() {
    let mut server = World::new();
    server.add_player(7, "Alice");
    let ball = server.spawn(Object::ball(0.8).at(Vec3::Y * 2.0));
    assert!(server.set_network_owner(ball, Some(7)));
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(ball), Some(NetworkOwner::Player(7)));
    server.remove_player(7);
    server.step_server(1.0 / 60.0);
    assert_eq!(server.body_owner(ball), Some(NetworkOwner::Server));
}
