use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{
    ClassId, GuiLayerComponent, InstanceComponent, InstanceId, InstanceOrigin,
};
use asterune_game_core::{CoreActionRequest, InputEvent, ScriptHost, World, gui};
use glam::Vec3;

use crate::app::client_scripts::ensure_core_scripts;
use crate::app::core_ui::CoreUi;
use crate::app::state::setup::window_title;
use crate::core_scripts::{CoreOverlay, OVERLAY_ATTRIBUTE};
use crate::{EngineConfig, render};

fn mount_interface_packages(world: &WorldRef) {
    asterune_game_core::game::mount_packages(
        &mut world.borrow_mut(),
        &[
            asterune_game_core::game::bundled_package("@asterune/character", &[]).unwrap(),
            asterune_game_core::game::bundled_package("@asterune/hud", &[]).unwrap(),
            asterune_game_core::game::bundled_package("@asterune/vr", &[]).unwrap(),
        ],
    );
}

struct Shell {
    world: WorldRef,
    host: ScriptHost,
    screen: InstanceId,
}

impl Shell {
    fn new(players: &[&str]) -> Self {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        world
            .borrow_mut()
            .add_player_with_body(1, players[0], Vec3::ZERO);
        for (id, name) in (2..).zip(&players[1..]) {
            world
                .borrow_mut()
                .data_model
                .on_player_join(id, name)
                .unwrap();
        }
        CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
        ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
        mount_interface_packages(&world);
        let host = ScriptHost::new_client(world.clone(), "shell").unwrap();
        host.set_gui_viewport((1920, 1080));
        let screen = {
            let world = world.borrow();
            let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
            world
                .instances()
                .find_first_child(engine_ui, "AstGui", false)
                .unwrap()
        };
        let shell = Self {
            world,
            host,
            screen,
        };
        shell.settle();
        shell
    }

    fn settle(&self) {
        for _ in 0..60 {
            self.host.step(1.0 / 60.0);
        }
    }

    fn find_in(&self, root: InstanceId, name: &str) -> Option<InstanceId> {
        let world = self.world.borrow();
        let arena = world.instances();
        arena.descendants(root).into_iter().find(|id| {
            let node = arena.get(*id).unwrap();
            node.name == name && matches!(node.component, InstanceComponent::GuiObject(_))
        })
    }

    fn find(&self, name: &str) -> Option<InstanceId> {
        self.find_in(self.screen, name)
    }

    fn get(&self, name: &str) -> InstanceId {
        self.find(name)
            .unwrap_or_else(|| panic!("the interface should hold {name}"))
    }

    fn visible(&self, name: &str) -> bool {
        let id = self.get(name);
        match &self.world.borrow().node(id).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.visible,
            _ => unreachable!(),
        }
    }

    fn text(&self, id: InstanceId) -> String {
        match &self.world.borrow().node(id).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.text.as_ref().unwrap().text.clone(),
            _ => unreachable!(),
        }
    }

    fn press(&self, id: InstanceId) {
        self.host.fire_gui_signal(id, "Activated");
        self.settle();
    }

    fn key(&self, key_code: u32) {
        self.host.dispatch_input(InputEvent {
            input_type: 8,
            state: 0,
            key_code,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
        self.settle();
    }

    fn assert_quiet(&self) {
        let logs = self.host.drain_logs();
        assert!(logs.is_empty(), "{logs:?}");
    }
}

const ESCAPE: u32 = 27;

#[test]
fn place_core_scripts_override_defaults() {
    use asterune_game_core::instance::ScriptComponent;

    let mut world = World::new_with_context(RuntimeContext::Client);
    let engine_ui = world
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap_or_else(|| {
            let id = world.instances_mut().allocate(
                ClassId::EngineUI,
                "EngineUI",
                InstanceComponent::None,
            );
            let root = world.data_model.root;
            world.instances_mut().set_parent(id, Some(root)).unwrap();
            id
        });
    let script = |source: &str| {
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            disabled: false,
            ..Default::default()
        })
    };
    let folder =
        world
            .instances_mut()
            .allocate(ClassId::Folder, "CoreScripts", InstanceComponent::None);
    world
        .instances_mut()
        .set_parent(folder, Some(engine_ui))
        .unwrap();
    let topbar = world.instances_mut().allocate(
        ClassId::ModuleScript,
        "TopbarController",
        script("return 'mine'"),
    );
    world
        .instances_mut()
        .set_parent(topbar, Some(folder))
        .unwrap();
    let screen = world.instances_mut().allocate(
        ClassId::ScreenGui,
        "AstGui",
        InstanceComponent::GuiLayer(GuiLayerComponent::default()),
    );
    world
        .instances_mut()
        .set_parent(screen, Some(engine_ui))
        .unwrap();
    let starter =
        world
            .instances_mut()
            .allocate(ClassId::Script, "StarterScript", script("-- mine"));
    world
        .instances_mut()
        .set_parent(starter, Some(screen))
        .unwrap();

    CoreUi::install(&mut world.data_model, false).unwrap();
    ensure_core_scripts(&mut world, InstanceOrigin::EngineDefault);

    let arena = world.instances();
    let named = |parent, name: &str| {
        arena
            .children(parent)
            .into_iter()
            .filter(|id| arena.get(*id).is_some_and(|node| node.name == name))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        named(engine_ui, "AstGui"),
        vec![screen],
        "the place's screen was shadowed by a second one"
    );
    assert_eq!(named(engine_ui, "CoreScripts"), vec![folder]);
    assert_eq!(named(screen, "StarterScript"), vec![starter]);
    let source = |id| match &arena.get(id).unwrap().component {
        InstanceComponent::Script(script) => script.source.clone(),
        _ => unreachable!(),
    };
    assert_eq!(source(topbar), "return 'mine'");
    assert_eq!(source(starter), "-- mine");
    assert_eq!(named(folder, "TopbarController"), vec![topbar]);
    assert!(
        !named(topbar, "TopbarView").is_empty(),
        "the client's children were not filled in under the place's module"
    );
    assert!(!named(folder, "GameUI").is_empty());
    assert!(!named(folder, "ChatController").is_empty());
}

#[test]
fn exported_game_window_title() {
    let config = |application: Option<crate::ApplicationMetadata>| EngineConfig {
        console: None,
        vr: None,
        vr_required: false,
        launch: crate::GameLaunch {
            game_name: "Tower Defense".into(),
            script_source: Some(String::new()),
            ..Default::default()
        },
        application,
        player: crate::LocalPlayer::named("Player"),
        ..Default::default()
    };
    let client = config(None);
    assert_eq!(
        window_title(&client, None),
        "Asterune \u{2014} Tower Defense"
    );
    assert_eq!(
        window_title(&client, Some("Lobby")),
        "Asterune \u{2014} Tower Defense \u{2014} Lobby"
    );
    let named_client = config(Some(crate::ApplicationMetadata::asterune_client()));
    assert_eq!(
        window_title(&named_client, None),
        "Asterune \u{2014} Tower Defense"
    );

    let game = config(Some(crate::ApplicationMetadata {
        application_id: "com.example.tower".into(),
        display_name: "Tower!".into(),
        version: "1.0.0".into(),
        vendor: None,
        icon: None,
        build_id: None,
    }));
    assert_eq!(window_title(&game, None), "Tower!");
    assert_eq!(window_title(&game, Some("Lobby")), "Tower! \u{2014} Lobby");
    assert!(!window_title(&game, Some("Lobby")).contains("Asterune"));
}

#[test]
fn deleted_default_core_script_not_installed() {
    let mut world = World::new_with_context(RuntimeContext::Client);
    let engine_ui = world
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap_or_else(|| {
            let id = world.instances_mut().allocate(
                ClassId::EngineUI,
                "EngineUI",
                InstanceComponent::None,
            );
            let root = world.data_model.root;
            world.instances_mut().set_parent(id, Some(root)).unwrap();
            id
        });
    let mut overlay = CoreOverlay::new();
    overlay
        .deleted
        .push("@asterune/core/CoreScripts/TopbarController".to_owned());
    world
        .instances_mut()
        .set_attribute(
            engine_ui,
            OVERLAY_ATTRIBUTE,
            asterune_game_core::reflection::Variant::String(overlay.to_json()),
        )
        .unwrap();

    CoreUi::install(&mut world.data_model, false).unwrap();
    ensure_core_scripts(&mut world, InstanceOrigin::EngineDefault);

    let arena = world.instances();
    let modules = arena
        .find_first_child(engine_ui, "CoreScripts", false)
        .unwrap();
    assert!(
        arena
            .find_first_child(modules, "TopbarController", false)
            .is_none(),
        "a deleted default was installed anyway"
    );
    assert!(!arena.iter().any(|node| node.name == "TopbarView"));
    assert!(
        arena
            .find_first_child(modules, "ChatController", false)
            .is_some()
    );
    assert!(arena.find_first_child(modules, "GameUI", false).is_some());
    let screen = arena.find_first_child(engine_ui, "AstGui", false).unwrap();
    assert!(
        arena
            .find_first_child(screen, "StarterScript", false)
            .is_some()
    );
}

