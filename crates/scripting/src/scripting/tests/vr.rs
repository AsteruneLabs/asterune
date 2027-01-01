use glam::{Quat, Vec2, Vec3};

use super::*;
use crate::WorldRef;
use crate::phase::PhaseGuard;
use crate::vr::{VrButton, VrFrameInput, VrHandInput, VrJoint, VrPart, VrRequest};
use crate::world::World;

fn frame(trigger: f32, pressed_right: u16) -> VrFrameInput {
    let hand = |x: f32, pressed: u16, trigger: f32| VrHandInput {
        connected: true,
        profile: "ValveIndex".into(),
        grip: Some((Vec3::new(x, -1.0, -1.5), Quat::IDENTITY)),
        aim: Some((Vec3::new(x, -1.0, -1.6), Quat::IDENTITY)),
        velocity: Vec3::new(0.0, 0.0, -2.0),
        trigger,
        pressed,
        touched: pressed,
        has_thumbstick: true,
        has_trackpad: true,
        ..VrHandInput::default()
    };
    VrFrameInput {
        head: Some((Vec3::new(0.0, 0.0, 0.0), Quat::IDENTITY)),
        hands: [hand(-0.8, 0, 0.0), hand(0.8, pressed_right, trigger)],
        origin: (
            Vec3::new(10.0, 5.0, 0.0),
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        ),
        world_scale: 3.0,
        session_state: 3,
        user_present: true,
        refresh_rate: 120.0,
        refresh_rates: vec![80.0, 90.0, 120.0, 144.0],
        play_area: Vec2::new(9.0, 6.0),
        eye_height: 1.7,
        ..VrFrameInput::default()
    }
}

#[test]
fn pose_callbacks_see_one_complete_frame() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test headset"));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        _G.poseCallbacks = 0
        vr.UserTransformChanged:Connect(function()
            _G.poseCallbacks += 1
            assert(vr:GetUserTransform(Enum.UserTransform.LeftHand) == vr.LeftHand.UserTransform)
            assert(vr:GetUserTransform(Enum.UserTransform.RightHand) == vr.RightHand.UserTransform)
            assert(vr:GetUserTransformEnabled(Enum.UserTransform.RightHand) == vr.RightHand.Tracked)
            assert(math.abs(vr:GetUserTransform(Enum.UserTransform.RightHand).Position.X - 0.8) < 0.0001)
        end)
    "#,
        "vr-frame-callbacks",
    );
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        "assert(_G.poseCallbacks == 3)",
        "vr-frame-callback-count",
    );
}

#[test]
fn legacy_pose_updates_share_controller_state() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test headset"));
    host.set_vr_pose(VrPart::RightHand, Some((Vec3::X, Quat::IDENTITY)));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        assert(vr.RightHand.Tracked)
        assert(vr.RightHand.UserTransform.Position == Vector3.new(1, 0, 0))
        assert(vr:GetUserTransform(Enum.UserTransform.RightHand) == vr.RightHand.UserTransform)
    "#,
        "vr-legacy-pose",
    );
    host.set_vr_pose(VrPart::RightHand, None);
    run_checked(
        &host,
        "assert(not game:GetService('VR').RightHand.Tracked)",
        "vr-legacy-tracking-loss",
    );
}

#[test]
fn cached_controllers_cannot_send_haptics_in_parallel() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test headset"));
    run_checked(
        &host,
        "_G.cachedHand = game:GetService('VR').RightHand",
        "cache-vr-hand",
    );
    for source in [
        "_G.cachedHand:Vibrate(0.5)",
        "_G.cachedHand:StopVibration()",
    ] {
        let error = {
            let _phase = PhaseGuard::parallel();
            host.lua
                .load(source)
                .exec()
                .expect_err("haptics require serial execution")
        };
        assert!(error.to_string().contains("parallel phase"));
    }
    assert!(host.take_vr_requests().is_empty());
}

