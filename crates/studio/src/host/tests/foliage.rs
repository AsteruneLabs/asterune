use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use serde_json::json;

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

const W: u32 = 1600;
const H: u32 = 900;

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Arena")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (W, H),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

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
    assert!(errors.is_empty(), "logged: {errors:#?}");
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn shooter(dir: &std::path::Path) -> impl Fn(&mut ShellProbe, &str) + '_ {
    move |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    }
}

fn paint(probe: &mut ShellProbe) {
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    let at = centre(hole);
    probe.mouse_move(at, 2);
    probe.mouse_down(at, 4);
    for step in 0..12 {
        probe.mouse_move((at.0 - 120.0 + step as f32 * 20.0, at.1 + 30.0), 2);
    }
    probe.mouse_up(6);
}

fn foliage_id(host: &StudioHost) -> u64 {
    host.project.borrow().document().foliage_ids()[0]
}

fn types(host: &StudioHost) -> Vec<String> {
    let project = host.project.borrow();
    let document = project.document();
    document
        .foliage(document.foliage_ids()[0])
        .unwrap()
        .types
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

fn placements(host: &StudioHost) -> usize {
    let project = host.project.borrow();
    let document = project.document();
    document.foliage(document.foliage_ids()[0]).unwrap().count()
}

fn undo(host: &StudioHost) {
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
}

#[test]
fn foliage_type_patch_preserves_other_settings_and_coalesces_undo() {
    let host = StudioHost::new(scratch_project("foliage-type-patch"));
    let id = host.invoke("foliage.create", &Value::Null).unwrap()["id"].clone();
    let settings = || {
        host.invoke("foliage.state", &Value::Null).unwrap()["foliages"][0]["types"][0]["settings"]
            .clone()
    };
    let before = settings();
    let patch = |value| {
        host.invoke(
            "foliage.patchType",
            &json!({ "id": id, "index": 0, "patch": value, "coalesce": true }),
        )
    };

    assert!(patch(json!({ "density": true })).is_err());
    assert_eq!(settings(), before);
    patch(json!({ "density": 3.0 })).unwrap();
    patch(json!({ "density": 4.0 })).unwrap();
    let mut expected = before.clone();
    expected["density"] = json!(4.0);
    assert_eq!(settings(), expected);

    undo(&host);
    assert_eq!(settings(), before);
}

fn painted(tag: &str) -> Option<(Rc<StudioHost>, ShellProbe)> {
    let (host, mut probe) = mount(scratch_project(tag), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Foliage panel");
        return None;
    }
    assert!(probe.press("Tab_Terrain", 12));
    assert!(probe.press("Ribbon_terrain-foliagepaint", 6));
    assert!(probe.press("Ribbon_foliage-create", 12));
    {
        let id = foliage_id(&host);
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let mut kinds = document.foliage(id).unwrap().types.clone();
        kinds[0].density = 12.0;
        document
            .set_foliage_types(id, kinds, "Denser", false)
            .unwrap();
    }
    for _ in 0..2 {
        paint(&mut probe);
    }
    probe.step(20);
    assert!(placements(&host) > 10, "painted {}", placements(&host));
    assert!(probe.press("Ribbon_foliage-panel", 20));
    no_errors(&probe);
    probe.key("Escape", false, false, 6);
    probe.key("Escape", false, false, 6);
    Some((host, probe))
}

#[test]
fn foliage_panel_adds_renames_and_deletes_types() {
    let _process = asterune_engine::GpuLease::acquire();
    let Some((host, mut probe)) = painted("foliage-types") else {
        return;
    };
    assert!(probe.holds("FoliagePanel"));
    assert!(probe.holds("FoliageType_0"), "the palette lists the Tree");
    let texts = probe.text_under("FoliagePanel");
    assert!(
        texts.iter().any(|t| t.contains("placements")),
        "the hero counts placements: {texts:?}"
    );
    assert!(probe.press("FoliageAddType", 10));
    assert!(probe.press("MenuEntry_foliage-add-bush", 20));
    no_errors(&probe);
    assert_eq!(types(&host), vec!["Tree".to_owned(), "Bush".to_owned()]);
    assert!(probe.holds("FoliageType_1"));
    probe.step(6);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "layout.closePanel", "target": "Properties" }),
    )
    .expect("close the Inspector");
    probe.step(10);
    assert!(
        !probe.holds("FoliageSettingsInInspector"),
        "the panel keeps the settings"
    );
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "inspector.show" }),
    )
    .expect("show the Inspector");
    probe.step(10);
    assert!(
        probe.holds("FoliagePanel"),
        "the panel stays beside the Inspector"
    );
    assert!(
        probe.holds("FoliageSettingsInInspector"),
        "and points at it"
    );
    assert!(
        probe.holds("FoliageTypeSettings"),
        "the chosen type's settings are in the Inspector"
    );
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Bush"),
        "headed by the type"
    );
    assert!(probe.submit("Field_Name", "Fern", 20));
    no_errors(&probe);
    assert_eq!(types(&host)[1], "Fern", "{:?}", types(&host));
    assert!(probe.press("FoliageTypeMenu_1", 10));
    assert!(probe.press("MenuEntry_foliage-type-delete", 20));
    no_errors(&probe);
    assert_eq!(types(&host), vec!["Tree".to_owned()]);
    undo(&host);
    probe.step(10);
    assert_eq!(types(&host).len(), 2);
    assert!(probe.press("FoliageTypeMenu_0", 10));
    assert!(probe.holds("MenuEntry_foliage-type-delete"));
    probe.key("Escape", false, false, 6);
    no_errors(&probe);
}

