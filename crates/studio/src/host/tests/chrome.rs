use asterune_engine::shell::ShellProbe;
use asterune_engine::{player_settings, shell};
use asterune_game_core::reflection::Variant;
use asterune_server_core::profiles;

use super::*;
use crate::document::{ScriptProperty, geometry};

#[test]
fn tray_animates_in_and_out() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("ribbon-tray-motion"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Test", 40));
    let before = probe.rect("RibbonGroup_debug").expect("Debug mounted")[0];
    assert!(!probe.holds("RibbonGroup_devtools"));

    host.force_playtest_running(true);
    probe.step(120);
    assert!(
        probe.holds("RibbonGroup_devtools"),
        "the dev tools join the band when a playtest starts"
    );
    let moved = probe.rect("RibbonGroup_debug").expect("Debug mounted")[0];
    assert!(moved > before, "and Debug made room: {before} -> {moved}");

    host.force_playtest_running(false);
    probe.step(6);
    assert!(
        probe.holds("RibbonGhost") && !probe.holds("RibbonGroup_devtools"),
        "when it stops, the tray closes rather than vanishing"
    );
    probe.step(120);
    assert!(
        !probe.holds("RibbonGhost"),
        "and is gone once it has closed"
    );
    assert_eq!(
        probe.rect("RibbonGroup_debug").expect("Debug mounted")[0],
        before,
        "and Debug is back where it was"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn ribbon_command_and_split_button() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("menus"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let world_root = children(&host, None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .expect("the document has a world");
    let before = children(&host, Some(world_root)).len();

    assert!(
        probe.holds("Ribbon_paste"),
        "the Home tab's clipboard group"
    );
    assert!(
        !probe.holds("Ribbon_light"),
        "a tab that is not open draws nothing"
    );

    assert!(
        probe.press("Ribbon_shape", 20),
        "the Insert group has a Shape button"
    );
    assert!(
        probe.holds("MenuEntry_wedge"),
        "its chevron opened the dropdown: {:?}",
        probe.logs
    );
    assert!(
        probe.press("MenuEntry_wedge", 20),
        "the dropdown offers a wedge"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("MenuEntry_wedge"),
        "choosing an entry closes the menu"
    );
    assert_eq!(
        children(&host, Some(world_root)).len(),
        before + 1,
        "the dropdown's command inserted into the open document"
    );

    let chosen: Vec<Value> = children(&host, Some(world_root));
    let world_children: Vec<u64> = chosen
        .iter()
        .filter_map(|node| node["id"].as_u64())
        .collect();
    let parts = chosen
        .iter()
        .filter(|node| node["class"] == "Object")
        .count();
    assert!(
        parts >= 1 && parts < world_children.len(),
        "a mixed selection"
    );
    host.invoke("document.select", &json!({ "ids": world_children.clone() }))
        .expect("the host takes a multi-selection");
    let applied = host
        .invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "setSelectionProperty", "name": "Transparency", "value": 0.5 },
            }),
        )
        .expect("the command applies");
    assert_eq!(
        applied["count"].as_u64(),
        Some(parts as u64),
        "every selected part took it, and nothing else complained"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    let untouched = host
        .invoke("document.selection", &Value::Null)
        .expect("the host reports its selection");
    assert_eq!(
        untouched["ids"].as_array().map(Vec::len),
        Some(world_children.len())
    );

    assert!(probe.press("Tab_Model", 20), "the tab row has a Model tab");
    assert!(
        probe.holds("Ribbon_light") && !probe.holds("Ribbon_paste"),
        "the Model tab's own groups replaced Home's: {:?}",
        probe.logs
    );
    host.invoke("document.select", &json!({ "ids": [] }))
        .expect("the host clears a selection");
    assert!(
        probe.press("Ribbon_folder", 20),
        "the Parts group has a Folder button"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("MenuEntry_wedge"),
        "a plain ribbon button runs its command with no menu in the way"
    );
    assert_eq!(
        children(&host, Some(world_root)).len(),
        before + 2,
        "and the command reached the document"
    );
}

