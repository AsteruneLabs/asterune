use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::schedule::Role;
use asterune_game_core::world::World;
use asterune_game_core::world_api::{Geometry, Object, Renderable, RigidBody, Vec3, WorldRead};

use super::shell;
use crate::test_support::{Bare, no_game};

fn press(host: &mut Bare, key_code: u32) {
    host.key(key_code, true);
    host.key(key_code, false);
}

fn settle(host: &mut Bare) {
    for _ in 0..30 {
        host.frame();
    }
}

fn layer(host: &Bare, name: &str) -> Option<bool> {
    let world = host.0.borrow();
    let read = WorldRead::new(&world);
    let ui = read.player_ui(1)?;
    let id = world.instances().find_first_child(ui.id(), name, false)?;
    match &world.node(id)?.component {
        asterune_game_core::instance::InstanceComponent::GuiLayer(layer) => Some(layer.enabled),
        _ => None,
    }
}

fn client() -> Bare {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().add_floor();
    world
        .borrow_mut()
        .add_player_with_body(1, "Player", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(1));
    world
        .borrow_mut()
        .install_game(Role::Client, shell::SCRIPTS, no_game)
        .unwrap();
    Bare(world, Role::Client)
}

#[test]
fn escape_toggles_menu_and_f9_opens_console() {
    let mut host = client();
    host.frame();
    assert_eq!(layer(&host, "ShellMenu"), Some(false));
    let free = |host: &Bare| {
        let world = host.0.borrow();
        WorldRead::new(&world).ui().unwrap().menu_is_open()
    };
    press(&mut host, 27);
    host.frame();
    assert_eq!(layer(&host, "ShellMenu"), Some(true));
    assert!(free(&host), "the pointer is the menu's");
    press(&mut host, 27);
    settle(&mut host);
    assert_eq!(layer(&host, "ShellMenu"), Some(false));
    assert!(!free(&host));

    assert_eq!(
        layer(&host, "ShellConsole"),
        None,
        "built when first asked for"
    );
    press(&mut host, 290);
    host.frame();
    assert_eq!(layer(&host, "ShellConsole"), Some(true));
    press(&mut host, 290);
    host.frame();
    assert_eq!(layer(&host, "ShellConsole"), Some(false));
}

#[test]
fn leave_request_reaches_host_once() {
    let mut world = World::new();
    assert!(world.take_core_actions().is_empty());
    asterune_game_core::world_api::WorldEdit::new(&mut world)
        .request_core_action(asterune_game_core::world_api::CoreActionRequest::LeaveGame);
    assert_eq!(
        world.take_core_actions(),
        [asterune_game_core::world_api::CoreActionRequest::LeaveGame],
        "the host hears it"
    );
    assert!(world.take_core_actions().is_empty(), "once");
}

#[test]
fn loading_overlay_waits_for_character() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().add_floor();
    world.borrow_mut().set_local_player_id(Some(1));
    world
        .borrow_mut()
        .install_game(Role::Client, shell::SCRIPTS, no_game)
        .unwrap();
    let mut host = Bare(world, Role::Client);
    let covered = |host: &Bare| {
        let world = host.0.borrow();
        let engine_ui = world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::EngineUI)
            .unwrap();
        world
            .instances()
            .find_first_child(engine_ui, "ShellLoading", false)
            .is_some()
    };
    host.frame();
    assert!(covered(&host), "joining: covered");
    host.0
        .borrow_mut()
        .add_player_with_body(1, "Player", Vec3::ZERO);
    settle(&mut host);
    assert!(!covered(&host), "the character is here: uncovered");
}

#[test]
fn multiplayer_hides_chat_without_relay() {
    let mut host = client();
    host.0.borrow_mut().set_networked(true);
    host.frame();
    assert!(!chat_shows(&host));
    assert_eq!(element(&host, "ShellTopbar", "TopbarChat"), None);
}

fn add_relay(host: &Bare) -> shell::ChatRelay {
    use asterune_game_core::world_api::{BindableEvent, Folder, NamedClass, WorldEdit};
    let mut world = host.0.borrow_mut();
    let mut scene = WorldEdit::new(&mut world);
    let shared = scene.shared().unwrap();
    let folder = scene
        .spawn(Folder::named(shell::RELAY_FOLDER), shared)
        .unwrap();
    for name in [
        shell::RELAY_SUBMITTED,
        shell::RELAY_CHATTED,
        shell::RELAY_SYSTEM,
    ] {
        scene.spawn(BindableEvent::named(name), folder).unwrap();
    }
    shell::chat_relay(&scene.read()).unwrap()
}

fn chat_shows(host: &Bare) -> bool {
    element(host, "ShellChat", "Chat").is_some_and(|(visible, _)| visible)
}

fn chat_input(host: &Bare) -> asterune_game_core::instance::InstanceId {
    let world = host.0.borrow();
    let ui = WorldRead::new(&world).player_ui(1).unwrap();
    let arena = world.instances();
    let gui = arena.find_first_child(ui.id(), "ShellChat", false).unwrap();
    arena.find_first_child(gui, "ChatBar", true).unwrap()
}

fn chat_lines(host: &Bare) -> Vec<String> {
    let rows: Vec<_> = {
        let world = host.0.borrow();
        let arena = world.instances();
        let mut rows: Vec<_> = arena
            .iter()
            .filter(|node| matches!(node.name.as_str(), "ChatLine" | "ChatNotice"))
            .map(|node| node.id)
            .collect();
        rows.sort_by_key(|id| match &world.node(*id).unwrap().component {
            asterune_game_core::instance::InstanceComponent::GuiObject(gui) => gui.layout_order,
            _ => 0,
        });
        rows
    };
    rows.into_iter().map(|id| gui_text(host, id)).collect()
}

