use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::ClassId;
use asterune_game_core::native::Role;
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::World;
use asterune_game_core::world_api::Vec3;

use crate::test_support::{D, SPACE, W, keep_copy, key, no_errors, no_game};

const CHARACTER: &str = "@asterune/character";

pub(crate) fn client_with(copied: &[&str], off: &[&str]) -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    {
        let mut world = world.borrow_mut();
        world.add_player_with_body(1, "Walker", Vec3::ZERO);
        world.set_local_player_id(Some(1));
        world.set_input_assets(
            asterune_game_core::input_actions::InputAssets::from_json(
                include_str!("../../../engine/packages/asterune/character/input.json"),
                Some(CHARACTER),
                "input.json",
            )
            .unwrap(),
        );
        for piece in copied {
            let (scope, rest) = piece.split_once('/').unwrap();
            let (name, path) = rest.split_once('/').unwrap();
            keep_copy(&mut world, &format!("{scope}/{name}"), path);
        }
        world
            .install_game(Role::Client, crate::native::DEFAULTS, no_game)
            .unwrap();
        asterune_game_core::game::mount_packages(
            &mut world,
            &[
                asterune_game_core::game::bundled_package(CHARACTER, off).unwrap(),
                asterune_game_core::game::bundled_package("@asterune/vr", &[]).unwrap(),
            ],
        );
    }
    let host = ScriptHost::new_client(world.clone(), "Twins").unwrap();
    host.set_local_player_id(1);
    host.step(1.0 / 60.0);
    (world, host)
}

pub(crate) fn client_overriding(copied: &[&str]) -> (WorldRef, ScriptHost) {
    client_with(copied, &[])
}

fn body_jumps(world: &asterune_game_core::WorldRef) -> bool {
    let world = world.borrow();
    let body = world.controlled_by(1).expect("a body");
    world
        .object(body)
        .and_then(|object| object.movement())
        .is_some_and(|movement| movement.input.jump)
}

#[test]
fn astra_controls_walk_and_jump_via_actions() {
    let (world, host) = client_overriding(&["@asterune/character/Client/PlayerModule"]);
    const TOUCH: &str = "@asterune/character:Touch";
    world
        .borrow_mut()
        .set_touch_input(TOUCH, 0, Vec3::new(0.0, 1.0, 0.0));
    world.borrow_mut().set_touch_input(TOUCH, 1, Vec3::X);
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    no_errors(&host);
    let intent = world.borrow().control_intent();
    assert!(
        intent.direction.distance(Vec3::Z) < 1e-4,
        "the stick pushed up walks forward: {:?}",
        intent.direction
    );
    assert!(body_jumps(&world), "the button jumps");
    world.borrow_mut().set_touch_input(TOUCH, 0, Vec3::ZERO);
    world.borrow_mut().set_touch_input(TOUCH, 1, Vec3::ZERO);
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    assert_eq!(world.borrow().control_intent().direction, Vec3::ZERO);
    assert!(!body_jumps(&world));
}

#[test]
fn edited_astra_controls_replace_native_controls() {
    let (world, host) = client_overriding(&["@asterune/character/Client/PlayerModule"]);
    host.dispatch_input(key(W, true));
    host.dispatch_input(key(D, true));
    host.dispatch_input(key(SPACE, true));
    host.step(1.0 / 60.0);
    no_errors(&host);
    let intent = world.borrow().control_intent();
    let diagonal = Vec3::new(1.0, 0.0, 1.0).normalize();
    assert!(
        intent.direction.distance(diagonal) < 1e-5,
        "{:?}",
        intent.direction
    );
    assert!(intent.camera_relative);
    assert!(
        body_jumps(&world),
        "the twin's jump reaches the body's Movement"
    );
    host.dispatch_input(key(W, false));
    host.dispatch_input(key(D, false));
    host.dispatch_input(key(SPACE, false));
    host.dispatch_input_processed(key(W, true), true);
    host.step(1.0 / 60.0);
    assert_eq!(world.borrow().control_intent().direction, Vec3::ZERO);
    assert!(!world.borrow().control_intent().jump);

    host.run_internal(
        "local p = game:GetService('Players').LocalPlayer p.ControlsEnabled = false \
         p:Move(Vector3.new(-1, 0, 0), false)",
        "replace",
    )
    .unwrap();
    host.dispatch_input(key(W, false));
    host.dispatch_input(key(D, true));
    host.step(1.0 / 60.0);
    assert_eq!(world.borrow().control_intent().direction, -Vec3::X);
    no_errors(&host);
}

