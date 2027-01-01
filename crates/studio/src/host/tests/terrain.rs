use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::terrain::shapes::Shape;
use asterune_game_core::instance::terrain::{Palette, PaletteEntry, TerrainField, TerrainMaterial};
use asterune_game_core::terrain::{edit, query};
use glam::{Vec2, Vec3};
use serde_json::json;

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::{settings, test_support};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Arena")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

const W: u32 = 1600;
const H: u32 = 900;

fn mount(project: StudioProject, capture: bool) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe =
        shell::probe(&config(), bridge, (W, H), 12, capture).expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    (host, probe)
}

fn no_errors(probe: &ShellProbe) {
    let errors: Vec<&String> = probe
        .logs
        .iter()
        .filter(|line| {
            let lowered = line.to_lowercase();
            lowered.contains("error") || lowered.contains("attempt to") || lowered.contains("stack")
        })
        .collect();
    assert!(errors.is_empty(), "the Terrain panel logged: {errors:#?}");
}

fn open_terrain(probe: &mut ShellProbe) {
    open_ribbon(probe);
    if !probe.holds("TerrainPanel") {
        assert!(
            probe.press("Ribbon_terrain-panel", 20),
            "the Terrain tab has a Panel button"
        );
    }
    no_errors(probe);
    assert!(
        probe.holds("TerrainPanel"),
        "the Terrain panel mounted: {:#?}",
        probe.logs
    );
}

fn open_ribbon(probe: &mut ShellProbe) {
    assert!(
        probe.press("Tab_Terrain", 12),
        "the ribbon has a Terrain tab"
    );
    no_errors(probe);
    assert!(
        probe.holds("Ribbon_terrain-add"),
        "the Terrain tab shows its brushes: {:#?}",
        probe.logs
    );
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn ground_above(host: &StudioHost, floor: f32) -> usize {
    let project = host.project.borrow();
    let Some(terrain) = project.document().terrain() else {
        return 0;
    };
    asterune_game_core::terrain::edit::copy(
        &terrain.field,
        Vec3::new(-70.0, floor, -70.0),
        Vec3::new(70.0, 70.0, 70.0),
    )
    .distance
    .iter()
    .filter(|distance| **distance < 0.0)
    .count()
}

fn ground(host: &StudioHost) -> usize {
    ground_above(host, -40.0)
}

fn pebble(field: &mut TerrainField, center: Vec3) {
    let ball = Shape::Ball {
        center,
        radius: 3.0,
    };
    edit::fill(field, &ball, Some(TerrainMaterial::ROCK));
}

fn height_at(host: &StudioHost, x: f32, z: f32) -> Option<f32> {
    let project = host.project.borrow();
    let field = &project.document().terrain()?.field;
    query::surface_height(field, x, z, 100.0, -100.0)
}

fn materials(host: &StudioHost) -> std::collections::BTreeSet<&'static str> {
    let project = host.project.borrow();
    let field = &project.document().terrain().expect("terrain").field;
    query::overview(field, Vec2::splat(-30.0), 0.5, 120, 120)
        .into_iter()
        .flatten()
        .map(|(_, material)| material.name())
        .collect()
}

fn frame(host: &StudioHost) {
    asterune_engine::HostBridge::poll(host);
}

fn await_terrain_job(host: &StudioHost) -> Value {
    await_task(host, &json!({}))
}

fn await_task(host: &StudioHost, which: &Value) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        frame(host);
        let state = host.invoke("terrain.job", which).unwrap();
        if state["state"] != "running" {
            return state;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "terrain job did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn terrain_and_foliage_commands_and_state_without_studio() {
    super::tasks::run_feature_spec(
        include_str!("terrain_foliage_feature.astra"),
        "terrain_foliage_feature",
    );
}

#[test]
fn background_terrain_generation_commits_once_and_undoes() {
    let host = StudioHost::new(scratch_project("terrain-background"));
    let request =
        json!({ "min": [-64, -32, -64], "max": [64, 64, 64], "seed": 7, "background": true });
    let response = host.invoke("terrain.generate", &request).unwrap();
    assert_eq!(response["status"], "queued");
    assert_eq!(response["pending"], true);
    assert_eq!(
        ground(&host),
        0,
        "the worker never mutates the document directly"
    );
    assert!(host.invoke("terrain.state", &json!({})).is_ok());
    let second = host.invoke("terrain.generate", &request).unwrap();
    assert_ne!(second["task"], response["task"]);
    frame(&host);
    let list = host.invoke("tasks.list", &json!({})).unwrap();
    assert_eq!(list["live"][1]["state"], "queued");
    assert_eq!(list["live"][1]["waitingFor"], list["live"][0]["title"]);
    assert_eq!(
        host.invoke("tasks.cancel", &json!({ "id": second["task"] }))
            .unwrap(),
        "requested"
    );
    let finished = await_task(&host, &json!({ "task": response["task"] }));
    assert_eq!(finished["state"], "complete", "{finished}");
    assert_eq!(
        host.invoke("terrain.job", &json!({ "task": second["task"] }))
            .unwrap()["state"],
        "cancelled"
    );
    let generated = ground(&host);
    assert!(generated > 0);
    {
        let mut project = host.project.borrow_mut();
        assert_eq!(project.document().undo_label(), Some("Generate terrain"));
        project.document_mut().undo().unwrap();
    }
    assert_eq!(ground(&host), 0);
    host.project.borrow_mut().document_mut().redo().unwrap();
    assert_eq!(ground(&host), generated);
}

#[test]
fn background_terrain_result_never_overwrites_newer_edit() {
    let host = StudioHost::new(scratch_project("terrain-background-stale"));
    host.invoke(
        "terrain.generate",
        &json!({
            "min": [-64, -32, -64], "max": [64, 64, 64], "background": true,
        }),
    )
    .unwrap();
    frame(&host);
    host.project
        .borrow_mut()
        .document_mut()
        .terrain_edit("Newer stroke", |field| {
            pebble(field, Vec3::ZERO);
            Ok(())
        })
        .unwrap();
    let stroke = ground(&host);
    let result = await_terrain_job(&host);
    assert_eq!(result["state"], "failed");
    assert!(result["error"].as_str().unwrap().contains("changed"));
    assert_eq!(ground(&host), stroke);
    assert_eq!(
        host.project.borrow().document().undo_label(),
        Some("Newer stroke")
    );
}

#[test]
fn background_terrain_merges_with_disjoint_edit() {
    let host = StudioHost::new(scratch_project("terrain-background-rebase"));
    host.invoke(
        "terrain.generate",
        &json!({
            "min": [-64, -32, -64], "max": [64, 64, 64], "background": true,
        }),
    )
    .unwrap();
    frame(&host);
    host.project
        .borrow_mut()
        .document_mut()
        .terrain_edit("Stroke far away", |field| {
            pebble(field, Vec3::new(400.0, 0.0, 400.0));
            Ok(())
        })
        .unwrap();
    assert_eq!(await_terrain_job(&host)["state"], "complete");
    assert_eq!(height_at(&host, 400.0, 400.0).map(f32::round), Some(3.0));
    assert!(ground(&host) > 0);
    assert_eq!(
        host.project.borrow().document().undo_label(),
        Some("Generate terrain")
    );
}

