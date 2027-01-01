use glam::{Vec2, Vec3};

use super::*;
use crate::input::THUMBSTICK1;
use crate::input::{InputDevices, InputEvent, TouchEvent};

fn touch(id: u64, state: u32, x: f32, y: f32) -> TouchEvent {
    TouchEvent {
        id,
        state,
        position: Vec2::new(x, y),
        delta: Vec2::ZERO,
    }
}

#[test]
fn touch_reuses_input_object_until_release() {
    let (_world, host) = host();
    host.set_input_devices(InputDevices {
        ten_foot: false,
        touch: true,
        keyboard: false,
        mouse: false,
    });
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        assert(input.TouchEnabled, "a touch screen is enabled")
        assert(not input.KeyboardEnabled and not input.MouseEnabled, "and nothing else")
        assert(input.PreferredInput == Enum.PreferredInput.Touch, "touch is preferred on a phone")
        local devices = input:GetDevices()
        assert(#devices == 1 and devices[1] == Enum.UserInputType.Touch, "only touch is listed")
        _G.log = {}
        _G.first = nil
        _G.same = true
        local function note(kind)
            return function(object, processed)
                table.insert(_G.log, kind .. ":" .. object.UserInputState.Name .. ":" .. tostring(processed))
                if kind == "started" and _G.first == nil then
                    _G.first = object
                elseif kind ~= "began" and kind ~= "started" and object.Position.X < 100 then
                    _G.same = _G.same and object == _G.first
                end
            end
        end
        input.TouchStarted:Connect(note("started"))
        input.TouchMoved:Connect(note("moved"))
        input.TouchEnded:Connect(note("ended"))
        input.Began:Connect(function(object)
            assert(object.UserInputType == Enum.UserInputType.Touch, "a touch says it is one")
        end)
        "#,
        "touch-setup",
    );
    host.dispatch_touch(touch(1, 0, 10.0, 20.0), false);
    host.dispatch_touch(touch(2, 0, 500.0, 200.0), true);
    host.dispatch_touch(touch(1, 1, 30.0, 25.0), false);
    host.dispatch_touch(touch(2, 2, 510.0, 200.0), true);
    host.dispatch_touch(touch(1, 2, 40.0, 25.0), false);
    run_checked(
        &host,
        r#"
        local log = table.concat(_G.log, " ")
        assert(log == "started:Begin:false started:Begin:true moved:Change:false ended:End:true ended:End:false", log)
        assert(_G.same, "the first finger's moves and end came with the object it started with")
        assert(_G.first.Position.X == 40, "and that object follows the finger")
        "#,
        "touch-assert",
    );
}

#[test]
fn touches_create_distinct_objects_and_taps_report_positions() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        _G.objects = {}
        _G.taps = {}
        input.TouchStarted:Connect(function(object) table.insert(_G.objects, object) end)
        input.TouchTap:Connect(function(positions, processed)
            table.insert(_G.taps, positions[1].X .. "," .. positions[1].Y .. ":" .. tostring(processed))
        end)
        "#,
        "tap-setup",
    );
    host.dispatch_touch(touch(7, 0, 1.0, 1.0), false);
    host.dispatch_touch(touch(7, 2, 1.0, 1.0), false);
    host.dispatch_touch(touch(7, 0, 5.0, 5.0), false);
    host.dispatch_touch_tap(&[Vec2::new(12.0, 34.0)], false);
    run_checked(
        &host,
        r#"
        assert(#_G.objects == 2, "two touches started")
        assert(_G.objects[1] ~= _G.objects[2], "an id used again after a lift is a new touch")
        assert(_G.taps[1] == "12,34:false", tostring(_G.taps[1]))
        "#,
        "tap-assert",
    );
}