#[test]
fn render_camera_composes_tracked_head_with_origin() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test headset"));
    let mut tracked = frame(0.0, 0);
    tracked.head = Some((Vec3::new(1.0, 2.0, 3.0), Quat::from_rotation_x(0.3)));
    host.set_vr_frame(tracked);
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        local origin = Transform.new(10, 20, 30) * Transform.Angles(0, math.pi / 2, 0)
        camera.Transform = origin
        local expected = origin * game:GetService("VR"):GetUserTransform(Enum.UserTransform.Head)
        local rendered = camera:GetRenderTransform()
        assert((rendered.Position - expected.Position).Magnitude < 0.0001)
        assert((rendered.LookVector - expected.LookVector).Magnitude < 0.0001)
        camera.HeadLocked = false
        assert(camera:GetRenderTransform() == origin)
    "#,
        "vr-render-camera",
    );
    host.set_vr_device(None);
    run_checked(
        &host,
        r#"
        local camera = world.CurrentCamera
        camera.HeadLocked = true
        assert(camera:GetRenderTransform() == camera.Transform)
    "#,
        "desktop-render-camera",
    );
}

#[test]
fn desktop_reports_no_headset() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        assert(vr.VREnabled == false, "no headset on a desktop")
        assert(vr.SessionState == Enum.VRSessionState.Idle, "and no session")
        assert(vr.UserPresent == false, "and nobody wearing one")
        assert(vr.LeftHand.Tracked == false and vr.RightHand.Connected == false, "no hands")
        assert(vr:GetUserTransformEnabled(Enum.UserTransform.Head) == false, "no head")
        assert(vr.RightHand.Fingers.Index == 0, "an untracked hand is open")
        -- Asking the hardware for things is harmless without it.
        vr:Vibrate(Enum.UserTransform.LeftHand, 1, 0.5)
        vr.RightHand:Vibrate(0.5)
        vr:Turn(30)
        vr:RecenterUserHead()
        "#,
        "vr-desktop",
    );
    assert!(
        host.take_vr_requests().is_empty(),
        "nothing reaches absent hardware"
    );
}

#[test]
fn poses_come_in_user_and_world_space() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        assert(vr.VREnabled and vr.VRDeviceName == "Test Headset")
        assert(vr.SessionState == Enum.VRSessionState.Focused)
        assert(vr.UserPresent and vr.RefreshRate == 120 and vr.EyeHeight > 1.69)
        assert(vr.PlayAreaSize == Vector2.new(9, 6))
        assert(vr.WorldScale == 3)
        local right = vr.RightHand
        assert(right == vr:GetController(Enum.UserTransform.RightHand), "one controller, two ways in")
        assert(right.Hand == Enum.UserTransform.RightHand and right.Profile == "ValveIndex")
        assert(right.Connected and right.Tracked and not right.HandTracked)
        -- User space: relative to the origin.
        assert(right.UserTransform.Position == Vector3.new(0.8, -1, -1.5), tostring(right.UserTransform.Position))
        assert(vr:GetUserTransform(Enum.UserTransform.RightHand) == right.UserTransform)
        -- World space: the origin (turned a quarter left) times the user pose.
        local world = right.Transform.Position
        local expected = Vector3.new(10 - 1.5, 4, -0.8)
        assert((world - expected).Magnitude < 1e-4, tostring(world))
        assert((vr:GetWorldTransform(Enum.UserTransform.RightHand).Position - expected).Magnitude < 1e-4)
        assert((vr.HeadTransform.Position - Vector3.new(10, 5, 0)).Magnitude < 1e-4)
        assert(vr.OriginTransform.Position == Vector3.new(10, 5, 0))
        -- Velocities turn with the origin too.
        assert((right.Velocity - Vector3.new(-2, 0, 0)).Magnitude < 1e-4, tostring(right.Velocity))
        assert(right.Thumbstick == Vector2.zero and right.Trigger == 0)
        "#,
        "vr-poses",
    );
}