#[test]
fn nested_module_with_default_name_not_adopted() {
    use asterune_game_core::instance::ScriptComponent;

    let mut world = World::new_with_context(RuntimeContext::Client);
    let engine_ui = world
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap_or_else(|| {
            let id = world.instances_mut().allocate(
                ClassId::EngineUI,
                "EngineUI",
                InstanceComponent::None,
            );
            let root = world.data_model.root;
            world.instances_mut().set_parent(id, Some(root)).unwrap();
            id
        });
    let folder =
        world
            .instances_mut()
            .allocate(ClassId::Folder, "CoreScripts", InstanceComponent::None);
    world
        .instances_mut()
        .set_parent(folder, Some(engine_ui))
        .unwrap();
    let widgets =
        world
            .instances_mut()
            .allocate(ClassId::Folder, "Widgets", InstanceComponent::None);
    world
        .instances_mut()
        .set_parent(widgets, Some(folder))
        .unwrap();
    let mine = world.instances_mut().allocate(
        ClassId::ModuleScript,
        "Controls",
        InstanceComponent::Script(ScriptComponent {
            source: "return 'mine'".into(),
            disabled: false,
            ..Default::default()
        }),
    );
    world
        .instances_mut()
        .set_parent(mine, Some(widgets))
        .unwrap();
    let stray = world.instances_mut().allocate(
        ClassId::ModuleScript,
        "TopbarView",
        InstanceComponent::Script(ScriptComponent {
            source: "return 'stray'".into(),
            disabled: false,
            ..Default::default()
        }),
    );
    world
        .instances_mut()
        .set_parent(stray, Some(folder))
        .unwrap();

    CoreUi::install(&mut world.data_model, false).unwrap();
    ensure_core_scripts(&mut world, InstanceOrigin::EngineDefault);

    let arena = world.instances();
    assert_eq!(
        arena.get(mine).unwrap().parent,
        Some(widgets),
        "the author's Controls moved"
    );
    assert_eq!(
        arena.get(stray).unwrap().parent,
        Some(folder),
        "the author's TopbarView moved"
    );
    let library = arena
        .find_first_child(folder, "GameUI", false)
        .expect("the interface library");
    let controls = arena
        .find_first_child(library, "Controls", false)
        .expect("its own Controls, installed");
    assert_ne!(controls, mine);
    assert_eq!(arena.origin(controls), InstanceOrigin::EngineDefault);
    assert_eq!(arena.origin(mine), InstanceOrigin::Authored);
    let topbar = arena
        .find_first_child(folder, "TopbarController", false)
        .unwrap();
    let view = arena
        .find_first_child(topbar, "TopbarView", false)
        .expect("the default view, under its controller");
    assert_ne!(view, stray);
}

#[test]
fn core_controllers_dispose_and_validate_notifications() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "player", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    mount_interface_packages(&world);
    let host = ScriptHost::new_client(world.clone(), "runtime-owners").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    host.drain_logs();
    host.run_internal(r#"
            local core = game:GetService("EngineUI").CoreScripts
            local A = require("@asterune/astrux")
            local UI = require(core.AsteruneUI)
            local Preferences = require(core.Preferences)
            local Scope = require("@asterune/runtime").Scope
            local hits = 0
            local first = Scope.new("First preference listener")
            local second = Scope.new("Second preference listener")
            Preferences.onChanged(first, "volume", function() first:close() end)
            Preferences.onChanged(second, "volume", function() hits += 1 end)
            Preferences.set("volume", 0.33)
            assert(hits == 1, "disconnect during preference dispatch skipped the next listener")
            second:close()
            assert(not pcall(function() Preferences.set("volume", 0/0) end))
            assert(not pcall(function() Preferences.set("volume", "bad") end))
            assert(Preferences.get("volume") == 0.33)
            local parent = Instance.new("ScreenGui", game:GetService("EngineUI"))
            local hud = game:GetService("Client").Packages["@asterune"].hud.Interface
            for _, module in { core.ChatController, core.GameMenuController, hud.NameplateController,
                hud.PlayerListController, core.TopbarController,
                core.NotificationsController, core.PromptsController, core.SessionController } do
                local root = require(module).start(parent)
                root:unmount()
                root:unmount()
                assert(root.scope.closed())
            end
            local anchor = A.ref()
            local report, readTooltip, readHover, enter, leave, componentScope
            local TooltipOwner = A.component("TooltipOwner", function(self)
                componentScope = self.scope
                readTooltip, report = UI.tooltipTracking(self, anchor)
                local part
                readHover, part = UI.hoverTracking(self)
                enter, leave = part("anchor")
                return function()
                    return UI.Frame({ hostProps = { [A.Ref] = anchor } })
                end
            end)
            local tooltipRoot = A.mount(TooltipOwner({}), parent)
            report({ label = "Anchor" }, anchor.current)
            assert(readTooltip().label == "Anchor")
            report(nil, nil)
            assert(readTooltip() == nil)
            enter()
            assert(readHover())
            leave()
            tooltipRoot:unmount()
            assert(componentScope.closed() and componentScope:live() == 0)
            parent:Destroy()
            local Notifications = require(core.Notifications)
            _G.validNotices = 0
            _G.noticeScope = Scope.new("Notice listener")
            Notifications.onNotice(_G.noticeScope, function(notice)
                if notice.message == "validated notice" then _G.validNotices += 1 end
            end)
            game:GetService("EngineUI"):SetAttribute("EngineNotices", json.encode({
                false, 4, { id = 1, message = "bad duration", duration = "forever" },
                { id = 2, message = "validated notice" },
            }))
            local progressParent = Instance.new("ScreenGui", game:GetService("EngineUI"))
            _G.progress = A.mount(UI.Progress({ state = { kind = "indeterminate" } }), progressParent)
            _G.progressParent = progressParent
            local frame = Instance.new("Frame", progressParent)
            _G.finishedTween = UI.Motion.to(frame, { Rotation = 90 }, TweenInfo.new(0.02))
        "#, "runtime-owners").unwrap();
    for _ in 0..300 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(r#"
            assert(_G.validNotices == 1)
            assert(_G.finishedTween.PlaybackState.Name == "Completed", "cleanup changed a completed tween to cancelled")
            _G.noticeScope:close()
            _G.progressParent:Destroy()
        "#, "runtime-dispose").unwrap();
    for _ in 0..120 {
        host.step(1.0 / 60.0);
    }
    host.run_internal("assert(_G.progress.scope.closed())", "parent-lifetime")
        .unwrap();
    let failures: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| {
            log.level == asterune_game_core::ScriptLogLevel::Error
                || log.message.contains("cleanup failed")
        })
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn game_script_reaches_core_notification_handler() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "player", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "SetCore").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    host.drain_logs();

    host.run(
        r#"
            local ok, err = pcall(function()
                game:GetService("UI"):SetCore("SendNotification", {
                    Title = "Treasure Hunt",
                    Text = "the chest has moved",
                    Duration = 3,
                })
            end)
            assert(ok, "SetCore failed: " .. tostring(err))
            assert(not pcall(function()
                game:GetService("UI"):RegisterSetCore("Mine", function() end)
            end), "a game script must not be able to register a core call")
            "#,
        "setcore",
    )
    .expect("the script runs");
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn prompt_surface_draws_and_hold_triggers_or_cancels() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "player", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "Prompts").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    host.drain_logs();

    let key = |state: u32| InputEvent {
        input_type: 8,
        state,
        key_code: 101,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    };
    let expect_no_errors = |host: &ScriptHost| {
        let errors: Vec<_> = host
            .drain_logs()
            .into_iter()
            .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
            .map(|log| log.message)
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
    };

    host.run(
        r#"
            local part = Object.block({ Parent = world })
            part:RemoveComponent(RigidBody)
            part.Position = Vector3.new(0, 0.56, 0.84)
            _G.prompt = part:AddComponent(ProximityPrompt)
            _G.prompt.RequiresLineOfSight = false
            _G.prompt.ActionText = "Open"
            _G.prompt.ObjectText = "Door"
            _G.prompt.HoldDuration = 0.2
            _G.triggered = 0
            _G.prompt.Triggered:Connect(function(player)
                assert(player.UserId == 1)
                _G.triggered += 1
            end)

            local other = Object.block({ Parent = world })
            other:RemoveComponent(RigidBody)
            other.Position = Vector3.new(0, 0.56, -0.84)
            _G.custom = other:AddComponent(ProximityPrompt)
            _G.custom.RequiresLineOfSight = false
            _G.custom.ActionText = "Mine"
            _G.custom.Style = Enum.ProximityPromptStyle.Custom
            "#,
        "prompt-world",
    )
    .expect("the script runs");
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    expect_no_errors(&host);

    host.run_internal(
        r#"
            local function cards(root, found)
                for _, child in root:GetChildren() do
                    if child.Name == "Prompt" then
                        table.insert(found, child)
                    end
                    cards(child, found)
                end
                return found
            end
            _G.cards = function()
                return cards(game:GetService("EngineUI"), {})
            end
            local drawn = _G.cards()
            assert(#drawn == 1, "one card for one default-styled prompt, got " .. #drawn)
            local card = drawn[1]
            assert(card.PromptKey.Text == "E", "the keycap shows the key")
            assert(card.PromptWords.ActionText.Text == "Open")
            assert(card.PromptWords.ObjectText.Text == "Door")
            assert(card:FindFirstChild("HoldTrack"), "a hold prompt draws a hold bar")
            assert(card.HoldTrack.HoldFill.Size.X.Scale == 0, "and it starts empty")
            "#,
        "prompt-drawn",
    )
    .expect("the check runs");
    expect_no_errors(&host);

    host.run(
        r#"
            _G.prompt.ActionText = "Buy"
            _G.prompt.ObjectText = "Ammo"
            "#,
        "prompt-retitle",
    )
    .expect("the script runs");
    host.step(1.0 / 60.0);
    host.run_internal(
        r#"
            local card = _G.cards()[1]
            assert(card.PromptWords.ActionText.Text == "Buy", card.PromptWords.ActionText.Text)
            assert(card.PromptWords.ObjectText.Text == "Ammo", card.PromptWords.ObjectText.Text)
            "#,
        "prompt-retitled",
    )
    .expect("the check runs");
    expect_no_errors(&host);

    host.dispatch_input(key(0));
    host.step(0.1);
    host.run_internal(
        r#"
            local fill = _G.cards()[1].HoldTrack.HoldFill.Size.X.Scale
            assert(fill > 0.2 and fill < 1, "the bar tracks the hold, got " .. fill)
            "#,
        "prompt-holding",
    )
    .expect("the check runs");
    host.dispatch_input(key(2));
    host.step(0.2);
    host.run_internal(
        r#"assert(_G.triggered == 0, "an early release cancels")"#,
        "prompt-cancelled",
    )
    .expect("the check runs");

    host.dispatch_input(key(0));
    host.step(0.21);
    host.dispatch_input(key(2));
    host.run_internal(
        r#"assert(_G.triggered == 1, tostring(_G.triggered))"#,
        "prompt-triggered",
    )
    .expect("the check runs");
    expect_no_errors(&host);

    host.run(r#"_G.prompt.Object:Destroy()"#, "prompt-removed")
        .expect("the check runs");
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"assert(#_G.cards() == 0, "the card goes with the prompt")"#,
        "prompt-cleared",
    )
    .expect("the check runs");
    expect_no_errors(&host);
}