#[test]
fn background_terrain_map_keeps_document_stamp() {
    let host = StudioHost::new(scratch_project("terrain-background-map"));
    host.invoke(
        "terrain.generate",
        &json!({ "min": [-32, -16, -32], "max": [32, 32, 32] }),
    )
    .unwrap();
    let stamp = host.invoke("terrain.state", &json!({})).unwrap()["ground"]["stamp"].clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        frame(&host);
        let map = host
            .invoke("terrain.map", &json!({ "size": 64, "background": true }))
            .unwrap();
        if map["unchanged"] != true {
            assert_eq!(map["stamp"], stamp);
            assert!(map["image"].is_string());
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let small = host.invoke("terrain.map", &json!({ "size": 8 })).unwrap();
    assert_eq!(small["cols"], 8);
}

#[test]
#[ignore]
fn terrain_editor_performance() {
    use std::time::Instant;
    let _lease = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-performance"), true);
    assert!(probe.rgba.is_some(), "benchmark needs a GPU");
    open_terrain(&mut probe);
    let box_ = json!({ "min": [-512, -64, -512], "max": [512, 192, 512] });
    probe
        .viewport("viewport.terrainFrame", box_.clone())
        .unwrap();
    let mut request = box_;
    request["background"] = json!(true);
    let started = Instant::now();
    host.invoke("terrain.generate", &request).unwrap();
    eprintln!(
        "terrain generate dispatch: {:.3} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    let report = |label: &str, samples: &mut Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "{label}: p50 {:.3} ms; p95 {:.3} ms; max {:.3} ms",
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100],
            samples.last().unwrap()
        );
    };
    let mut frames = Vec::new();
    for _ in 0..240 {
        let started = Instant::now();
        probe.step(1);
        probe.submit_frame().unwrap();
        frames.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    report("terrain generation frames", &mut frames);
    assert_eq!(await_terrain_job(&host)["state"], "complete");
    assert!(ground(&host) > 0);
    assert!(probe.press("Ribbon_terrain-add", 10));
    let at = centre(probe.rect("EngineViewport").unwrap());
    probe.mouse_down(at, 1);
    frames.clear();
    for frame in 0..120 {
        let started = Instant::now();
        probe.mouse_move((at.0 + (frame as f32 * 0.05).sin() * 120.0, at.1), 1);
        probe.submit_frame().unwrap();
        frames.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    probe.mouse_up(10);
    report("terrain sculpt frames", &mut frames);
    no_errors(&probe);
}

fn terrain_settings(host: &StudioHost) -> Value {
    fn find(value: &Value) -> Option<Value> {
        match value {
            Value::Object(map) => map
                .get("terrain.settings")
                .cloned()
                .or_else(|| map.values().find_map(find)),
            Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    let state = host
        .invoke("settings.state", &Value::Null)
        .expect("settings");
    find(&state).unwrap_or(Value::Null)
}

#[test]
fn terrain_panel_shows_terrain_and_brush() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(scratch_project("terrain-panel"), false);
    open_terrain(&mut probe);
    assert!(probe.holds("TerrainMapEmpty"), "an empty place says so");
    assert!(probe.holds("TerrainStart"), "and points at the ribbon");
    assert!(!probe.holds("BrushCard"), "no brush is up yet");
    assert!(
        !probe.holds("BrushSizeSlider"),
        "the panel changes nothing itself"
    );
    assert!(probe.press("Ribbon_terrain-flatten", 8));
    no_errors(&probe);
    assert!(probe.holds("BrushCard"), "the brush as it stands");
    assert!(probe.holds("LivePill"));
    assert!(probe.press("Ribbon_terrain-select", 8));
    assert!(probe.holds("RegionEmpty"), "Select asks for a box");
    no_errors(&probe);
}

#[test]
fn terrain_panel_displays_active_water_tool() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(scratch_project("terrain-panel-water"), false);
    open_terrain(&mut probe);
    assert!(probe.press("Ribbon_terrain-flatten", 8));
    for tool in ["river", "lake"] {
        assert!(probe.press(&format!("Ribbon_terrain-{tool}"), 8));
        assert!(probe.holds("WaterTool"), "{tool}");
        assert!(!probe.holds("BrushCard"), "{tool}");
    }
    assert!(probe.press("Ribbon_terrain-flatten", 8));
    assert!(probe.holds("BrushCard") && !probe.holds("WaterTool"));
    no_errors(&probe);
}

#[test]
fn initial_terrain_stroke_undo_restores_empty_scene() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-stroke"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the terrain stroke");
        return;
    }
    open_ribbon(&mut probe);
    assert!(probe.press("Ribbon_terrain-add", 6));
    assert!(host.terrain.armed.get(), "the brush is up");
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = centre(hole);
    assert_eq!(ground(&host), 0);
    probe.mouse_move(at, 2);
    probe.mouse_down(at, 4);
    probe.mouse_move((at.0 + 30.0, at.1), 4);
    probe.mouse_move((at.0 + 60.0, at.1 + 10.0), 4);
    probe.mouse_up(6);
    no_errors(&probe);
    let raised = ground(&host);
    assert!(raised > 0, "the stroke raised no ground");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    assert_eq!(ground(&host), 0, "the whole stroke is one history step");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "redo" } }),
    )
    .expect("the document redoes");
    assert_eq!(ground(&host), raised);
}

fn hill(host: &StudioHost, probe: &mut ShellProbe) -> (f32, f32) {
    host.mcp_call(
        "terrain",
        &json!({ "action": "region", "region": "fill", "min": [-24, -4, -24], "max": [24, 0, 24], "material": "Grass" }),
    )
    .expect("the ground");
    host.mcp_call(
        "terrain",
        &json!({ "action": "region", "region": "fill", "min": [-3, 0, -3], "max": [3, 4, 3], "material": "Rock" }),
    )
    .expect("the hill");
    probe
        .viewport(
            "viewport.terrainFrame",
            json!({ "min": [-12, -4, -12], "max": [12, 4, 12] }),
        )
        .expect("frame the hill");
    probe.step(20);
    shown_at(probe, Vec3::new(0.0, 4.0, 0.0))
}

fn shown_at(probe: &mut ShellProbe, point: Vec3) -> (f32, f32) {
    let view = probe.rect("EngineViewport").expect("the 3D view");
    let shown = probe
        .viewport("viewport.project", json!({ "points": [point.to_array()] }))
        .expect("project");
    let axis = |index: usize| shown[0][index].as_f64().expect("in view") as f32;
    (view[0] + axis(0), view[1] + axis(1))
}

#[test]
fn swatch_displays_distant_material_and_tint() {
    let mut palette = Palette::default();
    let dark = crate::host::terrain::swatch(&palette, TerrainMaterial::ASPHALT);
    assert!(dark.iter().all(|part| *part < 0.3), "{dark:?}");
    let usual = TerrainMaterial::ASPHALT.default_color();
    palette.entries.insert(
        TerrainMaterial::ASPHALT.index(),
        PaletteEntry {
            color: Some([usual[0], usual[1] * 0.5, 0.0]),
            ..Default::default()
        },
    );
    let tinted = crate::host::terrain::swatch(&palette, TerrainMaterial::ASPHALT);
    let wanted = [dark[0], dark[1] * 0.5, 0.0];
    for (part, wanted) in tinted.into_iter().zip(wanted) {
        assert!((part - wanted).abs() < 1e-3, "{tinted:?}");
    }
}

#[test]
fn flatten_preserves_material() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-flatten"), true);
    if probe.rgba.is_none() {
        return;
    }
    open_ribbon(&mut probe);
    let at = hill(&host, &mut probe);
    assert!(height_at(&host, 0.0, 0.0) > Some(3.8), "the hill stands");
    let before = ground_above(&host, 0.6);
    assert!(probe.press("Ribbon_terrain-flatten", 6));
    probe.press("Ribbon_terrain-material", 20);
    assert!(
        !probe.holds("TerrainPicker"),
        "Flatten keeps the ground's material"
    );
    for _ in 0..8 {
        probe.key("BracketRight", false, false, 1);
    }
    let ground = (at.0 - 260.0, at.1 + 120.0);
    probe.mouse_move(ground, 2);
    probe.mouse_down(ground, 4);
    for step in 0..=12 {
        let f = step as f32 / 12.0;
        probe.mouse_move(
            (
                ground.0 + (at.0 - ground.0) * f,
                ground.1 + (at.1 - ground.1) * f,
            ),
            3,
        );
    }
    probe.mouse_move(at, 90);
    probe.mouse_up(6);
    no_errors(&probe);
    let left = ground_above(&host, 0.6);
    assert!(
        (left as f32) < before as f32 * 0.6,
        "the hill came down toward the ground: {before} samples of it before, {left} after"
    );
    let painted = materials(&host);
    assert!(
        painted.iter().all(|name| ["Grass", "Rock"].contains(name)),
        "only the grass and the rock: {painted:?}"
    );
}

#[test]
fn replace_affects_only_target_material() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-replace"), true);
    if probe.rgba.is_none() {
        return;
    }
    open_ribbon(&mut probe);
    let at = hill(&host, &mut probe);
    assert!(probe.press("Ribbon_terrain-replace", 6));
    assert!(
        probe.holds("Ribbon_terrain-from"),
        "Replace shows the material it replaces"
    );
    assert!(probe.press("Ribbon_terrain-from", 20));
    assert!(probe.press("TerrainPick_Rock", 6));
    assert!(probe.press("Ribbon_terrain-material", 20));
    assert!(probe.press("TerrainPick_Sand", 6));
    for _ in 0..10 {
        probe.key("BracketRight", false, false, 1);
    }
    probe.mouse_move(at, 2);
    probe.mouse_down(at, 4);
    probe.mouse_move((at.0 + 20.0, at.1 + 10.0), 20);
    probe.mouse_up(6);
    no_errors(&probe);
    let after = materials(&host);
    assert!(after.contains("Sand"), "the rock turned to sand: {after:?}");
    assert!(
        after.contains("Grass"),
        "the grass is left alone: {after:?}"
    );
}

#[test]
fn brush_activation_requires_terrain_tab() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-ribbon"), false);
    open_ribbon(&mut probe);
    assert!(!probe.holds("TerrainPanel"), "the panel stays shut");
    assert!(
        !host.terrain.armed.get(),
        "nothing is up before a brush is chosen"
    );
    assert!(probe.press("Ribbon_terrain-subtract", 8));
    no_errors(&probe);
    assert!(host.terrain.armed.get(), "a ribbon brush takes the pointer");
    assert!(probe.press("Tab_Home", 8), "the Home tab");
    assert!(
        !host.terrain.armed.get(),
        "another ribbon tab puts the brush down"
    );
    assert!(probe.press("Tab_Terrain", 8));
    assert!(
        !host.terrain.armed.get(),
        "and coming back does not pick it up by itself"
    );
    assert!(probe.press("Ribbon_terrain-subtract", 8));
    assert!(host.terrain.armed.get());
    assert!(
        probe.press("Tool_Select", 8),
        "the viewport palette has Select"
    );
    assert!(
        !host.terrain.armed.get(),
        "a viewport tool puts the brush down"
    );
    assert!(probe.press("Ribbon_terrain-select", 8));
    assert!(
        host.terrain.armed.get(),
        "Select takes the pointer for a region"
    );
    probe.key("Escape", false, false, 6);
    assert!(!host.terrain.armed.get(), "Esc puts it down");
    no_errors(&probe);
}

