use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
#[cfg(feature = "astra-shell")]
use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::instance::InstanceOrigin;
use asterune_game_core::{ScriptHost, VrButton, VrFrameInput, VrHandInput, World};
use glam::{Quat, Vec2, Vec3};

use crate::app::client_scripts::{ensure_core_scripts, install_native};
use crate::app::core_ui::CoreUi;

fn client() -> ScriptHost {
    client_with_world(World::new_with_context(RuntimeContext::Client))
}

fn client_with_world(world: World) -> ScriptHost {
    let world = WorldRef::new(world);
    world
        .borrow_mut()
        .add_player_with_body(1, "Bowler", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    install_native(&mut world.borrow_mut(), true, None).unwrap();
    let host = ScriptHost::new_client(world, "VR controls").unwrap();
    host.set_local_player_id(1);
    host.set_gui_viewport((1280, 720));
    for _ in 0..20 {
        host.step(1.0 / 60.0);
    }
    host.set_vr_device(Some("Test headset"));
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    host
}

fn frame() -> VrFrameInput {
    let hand = VrHandInput {
        connected: true,
        profile: "OculusTouch".into(),
        has_thumbstick: true,
        grip: Some((Vec3::new(0.0, -1.0, -1.0), Quat::IDENTITY)),
        aim: Some((Vec3::new(0.0, -1.0, -1.0), Quat::IDENTITY)),
        ..Default::default()
    };
    VrFrameInput {
        head: Some((Vec3::ZERO, Quat::IDENTITY)),
        origin: (Vec3::new(0.0, 4.5, 0.0), Quat::IDENTITY),
        hands: [hand.clone(), hand],
        world_scale: 2.8,
        session_state: 3,
        user_present: true,
        ..Default::default()
    }
}

#[test]
fn tracking_loss_stops_controls_and_recovery_restores_held_input() {
    let host = client();
    check(
        &host,
        r#"
        local vr = game:GetService("VR")
        vr.LocomotionMode = Enum.VRLocomotion.Smooth
        vr.TurnMode = Enum.VRTurnMode.Smooth
    "#,
    );
    let mut input = frame();
    input.hands[0].thumbstick = Vec2::Y;
    input.hands[1].thumbstick = Vec2::X;
    input.hands[1].pressed = VrButton::Primary.bit();
    host.set_vr_frame(input.clone());
    host.step(1.0 / 60.0);
    assert!(host.control_intent().direction.z > 0.9);
    assert!(host.control_intent().jump);
    assert!(!host.take_vr_requests().is_empty());

    let mut lost = input.clone();
    for hand in &mut lost.hands {
        hand.grip = None;
        hand.aim = None;
    }
    host.set_vr_frame(lost);
    host.step(1.0 / 60.0);
    assert_eq!(host.control_intent().direction, Vec3::ZERO);
    assert!(!host.control_intent().jump);
    assert!(host.take_vr_requests().is_empty());

    host.set_vr_frame(input);
    host.step(1.0 / 60.0);
    assert!(host.control_intent().direction.z > 0.9);
    assert!(host.control_intent().jump);
}

fn check(host: &ScriptHost, source: &str) {
    host.run_internal(source, "VR controls assertion").unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
#[cfg(feature = "astra-shell")]
fn vr_menu_restores_position_after_tab_change() {
    let host = client();
    host.set_gui_viewport((1097, 686));
    host.set_vr_frame(frame());
    check(&host, "game:GetService('UI'):SetMenuIsOpen(true)");
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    let rail = host
        .world_ref()
        .borrow()
        .instances()
        .iter()
        .find(|node| node.name == "Tab_Audio")
        .expect("the menu's audio tab")
        .id;
    host.fire_gui_signal(rail, "Activated");
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    let world = host.world_ref().borrow();
    let page = world
        .instances()
        .iter()
        .find(|node| node.name == "MenuPage")
        .expect("the page");
    let InstanceComponent::GuiObject(gui) = &page.component else {
        panic!("the page is a GUI object");
    };
    assert_eq!(
        gui.position.map(|value| (value.scale, value.offset)),
        [(0.0, 12), (0.0, 60)],
        "the page comes to rest where it was"
    );
    drop(world);
    check(&host, "");
}

#[test]
fn vr_input_recovers_after_focus_loss_or_disconnect() {
    let host = client();
    check(
        &host,
        r#"game:GetService("VR").LocomotionMode = Enum.VRLocomotion.Smooth"#,
    );
    let mut frame = frame();
    frame.hands[0].thumbstick = Vec2::Y;
    frame.hands[1].pressed = VrButton::Primary.bit();
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    assert!(host.control_intent().direction.z > 0.9);
    assert!(host.control_intent().jump);

    frame.hands[0].pointer_on_gui = true;
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    assert_eq!(host.control_intent().direction, Vec3::ZERO);

    frame.hands[0].pointer_on_gui = false;
    frame.session_state = 2;
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    assert_eq!(host.control_intent().direction, Vec3::ZERO);
    assert!(!host.control_intent().jump);

    frame.session_state = 3;
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    assert!(host.control_intent().direction.z > 0.9);
    check(&host, r#"game:GetService("UI"):SetMenuIsOpen(true)"#);
    host.step(1.0 / 60.0);
    assert_eq!(host.control_intent().direction, Vec3::ZERO);
    check(&host, r#"game:GetService("UI"):SetMenuIsOpen(false)"#);

    host.set_vr_device(None);
    host.step(1.0 / 60.0);
    assert_eq!(host.control_intent().direction, Vec3::ZERO);
    host.set_vr_device(Some("Test headset"));
    host.set_vr_frame(frame);
    host.step(1.0 / 60.0);
    assert!(host.control_intent().direction.z > 0.9);
    check(&host, "");
}

#[test]
fn gui_capture_cancels_teleport() {
    let host = client();
    check(
        &host,
        r#"
        game:GetService("VR").LocomotionMode = Enum.VRLocomotion.Teleport
        _G.navigations = 0
        game:GetService("VR").NavigationRequested:Connect(function()
            _G.navigations += 1
        end)
        local floor = Object.block()
        floor:RemoveComponent(RigidBody)
        floor:GetComponent(Geometry).Size = Vector3.new(100, 1, 100)
        floor.Position = Vector3.new(0, -0.5, 0)
        floor.Parent = world
    "#,
    );
    let mut frame = frame();
    frame.hands[0].thumbstick = Vec2::Y;
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"assert(world.CurrentCamera:FindFirstChild("VRTeleportArc"), "aiming draws an arc")"#,
    );
    frame.hands[0].pointer_on_gui = true;
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"assert(_G.navigations == 0, "GUI ownership cancels the teleport")"#,
    );
    frame.hands[0].pointer_on_gui = false;
    host.set_vr_frame(frame.clone());
    host.step(1.0 / 60.0);
    frame.hands[0].thumbstick = Vec2::ZERO;
    host.set_vr_frame(frame);
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"assert(_G.navigations == 1, "a deliberate release still teleports")"#,
    );
}