#[test]
fn ribbon_bake_runs_as_single_undoable_task() {
    use asterune_game_core::reflection::Variant;
    let mut project = scratch_project("bake");
    project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a floor");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let refused = host
        .invoke("lighting.bake", &json!({}))
        .expect_err("a bake with no volume is refused");
    assert!(
        refused.message.contains("Add a LightProbeVolume"),
        "and says why: {refused}"
    );

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the bake");
        return;
    }
    let volume = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let volume = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::LightProbeVolume,
                None,
            )
            .expect("a volume");
        document
            .set_reflected_property(volume, "Geometry.Size", Variant::Vector3([8.0, 8.0, 8.0]))
            .expect("a small volume");
        document
            .set_reflected_property(volume, "LightProbeVolume.ProbeSpacing", Variant::Float(4.0))
            .expect("few probes");
        volume
    };
    host.announce_document();
    probe.step(10);
    assert!(probe.press("Tab_Model", 20), "the tab row has a Model tab");
    assert!(
        probe.press("Ribbon_bake-lighting", 5),
        "the Lighting group has Bake"
    );
    let file = || -> String {
        let project = host.project.borrow();
        let object = project.document().arena().object(volume).unwrap();
        object.light_probe_volume().unwrap().baked_lighting.clone()
    };
    for _ in 0..600 {
        if !file().is_empty() {
            break;
        }
        probe.step(1);
        probe.capture();
    }
    let file = file();
    assert!(
        file.starts_with("asset://BakedLighting/") && file.ends_with(".astbake"),
        "the volume names its bake file: {file:?}"
    );
    let path = asterune_game_core::assets::AssetPath::parse(&file)
        .unwrap()
        .join(&host.assets_root());
    let bytes = std::fs::read(&path).expect("the bake file is in the project's assets");
    assert!(bytes.starts_with(b"ABAK"), "it holds a bake");
    assert_eq!(
        host.project.borrow().document().undo_label(),
        Some("Bake Lighting"),
        "one undoable edit"
    );
    let measuring = std::time::Instant::now();
    let mut status = Value::Null;
    while measuring.elapsed() < std::time::Duration::from_secs(10) {
        probe.step(1);
        probe.capture();
        status = host
            .invoke("lighting.status", &json!({}))
            .expect("bake states");
        if status["baked"] == json!(1) {
            break;
        }
    }
    assert_eq!(
        status["baked"],
        json!(1),
        "the viewport says it is baked: {status}"
    );
    assert_eq!(status["baking"], json!(false));
}

#[test]
fn ribbon_inserts_disabled_when_unplaceable() {
    let mut project = scratch_project("insert-dimming");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a wall to hang things on");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);

    let refusals = |host: &Rc<StudioHost>| -> Value {
        host.invoke("document.insertable", &json!({}))
            .expect("a catalog")
    };
    let refused = |catalog: &Value, name: &str| -> bool {
        catalog["classes"]
            .as_array()
            .expect("a class list")
            .iter()
            .find(|class| class["name"] == name)
            .map(|class| class["allowed"] == json!(false))
            .unwrap_or(false)
    };

    let catalog = refusals(&host);
    assert!(refused(&catalog, "Decal"));
    assert!(refused(&catalog, "PointLight"));
    assert!(refused(&catalog, "ParticleEmitter"));
    assert!(!refused(&catalog, "Object"));
    assert!(!refused(&catalog, "Script"));
    assert!(!refused(&catalog, "Sound"));

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("Tab_Model", 20));
    let before = host.project.borrow().document().arena().len();
    probe.press("Ribbon_decal", 20);
    assert_eq!(
        host.project.borrow().document().arena().len(),
        before,
        "a dimmed Decal cell inserted something"
    );

    host.project
        .borrow_mut()
        .document_mut()
        .set_selection([part]);
    let catalog = refusals(&host);
    assert!(
        !refused(&catalog, "Decal"),
        "a wall is somewhere a Decal goes"
    );
    assert!(!refused(&catalog, "PointLight"));
    assert!(!refused(&catalog, "ParticleEmitter"));
}

#[test]
fn ribbon_attaches_prompt_to_selection() {
    let mut project = scratch_project("ribbon-prompt");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    project.document_mut().set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    assert!(probe.press("Tab_Model", 20));
    let prompts = || -> Vec<u64> {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .builtin_ids(asterune_game_core::instance::object::ComponentKind::ProximityPrompt)
            .to_vec()
    };
    probe.press("Ribbon_prompt", 6);
    assert!(prompts().is_empty());

    host.invoke("document.select", &json!({ "ids": [part] }))
        .unwrap();
    probe.step(20);
    assert!(probe.press("Ribbon_prompt", 6));
    assert_eq!(prompts(), [part]);
}

#[test]
#[ignore]
fn empty_states_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the empty-state captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let project = scratch_project("empty-capture");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the empty-state captures");
        return;
    }
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    shot(&mut probe, "empty-output.png");
    for (tab, name) in [
        ("Tab_Problems", "empty-problems.png"),
        ("Tab_Find", "empty-find.png"),
        ("Tab_Animation", "empty-animation.png"),
        ("Tab_Properties", "empty-properties.png"),
    ] {
        if let Some(panel @ ("Problems" | "Find" | "Animation")) = tab.strip_prefix("Tab_") {
            show_panel(&host, &mut probe, panel);
        }
        assert!(probe.press(tab, 30), "{tab}");
        shot(&mut probe, name);
    }
    assert!(probe.press("Tab_Assets", 30));
    probe.step(30);
    shot(&mut probe, "empty-assets.png");
    if probe.press("AssetFolder_audio", 30) {
        shot(&mut probe, "empty-assets-folder.png");
    }
    assert!(probe.press("Tab_Explorer", 30));
    probe.submit("SearchField", "Nothing like it", 20);
    shot(&mut probe, "empty-explorer-search.png");
    probe.submit("SearchField", "", 20);
    if probe.press("Tab_Home", 20) && probe.press("Ribbon_insert", 20) {
        assert!(probe.set_text("InsertSearchBox", "nothing like it", 20));
        shot(&mut probe, "empty-insert.png");
        probe.key("Escape", false, false, 10);
    }
    if probe.press("SyncChip", 20) {
        shot(&mut probe, "empty-sync.png");
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn menu_flyout_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the menu flyout capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("flyout-capture"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the menu flyout capture");
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };

    assert!(probe.right_click("Tab_Explorer", 20));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-menu-closed.png", rgba);
    }

    assert!(probe.hover("MenuEntry_dock-tab-move", (0.0, 0.0), 20));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-menu-flyout.png", rgba);
    }
}