#[test]
fn prompt_card_drawn_for_prompt_shown_before_start() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "player", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "Prompts").unwrap();
    host.set_gui_viewport((1920, 1080));
    host.run(
        r#"
            local part = Object.block({ Parent = world })
            part:RemoveComponent(RigidBody)
            part.Position = Vector3.new(0, 0.56, 0.84)
            local prompt = part:AddComponent(ProximityPrompt)
            prompt.RequiresLineOfSight = false
            prompt.ActionText = "Open"
            "#,
        "prompt-world",
    )
    .expect("the script runs");
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
            local core = game:GetService("EngineUI").CoreScripts
            _G.late = Instance.new("ScreenGui", game:GetService("EngineUI"))
            require(core.PromptsController).start(_G.late)
            local card = _G.late:FindFirstChild("Prompt", true)
            assert(card, "no card for a prompt already on show")
            assert(card.PromptWords.ActionText.Text == "Open")
            "#,
        "prompt-late",
    )
    .expect("the check runs");
}

#[cfg(feature = "dev-tools")]
#[test]
#[ignore]
fn capture_explorer() {
    use crate::render::GuiRenderData;

    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write explorer captures");
        return;
    };
    let shell = Shell::new(&["rendives", "haunt"]);
    let Shell {
        world,
        host,
        screen,
    } = &shell;
    let screen = *screen;

    let viewport = (1920u32, 1080u32);
    let dir = std::path::PathBuf::from(dir);
    let capture = |name: &str| {
        let data = {
            let world = world.borrow();
            GuiRenderData::from_arena_with_interaction_and_caret(
                world.instances(),
                viewport,
                (0.0, 0.0, 0.0, 0.0),
                None,
                None,
                None,
                false,
            )
        };
        eprintln!(
            "{name}: {} quads, {} ramps",
            data.quads.len(),
            data.gradients.len()
        );
        let Some(pixels) = render::render_gui_to_rgba(
            &data,
            viewport,
            [2.0 / 255.0, 2.0 / 255.0, 7.0 / 255.0, 1.0],
        ) else {
            eprintln!("no GPU adapter; skipping {name}");
            return;
        };
        let image = image::RgbaImage::from_raw(viewport.0, viewport.1, pixels).expect("rgba");
        let path = dir.join(name);
        image.save(&path).expect("save png");
        eprintln!("wrote {}", path.display());
    };

    for state in [0u32, 2] {
        host.dispatch_input(InputEvent {
            input_type: 8,
            state,
            key_code: 287,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
    }
    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    for line in host.drain_logs() {
        eprintln!("core: {line:?}");
    }
    capture("core-explorer.png");

    let row = {
        let world = world.borrow();
        world
            .instances()
            .find_first_child(screen, "ExplorerRow", true)
            .expect("the tree should have rows")
    };
    host.fire_gui_signal(row, "Activated");
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    capture("core-explorer-properties.png");

    host.fire_gui_input_signal(
        row,
        "InputBegan",
        InputEvent {
            input_type: 1,
            state: 0,
            key_code: 0,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
    );
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    for line in host.drain_logs() {
        eprintln!("core: {line:?}");
    }
    capture("core-explorer-menu.png");
}

#[cfg(feature = "dev-tools")]
#[test]
fn explorer_lists_and_edits_place() {
    let directory = asterune_testkit::scratch_path("explorer");
    let _ = std::fs::remove_dir_all(&directory);
    unsafe { std::env::set_var(asterune_env::DEV_SAVE_DIR.name(), &directory) };

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    let target = world
        .borrow_mut()
        .spawn(asterune_game_core::world_api::Object::block());
    {
        let mut world = world.borrow_mut();
        let world_root = world.world_root_id();
        world.node_mut(target).unwrap().name = "Quarry".into();
        world.set_instance_parent(target, Some(world_root));
        let arena = world.instances_mut();
        let prompt = arena
            .fresh_builtin(
                target,
                asterune_game_core::instance::object::ComponentKind::ProximityPrompt,
            )
            .unwrap();
        arena.add_builtin(target, prompt).unwrap();
    }
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let screen = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .expect("the core screen")
    };
    let host = ScriptHost::new_client(world.clone(), "explorer").unwrap();
    host.set_gui_viewport((1920, 1080));
    let settle = |frames: u32| {
        for _ in 0..frames {
            host.step(1.0 / 60.0);
        }
        let errors: Vec<String> = host
            .drain_logs()
            .into_iter()
            .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
            .map(|log| log.message)
            .collect();
        assert!(
            errors.is_empty(),
            "the explorer logged errors:\n{}",
            errors.join("\n")
        );
    };
    settle(30);

    let find = |name: &str| -> Option<InstanceId> {
        world
            .borrow()
            .instances()
            .find_first_child(screen, name, true)
    };
    let visible = |id: InstanceId| -> bool {
        match &world.borrow().node(id).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.visible,
            other => panic!("not a GuiObject: {other:?}"),
        }
    };

    let window = find("Explorer").expect("the explorer mounts with the rest of the CoreUI");
    assert!(!visible(window), "it starts closed");

    let press_f6 = || {
        for state in [0u32, 2] {
            host.dispatch_input(InputEvent {
                input_type: 8,
                state,
                key_code: 287,
                position: Vec3::ZERO,
                delta: Vec3::ZERO,
            });
        }
    };
    press_f6();
    settle(30);
    assert!(visible(window), "F6 opens it");

    let row_named = |text: &str| -> Option<InstanceId> {
        let world = world.borrow();
        let rows = world
            .instances()
            .find_first_child(screen, "ExplorerRows", true)?;
        world
            .instances()
            .descendants(rows)
            .into_iter()
            .find(|id| {
                let node = world.node(*id);
                node.is_some_and(|node| {
                    node.name == "RowName"
                        && match &node.component {
                            InstanceComponent::GuiObject(gui) => {
                                gui.text.as_ref().is_some_and(|run| run.text == text)
                            }
                            _ => false,
                        }
                })
            })
            .and_then(|label| world.node(label))
            .and_then(|node| node.parent)
    };
    assert!(row_named("World").is_some(), "the services are listed");
    let part_row =
        row_named("Quarry").expect("world opens on the first open, so its parts are rows");

    host.fire_gui_signal(part_row, "Activated");
    settle(20);
    assert!(
        find("Property_Name").is_some() && find("Property_Collider.Sensor").is_some(),
        "an Object's properties and its components' are listed"
    );
    assert!(
        find("Property_Geometry.Size").is_some(),
        "including the two anyone came to change"
    );
    assert!(find("Property_ProximityPrompt.ActionText").is_some());

    let sensor = || {
        world
            .borrow()
            .object(target)
            .unwrap()
            .collider
            .as_ref()
            .is_some_and(|collider| collider.sensor)
    };
    assert!(!sensor());
    let switch = {
        let world = world.borrow();
        let row = world
            .instances()
            .find_first_child(screen, "Property_Collider.Sensor", true)
            .unwrap();
        world
            .instances()
            .find_first_child(row, "PropertySwitch", true)
            .expect("a boolean gets a switch")
    };
    host.fire_gui_signal(switch, "Activated");
    settle(20);
    assert!(sensor(), "flicking the switch makes it a sensor");

    let box_id = {
        let world = world.borrow();
        let row = world
            .instances()
            .find_first_child(screen, "Property_Geometry.Size", true)
            .unwrap();
        world
            .instances()
            .find_first_child(row, "FieldBox", true)
            .expect("a Vector3 gets a field")
    };
    {
        let mut world = world.borrow_mut();
        if let Some(node) = world.node_mut(box_id)
            && let InstanceComponent::GuiObject(gui) = &mut node.component
            && let Some(run) = &mut gui.text
        {
            run.text = "5, 6, 7".into();
        }
    }
    host.run_internal(
        r#"
    local Astrux = require("@asterune/astrux")
    rendersBefore = Astrux.renders()
    "#,
        "count-resize-renders",
    )
    .unwrap();
    let drag = |name: &str, dx: i32, dy: i32| {
        let grip = find(name).expect("the window grip");
        host.fire_gui_signal(grip, "Pressed");
        host.fire_gui_pointer_signal(grip, "PointerMoved", 0, 0);
        host.fire_gui_pointer_signal(grip, "PointerMoved", dx, dy);
        host.fire_gui_signal(grip, "Released");
    };
    drag("ExplorerResize", 200, 100);
    host.run_internal(
        r#"
    local window = game:GetService("EngineUI"):FindFirstChild("AstGui"):FindFirstChild("Explorer", true)
    assert(window.Size == UDim2.fromOffset(900, 570))
    assert(require("@asterune/astrux").renders() == rendersBefore, "pointer movement must not reconcile the explorer")
    local field = window:FindFirstChild("Property_Geometry.Size", true):FindFirstChild("FieldBox", true)
    assert(field.Text == "5, 6, 7", "resizing must preserve the unfinished edit")
    "#,
        "resized-editor",
    )
    .unwrap();
    drag("ExplorerResize", -2000, -2000);
    host.run_internal(
        r#"
    local window = game:GetService("EngineUI"):FindFirstChild("AstGui"):FindFirstChild("Explorer", true)
    assert(window.Size == UDim2.fromOffset(440, 260), "minimum window size")
    assert(window:FindFirstChild("ExplorerTreePane", true).Size.X.Offset == 265,
        "shrinking clamps the splitter so both panes remain usable")
    "#,
        "resize-minimum",
    )
    .unwrap();
    drag("ExplorerSplitter", -2000, 0);
    host.run_internal(r#"
    local window = game:GetService("EngineUI"):FindFirstChild("AstGui"):FindFirstChild("Explorer", true)
    assert(window:FindFirstChild("ExplorerTreePane", true).Size.X.Offset == 170)
    local row = window:FindFirstChild("Property_Geometry.Size", true)
    local label = row:FindFirstChild("PropertyLabel", true)
    local editor = row:FindFirstChild("PropertyField", true)
    assert(label.AbsoluteSize.X >= 84 and label.AbsoluteSize.X <= 150)
    assert(editor.AbsolutePosition.X >= label.AbsolutePosition.X + label.AbsoluteSize.X)
    assert(editor.AbsoluteSize.X > 0)
    assert(editor.AbsolutePosition.X + editor.AbsoluteSize.X <= row.AbsolutePosition.X + row.AbsoluteSize.X)
    assert(row:FindFirstChild("FieldBox", true).Text == "5, 6, 7")
    assert(require("@asterune/astrux").renders() == rendersBefore, "splitter movement must not reconcile either")
    "#, "split-editor-columns").unwrap();
    drag("ExplorerResize", 560, 410);
    settle(20);
    host.run_internal(
        r#"
    local window = game:GetService("EngineUI"):FindFirstChild("AstGui"):FindFirstChild("Explorer", true)
    assert(window.Size == UDim2.fromOffset(1000, 670), "a refresh must retain the dragged size")
    local row = window:FindFirstChild("Property_Geometry.Size", true)
    assert(row:FindFirstChild("PropertyLabel", true).AbsoluteSize.X == 150, "wide label is capped")
    assert(row:FindFirstChild("FieldBox", true).Text == "5, 6, 7")
    "#,
        "resize-after-refresh",
    )
    .unwrap();
    host.fire_gui_focus_lost(box_id, true);
    settle(20);
    let size = world.borrow().object(target).unwrap().size();
    assert!(
        (size - Vec3::new(5.0, 6.0, 7.0)).length() < 1e-4,
        "typing three numbers resizes the part, got {size:?}"
    );

    host.fire_gui_input_signal(
        part_row,
        "InputBegan",
        InputEvent {
            input_type: 1,
            state: 0,
            key_code: 0,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        },
    );
    settle(20);
    let save = find("Save").expect("the right-click menu offers a save");
    host.fire_gui_signal(save, "Activated");
    settle(20);
    let written = directory.join("Quarry.astx");
    let bytes = std::fs::read(&written)
        .unwrap_or_else(|error| panic!("no file at {}: {error}", written.display()));
    let loaded = asterune_game_core::serialize::load_astx(&bytes).expect("and it loads");
    assert_eq!(loaded.iter().count(), 1, "one part, and nothing above it");
    assert_eq!(loaded.iter().next().unwrap().name, "Quarry");

    press_f6();
    settle(30);
    assert!(!visible(window), "F6 closes it");
    let _ = std::fs::remove_dir_all(&directory);
}

#[cfg(feature = "dev-tools")]
#[test]
fn explorer_sort_updates_on_rename_and_reparent() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "explorer sort").unwrap();
    host.run_internal(
        r#"
local scripts = game:GetService("EngineUI"):WaitForChild("CoreScripts")
local Model = require(scripts:WaitForChild("ExplorerController"):WaitForChild("ExplorerModel"))
local folder = Instance.new("Folder", world)
folder.Name = "SortFixture"
local beta = Instance.new("Folder", folder)
beta.Name = "Beta"
local alpha = Instance.new("Folder", folder)
alpha.Name = "Alpha"
local model = Model.create()
model.setExpanded(world, true)
model.setExpanded(folder, true)
local function names()
    local rows = model.rows(1000)
    assert(rows[1].instance == world, "World stays first")
    local names = {}
    for _, row in rows do
        if row.instance.Parent == folder then
            table.insert(names, row.instance.Name)
        end
    end
    return table.concat(names, ",")
end
assert(names() == "Alpha,Beta")
alpha.Name = "Zulu"
assert(names() == "Beta,Zulu", "a name snapshot must not outlive one sort")
beta.Parent = world
assert(names() == "Zulu", "reparenting removes the old row")
beta:Destroy()
folder:Destroy()
"#,
        "explorer-sort",
    )
    .unwrap();
    assert!(host.drain_logs().is_empty());
}

