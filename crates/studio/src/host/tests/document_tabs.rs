use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe, VIEWPORT_FRAME};
use asterune_game_core::instance::ClassId;

use super::*;
use crate::document::ScriptProperty;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount(tag: &str, names: &[&str], capture: bool) -> (Rc<StudioHost>, ShellProbe, Vec<u64>) {
    let mut project = test_support::scratch_project(&format!("studio-{tag}"), "Scratch");
    let mut ids = Vec::new();
    for name in names {
        let id = project
            .document_mut()
            .insert_instance(ClassId::ModuleScript, None)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(
                id,
                ScriptProperty::Source(format!("local {name} = {{}}\nreturn {name}\n")),
            )
            .expect("give it a source");
        project.document_mut().rename(id, *name).expect("name it");
        ids.push(id);
    }
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    for id in &ids {
        probe.press("Tab_workspace", 4);
        host.invoke("document.select", &json!({ "ids": [id] }))
            .expect("select the script");
        probe.step(4);
        probe.key("Enter", false, false, 12);
        assert!(probe.holds(&tab(*id)), "the script opened in a tab");
    }
    (host, probe, ids)
}

fn tab(id: u64) -> String {
    format!("Tab_script-{id}")
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn lift(probe: &mut ShellProbe, from: (f32, f32), to: (f32, f32)) {
    probe.mouse_down(from, 2);
    let steps = 6;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        probe.mouse_move(
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
            2,
        );
    }
    probe.step(20);
}

fn drag(probe: &mut ShellProbe, from: (f32, f32), to: (f32, f32)) {
    lift(probe, from, to);
    probe.mouse_up(40);
}

fn named_like(probe: &ShellProbe, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with(prefix))
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn hole(probe: &ShellProbe) -> [f32; 4] {
    probe.rect(VIEWPORT_FRAME).expect("the 3D view is showing")
}

#[test]
fn document_tabs_close_reopen_cycle_and_reorder() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, ids) = mount("doc-tabs-basics", &["Alpha", "Beta"], false);
    let (alpha, beta) = (ids[0], ids[1]);

    assert!(probe.holds("Tab_workspace"), "the World has its tab");
    assert!(
        !probe.holds("TabClose_workspace"),
        "and it cannot be closed"
    );
    assert!(
        probe.holds("PanelToggle"),
        "the panel toggle leads the document tabs"
    );
    assert!(probe.holds("CaretReadout"), "a script is current");

    assert!(probe.middle_click(&tab(alpha), 20), "middle-click a tab");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds(&tab(alpha)), "middle-click closed it");

    probe.key("KeyT", true, true, 20);
    assert!(probe.holds(&tab(alpha)), "Ctrl+Shift+T opened it again");

    probe.key("Tab", true, false, 20);
    assert!(
        probe.holds(VIEWPORT_FRAME),
        "Ctrl+Tab wrapped round to the World"
    );
    assert!(!probe.holds("CaretReadout"));
    probe.key("Tab", true, false, 20);
    assert!(probe.holds("CaretReadout"), "and on to Beta");
    probe.key("Tab", true, true, 20);
    assert!(probe.holds(VIEWPORT_FRAME), "Ctrl+Shift+Tab steps back");
    probe.key("PageDown", true, false, 20);
    assert!(probe.holds("ScriptEditor"), "Ctrl+PageDown steps on");

    let world = probe.rect("Tab_workspace").unwrap();
    let last = probe.rect(&tab(alpha)).unwrap();
    drag(
        &mut probe,
        centre(world),
        (last[0] + last[2] - 4.0, last[1] + last[3] / 2.0),
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let world = probe.rect("Tab_workspace").unwrap();
    let alpha_rect = probe.rect(&tab(alpha)).unwrap();
    let beta_rect = probe.rect(&tab(beta)).unwrap();
    assert!(
        world[0] > alpha_rect[0] && world[0] > beta_rect[0],
        "the World moved to the end of its row: {world:?} {alpha_rect:?} {beta_rect:?}"
    );
    assert_eq!(
        named_like(&probe, "DocumentGroup_").len(),
        1,
        "a reorder makes no new group"
    );
}