fn a_part(host: &StudioHost) -> u64 {
    let level = |parent: Option<u64>| {
        host.invoke(
            "document.children",
            &match parent {
                Some(id) => json!({ "parent": id }),
                None => Value::Null,
            },
        )
        .expect("a level of the tree")
        .as_array()
        .cloned()
        .unwrap_or_default()
    };
    let world_root = level(None)
        .into_iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .expect("the world");
    level(Some(world_root))
        .into_iter()
        .find(|node| node["class"] == "Object")
        .and_then(|node| node["id"].as_u64())
        .expect("a part in the world")
}

#[test]
fn brush_selection_clears_object_selection() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-selection"), false);
    host.mcp_call(
        "edit_scene",
        &json!({ "label": "A part", "operations": [{ "op": "create", "class": "Object", "recipe": "Block", "key": "part" }] }),
    )
    .expect("a part");
    let part = a_part(&host);
    host.invoke("document.select", &json!({ "ids": [part] }))
        .expect("select the part");
    probe.step(6);
    assert!(probe.press("Tool_Move", 6), "the Move tool");
    open_ribbon(&mut probe);
    assert!(probe.press("Ribbon_terrain-add", 8));
    no_errors(&probe);
    let selection = host
        .invoke("document.selection", &Value::Null)
        .expect("the selection");
    assert_eq!(
        selection["ids"].as_array().map(Vec::len),
        Some(0),
        "the part is let go: {selection}"
    );
    assert!(!probe.gizmo_shown(), "no gizmo beside the brush");
}

#[test]
fn opening_panel_does_not_take_pointer() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-pane-idle"), false);
    open_terrain(&mut probe);
    assert!(
        !host.terrain.armed.get(),
        "the panel only shows the terrain"
    );
    let at = centre(probe.rect("EngineViewport").expect("the 3D view"));
    probe.mouse_down(at, 4);
    probe.mouse_up(4);
    assert_eq!(
        ground(&host),
        0,
        "a click with no brush leaves the ground alone"
    );
    no_errors(&probe);
}

#[test]
fn active_viewport_tool_prevents_ground_selection() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-pick"), true);
    if probe.rgba.is_none() {
        return;
    }
    let at = hill(&host, &mut probe);
    probe.step(10);
    probe.click_scene(at.0, at.1, 6);
    let selection: Vec<_> = host.project.borrow().document().selection().collect();
    assert!(
        selection.is_empty(),
        "the Terrain was selected: {selection:?}"
    );
    no_errors(&probe);
}

#[test]
fn ribbon_controls_set_brush() {
    let _process = asterune_engine::GpuLease::acquire();
    let settings = asterune_testkit::scratch_path("studio-terrain-settings").with_extension("json");
    let _ = std::fs::remove_file(&settings);
    settings::pin_for_test(Some(settings.clone()));
    let (host, mut probe) = mount(scratch_project("terrain-ribbon-brush"), false);
    open_ribbon(&mut probe);
    assert!(
        !probe.holds("Ribbon_terrain-size"),
        "a brush's settings wait for a brush"
    );
    assert!(probe.press("Ribbon_terrain-add", 6));
    let slider = probe.rect("Ribbon_terrain-size").expect("a size slider");
    let row = slider[1] + slider[3] / 2.0;
    assert!(probe.drag(
        "Ribbon_terrain-size",
        (slider[0] + 8.0, row),
        (slider[0] + slider[2] + 40.0, row),
        6,
    ));
    no_errors(&probe);
    assert_eq!(
        terrain_settings(&host)["brush"]["size"],
        72,
        "dragging past the end sizes the brush to its most"
    );
    assert!(probe.press("Ribbon_terrain-shape_Cube", 6));
    assert_eq!(terrain_settings(&host)["brush"]["shape"], "Cube");
    assert!(probe.press("Ribbon_terrain-flatten", 6));
    assert!(
        probe.holds("Ribbon_terrain-plane"),
        "Flatten shows the plane it levels to"
    );
    assert!(probe.holds("Ribbon_terrain-lock"), "and can keep it");
    assert!(probe.press("Ribbon_terrain-plane_Grow", 6));
    assert_eq!(terrain_settings(&host)["brush"]["flattenMode"], "Grow");
    assert!(probe.press("Ribbon_terrain-paint", 6));
    assert!(probe.press("Ribbon_terrain-material", 20));
    assert!(
        probe.holds("TerrainPicker"),
        "the material button opens the palette"
    );
    assert!(probe.press("TerrainPick_Sand", 6));
    assert!(!probe.holds("TerrainPicker"), "picking closes it");
    assert_eq!(terrain_settings(&host)["brush"]["material"], "Sand");
    no_errors(&probe);
    settings::pin_for_test(None);
    let _ = std::fs::remove_file(&settings);
}

#[test]
fn palette_distinguishes_stamps_from_components() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-palette-stamp"), false);
    host.mcp_call(
        "edit_scene",
        &json!({ "label": "A point", "operations": [{ "op": "create", "class": "Object", "recipe": "Empty", "key": "point" }] }),
    )
    .expect("a point");
    let point = a_part(&host);
    host.invoke("document.select", &json!({ "ids": [point] }))
        .expect("select it");
    probe.step(10);
    assert!(probe.press("ProjectSearch", 20));
    assert!(probe.set_text("PaletteBox", "+terrain stamp", 20));
    let rows: Vec<String> = (1..=2)
        .map(|row| probe.text_under(&format!("PaletteItem_{row}")).join(" "))
        .collect();
    let (component, object) = rows
        .iter()
        .partition::<Vec<&String>, _>(|row| row.contains("TerrainStamp"));
    assert!(component.len() == 1 && object.len() == 1, "{rows:?}");
    assert!(component[0].contains("Component"), "{rows:?}");
    assert!(!object[0].contains("Component"), "{rows:?}");
    no_errors(&probe);
}

#[test]
fn tool_activation_preserves_ribbon_layout() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(scratch_project("terrain-ribbon-holds"), false);
    open_ribbon(&mut probe);
    let groups = |probe: &ShellProbe| -> Vec<(String, [f32; 4])> {
        let names = probe.names_with_prefix("RibbonGroup_terrain-");
        let rect = |name: &String| probe.rect(name).expect("a tray");
        names
            .iter()
            .map(|name| (name.clone(), rect(name)))
            .collect()
    };
    for width in [1280, 1366, 1600, 1920] {
        probe.resize(width, 768, 20);
        let rest = groups(&probe);
        assert_eq!(rest.len(), 5, "{rest:?}");
        for tool in ["add", "flatten", "foliagepaint", "river", "select"] {
            assert!(probe.press(&format!("Ribbon_terrain-{tool}"), 20), "{tool}");
            let held = groups(&probe);
            for tray in &rest {
                assert!(held.contains(tray), "{tool} at {width}: {tray:?} moved");
            }
            assert!(held.len() > rest.len(), "{tool} has settings");
            let end = held.iter().map(|(_, rect)| rect[0] + rect[2]);
            let end = end.fold(0.0, f32::max);
            assert!(
                width < 1366 || end <= width as f32,
                "{tool} at {width}: {end}"
            );
            probe.key("Escape", false, false, 20);
        }
    }
    no_errors(&probe);
}

#[test]
fn landscape_box_shows_beside_popover() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(scratch_project("terrain-box-in-sight"), false);
    probe.resize(1366, 768, 30);
    open_ribbon(&mut probe);
    for (button, popover, prefix) in [
        ("Ribbon_terrain-generate", "GenerateLandscape", "Generate"),
        ("Ribbon_terrain-import", "ImportLandscape", "Import"),
    ] {
        assert!(probe.press(button, 12), "{button}");
        assert!(probe.press(&format!("{prefix}Size_512"), 6));
        assert!(probe.press(&format!("{prefix}Centre_origin"), 120));
        let cover = probe.rect(popover).expect("the popover");
        let view = probe.rect("EngineViewport").expect("the 3D view");
        assert!(cover[0] + cover[2] > view[0], "it is over the view");
        for corner in [
            (-256.0, -256.0),
            (-256.0, 256.0),
            (256.0, -256.0),
            (256.0, 256.0),
        ] {
            let (x, y) = shown_at(&mut probe, Vec3::new(corner.0, 0.0, corner.1));
            assert!(x >= cover[0] + cover[2], "{popover} covers {corner:?}: {x}");
            assert!(x <= view[0] + view[2], "{corner:?} is out of view: {x}");
            assert!(y >= view[1] && y <= view[1] + view[3], "{corner:?}: {y}");
        }
        probe.key("Escape", false, false, 30);
    }
    no_errors(&probe);
}