#[test]
#[ignore]
fn narrow_ribbon_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the narrow ribbon capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1180;
    const H: u32 = 760;
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("narrow"));
    let mut probe =
        shell::probe(&config(), host, (W, H), 120, true).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the narrow ribbon capture");
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };

    probe.press("Tab_Model", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-ribbon-narrow.png", rgba);
    }
    probe.press("RibbonScrollRight", 20);
    probe.press("RibbonScrollRight", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-ribbon-narrow-paged.png", rgba);
    }
    assert!(
        probe.logs.is_empty(),
        "logged while paging: {:?}",
        probe.logs
    );
}

#[test]
#[ignore]
fn ribbon_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the ribbon captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let preferences = dir.join("ribbon-capture-settings.json");
    let _ = std::fs::remove_file(&preferences);
    crate::settings::pin_for_test(Some(preferences));
    for (width, suffix) in [
        (800u32, "-tiny"),
        (1100, "-narrow"),
        (1920, "-wide"),
        (1600, ""),
    ] {
        let mut project = scratch_project("ribbon-capture");
        let part = project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("something to select");
        project.document_mut().set_selection(Some(part));
        let host = StudioHost::new(project);
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let mut probe = shell::probe(&config(), bridge, (width, 900), 120, true)
            .expect("mount the Studio interface");
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        if probe.rgba.is_none() {
            eprintln!("no GPU adapter; skipping the ribbon captures");
            return;
        }
        let write = |name: String, rgba: Vec<u8>| {
            let window = image::RgbaImage::from_raw(width, 900, rgba).expect("rgba");
            let band = image::imageops::crop_imm(&window, 0, 0, width, 190).to_image();
            let path = dir.join(name);
            band.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        };
        for tab in [
            "Home", "Model", "Terrain", "Animate", "Test", "View", "Script", "Plugins",
        ] {
            probe.press(&format!("Tab_{tab}"), 30);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                write(format!("ribbon-{tab}{suffix}.png"), rgba);
            }
        }
        probe.press("Tab_Terrain", 30);
        probe.press("Ribbon_terrain-add", 30);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write(format!("ribbon-armed{suffix}.png"), rgba);
        }
        probe.key("Escape", false, false, 10);
        probe.press("Tab_Home", 30);
        for (name, shot) in [
            ("Ribbon_save", "hover-large"),
            ("Ribbon_copy", "hover-small"),
        ] {
            let cell = probe.rect(name).unwrap_or([0.0; 4]);
            probe.hover(name, (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5), 20);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                write(format!("ribbon-{shot}{suffix}.png"), rgba);
            }
            probe.unhover(name, 10);
        }
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        if width == 1600 {
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                image::RgbaImage::from_raw(width, 900, rgba)
                    .expect("rgba")
                    .save(dir.join("ribbon-window.png"))
                    .expect("save the capture");
            }
            if probe.press("SettingsButton", 30)
                && probe.press("Rail_appearance", 20)
                && probe.press("Theme_paper", 20)
            {
                probe.key("Escape", false, false, 12);
                for tab in ["Home", "Terrain", "Test"] {
                    probe.press(&format!("Tab_{tab}"), 30);
                    probe.capture();
                    if let Some(rgba) = probe.rgba.take() {
                        write(format!("ribbon-paper-{tab}.png"), rgba);
                    }
                }
            }
        }
    }
    crate::settings::pin_for_test(None);
}