#[test]
fn preferred_input_tracks_last_device() {
    let (_world, host) = host();
    host.set_input_devices(InputDevices {
        ten_foot: false,
        touch: true,
        keyboard: true,
        mouse: true,
    });
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        _G.changes = {}
        input.PreferredInputChanged:Connect(function(preferred)
            table.insert(_G.changes, preferred.Name)
        end)
        "#,
        "preferred-setup",
    );
    let key = InputEvent {
        input_type: 8,
        state: 0,
        key_code: 119,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    };
    host.dispatch_input(key);
    host.dispatch_input(InputEvent { state: 2, ..key });
    host.dispatch_touch(touch(1, 0, 1.0, 1.0), false);
    host.dispatch_touch(touch(1, 2, 1.0, 1.0), false);
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        assert(table.concat(_G.changes, ",") == "KeyboardAndMouse,Touch", table.concat(_G.changes, ","))
        assert(input.PreferredInput == Enum.PreferredInput.Touch)
        assert(input.LastDevice == Enum.UserInputType.Touch)
        "#,
        "preferred-assert",
    );
}

#[test]
fn desktop_has_no_touch_screen() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        assert(not input.TouchEnabled)
        assert(input.KeyboardEnabled and input.MouseEnabled)
        assert(input.PreferredInput == Enum.PreferredInput.KeyboardAndMouse)
        "#,
        "desktop",
    );
}

#[test]
fn virtual_keyboard_reports_occluded_bounds() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        assert(input.OnScreenKeyboardVisible == false, "no keyboard to begin with")
        assert(input.OnScreenKeyboardSize == Vector2.new(0, 0))
        _G.heard = {}
        input:GetPropertyChangedSignal("OnScreenKeyboardVisible"):Connect(function()
            table.insert(_G.heard, input.OnScreenKeyboardVisible)
        end)
        "#,
        "keyboard-setup",
    );
    host.set_on_screen_keyboard(Some((Vec2::new(0.0, 250.0), Vec2::new(900.0, 160.0))));
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        assert(input.OnScreenKeyboardVisible, "it shows")
        assert(input.OnScreenKeyboardPosition == Vector2.new(0, 250), tostring(input.OnScreenKeyboardPosition))
        assert(input.OnScreenKeyboardSize == Vector2.new(900, 160), tostring(input.OnScreenKeyboardSize))
        "#,
        "keyboard-shown",
    );
    host.set_on_screen_keyboard(None);
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        local input = game:GetService("Input")
        assert(not input.OnScreenKeyboardVisible, "it went")
        assert(#_G.heard == 2 and _G.heard[1] == true and _G.heard[2] == false,
            "heard " .. #_G.heard .. " changes")
        "#,
        "keyboard-hidden",
    );
}

#[test]
fn gamepads_connect_move_map_and_rumble() {
    let (_world, host) = crate::scripting::tests::host();
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local Input = game:GetService("Input")
        _G.events = {}
        Input.GamepadConnected:Connect(function(pad) table.insert(_G.events, "connected " .. pad.Name) end)
        Input.GamepadDisconnected:Connect(function(pad) table.insert(_G.events, "gone " .. pad.Name) end)
        Input.Began:Connect(function(input) table.insert(_G.events, "began " .. input.KeyCode.Name .. " " .. input.UserInputType.Name) end)
        Input.Changed:Connect(function(input)
            if input.KeyCode == Enum.KeyCode.Thumbstick1 then
                _G.stick = input.Position
            end
        end)
        Input.Ended:Connect(function(input) table.insert(_G.events, "ended " .. input.KeyCode.Name) end)
        Input:SetGamepadButtonMap(Enum.KeyCode.ButtonB, Enum.KeyCode.ButtonA)
        assert(not pcall(function() Input:SetGamepadButtonMap(Enum.KeyCode.W, Enum.KeyCode.ButtonA) end))
        Input.GamepadDeadZone = 0.2
        "#,
        "pads",
    );
    host.gamepad_connected(1, "Test Pad");
    host.gamepad_button(1, 1003, true, 1.0);
    assert!(
        !host.gamepad_axis(1, THUMBSTICK1, glam::Vec2::new(0.1, 0.0)),
        "inside the dead zone"
    );
    host.gamepad_axis(1, THUMBSTICK1, glam::Vec2::new(0.0, 1.0));
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local Input = game:GetService("Input")
        local pads = Input:GetConnectedGamepads()
        assert(#pads == 1 and pads[1] == Enum.UserInputType.Gamepad2)
        assert(Input:GetGamepadConnected(Enum.UserInputType.Gamepad2))
        assert(not Input:GetGamepadConnected(Enum.UserInputType.Gamepad1))
        assert(Input:GetGamepadName(Enum.UserInputType.Gamepad2) == "Test Pad")
        assert(Input:IsGamepadButtonDown(Enum.UserInputType.Gamepad2, Enum.KeyCode.ButtonA))
        assert(not Input:IsGamepadButtonDown(Enum.UserInputType.Gamepad1, Enum.KeyCode.ButtonA))
        assert(Input:GetGamepadAxis(Enum.UserInputType.Gamepad2, Enum.KeyCode.Thumbstick1).Y == 1)
        assert(_G.stick and _G.stick.Y == 1)
        local found = false
        for _, device in Input:GetDevices() do
            found = found or device == Enum.UserInputType.Gamepad2
        end
        assert(found, "GetDevices lists the pad")
        Input:Rumble({ Low = 0.8, High = 0.2, Duration = 0.25 })
        assert(not pcall(function() Input:Rumble({ Hand = "Middle" }) end))
        assert(not game:GetService("UI"):IsTenFootInterface())
        "#,
        "pads-check",
    );
    let rumble = host.take_gamepad_vibrations();
    assert_eq!(rumble.len(), 1);
    assert_eq!(
        (rumble[0].gamepad, rumble[0].strong, rumble[0].weak),
        (1, 0.8, 0.2)
    );
    host.gamepad_disconnected(1);
    crate::scripting::tests::run_checked(
        &host,
        r#"
        local log = table.concat(_G.events, "|")
        assert(log == "connected Gamepad2|began ButtonA Gamepad2|ended ButtonA|gone Gamepad2", log)
        "#,
        "pads-events",
    );
}