fn gui_text(host: &Bare, id: asterune_game_core::instance::InstanceId) -> String {
    match &host.0.borrow().node(id).unwrap().component {
        asterune_game_core::instance::InstanceComponent::GuiObject(gui) => gui
            .text
            .as_ref()
            .map(|text| text.content().as_str().to_owned())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

#[test]
fn relayed_chat_window_submits_to_relay() {
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    let mut host = client();
    host.0.borrow_mut().set_networked(true);
    let relay = add_relay(&host);
    host.frame();
    assert!(chat_shows(&host));
    assert!(element(&host, "ShellTopbar", "TopbarChat").is_some());
    let input = chat_input(&host);
    host.0.borrow_mut().instances_mut().edit_gui(input, |gui| {
        gui.text.as_deref_mut().unwrap().text = "  gg  ".into();
    });
    host.0
        .borrow_mut()
        .native_mut()
        .unwrap()
        .push_gui_event(GuiEvent {
            target: input,
            kind: GuiEventKind::Submitted,
        });
    host.frame();
    let world = host.0.borrow();
    let (fired, _) = WorldRead::new(&world).bindable_fires_since(0);
    let submitted: Vec<_> = fired
        .iter()
        .filter(|fired| fired.is(relay.submitted))
        .map(|fired| fired.arguments[0].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(submitted, ["gg"]);
    drop(world);
    assert!(
        host.0.borrow_mut().take_chat_requests().is_empty(),
        "not said locally"
    );
}

#[test]
fn chat_window_shows_relayed_lines() {
    use asterune_game_core::world_api::{RemoteValue, WorldEdit};
    let mut host = client();
    host.0.borrow_mut().set_networked(true);
    let relay = add_relay(&host);
    host.frame();
    {
        let mut world = host.0.borrow_mut();
        let player = world.data_model.player_instance(1).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .fire_bindable(
                relay.chatted,
                (RemoteValue::Instance(player), "hi all".to_owned()),
            )
            .unwrap();
        scene
            .fire_bindable(
                relay.chatted,
                (RemoteValue::Instance(player), "<b>bold</b> & co".to_owned()),
            )
            .unwrap();
        scene
            .fire_bindable(relay.submitted, ("not a line".to_owned(),))
            .unwrap();
        scene
            .fire_bindable(relay.system.unwrap(), ("  Round over!  ".to_owned(),))
            .unwrap();
    }
    host.frame();
    assert_eq!(
        chat_lines(&host),
        ["Player  hi all", "Player  <b>bold</b> & co", "Round over!"]
    );
}

#[test]
fn chat_window_needs_hud_package() {
    let mut host = client();
    host.0
        .borrow_mut()
        .set_package_permissions([("@asterune/character".to_owned(), Vec::new())].into());
    host.frame();
    assert!(!chat_shows(&host));
    assert_eq!(element(&host, "ShellTopbar", "TopbarChat"), None);
}

#[test]
fn chat_displays_and_submits_messages() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    let mut host = client();
    host.frame();
    assert!(chat_shows(&host), "shown from the start");
    host.0.borrow_mut().record_chat(1, "hello there");
    host.frame();
    assert_eq!(chat_lines(&host), ["Player  hello there"]);
    let input = chat_input(&host);

    press(&mut host, 47);
    host.frame();
    let requested = match &host.0.borrow().node(input).unwrap().component {
        InstanceComponent::GuiObject(gui) => {
            gui.text_box.as_ref().map(|text_box| text_box.focus_request)
        }
        _ => None,
    };
    assert_eq!(requested, Some(1), "`/` asks for the keyboard");

    host.0.borrow_mut().instances_mut().edit_gui(input, |gui| {
        gui.text.as_deref_mut().unwrap().text = "gg".into();
    });
    host.0
        .borrow_mut()
        .native_mut()
        .unwrap()
        .push_gui_event(GuiEvent {
            target: input,
            kind: GuiEventKind::Submitted,
        });
    host.frame();
    assert_eq!(host.0.borrow_mut().take_chat_requests(), ["gg"]);
    assert_eq!(gui_text(&host, input), "", "the box is empty again");
}

#[test]
fn idle_chat_fades_until_next_message() {
    use asterune_game_core::instance::InstanceComponent;
    let mut host = client();
    let opacity = |host: &Bare| {
        let world = host.0.borrow();
        let ui = WorldRead::new(&world).player_ui(1).unwrap();
        let arena = world.instances();
        let gui = arena.find_first_child(ui.id(), "ShellChat", false).unwrap();
        let chat = arena.find_first_child(gui, "Chat", false).unwrap();
        match &world.node(chat).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.opacity,
            _ => panic!("a panel"),
        }
    };
    settle(&mut host);
    assert_eq!(opacity(&host), 1.0);
    for _ in 0..(60 * 9) {
        host.frame();
    }
    assert_eq!(opacity(&host), 0.0);
    host.0.borrow_mut().record_chat(1, "anyone?");
    settle(&mut host);
    assert_eq!(opacity(&host), 1.0);

    host.0
        .borrow_mut()
        .set_client_settings(serde_json::json!({ "chatFade": false }));
    for _ in 0..(60 * 9) {
        host.frame();
    }
    assert_eq!(opacity(&host), 1.0, "the player turned fading off");
}

#[test]
fn menu_handles_clicks_between_frames() {
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    let mut host = client();
    host.frame();
    press(&mut host, 27);
    host.frame();
    assert_eq!(layer(&host, "ShellMenu"), Some(true), "open");
    let close = {
        let world = host.0.borrow();
        let read = WorldRead::new(&world);
        let ui = read.player_ui(1).unwrap();
        let gui = world
            .instances()
            .find_first_child(ui.id(), "ShellMenu", false)
            .unwrap();
        world
            .instances()
            .find_first_child(gui, "MenuResume", true)
            .unwrap()
    };
    host.0
        .borrow_mut()
        .native_mut()
        .unwrap()
        .push_gui_event(GuiEvent {
            target: close,
            kind: GuiEventKind::Activated,
        });
    settle(&mut host);
    assert_eq!(
        layer(&host, "ShellMenu"),
        Some(false),
        "its button closed it"
    );
}

#[test]
fn nearby_prompt_displays_card() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::world_api::{ProximityPrompt, WorldEdit};
    let mut host = client();
    let panel = {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let panel = scene.spawn(Object::block(), root).unwrap();
        let _ = scene
            .object_mut(panel)
            .unwrap()
            .remove_component::<RigidBody>();
        scene
            .object_mut(panel)
            .unwrap()
            .set_position(Vec3::new(0.0, 0.0, 2.0))
            .unwrap();
        let mut object = scene.object_mut(panel).unwrap();
        let mut prompt = object.add_component::<ProximityPrompt>().unwrap();
        prompt.set_action_text("Open".into()).unwrap();
        prompt.set_object_text("Door".into()).unwrap();
        prompt.set_max_activation_distance(10.0).unwrap();
        prompt.set_requires_line_of_sight(false).unwrap();
        panel
    };
    host.frame();
    host.frame();
    let texts = |host: &Bare| -> Vec<String> {
        let world = host.0.borrow();
        let read = WorldRead::new(&world);
        let Some(ui) = read.player_ui(1) else {
            return Vec::new();
        };
        let Some(gui) = world
            .instances()
            .find_first_child(ui.id(), "ShellPrompts", false)
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut stack = vec![gui];
        while let Some(id) = stack.pop() {
            let node = world.node(id).unwrap();
            if let InstanceComponent::GuiObject(gui) = &node.component
                && let Some(text) = &gui.text
                && !text.text.is_empty()
            {
                found.push(text.text.clone());
            }
            stack.extend(node.children.iter().copied());
        }
        found.sort();
        found
    };
    assert_eq!(texts(&host), ["Door", "E", "Open"]);
    {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .object_mut(panel)
            .unwrap()
            .set_position(Vec3::new(0.0, 0.0, 200.0))
            .unwrap();
    }
    host.frame();
    host.frame();
    assert!(texts(&host).is_empty(), "{:?}", texts(&host));
}