#[test]
fn ribbon_generation_accepts_custom_size() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-generate"), false);
    open_ribbon(&mut probe);
    assert!(probe.press("Ribbon_terrain-generate", 12));
    no_errors(&probe);
    assert!(
        probe.holds("GenerateLandscape"),
        "Generate opens its popover"
    );
    assert!(probe.press("GenerateSize_256", 6));
    assert!(probe.press("GenerateCentre_origin", 6));
    assert!(
        probe.submit("GenerateLength", "96", 6),
        "the length is typed"
    );
    assert!(probe.submit("GenerateHeight", "128", 6));
    let seed = |probe: &ShellProbe| -> i64 {
        probe
            .content("GenerateSeed")
            .and_then(|text| text.parse().ok())
            .expect("a seed")
    };
    let first = seed(&probe);
    let [x, y, w, h] = probe.rect("GenerateSeedScrub").expect("the seed scrubs");
    let from = (x + w * 0.5, y + h * 0.5);
    assert!(probe.drag("GenerateSeedScrub", from, (from.0 + 50.0, from.1), 8));
    assert_eq!(
        seed(&probe),
        first + 10,
        "a drag sideways scrubs it, a step each five pixels"
    );
    assert!(probe.submit("GenerateSeed", "+=5", 6));
    assert_eq!(seed(&probe), first + 15, "and a change typed adds to it");
    no_errors(&probe);
    assert!(
        probe.holds("GenerateLandscape"),
        "the popover stays while it is set"
    );
    assert!(probe.press("GenerateTerrain", 20));
    no_errors(&probe);
    assert!(!probe.holds("GenerateLandscape"), "generating closes it");
    let extents = || {
        let project = host.project.borrow();
        project
            .document()
            .terrain()
            .and_then(|terrain| terrain.field.bounds())
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while extents().is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the ground is generated"
        );
        probe.step(1);
    }
    let (min, max) = extents().expect("ground");
    let size = max - min;
    assert!((256.0..=272.0).contains(&size.x), "{size}");
    assert!((96.0..=112.0).contains(&size.z), "{size}");
    let middle = (min + max) * 0.5;
    assert!(middle.x.abs() < 8.5 && middle.z.abs() < 8.5, "{middle}");
}

#[test]
fn pane_reopens_after_tab_replacement() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(scratch_project("terrain-reopen"), false);
    open_terrain(&mut probe);
    assert!(
        probe.press("Tab_Tools", 12),
        "the Tools tab, in the pane's stack"
    );
    probe.step(10);
    no_errors(&probe);
    assert!(probe.press("Ribbon_terrain-panel", 12));
    no_errors(&probe);
    assert!(probe.holds("TerrainPanel"), "the pane is back");
    probe.step(30);
    no_errors(&probe);
}

#[test]
fn map_shows_generated_terrain() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-map"), false);
    open_terrain(&mut probe);
    assert!(
        probe.holds("TerrainMapEmpty"),
        "an empty place has no map yet"
    );
    host.mcp_call(
        "terrain",
        &json!({ "action": "generate", "min": [-64, -32, -64], "max": [64, 64, 64], "seed": 7 }),
    )
    .expect("generate");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !probe.holds("TerrainMap") && std::time::Instant::now() < deadline {
        probe.step(1);
    }
    no_errors(&probe);
    assert!(
        probe.holds("TerrainMap"),
        "the map draws the landscape; job: {:?}, logs: {:?}",
        host.invoke("terrain.job", &Value::Null),
        probe.logs,
    );
    assert!(probe.holds("TerrainMapPicture"));
    assert!(probe.holds("MapScale"), "its scale sits over the picture");
    assert!(probe.holds("CoverBar"), "the ground cover is summed up");
    let map = host
        .invoke("terrain.map", &json!({ "size": 64 }))
        .expect("the map");
    assert_eq!(map["status"], "picture");
    assert!(map["cols"].as_u64().unwrap_or(0) > 0);
    let surface = map["surface"].as_array().expect("the ground cover");
    let total: f64 = surface
        .iter()
        .filter_map(|share| share["share"].as_f64())
        .sum();
    assert!((total - 1.0).abs() < 1e-3, "the shares add up: {total}");
    let again = host
        .invoke("terrain.map", &json!({ "size": 64, "since": map["stamp"] }))
        .expect("the map again");
    assert_eq!(again["status"], "unchanged");
    assert_eq!(
        again["unchanged"], true,
        "an unchanged terrain is not drawn again"
    );
}

#[test]
#[ignore]
fn terrain_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Terrain captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount(scratch_project("terrain-capture"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Terrain captures");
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
    open_terrain(&mut probe);
    shot(&mut probe, "terrain-empty.png");
    assert!(probe.press("Ribbon_terrain-generate", 90));
    shot(&mut probe, "terrain-create.png");
    assert!(probe.press("GenerateTerrain", 30));
    no_errors(&probe);
    probe.step(30);
    shot(&mut probe, "terrain-generated.png");
    assert!(probe.press("Ribbon_terrain-add", 12));
    probe
        .viewport(
            "viewport.terrainFrame",
            serde_json::json!({ "min": [-90, -40, -90], "max": [90, 120, 90] }),
        )
        .expect("frame a close-up");
    probe.step(90);
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = centre(hole);
    for _ in 0..8 {
        probe.key("BracketRight", false, false, 1);
    }
    probe.mouse_move((at.0 + 40.0, at.1 + 60.0), 6);
    shot(&mut probe, "terrain-brush.png");
    assert!(probe.press("Ribbon_terrain-flatten", 6));
    probe.mouse_move((at.0 + 42.0, at.1 + 62.0), 6);
    shot(&mut probe, "terrain-flatten.png");
    assert!(probe.press("Ribbon_terrain-replace", 6));
    probe.mouse_move((at.0 + 40.0, at.1 + 60.0), 6);
    shot(&mut probe, "terrain-replace.png");
    assert!(probe.press("Ribbon_terrain-paint", 6));
    assert!(probe.press("Ribbon_terrain-material", 20));
    no_errors(&probe);
    shot(&mut probe, "terrain-materials.png");
    assert!(probe.press("TerrainPick_Snow", 6));
    probe.mouse_move((at.0 + 40.0, at.1 + 60.0), 6);
    shot(&mut probe, "terrain-paint.png");
    assert!(probe.press("Ribbon_terrain-select", 12));
    probe.mouse_down((at.0 - 120.0, at.1 + 20.0), 2);
    probe.mouse_move((at.0 + 120.0, at.1 + 120.0), 4);
    probe.mouse_up(6);
    shot(&mut probe, "terrain-region.png");
    let splitter = probe.rect("RightSplitter").expect("the right splitter");
    probe.drag(
        "RightSplitter",
        centre(splitter),
        (centre(splitter).0 - 420.0, centre(splitter).1),
        20,
    );
    assert!(probe.press("Ribbon_terrain-smooth", 30));
    probe.mouse_move((at.0 - 200.0, at.1 + 60.0), 30);
    shot(&mut probe, "terrain-wide.png");
    assert!(probe.press("Ribbon_terrain-import", 30));
    shot(&mut probe, "terrain-import.png");
    probe.key("Escape", false, false, 6);
    probe.hover("Ribbon_terrain-grow", (0.5, 0.5), 20);
    no_errors(&probe);
}

#[test]
fn agent_generates_sculpts_and_fills_terrain() {
    let host = StudioHost::new(scratch_project("terrain-mcp"));
    let text = |answer: Value| {
        answer["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    };
    let state = text(
        host.mcp_call("terrain", &json!({ "action": "state" }))
            .expect("state"),
    );
    assert!(state.contains("Moss"), "state names the materials: {state}");

    host.mcp_call(
        "terrain",
        &json!({ "action": "generate", "min": [-64, -32, -64], "max": [64, 64, 64], "seed": 7 }),
    )
    .expect("generate");
    let generated = ground(&host);
    assert!(generated > 0, "the landscape has ground");

    host.mcp_call(
        "terrain",
        &json!({
            "action": "sculpt", "op": "Subtract", "radius": 12, "strength": 1,
            "points": [[0, -8, 0], [8, -8, 0], [16, -8, 0]],
        }),
    )
    .expect("sculpt");
    let carved = ground(&host);
    assert!(carved < generated, "Subtract took ground away");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    assert_eq!(ground(&host), generated, "the stroke is one undo step");

    host.mcp_call("terrain", &json!({ "action": "clear" }))
        .expect("clear");
    assert_eq!(ground(&host), 0);
    host.mcp_call(
        "terrain",
        &json!({ "action": "region", "region": "fill", "min": [0, 0, 0], "max": [4, 2, 4], "material": "Sand" }),
    )
    .expect("fill");
    assert_eq!(height_at(&host, 2.0, 2.0), Some(2.0));
    assert_eq!(height_at(&host, 5.0, 2.0), None);
    let refused = host.mcp_call("terrain", &json!({ "action": "sculpt", "op": "Add" }));
    assert!(refused.is_err(), "a stroke without points is refused");
}

#[test]
#[ignore]
fn terrain_biome_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("terrain-biomes"), true);
    if probe.rgba.is_none() {
        return;
    }
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            sheet.save(dir.join(name)).expect("save the capture");
        }
    };
    let only = std::env::var("BIOMES").unwrap_or_else(|_| "all".into());
    let cases: Vec<(&str, Value)> = vec![
        (
            "default",
            json!({"biomes": ["Plains","Hills","Mountains","Water"]}),
        ),
        (
            "caves",
            json!({"biomes": ["Plains","Hills","Mountains","Water"], "caves": true}),
        ),
        ("tall", json!({"biomes": ["Mountains"], "amplitude": 2.0})),
        ("arctic", json!({"biomes": ["Arctic"]})),
        ("canyons", json!({"biomes": ["Canyons","Dunes"]})),
        ("lava", json!({"biomes": ["Lavascape","Marsh"]})),
    ];
    let cases: Vec<(&str, Value)> = cases
        .into_iter()
        .chain([
            ("big", json!({"biomes": ["Plains","Hills","Mountains","Water"], "min": [-1024, -77, -1024], "max": [1024, 179, 1024]})),
            ("shore", json!({"biomes": ["Water","Plains","Dunes"], "biomeSize": 96, "min": [-128, -40, -128], "max": [128, 80, 128]})),
        ])
        .collect();
    if only.split(',').any(|n| n == "pond") {
        host.mcp_call("terrain", &json!({ "action": "clear" })).ok();
        host.mcp_call("terrain", &json!({ "action": "region", "region": "fill", "min": [-96, -64, -96], "max": [96, 0, 96], "material": "Grass" })).expect("ground");
        host.mcp_call("terrain", &json!({ "action": "sculpt", "op": "Subtract", "radius": 36, "strength": 1, "falloff": 0.6, "points": [[0, 4, 0], [20, 2, 10]] })).expect("dig");
        host.mcp_call("terrain", &json!({ "action": "sculpt", "op": "Paint", "radius": 44, "strength": 1, "falloff": 0.3, "material": "Sand", "points": [[0, -2, 0], [20, -2, 10]] })).expect("sand");
        host.mcp_call("terrain", &json!({ "action": "sculpt", "op": "Flood", "radius": 60, "level": -3, "points": [[0, -3, 0], [20, -3, 10]] })).expect("flood");
        for (tag, min, max) in [
            ("pond-high", [-60, -20, -60], [60, 20, 60]),
            ("pond-low", [-30, -8, -30], [30, 4, 30]),
        ] {
            probe
                .viewport("viewport.terrainFrame", json!({ "min": min, "max": max }))
                .expect("frame");
            probe.step(120);
            shot(&mut probe, &format!("{tag}.png"));
        }
        for (index, (dx, dy)) in [(160.0, 0.0), (0.0, 60.0), (0.0, -120.0)]
            .into_iter()
            .enumerate()
        {
            probe
                .viewport(
                    "viewport.orbit",
                    json!({ "dx": dx, "dy": dy, "x": dx, "y": dy }),
                )
                .expect("orbit");
            probe.step(60);
            shot(&mut probe, &format!("pond-orbit-{index}.png"));
        }
    }
    for (name, extra) in cases {
        if only != "all" && !only.split(',').any(|n| n == name) {
            continue;
        }
        host.mcp_call("terrain", &json!({ "action": "clear" })).ok();
        let mut args = json!({ "action": "generate", "min": [-512, -77, -512], "max": [512, 179, 512], "seed": 20260928 });
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        host.mcp_call("terrain", &args).expect("generate");
        probe
            .viewport(
                "viewport.terrainFrame",
                json!({ "min": args["min"], "max": args["max"] }),
            )
            .expect("frame");
        probe.step(120);
        shot(&mut probe, &format!("biome-{name}-far.png"));
        probe
            .viewport(
                "viewport.terrainFrame",
                json!({ "min": [-100, -40, -100], "max": [100, 120, 100] }),
            )
            .expect("frame");
        if name == "shore" {
            probe
                .viewport(
                    "viewport.terrainFrame",
                    json!({ "min": [-64, -10, -64], "max": [64, 20, 64] }),
                )
                .expect("frame");
        }
        probe.step(120);
        shot(&mut probe, &format!("biome-{name}-near.png"));
    }
    no_errors(&probe);
}