#[test]
#[ignore]
fn ribbon_motion_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the ribbon motion captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("ribbon-motion"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let shoot = |probe: &mut ShellProbe, name: String| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let window = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let (top, height) = if name.contains("panel") {
                (660, 110)
            } else {
                (0, 128)
            };
            image::imageops::crop_imm(&window, 0, top, 1600, height)
                .to_image()
                .save(dir.join(name))
                .expect("save the capture");
        }
    };
    probe.press("Tab_Model", 60);
    for (tab, phase) in [("Terrain", "right"), ("Home", "left")] {
        probe.press(&format!("Tab_{tab}"), 1);
        for frame in 0..12 {
            shoot(&mut probe, format!("ribbon-tab-{phase}-{frame:02}.png"));
            probe.step(3);
        }
        probe.step(60);
    }
    show_panel(&host, &mut probe, "Profiler");
    probe.press("Tab_Profiler", 1);
    for frame in 0..6 {
        shoot(&mut probe, format!("ribbon-panel-{frame:02}.png"));
        probe.step(3);
    }
    probe.step(60);
    probe.press("Tab_Test", 40);
    for (running, phase) in [(true, "in"), (false, "out")] {
        host.force_playtest_running(running);
        if running {
            host.force_devtools(
                "Client",
                serde_json::json!({ "enabled": true, "panel": false, "overlays": ["unit"], "debugView": 0 }),
            );
        }
        for frame in 0..10 {
            probe.step(3);
            shoot(&mut probe, format!("ribbon-motion-{phase}-{frame:02}.png"));
        }
        probe.step(60);
        shoot(&mut probe, format!("ribbon-motion-{phase}-end.png"));
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn chrome_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Studio capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let mut project = scratch_project("capture");
    let mut parts = Vec::new();
    for _ in 0..3 {
        parts.push(
            project
                .document_mut()
                .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
                .expect("something for the viewport to draw"),
        );
    }
    project.document_mut().set_selection(parts.first().copied());
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let Some(rgba) = probe.rgba.take() else {
        eprintln!("no GPU adapter; skipping the Studio capture");
        return;
    };
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    write("studio-shell.png", rgba);

    for (tool, name) in [
        ("Tool_Move", "studio-gizmo-move.png"),
        ("Tool_Rotate", "studio-gizmo-rotate.png"),
        ("Tool_Scale", "studio-gizmo-scale.png"),
    ] {
        probe.press(tool, 20);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write(name, rgba);
        }
    }
    probe.press("Tool_Move", 20);

    {
        let hole = probe.rect("EngineViewport").unwrap_or([0.0; 4]);
        probe.hold(
            "EngineViewport",
            (hole[0] + 24.0, hole[1] + 24.0),
            (hole[0] + hole[2] * 0.62, hole[1] + hole[3] * 0.7),
            12,
        );
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-marquee.png", rgba);
        }
        probe.release("EngineViewport", 12);
    }

    {
        host.push_output("Playtest started — Scratch from Lobby");
        host.push_output_from("Loading 14 assets", "output", "Play");
        host.push_output_from("Spawned Player1 at (0, 10, 0)", "output", "Play");
        for _ in 0..3 {
            host.push_output_from("Character: no rig for R6 accessory", "warning", "Play");
        }
        host.push_output_from(
            "Server.Round:42: attempt to index nil with 'Team'",
            "error",
            "Play",
        );
        host.push_output_from("Round over", "output", "Play");
        probe.step(20);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-console-output.png", rgba);
        }
    }

    {
        let cell = probe.rect("Ribbon_save").unwrap_or([0.0; 4]);
        probe.hover(
            "Ribbon_save",
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            20,
        );
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-ribbon-hint.png", rgba);
        }
        probe.unhover("Ribbon_save", 10);

        let cell = probe.rect("Tool_Snap").unwrap_or([0.0; 4]);
        probe.hover(
            "Tool_Snap",
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            20,
        );
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-viewport-hint-mode.png", rgba);
        }
        probe.unhover("Tool_Snap", 10);
    }

    {
        let cell = probe.rect("Tool_Axes").unwrap_or([0.0; 4]);
        probe.hover(
            "Tool_Axes",
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            20,
        );
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-viewport-bar.png", rgba);
        }
        probe.unhover("Tool_Axes", 10);

        let cell = probe.rect("Camera_Focus").unwrap_or([0.0; 4]);
        probe.hover(
            "Camera_Focus",
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            20,
        );
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-viewport-bar-right.png", rgba);
        }
        probe.unhover("Camera_Focus", 10);
    }

    {
        let handle = probe.rect("ConsoleSplitter").unwrap_or([0.0; 4]);
        let at = (handle[0] + handle[2] * 0.5, handle[1] + handle[3] * 0.5);
        probe.hold("ConsoleSplitter", at, (at.0, at.1 - 40.0), 12);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-console-drag.png", rgba);
        }
        probe.release("ConsoleSplitter", 12);
    }

    {
        let hole = probe.rect("EngineViewport").unwrap_or([0.0; 4]);
        let at = (hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.45);
        probe.right_click_scene(at.0, at.1, 20);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-viewport-menu.png", rgba);
        }
        if probe.press("MenuEntry_appearance", 10) && probe.press("MenuEntry_material", 20) {
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                write("studio-material-picker.png", rgba);
            }
            probe.press("MaterialDone", 12);
        }
        probe.right_click_scene(at.0, at.1, 20);
        if probe.press("MenuEntry_appearance", 10) && probe.press("MenuEntry_colour", 20) {
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                write("studio-colour-picker.png", rgba);
            }
            probe.press("ColorDone", 12);
        }
    }

    probe.press("Ribbon_shape", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-menu.png", rgba);
    }

    probe.key("Escape", false, false, 10);

    probe.press("Tab_Model", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-ribbon-model.png", rgba);
    }

    probe.press("Tab_View", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-ribbon-view.png", rgba);
    }

    probe.press("Tab_Test", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-ribbon-test.png", rgba);
    }

    for (tab, name) in [
        ("Tab_Script", "studio-ribbon-script.png"),
        ("Tab_Plugins", "studio-ribbon-plugins.png"),
    ] {
        probe.press(tab, 20);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write(name, rgba);
        }
    }
    probe.press("Tab_Home", 20);

    if probe.press("SettingsButton", 30) {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-settings.png", rgba);
        }
        for (row, name) in [
            ("Rail_viewport", "studio-settings-viewport.png"),
            ("Rail_scripting", "studio-settings-scripting.png"),
            ("Rail_shortcuts", "studio-settings-shortcuts.png"),
            ("Rail_graphics", "studio-settings-graphics.png"),
            ("Rail_about", "studio-settings-about.png"),
            ("Rail_agents", "studio-settings-agents.png"),
        ] {
            probe.press(row, 24);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                write(name, rgba);
            }
        }
        probe.press("AgentsSwitch", 30);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-settings-agents-on.png", rgba);
        }
        probe.press("AgentsSwitch", 20);
        probe.press("SettingsClose", 12);
    }

    {
        {
            let mut project = host.project.borrow_mut();
            let id = parts[0];
            for (name, value) in [
                ("Score", Variant::Float(60.0)),
                ("Key", Variant::String("brass".into())),
                ("Lethal", Variant::Bool(true)),
                ("Tint", Variant::Color([0.9, 0.3, 0.2])),
            ] {
                project
                    .document_mut()
                    .set_attribute(id, name, value)
                    .expect("give it an attribute");
            }
        }
        probe.press("Tab_Home", 20);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-attributes.png", rgba);
        }
    }

    probe.key("Escape", false, false, 10);
    let script = {
        let mut project = host.project.borrow_mut();
        let id = project
            .document_mut()
            .insert_instance(asterune_game_core::instance::ClassId::ModuleScript, None)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(
                id,
                ScriptProperty::Source(concat(&[
                    "--!strict",
                    "",
                    "-- A room, as the mode reads it.",
                    "local Room = {}",
                    "",
                    "function Room.new(name: string, cost: number)",
                    "\treturn setmetatable({ name = name, cost = cost }, Room)",
                    "end",
                    "",
                    "return Room",
                ])),
            )
            .expect("give it a source");
        project.document_mut().rename(id, "Room").expect("name it");
        id
    };
    host.invoke("document.select", &json!({ "ids": [script] }))
        .expect("the host selects the script");
    probe.step(10);
    probe.key("Enter", false, false, 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-script.png", rgba);
    }
    for _ in 0..3 {
        probe.press_key("ArrowDown", false, true, false, None, 1);
    }
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-script-selection.png", rgba);
    }
    probe.press_key("KeyA", true, false, false, None, 2);
    probe.type_text("--!strict\nlocal Room = = {}\nreturn Room", 4);
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        probe.step(2);
    }
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-script-fault.png", rgba);
    }
    probe.press("Tab_workspace", 10);
    probe.key("KeyW", true, false, 20);

    probe.submit("SearchField", "Part", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-search.png", rgba);
    }
    probe.submit("SearchField", "", 20);

    probe.press("Tab_Test", 20);
    assert!(
        probe.press("Ribbon_problems", 20),
        "the Test tab offers Problems"
    );
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-problems.png", rgba);
    }

    probe.press("Tab_Home", 20);
    probe.press("Ribbon_object", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-insert.png", rgba);
    }
    probe.key("Escape", false, false, 10);

    host.invoke("document.select", &json!({ "ids": [parts[0]] }))
        .expect("the host selects a part");
    probe.step(10);
    if probe.press("Ribbon_rename", 24) {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            write("studio-rename.png", rgba);
        }
        probe.press("RenameCancel", 12);
    }
}