fn element(host: &Bare, layer: &str, name: &str) -> Option<(bool, String)> {
    use asterune_game_core::instance::InstanceComponent;
    let world = host.0.borrow();
    let read = WorldRead::new(&world);
    let ui = read.player_ui(1)?;
    let gui = world.instances().find_first_child(ui.id(), layer, false)?;
    let id = world.instances().find_first_child(gui, name, true)?;
    match &world.node(id)?.component {
        InstanceComponent::GuiObject(gui) => Some((
            gui.visible,
            gui.text
                .as_ref()
                .map(|text| text.text.clone())
                .unwrap_or_default(),
        )),
        _ => None,
    }
}

#[test]
fn roster_sorts_by_name_ignoring_case() {
    let host = client();
    {
        let mut world = host.0.borrow_mut();
        for (id, name) in [(2, "tern"), (3, "Bo"), (4, "ada")] {
            world.add_player(id, name);
        }
        asterune_game_core::world_api::WorldEdit::new(&mut world)
            .player_mut(3)
            .unwrap()
            .set_display_name("Captain Bo".into())
            .unwrap();
    }
    let world = host.0.borrow();
    let rows: Vec<(i64, String, Option<String>)> = shell::roster(&WorldRead::new(&world))
        .into_iter()
        .map(|row| (row.player_id, row.name, row.detail))
        .collect();
    assert_eq!(
        rows,
        [
            (4, "ada".into(), None),
            (3, "Bo".into(), Some("Captain Bo".into())),
            (1, "Player".into(), None),
            (2, "tern".into(), None),
        ]
    );
}

#[test]
fn player_list_respects_tab_and_visibility_setting() {
    use asterune_game_core::world_api::WorldEdit;
    let mut host = client();
    host.0
        .borrow_mut()
        .add_player_with_body(2, "Ada", Vec3::new(4.0, 0.0, 0.0));
    host.frame();
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(true)
    );
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerCount").map(|e| e.1),
        Some("2".into())
    );

    press(&mut host, 9);
    settle(&mut host);
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(false),
        "Tab hides it"
    );
    press(&mut host, 9);
    settle(&mut host);
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(true),
        "and shows it"
    );

    crate::native::hud::set_enabled(
        &mut WorldEdit::new(&mut host.0.borrow_mut()),
        crate::native::hud::Piece::PlayerList,
        false,
    )
    .unwrap();
    settle(&mut host);
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(false),
        "the game turned it off"
    );
    press(&mut host, 9);
    settle(&mut host);
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(false),
        "Tab does nothing then"
    );
}

#[test]
fn shell_respects_builtin_ui_settings() {
    use asterune_game_core::world_api::{BuiltInUI, WorldEdit};
    let mut host = client();
    host.frame();
    assert!(chat_shows(&host));
    WorldEdit::new(&mut host.0.borrow_mut()).set_built_in_enabled(BuiltInUI::Chat, false);
    settle(&mut host);
    assert!(!chat_shows(&host), "chat follows its switch");
    WorldEdit::new(&mut host.0.borrow_mut()).set_built_in_enabled(BuiltInUI::Chat, true);
    host.frame();
    assert!(chat_shows(&host));

    WorldEdit::new(&mut host.0.borrow_mut()).set_built_in_enabled(BuiltInUI::GameMenu, false);
    press(&mut host, 27);
    host.frame();
    assert_eq!(
        layer(&host, "ShellMenu"),
        Some(false),
        "no menu while GameMenu is off"
    );
}

fn billboard(host: &Bare, name: &str) -> Option<bool> {
    use asterune_game_core::instance::InstanceComponent;
    let world = host.0.borrow();
    let read = WorldRead::new(&world);
    let ui = read.player_ui(1)?;
    let id = world.instances().find_first_child(ui.id(), name, false)?;
    match &world.node(id)?.component {
        InstanceComponent::GuiLayer(layer) => Some(layer.enabled),
        _ => None,
    }
}

