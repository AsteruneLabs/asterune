use std::collections::BTreeMap;

use asterune_game_core::CoreSettingValue;
use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId, InstanceOrigin};
use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, Role, ScriptRuntime, run_frame};
use asterune_game_core::world::Notice;
use asterune_game_core::world::SimulationAuthority;
use asterune_game_core::world::gui_input::GuiInputKind;
use asterune_game_core::world_api::{
    Animator, Object, ProximityPrompt, ProximityPromptExclusivity, ProximityPromptMut, RigidBody,
    WorldEdit,
};
use asterune_game_core::{InputEvent, ScriptHost, World};
use glam::Vec3;

use crate::app::client_scripts::{ensure_core_scripts, ensure_engine_descriptor};
use crate::app::core_ui::{CoreUi, JoinStage, SessionStatus};
use crate::render::{self, GuiRenderData};

const ESCAPE: u32 = 27;
const DT: f32 = 1.0 / 60.0;
const DESKTOP: (u32, u32) = (1280, 800);

enum Side {
    Astra(ScriptHost, CoreUi),
    Native,
}

struct Interface {
    world: WorldRef,
    side: Side,
}

impl FrameHost for Interface {
    fn scripts(&self) -> Option<&dyn ScriptRuntime> {
        None
    }

    fn world(&self) -> &WorldRef {
        &self.world
    }

    fn run(&mut self, _: HostSystem, _: &mut Frame) {}
}