#[test]
fn held_buttons_keep_mapping_until_release() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        _G.events = {}
        local input = game:GetService("Input")
        input.Began:Connect(function(event) table.insert(_G.events, "begin " .. event.KeyCode.Name) end)
        input.Ended:Connect(function(event) table.insert(_G.events, "end " .. event.KeyCode.Name) end)
    "#,
        "gamepad-events",
    );
    host.gamepad_connected(0, "Test");
    host.gamepad_button(0, 1000, true, 1.0);
    host.ctx
        .world
        .borrow_mut()
        .input_mut()
        .gamepads_mut()
        .set_button_mapping(1000, Some(1001));
    host.gamepad_button(0, 1000, false, 0.0);
    assert!(!host.ctx.world.borrow().input().gamepads().is_down(0, 1000));
    run_checked(
        &host,
        "assert(#_G.events == 2 and _G.events[1] == 'begin ButtonX' and _G.events[2] == 'end ButtonX', table.concat(_G.events, ', '))",
        "released-original-mapping",
    );
}

#[test]
fn shared_button_mapping_ends_when_last_button_releases() {
    let (_, host) = host();
    host.gamepad_connected(0, "Test");
    host.ctx
        .world
        .borrow_mut()
        .input_mut()
        .gamepads_mut()
        .set_button_mapping(1001, Some(1000));
    host.gamepad_button(0, 1000, true, 1.0);
    host.gamepad_button(0, 1001, true, 1.0);
    host.gamepad_button(0, 1000, false, 0.0);
    assert!(host.ctx.world.borrow().input().gamepads().is_down(0, 1000));
    host.gamepad_button(0, 1001, false, 0.0);
    assert!(!host.ctx.world.borrow().input().gamepads().is_down(0, 1000));
}

#[test]
fn disconnecting_gamepad_centres_cached_stick_input() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        _G.stick = Vector3.zero
        game:GetService("Input").Changed:Connect(function(event)
            if event.KeyCode == Enum.KeyCode.Thumbstick1 then _G.stick = event.Position end
        end)
    "#,
        "cached-stick",
    );
    host.gamepad_connected(0, "Test");
    host.gamepad_axis(0, 1016, glam::Vec2::X);
    run_checked(&host, "assert(_G.stick.X == 1)", "stick-moved");
    host.gamepad_disconnected(0);
    run_checked(&host, "assert(_G.stick == Vector3.zero)", "stick-centred");
}
