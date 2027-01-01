use asterune_game_core::WorldRef;
use asterune_game_core::input::{InputEvent, KEYBOARD};
use asterune_game_core::native::Role;
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, run_frame};
use asterune_game_core::world::{SimulationAuthority, World};
use asterune_game_core::world_api::{
    FieldValue, Handle, Object, Vec3, WalkMode, WorldEdit, WorldRead,
};

use super::character_spawn::{BODY_ATTRIBUTE, KILL_VOLUME, SPAWN_POINT, body_of, respawn};
use crate::test_support::no_game;

struct Solo(WorldRef);

impl FrameHost for Solo {
    fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
        None
    }

    fn world(&self) -> &WorldRef {
        &self.0
    }

    fn run(&mut self, _: HostSystem, _: &mut Frame) {}
}

impl Solo {
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            let mut frame = Frame::new(1.0 / 60.0, Role::Solo)
                .with_world_step(1.0 / 60.0, SimulationAuthority::Standalone);
            run_frame(self, &mut frame);
            self.0.borrow_mut().deliver_local_remotes(Some(1));
        }
    }

    fn body(&self) -> Option<Handle<Object>> {
        let mut world = self.0.borrow_mut();
        let scene = WorldEdit::new(&mut world);
        body_of(&scene, 1)
    }

    fn feet(&self, body: Handle<Object>) -> Vec3 {
        let world = self.0.borrow();
        let read = WorldRead::new(&world);
        let root = read.movement(body).unwrap().root().unwrap();
        read.object(root).unwrap().position()
    }
}

fn solo() -> Solo {
    let world = place();
    world
        .borrow_mut()
        .install_game(Role::Solo, super::DEFAULTS, no_game)
        .unwrap();
    mark(&world, "Pad", SPAWN_POINT);
    mark(&world, "Pit", KILL_VOLUME);
    Solo(world)
}

fn mark(world: &WorldRef, name: &str, component: &str) {
    let mut world = world.borrow_mut();
    let root = world.world_root_id();
    let object = world.instances().find_first_child(root, name, false);
    let mut scene = WorldEdit::new(&mut world);
    let object = scene.read().handle::<Object>(object.unwrap()).unwrap();
    scene.add_component(object, component, &[]).unwrap();
}

#[cfg(feature = "astra")]
fn twin() -> (Solo, asterune_game_core::scripting::ScriptHost) {
    let world = place();
    let natives: Vec<_> = super::DEFAULTS
        .iter()
        .copied()
        .filter(|script| script.id != "character/Spawn")
        .collect();
    world
        .borrow_mut()
        .install_game(Role::Solo, &natives, no_game)
        .unwrap();
    mount_package(&world);
    mark(&world, "Pad", SPAWN_POINT);
    mark(&world, "Pit", KILL_VOLUME);
    let host = asterune_game_core::scripting::ScriptHost::new(world.clone(), "Spawn").unwrap();
    host.run(super::character_spawn::ASTRA_TWIN, "Server.Spawn")
        .unwrap();
    (Solo(world), host)
}

#[cfg(feature = "astra")]
fn mount_package(world: &WorldRef) {
    let package = asterune_game_core::game::bundled_package("@asterune/character", &[]).unwrap();
    let mut world = world.borrow_mut();
    asterune_game_core::game::mount_packages(&mut world, &[package]);
    let messages = world.instances_mut().sync_component_definitions();
    assert!(messages.is_empty(), "{messages:?}");
}

fn place() -> WorldRef {
    let world = WorldRef::new(World::new());
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.read().world_root();
        scene
            .spawn(
                Object::block()
                    .size(Vec3::new(200.0, 1.0, 200.0))
                    .anchored()
                    .at(Vec3::new(0.0, -0.5, 0.0)),
                root,
            )
            .unwrap();
        scene
            .spawn(
                Object::block()
                    .named("Pad")
                    .size(Vec3::new(4.0, 0.2, 4.0))
                    .anchored()
                    .at(Vec3::new(0.0, 0.5, 20.0)),
                root,
            )
            .unwrap();
        scene
            .spawn(
                Object::empty()
                    .named("Pit")
                    .at(Vec3::new(0.0, 2.0, 32.0))
                    .with(asterune_game_core::world_api::Geometry::block(Vec3::new(
                        4.0, 4.0, 4.0,
                    ))),
                root,
            )
            .unwrap();
        let settings = world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::Settings)
            .unwrap();
        world
            .instances_mut()
            .set_attribute(
                settings,
                asterune_game_core::world::PACKAGES_ATTRIBUTE,
                asterune_game_core::reflection::Variant::String("@asterune/character".into()),
            )
            .unwrap();
        world.add_player(1, "Walker");
        world.set_local_player_id(Some(1));
    }
    world
}