impl Interface {
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            if let Side::Astra(host, ui) = &self.side {
                {
                    let mut world = self.world.borrow_mut();
                    let status = world.session_status().clone();
                    ui.sync(world.instances_mut(), &status);
                    ui.sync_notices(&mut world);
                }
                host.step(DT);
                let errors: Vec<_> = host
                    .drain_logs()
                    .into_iter()
                    .filter(|line| line.level != asterune_game_core::ScriptLogLevel::Output)
                    .collect();
                assert!(errors.is_empty(), "{errors:#?}");
            } else {
                let mut frame = Frame::new(DT, Role::Client)
                    .with_world_step(DT, SimulationAuthority::Standalone);
                run_frame(self, &mut frame);
                let errors = self
                    .world
                    .borrow_mut()
                    .native_mut()
                    .expect("the native interface")
                    .take_errors();
                assert!(errors.is_empty(), "{errors:#?}");
            }
        }
    }

    fn settle(&mut self) {
        self.frames(60);
    }

    fn key(&mut self, key_code: u32) {
        for state in [0, 2] {
            let event = InputEvent {
                input_type: 8,
                state,
                key_code,
                position: Vec3::ZERO,
                delta: Vec3::ZERO,
            };
            match &self.side {
                Side::Astra(host, _) => {
                    host.dispatch_input(event);
                }
                Side::Native => self.world.borrow_mut().dispatch_input(event, false),
            }
        }
        self.settle();
    }

    fn click(&mut self, name: &str) {
        self.send(name, "Activated", GuiInputKind::Activated);
    }

    fn hover(&mut self, name: &str) {
        self.send(
            name,
            "PointerEntered",
            GuiInputKind::PointerEntered { x: 0, y: 0 },
        );
    }

    fn send(&mut self, name: &str, signal: &'static str, kind: GuiInputKind) {
        let target = self.find(name).unwrap_or_else(|| panic!("no {name}"));
        match &self.side {
            Side::Astra(host, _) => host.fire_gui_signal(target, signal),
            Side::Native => self.world.borrow_mut().record_gui_input(target, kind),
        }
        self.settle();
    }

    fn apply_settings(&mut self) {
        let asked = self.world.borrow_mut().take_core_settings();
        let settings = asked
            .into_iter()
            .map(|asked| {
                let value = match asked.value {
                    CoreSettingValue::Bool(on) => on.into(),
                    CoreSettingValue::Number(value) => value.into(),
                    CoreSettingValue::Text(id) => id.into(),
                };
                (asked.name, value)
            })
            .collect::<serde_json::Map<_, _>>();
        self.world.borrow_mut().set_client_settings(settings.into());
        self.settle();
    }

    fn open_choices(&mut self, setting: &str) {
        let row = self.find(&format!("Setting_{setting}")).unwrap();
        let button = {
            let world = self.world.borrow();
            let arena = world.instances();
            arena.find_first_child(row, "Dropdown", true).unwrap()
        };
        match &self.side {
            Side::Astra(host, _) => host.fire_gui_signal(button, "Activated"),
            Side::Native => self
                .world
                .borrow_mut()
                .record_gui_input(button, GuiInputKind::Activated),
        }
        self.settle();
    }

    fn say(&mut self, player: i64, message: &str) {
        match &self.side {
            Side::Astra(host, _) => host.fire_player_chatted(player, message),
            Side::Native => self.world.borrow_mut().record_chat(player, message),
        }
    }

    fn notify(&mut self, severity: &str, title: Option<&str>, message: &str) {
        self.world.borrow_mut().notify(Notice {
            category: "game".to_owned(),
            severity: severity.to_owned(),
            title: title.map(str::to_owned),
            message: message.to_owned(),
            duration: None,
        });
    }

    fn session(&mut self, status: SessionStatus) {
        self.world.borrow_mut().set_session_status(status);
    }

    fn prompt(&mut self, x: f32, dress: impl FnOnce(&mut ProximityPromptMut<'_>)) {
        let mut world = self.world.borrow_mut();
        let mut scene = WorldEdit::new(&mut world);
        let root = scene.world_root();
        let part = scene.spawn(Object::block(), root).unwrap();
        let mut object = scene.object_mut(part).unwrap();
        let _ = object.remove_component::<RigidBody>();
        object.set_position(Vec3::new(x, 0.56, 0.84)).unwrap();
        let mut object = scene.object_mut(part).unwrap();
        let mut prompt = object.add_component::<ProximityPrompt>().unwrap();
        prompt.set_requires_line_of_sight(false).unwrap();
        prompt.set_max_activation_distance(10.0).unwrap();
        prompt
            .set_exclusivity(ProximityPromptExclusivity::AlwaysShow)
            .unwrap();
        dress(&mut prompt);
    }

    fn find(&self, name: &str) -> Option<InstanceId> {
        let world = self.world.borrow();
        let arena = world.instances();
        let mut level = vec![world.data_model.root];
        while !level.is_empty() {
            for &id in &level {
                let node = arena.get(id)?;
                let drawn = matches!(
                    node.component,
                    InstanceComponent::GuiObject(_) | InstanceComponent::GuiLayer(_)
                );
                if node.name == name && drawn {
                    return Some(id);
                }
            }
            level = level.iter().flat_map(|id| arena.children(*id)).collect();
        }
        None
    }

    fn drawn(&self, name: &str) -> Vec<(String, BTreeMap<String, String>)> {
        let top = self.find(name).unwrap_or_else(|| panic!("no {name}"));
        let world = self.world.borrow();
        let mut drawn = Vec::new();
        let mut open = vec![(String::new(), top)];
        while let Some((above, id)) = open.pop() {
            let node = world.node(id).unwrap();
            let path = format!("{above}/{}", node.name);
            let mut about = BTreeMap::new();
            let (x, y, w, h, _) = world.gui_absolute_rect(id);
            about.insert(
                "rect".to_owned(),
                [x, y, w, h].map(|side| side.round().to_string()).join(" "),
            );
            about.insert("class".to_owned(), format!("{:?}", node.class));
            let fields = match &node.component {
                InstanceComponent::GuiObject(gui) => Some(format!("{gui:#?}")),
                InstanceComponent::GuiLayer(layer) => Some(format!("{layer:#?}")),
                _ => None,
            };
            if let Some(fields) = fields {
                if let InstanceComponent::GuiLayer(layer) = &node.component {
                    let over = layer.adornee.and_then(|id| world.node(id));
                    let over = over.map(|over| over.name.clone());
                    about.insert("adornee".to_owned(), format!("{over:?}"));
                }
                let mut group = Vec::new();
                let mut met: BTreeMap<String, usize> = BTreeMap::new();
                for line in fields.lines() {
                    if line.ends_with(['{', '(', '[']) {
                        group.push(line.trim());
                    } else if line.trim_start().starts_with(['}', ')', ']']) {
                        group.pop();
                    } else if !group.last().is_some_and(|last| {
                        last.starts_with("keys:") || last.starts_with("adornee:")
                    }) {
                        let field = line.trim().split_once(':').map_or("", |(field, _)| field);
                        if matches!(field, "stamp" | "keys") {
                            continue;
                        }
                        let field = format!("{} {field}", group.join(" "));
                        let at = met.entry(field.clone()).or_default();
                        about.insert(format!("{field} {at}"), rounded(line.trim()));
                        *at += 1;
                    }
                }
            }
            drawn.push((path.clone(), about));
            let mut parts: Vec<_> = world.instances().children(id).into_iter().collect();
            parts.sort_by_key(|part| match &world.node(*part).unwrap().component {
                InstanceComponent::GuiObject(gui) => gui.layout_order,
                _ => 0,
            });
            for part in parts.into_iter().rev() {
                open.push((path.clone(), part));
            }
        }
        drawn
    }
}

