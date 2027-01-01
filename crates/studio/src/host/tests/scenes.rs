use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::game;

use super::*;
use crate::playtest::{PlaySupervisor, PlayTopology};

pub(super) fn open_scenes(probe: &mut ShellProbe) -> bool {
    probe.press("Tab_Home", 10);
    probe.press("Ribbon_scenes", 20) && probe.holds("LibraryGrid")
}

pub(super) fn open_scene_tile(probe: &mut ShellProbe, key: &str, frames: usize) -> bool {
    let tile = format!("Scene_{key}");
    open_scenes(probe) && probe.press(&tile, 4) && probe.press(&tile, frames)
}

#[test]
fn run_and_stop_playtest() {
    let mut project = scratch_project("playtest");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to look at");
    project
        .document_mut()
        .rename(part, "Unsaved Wall")
        .expect("name it");

    let mut playtest = PlaySupervisor::default();
    playtest
        .start_topology(&project, &crate::OpenScenes::default(), PlayTopology::PLAY)
        .expect("a playtest starts");
    let snapshot = playtest
        .snapshot_path()
        .cloned()
        .expect("it was launched with a snapshot");

    let bytes = std::fs::read(&snapshot).expect("the snapshot is readable");
    let bundle = asterune_game_core::game::load_bundle(&bytes).expect("every project is a game");
    let place = bundle.start().bytes().unwrap();
    assert!(
        asterune_game_core::serialize::is_local_astx(&place),
        "the graph only, meshes by hash"
    );
    let played = crate::StudioDocument::from_astx(&place).expect("and is a place");
    assert!(
        played
            .arena()
            .iter()
            .any(|node| node.name == "Unsaved Wall"),
        "the playtest got what is on screen, saved or not"
    );

    let mut printed = Vec::new();
    for _ in 0..600 {
        printed.extend(playtest.drain_output());
        if printed.iter().any(|line| !line.text.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        printed.iter().any(|line| !line.text.is_empty()),
        "the playtest's own output came back: {printed:?}"
    );

    playtest.stop().expect("it stops");

    playtest
        .start_topology(&project, &crate::OpenScenes::default(), PlayTopology::PLAY)
        .expect("a playtest starts again");
    assert_eq!(
        playtest.snapshot_path(),
        Some(&snapshot),
        "the snapshot is reused"
    );
    playtest.stop().expect("it stops");
    project.document_mut().rename(part, "Edited Wall").unwrap();
    playtest
        .start_topology(&project, &crate::OpenScenes::default(), PlayTopology::PLAY)
        .expect("a playtest starts after an edit");
    let edited = playtest.snapshot_path().cloned().unwrap();
    assert_ne!(edited, snapshot);
    assert!(!snapshot.exists(), "the stale snapshot is gone");
    playtest.stop().expect("it stops");

    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("playtest-host"));
    assert_eq!(
        host.invoke("process.playtest", &json!({ "action": "state" }))
            .expect("the host answers")["running"],
        json!(false),
        "nothing is up to start with"
    );
    host.invoke("process.playtest", &json!({ "action": "start" }))
        .expect("a playtest starts");
    assert_eq!(
        host.invoke("process.playtest", &json!({ "action": "stop" }))
            .expect("it stops")["running"],
        json!(false),
    );
    assert!(
        host.invoke("process.playtest", &json!({ "action": "sideways" }))
            .is_err(),
        "and an action it does not have is refused rather than ignored"
    );
}

#[test]
fn assets_scenes_switch_scenes() {
    let root = scratch_game("switch");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("lobby"),
        "a game opens on its start scene"
    );
    assert!(script_named(&host, "Lobby").is_some());
    assert!(
        probe.holds("Ribbon_scenes") && probe.holds("Ribbon_new-scene"),
        "the Home tab has a Scene group for a game"
    );
    assert!(
        !probe.holds("Ribbon_show-scenes"),
        "and no second way to the same list"
    );
    assert!(
        probe
            .text_under("Tab_workspace")
            .iter()
            .any(|text| text == "Lobby"),
        "the scene's tab is named after it: {:?}",
        probe.text_under("Tab_workspace")
    );

    assert!(open_scenes(&mut probe), "Scenes lists them in Assets");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("Scene_lobby") && probe.holds("Scene_vault"),
        "a tile per scene"
    );
    assert!(
        probe
            .text_under("Scene_lobby")
            .iter()
            .any(|text| text == "Scene · Start"),
        "a scene, and the one the game starts in: {:?}",
        probe.text_under("Scene_lobby")
    );
    assert!(probe.holds("SceneStart"), "the start scene wears its flag");

    assert!(probe.press("Scene_vault", 4), "a press chooses the tile");
    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("lobby"),
        "and opens nothing"
    );
    assert!(
        probe.press("Scene_vault", 2),
        "a press on the chosen tile opens it"
    );
    settle_scene(&host, &mut probe, "vault");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(open_scene_key(&host).as_deref(), Some("vault"));
    let vault = script_named(&host, "Vault").expect("the document is the map's");
    assert!(
        script_named(&host, "Lobby").is_none(),
        "and not the lobby's"
    );
    assert!(
        probe
            .text_under("Tab_workspace")
            .iter()
            .any(|text| text == "Vault"),
        "the tab followed: {:?}",
        probe.text_under("Tab_workspace")
    );

    host.invoke("document.select", &json!({ "ids": [vault] }))
        .unwrap();
    probe.key("Enter", false, false, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let script_tab = format!("Tab_script-{vault}");
    assert!(probe.holds(&script_tab), "the script opened in its own tab");

    assert!(open_scene_tile(&mut probe, "lobby", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("LoadingOverlay"),
        "a parked scene needs no reading"
    );
    assert_eq!(open_scene_key(&host).as_deref(), Some("lobby"));
    assert!(
        !probe.holds(&script_tab),
        "the map's script tab went with the map"
    );

    probe.key("KeyP", true, false, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("PaletteSection_scenes"),
        "Ctrl+P finds a scene to go to"
    );
    assert!(probe.set_text("PaletteBox", "vault", 10));
    assert!(
        probe
            .text_under("PaletteItem_1")
            .iter()
            .any(|text| text.contains("Vault")),
        "the vault is the first result: {:?}",
        probe.text_under("PaletteItem_1")
    );
    assert!(probe.press("PaletteItem_1", 30));
    settle_scene(&host, &mut probe, "vault");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(open_scene_key(&host).as_deref(), Some("vault"));
    assert!(
        probe.holds(&script_tab),
        "the map's script tab is back, unsaved buffer and all"
    );
    assert_eq!(
        host.invoke("document.selection", &Value::Null).unwrap()["ids"],
        json!([vault]),
        "the selection is the map's, parked with its document"
    );

    crate::test_support::remove_project(&root);
}

#[test]
fn scene_tabs_switch_and_close() {
    let root = scratch_game("scene-tabs");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(!probe.holds("Tab_scene:vault"), "one scene open, one tab");

    assert!(open_scene_tile(&mut probe, "vault", 2));
    settle_scene(&host, &mut probe, "vault");
    assert!(
        probe.holds("Tab_scene:lobby") && probe.holds("Tab_workspace"),
        "the lobby kept its tab beside the vault's"
    );
    let lobby = probe.rect("Tab_scene:lobby").unwrap();
    let vault = probe.rect("Tab_workspace").unwrap();
    assert!(
        lobby[0] < vault[0],
        "in the order they opened: {lobby:?} {vault:?}"
    );
    assert!(
        probe
            .text_under("Tab_workspace")
            .iter()
            .any(|text| text == "Vault"),
        "{:?}",
        probe.text_under("Tab_workspace")
    );

    assert!(probe.press("Tab_scene:lobby", 10), "a scene's tab opens it");
    settle_scene(&host, &mut probe, "lobby");
    assert!(probe.holds("Tab_scene:vault"), "and the vault's stays");
    let lobby = probe.rect("Tab_workspace").unwrap();
    let vault = probe.rect("Tab_scene:vault").unwrap();
    assert!(
        lobby[0] < vault[0],
        "the tabs did not trade places: {lobby:?} {vault:?}"
    );

    assert!(probe.right_click("Tab_scene:vault", 10));
    assert!(
        probe.holds("MenuEntry_close") && probe.holds("MenuEntry_start"),
        "a scene's tab has the scene's menu, and Close"
    );
    assert!(probe.press("MenuEntry_close", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds("Tab_scene:vault"), "the tab went");
    let listed = host.invoke("project.scenes", &Value::Null).unwrap();
    let vault = listed["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|scene| scene["key"] == "vault")
        .unwrap();
    assert_eq!(
        vault["loaded"],
        json!(false),
        "and the vault is put away: {vault}"
    );

    assert!(open_scene_tile(&mut probe, "vault", 2));
    settle_scene(&host, &mut probe, "vault");
    let id = script_named(&host, "Vault").unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "rename", "id": id, "name": "Moved" } }),
    )
    .unwrap();
    probe.step(4);
    assert!(probe.right_click("Tab_workspace", 10));
    assert!(
        probe.press("MenuEntry_close", 20),
        "the shown scene closes too"
    );
    assert!(probe.holds("CloseSceneDialog"), "unsaved edits ask first");
    assert!(probe.press("CloseSceneDiscard", 20));
    settle_scene(&host, &mut probe, "lobby");
    probe.step(10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("Tab_scene:vault"),
        "and it went to its neighbour"
    );
    assert!(
        !host.invoke("session.state", &Value::Null).unwrap()["dirty"]
            .as_bool()
            .unwrap_or(true),
        "its edits went with it"
    );

    crate::test_support::remove_project(&root);
}