#[test]
fn script_tab_dragged_to_edge_splits_beside_world() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, ids) = mount("doc-tabs-split", &["Alpha"], false);
    let alpha = ids[0];
    let before = probe
        .rect("DocumentHost_g1")
        .expect("the document group's content");

    let from = centre(probe.rect(&tab(alpha)).unwrap());
    lift(
        &mut probe,
        from,
        (before[0] + before[2] - 20.0, before[1] + before[3] / 2.0),
    );
    assert!(probe.holds("DockPreview"), "the drop is previewed");
    assert!(probe.holds("DocCompass_right"), "over the group's compass");
    probe.mouse_up(40);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert_eq!(
        named_like(&probe, "DocumentGroup_").len(),
        2,
        "the script has a group of its own"
    );
    let view = hole(&probe);
    let editor = probe
        .rect("ScriptEditor")
        .expect("the script shows beside the World");
    assert!(
        view[0] + view[2] <= editor[0],
        "the World on the left, the script on the right: {view:?} {editor:?}"
    );
    assert!(view[2] < before[2] * 0.7, "the 3D view gave up room");
    assert!(
        probe.holds("CaretReadout"),
        "the moved script has the focus"
    );

    assert!(probe.press("Tab_workspace", 20));
    assert!(!probe.holds("CaretReadout"), "the World is current");
    assert!(probe.holds("ScriptEditor"), "the script is still in view");
    let text = probe.rect("CodeSurface").expect("the script's text");
    probe.mouse_down((text[0] + 80.0, text[1] + 20.0), 2);
    probe.mouse_up(20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("CaretReadout"),
        "the script took the focus back"
    );

    let splitter = named_like(&probe, "DocSplitter_");
    assert_eq!(splitter.len(), 1, "one splitter between the groups");
    let grab = centre(probe.rect(&splitter[0]).unwrap());
    let width = hole(&probe)[2];
    drag(&mut probe, grab, (grab.0 - 120.0, grab.1));
    assert!(
        (hole(&probe)[2] - (width - 120.0)).abs() < 6.0,
        "the 3D view narrowed with the splitter: {} -> {}",
        width,
        hole(&probe)[2]
    );

    assert!(probe.press(&format!("TabClose_script-{alpha}"), 40));
    assert_eq!(named_like(&probe, "DocumentGroup_").len(), 1);
    assert!(
        (hole(&probe)[2] - before[2]).abs() < 2.0,
        "and the World has the whole area back"
    );
}

#[test]
fn world_tab_splits_off_and_never_floats() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _ids) = mount("doc-tabs-world", &["Alpha"], false);
    let area = probe.rect("DocumentHost_g1").unwrap();

    let left = probe.rect("LeftDock").expect("the left dock");
    let from = centre(probe.rect("Tab_workspace").unwrap());
    drag(&mut probe, from, centre(left));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        named_like(&probe, "DocumentWindow_").is_empty(),
        "the World does not float"
    );

    let from = centre(probe.rect("Tab_workspace").unwrap());
    drag(&mut probe, from, (area[0] + 20.0, area[1] + area[3] / 2.0));
    assert_eq!(named_like(&probe, "DocumentGroup_").len(), 2);
    let view = hole(&probe);
    let editor = probe.rect("ScriptEditor").expect("the script is in view");
    assert!(view[0] + view[2] <= editor[0], "{view:?} {editor:?}");
    assert!(
        !probe.holds("CaretReadout"),
        "the World came with the focus"
    );
}