fn foliage_count(host: &StudioHost) -> usize {
    let project = host.project.borrow();
    let document = project.document();
    document
        .foliage_ids()
        .into_iter()
        .filter_map(|id| document.foliage(id).map(|f| f.count()))
        .sum()
}

#[test]
fn foliage_brushes_paint_and_erase_in_one_undo_step_each() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("foliage-paint"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the foliage strokes");
        return;
    }
    open_ribbon(&mut probe);
    assert!(
        probe.holds("Ribbon_terrain-foliagepaint"),
        "the Terrain tab has the foliage brushes"
    );
    assert!(probe.press("Ribbon_terrain-foliagepaint", 6));
    assert!(host.terrain.armed.get(), "the foliage brush is up");
    assert!(
        probe.press("Ribbon_foliage-create", 12),
        "the tab offers a Foliage to paint: {:#?}",
        probe.logs
    );
    no_errors(&probe);
    assert_eq!(host.project.borrow().document().foliage_ids().len(), 1);
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = centre(hole);
    probe.mouse_move(at, 2);
    probe.mouse_down(at, 4);
    probe.mouse_move((at.0 + 40.0, at.1), 4);
    probe.mouse_up(6);
    no_errors(&probe);
    let painted = foliage_count(&host);
    assert!(painted > 0, "the stroke painted nothing: {:#?}", probe.logs);

    assert!(probe.press("Ribbon_terrain-foliageerase", 6));
    probe.mouse_move(at, 2);
    probe.mouse_down(at, 4);
    probe.mouse_up(6);
    no_errors(&probe);
    let erased = foliage_count(&host);
    assert!(erased < painted, "{erased} of {painted}");

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    assert_eq!(
        foliage_count(&host),
        painted,
        "undo puts the erased placements back"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    assert_eq!(foliage_count(&host), 0, "the paint stroke is one step");
}

#[test]
fn foreground_generation_reports_changes() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("terrain-generate-count"));
    let answer = host
        .mcp_call(
            "terrain",
            &json!({ "action": "generate", "min": [-32, -16, -32], "max": [32, 32, 32], "seed": 3 }),
        )
        .expect("generate");
    let text = answer["content"][0]["text"].as_str().unwrap();
    let reply: Value = serde_json::from_str(text).unwrap();
    assert!(reply["changed"].as_u64().unwrap_or(0) > 0, "{text}");
    let again = host
        .mcp_call(
            "terrain",
            &json!({ "action": "generate", "min": [-32, -16, -32], "max": [32, 32, 32], "seed": 3 }),
        )
        .expect("generate");
    let text = again["content"][0]["text"].as_str().unwrap();
    let reply: Value = serde_json::from_str(text).unwrap();
    assert_eq!(reply["changed"], 0, "{text}");
    assert!(
        reply["note"]
            .as_str()
            .is_some_and(|note| note.contains("unchanged")),
        "{text}"
    );
}

#[test]
fn terrain_curve_returns_shaping_object() {
    use asterune_game_core::instance::terrain::sculpt::{Brush, BrushShape, SculptOp};
    use asterune_game_core::terrain::sculpt::sculpt;
    let mut project = scratch_project("curve-terrain");
    let curve = {
        let document = project.document_mut();
        document
            .terrain_edit("Ground", |field| {
                let brush = Brush {
                    shape: BrushShape::Cube,
                    radius: 8.0,
                    strength: 1.0,
                    falloff: 0.0,
                    ..Brush::default()
                };
                sculpt(field, SculptOp::Add, &brush);
                Ok(())
            })
            .unwrap();
        document
            .insert_object(asterune_game_core::instance::object::Recipe::Curve, None)
            .unwrap()
    };
    let host = StudioHost::new(project);
    let answer = host
        .invoke(
            "document.command",
            &json!({ "command": { "command": "curve.terrain", "id": curve, "mode": "Carve" } }),
        )
        .unwrap();
    let project = host.project.borrow();
    let arena = project.document().arena();
    let made = arena
        .children(curve)
        .iter()
        .copied()
        .find(|id| {
            arena
                .object(*id)
                .and_then(|object| object.curve_terrain())
                .is_some()
        })
        .expect("a CurveTerrain under the curve");
    assert_eq!(answer, json!({ "kind": "made", "id": made }));
    assert_eq!(
        arena.object(made).unwrap().curve_terrain().unwrap().mode,
        1,
        "Carve"
    );
}

fn pitted(tag: &str) -> Rc<StudioHost> {
    StudioHost::new(pitted_project(tag))
}

fn pitted_project(tag: &str) -> StudioProject {
    let mut project = scratch_project(tag);
    project
        .document_mut()
        .terrain_edit("Ground", |field| {
            let side = 201;
            let heights: Vec<f32> = (0..side * side)
                .map(|at| {
                    let at = Vec2::new((at % side) as f32, (at / side) as f32) - 100.0;
                    let gully =
                        10.0 - at.x * 0.02 - 4.0 * (1.0 - ((at.y - 60.0) / 12.0).abs()).max(0.0);
                    if at.length() < 15.0 { 5.0 } else { gully }
                })
                .collect();
            asterune_game_core::terrain::landscape::lay_heights(
                field,
                glam::IVec2::splat(-100),
                glam::IVec2::splat(side),
                &heights,
                TerrainMaterial::GRASS,
            );
            Ok(())
        })
        .unwrap();
    project
}