#[test]
fn scene_tab_shows_and_ends_edit_in_context() {
    let root = scratch_game("tab-in-context");
    write_prefab(&root, "props/Crate");
    std::fs::write(
        root.join("scenes/lobby/Crate.json"),
        r#"{ "class": "Object", "id": "aaaaaaaaaaaaa", "scene": { "source": "props/Crate" } }"#,
    )
    .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let instance = script_named(&host, "Crate").expect("the instance is in the lobby");
    host.invoke("project.editInContext", &json!({ "id": instance }))
        .expect("it edits in context");
    probe.step(6);
    assert!(
        probe
            .text_under("Tab_workspace")
            .iter()
            .any(|text| text == "Lobby › Crate"),
        "the tab says what is being edited: {:?}",
        probe.text_under("Tab_workspace")
    );
    assert!(probe.right_click("Tab_workspace", 10));
    assert!(
        probe.holds("MenuEntry_done-in-context") && probe.holds("MenuEntry_discard-in-context")
    );
    assert!(probe.press("MenuEntry_discard-in-context", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe
            .text_under("Tab_workspace")
            .iter()
            .any(|text| text == "Lobby"),
        "and goes back to the scene's name: {:?}",
        probe.text_under("Tab_workspace")
    );
    crate::test_support::remove_project(&root);
}

#[test]
fn explorer_world_names_scene_above_game() {
    let root = scratch_game("explorer-world");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let top = children(&host, None);
    let id_of = |class: &str| {
        top.iter()
            .find(|node| node["class"] == class)
            .and_then(|node| node["id"].as_u64())
            .unwrap()
    };
    let (world, players) = (id_of("World"), id_of("Players"));
    let world_row = format!("Row_{world}");
    assert!(
        probe
            .text_under(&world_row)
            .iter()
            .any(|text| text == "Lobby"),
        "the World's row names its scene: {:?}",
        probe.text_under(&world_row)
    );
    let divider = probe
        .rect("TreeDivider_Game")
        .expect("a divider under the scene");
    let above = probe.rect(&world_row).unwrap();
    let below = probe.rect(&format!("Row_{players}")).unwrap();
    assert!(
        above[1] < divider[1] && divider[1] < below[1],
        "between the World and the game's services: {above:?} {divider:?} {below:?}"
    );

    assert!(probe.right_click(&world_row, 10));
    assert!(
        probe.holds("MenuEntry_world-scene"),
        "the World's menu leads with its scene"
    );
    probe.key("Escape", false, false, 5);

    for _ in 0..16 {
        probe.press_key("F6", false, false, false, None, 4);
        if probe.keyboard_focus().as_deref() == Some("ExplorerSearchMenu") {
            break;
        }
    }
    for _ in 0..12 {
        if probe.keyboard_focus().as_deref() == Some("TreeView") {
            break;
        }
        probe.press_key("Tab", false, false, false, None, 4);
    }
    probe.press_key("Home", false, false, false, None, 4);
    for _ in 0..top.len() + 2 {
        if probe.ring_on().as_deref() == Some(world_row.as_str()) {
            break;
        }
        probe.press_key("ArrowDown", false, false, false, None, 4);
    }
    assert_eq!(probe.ring_on().as_deref(), Some(world_row.as_str()));
    probe.press_key("ArrowDown", false, false, false, None, 4);
    assert_eq!(
        probe.ring_on(),
        Some(format!("Row_{players}")),
        "the keys pass over the divider"
    );
    probe.press_key("ArrowUp", false, false, false, None, 4);
    assert_eq!(
        probe.ring_on().as_deref(),
        Some(world_row.as_str()),
        "both ways"
    );

    host.invoke("project.openScene", &json!({ "key": "vault" }))
        .unwrap();
    settle_scene(&host, &mut probe, "vault");
    let world = children(&host, None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .unwrap();
    assert!(
        probe
            .text_under(&format!("Row_{world}"))
            .iter()
            .any(|text| text == "Vault"),
        "and follows the scene: {:?}",
        probe.text_under(&format!("Row_{world}"))
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    crate::test_support::remove_project(&root);
}

#[test]
fn scene_parking_flushes_editor_text() {
    let root = scratch_game("park-edits");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let lobby = script_named(&host, "Lobby").expect("the lobby's script");
    host.invoke("document.select", &json!({ "ids": [lobby] }))
        .unwrap();
    probe.step(4);
    probe.key("Enter", false, false, 20);
    probe.type_text("-- parked\n", 4);
    probe.step(4);
    let source = |host: &StudioHost| {
        host.invoke("document.source", &json!({ "id": lobby }))
            .ok()
            .and_then(|answer| answer["source"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    assert!(
        !source(&host).contains("-- parked"),
        "typed, not applied yet"
    );

    assert!(open_scene_tile(&mut probe, "vault", 2));
    settle_scene(&host, &mut probe, "vault");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let state = host.invoke("session.state", &Value::Null).unwrap();
    assert_eq!(
        state["dirty"], true,
        "the parked lobby holds the text, unsaved: {state}"
    );

    assert!(open_scene_tile(&mut probe, "lobby", 30));
    settle_scene(&host, &mut probe, "lobby");
    assert!(
        source(&host).contains("-- parked"),
        "the text went into the lobby: {:?}",
        source(&host)
    );
    drop(host);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn game_filter_excludes_scene_code() {
    let root = scratch_game("shared");
    let shared = root.join("Shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("Rules.astra"), "return { rounds = 3 }").unwrap();
    let own = root.join("scenes/lobby");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("Local.astra"), "return 1").unwrap();

    let _process = asterune_engine::GpuLease::acquire();

    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let storage = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "Shared")
        .and_then(|node| node["id"].as_u64())
        .expect("the document has a Shared");
    let level = children(&host, Some(storage));
    let row_of = |name: &str| -> Value {
        level
            .iter()
            .find(|node| node["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("the document has a {name}"))
    };
    assert_eq!(row_of("Rules")["shared"], json!(true), "the game's module");
    let scene = script_named(&host, "Local").expect("the scene's own module is in it");
    let scene_rows = children(
        &host,
        Some(
            children(&host, None)
                .into_iter()
                .find(|node| node["name"] == "World")
                .and_then(|node| node["id"].as_u64())
                .expect("World holds the scene"),
        ),
    );
    let local = scene_rows
        .iter()
        .find(|node| node["id"] == json!(scene))
        .expect("Local");
    assert_eq!(local["shared"], json!(false), "and the scene's own");

    let rules = row_of("Rules")["id"].as_u64().unwrap();
    let typed = |probe: &mut ShellProbe, text: &str| {
        assert!(probe.set_text("SearchField", text, 2));
        std::thread::sleep(std::time::Duration::from_millis(220));
        probe.step(8);
    };
    typed(&mut probe, "is:script");
    assert!(probe.holds(&format!("Row_{rules}")) && probe.holds(&format!("Row_{scene}")));
    typed(&mut probe, "is:game");
    assert!(
        probe.holds(&format!("Row_{rules}")),
        "the Game filter finds the game's code"
    );
    assert!(!probe.holds(&format!("Row_{scene}")), "and not the scene's");
    assert!(
        !probe.holds("RowShared"),
        "no row wears a mark for it: the Game divider says it"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn write_prefab(root: &std::path::Path, key: &str) {
    write_prefab_at(root, key, &[200.0, 204.0]);
}

fn write_prefab_at(root: &std::path::Path, key: &str, xs: &[f32]) {
    use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent};
    let mut arena = InstanceArena::new();
    let crate_root = arena.allocate(ClassId::Object, "Crate", InstanceComponent::None);
    for (at, &x) in xs.iter().enumerate() {
        let name = format!("Block{at}");
        let part = asterune_game_core::instance::object::ObjectComponent::block(
            asterune_game_core::instance::object::Pose::at(glam::Vec3::new(x, 0.0, 0.0)),
            glam::Vec3::splat(2.0),
            [0.37, 0.37, 0.37, 1.0],
        );
        let id = arena.allocate(ClassId::Object, &name, InstanceComponent::Object(part));
        arena.set_parent(id, Some(crate_root)).unwrap();
    }
    let file = root.join("scenes").join(format!("{key}.json"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        file,
        asterune_game_core::serialize::json::save_json_subtree(
            &mut arena,
            crate_root,
            &mut Default::default(),
        )
        .unwrap(),
    )
    .unwrap();
}

fn drawn_preview(host: &StudioHost, key: &str) -> (Value, Vec<Value>) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut events = Vec::new();
    loop {
        let shot = host
            .invoke("project.scenePreview", &json!({ "key": key }))
            .expect("a scene draws");
        if shot.get("pending").is_none() {
            return (shot, events);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{key} is drawn in time"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        events.extend(host.poll());
    }
}

#[test]
fn scene_preview_draws_off_ui_thread() {
    let root = scratch_game("scene-preview");
    write_prefab(&root, "props/Crate");
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));

    let first = host
        .invoke("project.scenePreview", &json!({ "key": "props/Crate" }))
        .unwrap();
    assert_eq!(
        first["pending"],
        json!(true),
        "the first ask is answered at once"
    );
    assert_eq!(first["total"], json!(0));

    let (shot, events) = drawn_preview(&host, "props/Crate");
    assert!(
        events.contains(&json!({ "kind": "scenePreview", "key": "props/Crate" })),
        "the drawn preview is announced: {events:?}"
    );
    assert_eq!(shot["total"], json!(2));
    let mut xs: Vec<f64> = shot["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["position"][0].as_f64().unwrap())
        .collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(
        xs,
        vec![-2.0, 2.0],
        "centred on its own bounds, not on the origin"
    );

    write_prefab_at(&root, "props/Crate", &[300.0, 304.0, 308.0]);
    assert_eq!(
        host.invoke("project.scenePreview", &json!({ "key": "props/Crate" }))
            .unwrap(),
        shot,
        "held until the scene is said to change"
    );
    host.push(json!({ "kind": "scenesChanged", "key": "props/Crate" }));
    let stale = host
        .invoke("project.scenePreview", &json!({ "key": "props/Crate" }))
        .unwrap();
    assert_eq!(
        (stale["pending"].clone(), stale["total"].clone()),
        (json!(true), json!(2)),
        "a changed scene shows what it had while it is drawn again"
    );
    assert_eq!(drawn_preview(&host, "props/Crate").0["total"], json!(3));

    crate::test_support::remove_project(&root);
}

#[test]
fn assets_tree_mixes_scenes_and_files() {
    let root = scratch_game("scene-assets");
    write_prefab(&root, "props/Crate");
    super::assets::png(&root.join("assets/props/plank.png"), 16, 16, [180, 120, 80]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));

    let listed = host.invoke("project.scenes", &Value::Null).unwrap();
    let kind_of = |key: &str| {
        listed["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|scene| scene["key"] == key)
            .map(|scene| (scene["kind"].clone(), scene["class"].clone()))
            .unwrap_or_else(|| panic!("{key} is listed: {listed}"))
    };
    assert_eq!(kind_of("props/Crate"), (json!("prefab"), json!("Object")));
    assert_eq!(kind_of("lobby"), (json!("scene"), json!("Folder")));

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.press("Tab_Assets", 30));
    assert!(
        !probe.holds("AssetSource_scenes"),
        "no section of their own"
    );
    assert!(
        probe.holds("LibraryFolder_props")
            && probe.holds("Scene_lobby")
            && probe.holds("Scene_vault"),
        "the top: one props folder, and two scenes"
    );
    assert!(
        !probe.holds("Scene_props/Crate"),
        "the prefab is in its folder"
    );

    assert!(
        probe.press("LibraryFolder_props", 30),
        "a folder tile goes in"
    );
    let prefab = "Scene_props/Crate";
    assert!(
        probe.holds(prefab) && probe.holds("LibraryAsset_plank") && !probe.holds("Scene_lobby"),
        "the folder holds the prefab beside the picture"
    );
    assert!(probe.holds("AssetFolder_props"), "the rail has the folder");
    probe.step(10);
    for _ in 0..200 {
        if probe.holds("Preview_Crate") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        probe.step(1);
    }
    assert!(
        probe.holds("Preview_Crate"),
        "a prefab without a picture draws its shapes"
    );
    assert!(
        probe.text_under(prefab).iter().any(|text| text == "Prefab"),
        "and says what it is: {:?}",
        probe.text_under(prefab)
    );

    let at = centre(&probe, prefab);
    assert!(probe.hover(prefab, at, 10));
    assert!(
        !probe.holds("AssetFlyout"),
        "a passing pointer opens nothing"
    );
    probe.step(30);
    assert!(
        probe.holds("AssetFlyout") && probe.holds("FlyoutPreview"),
        "a resting one shows it large"
    );
    assert!(probe.unhover(prefab, 5));
    assert!(!probe.holds("AssetFlyout"));

    assert!(probe.holds("LibraryCrumb_props"), "the path is on screen");
    assert!(
        probe.press("AssetFolderRoot", 30),
        "the rail's root goes to the top"
    );
    assert!(probe.holds("LibraryFolder_props") && !probe.holds(prefab));

    assert!(probe.set_text("AssetsSearchBox", "crate", 10));
    assert!(probe.holds(prefab), "the prefab a folder down is a result");
    assert!(!probe.holds("Scene_lobby") && !probe.holds("LibraryFolder_props"));
    let at = centre(&probe, prefab);
    probe.hover(prefab, at, 40);
    assert!(
        probe
            .text_under("AssetFlyout")
            .iter()
            .any(|text| text == "Prefab · props"),
        "a result says where it lives: {:?}",
        probe.text_under("AssetFlyout")
    );
    probe.unhover(prefab, 5);
    assert!(probe.set_text("AssetsSearchBox", "kind:scene", 10));
    assert!(
        probe.holds("Scene_lobby")
            && probe.holds("Scene_vault")
            && !probe.holds(prefab)
            && !probe.holds("LibraryAsset_plank")
            && !probe.holds("LibraryFolder_props"),
        "kind:scene lists the scenes and nothing else"
    );
    assert!(probe.set_text("AssetsSearchBox", "kind:prefab", 10));
    assert!(
        probe.holds(prefab) && !probe.holds("Scene_lobby"),
        "kind:prefab lists the prefabs"
    );
    assert!(probe.set_text("AssetsSearchBox", "nothing like it", 10));
    assert!(probe.holds("LibraryEmpty"), "no match says so");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    crate::test_support::remove_project(&root);
}

#[test]
fn chosen_scene_shows_details() {
    let root = scratch_game("summary");
    std::fs::write(
        root.join("scenes/vault/scene.json"),
        "{\n\t\"class\": \"Folder\",\n\t\"about\": { \"tags\": [\"map\"], \"summary\": \"Three rooms and a hold\" }\n}\n",
    )
    .unwrap();
    write_prefab(&root, "props/Crate");
    std::fs::write(
        root.join("scenes/vault/Crate.json"),
        r#"{ "class": "Object", "id": "aaaaaaaaaaaaa", "scene": { "source": "props/Crate" } }"#,
    )
    .unwrap();

    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(open_scenes(&mut probe));
    assert!(probe.press("Scene_lobby", 20), "choosing the open scene");
    assert!(
        probe.text_under("InspectorBar") == ["Lobby"] && !probe.holds("DetailsScroll"),
        "inspects the scene itself, as the Explorer's World does: {:?}",
        probe.text_under("InspectorBar")
    );
    assert!(probe.press("Scene_vault", 20), "choosing another");
    let details = probe.text_under("DetailsScroll");
    assert!(
        details.iter().any(|text| text == "Three rooms and a hold"),
        "shows its own words in the Inspector: {details:?}"
    );
    assert!(
        details.iter().any(|text| text == "props/Crate"),
        "and what it places: {details:?}"
    );
    assert!(!probe.holds("DetailsStartBadge") && !probe.holds("DetailsOpenBadge"));
    assert!(probe.holds("SceneOpen") && probe.holds("ScenePlace"));

    assert!(probe.set_text("AssetsSearchBox", "kind:prefab", 10));
    assert!(probe.press("Scene_props/Crate", 20), "choosing a prefab");
    let details = probe.text_under("DetailsScroll");
    assert!(
        details.iter().any(|text| text == "vault"),
        "a prefab says where it is placed: {details:?}"
    );
    assert!(probe.press("ScenePlace", 20), "Place in scene");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let placed = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .filter(|node| {
            node.scene
                .as_deref()
                .is_some_and(|link| link.source == "props/Crate")
        })
        .count();
    assert_eq!(placed, 1, "an instance of it is in the lobby");

    crate::test_support::remove_project(&root);
}

#[test]
fn new_scene_created_and_opened() {
    let root = scratch_game("new-place");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Tab_Home", 10));
    assert!(
        probe.press("Ribbon_new-scene", 20),
        "Home offers a new scene"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.holds("NewSceneDialog"), "the dialog opened");

    assert!(probe.set_text("NewSceneNameBox", "Cold Storage", 10));
    assert!(probe.set_text("NewSceneTagsBox", "map", 5));
    assert!(probe.holds("NewSceneKey"));
    assert!(probe.press("NewSceneConfirm", 40), "Create takes a press");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("NewSceneDialog"),
        "the dialog closed on success"
    );

    assert!(
        root.join("scenes/cold-storage/scene.json").is_file(),
        "the scene is a directory"
    );
    let record: Value = serde_json::from_slice(
        &std::fs::read(root.join("scenes/cold-storage/scene.json")).unwrap(),
    )
    .unwrap();
    let descriptor = &record["about"];
    assert_eq!(descriptor["title"], "Cold Storage");
    assert_eq!(descriptor["tags"], json!(["map"]));
    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("cold-storage"),
        "and the editor opened it"
    );
    assert!(open_scenes(&mut probe));
    assert!(probe.holds("Scene_cold-storage"), "Assets lists it");
    let places = host.invoke("project.scenes", &Value::Null).unwrap();
    assert_eq!(places["scenes"].as_array().unwrap().len(), 3);
    assert_eq!(places["current"], "cold-storage");

    assert!(
        probe.right_click("Scene_cold-storage", 20),
        "a row takes a right-click"
    );
    assert!(
        probe.holds("MenuEntry_start")
            && !probe.holds("MenuEntry_open")
            && !probe.holds("MenuEntry_place"),
        "the open scene's menu sets the start, and neither opens it again nor places it in itself"
    );
    assert!(probe.press("MenuEntry_start", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(game::read_manifest(&root).unwrap().start, "cold-storage");
    let places = host.invoke("project.scenes", &Value::Null).unwrap();
    assert_eq!(
        places["game"]["start"], "cold-storage",
        "and the catalogue says so"
    );

    let world_root = children(&host, None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insertObject", "parent": world_root } }),
    )
    .unwrap();
    host.invoke("project.save", &Value::Null)
        .expect("the project saves");
    assert!(
        root.join("scenes/cold-storage").is_dir(),
        "the new place's content landed in its own files"
    );

    crate::test_support::remove_project(&root);
}

fn scene_picture(root: &std::path::Path, key: &str, ground: [u8; 3]) {
    use crate::home::thumbnails::{HEIGHT, WIDTH, scene_path};
    let file = scene_path(root, key);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(WIDTH, HEIGHT, |_, y| {
        let down = y as f32 / HEIGHT as f32;
        image::Rgb(if down > 0.6 {
            ground
        } else {
            [110.0 + 120.0 * down, 170.0 + 90.0 * down, 240.0].map(|value| value as u8)
        })
    })
    .save(file)
    .unwrap();
}

fn load_pictures(probe: &mut ShellProbe) {
    for _ in 0..10 {
        probe.step(3);
        probe.capture();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

#[test]
#[ignore]
fn scenes_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Studio capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let root = scratch_game("capture");
    super::assets::png(&root.join("assets/props/plank.png"), 64, 64, [180, 120, 80]);
    super::assets::png(&root.join("assets/sky.png"), 64, 64, [90, 140, 220]);
    scene_picture(&root, "lobby", [96, 168, 84]);
    scene_picture(&root, "vault", [205, 176, 122]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio capture");
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    write_prefab(&root, "props/Crate");
    host.invoke("project.reload", &Value::Null).ok();
    probe.press("Tab_Assets", 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-tree.png", rgba);
    }
    probe.press("LibraryFolder_props", 30);
    load_pictures(&mut probe);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-folder.png", rgba);
    }
    open_scenes(&mut probe);
    load_pictures(&mut probe);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes.png", rgba);
    }
    probe.press("Scene_vault", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes-chosen.png", rgba);
    }
    probe.right_click("Scene_vault", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes-menu.png", rgba);
    }
    probe.press("MenuEntry_more", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes-menu-more.png", rgba);
    }
    probe.key("Escape", false, false, 10);
    probe.key("Escape", false, false, 10);
    probe.press("Scene_vault", 40);
    probe.press("Ribbon_frame-all", 10);
    probe.step(20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes-switched.png", rgba);
    }
    probe.key("Escape", false, false, 10);
    probe.set_text("AssetsSearchBox", "kind:prefab", 30);
    load_pictures(&mut probe);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-prefabs.png", rgba);
    }
    probe.press("Scene_props/Crate", 4);
    probe.press("Scene_props/Crate", 2);
    for _ in 0..200 {
        probe.step(2);
        if open_scene_key(&host).as_deref() == Some("props/Crate") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    probe.press("Ribbon_frame-all", 10);
    probe.step(30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes-prefab.png", rgba);
    }
    probe.press("Tab_scene:vault", 30);
    probe.step(10);
    probe.right_click("Tab_scene:lobby", 10);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-scenes-tab-menu.png", rgba);
    }
    probe.key("Escape", false, false, 10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn assets_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Studio capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let root = scratch_game("assetcapture");
    let shared = root.join("Shared");
    std::fs::create_dir_all(shared.join("Props")).unwrap();
    std::fs::write(shared.join("Rules.astra"), "return { rounds = 3 }").unwrap();
    {
        use asterune_game_core::instance::object::Shape;
        use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent};

        let build = |name: &str, spec: &[(Shape, [f32; 3], [f32; 3], u8, [f32; 4])]| {
            let mut arena = InstanceArena::new();
            let folder = arena.allocate(ClassId::Object, name, InstanceComponent::None);
            for (index, (shape, size, at, material, color)) in spec.iter().enumerate() {
                let mut part = asterune_game_core::instance::object::ObjectComponent::block(
                    asterune_game_core::instance::object::Pose::at(glam::Vec3::from_array(*at)),
                    glam::Vec3::from_array(*size),
                    *color,
                );
                part.body = Some(Box::default());
                part.geometry.as_mut().unwrap().source =
                    asterune_game_core::instance::object::GeometrySource::Primitive(*shape);
                part.renderable.as_mut().unwrap().material = *material;
                let id = arena.allocate(
                    ClassId::Object,
                    format!("Piece{index}"),
                    InstanceComponent::Object(part),
                );
                arena.set_parent(id, Some(folder)).unwrap();
            }
            asterune_game_core::serialize::json::save_json_subtree(
                &mut arena,
                folder,
                &mut Default::default(),
            )
            .unwrap()
        };
        std::fs::write(
            shared.join("Props/Crate.json"),
            build(
                "Crate",
                &[
                    (
                        Shape::Block,
                        [4.0, 3.0, 4.0],
                        [0.0, 0.0, 0.0],
                        4,
                        [0.55, 0.36, 0.20, 1.0],
                    ),
                    (
                        Shape::Block,
                        [4.4, 0.4, 4.4],
                        [0.0, 1.7, 0.0],
                        4,
                        [0.42, 0.27, 0.15, 1.0],
                    ),
                ],
            ),
        )
        .unwrap();
        std::fs::write(
            shared.join("Props/Lamp.json"),
            build(
                "Lamp",
                &[
                    (
                        Shape::Cylinder,
                        [0.5, 8.0, 0.5],
                        [0.0, 0.0, 0.0],
                        8,
                        [0.30, 0.31, 0.34, 1.0],
                    ),
                    (
                        Shape::Ball,
                        [2.0, 2.0, 2.0],
                        [0.0, 5.0, 0.0],
                        2,
                        [1.0, 0.93, 0.72, 1.0],
                    ),
                ],
            ),
        )
        .unwrap();
        std::fs::write(
            shared.join("Props/Ramp.json"),
            build(
                "Ramp",
                &[(
                    Shape::Wedge,
                    [6.0, 3.0, 8.0],
                    [0.0, 0.0, 0.0],
                    1,
                    [0.62, 0.63, 0.65, 1.0],
                )],
            ),
        )
        .unwrap();
        for index in 0..10 {
            let tall = 2.0 + index as f32 * 0.6;
            std::fs::write(
                shared.join(format!("Props/Pillar{index}.json")),
                build(
                    &format!("Pillar{index}"),
                    &[(
                        Shape::Cylinder,
                        [1.6, tall, 1.6],
                        [0.0, 0.0, 0.0],
                        6,
                        [0.45, 0.47, 0.52, 1.0],
                    )],
                ),
            )
            .unwrap();
        }
    }

    let _process = asterune_engine::GpuLease::acquire();

    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio capture");
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };

    probe.press("Tab_Assets", 30);
    probe.press("AssetSource_shared", 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-top.png", rgba);
    }
    probe.press("Asset_Shared", 30);
    probe.press("Asset_Props", 40);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-grid.png", rgba);
    }
    assert!(
        probe.holds("Preview_Crate"),
        "the crate is drawn, not glyphed"
    );
    assert!(probe.holds("Preview_Lamp"));
    assert!(probe.holds("Preview_Ramp"));
    probe.press("Asset_Lamp", 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-chosen.png", rgba);
    }
    let at = centre(&probe, "Asset_Lamp");
    probe.hover("Asset_Lamp", at, 45);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-flyout.png", rgba);
    }
    assert!(probe.holds("AssetFlyout"), "the card opened");
    probe.unhover("Asset_Lamp", 5);
    probe.right_click("Asset_Crate", 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-menu.png", rgba);
    }
    probe.key("Escape", false, false, 10);
    probe.press("Crumb_Shared", 20);
    probe.press("Asset_Shared", 20);
    probe.right_click("Asset_Props", 20);
    probe.press("MenuEntry_unshare", 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-unshare.png", rgba);
    }
    assert!(probe.holds("UnshareDialog"), "the dialog opened");
    probe.press("UnshareCancel", 20);
    probe.set_text("AssetsSearchBox", "pillar", 40);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-assets-search.png", rgba);
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    crate::test_support::remove_project(&root);
}

#[test]
fn large_place_load_is_cancellable() {
    let root = scratch_heavy_game("heavy", 16000);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(open_scenes(&mut probe));
    assert!(probe.press("Scene_vault", 4));

    let held = asterune_studio_services::test_support::hold_scene_loads();
    assert!(probe.press("Scene_vault", 1));
    probe.step(1);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("lobby"),
        "the lobby stays open while the map is read"
    );
    assert!(probe.holds("LoadingOverlay"), "the card is over the view");
    assert!(probe.holds("LoadingBar") && probe.holds("LoadingCaption"));
    assert!(
        probe
            .text_under("LoadingCard")
            .iter()
            .any(|text| text == "Opening Vault"),
        "and names the place: {:?}",
        probe.text_under("LoadingCard")
    );
    assert!(
        probe.holds("LoadingCancel"),
        "and there is a way out, because the lobby is still there"
    );
    let places = host.invoke("project.scenes", &Value::Null).unwrap();
    assert_eq!(
        places["loading"], "vault",
        "the catalogue says which place is on its way"
    );
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(2);
    if probe.holds("LoadingPercent") {
        std::thread::sleep(std::time::Duration::from_millis(220));
        probe.step(2);
        let well = probe.rect("LoadingBar").expect("the bar mounted");
        let fill = probe.rect("ProgressFill").expect("with a fill");
        assert!(
            fill[2] > 1.0 && fill[2] <= well[2],
            "the fill follows the fraction: {fill:?} in {well:?}"
        );
    }
    assert!(
        probe.holds("LoadingOverlay"),
        "still reading: the place is large enough for the test"
    );

    assert!(probe.press("LoadingCancel", 5));
    drop(held);
    assert!(
        !probe.holds("LoadingOverlay"),
        "cancelling takes the card down"
    );
    assert_eq!(
        host.invoke("project.scenes", &Value::Null).unwrap()["loading"],
        Value::Null
    );
    std::thread::sleep(std::time::Duration::from_millis(400));
    probe.step(10);
    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("lobby"),
        "a cancelled read does not arrive"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Scene_vault", 1), "the chosen tile opens again");
    settle_scene(&host, &mut probe, "vault");
    assert!(!probe.holds("LoadingOverlay"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let bulk = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "Shared")
        .and_then(|node| node["id"].as_u64())
        .and_then(|service| {
            children(&host, Some(service))
                .into_iter()
                .find(|node| node["name"] == "Bulk")
        })
        .expect("the bulk folder arrived");
    assert_eq!(bulk["children"], 16000, "with every module in it");

    crate::test_support::remove_project(&root);
}

#[test]
fn cold_open_shows_window_before_load() {
    let root = scratch_heavy_game("cold", 3000);
    let _process = asterune_engine::GpuLease::acquire();
    let host =
        StudioHost::new(StudioProject::pending(&root, Some("vault")).expect("a stand-in opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (1600, 900), 8, false).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe
            .text_under("Tab_workspace")
            .iter()
            .any(|text| text == "Vault"),
        "the tab is the place's from the first frame: {:?}",
        probe.text_under("Tab_workspace")
    );
    let pending_now = host.invoke("project.manifest", &Value::Null).unwrap();
    assert_eq!(pending_now["scene"], "vault");
    if host.invoke("project.scenes", &Value::Null).unwrap()["loading"] == "vault" {
        assert!(
            probe.holds("LoadingOverlay"),
            "the card is over the empty view"
        );
        assert!(
            !probe.holds("LoadingCancel"),
            "with no way out of the only place"
        );
        let refused = host
            .invoke(
                "document.command",
                &json!({ "command": { "command": "insertObject",  } }),
            )
            .unwrap_err();
        assert_eq!(refused.message, "Loading scene…");
        assert!(
            host.invoke("project.save", &Value::Null).is_err(),
            "and so is saving nothing"
        );
    }

    settle_scene(&host, &mut probe, "vault");
    assert!(!probe.holds("LoadingOverlay"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        script_named(&host, "Vault").is_some(),
        "the real place replaced the stand-in"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insertObject",  } }),
    )
    .expect("and it can be edited now");
    let places = host.invoke("project.scenes", &Value::Null).unwrap();
    assert_eq!(
        places["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["pending"] == true)
            .count(),
        0
    );

    crate::test_support::remove_project(&root);
}

#[test]
#[ignore]
fn loading_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Studio capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let root = scratch_heavy_game("loading-capture", 30000);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio capture");
        return;
    }
    open_scenes(&mut probe);
    probe.press("Scene_vault", 1);
    std::thread::sleep(std::time::Duration::from_millis(120));
    probe.step(2);
    std::thread::sleep(std::time::Duration::from_millis(450));
    probe.step(30);
    probe.capture();
    std::fs::create_dir_all(&dir).expect("capture dir");
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join("studio-places-loading.png");
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn progress_query_after_load_preserves_scene() {
    let root = scratch_game("late-query");
    let _process = asterune_engine::GpuLease::acquire();
    let host =
        StudioHost::new(StudioProject::pending(&root, Some("lobby")).expect("a stand-in opens"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !host
        .loading
        .borrow_mut()
        .as_mut()
        .expect("pending lobby")
        .finished()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the lobby never finished reading"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(
        host.invoke("project.loading", &Value::Null).unwrap()["state"],
        "building"
    );
    assert_eq!(
        host.invoke("project.loading", &Value::Null).unwrap()["state"],
        "building"
    );

    let events = host.poll();
    let states: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == "loading")
        .map(|event| &event["state"])
        .collect();
    assert!(
        states.contains(&&json!("done")),
        "the pump adopts the place: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| event["kind"] == "loading" && event["state"] == "failed"),
        "{events:?}"
    );
    assert!(!host.invoke("project.manifest", &Value::Null).unwrap()["scene"].is_null());
    assert!(
        script_named(&host, "Lobby").is_some(),
        "the lobby is open, not a stand-in"
    );
    assert_eq!(
        host.invoke("project.loading", &Value::Null).unwrap(),
        Value::Null
    );
    crate::test_support::remove_project(&root);
}

#[test]
fn explorer_scenes_capture() {
    use asterune_game_core::instance::ClassId;

    let Some(out) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Explorer and Places captures");
        return;
    };
    let out = std::path::PathBuf::from(out);
    let root = scratch_game("explorer-places-capture");
    std::fs::write(
        root.join("scenes/vault/scene.json"),
        "{\n\t\"class\": \"Folder\",\n\t\"about\": { \"tags\": [\"map\"], \"summary\": \"Three rooms and a hold\" }\n}\n",
    )
    .unwrap();
    let shared = root.join("Shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("Rules.astra"), "return { rounds = 3 }").unwrap();

    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let (wall, door) = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let house = document
            .insert_instance(ClassId::Object, None)
            .expect("a model");
        document.rename(house, "House").unwrap();
        let wall = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(house),
            )
            .unwrap();
        document.rename(wall, "Wall").unwrap();
        let door = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(house),
            )
            .unwrap();
        document.rename(door, "Front Door").unwrap();
        let roof = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(house),
            )
            .unwrap();
        document.rename(roof, "Roof").unwrap();
        let props = document.insert_instance(ClassId::Folder, None).unwrap();
        document.rename(props, "Props").unwrap();
        for name in ["Crate", "Barrel", "Lamp"] {
            let part = document
                .insert_object(
                    asterune_game_core::instance::object::Recipe::Block,
                    Some(props),
                )
                .unwrap();
            document.rename(part, name).unwrap();
        }
        document.set_selection([wall]);
        (wall, door)
    };
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (1600, 900), 60, true).expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Explorer and Places captures");
        return;
    }
    std::fs::create_dir_all(&out).unwrap();
    let write = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..6 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).unwrap();
            let path = out.join(name);
            sheet.save(&path).unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    write(&mut probe, "explorer-00-tree.png");
    host.invoke("document.select", &json!({ "ids": [wall, door] }))
        .unwrap();
    probe.step(10);
    let row = format!("Row_{door}");
    let at = probe
        .rect(&row)
        .map(|r| (r[0] + 60.0, r[1] + 8.0))
        .expect("the door's row");
    probe.hover(&row, at, 10);
    write(&mut probe, "explorer-01-many.png");
    probe.unhover(&row, 5);
    assert!(probe.set_text("SearchField", "door", 2));
    std::thread::sleep(std::time::Duration::from_millis(220));
    probe.step(8);
    write(&mut probe, "explorer-02-search.png");
    assert!(probe.press("ExplorerSearchClear", 20));
    assert!(open_scenes(&mut probe));
    write(&mut probe, "scenes-00.png");
    let at = probe
        .rect("Scene_vault")
        .map(|r| (r[0] + 40.0, r[1] + 40.0))
        .expect("the vault");
    probe.hover("Scene_vault", at, 40);
    write(&mut probe, "scenes-01-hover.png");
    probe.unhover("Scene_vault", 5);
    host.invoke("project.openBeside", &json!({ "key": "vault" }))
        .unwrap();
    let script = script_named(&host, "Lobby").expect("the lobby's script");
    host.invoke("document.select", &json!({ "ids": [script] }))
        .unwrap();
    let beside = host.project.borrow().document().beside()[0].0;
    let guard = children(&host, Some(beside))[0]["id"].as_u64().unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "rename", "id": guard, "name": "Guard" } }),
    )
    .unwrap();
    probe.step(10);
    write(&mut probe, "explorer-03-beside.png");

    host.invoke("document.select", &json!({ "ids": [wall] }))
        .unwrap();
    probe.step(10);
    let row = format!("Row_{wall}");
    let from = probe
        .rect(&row)
        .map(|r| (r[0] + 60.0, r[1] + 8.0))
        .expect("the wall's row");
    let grid = probe.rect("LibraryGrid").expect("the scenes");
    let to = (grid[0] + grid[2] * 0.6, grid[1] + grid[3] * 0.5);
    probe.mouse_move(from, 2);
    probe.mouse_down(from, 2);
    probe.mouse_move((from.0 + 20.0, from.1), 2);
    probe.mouse_move(to, 6);
    write(&mut probe, "scenes-02-drop.png");
    probe.mouse_move(from, 4);
    probe.mouse_up(6);

    assert!(probe.right_click("Scene_vault", 10));
    assert!(probe.press("MenuEntry_more", 10));
    assert!(probe.press("MenuEntry_about", 20));
    write(&mut probe, "scenes-03-about.png");
    assert!(probe.press("SceneAboutCancel", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn new_scene_feature_creates_only_valid_scenes() {
    super::tasks::run_feature_spec(include_str!("new_scene_feature.astra"), "new_scene_feature");
}

#[test]
fn scenes_feature_switches_and_reports_refused_switches() {
    super::tasks::run_feature_spec(include_str!("scenes_feature.astra"), "scenes_feature");
}

#[test]
fn dialogs_feature_releases_owner_on_switch_and_teardown() {
    super::tasks::run_feature_spec(include_str!("dialogs_feature.astra"), "dialogs_feature");
}

#[test]
fn unselected_insert_preserves_path_after_reload() {
    use asterune_game_core::instance::paths;
    let host = StudioHost::new(scratch_project("insert-keeps-path"));
    let path_of = |id: u64| {
        let project = host.project.borrow();
        let document = project.document();
        paths::instance_path(document.arena(), document.root(), id).unwrap()
    };
    let inserted = |recipe: &str| {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "insertObject", "recipe": recipe } }),
        )
        .unwrap()["id"]
            .as_u64()
            .unwrap()
    };
    let block = inserted("Block");
    let path = path_of(block);
    assert_eq!(path, "World/Block", "in World, which holds the scene");
    host.project.borrow_mut().save().unwrap();
    host.reload_scene_from_disk().unwrap();
    let found = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Block")
        .map(|node| node.id);
    assert_eq!(found.map(path_of), Some(path), "where it was");
    let script = host
        .invoke(
            "document.command",
            &json!({ "command": { "command": "insert", "class": "ModuleScript" } }),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(
        !path_of(script).starts_with("World/"),
        "a script still goes to its own home: {}",
        path_of(script)
    );
}