#[test]
fn script_tab_floats_in_window_and_docks_back() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, ids) = mount("doc-tabs-float", &["Alpha", "Beta"], false);
    let alpha = ids[0];

    let left = probe.rect("LeftDock").expect("the left dock");
    let from = centre(probe.rect(&tab(alpha)).unwrap());
    drag(&mut probe, from, centre(left));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let windows = named_like(&probe, "DocumentWindow_");
    assert_eq!(windows.len(), 1, "the script floats in a window");
    let window = probe.rect(&windows[0]).unwrap();
    assert!(
        window[0] >= 0.0 && window[0] + window[2] <= 1600.0,
        "a window made by a drop starts on screen: {window:?}"
    );
    let editors: Vec<[f32; 4]> = probe
        .elements
        .iter()
        .filter(|(name, _)| name == "ScriptEditor")
        .map(|(_, rect)| *rect)
        .collect();
    assert_eq!(editors.len(), 2, "one editor per script in view");
    assert!(
        editors.iter().any(|editor| editor[0] >= window[0]
            && editor[1] > window[1]
            && editor[0] + editor[2] <= window[0] + window[2] + 1.0),
        "one inside the window: {window:?} {editors:?}"
    );

    let id = windows[0].trim_start_matches("DocumentWindow_").to_owned();
    let bar = probe
        .rect(&format!("FloatDrag_{id}"))
        .expect("the window's bar");
    drag(
        &mut probe,
        centre(bar),
        (centre(bar).0 + 80.0, centre(bar).1 + 40.0),
    );
    let moved = probe.rect(&windows[0]).unwrap();
    assert!(
        (moved[0] - window[0] - 80.0).abs() < 2.0 && (moved[1] - window[1] - 40.0).abs() < 2.0,
        "the window followed its bar: {window:?} -> {moved:?}"
    );

    assert!(probe.press(&format!("FloatDock_{id}"), 40));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        named_like(&probe, "DocumentWindow_").is_empty(),
        "docked again"
    );
    assert!(probe.holds(&tab(alpha)), "with its tab");
    assert_eq!(named_like(&probe, "DocumentGroup_").len(), 1);
}

#[test]
fn tab_menu_closes_others_and_splits_down() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, ids) = mount("doc-tabs-menu", &["Alpha", "Beta", "Gamma"], false);
    let (alpha, beta, gamma) = (ids[0], ids[1], ids[2]);

    assert!(probe.right_click(&tab(beta), 10));
    assert!(probe.holds("MenuEntry_doc-tab-close-others"));
    assert!(probe.press("MenuEntry_doc-tab-close-others", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds(&tab(alpha)) && !probe.holds(&tab(gamma)));
    assert!(probe.holds(&tab(beta)), "the tab asked about stays");
    assert!(probe.holds("Tab_workspace"), "and so does the World");

    assert!(probe.right_click(&tab(beta), 10));
    assert!(probe.press("MenuEntry_doc-tab-split-down", 40));
    assert_eq!(named_like(&probe, "DocumentGroup_").len(), 2);
    let view = hole(&probe);
    let editor = probe.rect("ScriptEditor").expect("the script is in view");
    assert!(
        view[1] + view[3] <= editor[1],
        "the script below the World: {view:?} {editor:?}"
    );

    assert!(probe.right_click(&tab(beta), 10));
    assert!(probe.press("MenuEntry_doc-tab-float", 40));
    assert_eq!(
        named_like(&probe, "DocumentWindow_").len(),
        1,
        "moved to a window"
    );
    assert_eq!(named_like(&probe, "DocumentGroup_").len(), 1);
}