fn rounded(field: &str) -> String {
    let (name, value) = field.split_once(": ").unwrap_or(("", field));
    value
        .trim_end_matches(',')
        .parse::<f64>()
        .map_or_else(|_| field.to_owned(), |value| format!("{name}: {value:.3}"))
}

const PLAYERS: [(i64, &str); 3] = [(1, "rendives"), (2, "haunt"), (3, "Marigold")];

fn people(world: &WorldRef, players: usize) {
    for (id, name) in &PLAYERS[..players] {
        world
            .borrow_mut()
            .add_player_with_body(*id, name, Vec3::ZERO);
    }
    world.borrow_mut().set_local_player_id(Some(1));
    world.borrow_mut().set_input_assets(
        asterune_game_core::input_actions::InputAssets::from_json(
            r#"{ "actions": { "Jump": { "type": "Button" }, "Open door": { "type": "Button" } },
                 "contexts": { "Game": { "default": true, "mappings": [
                     { "action": "Jump", "input": "Key.Space", "rebindable": true },
                     { "action": "Open door", "input": "Key.E", "rebindable": true } ] } } }"#,
            None,
            "test",
        )
        .unwrap(),
    );
}

fn astra(viewport: (u32, u32), players: usize) -> Interface {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().add_floor();
    people(&world, players);
    let ui = CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    ensure_engine_descriptor(&mut world.borrow_mut());
    asterune_game_core::game::mount_packages(
        &mut world.borrow_mut(),
        &[asterune_game_core::game::bundled_package("@asterune/hud", &[]).unwrap()],
    );
    let host = ScriptHost::new_client(world.clone(), "Harbour Run").unwrap();
    host.set_gui_viewport(viewport);
    let mut interface = Interface {
        world,
        side: Side::Astra(host, ui),
    };
    interface.settle();
    interface
}

fn native(viewport: (u32, u32), players: usize) -> Interface {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world.borrow_mut().add_floor();
    people(&world, players);
    world.borrow_mut().set_gui_viewport(viewport);
    world
        .borrow_mut()
        .install_game(
            Role::Client,
            asterune_core_scripts::native::shell::SCRIPTS,
            |_| Ok(()),
        )
        .unwrap();
    let mut interface = Interface {
        world,
        side: Side::Native,
    };
    interface.settle();
    interface
}

fn differences(
    astra: &[(String, BTreeMap<String, String>)],
    native: &[(String, BTreeMap<String, String>)],
) -> Vec<String> {
    let paths = |drawn: &[(String, BTreeMap<String, String>)]| -> Vec<String> {
        drawn.iter().map(|(path, _)| path.clone()).collect()
    };
    let (ours, theirs) = (paths(astra), paths(native));
    if ours != theirs {
        let missing = |from: &[String], of: &[String], side: &str| -> Vec<String> {
            from.iter()
                .filter(|path| !of.contains(path))
                .map(|path| format!("{side} only: {path}"))
                .collect()
        };
        let mut found = missing(&ours, &theirs, "astra");
        found.extend(missing(&theirs, &ours, "native"));
        if found.is_empty() {
            found.push(format!("order differs:\n{ours:#?}\n{theirs:#?}"));
        }
        return found;
    }
    let mut found = Vec::new();
    for ((path, a), (_, b)) in astra.iter().zip(native) {
        for (key, value) in a {
            if b.get(key) != Some(value) {
                found.push(format!(
                    "{path} [{key}]: astra {value} | native {}",
                    b.get(key).map_or("-", String::as_str)
                ));
            }
        }
    }
    found
}