#[test]
fn prefab_tab_preserves_framed_camera() {
    let root = scratch_game("prefab-framed");
    write_prefab(&root, "props/Crate");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; the view draws nothing to frame");
        return;
    }
    let focus = |probe: &mut ShellProbe| -> [f64; 3] {
        let state = probe.viewport("viewport.state", json!({})).unwrap();
        ["x", "y", "z"].map(|axis| state["focus"][axis].as_f64().unwrap())
    };
    let settle = |probe: &mut ShellProbe| {
        for _ in 0..20 {
            probe.step(4);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    settle(&mut probe);
    let lobby = focus(&mut probe);

    host.invoke("project.openScene", &json!({ "key": "props/Crate" }))
        .unwrap();
    settle_scene(&host, &mut probe, "props/Crate");
    settle(&mut probe);
    let crate_at = focus(&mut probe);
    assert!(
        (crate_at[0] - 202.0).abs() < 0.5,
        "the view went to the prefab, between its blocks at 200 and 204: {crate_at:?}"
    );

    assert!(probe.press("Tab_scene:lobby", 10));
    settle_scene(&host, &mut probe, "lobby");
    settle(&mut probe);
    let back = focus(&mut probe);
    assert!(
        back.iter().zip(lobby).all(|(a, b)| (a - b).abs() < 0.01),
        "the lobby looks where it did: {back:?} against {lobby:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    crate::test_support::remove_project(&root);
}

fn beside_of(host: &StudioHost, key: &str) -> Value {
    let listed = host.invoke("project.scenes", &Value::Null).unwrap();
    listed["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|scene| scene["key"] == key)
        .map(|scene| scene["beside"].clone())
        .unwrap()
}

#[test]
fn adjacent_scene_saves_to_own_files() {
    let root = scratch_game("beside");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");

    assert!(open_scenes(&mut probe));
    assert!(probe.right_click("Scene_vault", 10));
    assert!(
        probe.press("MenuEntry_beside", 20),
        "a scene's menu opens it beside"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("lobby"),
        "the lobby is still the scene edited"
    );
    let beside = beside_of(&host, "vault");
    let id = beside["id"].as_u64().expect("the vault is beside it");
    assert_eq!(beside["dirty"], json!(false));
    let row = format!("Row_{id}");
    assert!(probe.holds(&row), "its content is in the World");
    assert!(
        probe.text_under(&row).iter().any(|text| text == "loaded"),
        "{:?}",
        probe.text_under(&row)
    );

    let script = children(&host, Some(id))
        .into_iter()
        .find(|node| node["name"] == "Vault")
        .and_then(|node| node["id"].as_u64())
        .expect("the vault's script came with it");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "rename", "id": script, "name": "Guard" } }),
    )
    .unwrap();
    probe.step(4);
    assert_eq!(beside_of(&host, "vault")["dirty"], json!(true));
    assert!(
        probe.holds("RowChanged"),
        "the beside row wears the unsaved dot"
    );

    host.invoke("project.save", &json!({})).unwrap();
    let vault = root.join("scenes/vault");
    assert!(
        vault.join("Guard.server.astra").is_file(),
        "the edit went into the vault's files"
    );
    assert!(!vault.join("Vault.server.astra").exists());
    let mut lobby: Vec<String> = std::fs::read_dir(root.join("scenes/lobby"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    lobby.sort();
    assert_eq!(
        lobby,
        ["Lobby.server.astra", "scene.json"],
        "and none of it into the lobby's"
    );
    assert_eq!(beside_of(&host, "vault")["dirty"], json!(false));
    probe.step(4);
    assert!(!probe.holds("RowChanged"), "saved, the dot goes");

    assert!(probe.press(&row, 6));
    assert!(
        probe.press(&format!("Dismiss_{id}"), 20),
        "a chosen beside row has a ✕"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(beside_of(&host, "vault"), Value::Null, "the ✕ took it out");
    assert!(!probe.holds(&row));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn scene_menu_edits_persist_after_save() {
    let root = scratch_game("scene-about");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");

    assert!(open_scenes(&mut probe));
    assert!(probe.right_click("Scene_lobby", 10));
    assert!(probe.press("MenuEntry_more", 10));
    assert!(
        probe.press("MenuEntry_about", 20),
        "a scene's menu edits its details"
    );
    assert!(probe.holds("SceneAboutDialog"));
    assert!(probe.set_text("SceneAboutTitle", "Grand Lobby", 2));
    assert!(probe.set_text("SceneAboutSummary", "Where everyone starts", 2));
    assert!(probe.set_text("SceneAboutTags", "lobby, hub, ", 2));
    assert!(probe.press("SceneAboutSave", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds("SceneAboutDialog"));
    assert!(
        probe
            .text_under("Scene_lobby")
            .iter()
            .any(|text| text == "Grand Lobby"),
        "its tile has its new title: {:?}",
        probe.text_under("Scene_lobby")
    );

    let world = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "World")
        .and_then(|node| node["id"].as_u64())
        .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setAttribute", "id": world, "name": "Rounds", "value": 3 } }),
    )
    .unwrap();
    host.invoke("project.save", &json!({})).unwrap();
    let text = std::fs::read_to_string(root.join("scenes/lobby/scene.json")).unwrap();
    assert!(
        text.contains("Rounds"),
        "the save wrote the scene's root: {text}"
    );
    assert!(text.contains("\"title\": \"Grand Lobby\""), "{text}");
    assert!(
        text.contains("\"summary\": \"Where everyone starts\""),
        "{text}"
    );
    assert!(text.contains("\"hub\""), "{text}");
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn scene_menu_keeps_rare_actions_under_more() {
    let root = scratch_game("scene-menu");
    write_prefab(&root, "props/Crate");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Assets", 30));

    assert!(probe.right_click("Scene_vault", 10));
    let top = [
        "open", "beside", "place", "start", "rename", "move", "more", "delete",
    ];
    let ys: Vec<f32> = top
        .iter()
        .map(|key| {
            probe
                .rect(&format!("MenuEntry_{key}"))
                .unwrap_or_else(|| panic!("{key} is in the menu"))[1]
        })
        .collect();
    assert!(
        ys.windows(2).all(|pair| pair[0] < pair[1]),
        "in order {top:?}: {ys:?}"
    );
    let rare = ["about", "copy-key", "find-references", "move-to-package"];
    assert!(
        rare.iter()
            .all(|key| !probe.holds(&format!("MenuEntry_{key}"))),
        "the rare actions are not on the first level"
    );
    assert!(probe.press("MenuEntry_more", 10));
    assert!(
        rare.iter()
            .all(|key| probe.holds(&format!("MenuEntry_{key}"))),
        "More holds them"
    );
    probe.key("Escape", false, false, 6);
    probe.key("Escape", false, false, 6);

    assert!(probe.right_click("Scene_vault", 10));
    assert!(probe.press("MenuEntry_move", 10));
    assert!(
        probe.holds("MenuEntry_move:") && probe.holds("MenuEntry_move:props"),
        "Move to lists the top and the folders"
    );
    assert!(probe.press("MenuEntry_move:props", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        root.join("scenes/props/vault").is_dir() && !root.join("scenes/vault").exists(),
        "moving a scene to a folder renames its key"
    );
    assert!(
        probe.holds("Scene_props/vault"),
        "and Assets follows it into the folder"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn folder_rename_moves_scenes() {
    let root = scratch_game("scene-folder-rename");
    write_prefab(&root, "props/Crate");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Assets", 30));
    assert!(probe.right_click("LibraryFolder_props", 10));
    assert!(probe.press("MenuEntry_rename", 20));
    assert!(probe.set_text("RenameBox", "pieces", 2));
    assert!(probe.press("RenameConfirm", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        root.join("scenes/pieces/Crate.json").is_file() && !root.join("scenes/props").exists(),
        "the prefab's key starts with the new name"
    );
    assert!(probe.holds("LibraryFolder_pieces") && !probe.holds("LibraryFolder_props"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn folder_delete_refused_while_holding_scenes() {
    let root = scratch_game("scene-folder-delete");
    write_prefab(&root, "props/Crate");
    super::assets::png(&root.join("assets/props/plank.png"), 16, 16, [180, 120, 80]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Assets", 30));
    assert!(probe.right_click("LibraryFolder_props", 10));
    assert!(probe.press("MenuEntry_delete", 20));
    if probe.holds("AssetDeleteConfirm") {
        assert!(probe.press("AssetDeleteConfirm", 20));
    }
    assert!(
        root.join("scenes/props/Crate.json").is_file()
            && root.join("assets/props/plank.png").is_file(),
        "the prefab in it keeps it, files and all"
    );
    assert!(probe.holds("LibraryFolder_props"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn open_scene_moves_into_folder() {
    let root = scratch_game("scene-open-move");
    write_prefab(&root, "props/Crate");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    assert_eq!(open_scene_key(&host).as_deref(), Some("lobby"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Assets", 30));
    assert!(probe.right_click("Scene_lobby", 10));
    assert!(probe.press("MenuEntry_move", 10));
    assert!(probe.press("MenuEntry_move:props", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        root.join("scenes/props/lobby/Lobby.server.astra").is_file()
            && !root.join("scenes/lobby").exists(),
        "its files moved"
    );
    assert_eq!(
        open_scene_key(&host).as_deref(),
        Some("props/lobby"),
        "it stays open, read from where it went"
    );
    let listed = host.invoke("project.scenes", &Value::Null).unwrap();
    assert_eq!(
        (listed["current"].clone(), listed["game"]["start"].clone()),
        (json!("props/lobby"), json!("props/lobby"))
    );
    assert!(
        script_named(&host, "Lobby").is_some(),
        "its content is in the World"
    );
    assert!(
        probe.holds("Scene_props/lobby") && !probe.holds("Scene_lobby"),
        "Assets follows it into the folder"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn rename_keeps_scene_tabs_open() {
    let root = scratch_game("scene-rename-tabs");
    write_prefab(&root, "props/Crate");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(open_scene_tile(&mut probe, "vault", 2));
    settle_scene(&host, &mut probe, "vault");
    assert!(probe.holds("Tab_scene:lobby"));

    assert!(probe.right_click("Scene_lobby", 10));
    assert!(probe.press("MenuEntry_move", 10));
    assert!(probe.press("MenuEntry_move:props", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(root.join("scenes/props/lobby").is_dir());
    assert!(
        probe.holds("Tab_scene:props/lobby") && !probe.holds("Tab_scene:lobby"),
        "the parked scene keeps a tab, under its new key"
    );
    let lobby = probe.rect("Tab_scene:props/lobby").unwrap();
    let vault = probe.rect("Tab_workspace").unwrap();
    assert!(lobby[0] < vault[0], "in its place: {lobby:?} {vault:?}");

    assert!(probe.press("Tab_scene:props/lobby", 10));
    settle_scene(&host, &mut probe, "props/lobby");
    assert!(
        script_named(&host, "Lobby").is_some(),
        "it opens from where it went"
    );
    assert!(
        probe.holds("Tab_scene:vault"),
        "and the vault keeps its tab"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn unsaved_scene_move_asks_to_save() {
    let root = scratch_game("scene-move-save");
    write_prefab(&root, "props/Crate");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let unsaved = |host: &StudioHost| {
        host.invoke("session.state", &Value::Null).unwrap()["dirty"]
            .as_bool()
            .unwrap()
    };
    let id = script_named(&host, "Lobby").unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "rename", "id": id, "name": "Greeter" } }),
    )
    .unwrap();
    probe.step(4);
    assert!(probe.press("Tab_Assets", 30));
    let move_vault = |probe: &mut ShellProbe| {
        assert!(probe.right_click("Scene_vault", 10));
        assert!(probe.press("MenuEntry_move", 10));
        assert!(probe.press("MenuEntry_move:props", 30));
    };

    move_vault(&mut probe);
    assert!(
        probe.holds("SaveBeforeRenameDialog"),
        "unsaved edits ask first"
    );
    assert!(probe.press("SaveBeforeRenameCancel", 20));
    assert!(
        root.join("scenes/vault").is_dir() && !root.join("scenes/props/vault").exists(),
        "cancelled, nothing moves"
    );
    assert!(unsaved(&host), "and the edits stay unsaved");

    move_vault(&mut probe);
    assert!(probe.press("SaveBeforeRenameConfirm", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        root.join("scenes/lobby/Greeter.server.astra").is_file(),
        "the edits were saved"
    );
    assert!(
        root.join("scenes/props/vault").is_dir() && !root.join("scenes/vault").exists(),
        "then the scene moved"
    );
    assert!(!unsaved(&host));
    assert!(probe.holds("Scene_props/vault"));
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn scene_renames_roll_back_on_failure() {
    let root = scratch_game("scene-rename-rollback");
    write_prefab(&root, "props/Crate");
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let refused = host.invoke(
        "project.renameScenes",
        &json!({ "moves": [
            { "from": "lobby", "to": "stash/lobby" },
            { "from": "vault", "to": "props/Crate" },
        ] }),
    );
    assert!(refused.is_err(), "props/Crate is taken: {refused:?}");
    assert!(
        root.join("scenes/lobby/Lobby.server.astra").is_file()
            && !root.join("scenes/stash").exists(),
        "the first rename went back"
    );
    assert!(root.join("scenes/vault/Vault.server.astra").is_file());
    assert_eq!(open_scene_key(&host).as_deref(), Some("lobby"));

    let renamed = host
        .invoke(
            "project.renameScenes",
            &json!({ "moves": [
                { "from": "lobby", "to": "stash/lobby" },
                { "from": "vault", "to": "stash/vault" },
            ] }),
        )
        .unwrap();
    assert_eq!(
        renamed
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["to"].clone())
            .collect::<Vec<_>>(),
        [json!("stash/lobby"), json!("stash/vault")]
    );
    assert!(root.join("scenes/stash/lobby").is_dir() && root.join("scenes/stash/vault").is_dir());
    assert_eq!(open_scene_key(&host).as_deref(), Some("stash/lobby"));
    crate::test_support::remove_project(&root);
}

#[test]
fn scene_and_folder_share_name() {
    let root = scratch_game("scene-folder-name");
    super::assets::png(&root.join("assets/vault/note.png"), 16, 16, [180, 120, 80]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Assets", 30));
    assert!(
        probe.holds("Scene_vault") && probe.holds("LibraryFolder_vault"),
        "both are at the top"
    );
    assert!(probe.press("LibraryFolder_vault", 30));
    assert!(
        probe.holds("LibraryAsset_note") && !probe.holds("Scene_vault"),
        "the folder tile goes into the folder"
    );
    assert!(probe.press("AssetFolderRoot", 30));
    assert!(probe.right_click("Scene_vault", 10));
    assert!(
        probe.holds("MenuEntry_beside"),
        "the scene tile has the scene's menu"
    );
    probe.key("Escape", false, false, 6);

    assert!(probe.right_click("LibraryFolder_vault", 10));
    assert!(probe.press("MenuEntry_rename", 20));
    assert!(probe.set_text("RenameBox", "notes", 2));
    assert!(probe.press("RenameConfirm", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        root.join("assets/notes/note.png").is_file()
            && root.join("scenes/vault/Vault.server.astra").is_file()
            && !root.join("scenes/notes").exists(),
        "renaming the folder leaves the scene of its name"
    );
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn explorer_drop_creates_scene() {
    let root = scratch_game("drop-scene");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bench = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let bench = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        document.rename(bench, "Bench").unwrap();
        document.set_selection([bench]);
        bench
    };
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(open_scenes(&mut probe));
    probe.step(10);
    let centre = |rect: [f32; 4]| (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    let row = format!("Row_{bench}");
    let from = centre(probe.rect(&row).expect("the bench's row"));
    let to = centre(probe.rect("LibraryGrid").expect("the scenes"));
    assert!(probe.drag(&row, from, to, 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        root.join("scenes/bench.json").is_file(),
        "a scene keyed as New Scene keys its name"
    );
    {
        let project = host.project.borrow();
        let link = project
            .document()
            .arena()
            .get(bench)
            .and_then(|node| node.scene.clone());
        assert_eq!(
            link.map(|link| link.source).as_deref(),
            Some("bench"),
            "the bench is its instance now"
        );
    }
    probe.step(10);
    assert!(probe.holds("Scene_bench"), "its tile is there");

    let second = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let second = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        document.rename(second, "Bench").unwrap();
        document.set_selection([second]);
        second
    };
    host.announce_selection();
    probe.step(10);
    let row = format!("Row_{second}");
    let from = centre(probe.rect(&row).expect("the second bench's row"));
    assert!(probe.drag(&row, from, to, 20));
    assert!(root.join("scenes/bench-2.json").is_file());
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    std::fs::remove_dir_all(root).ok();
}

fn open_scene_waiting(host: &StudioHost, key: &str) {
    host.invoke("project.openScene", &json!({ "key": key }))
        .unwrap();
    let started = std::time::Instant::now();
    while host.loading.borrow().is_some() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "{key} loads"
        );
        host.pump_load();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(host.project.borrow().scene_key(), Some(key));
}

fn scratch_game_with_cellar(tag: &str) -> std::path::PathBuf {
    let root = scratch_game(tag);
    std::fs::create_dir_all(root.join("scenes/cellar")).unwrap();
    std::fs::write(
        root.join("scenes/cellar/scene.json"),
        "{ \"class\": \"Folder\" }\n",
    )
    .unwrap();
    root
}

#[test]
fn beside_scene_opens_nowhere_else() {
    let root = scratch_game_with_cellar("beside-once");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    host.invoke("project.openBeside", &json!({ "key": "vault" }))
        .unwrap();
    assert!(
        host.invoke("project.openScene", &json!({ "key": "vault" }))
            .is_err(),
        "not in a tab of its own"
    );

    open_scene_waiting(&host, "cellar");
    assert!(
        host.invoke("project.openBeside", &json!({ "key": "vault" }))
            .is_err(),
        "not beside a second scene while the parked lobby has it"
    );
    assert!(
        host.invoke("project.openScene", &json!({ "key": "vault" }))
            .is_err()
    );
    assert!(
        host.invoke("project.deleteScene", &json!({ "key": "vault" }))
            .is_err()
    );
    assert!(root.join("scenes/vault/scene.json").is_file());
    crate::test_support::remove_project(&root);
}

#[test]
fn delete_scene_rejects_unsaved_documents() {
    let root = scratch_game_with_cellar("delete-unsaved");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insertScene", "key": "cellar" } }),
    )
    .unwrap();
    let refused = host
        .invoke("project.deleteScene", &json!({ "key": "cellar" }))
        .unwrap_err();
    assert!(
        refused.message == "Save changes before deleting a scene",
        "{}",
        refused.message
    );
    assert!(root.join("scenes/cellar/scene.json").is_file());
    crate::test_support::remove_project(&root);
}

#[test]
fn duplicate_of_beside_scene_is_plain_instance() {
    let root = scratch_game("beside-duplicate");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    let opened = host
        .invoke("project.openBeside", &json!({ "key": "vault" }))
        .unwrap();
    let beside = opened["id"].as_u64().unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "duplicate" } }),
    )
    .unwrap();
    let project = host.project.borrow();
    let document = project.document();
    assert_eq!(document.beside(), vec![(beside, "vault".to_owned())]);
    let copy = document.selection().next().unwrap();
    assert_ne!(copy, beside);
    assert_eq!(
        document
            .arena()
            .get(copy)
            .unwrap()
            .scene
            .as_deref()
            .map(|link| (link.source.as_str(), link.beside)),
        Some(("vault", false))
    );
    drop(project);
    crate::test_support::remove_project(&root);
}

#[test]
fn beside_root_attribute_saves_to_scene() {
    let root = scratch_game("beside-root");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    let opened = host
        .invoke("project.openBeside", &json!({ "key": "vault" }))
        .unwrap();
    let beside = opened["id"].as_u64().unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setAttribute", "id": beside, "name": "Rounds", "value": 3 } }),
    )
    .unwrap();
    assert_eq!(beside_of(&host, "vault")["dirty"], json!(true));
    host.invoke("project.save", &json!({})).unwrap();
    let vault = std::fs::read_to_string(root.join("scenes/vault/scene.json")).unwrap();
    assert!(vault.contains("Rounds"), "{vault}");
    assert!(
        vault.contains("\"map\""),
        "the scene keeps what it says of itself: {vault}"
    );
    let lobby = std::fs::read_to_string(root.join("scenes/lobby/scene.json")).unwrap();
    assert!(!lobby.contains("Rounds"), "{lobby}");
    assert_eq!(beside_of(&host, "vault")["dirty"], json!(false));
    crate::test_support::remove_project(&root);
}

#[test]
fn beside_rows_follow_scene_switch_at_equal_revision() {
    let root = scratch_game_with_cellar("beside-rows");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    let opened = host
        .invoke("project.openBeside", &json!({ "key": "vault" }))
        .unwrap();
    let beside = opened["id"].as_u64().unwrap();
    let bump = |id: u64, value: u64| {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "setAttribute", "id": id, "name": "Bump", "value": value } }),
        )
        .unwrap();
    };
    for value in 0..8 {
        bump(beside, value);
    }
    assert_eq!(beside_of(&host, "vault")["dirty"], json!(true));
    let lobby_revision = host.project.borrow().document().revision();

    open_scene_waiting(&host, "cellar");
    let world = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "World")
        .and_then(|node| node["id"].as_u64())
        .unwrap();
    let mut value = 0;
    while host.project.borrow().document().revision() < lobby_revision {
        bump(world, value);
        value += 1;
    }
    assert_eq!(host.project.borrow().document().revision(), lobby_revision);
    assert_eq!(
        beside_of(&host, "vault"),
        Value::Null,
        "the cellar has nothing beside it"
    );
    crate::test_support::remove_project(&root);
}

#[test]
fn make_scene_rejects_key_differing_in_case() {
    let root = scratch_game("make-scene-case");
    let host = StudioHost::new(StudioProject::open(&root).unwrap());
    let insert = || {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "insert", "class": "Object" } }),
        )
        .unwrap();
        host.project.borrow().document().selection().next().unwrap()
    };
    let first = insert();
    host.invoke("project.makeScene", &json!({ "key": "crate", "id": first }))
        .unwrap();
    let written = std::fs::read_to_string(root.join("scenes/crate.json")).unwrap();
    let second = insert();
    let refused = host
        .invoke(
            "project.makeScene",
            &json!({ "key": "Crate", "id": second }),
        )
        .unwrap_err();
    assert!(refused.message.contains("already"), "{}", refused.message);
    assert_eq!(
        std::fs::read_to_string(root.join("scenes/crate.json")).unwrap(),
        written
    );
    crate::test_support::remove_project(&root);
}