fn command(host: &StudioHost, command: Value) -> Result<Value, asterune_game_core::HostFailure> {
    host.invoke("document.command", &json!({ "command": command }))
}

#[test]
fn lake_fill_reports_basin_overflow() {
    let host = pitted("lake");
    let nowhere = json!({ "command": "water.lake", "point": [60.0, 8.8, 0.0] });
    assert!(command(&host, nowhere).is_err(), "level ground holds none");
    let made = command(
        &host,
        json!({ "command": "water.lake", "point": [2.0, 5.0, 3.0] }),
    )
    .unwrap();
    let id = made["id"].as_u64().unwrap();
    let lake = || {
        let features = host.invoke("terrain.features", &Value::Null).unwrap();
        features[0].clone()
    };
    assert_eq!(lake()["id"], id);
    let level = lake()["size"].as_f64().unwrap();
    assert!((level - 9.6).abs() < 0.15, "{level}");
    assert_eq!(lake()["spills"], false);
    let pose = json!({ "command": "setProperty", "id": id, "name": "Position", "value": [2.0, 11.0, 3.0] });
    command(&host, pose).unwrap();
    assert_eq!(lake()["spills"], true);
    let again = json!({ "command": "water.lake", "point": [-3.0, 5.0, 0.0] });
    let filled = command(&host, again).unwrap();
    assert_eq!(filled["id"], id, "a hollow holds one lake");
    assert_eq!(
        (features(&host).len(), &lake()["spills"]),
        (1, &json!(false))
    );
    assert!((lake()["size"].as_f64().unwrap() - level).abs() < 0.01);
}

#[test]
fn lake_outflow_excludes_connected_river() {
    let host = pitted("outflow");
    let pit = json!({ "command": "water.lake", "point": [2.0, 5.0, 3.0] });
    let lake = command(&host, pit).unwrap()["id"].clone();
    let away: Vec<_> = (0..9)
        .map(|step| step as f32 * 10.0)
        .map(|x| [x, 9.7 - x * 0.02, 0.0])
        .collect();
    let river = json!({ "command": "water.river", "points": away, "width": 6.0 });
    command(&host, river).unwrap();
    let laid = features(&host);
    let laid = laid.iter().find(|feature| feature["id"] == lake).unwrap();
    assert_eq!(laid["spills"], false);
}

#[test]
fn tool_rejection_returns_message_without_error() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(pitted_project("refusal"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the refused lake");
        return;
    }
    open_terrain(&mut probe);
    assert!(probe.press("Ribbon_terrain-lake", 6));
    let view = probe.rect("EngineViewport").expect("the 3D view");
    let seen: Vec<_> = (0..40)
        .map(|step| {
            (
                centre(view).0,
                view[1] + view[3] * (0.95 - step as f32 / 40.0),
            )
        })
        .map(|at| (at, ground_under(&mut probe, at)))
        .collect();
    let level = |ground: &Vec3| ground.with_y(0.0).length() > 16.5;
    let (at, _) = *seen
        .iter()
        .find(|(_, ground)| level(ground))
        .unwrap_or_else(|| panic!("{seen:?}"));
    let before = probe.logs.len();
    probe.mouse_down(at, 2);
    probe.mouse_up(10);
    assert!(features(&host).is_empty());
    assert_eq!(probe.logs[before..], [] as [String; 0]);
    let shown = probe.accessibility_json().to_string();
    assert!(shown.contains("No enclosed basin here"));
    assert!(!shown.contains("water.lake"));
}

#[test]
fn hollow_query_reports_basin_before_fill() {
    let host = pitted("hollow");
    let hollow = |at: [f64; 3]| {
        host.invoke("terrain.hollow", &json!({ "point": at }))
            .unwrap()
    };
    let pit = hollow([2.0, 5.0, 3.0]);
    let across = pit["across"].as_f64().unwrap();
    assert!((across - 30.0).abs() < 3.0, "{across}");
    let depth = pit["depth"].as_f64().unwrap();
    assert!((depth - 4.6).abs() < 0.3, "{depth}");
    let shore = pit["shore"].as_array().unwrap();
    assert_eq!(shore.first(), shore.last(), "it closes");
    for at in shore {
        let out = at[0].as_f64().unwrap().hypot(at[2].as_f64().unwrap());
        assert!((out - 15.0).abs() < 2.5, "{at}");
    }
    let level = hollow([60.0, 8.8, 0.0]);
    assert!(level["shore"].is_null());
    assert_eq!(level["open"], false);
}

#[test]
fn placed_rivers_follow_downhill_gradient() {
    let host = pitted("lay-water");
    let answer = command(
        &host,
        json!({ "command": "water.lay", "leastLand": 4000.0 }),
    )
    .unwrap();
    assert_eq!(answer["kind"], "count");
    let features = host.invoke("terrain.features", &Value::Null).unwrap();
    let kinds: Vec<&str> = features
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"River") && kinds.contains(&"Lake"),
        "{kinds:?}"
    );
    let river = features[0]["id"].as_u64().unwrap();
    assert_eq!(host.project.borrow().document().selection().count(), 0);
    let project = host.project.borrow();
    let course = project.document().curve(river).unwrap().points;
    let fall = course[0].position.y - course.last().unwrap().position.y;
    assert!(fall > 0.5, "{fall} m down over {} points", course.len());
}

#[test]
fn water_card_rows_match_form() {
    let host = pitted("water-rows");
    let lake = json!({ "command": "water.lake", "point": [0.0, 5.0, 0.0] });
    command(&host, lake).unwrap();
    command(&host, json!({ "command": "water.sea", "level": 2.0 })).unwrap();
    let river = json!({
        "command": "water.river",
        "points": [[60.0, 9.0, 0.0], [90.0, 8.0, 0.0]], "width": 4.0,
    });
    command(&host, river).unwrap();
    let rows = |kind: &str| -> Vec<String> {
        let laid = features(&host);
        let body = laid.iter().find(|body| body["kind"] == kind).unwrap();
        let shown = host
            .invoke("document.propertiesOf", &json!({ "id": body["id"] }))
            .unwrap();
        let groups = shown["groups"].as_array().unwrap().iter();
        groups
            .flat_map(|group| group["properties"].as_array().cloned().unwrap_or_default())
            .filter_map(|row| {
                row["name"]
                    .as_str()?
                    .strip_prefix("Water.")
                    .map(str::to_owned)
            })
            .collect()
    };
    let (lake, sea, river) = (rows("Lake"), rows("Sea"), rows("River"));
    for (field, wanted) in [
        ("Color", [true, true, true]),
        ("Width", [false, false, true]),
        ("Reach", [true, false, false]),
        ("Live", [true, false, true]),
    ] {
        let shown = [&lake, &sea, &river].map(|rows| rows.iter().any(|row| row == field));
        assert_eq!(shown, wanted, "{field}: {lake:?} {sea:?} {river:?}");
    }
}

#[test]
fn placed_water_marker_excludes_group_attributes() {
    let host = pitted("laid-mark");
    let lay = json!({ "command": "water.lay", "leastLand": 4000.0 });
    command(&host, lay).unwrap();
    let project = host.project.borrow();
    let arena = project.document().arena();
    let group = arena
        .iter()
        .find(|node| node.attributes.contains_key("LaidWater"))
        .unwrap()
        .id;
    let rows = super::super::attributes::rows(project.document(), group);
    assert_eq!(rows, json!([]));
}

#[test]
fn clear_removes_terrain_water_and_stamps_in_one_step() {
    let host = pitted("clear-land");
    let lay = json!({ "command": "water.lay", "leastLand": 4000.0 });
    command(&host, lay).unwrap();
    command(&host, json!({ "command": "water.sea", "level": 2.0 })).unwrap();
    let stamp = json!({
        "command": "terrain.stamp", "shape": "Hill",
        "point": [50.0, 5.0, 0.0], "size": [30.0, 8.0, 30.0], "seed": 1,
    });
    command(&host, stamp).unwrap();
    let laid = features(&host);
    let groups = |host: &StudioHost| {
        let project = host.project.borrow();
        let nodes = project.document().arena().iter();
        nodes
            .filter(|node| node.attributes.contains_key("LaidWater"))
            .count()
    };
    assert!(laid.iter().any(|feature| feature["kind"] == "Sea"));
    host.invoke("terrain.clear", &Value::Null).unwrap();
    assert_eq!(features(&host), [] as [Value; 0]);
    assert_eq!((groups(&host), height_at(&host, 0.0, 0.0)), (0, None));
    host.project.borrow_mut().document_mut().undo().unwrap();
    assert_eq!(features(&host).len(), laid.len());
    assert_eq!(groups(&host), 1);
    assert!(height_at(&host, 0.0, 0.0).is_some());
    host.project.borrow_mut().document_mut().redo().unwrap();
    assert_eq!(features(&host), [] as [Value; 0]);
}