#[test]
fn remote_nameplates_respect_display_rules() {
    let mut host = client();
    host.0
        .borrow_mut()
        .add_player_with_body(2, "Ada", Vec3::new(4.0, 0.0, 0.0));
    host.frame();
    assert_eq!(
        billboard(&host, "Nameplate1"),
        None,
        "none over one's own body"
    );
    assert_eq!(billboard(&host, "Nameplate2"), Some(true));
    let name = |host: &Bare| {
        use asterune_game_core::instance::InstanceComponent;
        let world = host.0.borrow();
        let ui = WorldRead::new(&world).player_ui(1).unwrap();
        let plate = world
            .instances()
            .find_first_child(ui.id(), "Nameplate2", false)
            .unwrap();
        let label = world
            .instances()
            .find_first_child(plate, "DisplayName", true)
            .unwrap();
        match &world.node(label).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.text.as_ref().unwrap().text.clone(),
            _ => String::new(),
        }
    };
    assert_eq!(name(&host), "Ada");

    host.0
        .borrow_mut()
        .move_player_to(2, Vec3::new(400.0, 0.0, 0.0));
    host.frame();
    assert_eq!(billboard(&host, "Nameplate2"), Some(false), "out of reach");

    host.0.borrow_mut().remove_player(2);
    host.frame();
    assert_eq!(billboard(&host, "Nameplate2"), None, "gone with the player");
}

fn toasts(host: &Bare) -> (usize, Option<String>) {
    use asterune_game_core::instance::InstanceComponent;
    let world = host.0.borrow();
    let ui = WorldRead::new(&world).player_ui(1).unwrap();
    let Some(layer) = world
        .instances()
        .find_first_child(ui.id(), "ShellNotices", false)
    else {
        return (0, None);
    };
    let Some(stack) = world.instances().find_first_child(layer, "Notices", true) else {
        return (0, None);
    };
    let visible = matches!(&world.node(stack).unwrap().component,
        InstanceComponent::GuiObject(gui) if gui.visible);
    if !visible {
        return (0, None);
    }
    let cards = world.node(stack).unwrap().children.clone();
    let first = cards.first().and_then(|card| {
        let message = world
            .instances()
            .find_first_child(*card, "NoticeMessage", true)?;
        match &world.node(message)?.component {
            InstanceComponent::GuiObject(gui) => gui.text.as_ref().map(|text| text.text.clone()),
            _ => None,
        }
    });
    (cards.len(), first)
}

#[test]
fn toast_notifications_expire() {
    use asterune_game_core::world_api::{BuiltInUI, Notice, WorldEdit};
    let notice = |message: &str| Notice {
        category: "game".into(),
        severity: "info".into(),
        message: message.into(),
        duration: Some(1.0),
        ..Notice::default()
    };
    let mut host = client();
    host.frame();
    assert_eq!(toasts(&host), (0, None));
    WorldEdit::new(&mut host.0.borrow_mut()).notify(notice("Round starts"));
    host.frame();
    assert_eq!(toasts(&host), (1, Some("Round starts".into())));
    WorldEdit::new(&mut host.0.borrow_mut()).notify(notice("Round starts"));
    host.frame();
    assert_eq!(toasts(&host).0, 1, "a repeat is not shown twice");

    settle(&mut host);
    click(&mut host, "ShellNotices", "NoticeDismiss");
    settle(&mut host);
    assert_eq!(toasts(&host).0, 0, "dismissed");

    WorldEdit::new(&mut host.0.borrow_mut()).notify(notice("Overtime"));
    host.frame();
    assert_eq!(toasts(&host).0, 1);
    for _ in 0..90 {
        host.frame();
    }
    assert_eq!(toasts(&host).0, 0, "its second is up");

    WorldEdit::new(&mut host.0.borrow_mut()).set_built_in_enabled(BuiltInUI::Notifications, false);
    WorldEdit::new(&mut host.0.borrow_mut()).notify(notice("Hidden"));
    host.frame();
    assert_eq!(toasts(&host).0, 0, "turned off");
    WorldEdit::new(&mut host.0.borrow_mut()).set_built_in_enabled(BuiltInUI::Notifications, true);
    host.frame();
    assert_eq!(toasts(&host).0, 0, "what came meanwhile is not shown");
}

#[test]
fn session_overlay_offers_retry_and_leave() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    use asterune_game_core::world_api::{CoreActionRequest, JoinStage, SessionStatus};
    let mut host = client();
    let find = |host: &Bare, name: &str| {
        let world = host.0.borrow();
        let engine_ui = world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::EngineUI)
            .unwrap();
        let cover = world
            .instances()
            .find_first_child(engine_ui, "ShellLoading", false)?;
        world.instances().find_first_child(cover, name, true)
    };
    let text = |host: &Bare, name: &str| {
        let id = find(host, name)?;
        match &host.0.borrow().node(id)?.component {
            InstanceComponent::GuiObject(gui) => gui.text.as_ref().map(|text| text.text.clone()),
            _ => None,
        }
    };
    host.0
        .borrow_mut()
        .set_session_status(SessionStatus::Loading {
            stage: JoinStage::Stream,
            progress: Some(0.45),
        });
    host.frame();
    assert_eq!(
        text(&host, "SessionStatus").as_deref(),
        Some("Loading the world… 45%")
    );

    host.0
        .borrow_mut()
        .set_session_status(SessionStatus::Failed {
            reason: "Lost connection".into(),
            entered: true,
            retry: true,
        });
    host.frame();
    assert_eq!(text(&host, "SheetTitle").as_deref(), Some("Disconnected"));
    assert_eq!(text(&host, "SheetBody").as_deref(), Some("Lost connection"));
    for (button, action) in [
        ("SessionRetry", CoreActionRequest::Rejoin),
        ("SessionLeave", CoreActionRequest::LeaveGame),
    ] {
        let target = find(&host, button).unwrap_or_else(|| panic!("{button}"));
        host.0
            .borrow_mut()
            .native_mut()
            .unwrap()
            .push_gui_event(GuiEvent {
                target,
                kind: GuiEventKind::Activated,
            });
        host.frame();
        assert_eq!(host.0.borrow_mut().take_core_actions(), [action]);
    }

    host.0
        .borrow_mut()
        .set_session_status(SessionStatus::Failed {
            reason: "Kicked".into(),
            entered: false,
            retry: false,
        });
    host.frame();
    assert_eq!(text(&host, "SheetTitle").as_deref(), Some("Couldn't join"));
    assert!(
        find(&host, "SessionRetry").is_none(),
        "no retry that cannot work"
    );

    host.0
        .borrow_mut()
        .set_session_status(SessionStatus::Playing);
    settle(&mut host);
    assert!(
        find(&host, "Session").is_none(),
        "playing, the character here: gone"
    );
}