#[test]
fn unedited_twins_are_not_mounted() {
    let (world, host) = client_overriding(&[]);
    {
        let world = world.borrow();
        let mounted = asterune_game_core::game::project_copy(
            &world,
            "@asterune",
            "character",
            "Client/Animate",
        );
        assert!(mounted.is_none(), "an untouched twin is not mounted");
        assert!(world.natives_left_out().is_empty());
    }
    no_errors(&host);

    let (world, host) =
        client_overriding(&["@asterune/character/Client/PlayerModule/ControlModule"]);
    let world = world.borrow();
    assert_eq!(
        world.natives_left_out(),
        ["player/ControlModule", "player/VRControls"]
    );
    let bootstrap = asterune_game_core::game::project_copy(
        &world,
        "@asterune",
        "character",
        "Client/PlayerModule",
    );
    let bootstrap = bootstrap
        .and_then(|id| world.node(id))
        .expect("the bootstrap of the copied module mounts");
    assert_eq!(
        bootstrap.class,
        ClassId::Script,
        "the package's own PlayerModule merged around the copy"
    );
    drop(world);
    no_errors(&host);
}

#[test]
fn disabled_script_skips_both_runtimes() {
    let (world, host) = client_with(
        &["@asterune/character/Client/CharacterSounds"],
        &["Client/CharacterSounds"],
    );
    for _ in 0..10 {
        host.step(1.0 / 30.0);
    }
    no_errors(&host);
    let world = world.borrow();
    assert_eq!(world.natives_left_out(), ["character/CharacterSounds"]);
    assert!(
        asterune_game_core::game::project_copy(
            &world,
            "@asterune",
            "character",
            "Client/CharacterSounds"
        )
        .is_none(),
        "the project's copy of a piece turned off goes"
    );
    let head = world
        .player_body(1)
        .and_then(|model| world.instances().find_first_child(model, "Head", false))
        .unwrap();
    let sounds = world.instances().children(head).into_iter().filter(|id| {
        world
            .node(*id)
            .is_some_and(|node| node.class == ClassId::Sound)
    });
    assert_eq!(sounds.count(), 0, "no footstep voices: nothing made them");
}

#[test]
fn edited_astra_animate_handles_emotes() {
    let (world, host) = client_overriding(&["@asterune/character/Client/Animate"]);
    for _ in 0..10 {
        host.step(1.0 / 30.0);
    }
    no_errors(&host);
    host.run_internal(
        "local p = game:GetService('Players').LocalPlayer \
         _G.heard = nil p.EmoteRequested:Connect(function(e) _G.heard = e end) \
         p:PlayEmote('wave')",
        "emote",
    )
    .unwrap();
    for _ in 0..3 {
        host.step(1.0 / 30.0);
    }
    host.run_internal("assert(_G.heard == 'wave', tostring(_G.heard))", "heard")
        .unwrap();
    no_errors(&host);
    let body = world.borrow().player_body(1).unwrap();
    assert_eq!(
        crate::native::animate_tests::playing_on(&world.borrow(), body),
        "Wave",
        "the twin plays the emote"
    );
}

#[test]
fn edited_astra_character_sounds_use_head() {
    let (world, host) = client_overriding(&["@asterune/character/Client/CharacterSounds"]);
    for _ in 0..10 {
        host.step(1.0 / 30.0);
    }
    no_errors(&host);
    let world = world.borrow();
    let head = world
        .player_body(1)
        .and_then(|model| world.instances().find_first_child(model, "Head", false))
        .unwrap();
    let cues = world.instances().children(head).into_iter().filter(|id| {
        world
            .node(*id)
            .is_some_and(|node| node.class == ClassId::Sound)
    });
    assert!(cues.count() >= 3, "the cues and footstep voices are made");
}