#[test]
fn generated_land_and_water_undo_together() {
    let host = StudioHost::new(scratch_project("generate-lay"));
    let options = json!({
        "min": [-256, -20, -256], "max": [256, 120, 256], "seed": 4,
        "biomes": ["Mountains"], "biomeSize": 300, "erosion": 1, "caves": false,
    });
    host.invoke("terrain.generate", &options).unwrap();
    let lay = json!({ "command": "water.lay", "leastLand": 6000.0, "join": true });
    let count = command(&host, lay).unwrap();
    assert!(count["value"].as_u64().unwrap_or(1) > 0, "{count}");
    assert!(!features(&host).is_empty());
    host.project.borrow_mut().document_mut().undo().unwrap();
    assert_eq!(features(&host), [] as [Value; 0]);
    assert_eq!(height_at(&host, 0.0, 0.0), None);
}

#[test]
fn stamp_needs_landscape_to_shape() {
    let stamp = |x: f64| {
        json!({
            "command": "terrain.stamp", "shape": "Mountain",
            "point": [x, 5.0, 0.0], "size": [60.0, 30.0, 60.0], "seed": 7,
        })
    };
    let host = pitted("stamp-command");
    assert!(command(&host, stamp(400.0)).is_err(), "past the edge");
    let before = height_at(&host, 50.0, -40.0).unwrap();
    command(&host, stamp(50.0)).unwrap();
    let laid = features(&host);
    assert_eq!(
        (&laid[0]["kind"], &laid[0]["size"]),
        (&json!("Mountain"), &json!(60.0))
    );
    let peak = (35..65)
        .flat_map(|x| (-15..15).map(move |z| (x as f32, z as f32)))
        .filter_map(|(x, z)| height_at(&host, x, z))
        .fold(f32::MIN, f32::max);
    assert!(
        (38.0..42.0).contains(&peak),
        "{peak} over ground at 9 to 10"
    );
    assert_eq!(height_at(&host, 50.0, -40.0), Some(before));
}

fn ground_under(probe: &mut ShellProbe, at: (f32, f32)) -> Vec3 {
    let place = json!({ "x": at.0, "y": at.1 });
    let hit = probe.viewport("terrainHit", place).unwrap();
    Vec3::from_array(std::array::from_fn(|axis| {
        hit["point"][axis].as_f64().map_or(f32::NAN, |at| at as f32)
    }))
}

#[test]
fn stamp_placement_matches_click_position() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(pitted_project("stamp-tool"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the stamp tool");
        return;
    }
    open_terrain(&mut probe);
    assert!(probe.press("Ribbon_terrain-stamps", 10));
    assert!(probe.press("MenuEntry_stamp-crater", 10));
    let at = centre(probe.rect("EngineViewport").expect("the 3D view"));
    let bare = probe.overlay_counts().1;
    probe.mouse_move(at, 4);
    assert!(probe.overlay_counts().1 > bare, "a ring shows its reach");
    let clicked = ground_under(&mut probe, at);
    assert!(features(&host).is_empty(), "none until it is clicked");
    probe.key("BracketLeft", false, false, 4);
    probe.mouse_down(at, 2);
    probe.mouse_up(20);
    let laid = features(&host);
    assert_eq!(laid.len(), 1);
    assert_eq!(laid[0]["kind"], "Crater");
    assert_eq!(laid[0]["size"], 128.0, "one step under its first 160");
    let ground = |at: Vec3| height_at(&host, at.x, at.z).unwrap();
    assert!(ground(clicked) < clicked.y - 5.0, "{}", ground(clicked));
    let seen = ground_under(&mut probe, at);
    let project = host.project.borrow();
    let field = &project.document().terrain().unwrap().field;
    let off = asterune_game_core::terrain::compose::distance_at(field, seen);
    assert!(off.abs() < 0.05, "the view has {seen}, {off} off the land");
    drop(project);
    let id = laid[0]["id"].as_u64().unwrap();
    let project = host.project.borrow();
    assert!(project.document().selection().eq([id]));
    drop(project);
    assert!(!host.terrain.armed.get(), "the tool is put down");
    no_errors(&probe);
}

#[test]
fn stamp_scaling_preserves_base() {
    let host = pitted("stamp-scale");
    let stamp = json!({
        "command": "terrain.stamp", "shape": "Hill",
        "point": [50.0, 9.0, 0.0], "size": [40.0, 10.0, 40.0], "seed": 1,
    });
    let id = command(&host, stamp).unwrap()["id"].as_u64().unwrap();
    let held = |host: &StudioHost| {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let stamp = arena.object(id).unwrap().terrain_stamp().unwrap().size;
        (stamp, arena.world_pose(id).unwrap().position)
    };
    let (_, foot) = held(&host);
    let bigger =
        json!({ "command": "setProperty", "id": id, "name": "Size", "value": [80.0, 30.0, 60.0] });
    command(&host, bigger).unwrap();
    assert_eq!(held(&host), (Vec3::new(80.0, 30.0, 60.0), foot));
}

#[test]
fn tool_release_restores_ribbon() {
    let (_host, mut probe) = mount(pitted_project("ribbon-tools"), false);
    open_ribbon(&mut probe);
    const SETTLED: usize = 90;
    probe.step(SETTLED);
    let place = |probe: &ShellProbe, name: &str| probe.rect(&format!("Ribbon_{name}"));
    let fixed = [
        "terrain-generate",
        "terrain-add",
        "terrain-river",
        "terrain-foliagepaint",
    ];
    let at_rest = fixed.map(|name| place(&probe, name));
    assert!(at_rest.iter().all(Option::is_some), "{at_rest:?}");
    for (tool, asks) in [
        ("terrain-river", "terrain-river-width"),
        ("terrain-select", "terrain-bottom"),
        ("terrain-add", "terrain-size"),
    ] {
        assert!(probe.press(&format!("Ribbon_{tool}"), SETTLED), "{tool}");
        assert!(place(&probe, asks).is_some(), "{tool} asks for {asks}");
        assert_eq!(fixed.map(|name| place(&probe, name)), at_rest, "{tool}");
        probe.press_key("Escape", false, false, false, None, SETTLED);
        assert!(place(&probe, asks).is_none(), "{tool} is put down");
        assert_eq!(fixed.map(|name| place(&probe, name)), at_rest, "{tool}");
    }
    assert!(probe.press("Ribbon_terrain-lake", 6));
    for useless in ["terrain-river-width", "terrain-river-finish"] {
        assert!(place(&probe, useless).is_none(), "a lake has no {useless}");
    }
    no_errors(&probe);
}