#[test]
fn spawn_assigns_body_control() {
    let mut host = solo();
    host.frames(2);
    let body = host.body().expect("a body");
    {
        let world = host.0.borrow();
        assert_eq!(world.controlled_by(1), Some(body.id()), "they control it");
        let read = WorldRead::new(&world);
        let attribute = read
            .instance(body)
            .unwrap()
            .get_attribute(BODY_ATTRIBUTE.to_owned())
            .unwrap();
        assert_eq!(
            attribute,
            Some(asterune_game_core::reflection::Variant::Float(1.0))
        );
    }
    host.frames(30);
    let at = host.feet(body);
    assert!(
        (at.z - 20.0).abs() < 1.0 && at.y < 5.0,
        "on the spawn: {at}"
    );
    host.0.borrow_mut().dispatch_input(
        InputEvent {
            input_type: KEYBOARD,
            state: 0,
            key_code: 115,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
        false,
    );
    host.frames(60);
    let walked = host.feet(body);
    assert!(
        (walked - at).length() > 3.0,
        "the controls walk it: {at} -> {walked}"
    );
}

#[test]
fn head_tracks_eye_height() {
    let mut host = solo();
    host.frames(2);
    let world = host.0.borrow();
    let part = |name: &str| {
        world
            .object_position(world.body_child(1, name).expect(name))
            .unwrap()
    };
    let height = part("Head").y - part("RootPart").y + 0.7;
    assert!((height - 1.29).abs() < 0.02, "head at {height} m");
}

#[test]
fn respawn_triggers_replace_body() {
    let mut host = solo();
    host.frames(30);
    let first = host.body().unwrap();
    {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .movement_mut(first)
            .unwrap()
            .teleport(asterune_game_core::world_api::Transform::from_position(
                Vec3::new(0.0, 3.0, 32.0),
            ))
            .unwrap();
    }
    host.frames(4);
    let second = host.body().expect("a fresh body");
    assert_ne!(first, second, "the pit took the first");
    assert!(
        WorldRead::new(&host.0.borrow())
            .parent(first)
            .ok()
            .flatten()
            .is_none(),
        "the first is gone"
    );
    assert!(
        (host.feet(second).z - 20.0).abs() < 1.5,
        "back on the spawn"
    );

    {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        assert!(respawn(&mut scene, 1).unwrap());
    }
    host.frames(2);
    let third = host.body().expect("a body after respawn");
    assert_ne!(second, third);
    assert_eq!(host.0.borrow().controlled_by(1), Some(third.id()));
}

#[test]
fn kill_volume_destroys_loose_bodies_and_npcs() {
    let mut host = solo();
    host.frames(2);
    let pit = Vec3::new(0.0, 3.0, 32.0);
    let (crate_, npc) = {
        let mut world = host.0.borrow_mut();
        let npc = world.add_body("Guard", pit + Vec3::X, true).unwrap();
        (world.spawn(Object::block().at(pit)), npc)
    };
    let player = host.body();
    host.frames(3);
    assert_eq!(host.body(), player, "the player is elsewhere");
    let world = host.0.borrow();
    let gone = |id| world.object(id).is_none();
    assert!(gone(crate_) && gone(npc));
}

fn drop_a_kill_volume(world: &WorldRef) -> u64 {
    let hazard = world.borrow_mut().spawn(
        Object::block()
            .named("Hazard")
            .at(Vec3::new(0.0, 3.0, 32.0)),
    );
    mark(world, "Hazard", KILL_VOLUME);
    hazard
}

#[test]
fn kill_volume_destroys_another() {
    let mut host = solo();
    host.frames(2);
    let hazard = drop_a_kill_volume(&host.0);
    host.frames(3);
    let mut world = host.0.borrow_mut();
    assert!(world.object(hazard).is_none());
    assert_eq!(world.native_mut().unwrap().take_errors(), []);
}

#[cfg(feature = "astra")]
#[test]
fn astra_twin_kill_volume_destroys_another() {
    let (Solo(world), host) = twin();
    let step = |frames| (0..frames).for_each(|_| host.step_with_world(1.0 / 60.0));
    step(2);
    let hazard = drop_a_kill_volume(&world);
    step(3);
    assert!(world.borrow().object(hazard).is_none());
    crate::test_support::no_errors(&host);
}

#[test]
fn disabled_spawn_point_is_skipped() {
    let mut host = solo();
    {
        let mut world = host.0.borrow_mut();
        let second = world.spawn(
            Object::block()
                .named("Second")
                .at(Vec3::new(-15.0, 0.5, 0.0)),
        );
        let mut scene = WorldEdit::new(&mut world);
        for point in scene.read().with_component(SPAWN_POINT) {
            scene
                .set_component_field(point, SPAWN_POINT, "Enabled", FieldValue::Bool(false))
                .unwrap();
        }
        let second = scene.read().handle::<Object>(second).unwrap();
        scene.add_component(second, SPAWN_POINT, &[]).unwrap();
    }
    host.frames(4);
    let at = host.feet(host.body().unwrap());
    assert!((at.x + 15.0).abs() < 1.0 && at.z.abs() < 1.0, "{at}");
}

fn walk_speed(world: &WorldRef) -> f32 {
    let world = world.borrow();
    let read = WorldRead::new(&world);
    let body = read.player(1).unwrap().controlled().expect("a body");
    read.component::<WalkMode>(body).unwrap().walk_speed
}

fn pace_the_pad(world: &WorldRef, speed: f64) {
    let mut world = world.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    for point in scene.read().with_component(SPAWN_POINT) {
        scene
            .set_component_field(point, SPAWN_POINT, "WalkSpeed", FieldValue::Float(speed))
            .unwrap();
    }
    respawn(&mut scene, 1).unwrap();
}

#[test]
fn spawn_point_sets_walk_speed() {
    let mut host = solo();
    host.frames(4);
    assert_eq!(walk_speed(&host.0), 4.5, "the body scene's own");
    pace_the_pad(&host.0, 3.0);
    host.frames(30);
    assert_eq!(walk_speed(&host.0), 3.0);

    let from = host.feet(host.body().unwrap());
    host.0.borrow_mut().dispatch_input(
        InputEvent {
            input_type: KEYBOARD,
            state: 0,
            key_code: 115,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
        false,
    );
    host.frames(60);
    let walked = host.feet(host.body().unwrap()) - from;
    let walked = Vec3::new(walked.x, 0.0, walked.z).length();
    assert!((2.7..=3.05).contains(&walked), "{walked} m in a second");
}

#[cfg(feature = "astra")]
#[test]
fn astra_twin_spawn_point_sets_walk_speed() {
    let (Solo(world), host) = twin();
    let step = |frames| (0..frames).for_each(|_| host.step_with_world(1.0 / 60.0));
    step(4);
    assert_eq!(walk_speed(&world), 4.5, "the body scene's own");
    pace_the_pad(&world, 3.0);
    step(4);
    assert_eq!(walk_speed(&world), 3.0);
    crate::test_support::no_errors(&host);
}

const ARENA: &str = r#"{ "class": "Folder", "children": [
    { "class": "Object", "name": "Door",
      "properties": { "LocalTransform": { "position": [-20, 0, 0] } } },
    { "class": "Object", "name": "Pad",
      "properties": { "LocalTransform": { "position": [20, 0, 0] } },
      "components": { "SpawnPoint": { "WalkSpeed": { "t": "Float", "v": PACE } } } }
] }"#;