#[test]
fn slow_join_shows_leave_option() {
    use asterune_game_core::world_api::{JoinStage, SessionStatus};
    let mut host = client();
    host.0
        .borrow_mut()
        .set_session_status(SessionStatus::Loading {
            stage: JoinStage::Connect,
            progress: None,
        });
    let offered = |host: &Bare| {
        host.0
            .borrow()
            .instances()
            .iter()
            .any(|node| node.name == "SessionLeave")
    };
    for _ in 0..(60 * 7) {
        host.frame();
    }
    assert!(!offered(&host));
    for _ in 0..(60 * 2) {
        host.frame();
    }
    assert!(offered(&host));
}

#[test]
fn menu_changes_settings_and_leaves() {
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    use asterune_game_core::world_api::{CoreActionRequest, CoreSettingValue};
    let mut host = client();
    host.0.borrow_mut().set_client_settings(serde_json::json!({
        "quality": "high", "volume": 0.5, "sensitivity": 1.0, "invertY": false,
    }));
    host.frame();
    press(&mut host, 27);
    host.frame();
    let click = |host: &mut Bare, name: &str| {
        let target = {
            let world = host.0.borrow();
            let ui = WorldRead::new(&world).player_ui(1).unwrap();
            let gui = world
                .instances()
                .find_first_child(ui.id(), "ShellMenu", false)
                .unwrap();
            name.split('/').fold(gui, |under, part| {
                world
                    .instances()
                    .find_first_child(under, part, true)
                    .unwrap_or_else(|| panic!("{name}"))
            })
        };
        host.0
            .borrow_mut()
            .native_mut()
            .unwrap()
            .push_gui_event(GuiEvent {
                target,
                kind: GuiEventKind::Activated,
            });
        host.frame();
    };
    click(&mut host, "Tab_Audio");
    let slider = {
        let world = host.0.borrow();
        let read = WorldRead::new(&world);
        world
            .instances()
            .iter()
            .filter(|node| node.name == "Slider")
            .map(|node| {
                asterune_game_core::world_api::Handle::<asterune_game_core::world_api::GuiObject>::new(
                    read.world_root().scene(),
                    node.id,
                )
            })
            .find(|slider| read.gui(*slider).unwrap().accessible_name() == "Volume")
            .expect("the volume's slider")
            .id()
    };
    host.0
        .borrow_mut()
        .native_mut()
        .unwrap()
        .push_gui_event(GuiEvent {
            target: slider,
            kind: GuiEventKind::Key(asterune_game_core::gui::focus::KeyChord::key(275)),
        });
    host.frame();
    click(&mut host, "Tab_Graphics");
    click(&mut host, "Setting_quality/Dropdown");
    click(&mut host, "OptionList/Option_medium");
    let asked: Vec<(String, CoreSettingValue)> = host
        .0
        .borrow_mut()
        .take_core_settings()
        .into_iter()
        .map(|request| (request.name, request.value))
        .collect();
    assert_eq!(
        asked,
        [
            ("volume".to_owned(), CoreSettingValue::Number(0.55)),
            (
                "quality".to_owned(),
                CoreSettingValue::Text("medium".into())
            ),
        ]
    );
    click(&mut host, "MenuLeave");
    assert!(
        host.0.borrow_mut().take_core_actions().is_empty(),
        "asks first"
    );
    click(&mut host, "ConfirmAction");
    assert_eq!(
        host.0.borrow_mut().take_core_actions(),
        [CoreActionRequest::LeaveGame]
    );
}

#[test]
fn topbar_opens_menu_list_and_chat() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    use asterune_game_core::world_api::{BuiltInUI, WorldEdit};
    let mut host = client();
    host.frame();
    let tap = |host: &mut Bare, name: &str| {
        let target = {
            let world = host.0.borrow();
            let ui = WorldRead::new(&world).player_ui(1).unwrap();
            let bar = world
                .instances()
                .find_first_child(ui.id(), "ShellTopbar", false)
                .unwrap();
            world
                .instances()
                .find_first_child(bar, name, true)
                .unwrap_or_else(|| panic!("{name}"))
        };
        host.0
            .borrow_mut()
            .native_mut()
            .unwrap()
            .push_gui_event(GuiEvent {
                target,
                kind: GuiEventKind::Activated,
            });
        settle(host);
    };
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(true)
    );
    tap(&mut host, "TopbarPlayers");
    assert_eq!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(false),
        "Players hides the list"
    );
    tap(&mut host, "TopbarChat");
    assert!(!chat_shows(&host), "Chat hides the chat");
    tap(&mut host, "TopbarChat");
    assert!(chat_shows(&host));
    let focus = match &host.0.borrow().node(chat_input(&host)).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui.text_box.as_ref().map(|text| text.focus_request),
        _ => None,
    };
    assert_eq!(focus, Some(1), "and opened, asks for the keyboard");
    tap(&mut host, "TopbarMenu");
    assert_eq!(layer(&host, "ShellMenu"), Some(true), "Menu opens the menu");

    WorldEdit::new(&mut host.0.borrow_mut()).set_built_in_enabled(BuiltInUI::Topbar, false);
    host.frame();
    assert_eq!(
        element(&host, "ShellTopbar", "Topbar").map(|e| e.0),
        Some(false),
        "turned off"
    );
}