#[test]
fn edited_astra_animate_animates_npcs() {
    use crate::native::animate_tests::{add_npc, playing_on, walk};
    let (world, host) = client_overriding(&["@asterune/character/Client/Animate"]);
    let npc = add_npc(&world, "Guard");
    for _ in 0..12 {
        host.step(1.0 / 60.0);
    }
    no_errors(&host);
    assert_eq!(
        playing_on(&world.borrow(), npc),
        "Idle",
        "a standing NPC idles"
    );
    walk(&world, &host, npc, 8.0, 40);
    no_errors(&host);
    assert_eq!(
        playing_on(&world.borrow(), npc),
        "Walk",
        "a moving NPC walks"
    );
}

#[test]
fn astra_gamepad_controls_each_local_player() {
    let (world, host) = client_overriding(&["@asterune/character/Client/PlayerModule"]);
    let two = world.borrow_mut().add_local_player(1, Some("Two")).unwrap();
    {
        let mut world = world.borrow_mut();
        let body = world
            .add_body("Two", Vec3::new(20.0, 0.0, 0.0), false)
            .unwrap();
        world.control(two, Some(body)).unwrap();
    }
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    host.dispatch_input(asterune_game_core::input::InputEvent {
        input_type: asterune_game_core::input::gamepad_input_type(1),
        state: 1,
        key_code: asterune_game_core::input::THUMBSTICK1,
        position: Vec3::new(0.0, 1.0, 0.0),
        delta: Vec3::ZERO,
    });
    host.step(1.0 / 60.0);
    no_errors(&host);
    let walking = |player: i64| {
        let world = world.borrow();
        let body = world.controlled_by(player).expect("a body");
        world
            .object(body)
            .and_then(|object| object.movement())
            .expect("a Movement")
            .input
            .direction
    };
    assert_eq!(
        walking(1),
        Vec3::ZERO,
        "player two's pad never walks player one"
    );
    assert!(
        walking(two).distance(Vec3::Z) < 1e-5,
        "it walks player two: {}",
        walking(two)
    );
}

fn step_volumes(copied: &[&str], walk: f32, speed: f32) -> Vec<f32> {
    use asterune_game_core::CharacterStateType;
    use asterune_game_core::world_api::{Object, Sound, WalkMode, WorldEdit, WorldRead};
    let (world, host) = client_with(copied, &[]);
    let body = {
        let mut world = world.borrow_mut();
        let old = world.player_body(1).unwrap();
        world.instances_mut().destroy(old).unwrap();
        let body = world.add_body("Walker", Vec3::ZERO, false).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        let object = scene.read().handle::<Object>(body).unwrap();
        scene
            .component_mut::<WalkMode>(object)
            .unwrap()
            .edit("WalkMode.WalkSpeed", |mode| mode.walk_speed = walk)
            .unwrap();
        world.control(1, Some(body)).unwrap();
        body
    };
    let mut volumes = Vec::new();
    for _ in 0..180 {
        let motion = Vec3::new(speed, 0.0, 0.0);
        world
            .borrow_mut()
            .set_movement_motion(body, CharacterStateType::Running, motion);
        host.step(1.0 / 60.0);
        let world = world.borrow();
        let read = WorldRead::new(&world);
        let head = world.instances().find_first_child(body, "Head", false);
        for sound in world.instances().children(head.unwrap()) {
            if let Ok(sound) = read.handle::<Sound>(sound)
                && let Ok(sound) = read.sound(sound)
                && sound.asset().contains("footstep/")
            {
                volumes.push(sound.volume());
            }
        }
    }
    no_errors(&host);
    assert!(!volumes.is_empty(), "it steps");
    volumes
}

#[test]
fn footstep_volume_tracks_walk_speed() {
    for copied in [&[][..], &["@asterune/character/Client/CharacterSounds"]] {
        for walk in [3.0, 6.0] {
            let full = step_volumes(copied, walk, walk);
            assert!(
                full.iter().all(|volume| (0.175..=0.225).contains(volume)),
                "{copied:?} at a walk of {walk}: {full:?}"
            );
        }
        let half = step_volumes(copied, 6.0, 3.0);
        assert!(
            half.iter().all(|volume| *volume < 0.155),
            "{copied:?} at half its walk: {half:?}"
        );
    }
}