#[cfg(feature = "dev-tools")]
#[test]
fn explorer_virtualizes_large_branch() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    for index in 0..600 {
        let mut world = world.borrow_mut();
        let world_root = world.world_root_id();
        let part = world.spawn(asterune_game_core::world_api::Object::block());
        world.node_mut(part).unwrap().name = format!("Brick{index}");
        world.set_instance_parent(part, Some(world_root));
    }
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let screen = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .expect("the core screen")
    };
    let host = ScriptHost::new_client(world.clone(), "explorer rows").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    for state in [0u32, 2] {
        host.dispatch_input(InputEvent {
            input_type: 8,
            state,
            key_code: 287,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
    }
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors.is_empty(),
        "the explorer logged errors:\n{}",
        errors.join("\n")
    );

    let borrowed_world = world.borrow();
    let arena = borrowed_world.instances();
    let rows = arena
        .find_first_child(screen, "ExplorerRows", true)
        .expect("the tree pane");
    let drawn = arena
        .descendants(rows)
        .into_iter()
        .filter(|id| {
            arena
                .get(*id)
                .is_some_and(|node| node.name == "ExplorerRow")
        })
        .count();
    assert!(drawn > 0, "it draws the rows it can show");
    assert!(
        drawn < 80,
        "six hundred parts under an open world, and the pane built {drawn} rows"
    );
    let canvas = match &arena.get(rows).unwrap().component {
        InstanceComponent::GuiObject(gui) => {
            gui.scrolling.as_ref().expect("a scroller").canvas_size[1].offset
        }
        other => panic!("not a scroller: {other:?}"),
    };
    assert!(
        canvas > drawn as i32 * 32,
        "the canvas describes the whole list, not the window"
    );
    let grip = arena
        .find_first_child(screen, "ExplorerResize", true)
        .unwrap();
    drop(borrowed_world);
    host.fire_gui_signal(grip, "Pressed");
    host.fire_gui_pointer_signal(grip, "PointerMoved", 0, 0);
    host.fire_gui_pointer_signal(grip, "PointerMoved", 280, 160);
    for _ in 0..5 {
        host.step(1.0 / 60.0);
    }
    let topology = world.borrow().instances().topology_revision();
    for frame in 0..120 {
        let offset = if frame % 2 == 0 { 0 } else { 1 };
        host.fire_gui_pointer_signal(grip, "PointerMoved", 280 - offset * 280, 160 - offset * 160);
        host.step(1.0 / 60.0);
    }
    host.fire_gui_signal(grip, "Released");
    assert_eq!(
        world.borrow().instances().topology_revision(),
        topology,
        "resizing within retained overscan must not churn row instances"
    );
    host.run_internal(r#"
    local view = game:GetService("EngineUI"):FindFirstChild("AstGui"):FindFirstChild("ExplorerRows", true)
    local rowCount = 0
    local lastBottom = 0
    for _, row in view:GetDescendants() do
        if row.Name == "ExplorerRow" then
            rowCount += 1
            lastBottom = math.max(lastBottom, row.Position.Y.Offset + row.Size.Y.Offset)
        end
    end
    assert(rowCount < 80, "resizing keeps the row pool bounded")
    assert(lastBottom >= view.CanvasPosition.Y + view.AbsoluteSize.Y, "no blank rows at the resized edge")
    "#, "resize-virtualized-rows").unwrap();
    for scroll in [2000, 5000, 0] {
        host.run_internal(
            &format!(
                r#"game:GetService("EngineUI"):FindFirstChild("AstGui")
                    :FindFirstChild("ExplorerRows", true).CanvasPosition = Vector2.new(0, {scroll})"#
            ),
            "scroll-resized-tree",
        )
        .unwrap();
        for _ in 0..5 {
            host.step(1.0 / 60.0);
        }
        host.run_internal(r#"
    local view = game:GetService("EngineUI"):FindFirstChild("AstGui"):FindFirstChild("ExplorerRows", true)
    local first, last, count = math.huge, 0, 0
    for _, row in view:GetDescendants() do
        if row.Name == "ExplorerRow" then
            count += 1
            first = math.min(first, row.Position.Y.Offset)
            last = math.max(last, row.Position.Y.Offset + row.Size.Y.Offset)
        end
    end
    assert(count < 80 and count > 0)
    assert(first <= view.CanvasPosition.Y and last >= view.CanvasPosition.Y + view.AbsoluteSize.Y,
        "scrolling in either direction fills the resized viewport")
    "#, "scrolled-virtualized-rows").unwrap();
    }
    assert!(
        host.drain_logs()
            .iter()
            .all(|log| log.level != asterune_game_core::ScriptLogLevel::Error)
    );
}

#[cfg(not(feature = "dev-tools"))]
#[test]
fn explorer_requires_dev_tools() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let (screen, modules) = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        (
            world
                .instances()
                .find_first_child(engine_ui, "AstGui", false)
                .unwrap(),
            world
                .instances()
                .find_first_child(engine_ui, "CoreScripts", false)
                .unwrap(),
        )
    };
    assert!(
        world
            .borrow()
            .instances()
            .find_first_child(modules, "ExplorerController", true)
            .is_none(),
        "the explorer's Astra is not installed"
    );
    let host = ScriptHost::new_client(world.clone(), "no explorer").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors.is_empty(),
        "the bootstrap complained:\n{}",
        errors.join("\n")
    );
    assert!(
        world
            .borrow()
            .instances()
            .find_first_child(screen, "Explorer", true)
            .is_none(),
        "and no window is mounted"
    );
    assert!(
        world
            .borrow()
            .instances()
            .find_first_child(screen, "Topbar", true)
            .is_some(),
        "the topbar still mounts"
    );
}

