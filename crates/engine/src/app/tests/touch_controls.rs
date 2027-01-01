use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::InstanceOrigin;
use asterune_game_core::{InputDevices, ScriptHost, TouchEvent, World};
use glam::{Vec2, Vec3};

use crate::app::client_scripts::{ensure_core_scripts, install_native};
use crate::app::core_ui::CoreUi;

const PHONE: (u32, u32) = (914, 411);

fn client(devices: InputDevices) -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Thumbs", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    install_native(&mut world.borrow_mut(), true, None).unwrap();
    world.borrow_mut().set_input_assets(
        asterune_game_core::input_actions::InputAssets::from_json(
            include_str!("../../../../../engine/packages/asterune/character/input.json"),
            Some("@asterune/character"),
            "input.json",
        )
        .unwrap(),
    );
    let host = ScriptHost::new_client(world.clone(), "Touch").unwrap();
    host.set_local_player_id(1);
    host.set_input_devices(devices);
    host.set_gui_viewport(PHONE);
    for _ in 0..20 {
        host.step(1.0 / 60.0);
    }
    (world, host)
}

fn phone() -> InputDevices {
    InputDevices {
        ten_foot: false,
        touch: true,
        keyboard: false,
        mouse: false,
    }
}

fn no_errors(host: &ScriptHost) {
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn check(host: &ScriptHost, source: &str, chunk: &str) {
    host.run_internal(source, chunk).expect("the check runs");
    no_errors(host);
}

fn touch(id: u64, state: u32, x: f32, y: f32) -> TouchEvent {
    TouchEvent {
        id,
        state,
        position: Vec2::new(x, y),
        delta: Vec2::ZERO,
    }
}

const FIND: &str = r#"
    local STICK = "Stick__asterune_character_Touch_0"
    local JUMP = "TouchButton__asterune_character_Touch_1"
    local gui = game:GetService("Players").LocalPlayer.UI:FindFirstChild("TouchLayout")
    local function rect(name)
        local frame = gui:FindFirstChild(name, true)
        assert(frame, "no " .. name)
        return frame.AbsolutePosition, frame.AbsoluteSize, frame
    end
"#;

#[test]
fn touchscreen_shows_thumbstick_and_jump() {
    let (_world, host) = client(phone());
    no_errors(&host);
    check(
        &host,
        &format!(
            "{FIND}{}",
            r#"
            assert(gui, "a touch screen gets the touch controls")
            assert(gui.Enabled, "and shows them while touch is the player's input")
            local ringAt, ringSize = rect(STICK)
            local jumpAt, jumpSize = rect(JUMP)
            assert(ringSize.X > 90 and ringSize.X < 200, "a thumb-sized ring, got " .. ringSize.X)
            assert(ringAt.X >= 0 and ringAt.Y >= 0 and ringAt.X + ringSize.X <= 914 and ringAt.Y + ringSize.Y <= 411,
                "the ring rests on screen, at " .. tostring(ringAt))
            assert(ringAt.X < 914 / 3 and ringAt.Y > 411 / 3, "bottom left, under the left thumb")
            assert(jumpAt.X > 914 * 2 / 3 and jumpAt.Y > 411 / 2, "the jump button is under the right thumb, at " .. tostring(jumpAt))
            assert(jumpAt.X + jumpSize.X <= 914 and jumpAt.Y + jumpSize.Y <= 411, "and wholly on screen")
            "#
        ),
        "touch-layout",
    );
}

#[test]
fn touch_move_and_jump_work_simultaneously() {
    let (_world, host) = client(phone());
    host.dispatch_touch(touch(1, 0, 150.0, 320.0), true);
    host.dispatch_touch(touch(1, 1, 150.0, 260.0), true);
    host.step(1.0 / 60.0);
    let intent = host.control_intent();
    assert!(
        intent.direction.z > 0.8 && intent.direction.x.abs() < 0.1,
        "thumb pushed up walks forward: {:?}",
        intent.direction
    );
    assert!(intent.camera_relative, "relative to the camera");

    let jump_centre = (914.0 - 80.0, 411.0 - 80.0);
    check(
        &host,
        &format!(
            "{FIND}local at, size = rect(JUMP)
            assert(math.abs(at.X + size.X / 2 - {}) < 2 and math.abs(at.Y + size.Y / 2 - {}) < 2,
                'the jump button moved: ' .. tostring(at) .. ' ' .. tostring(size))",
            jump_centre.0, jump_centre.1
        ),
        "jump-centre",
    );
    host.dispatch_touch(touch(2, 0, jump_centre.0, jump_centre.1), true);
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"
        local movement = game:GetService("Players").LocalPlayer.Controlled:GetComponent(Movement)
        assert(movement.Jump, "holding the button jumps")
        "#,
        "jumping",
    );
    assert!(host.control_intent().direction.z > 0.8, "and still walks");

    host.dispatch_touch(touch(2, 2, jump_centre.0, jump_centre.1), true);
    host.dispatch_touch(touch(1, 2, 150.0, 260.0), true);
    host.step(1.0 / 60.0);
    assert!(
        host.control_intent().direction.length() < 0.01,
        "lifting the thumb stops: {:?}",
        host.control_intent().direction
    );
    check(
        &host,
        r#"assert(not game:GetService("Players").LocalPlayer.Controlled:GetComponent(Movement).Jump, "letting go stops jumping")"#,
        "landed",
    );
}