#[test]
fn buttons_fire_on_service_hand_and_input_service() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        local input = game:GetService("Input")
        _G.log = {}
        vr.ButtonDown:Connect(function(hand, button)
            table.insert(_G.log, "service-down:" .. hand.Name .. ":" .. button.Name)
        end)
        vr.ButtonUp:Connect(function(hand, button)
            table.insert(_G.log, "service-up:" .. hand.Name .. ":" .. button.Name)
        end)
        vr.RightHand.ButtonDown:Connect(function(button)
            table.insert(_G.log, "hand-down:" .. button.Name)
        end)
        input.Began:Connect(function(object, processed)
            table.insert(_G.log, "began:" .. object.UserInputType.Name .. ":" .. object.KeyCode.Name .. ":" .. tostring(processed))
        end)
        input.Changed:Connect(function(object)
            if object.KeyCode == Enum.KeyCode.ButtonR2 then
                _G.trigger = object.Position.Z
            end
        end)
        "#,
        "vr-buttons-setup",
    );
    host.set_vr_frame(frame(0.6, 0));
    host.set_vr_frame(frame(
        1.0,
        VrButton::Trigger.bit() | VrButton::Primary.bit(),
    ));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        local input = game:GetService("Input")
        local log = table.concat(_G.log, " ")
        assert(string.find(log, "service-down:RightHand:Trigger", 1, true), log)
        assert(string.find(log, "hand-down:Primary", 1, true), log)
        assert(string.find(log, "began:Gamepad1:ButtonR2:false", 1, true), log)
        assert(string.find(log, "began:Gamepad1:ButtonA:false", 1, true), "A is the right hand's primary: " .. log)
        assert(_G.trigger == 1, "the trigger's travel arrives as a gamepad axis: " .. tostring(_G.trigger))
        assert(input:IsDown(Enum.KeyCode.ButtonR2), "a held VR button is down for Input")
        assert(vr.RightHand:IsDown(Enum.VRButton.Trigger) and vr.RightHand:IsTouched(Enum.VRButton.Primary))
        assert(not vr.LeftHand:IsDown(Enum.VRButton.Trigger))
        assert(input.PreferredInput == Enum.PreferredInput.VR, "the player is playing in VR")
        _G.log = {}
        "#,
        "vr-buttons-down",
    );
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        r#"
        local log = table.concat(_G.log, " ")
        assert(string.find(log, "service-up:RightHand:Trigger", 1, true), log)
        assert(not game:GetService("Input"):IsDown(Enum.KeyCode.ButtonR2))
        "#,
        "vr-buttons-up",
    );
}

#[test]
fn gui_trigger_input_is_marked_processed() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        r#"
        game:GetService("Input").Began:Connect(function(object, processed)
            if object.KeyCode == Enum.KeyCode.ButtonR2 then
                _G.processed = processed
            end
        end)
        "#,
        "vr-gui-setup",
    );
    let mut pressed = frame(1.0, VrButton::Trigger.bit());
    pressed.hands[1].pointer_on_gui = true;
    pressed.hands[1].pointer_distance = Some(4.0);
    host.set_vr_frame(pressed);
    run_checked(
        &host,
        r#"
        local right = game:GetService("VR").RightHand
        assert(_G.processed == true, "the GUI took that click")
        assert(right.PointerOnGui and right.PointerDistance == 4)
        "#,
        "vr-gui-assert",
    );
}

#[test]
fn signals_follow_tracking_connection_and_session() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        _G.log = {}
        vr.SessionStateChanged:Connect(function(state) table.insert(_G.log, "session:" .. state.Name) end)
        vr.UserPresenceChanged:Connect(function(present) table.insert(_G.log, "present:" .. tostring(present)) end)
        vr.ControllerConnected:Connect(function(hand, profile) table.insert(_G.log, "connected:" .. hand.Name .. ":" .. profile) end)
        vr.ControllerDisconnected:Connect(function(hand) table.insert(_G.log, "disconnected:" .. hand.Name) end)
        vr.LeftHand.TrackingChanged:Connect(function(tracked) table.insert(_G.log, "left-tracked:" .. tostring(tracked)) end)
        vr.UserTransformEnabled:Connect(function(part, enabled) table.insert(_G.log, "enabled:" .. part.Name .. ":" .. tostring(enabled)) end)
        vr:GetPropertyChangedSignal("SessionState"):Connect(function() _G.stateProperty = true end)
        "#,
        "vr-signals-setup",
    );
    host.set_vr_frame(frame(0.0, 0));
    let mut lost = frame(0.0, 0);
    lost.hands[0] = VrHandInput::default();
    lost.user_present = false;
    host.set_vr_frame(lost);
    host.dispatch_instance_events();
    run_checked(
        &host,
        r#"
        local log = table.concat(_G.log, " ")
        for _, expected in {
            "session:Focused", "present:true", "connected:LeftHand:ValveIndex",
            "connected:RightHand:ValveIndex", "left-tracked:true", "enabled:Head:true",
            "disconnected:LeftHand", "left-tracked:false", "present:false",
            "enabled:LeftHand:false",
        } do
            assert(string.find(log, expected, 1, true), expected .. " in " .. log)
        end
        assert(_G.stateProperty, "SessionState is a property that says when it changes")
        "#,
        "vr-signals-assert",
    );
}