fn arrive(solo: &Solo, entry: Option<&str>, pace: f32, mut step: impl FnMut()) -> Vec3 {
    use asterune_game_core::scene::live::{LoadOptions, MemoryScenes};
    let blobs = asterune_game_core::blobs::MemoryBlobs::default();
    let arena = ARENA.replace("PACE", &pace.to_string());
    let arena = asterune_game_core::scene::SceneTemplate::from_json("arena", &arena, &blobs);
    let body = solo.body().unwrap();
    {
        let mut world = solo.0.borrow_mut();
        let root = world.world_root_id();
        world.note_main_scene("first", root);
        let scenes = MemoryScenes::new().with(arena.unwrap());
        world.set_scene_source(std::sync::Arc::new(scenes));
        let options = LoadOptions {
            entry: entry.map(str::to_owned),
            ..LoadOptions::default()
        };
        world.change_scene("arena", options).unwrap();
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let root = solo.0.borrow().world_root_id();
    let arrived = |solo: &Solo| {
        let world = solo.0.borrow();
        world
            .instances()
            .find_first_child(root, "Door", true)
            .is_some()
    };
    while !arrived(solo) {
        assert!(
            std::time::Instant::now() < deadline,
            "the scene never loaded"
        );
        step();
    }
    (0..4).for_each(|_| step());
    assert_eq!(solo.body(), Some(body), "the same body");
    solo.feet(body)
}

#[test]
fn players_spawn_at_entry_or_spawn_point() {
    for (entry, x, speed) in [(None, 20.0, 3.0), (Some("Door"), -20.0, 4.5)] {
        let mut host = solo();
        host.frames(2);
        let mut frames = Solo(host.0.clone());
        let at = arrive(&host, entry, 3.0, || frames.frames(1));
        assert!((at.x - x).abs() < 0.5, "{entry:?}: {at}");
        assert_eq!(walk_speed(&host.0), speed, "{entry:?}");
    }
}

#[cfg(feature = "astra")]
#[test]
fn astra_arrival_placement_matches_native() {
    for (entry, x, speed) in [(None, 20.0, 3.0), (Some("Door"), -20.0, 4.5)] {
        let (solo, host) = twin();
        for _ in 0..4 {
            host.step_with_world(1.0 / 60.0);
        }
        let at = arrive(&solo, entry, 3.0, || {
            host.step_with_world(1.0 / 60.0);
        });
        crate::test_support::no_errors(&host);
        assert!((at.x - x).abs() < 0.5, "{entry:?}: {at}");
        assert_eq!(walk_speed(&solo.0), speed, "{entry:?}");
    }
}

#[test]
fn arrival_without_speed_restores_body_speed() {
    let mut host = solo();
    pace_the_pad(&host.0, 7.0);
    host.frames(4);
    assert_eq!(walk_speed(&host.0), 7.0);
    let mut frames = Solo(host.0.clone());
    arrive(&host, None, 0.0, || frames.frames(1));
    assert_eq!(walk_speed(&host.0), 4.5);
}

#[cfg(feature = "astra")]
#[test]
fn astra_arrival_restores_body_speed() {
    let (solo, host) = twin();
    pace_the_pad(&solo.0, 7.0);
    (0..4).for_each(|_| host.step_with_world(1.0 / 60.0));
    assert_eq!(walk_speed(&solo.0), 7.0);
    arrive(&solo, None, 0.0, || {
        host.step_with_world(1.0 / 60.0);
    });
    crate::test_support::no_errors(&host);
    assert_eq!(walk_speed(&solo.0), 4.5);
}

#[cfg(feature = "astra")]
#[test]
fn native_components_match_package_definitions() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../engine/packages/asterune/character/Shared"
    );
    for component in super::character_spawn::components() {
        let file = format!("{folder}/{}.component.astra", component.name);
        let source = std::fs::read_to_string(&file).unwrap();
        let schema = asterune_game_core::instance::ecs::definition::evaluate(&source).unwrap();
        assert_eq!(schema.named(&component.name), component);
    }
}