#[test]
fn console_commands_inspect_and_change_scene() {
    use super::console_commands::run;
    use asterune_game_core::native::{App, ConsoleCommand};
    use asterune_game_core::world_api::WorldEdit;
    fn install(app: &mut App) -> asterune_game_core::native::Result {
        app.add_console_command(ConsoleCommand {
            name: "greet",
            help: "greet <name>: says hello",
            run: |_, words| Ok(format!("hello {}", words.join(" "))),
        });
        Ok(())
    }
    let mut world = World::new_with_context(RuntimeContext::Client);
    world.install_game(Role::Client, &[], install).unwrap();
    let mut scene = WorldEdit::new(&mut world);
    let root = scene.world_root();
    let part = scene.spawn(Object::block(), root).unwrap();
    scene.set_name(part, "Crate").unwrap();

    let tree = run(&mut scene, "tree World");
    assert_eq!(tree[0], "> tree World");
    assert!(
        tree.iter().any(|line| line.contains("Crate (Object)")),
        "{tree:?}"
    );
    assert_eq!(run(&mut scene, "find Crate")[1], "  World.Crate");
    assert_eq!(
        run(&mut scene, "set World.Crate Renderable.Transparency 0.5")[1],
        "World.Crate.Renderable.Transparency = 0.5"
    );
    assert_eq!(
        run(&mut scene, "get World.Crate Renderable.Transparency")[1],
        "World.Crate.Renderable.Transparency = 0.5"
    );
    assert!(run(&mut scene, "set World.Crate Collider.Sensor maybe")[1].starts_with("error:"));
    assert!(run(&mut scene, "set World.Crate Transparency 0.5")[1].starts_with("error:"));
    assert!(run(&mut scene, "get World.Nothing Name")[1].contains("nothing is at World.Nothing"));
    assert!(run(&mut scene, "stats")[1].contains("instances"));
    assert_eq!(run(&mut scene, "greet the world")[1], "hello the world");
    assert!(
        run(&mut scene, "help")
            .iter()
            .any(|line| line.starts_with("greet"))
    );
    assert!(run(&mut scene, "dance")[1].contains("not a command"));
}

#[test]
fn console_executes_submitted_command() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    let mut host = client();
    host.frame();
    press(&mut host, 290);
    host.frame();
    assert_eq!(layer(&host, "ShellConsole"), Some(true));
    let (input, text) = {
        let world = host.0.borrow();
        let ui = WorldRead::new(&world).player_ui(1).unwrap();
        let gui = world
            .instances()
            .find_first_child(ui.id(), "ShellConsole", false)
            .unwrap();
        let input = world
            .instances()
            .find_first_child(gui, "ConsoleInput", true)
            .unwrap();
        let panel = world.node(gui).unwrap().children[0];
        (input, world.node(panel).unwrap().children[0])
    };
    host.0.borrow_mut().instances_mut().edit_gui(input, |gui| {
        gui.text.as_deref_mut().unwrap().text = "find Nothing".into();
    });
    host.0
        .borrow_mut()
        .native_mut()
        .unwrap()
        .push_gui_event(GuiEvent {
            target: input,
            kind: GuiEventKind::Submitted,
        });
    host.frame();
    let shown = match &host.0.borrow().node(text).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui.text.as_ref().unwrap().text.clone(),
        _ => String::new(),
    };
    assert!(
        shown.ends_with("> find Nothing\nnothing is called Nothing"),
        "{shown}"
    );
}

#[test]
fn headset_enables_comfort_settings_and_laser() {
    use asterune_game_core::world_api::Quat;
    let mut host = client();
    host.0.borrow_mut().set_client_settings(serde_json::json!({
        "vrTurn": "smooth", "vrLaser": "dual", "vrHand": "left", "vrVignette": 0.2,
    }));
    host.frame();
    assert!(element(&host, "ShellTopbar", "Topbar").is_some_and(|e| e.0));

    host.0.borrow_mut().vr_mut().enabled = true;
    host.frame();
    {
        let world = host.0.borrow();
        let comfort = world.vr().comfort;
        assert_eq!(comfort.turn_mode, 1, "smooth turning");
        assert_eq!(comfort.laser_pointer, 2, "both hands point");
        assert_eq!(comfort.dominant_hand, 1, "left-handed");
        assert!((comfort.vignette - 0.2).abs() < 1e-6);
    }
    assert_eq!(
        element(&host, "ShellTopbar", "Topbar").map(|e| e.0),
        Some(false),
        "no desktop corners in a headset"
    );

    let beam = |host: &Bare| {
        let world = host.0.borrow();
        let read = WorldRead::new(&world);
        let beam = read
            .find_first_descendant::<Object>(read.game(), "RightHandBeam")
            .ok()
            .flatten()?;
        let look = read.component::<Renderable>(beam).ok()?;
        let shape = read.component::<Geometry>(beam).ok()?;
        Some((look.transparency, shape.size.x))
    };
    assert_eq!(beam(&host).map(|b| b.0), Some(1.0), "hidden off the panel");
    {
        let mut world = host.0.borrow_mut();
        let hand = &mut world.vr_mut().frame.hands[1];
        hand.connected = true;
        hand.grip = Some((Vec3::new(0.2, 1.2, 0.0), Quat::IDENTITY));
        hand.aim = hand.grip;
        hand.pointer_on_gui = true;
        hand.pointer_distance = Some(1.5);
    }
    host.frame();
    let (transparency, length) = beam(&host).unwrap();
    assert!(transparency < 1.0, "shown on the panel");
    assert!(length > 1.4 && length < 1.5, "reaches the panel: {length}");

    host.0.borrow_mut().vr_mut().enabled = false;
    host.frame();
    assert!(beam(&host).is_none(), "the chrome goes with the headset");
}