#[test]
fn background_touch_controls_camera() {
    let (_world, host) = client(phone());
    host.dispatch_touch(touch(5, 0, 600.0, 200.0), false);
    host.dispatch_touch(touch(5, 1, 640.0, 150.0), false);
    host.step(1.0 / 60.0);
    assert!(
        host.control_intent().direction.length() < 0.01,
        "a camera drag does not walk"
    );
    host.dispatch_touch(touch(5, 2, 640.0, 150.0), false);
}

#[test]
fn keyboard_hides_controls_until_next_touch() {
    let (_world, host) = client(InputDevices {
        ten_foot: false,
        touch: true,
        keyboard: true,
        mouse: false,
    });
    let key = |state| asterune_game_core::InputEvent {
        input_type: 8,
        state,
        key_code: 119,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    };
    host.dispatch_input(key(0));
    host.dispatch_input(key(2));
    host.step(1.0 / 60.0);
    check(
        &host,
        &format!("{FIND}assert(not gui.Enabled, 'the keyboard took over')"),
        "keyboard",
    );
    host.dispatch_touch(touch(9, 0, 600.0, 200.0), false);
    host.dispatch_touch(touch(9, 2, 600.0, 200.0), false);
    host.step(1.0 / 60.0);
    check(
        &host,
        &format!("{FIND}assert(gui.Enabled, 'a touch brings them back')"),
        "touch-again",
    );
}

#[test]
fn desktop_omits_touch_controls() {
    let (_world, host) = client(InputDevices::default());
    check(
        &host,
        r#"
        local gui = game:GetService("Players").LocalPlayer.UI:FindFirstChild("TouchLayout")
        assert(gui == nil or not gui.Enabled, "no touch screen, no touch controls")
        "#,
        "desktop",
    );
}

#[test]
fn gamepad_left_stick_moves_and_a_button_jumps() {
    use asterune_game_core::input::THUMBSTICK1;
    let (_world, host) = client(InputDevices::default());
    host.gamepad_connected(0, "Pad");
    host.gamepad_axis(0, THUMBSTICK1, Vec2::new(0.0, 1.0));
    host.step(1.0 / 60.0);
    let intent = host.control_intent();
    assert!(
        intent.direction.z > 0.9,
        "up on the stick walks forward: {:?}",
        intent.direction
    );
    host.gamepad_button(0, 1002, true, 1.0);
    host.step(1.0 / 60.0);
    assert!(host.control_intent().jump, "ButtonA jumps");
    host.gamepad_button(0, 1002, false, 0.0);
    host.gamepad_axis(0, THUMBSTICK1, Vec2::new(0.05, 0.0));
    host.step(1.0 / 60.0);
    assert!(!host.control_intent().jump);
    assert!(
        host.control_intent().direction.length() < 0.01,
        "inside the dead zone the stick rests"
    );
    host.gamepad_axis(0, THUMBSTICK1, Vec2::new(1.0, 0.0));
    host.gamepad_disconnected(0);
    host.step(1.0 / 60.0);
    assert!(
        host.control_intent().direction.length() < 0.01,
        "a pad that leaves stops walking"
    );
}

#[test]
fn custom_touch_layout_dispatches_actions() {
    let (world, host) = client(phone());
    world.borrow_mut().set_input_assets(
        asterune_game_core::input_actions::InputAssets::from_json(
            r#"{ "actions": { "Steer": { "type": "Vector2" }, "Honk": { "type": "Button" } },
                 "contexts": { "Car": { "default": true, "mappings": [
                     { "action": "Steer", "input": "Touch.Stick",
                       "layout": { "anchor": [0, 1], "offset": [110, -110], "size": 140 } },
                     { "action": "Honk", "input": "Touch.Button",
                       "layout": { "anchor": [1, 1], "offset": [-90, -90], "size": 80, "label": "Honk" } } ] } } }"#,
            None,
            "t",
        )
        .unwrap(),
    );
    host.dispatch_touch(touch(9, 0, 600.0, 100.0), false);
    host.dispatch_touch(touch(9, 2, 600.0, 100.0), false);
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    check(
        &host,
        r#"
        local gui = game:GetService("Players").LocalPlayer.UI:FindFirstChild("TouchLayout")
        assert(gui and gui.Enabled, "the game's touch controls show")
        local button = gui:FindFirstChild("TouchButton_Car_1", true)
        assert(button, "the button is drawn")
        assert(button:FindFirstChild("Label", true).Text == "Honk")
        assert(game:GetService("Input"):GetGlyph("Honk").Text == "Honk")
        "#,
        "layout-drawn",
    );
    host.dispatch_touch(touch(1, 0, 150.0, 300.0), true);
    host.dispatch_touch(touch(1, 1, 220.0, 300.0), true);
    host.dispatch_touch(touch(2, 0, 914.0 - 90.0, 411.0 - 90.0), true);
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"
        local Input = game:GetService("Input")
        local steer = Input:GetAction("Steer").Value
        assert(steer.X > 0.9 and math.abs(steer.Y) < 0.1, "pushed right: " .. tostring(steer))
        assert(Input:GetAction("Honk").Held, "the button is held")
        "#,
        "layout-pressed",
    );
    host.dispatch_touch(touch(2, 2, 914.0 - 90.0, 411.0 - 90.0), true);
    host.dispatch_touch(touch(1, 2, 220.0, 300.0), true);
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"
        local Input = game:GetService("Input")
        assert(not Input:GetAction("Honk").Held and Input:GetAction("Steer").Value.Magnitude == 0)
        "#,
        "layout-released",
    );
}
