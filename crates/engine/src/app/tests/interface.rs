use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{InstanceComponent, InstanceOrigin};
use asterune_game_core::{ScriptHost, World};
use glam::Vec3;

use crate::app::client_scripts::ensure_core_scripts;
use crate::app::core_ui::{CoreUi, JoinStage, SessionStatus};

#[test]
fn engine_notice_reaches_chat_and_core_ui() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Alice", Vec3::ZERO);
    let ui = CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    asterune_game_core::game::mount_packages(
        &mut world.borrow_mut(),
        &[asterune_game_core::game::bundled_package("@asterune/hud", &[]).unwrap()],
    );
    let host = ScriptHost::new_client(world.clone(), "notices").unwrap();
    host.set_gui_viewport((1280, 720));
    for _ in 0..2 {
        host.step(1.0 / 60.0);
    }
    for _ in 0..650 {
        host.step(1.0 / 60.0);
    }
    ui.notify(
        &mut world.borrow_mut(),
        "chat",
        "error",
        "Filter unavailable; message not sent.",
    );
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
local card = root:FindFirstChild("Notice", true)
assert(card and card.Visible, "the notice must be on screen")
assert(card:FindFirstChild("NoticeIcon", true), "a severity glyph, not only a colour")
assert(card:FindFirstChild("NoticeTitle", true).Text == "Error")
assert(card:FindFirstChild("NoticeMessage", true).Text == "Filter unavailable; message not sent.")
"#,
        "notice-test",
    )
    .unwrap();
    let occurrences = || {
        world
            .borrow()
            .instances()
            .iter()
            .filter(|node| match &node.component {
                InstanceComponent::GuiObject(gui) => gui
                    .text
                    .as_ref()
                    .is_some_and(|text| text.text == "Filter unavailable; message not sent."),
                _ => false,
            })
            .count()
    };
    assert_eq!(
        occurrences(),
        2,
        "both the chat history and the toast render the notice"
    );

    let dismiss = {
        let world = world.borrow();
        let root = world.data_model.root;
        world
            .instances()
            .find_first_child(root, "NoticeDismiss", true)
            .expect("the toast carries a dismiss control")
    };
    host.fire_gui_signal(dismiss, "Activated");
    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
assert(root:FindFirstChild("Notice", true) == nil, "a dismissed notice leaves the tree")
"#,
        "notice-test",
    )
    .unwrap();
    assert_eq!(
        occurrences(),
        1,
        "and the scrollback keeps its line: a notice that was read still happened"
    );

    assert!(
        host.drain_logs().is_empty(),
        "notification UI must start and update cleanly"
    );
}

#[test]
fn session_overlay_phases_and_dialog_actions() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let ui = CoreUi::install(&mut world.borrow_mut().data_model, true).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "Obby Tower").unwrap();
    host.set_gui_viewport((1280, 720));
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
local cover = root:FindFirstChild("SessionCover", true)
assert(cover and cover.Visible, "a joining session is a loading screen")
assert(cover:FindFirstChild("SessionLight", true), "a wait of unknown length shows that it moves")
assert(cover:FindFirstChild("SessionStatus", true).Text == "Connecting…")
assert(root:FindFirstChild("SessionFailed", true) == nil)
assert(root:FindFirstChild("SessionLeave", true) == nil)
"#,
        "session-loading",
    )
    .unwrap();

    ui.sync(
        world.borrow_mut().instances_mut(),
        &SessionStatus::Loading {
            stage: JoinStage::Stream,
            progress: Some(0.5),
        },
    );
    for _ in 0..2 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
assert(root:FindFirstChild("SessionStatus", true).Text == "Loading the world… 50%")
assert(root:FindFirstChild("SessionFill", true).Size.X.Scale == 0.5, "a known wait fills the bar")
"#,
        "session-streaming",
    )
    .unwrap();

    ui.sync(
        world.borrow_mut().instances_mut(),
        &SessionStatus::Failed {
            reason: "The server took too long to load.".into(),
            entered: false,
            retry: true,
        },
    );
    for _ in 0..2 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
assert(root:FindFirstChild("SessionStatus", true) == nil, "the wait gives way to the sheet")
local sheet = root:FindFirstChild("SessionFailed", true)
assert(sheet, "a failed join is a sheet, not red text on the loading screen")
assert(sheet:FindFirstChild("SheetTitle", true).Text == "Couldn't join")
assert(sheet:FindFirstChild("SheetBody", true).Text == "The server took too long to load.")
"#,
        "session-failed",
    )
    .unwrap();

    let retry = {
        let world = world.borrow();
        let root = world.data_model.root;
        world
            .instances()
            .find_first_child(root, "SessionRetry", true)
            .expect("a retryable failure offers a retry")
    };
    host.fire_gui_signal(retry, "Activated");
    host.step(1.0 / 60.0);
    assert_eq!(
        world.borrow_mut().take_core_actions(),
        vec![asterune_game_core::CoreActionRequest::Rejoin],
    );

    let leave = {
        let world = world.borrow();
        let root = world.data_model.root;
        world
            .instances()
            .find_first_child(root, "SessionLeave", true)
            .expect("every failure offers a way out")
    };
    host.fire_gui_signal(leave, "Activated");
    host.step(1.0 / 60.0);
    assert_eq!(
        world.borrow_mut().take_core_actions(),
        vec![asterune_game_core::CoreActionRequest::LeaveGame],
    );

    ui.sync(world.borrow_mut().instances_mut(), &SessionStatus::Playing);
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
local ground = root:FindFirstChild("Session", true)
assert(ground.Visible and ground.Opacity == 1, "covered until the player is in the game")
"#,
        "session-arriving",
    )
    .unwrap();
    world.borrow_mut().add_player(1, "rendives");
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
local root = game:GetService("EngineUI"):FindFirstChild("AstGui")
local ground = root:FindFirstChild("Session", true)
assert(not ground.Visible, "the overlay is gone once there is a game")
"#,
        "session-playing",
    )
    .unwrap();
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "{logs:?}");
}
