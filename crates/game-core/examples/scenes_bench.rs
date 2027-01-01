use std::collections::BTreeMap;
use std::time::Instant;

use asterune_game_core::World;
use asterune_game_core::instance::{ClassId, InstanceId};
use asterune_game_core::world_api::{Object, WorldEdit, WorldRead};
use glam::Vec3;

fn median(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn tree(
    scene: &mut WorldEdit<'_>,
    parent: asterune_game_core::world_api::Handle<asterune_game_core::world_api::Instance>,
) -> InstanceId {
    let root = scene.spawn(Object::empty(), parent).unwrap();
    for g in 0..7 {
        let group = scene.spawn(Object::empty(), root).unwrap();
        for b in 0..6 {
            let block = scene.spawn(Object::block(), group).unwrap();
            scene
                .object_mut(block)
                .unwrap()
                .set_position(Vec3::new(g as f32, b as f32, 0.0))
                .unwrap();
        }
    }
    root.id()
}

fn instancing(results: &mut BTreeMap<String, f64>) {
    for copies in [1usize, 100, 10_000] {
        let mut samples = Vec::new();
        for _ in 0..if copies == 10_000 { 3 } else { 9 } {
            let mut world = World::new();
            let shared = WorldRead::new(&world).service(ClassId::Shared).unwrap();
            let world_root = world.data_model.get_service(ClassId::World).unwrap();
            let source = {
                let mut scene = WorldEdit::new(&mut world);
                tree(&mut scene, shared)
            };
            let nodes = world.instances().descendants(source).len() + 1;
            assert!(nodes >= 50, "{nodes}");
            for id in std::iter::once(source).chain(world.instances().descendants(source)) {
                world.instances_mut().ensure_unique_id(id);
            }
            let template = asterune_game_core::scene::SceneTemplate::from_subtree(
                "bench",
                world.instances(),
                source,
            )
            .unwrap();
            let started = Instant::now();
            for _ in 0..copies {
                let arena = world.instances_mut();
                asterune_game_core::scene::instantiate(
                    arena,
                    &template,
                    world_root,
                    asterune_game_core::instance::fresh_unique_id(),
                )
                .unwrap();
            }
            samples.push(started.elapsed().as_secs_f64() * 1e3);
            world.instances_mut().drain_events();
        }
        let ms = median(samples);
        println!("scene instancing, {copies:>6} instances of 50 nodes {ms:>10.3} ms");
        results.insert(format!("scene_instancing_{copies}_ms"), ms);
    }
}

fn npcs(results: &mut BTreeMap<String, f64>, bare: bool) {
    use asterune_game_core::instance::object::{BuiltinComponent, ComponentKind};
    use asterune_game_core::world_api::{MoveTarget, MoveToOptions};
    let mut world = World::new();
    let root = WorldRead::new(&world).service(ClassId::World).unwrap();
    {
        let mut scene = WorldEdit::new(&mut world);
        let floor = scene.spawn(Object::block(), root).unwrap();
        scene
            .component_mut::<asterune_game_core::world_api::Geometry>(floor)
            .unwrap()
            .set_size(Vec3::new(400.0, 1.0, 400.0))
            .unwrap();
        let mut floor_object = scene.object_mut(floor).unwrap();
        floor_object
            .set_position(Vec3::new(0.0, -0.5, 0.0))
            .unwrap();
        let _ = floor_object.remove_component::<asterune_game_core::world_api::RigidBody>();
    }
    for i in 0..100 {
        let at = Vec3::new(
            (i % 10) as f32 * 4.0 - 20.0,
            0.0,
            (i / 10) as f32 * 4.0 - 20.0,
        );
        let body = {
            let mut scene = WorldEdit::new(&mut world);
            let root = scene.read().world_root();
            if bare {
                let body = scene
                    .spawn(Object::block().size(Vec3::new(1.0, 2.0, 1.0)), root)
                    .unwrap();
                scene
                    .object_mut(body)
                    .unwrap()
                    .set_position(at + Vec3::Y)
                    .unwrap();
                body
            } else {
                let body = scene
                    .instantiate_scene(
                        "@asterune/character:Body",
                        Some(root),
                        Some((at, Default::default())),
                    )
                    .unwrap();
                scene
                    .read()
                    .cast::<asterune_game_core::world_api::Object>(body)
                    .unwrap()
            }
        };
        if bare {
            world
                .add_builtin(
                    body.id(),
                    BuiltinComponent::default_of(ComponentKind::Movement),
                )
                .unwrap();
        }
        if std::env::var_os("NPCS_WALK").is_some() {
            let mut scene = WorldEdit::new(&mut world);
            let _ = scene.movement_mut(body).and_then(|mut movement| {
                movement.move_to(
                    MoveTarget::Point(-at),
                    Some(MoveToOptions {
                        pathfind: Some(false),
                        ..Default::default()
                    }),
                )
            });
        }
    }
    let dt = 1.0 / 60.0;
    for _ in 0..30 {
        world.step(dt);
    }
    let mut samples = Vec::new();
    let mut physics: Vec<f64> = Vec::new();
    for _ in 0..240 {
        let started = Instant::now();
        world.step(dt);
        samples.push(started.elapsed().as_secs_f64() * 1e3);
        physics.push(f64::from(world.last_step_millis()));
    }
    let ms = median(samples);
    let solver = median(physics);
    let what = if bare { "bare" } else { "bodies" };
    println!(
        "100 NPC {what:<6}, world step                   {ms:>10.3} ms ({solver:.3} ms of it the solver, {} bodies)",
        world.physics_body_count()
    );
    let key = if bare { "npc_100_bare" } else { "npc_100" };
    results.insert(format!("{key}_solver_ms"), solver);
    results.insert(format!("{key}_step_ms"), ms);
}

fn prediction(results: &mut BTreeMap<String, f64>) {
    use asterune_game_protocol::{
        ClientMessage, ObjectState, ServerMessage, TickInput, Vec3 as WireVec3, encode,
    };
    let input = |tick| TickInput {
        tick,
        direction: [0, 0, 127],
        flags: TickInput::RELATIVE,
        camera_yaw: 3000,
        room_step: [0; 2],
        custom: Vec::new(),
    };
    let inputs = ClientMessage::Inputs {
        delivery: 0,
        object: 42,
        inputs: (0..6).map(input).collect(),
    };
    let up = encode(&inputs).unwrap().len() as f64;
    let state = ServerMessage::Predicted {
        delivery: 0,
        object: 42,
        state: ObjectState {
            tick: 6,
            position: WireVec3([1.0, 2.0, 3.0]),
            velocity: [0, 0, 500],
            yaw: 3000,
            flags: ObjectState::GROUNDED,
            state: 8,
            airtime: 0,
            fields: Vec::new(),
            custom: Vec::new(),
        },
    };
    let down = encode(&state).unwrap().len() as f64;
    println!(
        "controlled body inputs, client to server     {up:>10.0} bytes a packet (30 a second)"
    );
    println!(
        "controlled body state, server to client      {down:>10.0} bytes a packet (30 a second)"
    );
    results.insert("prediction_inputs_bytes".into(), up);
    results.insert("prediction_state_bytes".into(), down);
    results.insert("prediction_bytes_per_second".into(), (up + down) * 30.0);
}

fn environment_blend(results: &mut BTreeMap<String, f64>) {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::instance::object::{BuiltinComponent, ComponentKind, Volume};
    for volumes in [0usize, 8] {
        let mut world = World::new();
        let environment = world.environment_or_new();
        for kind in [
            ComponentKind::Bloom,
            ComponentKind::ColorCorrection,
            ComponentKind::Atmosphere,
        ] {
            world
                .add_builtin(environment, BuiltinComponent::default_of(kind))
                .unwrap();
        }
        for index in 0..volumes {
            let id = world.spawn(
                Object::empty()
                    .at(Vec3::X * index as f32 * 12.0)
                    .size(Vec3::splat(10.0))
                    .with(Volume {
                        blend_distance: 8.0,
                        priority: index as i32,
                        ..Volume::default()
                    }),
            );
            world
                .add_builtin(id, BuiltinComponent::default_of(ComponentKind::Bloom))
                .unwrap();
            world
                .add_builtin(id, BuiltinComponent::default_of(ComponentKind::Atmosphere))
                .unwrap();
        }
        let camera = world.current_camera().unwrap();
        let frame = |world: &mut World, x: f32| {
            if let Some(InstanceComponent::Camera(view)) = world
                .instances_mut()
                .get_mut(camera)
                .map(|node| &mut node.component)
            {
                view.position = Vec3::new(x, 0.0, 0.0);
            }
            let started = Instant::now();
            std::hint::black_box(world.post_effects());
            std::hint::black_box(world.atmosphere());
            started.elapsed().as_secs_f64() * 1e6
        };
        let still: Vec<f64> = (0..2000).map(|_| frame(&mut world, 5.0)).collect();
        let moving: Vec<f64> = (0..2000)
            .map(|step| frame(&mut world, 5.0 + step as f32 * 0.01))
            .collect();
        let (still, moving) = (median(still), median(moving));
        println!(
            "Environment blend, {volumes} volumes, still / moving   {still:>7.2} / {moving:.2} us"
        );
        results.insert(format!("environment_blend_{volumes}_still_us"), still);
        results.insert(format!("environment_blend_{volumes}_moving_us"), moving);
    }
}

fn main() {
    let json = std::env::args().skip_while(|arg| arg != "--json").nth(1);
    let mut results = BTreeMap::new();
    if std::env::var_os("SCENES_BENCH_ONLY_INSTANCING").is_some() {
        for _ in 0..10 {
            instancing(&mut results);
        }
        return;
    }
    if std::env::var_os("SCENES_BENCH_ONLY_NPCS").is_some() {
        let bare = std::env::var_os("SCENES_BENCH_ONLY_NPCS").is_some_and(|only| only == "bare");
        for _ in 0..20 {
            npcs(&mut results, bare);
        }
        return;
    }
    environment_blend(&mut results);
    instancing(&mut results);
    npcs(&mut results, false);
    npcs(&mut results, true);
    prediction(&mut results);
    if let Some(path) = json {
        std::fs::write(path, serde_json::to_string_pretty(&results).unwrap()).unwrap();
    }
}