fn click(host: &mut Bare, layer: &str, name: &str) {
    use asterune_game_core::native::{GuiEvent, GuiEventKind};
    let target = {
        let world = host.0.borrow();
        let read = WorldRead::new(&world);
        let ui = read.player_ui(1).unwrap();
        let gui = world
            .instances()
            .find_first_child(ui.id(), layer, false)
            .unwrap();
        world
            .instances()
            .find_first_child(gui, name, true)
            .unwrap_or_else(|| panic!("{name} is not under {layer}"))
    };
    host.0
        .borrow_mut()
        .native_mut()
        .unwrap()
        .push_gui_event(GuiEvent {
            target,
            kind: GuiEventKind::Activated,
        });
}

#[test]
fn consumed_escape_skips_menu() {
    let mut host = client();
    host.frame();
    host.0.borrow_mut().set_input_assets(
        asterune_game_core::input_actions::InputAssets::from_json(
            r#"{ "actions": { "Pause": { "type": "Button" } },
                 "contexts": { "Game": { "default": true, "consume": true,
                     "mappings": [{ "action": "Pause", "input": "Key.Escape" }] } } }"#,
            None,
            "t",
        )
        .unwrap(),
    );
    press(&mut host, 27);
    host.frame();
    assert_eq!(
        layer(&host, "ShellMenu"),
        Some(false),
        "the game took Escape"
    );
    host.0.borrow_mut().remove_input_context("Game");
    press(&mut host, 27);
    host.frame();
    assert_eq!(
        layer(&host, "ShellMenu"),
        Some(true),
        "Escape is the menu's again"
    );
}

#[test]
fn menu_rebinds_key() {
    let mut host = client();
    host.0.borrow_mut().set_input_assets(
        asterune_game_core::input_actions::InputAssets::from_json(
            r#"{ "actions": { "Jump": { "type": "Button" } },
                 "contexts": { "Game": { "default": true,
                     "mappings": [{ "action": "Jump", "input": "Key.Space" }] } } }"#,
            None,
            "t",
        )
        .unwrap(),
    );
    host.frame();
    press(&mut host, 27);
    host.frame();
    click(&mut host, "ShellMenu", "Tab_Bindings");
    host.frame();
    click(&mut host, "ShellMenu", "BindingKey_Jump");
    host.frame();
    press(&mut host, 27);
    host.frame();
    assert_eq!(
        layer(&host, "ShellMenu"),
        Some(true),
        "Escape gave up the capture, not the menu"
    );
    assert!(host.0.borrow().input_bindings().user_bindings().is_empty());
    click(&mut host, "ShellMenu", "BindingKey_Jump");
    host.frame();
    press(
        &mut host,
        asterune_game_core::enums::enum_item_value("KeyCode", "F").unwrap(),
    );
    host.frame();
    assert_eq!(host.0.borrow().input_glyph("Jump").unwrap().text, "F");
    let saved = host.0.borrow_mut().take_core_settings();
    assert!(
        saved.iter().any(|request| request.name == asterune_game_core::input_actions::USER_BINDINGS_SETTING),
        "{saved:?}"
    );
}

#[cfg(feature = "astra")]
#[test]
fn hud_module_toggles_components() {
    use super::hud::{self, Piece};
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Server));
    asterune_game_core::game::mount_packages(
        &mut world.borrow_mut(),
        &[asterune_game_core::game::bundled_package("@asterune/hud", &[]).unwrap()],
    );
    let host = asterune_game_core::scripting::ScriptHost::new(world.clone(), "Hud").unwrap();
    let run = |source: &str| {
        host.run(source, "Server.Hud").unwrap();
        crate::test_support::no_errors(&host);
        let world = world.borrow();
        let read = WorldRead::new(&world);
        [Piece::PlayerList, Piece::Nameplates].map(|piece| hud::enabled(&read, piece))
    };
    let off = r#"
        local Hud = require("@asterune/hud")
        assert(Hud.PlayerList.Enabled and Hud.Nameplates.Enabled)
        Hud.Nameplates.Enabled = false
        assert(Hud.PlayerList.Enabled and not Hud.Nameplates.Enabled)
        assert(not pcall(function() Hud.PlayerList.Enabled = "no" end))
        assert(not pcall(function() Hud.PlayerList.Rows = {} end))
    "#;
    assert_eq!(run(off), [true, false]);
    let back = r#"require("@asterune/hud").Nameplates.Enabled = true"#;
    assert_eq!(run(back), [true, true]);
}

#[test]
fn missing_hud_disables_player_list() {
    let mut host = client();
    host.0
        .borrow_mut()
        .set_package_permissions([("@asterune/character".to_owned(), Vec::new())].into());
    host.frame();
    press(&mut host, 9);
    host.frame();
    assert_ne!(
        element(&host, "ShellPlayerList", "PlayerList").map(|e| e.0),
        Some(true),
        "Tab opens nothing"
    );
    assert!(!crate::native::hud::enabled(
        &WorldRead::new(&host.0.borrow()),
        crate::native::hud::Piece::Nameplates
    ));
    assert_eq!(element(&host, "ShellTopbar", "TopbarPlayers"), None);
    assert!(element(&host, "ShellTopbar", "TopbarMenu").is_some());
}