#[test]
fn spawn_defers_until_player_releases_control() {
    let mut host = solo();
    host.frames(2);
    let body = host.body().unwrap();
    let car = {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.read().world_root();
        let car = scene
            .spawn(Object::block().at(Vec3::new(5.0, 1.0, 0.0)), root)
            .unwrap();
        scene.player_mut(1).unwrap().control(Some(car)).unwrap();
        scene.instance_mut(body).unwrap().destroy().unwrap();
        car
    };
    host.frames(3);
    assert!(host.body().is_none(), "driving: no body");
    assert_eq!(host.0.borrow().controlled_by(1), Some(car.id()));
    {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene.player_mut(1).unwrap().control(None).unwrap();
    }
    host.frames(2);
    assert!(host.body().is_some(), "let go: a body again");
}

#[cfg(feature = "astra")]
#[test]
fn astra_spawn_and_respawn_match_native() {
    let (Solo(world), host) = twin();
    for _ in 0..30 {
        host.step_with_world(1.0 / 60.0);
    }
    let logs = host.drain_logs();
    let errors: Vec<String> = logs
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let solo = Solo(world.clone());
    let first = solo.body().expect("the twin spawned a body");
    assert_eq!(world.borrow().controlled_by(1), Some(first.id()));
    assert!((solo.feet(first).z - 20.0).abs() < 1.5, "on the spawn");
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .movement_mut(first)
            .unwrap()
            .teleport(asterune_game_core::world_api::Transform::from_position(
                Vec3::new(0.0, 3.0, 32.0),
            ))
            .unwrap();
    }
    for _ in 0..4 {
        host.step_with_world(1.0 / 60.0);
    }
    let second = solo.body().expect("a fresh body");
    assert_ne!(first, second, "the pit took the first");

    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.read().world_root();
        scene
            .spawn(
                Object::empty()
                    .named("LatePit")
                    .at(Vec3::new(30.0, 2.0, 0.0))
                    .with(asterune_game_core::world_api::Geometry::block(Vec3::new(
                        4.0, 4.0, 4.0,
                    ))),
                root,
            )
            .unwrap();
    }
    for _ in 0..2 {
        host.step_with_world(1.0 / 60.0);
    }
    mark(&world, "LatePit", KILL_VOLUME);
    for _ in 0..2 {
        host.step_with_world(1.0 / 60.0);
    }
    {
        let mut world = world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .movement_mut(second)
            .unwrap()
            .teleport(asterune_game_core::world_api::Transform::from_position(
                Vec3::new(30.0, 3.0, 0.0),
            ))
            .unwrap();
    }
    for _ in 0..4 {
        host.step_with_world(1.0 / 60.0);
    }
    assert!(
        host.drain_logs()
            .iter()
            .all(|log| log.level != asterune_game_core::ScriptLogLevel::Error)
    );
    let third = solo.body().expect("a fresh body");
    assert_ne!(second, third, "the volume made later took the second");
}