#[test]
fn water_click_selects_body() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(pitted_project("water-pick"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the pick");
        return;
    }
    let view = probe.rect("EngineViewport").expect("the 3D view");
    let at = (1..40)
        .map(|step| (centre(view).0, view[1] + view[3] * step as f32 / 40.0))
        .find(|at| {
            let ground = ground_under(&mut probe, *at);
            (ground.y - 5.0).abs() < 0.1 && ground.with_y(0.0).length() < 14.0
        })
        .expect("the pit is in view");
    let selected =
        |host: &StudioHost| -> Vec<u64> { host.project.borrow().document().selection().collect() };
    let click = |probe: &mut ShellProbe| {
        probe.mouse_down(at, 2);
        probe.mouse_up(6);
    };
    click(&mut probe);
    assert!(selected(&host).is_empty(), "the dry pit is only ground");
    command(
        &host,
        json!({ "command": "water.lake", "point": [0.0, 5.0, 0.0] }),
    )
    .unwrap();
    let lake = selected(&host);
    host.project.borrow_mut().document_mut().set_selection([]);
    for _ in 0..100 {
        probe.step(2);
        click(&mut probe);
        if !selected(&host).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(selected(&host), lake);
    no_errors(&probe);
}

#[test]
fn terrain_rules_and_layers_validate_rename_and_undo() {
    let host = pitted("rules");
    let layer = json!({ "name": "Wet rock", "material": "Rock", "color": [0.2, 0.25, 0.3] });
    host.invoke("terrain.setLayer", &layer).unwrap();
    let rule = json!({
        "material": "Wet rock", "over": ["Grass"], "slope": [60.0, 20.0],
        "softness": 0.2, "breakup": 2.0,
    });
    let materials = host
        .invoke("terrain.setRules", &json!({ "rules": [rule] }))
        .unwrap();
    assert_eq!(materials["layers"][0]["material"], "Rock");
    let odd =
        json!({ "name": "Wet rock", "was": "Wet rock", "material": "Rock", "variant": "Nope" });
    let refused = host.invoke("terrain.setLayer", &odd).unwrap_err();
    assert!(refused.to_string().contains("Nope"), "{refused}");
    let kept = &materials["rules"][0];
    assert_eq!(kept["material"], "Wet rock");
    assert_eq!(kept["slope"], json!([20.0, 60.0]));
    assert_eq!(kept["breakup"], 1.0);
    assert!(kept["height"].is_null());
    let unknown = json!({ "rules": [{ "material": "Cheese", "over": [] }] });
    assert!(host.invoke("terrain.setRules", &unknown).is_err());
    let renamed = json!({ "name": "Slab", "was": "Wet rock", "material": "Slate" });
    let renamed = host.invoke("terrain.setLayer", &renamed).unwrap();
    assert_eq!(renamed["layers"].as_array().unwrap().len(), 1);
    assert_eq!(renamed["rules"][0]["material"], "Slab");
    host.project.borrow_mut().document_mut().undo().unwrap();
    host.invoke("terrain.removeLayer", &json!({ "name": "Wet rock" }))
        .unwrap();
    let empty = host.invoke("terrain.materials", &Value::Null).unwrap();
    assert_eq!(empty, json!({ "layers": [], "rules": [], "variants": [] }));
    host.project.borrow_mut().document_mut().undo().unwrap();
    assert_eq!(
        host.invoke("terrain.materials", &Value::Null).unwrap(),
        materials
    );
}

#[test]
fn open_ended_rule_round_trips_through_editor() {
    let host = pitted("open-rule");
    host.project
        .borrow_mut()
        .document_mut()
        .terrain_edit("Rules", |field| {
            field.edit_palette(|palette| {
                palette.rules = vec![asterune_game_core::instance::terrain::MaterialRule {
                    material: TerrainMaterial::SNOW,
                    height: Some([40.0, f32::INFINITY]),
                    ..Default::default()
                }];
            });
            Ok(())
        })
        .unwrap();
    let shown = host.invoke("terrain.materials", &Value::Null).unwrap();
    let ends = shown["rules"][0]["height"].as_array().unwrap();
    assert_eq!(ends[0], 40.0);
    assert!(ends[1].as_f64().unwrap() >= 8192.0, "{shown}");
    host.invoke("terrain.setRules", &json!({ "rules": shown["rules"] }))
        .unwrap();
    let project = host.project.borrow();
    let palette = project.document().terrain().unwrap().field.palette();
    assert_eq!(palette.rules[0].height, Some([40.0, f32::INFINITY]));
}

#[test]
fn ground_material_uses_layer_name() {
    let host = pitted("layer-name");
    let layer = json!({ "name": "Wet rock", "material": "Rock" });
    host.invoke("terrain.setLayer", &layer).unwrap();
    let area = json!({ "min": [-90, -20, -90], "max": [90, 40, 90] });
    let mut paint = area.clone();
    paint["action"] = json!("replace");
    paint["material"] = json!("Wet rock");
    host.invoke("terrain.region", &paint).unwrap();
    let at = json!({ "point": [0.0, 4.9, 0.0] });
    let picked = host.invoke("terrain.pick", &at).unwrap();
    assert_eq!(picked["material"], "Wet rock");
    let map = host.invoke("terrain.map", &json!({ "size": 64 })).unwrap();
    let named = |row: &Value| row["name"] == "Wet rock";
    assert!(
        map["surface"].as_array().unwrap().iter().any(named),
        "{map}"
    );
}

#[test]
fn region_fill_rejects_air() {
    let host = pitted("air");
    let fill = json!({
        "action": "fill", "material": "Air", "min": [-5, 0, -5], "max": [5, 20, 5],
    });
    assert!(host.invoke("terrain.region", &fill).is_err());
    assert_eq!(height_at(&host, 0.0, 0.0), Some(5.0));
}

#[test]
fn region_smoothing_preserves_exterior() {
    let host = pitted("smooth");
    let inside = |x: f32| height_at(&host, x, 0.0).unwrap();
    let outside = |z: f32| height_at(&host, 0.0, z).unwrap();
    let rims = || (-18..=-12).map(|at| outside(at as f32)).collect::<Vec<_>>();
    let (wall, rim) = (inside(15.0), rims());
    let long = json!({
        "action": "smooth", "min": [-40, -5, -3], "max": [40, 30, 3],
    });
    host.invoke("terrain.region", &long).unwrap();
    assert!((inside(15.0) - wall).abs() > 0.05, "{wall}");
    assert_eq!(rims(), rim);
}

#[test]
fn viewport_river_placement_updates_list() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("river-tool"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the river tool");
        return;
    }
    open_terrain(&mut probe);
    assert!(probe.press("TerrainView_layers", 6));
    assert!(probe.holds("LandEmpty"));
    assert!(probe.press("Ribbon_terrain-river", 6));
    let at = centre(probe.rect("EngineViewport").expect("the 3D view"));
    for along in [-120.0, 0.0, 120.0] {
        probe.mouse_down((at.0 + along, at.1 + 90.0), 2);
        probe.mouse_up(2);
    }
    assert!(
        features(&host).is_empty(),
        "nothing is laid before it is finished"
    );
    let drawn = |probe: &ShellProbe| probe.overlay_counts().1;
    probe.mouse_move((at.0 + 122.0, at.1 + 90.0), 4);
    let short = drawn(&probe);
    probe.mouse_move((at.0 + 320.0, at.1 + 40.0), 4);
    assert!(drawn(&probe) > short, "it is drawn on to the pointer");
    probe.press_key("Enter", false, false, false, Some("\n"), 40);
    let laid = features(&host);
    assert_eq!(laid.len(), 1);
    assert_eq!(laid[0]["kind"], "River");
    let id = laid[0]["id"].as_u64().unwrap();
    let points = host.project.borrow().document().curve(id).unwrap().points;
    assert_eq!(points.len(), 3);
    assert!(points[0].position.distance(points[2].position) > 1.0);
    assert!(probe.press(&format!("FeatureEnabled_{id}"), 6));
    assert_eq!(features(&host)[0]["enabled"], false);
    no_errors(&probe);
}

fn features(host: &StudioHost) -> Vec<Value> {
    let listed = host.invoke("terrain.features", &Value::Null).unwrap();
    listed.as_array().unwrap().clone()
}

#[test]
fn rule_is_added_and_shaped_in_layers_view() {
    let host = pitted("rule-view");
    let rules = |host: &StudioHost| {
        host.invoke("terrain.materials", &Value::Null).unwrap()["rules"].clone()
    };
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (W, H), 12, false).unwrap();
    open_terrain(&mut probe);
    assert!(probe.press("TerrainView_layers", 6));
    assert!(probe.press("RulesAdd", 6));
    let slope = rules(&host)[0]["slope"].clone();
    assert!(
        slope[0].as_f64().unwrap() > 20.0,
        "a new rule keeps to slopes: {slope}"
    );
    assert!(probe.press("Rule_heightSwitch", 6));
    assert!(rules(&host)[0]["height"].is_array());
    assert!(probe.press("Rule_slopeSwitch", 6));
    assert!(rules(&host)[0]["slope"].is_null());
    assert!(probe.press("OwnAdd", 6) && probe.press("LayerTintedSwitch", 6));
    let layers = host.invoke("terrain.materials", &Value::Null).unwrap()["layers"].clone();
    assert_eq!(layers[0]["tinted"], true);
    no_errors(&probe);
}

#[test]
#[ignore]
fn terrain_water_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the water captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("water-capture"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the water captures");
        return;
    }
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            sheet.save(dir.join(name)).expect("save the capture");
        }
    };
    open_terrain(&mut probe);
    assert!(probe.press("Ribbon_terrain-generate", 40));
    shot(&mut probe, "water-create.png");
    assert!(probe.press("GenerateTerrain", 30));
    for _ in 0..200 {
        if !features(&host).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        probe.step(1);
    }
    probe.step(200);
    assert!(probe.press("TerrainView_layers", 30));
    probe.mouse_down((1440.0, 703.0), 4);
    probe.mouse_move((1440.0, 230.0), 8);
    probe.mouse_up(30);
    shot(&mut probe, "water-layers.png");
    assert!(probe.press("RulesAdd", 60));
    shot(&mut probe, "water-rule.png");
    assert!(probe.press("Rule_1", 6));
    assert!(probe.press("OwnAdd", 30));
    shot(&mut probe, "water-own.png");
    assert!(probe.press("Ribbon_terrain-river", 6));
    let view = probe.rect("EngineViewport").expect("the 3D view");
    let at = centre(view);
    for (x, y) in [(-260.0, 40.0), (-120.0, 90.0), (20.0, 60.0)] {
        probe.mouse_down((at.0 + x, at.1 + y), 2);
        probe.mouse_up(2);
    }
    probe.mouse_move((at.0 + 160.0, at.1 + 120.0), 20);
    shot(&mut probe, "water-drawing.png");
    probe.key("Enter", false, false, 160);
    shot(&mut probe, "water-river.png");
    assert!(probe.press("Ribbon_terrain-stamps", 20));
    shot(&mut probe, "water-stamps.png");
    assert!(probe.press("MenuEntry_stamp-mountain", 10));
    probe.mouse_move((at.0 - 120.0, at.1 + 60.0), 20);
    shot(&mut probe, "water-placing.png");
    probe.mouse_down((at.0 - 120.0, at.1 + 60.0), 2);
    probe.mouse_up(160);
    shot(&mut probe, "water-stamped.png");
    no_errors(&probe);
}