#[test]
fn hands_report_fingers_and_joints() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    let mut tracked = frame(0.0, 0);
    tracked.hands[0].fingers = Some([0.1, 0.9, 0.5, 0.5, 0.4]);
    tracked.hands[0].joints = Some(
        (0..26)
            .map(|index| VrJoint {
                position: Vec3::new(0.0, index as f32 * 0.01, 0.0),
                rotation: Quat::IDENTITY,
                radius: 0.01,
            })
            .collect(),
    );
    host.set_vr_frame(tracked);
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        local left, right = vr.LeftHand, vr.RightHand
        assert(left.HandTracked and not right.HandTracked)
        assert(math.abs(left.Fingers.Index - 0.9) < 1e-6)
        assert(math.abs(left:GetFingerCurl(Enum.VRFinger.Thumb) - 0.1) < 1e-6)
        assert(#left:GetJoints() == 26 and #right:GetJoints() == 0)
        local tip = left:GetJoint(Enum.VRHandJoint.PinkyTip)
        assert(tip ~= nil, "a tracked joint has a Transform")
        assert(math.abs(left:GetJointRadius(Enum.VRHandJoint.Wrist) - 0.03) < 1e-6, "radius in metres")
        assert(right:GetJoint(Enum.VRHandJoint.Wrist) == nil, "an untracked hand has no joints")
        -- Fingers are estimated from the buttons when not sensed.
        local ok, fingers = pcall(function() return right.Fingers end)
        assert(ok and fingers.Thumb >= 0 and fingers.Pinky >= 0)
        assert(not pcall(function() fingers.Thumb = 1 end), "the finger table is read-only")
        "#,
        "vr-hands",
    );
}

#[test]
fn hardware_requests_are_queued_for_engine() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        vr:Vibrate(Enum.UserTransform.LeftHand, 2, 0.25, 160)
        vr.RightHand:Vibrate(0.5)
        vr.RightHand:StopVibration()
        vr:Turn(-45)
        vr:RequestRefreshRate(90)
        vr:RecenterGuiPanel()
        _G.recentered = false
        vr.Recentered:Connect(function() _G.recentered = true end)
        vr:RecenterUserHead()
        assert(_G.recentered, "recentring says so")
        "#,
        "vr-requests",
    );
    let requests = host.take_vr_requests();
    assert_eq!(
        requests,
        vec![
            VrRequest::Vibrate {
                hand: 0,
                amplitude: 1.0,
                seconds: 0.25,
                frequency: 160.0
            },
            VrRequest::Vibrate {
                hand: 1,
                amplitude: 0.5,
                seconds: 0.1,
                frequency: 0.0
            },
            VrRequest::StopVibration { hand: 1 },
            VrRequest::Turn {
                radians: -45f32.to_radians()
            },
            VrRequest::RefreshRate(90.0),
            VrRequest::RecenterGuiPanel,
            VrRequest::Recenter,
        ]
    );
}