#[cfg(all(feature = "astra", feature = "animation"))]
fn dominant_on(host: &Solo, body: Handle<Object>) -> String {
    super::animate_tests::playing_on(&host.0.borrow(), body.id())
}

#[cfg(all(feature = "astra", feature = "animation"))]
#[test]
fn body_idles_and_walks() {
    let mut host = solo();
    host.frames(40);
    let body = host.body().unwrap();
    assert_eq!(dominant_on(&host, body), "Idle", "standing idles");
    host.0.borrow_mut().dispatch_input(
        InputEvent {
            input_type: KEYBOARD,
            state: 0,
            key_code: 115,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
        false,
    );
    host.frames(80);
    assert_eq!(dominant_on(&host, body), "Walk");
}

#[cfg(feature = "astra")]
#[test]
fn project_spawn_script_replaces_native() {
    use asterune_game_core::scripting::ScriptHost;
    let world = place();
    {
        let mut world = world.borrow_mut();
        crate::test_support::keep_copy(&mut world, "@asterune/character", "Server/Spawn");
        world
            .install_game(Role::Solo, super::DEFAULTS, no_game)
            .unwrap();
    }
    mount_package(&world);
    assert_eq!(world.borrow().natives_left_out(), ["character/Spawn"]);
    mark(&world, "Pad", SPAWN_POINT);
    let host = ScriptHost::new(world.clone(), "Spawn").unwrap();
    host.allow_local_scripts();
    for _ in 0..30 {
        host.step_with_world(1.0 / 60.0);
    }
    crate::test_support::no_errors(&host);
    let bodies = |world: &WorldRef| {
        let world = world.borrow();
        world
            .instances()
            .iter()
            .filter(|node| {
                world
                    .instances()
                    .attribute(node.id, BODY_ATTRIBUTE)
                    .is_some()
            })
            .count()
    };
    assert_eq!(bodies(&world), 1, "one body: the copy alone gave it");
    let solo = Solo(world.clone());
    let first = solo.body().expect("the copy spawned a body");
    assert_eq!(world.borrow().controlled_by(1), Some(first.id()));
    assert!((solo.feet(first).z - 20.0).abs() < 1.5, "on the spawn");
}