#[test]
fn placement_card_delete_is_single_undo_step() {
    let _process = asterune_engine::GpuLease::acquire();
    let Some((host, mut probe)) = painted("foliage-pick") else {
        return;
    };
    let before = placements(&host);
    let at = tree_on_screen(&mut probe).expect("a tree in view");
    probe.click_scene(at.0, at.1, 20);
    no_errors(&probe);
    assert!(
        host.picked_entity.borrow().is_some(),
        "the click picked a placement"
    );
    assert!(
        host.project
            .borrow()
            .document()
            .selection()
            .next()
            .is_none(),
        "picking one never selects the whole Foliage"
    );
    assert!(probe.holds("PlacementCard"), "the panel shows it");
    assert!(probe.press("PlacementDelete", 20));
    no_errors(&probe);
    assert_eq!(placements(&host), before - 1);
    assert!(host.picked_entity.borrow().is_none());
    assert!(!probe.holds("PlacementCard"));
    undo(&host);
    probe.step(10);
    assert_eq!(placements(&host), before, "one undo step");
    probe.step(20);
    let at = tree_on_screen(&mut probe).expect("a tree in view");
    probe.click_scene(at.0, at.1, 20);
    probe.key(DELETE_KEY, false, false, 20);
    no_errors(&probe);
    assert_eq!(placements(&host), before - 1);
    let at = tree_on_screen(&mut probe).expect("a tree in view");
    probe.click_scene(at.0, at.1, 20);
    assert!(host.picked_entity.borrow().is_some());
    let hole = probe.rect("EngineViewport").expect("the 3D view");
    probe.click_scene(hole[0] + 4.0, hole[1] + 4.0, 20);
    assert!(host.picked_entity.borrow().is_none());
    show_panel(&host, &mut probe, "Profiler");
    assert!(probe.press("Tab_Profiler", 20));
    assert!(probe.press("ProfilerView_entities", 20));
    probe.step(40);
    no_errors(&probe);
    assert!(probe.holds("EntitiesList"), "the edit world is listed");
    let texts = probe.text_under("EntitiesList");
    assert!(
        texts.iter().any(|t| t.contains("Foliage")),
        "its owner: {texts:?}"
    );
}

fn density(host: &StudioHost, kind: usize) -> f32 {
    let project = host.project.borrow();
    let document = project.document();
    document.foliage(document.foliage_ids()[0]).unwrap().types[kind].density
}

#[test]
fn foliage_slider_drag_coalesces_undo() {
    use asterune_game_core::instance::ClassId;
    let _process = asterune_engine::GpuLease::acquire();
    let Some((host, mut probe)) = painted("foliage-slider") else {
        return;
    };
    let before = density(&host, 0);
    let label = host
        .project
        .borrow()
        .document()
        .undo_label()
        .map(str::to_owned);
    let track = probe
        .rect("FoliageDensitySlider")
        .expect("the density slider");
    let from = (track[0] + track[2] * 0.3, track[1] + track[3] / 2.0);
    let to = (track[0] + track[2] * 0.8, track[1] + track[3] / 2.0);
    assert!(probe.drag("FoliageDensitySlider", from, to, 30));
    probe.step(40);
    no_errors(&probe);
    let after = density(&host, 0);
    assert!(
        after > before,
        "the drag raised the density: {before} -> {after}"
    );
    undo(&host);
    assert_eq!(density(&host, 0), before, "the whole drag is one undo step");
    assert_eq!(
        host.project
            .borrow()
            .document()
            .undo_label()
            .map(str::to_owned),
        label
    );

    let model = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let model = document.insert_instance(ClassId::Object, None).unwrap();
        document.rename(model, "Boulder").unwrap();
        let rock = document
            .insert_object(
                asterune_game_core::instance::object::Recipe::Block,
                Some(model),
            )
            .unwrap();
        document
            .set_reflected_property(
                rock,
                "Geometry.Size",
                asterune_game_core::reflection::Variant::Vector3([2.0, 1.0, 1.5]),
            )
            .unwrap();
        document.set_selection(vec![model]);
        model
    };
    host.invoke("document.state", &json!({})).ok();
    probe.step(30);
    assert!(probe.press("FoliageAddType", 10));
    assert!(probe.press("MenuEntry_foliage-add-model", 20));
    no_errors(&probe);
    let project = host.project.borrow();
    let document = project.document();
    let kinds = &document.foliage(document.foliage_ids()[0]).unwrap().types;
    assert_eq!(kinds.len(), 2);
    assert!(
        kinds[1].template.ends_with("Boulder"),
        "{}",
        kinds[1].template
    );
    assert_eq!(kinds[1].shapes.len(), 1);
    let _ = model;
}

