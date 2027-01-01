use asterune_game_core::world_api::{Vec2, Vec3};

use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::input::{InputDevices, TouchEvent};
use asterune_game_core::native::{App, CoreScript, Role, Stage, WorldEdit};
use asterune_game_core::scripting::ScriptHost;
use asterune_game_core::world::World;

use super::DEFAULTS;
use crate::test_support::{Bare, D, SPACE, W, key, no_errors, no_game};

fn client() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Walker", Vec3::ZERO);
    world
        .borrow_mut()
        .install_game(Role::Client, DEFAULTS, no_game)
        .unwrap();
    let host = ScriptHost::new_client(world.clone(), "Controls").unwrap();
    host.set_local_player_id(1);
    host.step(1.0 / 60.0);
    (world, host)
}

#[test]
fn astra_default_keys_control_walk_and_jump() {
    let (world, host) = client();
    host.dispatch_input(key(W, true));
    host.dispatch_input(key(D, true));
    host.dispatch_input(key(SPACE, true));
    host.step(1.0 / 60.0);
    let intent = world.borrow().control_intent();
    let diagonal = Vec3::new(1.0, 0.0, 1.0).normalize();
    assert!(
        intent.direction.distance(diagonal) < 1e-5,
        "{:?}",
        intent.direction
    );
    assert!(intent.camera_relative && intent.jump);
    host.dispatch_input(key(W, false));
    host.dispatch_input(key(D, false));
    host.dispatch_input(key(SPACE, false));
    host.dispatch_input_processed(key(W, true), true);
    host.step(1.0 / 60.0);
    assert_eq!(world.borrow().control_intent().direction, Vec3::ZERO);
    assert!(!world.borrow().control_intent().jump);
}

#[test]
fn astra_control_override_uses_player_move() {
    let (world, host) = client();
    host.run_internal(
        r#"
        local player = game:GetService("Players").LocalPlayer
        assert(player.ControlsEnabled, "the engine's controls start on")
        player.ControlsEnabled = false
        player:Move(Vector3.new(-1, 0, 0), false)
        player.Controlled:GetComponent(Movement).Jump = true
        "#,
        "replace-controls",
    )
    .unwrap();
    no_errors(&host);
    host.dispatch_input(key(W, true));
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    let intent = world.borrow().control_intent();
    assert_eq!(intent.direction, -Vec3::X);
    assert!(!intent.camera_relative);
    let jumps = {
        let world = world.borrow();
        let body = world.controlled_by(1).unwrap();
        world
            .object(body)
            .and_then(|object| object.movement())
            .is_some_and(|movement| movement.input.jump)
    };
    assert!(jumps, "the game's Jump on the body's Movement stands");
    host.run_internal(
        "game:GetService('Players').LocalPlayer.ControlsEnabled = true",
        "restore-controls",
    )
    .unwrap();
    host.step(1.0 / 60.0);
    assert_eq!(world.borrow().control_intent().direction, Vec3::ZERO);
    host.dispatch_input(key(W, false));
    host.dispatch_input(key(D, true));
    host.step(1.0 / 60.0);
    assert_eq!(world.borrow().control_intent().direction, Vec3::X);
    no_errors(&host);
}

#[test]
fn key_repeat_preserves_scripted_movement() {
    let (world, host) = client();
    host.run_internal(
        "game:GetService('Players').LocalPlayer:Move(Vector3.new(0, 0, -1), false)",
        "move",
    )
    .unwrap();
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    assert_eq!(world.borrow().control_intent().direction, -Vec3::Z);
}

fn bare_client() -> Bare {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Walker", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(1));
    world
        .borrow_mut()
        .install_game(Role::Client, DEFAULTS, no_game)
        .unwrap();
    Bare(world, Role::Client)
}

#[test]
fn default_controls_steer_without_vm() {
    let mut host = bare_client();
    host.0.borrow_mut().dispatch_input(key(W, true), false);
    host.frame();
    assert_eq!(host.0.borrow().control_intent().direction, Vec3::Z);
    host.0.borrow_mut().release_all_inputs();
    host.frame();
    assert_eq!(host.0.borrow().control_intent().direction, Vec3::ZERO);
}

fn strafe(mut scene: WorldEdit) -> asterune_game_core::native::Result {
    scene.set_default_controls_enabled(false);
    let right = scene.input().is_key_down(275);
    let left = scene.input().is_key_down(276);
    let x = f32::from(u8::from(right)) - f32::from(u8::from(left));
    scene.move_character(Vec3::new(x, 0.0, 0.0), false)?;
    Ok(())
}

#[test]
fn rust_system_overrides_default_controls() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Walker", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(1));
    world
        .borrow_mut()
        .install_game(Role::Client, DEFAULTS, |app: &mut App| {
            app.add_system("strafe.controls", Stage::Input, strafe)?;
            Ok(())
        })
        .unwrap();
    let mut host = Bare(world, Role::Client);
    host.0.borrow_mut().dispatch_input(key(W, true), false);
    host.0.borrow_mut().dispatch_input(key(275, true), false);
    host.frame();
    host.frame();
    let intent = host.0.borrow().control_intent();
    assert_eq!(intent.direction, Vec3::X, "W is not the game's; Right is");
    assert!(!intent.camera_relative);
}

fn slow_control_module(app: &mut App) -> asterune_game_core::native::Result {
    fn walk(mut scene: WorldEdit) -> asterune_game_core::native::Result {
        let forward = if scene.input().is_key_down(W) {
            0.5
        } else {
            0.0
        };
        scene.move_character(Vec3::new(0.0, 0.0, forward), true)?;
        Ok(())
    }
    app.add_system("game.ControlModule", Stage::Events, walk)?;
    Ok(())
}