#[test]
fn comfort_settings_are_checked_and_announced() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        assert(vr.LocomotionMode == Enum.VRLocomotion.Smooth)
        assert(vr.TurnMode == Enum.VRTurnMode.Snap and vr.SnapTurnAngle == 30)
        assert(vr.DominantHand == Enum.UserTransform.RightHand)
        assert(vr.LaserPointer == Enum.VRLaserPointerMode.Pointer)
        assert(vr.AutomaticScaling == Enum.VRScaling.World)
        _G.changed = {}
        for _, name in { "TurnMode", "LocomotionMode", "SnapTurnAngle", "ComfortVignette", "Seated", "WorldScale" } do
            vr:GetPropertyChangedSignal(name):Connect(function() _G.changed[name] = true end)
        end
        vr.TurnMode = Enum.VRTurnMode.Smooth
        vr.LocomotionMode = Enum.VRLocomotion.Teleport
        vr.SnapTurnAngle = 500
        vr.ComfortVignette = 0.25
        vr.Seated = true
        vr.WorldScale = 4
        assert(vr.SnapTurnAngle == 180, "a snap turn is at most half a turn")
        assert(vr.AutomaticScaling == Enum.VRScaling.Off, "setting a scale turns automatic scaling off")
        local ok, message = pcall(function() vr.TurnMode = Enum.VRLocomotion.Smooth end)
        message = tostring(message)
        assert(not ok and string.find(message, "Enum.VRTurnMode", 1, true), message)
        ok, message = pcall(function() vr.DominantHand = Enum.UserTransform.Head end)
        message = tostring(message)
        assert(not ok and string.find(message, "is a hand", 1, true), message)
        ok, message = pcall(function() vr:GetController(Enum.UserTransform.Head) end)
        message = tostring(message)
        assert(not ok and string.find(message, "expects a hand", 1, true), message)
        ok, message = pcall(function() vr.RightHand:IsDown(Enum.KeyCode.A) end)
        message = tostring(message)
        assert(not ok and string.find(message, "expects Enum.VRButton", 1, true), message)
        ok, message = pcall(function() vr:Vibrate(Enum.UserTransform.LeftHand, 0.5, -1) end)
        message = tostring(message)
        assert(not ok and string.find(message, "duration", 1, true), message)
        "#,
        "vr-comfort",
    );
    host.dispatch_instance_events();
    run_checked(
        &host,
        r#"
        for _, name in { "TurnMode", "LocomotionMode", "SnapTurnAngle", "ComfortVignette", "Seated", "WorldScale" } do
            assert(_G.changed[name], name .. " announced its change")
        end
        "#,
        "vr-comfort-changed",
    );
    let comfort = host.vr_comfort();
    assert_eq!(comfort.turn_mode, 1);
    assert_eq!(comfort.locomotion, 1);
    assert!(comfort.seated);
    assert_eq!(host.vr_world_scale_override(), Some(4.0));
}

#[test]
fn refresh_rate_requires_headset_support() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        local rates = vr:GetRefreshRates()
        assert(#rates == 4 and rates[3] == 120)
        local ok, message = pcall(function() vr:RequestRefreshRate(75) end)
        message = tostring(message)
        message = tostring(message)
        assert(not ok and string.find(message, "80, 90, 120, 144", 1, true), message)
        "#,
        "vr-refresh",
    );
}

#[test]
fn grab_and_throw_example_runs() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world.clone(), "Test").unwrap();
    host.set_vr_device(Some("Test Headset"));
    let mut frame = frame(0.0, 0);
    frame.origin = (Vec3::ZERO, Quat::IDENTITY);
    host.set_vr_frame(frame.clone());
    let docs = include_str!("../../../../../docs/guides/vr.md");
    let start = docs
        .find("### Grab and throw")
        .expect("the recipe is in the docs");
    let code = &docs[start..];
    let code = &code[code.find("```luau\n").unwrap() + 8..];
    let code = &code[..code.find("```").unwrap()];
    run_checked(
        &host,
        r#"
        local folder = Instance.new("Folder")
        folder.Name = "Grabbable"
        folder.Parent = world
        local ball = Object.block()
        ball.Name = "Ball"
        ball.Position = Vector3.new(0.8, -1, -1.2)
        ball.Parent = folder
        "#,
        "vr-grab-setup",
    );
    run_checked(&host, code, "vr-grab-recipe");
    let mut grabbed = frame.clone();
    grabbed.hands[1].pressed = VrButton::Grip.bit();
    grabbed.hands[1].velocity = Vec3::new(0.0, 3.0, -9.0);
    host.set_vr_frame(grabbed);
    run_checked(
        &host,
        r#"
        local ball = world.Grabbable.Ball
        assert(ball:GetComponent(RigidBody).Mode == Enum.BodyMode.Kinematic, "gripping near the ball picks it up")
        "#,
        "vr-grab-held",
    );
    let mut released = frame;
    released.hands[1].velocity = Vec3::new(0.0, 3.0, -9.0);
    host.set_vr_frame(released);
    run_checked(
        &host,
        r#"
        local ball = world.Grabbable.Ball
        local body = ball:GetComponent(RigidBody)
        assert(body.Mode == Enum.BodyMode.Dynamic, "letting go drops it")
        assert((body.LinearVelocity - Vector3.new(0, 3, -9)).Magnitude < 1e-3, "thrown with the hand's velocity: " .. tostring(body.LinearVelocity))
        "#,
        "vr-grab-thrown",
    );
}