fn written(shell: &Shell, name: &str) -> Vec<asterune_game_core::CoreSettingValue> {
    let requests = shell.world.borrow_mut().take_core_settings();
    requests
        .into_iter()
        .filter(|request| request.name == name)
        .map(|request| request.value)
        .collect()
}

#[test]
fn menu_dropdown_changes_setting() {
    use asterune_game_core::CoreSettingValue;

    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    let row = shell.get("Setting_quality");
    let part = |name| shell.find_in(row, name).unwrap();
    assert_eq!(shell.text(part("Value")), "Ultra");
    written(&shell, "quality");

    shell.press(part("Dropdown"));
    assert!(written(&shell, "quality").is_empty(), "it only opens");
    shell.press(shell.get("Option_low"));
    assert_eq!(shell.text(part("Value")), "Performance");
    assert_eq!(
        written(&shell, "quality"),
        [CoreSettingValue::Text("low".into())]
    );
    assert!(shell.find("OptionList").is_none());
    shell.assert_quiet();
}

#[test]
fn menu_segment_changes_setting() {
    use asterune_game_core::CoreSettingValue;

    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    let row = shell.get("Setting_upscaler");
    written(&shell, "upscaler");
    shell.press(shell.find_in(row, "Option_spatial").unwrap());
    assert_eq!(
        written(&shell, "upscaler"),
        [CoreSettingValue::Text("spatial".into())]
    );
    shell.assert_quiet();
}

#[test]
fn menu_details_follow_pointer() {
    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    let about = || shell.text(shell.get("DetailsTitle"));
    assert_eq!(about(), "Quality preset", "the page's first row");
    shell
        .host
        .fire_gui_signal(shell.get("Setting_cloudQuality"), "PointerEntered");
    shell.settle();
    assert_eq!(about(), "Cloud quality");
    shell.press(shell.get("Tab_Audio"));
    assert_eq!(about(), "Volume");
    shell.assert_quiet();
}

#[test]
fn hud_steps_aside_for_menu() {
    let shell = Shell::new(&["rendives"]);
    let hud = ["Topbar", "PlayerList", "Chat"];
    assert!(hud.iter().all(|piece| shell.visible(piece)));
    shell.key(ESCAPE);
    for piece in hud {
        assert!(!shell.visible(piece), "{piece}");
    }
    shell.key(ESCAPE);
    assert!(hud.iter().all(|piece| shell.visible(piece)));
    shell.assert_quiet();
}

#[test]
fn menu_tab_replaces_page() {
    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    assert_eq!(shell.text(shell.get("PageTitle")), "Graphics");
    assert!(shell.find("Setting_quality").is_some());

    shell.press(shell.get("Tab_Audio"));
    assert_eq!(shell.text(shell.get("PageTitle")), "Audio");
    assert!(shell.find("Setting_volume").is_some());
    assert!(shell.find("Setting_quality").is_none());
    shell.assert_quiet();
}

#[test]
fn segmented_track_highlights_open_cell() {
    use asterune_game_core::gui::resolve_gui_layout;
    use asterune_game_core::instance::{InstanceComponent, ScriptComponent};

    const TRACK_SCRIPT: &str = r#"
local Astrux = require("@asterune/astrux")
local CoreScripts = game:GetService("EngineUI"):WaitForChild("CoreScripts")
local UI = require(CoreScripts:WaitForChild("AsteruneUI"))

local open = "Graphics"
local root = Astrux.createRoot(script.Parent, "TrackCase")
local function render()
    root:render(UI.Segmented({
        Name = "Case",
        Position = UDim2.fromOffset(40, 40),
        items = { "Graphics", "Audio", "Controls" },
        value = open,
        onChange = function(id)
            open = id
            render()
        end,
    }))
end
render()
"#;

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let screen = {
        let mut world = world.borrow_mut();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let screen = world.instances_mut().allocate(
            ClassId::ScreenGui,
            "TrackGui",
            InstanceComponent::GuiLayer(Default::default()),
        );
        let _ = world.instances_mut().set_parent(screen, Some(engine_ui));
        let script = world.instances_mut().allocate(
            ClassId::Script,
            "TrackScript",
            InstanceComponent::Script(ScriptComponent {
                source: TRACK_SCRIPT.to_owned(),
                disabled: false,
                runs_on: asterune_game_core::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        let _ = world.instances_mut().set_parent(script, Some(screen));
        screen
    };
    let host = ScriptHost::new_client(world.clone(), "segmented").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    assert!(host.drain_logs().is_empty(), "the track mounted cleanly");

    let find = |name: &str| {
        let world = world.borrow();
        world
            .instances()
            .find_first_child(screen, name, true)
            .unwrap_or_else(|| panic!("the track should contain {name}"))
    };
    let rect_of = |id| {
        let world = world.borrow();
        resolve_gui_layout(
            world.instances(),
            screen,
            (1920, 1080),
            (0.0, 0.0, 0.0, 0.0),
        )
        .into_iter()
        .find(|layout| layout.instance_id == id)
        .map(|layout| (layout.x, layout.w))
        .expect("laid out")
    };

    let lit = find("TabLit");
    let (graphics_x, _) = rect_of(find("Tab_Graphics"));
    let (audio_x, _) = rect_of(find("Tab_Audio"));
    let (lit_x, _) = rect_of(lit);
    assert!(
        (lit_x - graphics_x).abs() < 1.0,
        "the track opens on its first section: {lit_x} vs {graphics_x}"
    );

    host.fire_gui_signal(find("Tab_Audio"), "Activated");
    for _ in 0..3 {
        host.step(1.0 / 60.0);
    }
    let (cell_moving_x, _) = rect_of(lit);
    assert!(
        cell_moving_x > lit_x && cell_moving_x < audio_x - 1.0,
        "the lit cell is on its way to Audio: {cell_moving_x} between {lit_x} and {audio_x}"
    );

    for _ in 0..90 {
        host.step(1.0 / 60.0);
    }
    let (audio_x, audio_w) = rect_of(find("Tab_Audio"));
    let (cell_x, cell_w) = rect_of(lit);
    assert!(
        (cell_x - audio_x).abs() < 1.0,
        "it arrives on the cell: {cell_x} vs {audio_x}"
    );
    assert!(
        (cell_w - audio_w).abs() < 1.0,
        "and takes the cell's width, which is why it can slide between cells \
             of different widths at all: {cell_w} vs {audio_w}"
    );

    assert!(
        host.drain_logs().is_empty(),
        "nothing logged while it moved"
    );
}

#[test]
fn preference_change_reaches_shell() {
    use asterune_game_core::CoreSettingValue;

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Server));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "settings write").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    let _ = world.borrow_mut().take_core_settings();
    host.run_internal(
        r#"
            local CoreScripts = game:GetService("EngineUI"):WaitForChild("CoreScripts")
            local Preferences = require(CoreScripts:WaitForChild("Preferences"))
            Preferences.set("quality", "low")
            Preferences.set("volume", 0.25)
            Preferences.set("vsync", false)
            Preferences.set("vsync", false)
            "#,
        "settings-write",
    )
    .unwrap();
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    let requests = world.borrow_mut().take_core_settings();
    let named = |name: &str| {
        requests
            .iter()
            .find(|request| request.name == name)
            .unwrap_or_else(|| panic!("{name} should have reached the shell"))
    };
    assert_eq!(named("quality").value, CoreSettingValue::Text("low".into()));
    assert_eq!(named("volume").value, CoreSettingValue::Number(0.25));
    assert_eq!(named("vsync").value, CoreSettingValue::Bool(false));
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.name == "vsync")
            .count(),
        1,
        "an unchanged preference should not be sent twice"
    );
}

#[test]
fn gated_setting_row_follows_switch() {
    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    assert!(
        shell.find("Setting_frameCap").is_none(),
        "with vertical sync on the display paces the frames"
    );

    let sync = shell.get("Setting_vsync");
    shell.press(shell.find_in(sync, "Switch").unwrap());
    assert!(shell.find("Setting_frameCap").is_some());
    shell.assert_quiet();
}

#[test]
fn stored_settings_seed_preferences() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    {
        let mut world = world.borrow_mut();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        assert!(
            world
                .instances()
                .attribute(engine_ui, "ClientSettings")
                .is_some(),
            "the shell should publish the stored settings"
        );
        world
            .instances_mut()
            .set_attribute(
                engine_ui,
                "ClientSettings",
                asterune_game_core::reflection::Variant::String(
                    r#"{"quality":"ultra","volume":0.3,"nonsense":1,"showFps":"yes"}"#.into(),
                ),
            )
            .unwrap();
    }
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "settings seed").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
            local CoreScripts = game:GetService("EngineUI"):WaitForChild("CoreScripts")
            local Preferences = require(CoreScripts:WaitForChild("Preferences"))
            assert(Preferences.get("quality") == "ultra", "stored quality")
            assert(Preferences.get("volume") == 0.3, "stored volume")
            assert(Preferences.get("nonsense") == nil, "unknown name")
            assert(Preferences.get("showFps") == true, "wrong type keeps the default")
            "#,
        "settings-seed",
    )
    .unwrap();
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    assert!(
        !world
            .borrow_mut()
            .take_core_settings()
            .iter()
            .any(|request| request.name == "quality"),
        "seeding should not write the stored value back"
    );
}