#[test]
fn placement_changes_type_from_card() {
    let _process = asterune_engine::GpuLease::acquire();
    let Some((host, mut probe)) = painted("foliage-retype") else {
        return;
    };
    assert!(probe.press("FoliageAddType", 10));
    assert!(probe.press("MenuEntry_foliage-add-rock", 20));
    let at = tree_on_screen(&mut probe).expect("a tree in view");
    probe.click_scene(at.0, at.1, 20);
    let picked = host.picked_entity.borrow().clone().expect("picked");
    let foliage = &picked["foliage"];
    let cell = [
        foliage["cell"][0].as_i64().unwrap() as i32,
        foliage["cell"][1].as_i64().unwrap() as i32,
    ];
    let row = foliage["row"].as_u64().unwrap() as usize;
    assert!(probe.press("PlacementTypePick", 10));
    assert!(probe.press("MenuEntry_placement-type-1", 20));
    no_errors(&probe);
    let project = host.project.borrow();
    let document = project.document();
    let placement = document
        .foliage(document.foliage_ids()[0])
        .unwrap()
        .placement(
            asterune_game_core::instance::FoliageCell {
                x: cell[0],
                z: cell[1],
            },
            row,
        )
        .unwrap();
    assert_eq!(placement.kind, 1, "it is a rock now");
}

fn tree_on_screen(probe: &mut ShellProbe) -> Option<(f32, f32)> {
    let hole = probe.rect("EngineViewport")?;
    for row in 2..14 {
        for column in 2..22 {
            let x = hole[0] + hole[2] * column as f32 / 24.0;
            let y = hole[1] + hole[3] * row as f32 / 16.0;
            let seen = probe
                .viewport("viewport.pickEntity", json!({ "x": x, "y": y }))
                .ok()?;
            if seen.get("foliage").is_some_and(|f| !f.is_null()) {
                return Some((x, y));
            }
        }
    }
    None
}

#[test]
#[ignore]
fn foliage_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Foliage captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount(scratch_project("foliage-capture"), true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Foliage captures");
        return;
    }
    let shot = shooter(&dir);
    probe
        .viewport(
            "viewport.terrainFrame",
            json!({ "min": [-30, 0, -30], "max": [30, 12, 30] }),
        )
        .ok();
    assert!(probe.press("Tab_Terrain", 12));
    assert!(
        probe.press("Ribbon_terrain-panel", 12),
        "the Terrain tab brings its panel forward"
    );
    assert!(
        probe.press("TerrainView_foliage", 12),
        "at its Foliage view"
    );
    assert!(probe.holds("FoliagePanel"));
    shot(&mut probe, "foliage-empty.png");
    assert!(probe.press("Tab_Terrain", 12));
    assert!(probe.press("Ribbon_terrain-foliagepaint", 6));
    assert!(probe.press("Ribbon_foliage-create", 12));
    {
        let id = foliage_id(&host);
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let mut kinds = document.foliage(id).unwrap().types.clone();
        kinds[0].density = 6.0;
        document
            .set_foliage_types(id, kinds, "Denser", false)
            .unwrap();
    }
    no_errors(&probe);
    for _ in 0..3 {
        paint(&mut probe);
    }
    probe.step(30);
    if !probe.holds("FoliagePanel") {
        assert!(
            probe.press("Ribbon_foliage-panel", 20),
            "the tab opens the Foliage panel"
        );
    }
    no_errors(&probe);
    assert!(probe.holds("FoliagePanel"), "{:#?}", probe.logs);
    probe.step(10);
    shot(&mut probe, "foliage-panel.png");
    probe.key("Escape", false, false, 6);
    probe.key("Escape", false, false, 6);
    let at = tree_on_screen(&mut probe).expect("a tree in view");
    probe.click_scene(at.0, at.1, 20);
    no_errors(&probe);
    shot(&mut probe, "foliage-picked.png");
    show_panel(&host, &mut probe, "Profiler");
    assert!(probe.press("Tab_Profiler", 20));
    assert!(probe.press("ProfilerView_entities", 20));
    probe.step(40);
    no_errors(&probe);
    shot(&mut probe, "foliage-entities.png");
    assert!(probe.press("FoliageAddType", 10));
    no_errors(&probe);
    shot(&mut probe, "foliage-add-menu.png");
    assert!(probe.press("MenuEntry_foliage-add-bush", 20));
    assert!(probe.press("FoliageAddType", 10));
    assert!(probe.press("MenuEntry_foliage-add-rock", 20));
    assert!(probe.press("PlacementClose", 10));
    assert!(probe.press("Group_Look", 10));
    assert!(probe.press("Group_Distances", 10));
    assert!(probe.press("Group_Chopping", 10));
    no_errors(&probe);
    shot(&mut probe, "foliage-types.png");
}