#[test]
fn disconnect_releases_inputs_tracking_and_hardware_requests() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    let mut held = frame(1.0, VrButton::Trigger.bit() | VrButton::Primary.bit());
    held.hands[0].thumbstick = Vec2::Y;
    host.set_vr_frame(held);
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        _G.released = 0
        _G.axis = 1
        vr.RightHand.ButtonUp:Connect(function() _G.released += 1 end)
        game:GetService("Input").Changed:Connect(function(input)
            if input.KeyCode == Enum.KeyCode.Thumbstick1 then _G.axis = input.Position.Y end
        end)
        vr.RightHand:Vibrate(1)
    "#,
        "vr-disconnect-setup",
    );
    host.set_vr_device(None);
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        local input = game:GetService("Input")
        assert(not vr.VREnabled and not vr.RightHand.Connected and not vr.RightHand.Tracked)
        assert(not vr:GetUserTransformEnabled(Enum.UserTransform.Head))
        assert(vr.SessionState == Enum.VRSessionState.Idle and not vr.UserPresent)
        assert(not input:IsDown(Enum.KeyCode.ButtonR2) and not input:IsDown(Enum.KeyCode.ButtonA))
        assert(_G.released == 2 and _G.axis == 0)
        assert(vr.RightHand.Trigger == 0 and vr.RightHand.PointerDistance == nil)
    "#,
        "vr-disconnect",
    );
    assert!(host.take_vr_requests().is_empty());
}

#[test]
fn shared_gamepad_keys_stay_down_until_both_hands_release() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    run_checked(
        &host,
        r#"
        _G.began, _G.ended = 0, 0
        local input = game:GetService("Input")
        input.Began:Connect(function(key)
            if key.KeyCode == Enum.KeyCode.ButtonStart then _G.began += 1 end
        end)
        input.Ended:Connect(function(key)
            if key.KeyCode == Enum.KeyCode.ButtonStart then _G.ended += 1 end
        end)
    "#,
        "vr-shared-menu-setup",
    );
    let mut both = frame(0.0, VrButton::Menu.bit());
    both.hands[0].pressed = VrButton::Menu.bit();
    host.set_vr_frame(both);
    host.set_vr_frame(frame(0.0, VrButton::Menu.bit()));
    run_checked(
        &host,
        r#"
        assert(_G.began == 1 and _G.ended == 0)
        assert(game:GetService("Input"):IsDown(Enum.KeyCode.ButtonStart))
    "#,
        "vr-shared-menu-held",
    );
    host.set_vr_frame(frame(0.0, 0));
    run_checked(&host, "assert(_G.ended == 1)", "vr-shared-menu-released");
}

#[test]
fn profile_change_releases_previous_trackpad_mapping() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    let mut wand = frame(0.0, VrButton::Trackpad.bit());
    wand.hands[1].has_thumbstick = false;
    host.set_vr_frame(wand);
    run_checked(
        &host,
        "assert(game:GetService('Input'):IsDown(Enum.KeyCode.ButtonR3))",
        "vr-wand-click",
    );
    host.set_vr_frame(frame(0.0, 0));
    run_checked(
        &host,
        "assert(not game:GetService('Input'):IsDown(Enum.KeyCode.ButtonR3))",
        "vr-wand-release",
    );
}

#[test]
fn refresh_rate_rejects_invalid_values_without_device_data() {
    let (_world, host) = host();
    host.set_vr_device(Some("Test Headset"));
    run_checked(
        &host,
        r#"
        local vr = game:GetService("VR")
        for _, invalid in { 0, -90, math.huge, 0/0 } do
            assert(not pcall(function() vr:RequestRefreshRate(invalid) end))
        end
        vr:RequestRefreshRate(90)
    "#,
        "vr-invalid-refresh",
    );
    assert_eq!(host.take_vr_requests(), vec![VrRequest::RefreshRate(90.0)]);
}