#[test]
fn settings_list_receives_pointer_under_overlay() {
    use crate::render::gui_input::{collect_gui_layouts, hit_test};

    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));

    let rows = shell.get("MenuRows");
    let world = shell.world.borrow();
    let arena = world.instances();
    let layouts = collect_gui_layouts(arena, (1920, 1080), (0.0, 0.0, 0.0, 0.0));
    let area = layouts
        .iter()
        .find(|layout| layout.instance_id == rows)
        .unwrap();
    let point = (area.x + area.w * 0.5, area.y + area.h * 0.5);
    let hit = hit_test(&layouts, point).expect("something is under the pointer");
    let scroller = std::iter::successors(Some(hit.instance_id), |id| arena.get(*id)?.parent)
        .find(|id| arena.get(*id).unwrap().class == ClassId::ScrollingFrame);
    assert_eq!(
        scroller,
        Some(rows),
        "the wheel should find the list, not {:?}",
        arena.get(hit.instance_id).map(|node| node.name.clone())
    );
}

#[test]
fn settings_list_scrolls_to_end() {
    use crate::render::gui_input::collect_gui_layouts;

    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    let rows = shell.get("MenuRows");
    let last = shell.get("Setting_volumetricFog");
    let edges = |id| {
        let world = shell.world.borrow();
        let layouts = collect_gui_layouts(world.instances(), (1920, 1080), (0.0, 0.0, 0.0, 0.0));
        layouts
            .iter()
            .find(|layout| layout.instance_id == id)
            .map(|layout| (layout.y, layout.y + layout.h))
            .unwrap()
    };
    assert!(
        edges(last).0 > edges(rows).1,
        "the page is longer than its room"
    );

    shell
        .world
        .borrow_mut()
        .instances_mut()
        .edit_gui(rows, |gui| {
            gui.scrolling.as_mut().unwrap().canvas_position[1] = 100_000.0;
        });
    shell.settle();
    assert!(
        edges(last).0 >= edges(rows).0 && edges(last).1 <= edges(rows).1 + 1.0,
        "the last row {:?} is not inside {:?}",
        edges(last),
        edges(rows)
    );
}

#[test]
fn escape_closes_choices_before_menu() {
    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    shell.press(shell.get("Tab_Graphics"));
    let row = shell.get("Setting_quality");
    shell.press(shell.find_in(row, "Dropdown").unwrap());
    assert!(shell.find("OptionList").is_some());
    shell.key(ESCAPE);
    assert!(shell.find("OptionList").is_none());
    assert!(shell.visible("GameMenu"));
    shell.assert_quiet();
}

#[test]
fn escape_cancels_leave_prompt_before_closing_menu() {
    let shell = Shell::new(&["rendives"]);
    shell.key(ESCAPE);
    assert!(shell.visible("GameMenu"));
    shell.press(shell.get("MenuLeave"));
    assert!(shell.find("ConfirmSheet").is_some());

    shell.key(ESCAPE);
    assert!(shell.find("ConfirmSheet").is_none());
    assert!(shell.visible("GameMenu"));
    shell.key(ESCAPE);
    assert!(!shell.visible("GameMenu"));
    assert!(shell.world.borrow_mut().take_core_actions().is_empty());

    shell.key(ESCAPE);
    shell.press(shell.get("MenuLeave"));
    shell.press(shell.get("ConfirmAction"));
    assert_eq!(
        shell.world.borrow_mut().take_core_actions(),
        [CoreActionRequest::LeaveGame]
    );
    assert!(!shell.visible("GameMenu"));
    shell.assert_quiet();
}

#[test]
fn multiplayer_omits_local_chat() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Player", Vec3::ZERO);
    crate::app::client_scripts::install_client_shell(&mut world.borrow_mut(), true).unwrap();
    let host = ScriptHost::new_client(world.clone(), "network shell").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    let world = world.borrow();
    let ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
    let screen = world
        .instances()
        .find_first_child(ui, "AstGui", false)
        .unwrap();
    assert!(
        world
            .instances()
            .find_first_child(screen, "ChatBar", true)
            .is_none()
    );
    assert!(host.drain_logs().is_empty());
}

#[test]
fn multiplayer_chat_window_follows_relay() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Player", Vec3::ZERO);
    world.borrow_mut().set_local_player_id(Some(1));
    crate::app::client_scripts::install_client_shell(&mut world.borrow_mut(), true).unwrap();
    mount_interface_packages(&world);
    let host = ScriptHost::new_client(world.clone(), "relayed shell").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
        local screen = game:GetService("EngineUI"):FindFirstChild("AstGui")
        local panel = screen:FindFirstChild("Chat", true)
        assert(panel, "hud mounts the window")
        assert(not panel.Visible, "hidden without a relay")
        local folder = Instance.new("Folder")
        folder.Name = "Chat"
        for _, name in { "Submitted", "Chatted", "System" } do
            local event = Instance.new("BindableEvent")
            event.Name = name
            event.Parent = folder
        end
        folder.Parent = game:GetService("Shared")
        "#,
        "relay-on",
    )
    .unwrap();
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    use asterune_game_core::world_api::{BindableEvent, Folder, RemoteValue, WorldEdit, WorldRead};
    let event = |name: &str| {
        let world = world.borrow();
        let read = WorldRead::new(&world);
        let shared = read.shared().unwrap();
        let folder = read
            .find_first_child::<Folder>(shared, "Chat")
            .unwrap()
            .unwrap();
        read.find_first_child::<BindableEvent>(folder, name)
            .unwrap()
            .unwrap()
    };
    {
        let (chatted, system) = (event("Chatted"), event("System"));
        let mut world = world.borrow_mut();
        let player = world.data_model.player_instance(1).unwrap();
        let mut scene = WorldEdit::new(&mut world);
        scene
            .fire_bindable(
                chatted,
                (RemoteValue::Instance(player), "relayed hi".to_owned()),
            )
            .unwrap();
        scene
            .fire_bindable(system, ("  Round over!  ".to_owned(),))
            .unwrap();
    }
    for _ in 0..5 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
        local screen = game:GetService("EngineUI"):FindFirstChild("AstGui")
        local panel = screen:FindFirstChild("Chat", true)
        assert(panel.Visible, "shown with a relay")
        local shown = {}
        for _, part in panel:GetDescendants() do
            if part.Name == "ChatLine" then
                shown[part.AccessibleName] = true
            elseif part:IsA("TextLabel") and part.Visible then
                shown[part.Text] = true
            end
        end
        assert(shown["Player: relayed hi"], "the relayed line is in the history")
        assert(shown["Round over!"], "the System line is in the history")
        "#,
        "relay-shown",
    )
    .unwrap();

    let input = {
        let world = world.borrow();
        world
            .instances()
            .iter()
            .find(|node| node.name == "ChatBar")
            .map(|node| node.id)
            .expect("the composer")
    };
    let submitted = event("Submitted");
    let (_, sent_from) = WorldRead::new(&world.borrow()).bindable_fires_since(0);
    world.borrow_mut().instances_mut().edit_gui(input, |gui| {
        gui.text.as_deref_mut().unwrap().text = "  hello relay ".into()
    });
    host.fire_gui_focus_lost(input, true);
    host.step(1.0 / 60.0);
    let (fired, _) = WorldRead::new(&world.borrow()).bindable_fires_since(sent_from);
    let sent: Vec<_> = fired
        .iter()
        .filter(|fired| fired.is(submitted))
        .map(|fired| fired.args::<(String,)>())
        .collect();
    assert_eq!(sent, [Some(("hello relay".to_owned(),))]);
    assert!(
        host.drain_core_chat_requests().is_empty(),
        "not said through the engine"
    );
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn chat_idle_fade() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    mount_interface_packages(&world);
    let host = ScriptHost::new_client(world.clone(), "chat dwell").unwrap();
    host.set_gui_viewport((1920, 1080));

    let chat = {
        for _ in 0..60 {
            host.step(1.0 / 60.0);
        }
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let screen = world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .unwrap();
        world
            .instances()
            .find_first_child(screen, "Chat", true)
            .expect("@asterune/hud should mount the chat panel")
    };
    let opacity = || {
        let world = world.borrow();
        let InstanceComponent::GuiObject(gui) = &world.node(chat).unwrap().component else {
            panic!("the chat panel must be a GuiObject")
        };
        gui.opacity
    };

    assert!(opacity() > 0.95, "chat should arrive fully visible");

    for _ in 0..(60 * 11) {
        host.step(1.0 / 60.0);
    }
    assert!(
        opacity() < 0.05,
        "chat should have faded out after going unused, got {}",
        opacity()
    );

    host.fire_player_chatted(1, "anyone there?");
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    assert!(
        opacity() > 0.95,
        "a message should bring chat back, got {}",
        opacity()
    );

    host.fire_gui_pointer_signal(chat, "PointerEntered", 100, 100);
    for _ in 0..(60 * 11) {
        host.step(1.0 / 60.0);
    }
    assert!(
        opacity() > 0.95,
        "chat should stay while the pointer is over it, got {}",
        opacity()
    );
    host.fire_gui_pointer_signal(chat, "PointerExited", 100, 400);
    for _ in 0..(60 * 11) {
        host.step(1.0 / 60.0);
    }
    assert!(
        opacity() < 0.05,
        "chat should fade once the pointer leaves, got {}",
        opacity()
    );

    assert!(host.drain_logs().is_empty(), "chat must run cleanly");
}