#[test]
fn settings_window_pages() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("settings"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe.press("SettingsButton", 20),
        "the command bar has a settings button: {:?}",
        probe.logs
    );
    assert!(probe.holds("SettingsRail"), "the window is up");
    assert!(
        probe.holds("Switch_general.autosave") && !probe.holds("AgentsSwitch"),
        "on the General page, whose rows are its own: {:?}",
        probe.logs
    );
    assert!(
        probe.press("Rail_viewport", 20),
        "the rail reaches Viewport"
    );
    assert!(
        probe.holds("Switch_editor.grid") && !probe.holds("Switch_general.autosave"),
        "Viewport replaced General: {:?}",
        probe.logs
    );

    assert!(
        probe.press("Switch_editor.grid", 20),
        "the grid row's switch takes a press"
    );
    assert_eq!(
        probe
            .viewport("viewport.state", json!({}))
            .ok()
            .and_then(|state| state["grid"].as_bool()),
        Some(false),
        "which reached the 3D view: {:?}",
        probe.logs
    );
    assert!(probe.press("Switch_editor.grid", 20), "and back");

    assert!(
        probe.press("Select_editor.snapMove", 20),
        "the snap row opens its list"
    );
    assert!(probe.press("Option_0.1", 20), "and takes a step from it");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Rail_camera", 20), "the rail reaches Camera");
    assert!(
        probe.holds("Slider_camera.speed"),
        "the camera has its own page: {:?}",
        probe.logs
    );
    assert!(
        probe.press("Switch_camera.invertY", 20),
        "the switch takes a press"
    );
    assert_eq!(
        probe
            .viewport("viewport.feel", json!({}))
            .ok()
            .and_then(|feel| feel["invertY"].as_bool()),
        Some(true),
        "which reached the camera: {:?}",
        probe.logs
    );
    assert!(probe.press("Switch_camera.invertY", 20), "and back");

    assert!(
        probe.press("Rail_graphics", 20),
        "the rail reaches Graphics, which holds the fine-tuning: {:?}",
        probe.logs
    );
    assert!(
        !probe.holds("UsePreset"),
        "nothing differs from the preset yet"
    );
    assert!(
        probe.press("Select_antiAliasing", 20),
        "the anti-aliasing row opens its list: {:?}",
        probe.logs
    );
    assert!(probe.press("Option_fxaa", 20), "and takes FXAA from it");
    assert_eq!(
        player_settings::resolved()["antiAliasing"],
        "fxaa",
        "which the engine now draws with: {:?}",
        probe.logs
    );
    assert!(
        probe.holds("TunedCount"),
        "the section counts the change: {:?}",
        probe.logs
    );
    assert!(
        probe.press("UsePreset", 20),
        "and offers the preset back: {:?}",
        probe.logs
    );
    assert_eq!(
        player_settings::resolved()["antiAliasing"],
        "auto",
        "which follows the preset again: {:?}",
        probe.logs
    );
    assert!(
        probe.press("Select_renderScale", 20),
        "the render scale row opens: {:?}",
        probe.logs
    );
    assert!(probe.press("Option_67", 20), "and takes 67% from it");
    assert_eq!(
        player_settings::resolved()["renderScale"],
        "67",
        "which the engine now draws at: {:?}",
        probe.logs
    );
    assert!(probe.press("Select_renderScale", 20), "and opens again");
    assert!(
        probe.press("Option_auto", 20),
        "and goes back to the preset's"
    );

    assert!(
        !probe.holds("Rail_multiplayer"),
        "servers are a project setting, not a preference"
    );

    assert!(
        probe.press("Rail_about", 20),
        "the rail reaches every group"
    );
    assert!(
        probe.holds("AboutCopy") && !probe.holds("Slider_camera.speed"),
        "About replaced Viewport: {:?}",
        probe.logs
    );
    assert!(probe.press("SettingsClose", 12), "the window closes");
    assert!(!probe.holds("SettingsRail"));

    assert!(!host.agents_status().enabled);
    assert!(
        probe.press("Tab_Plugins", 20),
        "the tab row has a Plugins tab"
    );
    assert!(
        probe.press("Ribbon_agents", 20),
        "its first group is the one about agents: {:?}",
        probe.logs
    );
    assert!(
        probe.holds("AgentsSwitch"),
        "which opens the window on the page it is about"
    );

    assert!(probe.press("AgentsSwitch", 20), "the switch takes a press");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let status = host.agents_status();
    assert!(status.enabled, "which opened the bridge");
    let port = status.port.unwrap_or_default();
    assert!(port > 0, "on a port the operating system chose: {status:?}");
    let snippet = status.snippet.clone().unwrap_or_default();
    assert!(
        snippet.contains("\"mcp\"") && !snippet.contains(&port.to_string()),
        "the snippet carries no port: {snippet}"
    );

    assert!(probe.press("AgentsSwitch", 20), "and the switch goes back");
    assert!(!host.agents_status().enabled);
    assert!(
        probe.press("SettingsClose", 12),
        "Close puts the window away"
    );
    assert!(!probe.holds("AgentsSwitch"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn ribbon_subtract_and_separate() {
    let mut project = scratch_project("boolean");
    let wall = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a wall");
    let cutter = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a cutter");
    project
        .document_mut()
        .set_reflected_property(
            cutter,
            "Geometry.Size",
            asterune_game_core::reflection::Variant::Vector3([0.56, 0.56, 2.24]),
        )
        .expect("size the cutter");
    project.document_mut().set_selection([wall, cutter]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Tab_Model", 20), "the Model tab opens");
    assert!(
        probe.press("Ribbon_subtract", 20),
        "and the Model group cuts: {:?}",
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| name.starts_with("Ribbon_"))
            .collect::<Vec<_>>()
    );
    assert!(
        probe.step_until(5.0, |_| host
            .project
            .borrow()
            .document()
            .arena()
            .get(cutter)
            .is_none()),
        "subtract did not finish: {:?}",
        probe.logs
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let cut = {
        let project = host.project.borrow();
        let document = project.document();
        let id = document.selection().next().expect("the result is selected");
        let geometry = geometry::geometry_of(document.arena(), id)
            .expect("the result is a part with a mesh")
            .clone();
        assert!(
            document.arena().get(cutter).is_none(),
            "the cutter was consumed"
        );
        assert!(document.arena().get(wall).is_none(), "and so was the wall");
        assert_eq!(geometry.operands.len(), 2, "and both are recorded");
        assert!(geometry.can_separate());
        id
    };

    assert!(
        probe.press("Ribbon_separate", 20),
        "Separate puts them back"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let project = host.project.borrow();
    let document = project.document();
    assert!(
        document.arena().get(cut).is_none(),
        "the combined part is gone"
    );
    let restored: Vec<_> = document.selection().collect();
    assert_eq!(restored.len(), 2, "and both operands are back and selected");
    let sizes: Vec<[f32; 3]> = restored
        .iter()
        .filter_map(|id| geometry::object_of(document.arena(), *id))
        .map(|part| part.size().to_array())
        .collect();
    assert!(
        sizes.contains(&[0.56, 0.56, 2.24]),
        "with their own sizes intact: {sizes:?}"
    );
}

#[test]
#[ignore]
fn icons_capture() {
    use asterune_game_core::instance::ClassId;
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the icon captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let mut project = scratch_project("icons-capture");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a part");
    for class in [
        ClassId::PointLight,
        ClassId::ParticleEmitter,
        ClassId::Sound,
    ] {
        project
            .document_mut()
            .insert_instance(class, Some(part))
            .expect("something to mark");
    }
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("a script");
    project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("a local script");
    project.document_mut().set_selection([part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let write = |probe: &mut ShellProbe, name: &str| {
        probe.step(10);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(format!("{name}.png"));
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    write(&mut probe, "icons-home");
    for tab in ["Model", "Animate", "Script", "Test", "View"] {
        assert!(probe.press(&format!("Tab_{tab}"), 20));
        write(&mut probe, &format!("icons-{}", tab.to_lowercase()));
    }
    for panel in [
        "Profiler",
        "Network",
        "Devices",
        "Assets",
        "Animation",
        "Rig",
        "TextureGraph",
        "Image",
    ] {
        show_panel(&host, &mut probe, panel);
    }
    write(&mut probe, "icons-panels");
    assert!(probe.press("Tab_Model", 20));
    assert!(probe.press("Ribbon_shape", 20));
    write(&mut probe, "icons-part-menu");
    probe.press("Tab_Home", 20);
    assert!(probe.right_click(&format!("Row_{part}"), 20));
    write(&mut probe, "icons-context-menu");
    probe.step(2);
    host.project.borrow_mut().document_mut().set_selection([]);
    probe.step(10);
    write(&mut probe, "icons-markers");
    let parent = host
        .project
        .borrow()
        .document()
        .arena()
        .get(script)
        .and_then(|node| node.parent)
        .expect("the script has a parent");
    probe.press(&format!("Twisty_{parent}"), 20);
    assert!(probe.right_click(&format!("Row_{script}"), 20));
    assert!(probe.press("MenuEntry_edit", 20));
    write(&mut probe, "icons-script-tab");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn server_profiles_page_reads_and_writes() {
    let root = scratch_game("multiplayer");
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));

    let state = host
        .invoke("settings.state", &Value::Null)
        .expect("settings");
    let multiplayer = &state["multiplayer"];
    assert_eq!(multiplayer["game"], true);
    assert_eq!(multiplayer["written"], false);
    assert!(multiplayer["problem"].is_null(), "{multiplayer:?}");
    let profiles = multiplayer["profiles"].as_array().expect("profiles");
    assert_eq!(profiles.len(), 1, "{profiles:?}");
    assert_eq!(profiles[0]["id"], "default");
    assert_eq!(profiles[0]["builtin"], true);
    let places: Vec<&str> = multiplayer["places"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        places.contains(&"lobby") && places.contains(&"vault"),
        "{places:?}"
    );

    let written = host
        .invoke(
            "project.serverProfiles",
            &json!({
                "profiles": {
                    "lobby": { "label": "Lobby", "places": ["lobby"], "maxPlayers": 32 },
                    "match": {
                        "label": "Match",
                        "places": ["vault"],
                        "maxPlayers": 8,
                        "lifecycle": "session",
                        "joinPolicy": "reserved",
                        "idleShutdownSeconds": 45,
                    },
                },
            }),
        )
        .expect("the profiles save");
    let profiles = written["multiplayer"]["profiles"]
        .as_array()
        .expect("profiles");
    assert_eq!(written["multiplayer"]["written"], true);
    let named = |id: &str| {
        profiles
            .iter()
            .find(|profile| profile["id"] == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(named("lobby")["maxPlayers"], 32);
    assert_eq!(named("match")["lifecycle"], "session");
    assert_eq!(named("match")["joinPolicy"], "reserved");
    assert_eq!(named("match")["idleShutdownSeconds"], 45);

    let settings = profiles::read(&root).expect("the server reads it back");
    assert_eq!(
        settings.get("match").map(|profile| profile.max_players),
        Some(8)
    );
    assert_eq!(
        settings
            .get("match")
            .map(|profile| profile.idle_shutdown_seconds),
        Some(Some(45))
    );

    let refusal = host
        .invoke(
            "project.serverProfiles",
            &json!({ "profiles": { "ghost": { "places": ["nowhere"] } } }),
        )
        .unwrap_err();
    assert!(refusal.message.contains("missing scene"), "{refusal}");
    assert!(profiles::read(&root).unwrap().get("match").is_some());

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
#[ignore = "writes captures: set ASTERUNE_CAPTURE=<dir>"]
fn select_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let preferences = dir.join("studio-settings.json");
    let _ = std::fs::remove_file(&preferences);
    crate::settings::pin_for_test(Some(preferences));
    let mut project = scratch_project("select-capture");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to select");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        let Some(rgba) = probe.rgba.take() else {
            eprintln!("no GPU adapter; skipping {name}");
            return;
        };
        let path = dir.join(format!("select-{name}.png"));
        image::RgbaImage::from_raw(1600, 900, rgba)
            .expect("rgba")
            .save(&path)
            .expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    assert!(probe.press("AttributeAdd", 20), "the dialog opens");
    assert!(probe.press("AttributeKind", 20), "the type dropdown opens");
    shot(&mut probe, "names");
    probe.press_key("Escape", false, false, false, None, 10);
    probe.press_key("Escape", false, false, false, None, 10);

    assert!(probe.press("SettingsButton", 20), "{:?}", probe.logs);
    for (page, row) in [
        ("graphics", "antiAliasing"),
        ("graphics", "renderScale"),
        ("graphics", "reflectionQuality"),
        ("general", "appearance.language"),
    ] {
        assert!(probe.press(&format!("Rail_{page}"), 20), "{page}");
        assert!(
            probe.press(&format!("Select_{row}"), 20),
            "{row} opens: {:?}",
            probe.logs
        );
        shot(&mut probe, row);
        if row == "antiAliasing" {
            let [x, y, w, h] = probe.rect("Option_msaa_taa").expect("a choice");
            probe.hover("Option_msaa_taa", (x + w / 2.0, y + h / 2.0), 20);
            shot(&mut probe, "hovered");
        }
        probe.press_key("Escape", false, false, false, None, 10);
    }
}

#[test]
fn select_list_shows_all_words() {
    super::tasks::run_feature_spec(
        include_str!("select_list_feature.astra"),
        "select_list_feature",
    );
}

#[test]
fn select_list_grows_inward_from_button() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("select-placement"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.press("SettingsButton", 20), "{:?}", probe.logs);
    assert!(probe.press("Rail_graphics", 20), "{:?}", probe.logs);
    for row in ["antiAliasing", "reflectionQuality"] {
        let button = format!("Select_{row}");
        assert!(probe.press(&button, 20), "{row}: {:?}", probe.logs);
        let [bx, by, bw, bh] = probe.rect(&button).expect("the button");
        let [x, y, w, h] = probe.rect("SelectPanel").expect("the list");
        assert!(
            w > bw,
            "{row}: its descriptions widen the list: {w} from {bw}"
        );
        assert!(
            (x + w - (bx + bw)).abs() < 0.5,
            "{row}: the right edges line up: {} and {}",
            x + w,
            bx + bw
        );
        assert!(
            y + h <= by || y >= by + bh,
            "{row}: the button stays in sight"
        );
        assert!(y >= 0.0 && y + h <= 900.0, "{row}: inside the window");
        probe.press_key("Escape", false, false, false, None, 10);
        assert!(!probe.holds("SelectPanel"), "{row}: Escape closes the list");
        assert!(probe.holds(&button), "{row}: and leaves Settings open");
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn component_menu_commands_check_focused_row_again() {
    super::tasks::run_feature_spec(include_str!("menus_feature.astra"), "menus_feature");
}

#[test]
fn open_rows_list_each_opener_once() {
    super::tasks::run_feature_spec(include_str!("open_feature.astra"), "open_feature");
}

#[test]
fn activity_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(include_str!("activity_feature.astra"), "activity_feature");
}

#[test]
fn chrome_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(include_str!("chrome_feature.astra"), "chrome_feature");
}

#[test]
fn native_menu_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(
        include_str!("native_menu_feature.astra"),
        "native_menu_feature",
    );
}

fn title_bar(tag: &str, experiments: serde_json::Value) -> ShellProbe {
    crate::settings::set(crate::settings::EXPERIMENTS, &experiments).unwrap();
    let host = StudioHost::new(scratch_project(tag));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    shell::probe(&config(), bridge, (1600, 900), 60, false).expect("mount the Studio interface")
}

#[test]
fn title_bar_omits_collaborate_when_off() {
    let _process = asterune_engine::GpuLease::acquire();
    let probe = title_bar("title-bar-collaborate-off", json!({}));
    assert!(probe.holds("InboxChipHolder"));
    assert!(!probe.holds("CollaboratePeopleButton"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn title_bar_shows_collaborate_before_inbox_when_on() {
    let _process = asterune_engine::GpuLease::acquire();
    let probe = title_bar(
        "title-bar-collaborate-on",
        json!({ crate::collaborate::EXPERIMENT: "on" }),
    );
    let people = probe
        .rect("CollaboratePeopleButton")
        .expect("Collaborate shows");
    let inbox = probe.rect("InboxChipHolder").expect("the inbox shows");
    assert!(
        people[0] + people[2] <= inbox[0],
        "{people:?} before {inbox:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn title_bar_seams_stay_beside_search() {
    let _process = asterune_engine::GpuLease::acquire();
    let mut probe = title_bar("title-bar-seams", json!({}));
    probe.resize(1400, 900, 30);
    probe.resize(1200, 900, 30);
    assert_eq!(probe.rect("ProjectSearch").expect("search")[2], 28.0);
    probe.resize(1600, 900, 30);
    let tools = probe.rect("ProjectTools").expect("the right cluster");
    let run = probe.rect("RunState").expect("Run");
    let problems = probe.rect("ProblemsChip").expect("Problems");
    let search = probe.rect("ProjectSearch").expect("search");
    let account = probe.rect("Account").expect("account");
    assert_eq!(run[0], tools[0], "nothing sits left of Run");
    assert!(run[0] < problems[0] && problems[0] < search[0] && search[0] < account[0]);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