#[test]
fn script_tab_close_button_preserves_hover_position() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, ids) = mount("doc-tabs-close-hover", &["Alpha", "Beta"], false);
    let (alpha, beta) = (ids[0], ids[1]);
    let close = format!("TabClose_script-{alpha}");

    assert!(
        probe.shown(&close),
        "a tab that is not open shows its close"
    );
    assert!(probe.shown(&format!("TabClose_script-{beta}")));
    assert!(!probe.holds("TabClose_workspace"), "the World has none");

    // Reaching from the tab onto its close takes the pointer from the tab;
    // the close must stay put rather than hide and come back every frame.
    let body = probe.rect(&tab(alpha)).unwrap();
    probe.mouse_move((body[0] + 12.0, body[1] + body[3] / 2.0), 6);
    let target = centre(probe.rect(&close).unwrap());
    probe.mouse_move(target, 1);
    for frame in 0..12 {
        probe.step(1);
        assert!(
            probe.shown(&close),
            "the close hid under the pointer on frame {frame}"
        );
    }
    probe.mouse_down(target, 2);
    probe.mouse_up(20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds(&tab(alpha)),
        "one click on the close closed the tab"
    );
    assert!(probe.holds(&tab(beta)));

    // An unsaved tab shows its dot in the close's place, and the close only
    // under the pointer: the same reach must not flicker it either.
    let close = format!("TabClose_script-{beta}");
    probe.type_text("-- edit\n", 10);
    assert!(probe.shown("Unsaved"), "the unsaved tab shows its dot");
    assert!(!probe.shown(&close), "in place of its close");
    let body = probe.rect(&tab(beta)).unwrap();
    probe.mouse_move((body[0] + 12.0, body[1] + body[3] / 2.0), 6);
    assert!(probe.shown(&close), "pointing at the tab brings the close");
    let target = centre(probe.rect(&close).unwrap());
    probe.mouse_move(target, 1);
    for frame in 0..12 {
        probe.step(1);
        assert!(
            probe.shown(&close),
            "the close hid under the pointer on frame {frame}"
        );
    }
}

#[test]
fn escape_cancels_document_tab_drag() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, ids) = mount("doc-tabs-escape", &["Alpha"], false);
    let area = probe.rect("DocumentHost_g1").unwrap();
    let from = centre(probe.rect(&tab(ids[0])).unwrap());
    lift(
        &mut probe,
        from,
        (area[0] + area[2] - 20.0, area[1] + area[3] / 2.0),
    );
    assert!(probe.holds("DockPreview"));
    probe.key("Escape", false, false, 5);
    probe.mouse_up(20);
    assert_eq!(
        named_like(&probe, "DocumentGroup_").len(),
        1,
        "nothing moved"
    );
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn document_tabs_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the document tab captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe, ids) = mount("doc-tabs-capture", &["Alpha", "Beta", "Gamma"], true);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..3 {
            probe.step(2);
            probe.capture();
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    probe.type_text("-- edit\n", 10);
    shoot(&mut probe, "doctabs-00-row.png");
    let hovered = probe.rect(&tab(ids[0])).unwrap();
    probe.hover(&tab(ids[0]), centre(hovered), 10);
    shoot(&mut probe, "doctabs-01-hover.png");

    let area = probe.rect("DocumentHost_g1").unwrap();
    let from = centre(probe.rect(&tab(ids[1])).unwrap());
    lift(
        &mut probe,
        from,
        (area[0] + area[2] - 30.0, area[1] + area[3] / 2.0),
    );
    shoot(&mut probe, "doctabs-02-dragging-right.png");
    probe.mouse_up(40);
    host.invoke("document.select", &json!({ "ids": [] })).ok();
    assert!(probe.press("Tab_workspace", 30));
    shoot(&mut probe, "doctabs-03-split-world-focused.png");
    let text = probe.rect("CodeSurface").unwrap();
    probe.mouse_down((text[0] + 80.0, text[1] + 20.0), 2);
    probe.mouse_up(30);
    shoot(&mut probe, "doctabs-04-split-script-focused.png");

    let left = probe.rect("LeftDock").unwrap();
    let from = centre(probe.rect(&tab(ids[2])).unwrap());
    lift(&mut probe, from, centre(left));
    shoot(&mut probe, "doctabs-05-dragging-out.png");
    probe.mouse_up(40);
    shoot(&mut probe, "doctabs-06-floating.png");

    assert!(probe.right_click(&tab(ids[0]), 10));
    shoot(&mut probe, "doctabs-07-menu.png");
    probe.key("Escape", false, false, 10);
}

#[test]
fn document_layout_operations_preserve_snapshots() {
    super::tasks::run_feature_spec(
        include_str!("document_layout_feature.astra"),
        "document_layout_feature",
    );
}