fn bubbles(
    host: &Bare,
) -> Vec<(
    Option<asterune_game_core::instance::InstanceId>,
    f32,
    bool,
    Vec<String>,
)> {
    use asterune_game_core::instance::InstanceComponent;
    let world = host.0.borrow();
    let Some(ui) = WorldRead::new(&world).player_ui(1) else {
        return Vec::new();
    };
    let texts = |root| {
        let mut found = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let node = world.node(id).unwrap();
            if let InstanceComponent::GuiObject(gui) = &node.component
                && let Some(text) = &gui.text
            {
                found.push(text.text.clone());
            }
            stack.extend(node.children.iter().copied());
        }
        found
    };
    world
        .node(ui.id())
        .unwrap()
        .children
        .iter()
        .filter_map(|id| {
            let node = world.node(*id)?;
            match &node.component {
                InstanceComponent::GuiLayer(layer) if node.name == "ChatBubble" => Some((
                    layer.adornee,
                    layer.view_offset[1],
                    layer.enabled,
                    texts(*id),
                )),
                _ => None,
            }
        })
        .collect()
}

#[test]
fn chat_bubble_appears_above_speaker() {
    use asterune_game_core::world_api::{BubbleColor, WorldEdit};
    let mut host = client();
    let body = host
        .0
        .borrow_mut()
        .add_player_with_body(2, "Ada", Vec3::new(4.0, 0.0, 0.0))
        .unwrap();
    host.0.borrow_mut().record_chat(2, "hi");
    host.frame();
    let (anchor, lift) = host.0.borrow().bubble_anchor(body).unwrap();
    let shown = bubbles(&host);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].0, Some(anchor));
    assert!(
        (shown[0].1 - (lift + 2.3)).abs() < 1e-4,
        "above the anchor's top"
    );
    assert!(shown[0].2);
    assert_eq!(shown[0].3, ["hi"]);

    let sign = {
        let mut world = host.0.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let sign = scene.spawn(Object::block(), root).unwrap();
        let _ = scene
            .object_mut(sign)
            .unwrap()
            .remove_component::<RigidBody>();
        scene
            .say_bubble(sign.upcast(), "For sale", BubbleColor::Green)
            .unwrap();
        sign
    };
    host.frame();
    let shown = bubbles(&host);
    assert_eq!(shown.len(), 2);
    assert!(
        shown
            .iter()
            .any(|(adornee, _, _, texts)| *adornee == Some(sign.id()) && texts == &["For sale"])
    );

    {
        let mut world = host.0.borrow_mut();
        WorldEdit::new(&mut world)
            .set_built_in_enabled(asterune_game_core::world_api::BuiltInUI::Chat, false);
    }
    host.frame();
    assert!(bubbles(&host).iter().all(|(_, _, shows, _)| !shows));

    for _ in 0..(6 * 60 + 5) {
        host.frame();
    }
    assert!(bubbles(&host).is_empty(), "gone after their time");
}

fn ui_scene(world: &WorldRef, key: &str, label: &str) {
    use asterune_game_core::scene::SceneTemplate;
    use asterune_game_core::scene::live::MemoryScenes;
    let json = format!(
        r#"{{ "class": "Frame", "name": "Card", "children": [ {{ "class": "TextLabel", "name": "{label}" }} ] }}"#
    );
    let blobs = asterune_game_core::blobs::MemoryBlobs::default();
    world.borrow_mut().set_scene_source(std::sync::Arc::new(
        MemoryScenes::new().with(SceneTemplate::from_json(key, &json, &blobs).unwrap()),
    ));
}

#[test]
fn custom_bubble_scene_renders_chat() {
    use asterune_game_core::world_api::ChatMut;
    let mut host = client();
    ui_scene(&host.0, "ui/Bubble", "Message");
    {
        let mut world = host.0.borrow_mut();
        let chat = world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::Chat)
            .unwrap();
        ChatMut::unchecked(&mut world, chat)
            .set_bubble("ui/Bubble".into())
            .unwrap();
    }
    host.0
        .borrow_mut()
        .add_player_with_body(2, "Ada", Vec3::new(4.0, 0.0, 0.0))
        .unwrap();
    host.0.borrow_mut().record_chat(2, "custom");
    host.frame();
    let shown = bubbles(&host);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        shown[0].3,
        ["custom"],
        "the game's label has the words, and nothing else draws"
    );
}

#[test]
fn custom_card_scene_renders_prompts() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::world_api::{PromptsMut, ProximityPrompt, WorldEdit};
    let mut host = client();
    ui_scene(&host.0, "ui/Card", "Action");
    {
        let mut world = host.0.borrow_mut();
        let prompts = world
            .data_model
            .get_service(asterune_game_core::instance::ClassId::Prompts)
            .unwrap();
        PromptsMut::unchecked(&mut world, prompts)
            .set_card("ui/Card".into())
            .unwrap();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let panel = scene.spawn(Object::block(), root).unwrap();
        let _ = scene
            .object_mut(panel)
            .unwrap()
            .remove_component::<RigidBody>();
        scene
            .object_mut(panel)
            .unwrap()
            .set_position(Vec3::new(0.0, 0.0, 2.0))
            .unwrap();
        let mut object = scene.object_mut(panel).unwrap();
        let mut prompt = object.add_component::<ProximityPrompt>().unwrap();
        prompt.set_action_text("Open".into()).unwrap();
        prompt.set_max_activation_distance(10.0).unwrap();
        prompt.set_requires_line_of_sight(false).unwrap();
    }
    host.frame();
    host.frame();
    let world = host.0.borrow();
    let ui = WorldRead::new(&world).player_ui(1).unwrap();
    let layer = world
        .instances()
        .find_first_child(ui.id(), "ShellPrompts", false)
        .unwrap();
    let card = world
        .instances()
        .find_first_child(layer, "Card", true)
        .expect("the game's card");
    let action = world
        .instances()
        .find_first_child(card, "Action", true)
        .unwrap();
    match &world.node(action).unwrap().component {
        InstanceComponent::GuiObject(gui) => assert_eq!(gui.text.as_ref().unwrap().text, "Open"),
        _ => panic!("a label"),
    }
    assert!(
        world
            .instances()
            .find_first_child(layer, "Prompt", true)
            .is_none(),
        "the engine's card is not drawn"
    );
}