#[track_caller]
fn assert_same(astra: &Interface, native: &Interface, name: &str) {
    let found = differences(&astra.drawn(name), &native.drawn(name));
    assert!(
        found.is_empty(),
        "{name}: {} differences\n{}",
        found.len(),
        found
            .iter()
            .take(60)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

fn both(viewport: (u32, u32), players: usize, script: impl Fn(&mut Interface)) -> [Interface; 2] {
    let mut pair = [astra(viewport, players), native(viewport, players)];
    for interface in &mut pair {
        script(interface);
    }
    pair
}

#[test]
fn menu_pages_match_native_rendering() {
    let [mut astra, mut native] = both(DESKTOP, 3, |interface| interface.key(ESCAPE));
    assert_same(&astra, &native, "GameMenu");
    for tab in [
        "Graphics",
        "Audio",
        "Controls",
        "Bindings",
        "Interface",
        "Accessibility",
    ] {
        for interface in [&mut astra, &mut native] {
            interface.click(&format!("Tab_{tab}"));
        }
        assert_same(&astra, &native, "GameMenu");
    }
}

#[test]
fn narrow_menu_matches_native_rendering() {
    let [astra, native] = both((640, 420), 1, |interface| interface.key(ESCAPE));
    assert_same(&astra, &native, "GameMenu");
}

#[test]
fn menu_confirmation_matches_native_rendering() {
    let [astra, native] = both(DESKTOP, 1, |interface| {
        interface.key(ESCAPE);
        interface.click("MenuLeave");
    });
    assert_same(&astra, &native, "GameMenu");
}

#[test]
fn menu_choices_match_native_rendering() {
    let mut pair = both(DESKTOP, 1, |interface| {
        interface.key(ESCAPE);
        interface.click("Tab_Graphics");
        interface.open_choices("quality");
        interface.hover("Option_low");
    });
    assert_same(&pair[0], &pair[1], "GameMenu");
    for interface in &mut pair {
        interface.click("Option_medium");
        interface.apply_settings();
    }
    let [astra, native] = &pair;
    assert!(astra.find("OptionList").is_none());
    assert_same(astra, native, "GameMenu");
}

#[test]
fn upward_menu_choices_match_native_rendering() {
    let viewport = (1000, 420);
    let [astra, native] = both(viewport, 1, |interface| {
        interface.key(ESCAPE);
        interface.click("Tab_Graphics");
        interface.open_choices("antiAliasing");
    });
    assert_same(&astra, &native, "GameMenu");
    let rect = |name: &str| {
        let id = native.find(name).unwrap();
        native.world.borrow().gui_absolute_rect(id)
    };
    let (_, list, _, height, _) = rect("OptionList");
    assert!(list >= 0.0 && list + height <= viewport.1 as f32);
}

#[test]
fn hud_matches_native_rendering() {
    let [astra, native] = both(DESKTOP, 3, |_| {});
    for name in [
        "Topbar",
        "PlayerList",
        "VersionTag",
        "Chat",
        "Nameplate2",
        "Nameplate3",
    ] {
        assert_same(&astra, &native, name);
    }
}

#[test]
fn full_player_list_matches_native_rendering() {
    let [mut astra, mut native] = both(DESKTOP, 3, |interface| {
        {
            let mut world = interface.world.borrow_mut();
            for id in 4..=14 {
                world.add_player(id, &format!("sailor {id:02}"));
            }
            let mut scene = WorldEdit::new(&mut world);
            let mut player = scene.player_mut(2).unwrap();
            player.set_display_name("Captain Haunt".into()).unwrap();
        }
        interface.settle();
    });
    assert_same(&astra, &native, "PlayerList");
    for interface in [&mut astra, &mut native] {
        interface.click("PlayerListMore");
    }
    assert_same(&astra, &native, "GameMenu");
    assert!(native.find("Person_14").is_some());
}

#[test]
fn people_menu_accepts_focus() {
    use crate::render::gui_input::collect_gui_layouts;
    use asterune_game_core::gui::focus::FocusMap;
    for interface in both(DESKTOP, 2, |interface| interface.key(ESCAPE)) {
        let world = interface.world.borrow();
        let layouts = collect_gui_layouts(world.instances(), DESKTOP, (0.0, 0.0, 0.0, 0.0));
        let map = FocusMap::build(world.instances(), &[&layouts]);
        for name in ["Person_1", "Person_2"] {
            assert!(map.may_focus(interface.find(name).unwrap()), "{name}");
        }
    }
}

#[test]
fn headless_nameplate_matches_native_rendering() {
    let [astra, native] = both(DESKTOP, 1, |interface| {
        {
            let mut world = interface.world.borrow_mut();
            world.add_player(2, "haunt");
            let mut scene = WorldEdit::new(&mut world);
            let root = scene.world_root();
            let body = scene.spawn(Object::block(), root).unwrap();
            let hips = scene.spawn(Object::block(), body).unwrap();
            let mut object = scene.object_mut(body).unwrap();
            object.add_component::<Animator>().unwrap();
            object
                .component_mut::<Animator>()
                .unwrap()
                .set_skeleton_root(Some(hips.id()))
                .unwrap();
            scene.player_mut(2).unwrap().control(Some(body)).unwrap();
        }
        interface.settle();
    });
    assert_same(&astra, &native, "Nameplate2");
}

fn talk(interface: &mut Interface) {
    interface.say(
        2,
        "anyone for the harbour? <b>last boat</b> leaves in five & I am not waiting",
    );
    interface.say(1, "on my way");
    interface.settle();
}

#[test]
fn chat_matches_native_rendering() {
    let [astra, native] = both(DESKTOP, 3, talk);
    for name in ["Chat", "Message"] {
        assert_same(&astra, &native, name);
    }
}

#[test]
fn custom_bubble_matches_native_rendering() {
    use asterune_game_core::scene::SceneTemplate;
    use asterune_game_core::scene::live::MemoryScenes;
    let [astra, native] = both(DESKTOP, 2, |interface| {
        let json = r#"{ "class": "Frame", "name": "Bubble", "properties": { "Size": [0, 180, 0, 44] },
            "children": [ { "class": "TextLabel", "name": "Message" } ] }"#;
        let blobs = asterune_game_core::blobs::MemoryBlobs::default();
        let scene = SceneTemplate::from_json("ui/Bubble", json, &blobs).unwrap();
        {
            let mut world = interface.world.borrow_mut();
            world.set_scene_source(std::sync::Arc::new(MemoryScenes::new().with(scene)));
            let chat = world.data_model.get_service(ClassId::Chat).unwrap();
            asterune_game_core::world_api::ChatMut::unchecked(&mut world, chat)
                .set_bubble("ui/Bubble".into())
                .unwrap();
        }
        interface.say(2, "land ho");
        interface.settle();
    });
    assert_same(&astra, &native, "ChatBubble");
    let world = native.world.borrow();
    let bubble = world.node(native.find("ChatBubble").unwrap()).unwrap();
    let InstanceComponent::GuiLayer(layer) = &bubble.component else {
        panic!("a bubble hangs in the world");
    };
    assert_eq!(layer.size.map(|side| side.offset), [180, 44]);
}

fn announce(interface: &mut Interface) {
    interface.notify("info", None, "The tide turns at noon.");
    interface.notify("success", Some("Saved"), "Your boat was saved.");
    interface.notify(
        "error",
        None,
        "The harbour master could not be reached, so your permit was not renewed. Try again in a moment.",
    );
    interface.settle();
}

#[test]
fn notices_match_native_rendering() {
    let [mut astra, mut native] = both(DESKTOP, 1, announce);
    assert_same(&astra, &native, "Notices");
    for interface in [&mut astra, &mut native] {
        interface.click("NoticeDismiss");
    }
    assert_same(&astra, &native, "Notices");
}

fn offer(interface: &mut Interface) {
    interface.prompt(0.0, |prompt| {
        prompt.set_action_text("Board".into()).unwrap();
        prompt.set_object_text("The Marigold".into()).unwrap();
        prompt.set_hold_duration(0.5).unwrap();
    });
    interface.settle();
    interface.prompt(0.5, |prompt| {
        prompt.set_action_text("Read".into()).unwrap();
        prompt
            .set_keyboard_key_code(asterune_game_core::world_api::KeyCode(304))
            .unwrap();
        prompt.set_ui_offset(glam::Vec2::new(40.0, 12.0)).unwrap();
    });
    interface.settle();
}

#[test]
fn prompts_match_native_rendering() {
    let [astra, native] = both(DESKTOP, 1, offer);
    assert_same(&astra, &native, "Prompts");
    let centres: Vec<f32> = native
        .drawn("Prompts")
        .iter()
        .filter(|(path, _)| path.ends_with("/Prompt"))
        .map(|(_, about)| {
            let rect: Vec<f32> = about["rect"]
                .split(' ')
                .map(|side| side.parse().unwrap())
                .collect();
            rect[0] + rect[2] / 2.0
        })
        .collect();
    let middle = DESKTOP.0 as f32 / 2.0;
    assert_eq!(centres.len(), 2);
    assert!((centres[0] - middle).abs() <= 1.0, "{centres:?}");
    assert!(
        (centres[1] - middle - 40.0).abs() <= 1.0,
        "its UIOffset: {centres:?}"
    );
}

const LOST: &str = "The harbour closed for the night.";

fn sessions() -> [(&'static str, SessionStatus); 4] {
    let failed = |reason: &str, entered| SessionStatus::Failed {
        reason: reason.to_owned(),
        entered,
        retry: !entered,
    };
    [
        (
            "streaming",
            SessionStatus::Loading {
                stage: JoinStage::Stream,
                progress: Some(0.5),
            },
        ),
        ("refused", failed("", false)),
        ("lost", failed(LOST, true)),
        ("back", SessionStatus::Playing),
    ]
}

#[test]
fn session_cover_matches_native_rendering() {
    let mut pair = both(DESKTOP, 1, |_| {});
    for (name, status) in sessions() {
        for interface in &mut pair {
            interface.session(status.clone());
            interface.frames(if name == "streaming" { 600 } else { 60 });
        }
        let [astra, native] = &pair;
        if name == "back" {
            let covered = |interface: &Interface| {
                interface.find("Session").is_some_and(|id| {
                    let world = interface.world.borrow();
                    match &world.node(id).unwrap().component {
                        InstanceComponent::GuiObject(gui) => gui.visible,
                        _ => false,
                    }
                })
            };
            assert!(!covered(astra) && !covered(native));
        } else {
            assert_same(astra, native, "Session");
        }
    }
}

fn photograph(interface: &Interface, viewport: (u32, u32), path: &std::path::Path) {
    let data = {
        let world = interface.world.borrow();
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
    let ground = [0.32, 0.42, 0.44, 1.0];
    let Some(pixels) = render::render_gui_to_rgba(&data, viewport, ground) else {
        eprintln!("no GPU adapter; skipping {}", path.display());
        return;
    };
    image::RgbaImage::from_raw(viewport.0, viewport.1, pixels)
        .expect("rgba")
        .save(path)
        .expect("save png");
}

#[test]
#[ignore = "writes pictures"]
fn capture_interfaces() {
    let Some(dir) = asterune_env::CAPTURE.os().map(std::path::PathBuf::from) else {
        eprintln!("set ASTERUNE_CAPTURE=<dir>");
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    let shoot = |pair: &[Interface; 2], viewport, name: &str| {
        for (interface, side) in pair.iter().zip(["astra", "native"]) {
            photograph(interface, viewport, &dir.join(format!("{name}-{side}.png")));
        }
    };
    let mut pair = both(DESKTOP, 3, |interface| {
        talk(interface);
        offer(interface);
        announce(interface);
    });
    shoot(&pair, DESKTOP, "hud");
    pair.iter_mut().for_each(|interface| interface.key(ESCAPE));
    shoot(&pair, DESKTOP, "menu-players");
    for tab in ["Graphics", "Audio", "Bindings"] {
        for interface in &mut pair {
            interface.click(&format!("Tab_{tab}"));
        }
        shoot(&pair, DESKTOP, &format!("menu-{}", tab.to_lowercase()));
    }
    for interface in &mut pair {
        interface.click("Tab_Graphics");
        interface.open_choices("quality");
        interface.hover("Option_low");
    }
    shoot(&pair, DESKTOP, "menu-choices");
    pair.iter_mut().for_each(|interface| interface.key(ESCAPE));
    pair.iter_mut()
        .for_each(|interface| interface.click("MenuLeave"));
    shoot(&pair, DESKTOP, "menu-leave");
    let small = (640, 420);
    let pair = both(small, 1, |interface| interface.key(ESCAPE));
    shoot(&pair, small, "menu-narrow");
    let mut pair = both(DESKTOP, 1, |_| {});
    for (name, status) in sessions() {
        for interface in &mut pair {
            interface.session(status.clone());
            interface.settle();
        }
        shoot(&pair, DESKTOP, &format!("session-{name}"));
    }
}