#[test]
fn faded_chat_panel_receives_pointer() {
    use crate::render::gui_input::{collect_gui_layouts, hit_test};

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    mount_interface_packages(&world);
    let host = ScriptHost::new_client(world.clone(), "chat hover").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..(60 * 12) {
        host.step(1.0 / 60.0);
    }

    let viewport = (1920u32, 1080u32);
    let chat = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let screen = world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .unwrap();
        world
            .instances()
            .find_first_child(screen, "Chat", true)
            .expect("@asterune/hud should mount the chat panel")
    };
    let point = {
        let world = world.borrow();
        let layouts = collect_gui_layouts(world.instances(), viewport, (0.0, 0.0, 0.0, 0.0));
        let panel = layouts
            .iter()
            .find(|layout| layout.instance_id == chat)
            .expect("the chat panel should be laid out even while faded");
        (panel.x + panel.w * 0.5, panel.y + panel.h * 0.5)
    };

    let hit = {
        let world = world.borrow();
        let arena = world.instances();
        let layouts = collect_gui_layouts(arena, viewport, (0.0, 0.0, 0.0, 0.0));
        let hit = hit_test(&layouts, point).expect("something is under the pointer");
        let mut walked = Some(hit.instance_id);
        let mut inside = false;
        while let Some(id) = walked {
            if id == chat {
                inside = true;
                break;
            }
            walked = arena.get(id).and_then(|node| node.parent);
        }
        (
            inside,
            arena.get(hit.instance_id).map(|node| node.name.clone()),
        )
    };
    assert!(
        hit.0,
        "the pointer over a faded chat panel landed on {:?} instead",
        hit.1
    );
}

#[test]
fn nameplate_display_properties() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Viewer", Vec3::ZERO);
    world
        .borrow_mut()
        .add_player_with_body(2, "Subject", Vec3::new(0.0, 0.0, 10.0));
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    mount_interface_packages(&world);

    let host = ScriptHost::new_client(world.clone(), "Nameplate").unwrap();
    host.set_local_player_id(1);
    host.set_gui_viewport((1920, 1080));
    for _ in 0..8 {
        host.step(1.0 / 60.0);
    }

    let screen = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .unwrap()
    };
    let label = |name: &str| {
        let world = world.borrow();
        let id = world
            .instances()
            .find_first_child(screen, name, true)
            .unwrap_or_else(|| panic!("NameplateController should construct {name}"));
        match &world.node(id).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.clone(),
            other => panic!("{name} is not a GuiObject: {other:?}"),
        }
    };
    let plate_enabled = || {
        let world = world.borrow();
        let id = world
            .instances()
            .find_first_child(screen, "Nameplate2", true)
            .expect("the plate exists");
        match &world.node(id).unwrap().component {
            InstanceComponent::GuiLayer(layer) => layer.enabled,
            other => panic!("Nameplate2 is not a BillboardGui: {other:?}"),
        }
    };

    assert!(plate_enabled(), "a peer within range has a label");
    let name = label("DisplayName");
    assert_eq!(
        name.text.as_ref().map(|text| text.text.as_str()),
        Some("Subject"),
        "the label reads the player's name"
    );
    assert!(name.visible, "and is drawn");

    assert!(
        host.drain_logs()
            .iter()
            .all(|log| log.level != asterune_game_core::ScriptLogLevel::Error),
        "the controller runs without script errors"
    );
}