#[test]
fn project_overrides_or_deletes_core_script_by_identity() {
    let installed = |install: fn(&mut App) -> asterune_game_core::native::Result| {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        world
            .borrow_mut()
            .add_player_with_body(1, "Walker", Vec3::ZERO);
        world.borrow_mut().set_local_player_id(Some(1));
        world
            .borrow_mut()
            .install_game(Role::Client, DEFAULTS, install)
            .unwrap();
        let order: Vec<&str> = world
            .borrow()
            .native()
            .unwrap()
            .order()
            .into_iter()
            .map(|(_, id)| id.as_str())
            .collect();
        (Bare(world, Role::Client), order)
    };
    let (_, order) = installed(no_game);
    for id in ["core.ControlModule", "core.VRControls"] {
        assert!(order.contains(&id), "{id} is a default: {order:?}");
    }
    let (mut host, order) = installed(|app| {
        assert!(app.override_core_script("player/ControlModule", slow_control_module));
        Ok(())
    });
    assert!(order.contains(&"game.ControlModule") && !order.contains(&"core.ControlModule"));
    assert!(order.contains(&"core.VRControls"), "{order:?}");
    host.0.borrow_mut().dispatch_input(key(W, true), false);
    host.frame();
    assert_eq!(host.0.borrow().control_intent().direction, Vec3::Z * 0.5);
    let (_, order) = installed(|app| {
        assert!(app.remove_core_script("player/ControlModule"));
        Ok(())
    });
    for id in ["core.ControlModule", "core.VRControls"] {
        assert!(
            !order.contains(&id),
            "{id} goes with player/ControlModule: {order:?}"
        );
    }
    assert!(
        order.contains(&"core.Animate"),
        "the animator is not part of the controls"
    );
    let deleted = std::collections::HashSet::from(["player/VRControls".to_owned()]);
    let kept: Vec<&str> = super::defaults_except(&deleted)
        .iter()
        .map(|script: &CoreScript| script.id)
        .collect();
    assert_eq!(
        kept,
        [
            "character/Spawn",
            "character/Clips",
            "character/Camera",
            "player/ControlModule",
            "player/VRHands",
            "character/Animate",
            "character/CharacterSounds",
            "chat/Chat"
        ]
    );
}

#[test]
fn touch_thumbstick_works_without_vm() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Walker", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(1));
    world.borrow_mut().set_input_assets(
        asterune_game_core::input_actions::InputAssets::from_json(
            include_str!("../../../../engine/packages/asterune/character/input.json"),
            Some("@asterune/character"),
            "input.json",
        )
        .unwrap(),
    );
    let all = super::all();
    world
        .borrow_mut()
        .install_game(Role::Client, &all, no_game)
        .unwrap();
    let mut host = Bare(world, Role::Client);
    host.0.borrow_mut().set_gui_viewport((914, 411));
    host.0.borrow_mut().input_mut().set_devices(InputDevices {
        touch: true,
        keyboard: false,
        mouse: false,
        ten_foot: false,
    });
    host.frame();
    let touch = |state, x, y| TouchEvent {
        id: 7,
        state,
        position: Vec2::new(x, y),
        delta: Vec2::ZERO,
    };
    host.0
        .borrow_mut()
        .dispatch_touch(touch(0, 150.0, 320.0), true);
    host.0
        .borrow_mut()
        .dispatch_touch(touch(1, 150.0, 260.0), true);
    host.frame();
    let intent = host.0.borrow().control_intent();
    assert!(intent.direction.z > 0.8, "{:?}", intent.direction);
    host.0
        .borrow_mut()
        .dispatch_touch(touch(2, 150.0, 260.0), true);
    host.frame();
    assert_eq!(host.0.borrow().control_intent().direction, Vec3::ZERO);
    let finger = |state| TouchEvent {
        id: 8,
        state,
        position: Vec2::new(914.0 - 80.0, 411.0 - 80.0),
        delta: Vec2::ZERO,
    };
    host.0.borrow_mut().dispatch_touch(finger(0), true);
    host.frame();
    assert!(host.0.borrow().control_intent().jump, "the button jumps");
    host.0.borrow_mut().dispatch_touch(finger(2), true);
    host.frame();
    assert!(!host.0.borrow().control_intent().jump);
}

#[test]
fn controls_require_package() {
    use asterune_game_core::world::PACKAGES_ATTRIBUTE;
    let (world, host) = client();
    let settings = world
        .borrow()
        .data_model
        .get_service(asterune_game_core::instance::ClassId::Settings)
        .unwrap();
    let listed = |packages: &str| {
        world
            .borrow_mut()
            .instances_mut()
            .set_attribute(
                settings,
                PACKAGES_ATTRIBUTE,
                asterune_game_core::reflection::Variant::String(packages.into()),
            )
            .unwrap();
    };
    listed("@asterune/hud");
    host.dispatch_input(key(W, true));
    host.step(1.0 / 60.0);
    assert_eq!(
        world.borrow().control_intent().direction,
        Vec3::ZERO,
        "no character package, no controls"
    );
    host.dispatch_input(key(W, false));
    host.step(1.0 / 60.0);
    listed("@asterune/character\n@asterune/hud");
    host.dispatch_input(key(W, true));
    host.step(1.0 / 60.0);
    assert!(
        world.borrow().control_intent().direction.z > 0.5,
        "{:?}",
        world.borrow().control_intent()
    );
    no_errors(&host);
}