#[test]
fn core_scripts_hud_policy() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "Builderman", Vec3::ZERO);
    world
        .borrow_mut()
        .data_model
        .on_player_join(2, "Alice")
        .expect("replicated players do not need a local Character");
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    let screen = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .unwrap()
    };
    assert!(
        world
            .borrow()
            .instances()
            .find_first_child(screen, "Topbar", true)
            .is_none(),
        "Rust must not construct the top bar"
    );
    assert!(
        world
            .borrow()
            .instances()
            .find_first_child(screen, "Chat", true)
            .is_none(),
        "Rust must not construct the chat surface"
    );
    assert!(
        world
            .borrow()
            .instances()
            .find_first_child(screen, "PlayerList", true)
            .is_none(),
        "Rust must not construct the player list"
    );
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    mount_interface_packages(&world);
    crate::app::client_scripts::install_native(&mut world.borrow_mut(), false, None).unwrap();

    {
        let world = world.borrow();
        let replicated_storage = world
            .data_model
            .get_service(ClassId::Shared)
            .expect("Shared service");
        let packages = world
            .instances()
            .find_first_child(replicated_storage, "Asterune", false)
            .expect("public Asterune package namespace");
        assert!(
            world
                .instances()
                .find_first_child(packages, "Astrux", false)
                .is_some(),
            "Astrux should be available to experience client scripts"
        );
        assert!(
            world
                .instances()
                .find_first_child(packages, "AsteruneUI", true)
                .is_none(),
            "AsteruneUI must not leak into the public package namespace"
        );
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let ast_gui = world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .unwrap();
        assert!(
            world
                .instances()
                .find_first_child(ast_gui, "StarterScript", false)
                .is_some(),
            "the bootstrap client script mounts into the screen, so it lives on it"
        );
        let modules = world
            .instances()
            .find_first_child(engine_ui, "CoreScripts", false)
            .expect("private CoreScript module library");
        for module in world.instances().descendants(ast_gui) {
            let node = world.node(module).unwrap();
            assert_ne!(
                node.class,
                ClassId::ModuleScript,
                "{} must not live in the rendered GUI tree",
                node.name
            );
        }
        let ui = world
            .instances()
            .find_first_child(modules, "GameUI", false)
            .expect("the game's own interface library");
        for part in ["Motion", "Tokens", "Parts", "Controls"] {
            assert!(
                world
                    .instances()
                    .find_first_child(ui, part, false)
                    .is_some(),
                "GameUI owns its {part}"
            );
        }
        assert!(
            world
                .instances()
                .find_first_child(modules, "Astrux", false)
                .is_none(),
            "CoreScripts should consume the same public Astrux as games"
        );
    }

    let host = ScriptHost::new_client(world.clone(), "CoreScript test").unwrap();
    host.step(1.0 / 60.0);
    assert!(
        host.drain_logs().is_empty(),
        "core scripts must start cleanly"
    );
    host.run_internal(
        r#"
            local engineUI = game:GetService("EngineUI")
            local screen = engineUI:FindFirstChild("AstGui")
            assert(screen.Name == "AstGui")
            local Astrux = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local privateOk, privateError = pcall(require, "@asterune/asterune-ui")
            assert(not privateOk)
            assert(string.find(tostring(privateError), "unknown built-in package", 1, true))
            local h = Hooks.createElement
            local observedRef = Astrux.ref()
            local function Counter()
                local count, setCount = Hooks.useState(0)
                local buttonProps = {
                    Name = "AstruxCounter",
                    key = "button",
                    Size = UDim2.fromOffset(80, 30),
                    Text = tostring(count),
                    [Astrux.Event.Activated] = function()
                        setCount(function(value)
                            return value + 1
                        end)
                    end,
                    [Astrux.Change.Text] = function(instance)
                        observedRef.current:SetAttribute("Seen", instance.Text)
                    end,
                }
                if count == 0 then
                    buttonProps.LayoutOrder = 200
                    buttonProps.InputSink = Enum.InputSink.All
                end
                return h(Astrux.Fragment, nil, {
                    h("TextButton", buttonProps),
                    h("Folder", {
                        Name = "AstruxObserved",
                        key = "observed",
                        [Astrux.Ref] = observedRef,
                    }),
                })
            end
            Astrux.mount(h(Counter), screen, "AstruxCounterRoot")
            "#,
        "astrux-hooks-test",
    )
    .unwrap();
    let astrux_counter = world
        .borrow()
        .instances()
        .find_first_child(screen, "AstruxCounter", true)
        .expect("Astrux should mount function components");
    host.fire_gui_signal(astrux_counter, "Activated");
    host.fire_gui_signal(astrux_counter, "Activated");
    host.step(1.0 / 60.0);
    {
        let world = world.borrow();
        let InstanceComponent::GuiObject(counter) = &world.node(astrux_counter).unwrap().component
        else {
            panic!("Astrux counter must be a GuiObject")
        };
        assert_eq!(counter.text.as_ref().unwrap().text, "2");
        assert_eq!(
            counter.layout_order, 0,
            "removed props restore native defaults"
        );
        assert_eq!(counter.input_sink, 0, "enum props restore native defaults");
        let observed = world
            .instances()
            .find_first_child(screen, "AstruxObserved", true)
            .expect("Astrux refs and property observers should remain live");
        let Some(asterune_game_core::reflection::Variant::String(observed)) =
            world.instances().attribute(observed, "Seen")
        else {
            panic!("the Astrux observer records what it saw")
        };
        assert_eq!(observed, "2");
    }
    assert!(
        world.borrow().native().is_some_and(|native| native
            .order()
            .iter()
            .any(|(_, id)| id.as_str() == "core.ControlModule")),
        "the ControlModule core script steers the character"
    );
    host.dispatch_input(InputEvent {
        input_type: 8,
        state: 0,
        key_code: 119,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    host.step(1.0 / 60.0);
    assert_eq!(host.control_intent().direction, Vec3::Z);
    host.dispatch_input(InputEvent {
        input_type: 8,
        state: 0,
        key_code: 32,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    });
    host.step(1.0 / 60.0);
    assert!(host.control_intent().jump);
    host.release_all_inputs();
    host.step(1.0 / 60.0);
    assert_eq!(
        host.control_intent(),
        asterune_game_core::ControlIntent::default()
    );

    let shell = Shell {
        world,
        host,
        screen,
    };
    let Shell { world, host, .. } = &shell;
    shell.settle();

    let row = shell.get("PlayerRow_2");
    assert_eq!(
        shell.text(shell.find_in(row, "PlayerName").unwrap()),
        "Alice"
    );
    let place = |name| {
        let world = world.borrow();
        gui::resolve_gui_layout(
            world.instances(),
            screen,
            (1920, 1080),
            (0.0, 0.0, 0.0, 0.0),
        )
        .into_iter()
        .find(|layout| world.node(layout.instance_id).unwrap().name == name)
        .map(|layout| (layout.x, layout.y))
        .unwrap()
    };
    assert!(
        place("PlayerRow_2").1 < place("PlayerRow_1").1,
        "Alice comes before Builderman"
    );

    let menu = shell.get("TopbarMenu");
    let paint = || match &world.borrow().node(menu).unwrap().component {
        InstanceComponent::GuiObject(gui) => gui.background_transparency,
        _ => unreachable!(),
    };
    let resting = paint();
    host.fire_gui_signal(menu, "PointerEntered");
    shell.settle();
    assert!(paint() < resting, "a control answers the pointer");
    host.fire_gui_signal(menu, "PointerExited");
    shell.settle();
    assert_eq!(paint(), resting);

    const TAB: u32 = 9;
    const SLASH: u32 = 47;
    shell.key(TAB);
    assert!(!shell.visible("PlayerList"));
    shell.press(shell.get("TopbarPlayers"));
    assert!(shell.visible("PlayerList"));

    shell.key(SLASH);
    let input = shell.get("ChatBar");
    assert_eq!(shell.text(input), "", "the key itself is not typed");
    let say = |text: &str| {
        world.borrow_mut().instances_mut().edit_gui(input, |gui| {
            gui.text.as_deref_mut().unwrap().text = text.into();
        });
        host.fire_gui_focus_lost(input, true);
        host.step(1.0 / 60.0);
    };
    say("hello from Astra");
    assert_eq!(host.drain_core_chat_requests(), ["hello from Astra"]);
    host.fire_player_chatted(1, "hello from Astra");
    shell.settle();
    let line = shell.get("ChatLine");
    {
        let world = world.borrow();
        let InstanceComponent::GuiObject(gui) = &world.node(line).unwrap().component else {
            unreachable!()
        };
        let shown = gui.text.as_ref().unwrap().rich().unwrap();
        let shown: Vec<_> = shown.content.split_whitespace().collect();
        assert_eq!(shown.join(" "), "Builderman hello from Astra");
    }

    host.run(
        r#"
            local player = game:GetService("Players").LocalPlayer
            local head = player.Controlled:FindFirstChild("Head")
            game:GetService("Chat"):Chat(head, "script bubble", Enum.BubbleColor.Blue)
            "#,
        "chat-bubble-test",
    )
    .unwrap();
    host.step(1.0 / 60.0);
    let bubble = world
        .borrow()
        .instances()
        .find_first_child(screen, "ChatBubble", true)
        .expect("ChatController should construct script-authored bubbles");
    shell.press(shell.get("TopbarChat"));
    assert!(!shell.visible("Chat"));

    let with_chat = place("TopbarPlayers").0;
    host.run(
        r#"game:GetService("UI"):SetBuiltInEnabled(Enum.BuiltInUI.Chat, false)"#,
        "disable-chat-test",
    )
    .unwrap();
    shell.settle();
    assert!(shell.find("TopbarChat").is_none());
    assert!(!shell.visible("Chat"));
    assert!(
        place("TopbarPlayers").0 < with_chat - 1.0,
        "a button that goes closes its gap"
    );
    {
        let world = world.borrow();
        let InstanceComponent::GuiLayer(layer) = &world.node(bubble).unwrap().component else {
            panic!("ChatBubble must be a BillboardGui")
        };
        assert!(!layer.enabled, "EngineUI chat policy should hide bubbles");
    }

    shell.press(shell.get("TopbarMenu"));
    assert!(shell.visible("GameMenu"));
    shell.assert_quiet();
}

#[test]
fn game_reads_and_writes_settings_through_core() {
    use asterune_game_core::CoreSettingValue;

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    {
        let mut world = world.borrow_mut();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances_mut()
            .set_attribute(
                engine_ui,
                "ClientSettings",
                asterune_game_core::reflection::Variant::String(
                    r#"{"volume":0.3,"game_fov":90}"#.into(),
                ),
            )
            .unwrap();
    }
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "game settings").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..30 {
        host.step(1.0 / 60.0);
    }
    let _ = world.borrow_mut().take_core_settings();
    host.drain_logs();

    host.run(
        r#"
            local gui = game:GetService("UI")
            local settings = gui:GetCore("ClientSettings")
            assert(settings.volume == 0.3, "stored volume")
            assert(gui:GetCore("GameSettings").fov == 90, "stored game value")
            local options = gui:GetCore("ClientSettingOptions")
            assert(#options.quality.options == 4, "the quality presets")
            assert(options.sensitivity.min ~= nil, "a slider's range")
            assert(options.uiScale.options[1].id == 0.85, "interface size as a scale")

            gui:SetCore("ClientSettings", { volume = 0.5, quality = "low" })
            assert(gui:GetCore("ClientSettings").quality == "low")
            assert(not pcall(function()
                gui:SetCore("ClientSettings", { volume = 0.1, quality = "astonishing" })
            end), "a value that is not one of the choices")
            assert(gui:GetCore("ClientSettings").volume == 0.5, "and nothing changes")
            assert(not pcall(function() gui:SetCore("ClientSettings", { nonsense = 1 }) end))

            gui:SetCore("GameSettings", { fov = 100, bind_reload = "R" })
            assert(gui:GetCore("GameSettings").fov == 100)
            assert(not pcall(function() gui:SetCore("GameSettings", { ["no spaces"] = 1 }) end))
            assert(not pcall(function() gui:SetCore("GameSettings", { fov = {} }) end))
        "#,
        "game-settings",
    )
    .expect("the script runs");
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let requests = world.borrow_mut().take_core_settings();
    let named = |name: &str| {
        requests
            .iter()
            .find(|request| request.name == name)
            .unwrap_or_else(|| panic!("{name} should have reached the shell"))
            .value
            .clone()
    };
    assert_eq!(named("volume"), CoreSettingValue::Number(0.5));
    assert_eq!(named("quality"), CoreSettingValue::Text("low".into()));
    assert_eq!(named("game_fov"), CoreSettingValue::Number(100.0));
    assert_eq!(
        named("game_bind_reload"),
        CoreSettingValue::Text("R".into())
    );
}

#[test]
fn disabled_chrome_stays_hidden() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "chrome off").unwrap();
    host.set_gui_viewport((1920, 1080));
    for _ in 0..60 {
        host.step(1.0 / 60.0);
    }
    let screen = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances()
            .find_first_child(engine_ui, "AstGui", false)
            .unwrap()
    };
    let visible = |name: &str| {
        let world = world.borrow();
        let id = world
            .instances()
            .find_first_child(screen, name, true)
            .unwrap_or_else(|| panic!("the interface should hold {name}"));
        match &world.node(id).unwrap().component {
            InstanceComponent::GuiObject(gui) => gui.visible,
            _ => panic!("{name} is not a GuiObject"),
        }
    };
    let escape = || {
        host.dispatch_input(InputEvent {
            input_type: 8,
            state: 0,
            key_code: 27,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        })
    };
    assert!(visible("Topbar"));
    assert!(visible("VersionTag"));

    host.run(
        r#"
            local gui = game:GetService("UI")
            for _, chrome in { "Topbar", "GameMenu", "VersionTag", "Notifications" } do
                gui:SetBuiltInEnabled(Enum.BuiltInUI[chrome], false)
            end
        "#,
        "chrome-off",
    )
    .unwrap();
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    assert!(!visible("Topbar"), "the top bar goes");
    assert!(!visible("VersionTag"), "and the version tag");

    assert!(!escape(), "Escape is left to the game");
    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    host.run(
        r#"assert(not game:GetService("UI").MenuIsOpen, "Escape opened nothing")"#,
        "chrome-escape",
    )
    .unwrap();

    host.run(
        r#"game:GetService("UI"):SetMenuIsOpen(true)"#,
        "chrome-pause",
    )
    .unwrap();
    for _ in 0..40 {
        host.step(1.0 / 60.0);
    }
    assert!(!visible("GameMenu"), "the engine's menu is not drawn");

    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn core_scripts_astra_hud_follows_package() {
    let start = |mounted: bool| {
        let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
        world
            .borrow_mut()
            .add_player_with_body(1, "Builderman", Vec3::ZERO);
        CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
        ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
        if mounted {
            mount_interface_packages(&world);
        }
        crate::app::client_scripts::install_native(&mut world.borrow_mut(), false, None).unwrap();
        let host = ScriptHost::new_client(world.clone(), "CoreScript test").unwrap();
        host.step(1.0 / 60.0);
        let logs = host.drain_logs();
        assert!(logs.is_empty(), "core scripts must start cleanly: {logs:?}");
        (world, host)
    };
    let (world, host) = start(true);
    host.run_internal(
        r#"
            local Roster = require(game:GetService("EngineUI").CoreScripts.PlayerRoster)
            local Players = game:GetService("Players")
            assert(Roster.shows("PlayerList") and Roster.shows("Nameplates"), "the package's pieces are there")
            Players:SetAttribute("NameplatesEnabled", false)
            assert(Roster.shows("PlayerList") and not Roster.shows("Nameplates"), "switched off by name")
            Players:SetAttribute("HudChecked", true)
        "#,
        "hud-package",
    )
    .unwrap();
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "{logs:?}");
    let players = world
        .borrow()
        .data_model
        .get_service(ClassId::Players)
        .unwrap();
    assert_eq!(
        world.borrow().instances().attribute(players, "HudChecked"),
        Some(&asterune_game_core::reflection::Variant::Bool(true)),
        "the checks ran to the end"
    );

    let (world, host) = start(false);
    host.run_internal(
        r#"
            local core = game:GetService("EngineUI").CoreScripts
            local Roster = require(core.PlayerRoster)
            assert(not Roster.shows("PlayerList") and not Roster.shows("Nameplates"), "no package, no HUD")
            local screen = game:GetService("EngineUI").AstGui
            assert(screen:FindFirstChild("PlayerList", true) == nil, "no list was made")
            game:GetService("Players"):SetAttribute("BareChecked", true)
        "#,
        "no-hud",
    )
    .unwrap();
    let logs = host.drain_logs();
    assert!(logs.is_empty(), "{logs:?}");
    let players = world
        .borrow()
        .data_model
        .get_service(ClassId::Players)
        .unwrap();
    assert_eq!(
        world.borrow().instances().attribute(players, "BareChecked"),
        Some(&asterune_game_core::reflection::Variant::Bool(true)),
    );
}
