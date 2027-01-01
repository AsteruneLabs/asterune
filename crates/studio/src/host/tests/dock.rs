use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::{settings, test_support};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Scratch")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount(tag: &str, capture: bool) -> (Rc<StudioHost>, ShellProbe) {
    mount_project(scratch_project(tag), capture)
}

fn mount_project(project: StudioProject, capture: bool) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    (host, probe)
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
    probe.mouse_up(30);
}

fn laid_out(probe: &ShellProbe, area: [f32; 4]) -> Vec<String> {
    let mut found: Vec<String> = probe
        .elements
        .iter()
        .filter(|(name, rect)| {
            !matches!(name.as_str(), "DockTabBar" | "DockTabMark")
                && rect[2] > 0.0
                && rect[3] > 0.0
                && rect[0] >= area[0] - 1.0
                && rect[1] >= area[1] - 1.0
                && rect[0] + rect[2] <= area[0] + area[2] + 1.0
                && rect[1] + rect[3] <= area[1] + area[3] + 1.0
        })
        .map(|(name, rect)| format!("{name} {:?}", rect.map(|side| side.round() as i32)))
        .collect();
    found.sort();
    found
}

fn moved_after_opening(host: &StudioHost, probe: &mut ShellProbe, panel: &str) -> Vec<String> {
    host.mcp_call(
        "commands",
        &serde_json::json!({ "action": "run", "id": "layout.reveal", "target": panel }),
    )
    .unwrap_or_else(|error| panic!("show {panel}: {error:?}"));
    probe.step(1);
    let area = probe
        .rect(&format!("DockPanel_{panel}"))
        .unwrap_or_else(|| panic!("{panel} is open in the frame it is asked for"));
    assert_eq!(
        probe.opacity(&format!("DockPanel_{panel}")),
        Some(1.0),
        "{panel} takes over from the panel before it without a fade"
    );
    let first = laid_out(probe, area);
    probe.step(30);
    let settled = laid_out(probe, area);
    let missing = settled.iter().filter(|line| !first.contains(line));
    let gone = first.iter().filter(|line| !settled.contains(line));
    missing
        .map(|line| format!("{panel}: + {line}"))
        .chain(gone.map(|line| format!("{panel}: - {line}")))
        .collect()
}

#[test]
fn panels_open_at_final_layout() {
    let _process = asterune_engine::GpuLease::acquire();
    let mut moved = Vec::new();
    for (width, height) in [(1600, 900), (1100, 700)] {
        let project = scratch_project(&format!("dock-first-frame-{width}"));
        crate::home::projects::make_rust(project.root()).expect("make it a Rust game");
        let (host, mut probe) = mount_project(project, false);
        probe.resize(width, height, 20);
        for panel in [
            "Problems",
            "Find",
            "Tests",
            "Debugger",
            "Profiler",
            "Network",
            "Devices",
            "Bakes",
            "Image",
            "TextureGraph",
            "Output",
            "Animation",
            "Assets",
            "Terrain",
            "Rig",
            "Tools",
            "Properties",
        ] {
            for line in moved_after_opening(&host, &mut probe, panel) {
                moved.push(format!("{width} {line}"));
            }
        }
    }
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

#[test]
#[ignore]
fn dock_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the dock captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-capture", true);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    shoot(&mut probe, "dock-00-standard.png");

    let tab = probe.rect("Tab_Tools").expect("the Tools tab");
    let hole = probe.rect("EngineViewport").expect("the viewport");
    lift(
        &mut probe,
        centre(tab),
        (hole[0] + 60.0, hole[1] + hole[3] / 2.0),
    );
    shoot(&mut probe, "dock-01-dragging-left-of-view.png");
    probe.mouse_up(3);
    shoot(&mut probe, "dock-02-drop-frame3.png");
    probe.step(4);
    shoot(&mut probe, "dock-03-drop-frame7.png");
    probe.step(30);
    shoot(&mut probe, "dock-04-dropped.png");

    let tab = probe.rect("Tab_Output").expect("the Output tab");
    let left = probe.rect("LeftDock").expect("the left dock");
    lift(
        &mut probe,
        centre(tab),
        (left[0] + left[2] - 30.0, left[1] + 18.0),
    );
    shoot(&mut probe, "dock-05-into-tab-row.png");
    probe.key("Escape", false, false, 5);
    probe.mouse_up(20);

    lift(
        &mut probe,
        centre(tab),
        (hole[0] + hole[2] / 2.0, hole[1] + hole[3] / 2.0),
    );
    shoot(&mut probe, "dock-06-floating-preview.png");
    probe.mouse_up(40);
    shoot(&mut probe, "dock-07-floating.png");

    let window = probe
        .elements
        .iter()
        .find(|(name, _)| name.starts_with("FloatDrag_"))
        .map(|(name, rect)| (name.clone(), *rect))
        .expect("the floating window's bar");
    let right = probe.rect("RightDock").expect("the right dock");
    lift(
        &mut probe,
        centre(window.1),
        (right[0] + right[2] / 2.0, right[1] + right[3] / 2.0),
    );
    shoot(&mut probe, "dock-08-window-over-compass.png");
    probe.key("Escape", false, false, 5);
    probe.mouse_up(30);

    assert!(probe.press("PanelToggle", 6));
    shoot(&mut probe, "dock-09-focus-frame6.png");
    probe.step(30);
    shoot(&mut probe, "dock-10-focus.png");
    assert!(probe.press("PanelToggle", 40));

    for preset in ["wide", "scripting", "animation", "profiling"] {
        probe.press("Tab_View", 10);
        probe.press("Ribbon_layouts", 10);
        probe.press(&format!("MenuEntry_dock-preset-{preset}"), 40);
        shoot(&mut probe, &format!("dock-11-preset-{preset}.png"));
    }
    probe.press("Tab_View", 10);
    probe.press("Ribbon_layouts", 10);
    shoot(&mut probe, "dock-12-layouts-menu.png");
    probe.press("MenuEntry_dock-reset", 40);
    probe.right_click("Tab_Explorer", 10);
    shoot(&mut probe, "dock-13-tab-menu.png");
    probe.key("Escape", false, false, 10);

    let find = probe.rect("Tab_Find").expect("the folded Find tab");
    probe.hover("Tab_Find", centre(find), 20);
    shoot(&mut probe, "dock-14-compact-tab-hint.png");
    probe.unhover("Tab_Find", 10);

    probe.press("Tab_View", 10);
    probe.press("Ribbon_layouts", 10);
    probe.press("MenuEntry_dock-save", 20);
    shoot(&mut probe, "dock-15-save-layout.png");
    probe.key("Escape", false, false, 10);

    assert!(probe.right_click("Tab_Properties", 10));
    probe.press("MenuEntry_dock-tab-close-group", 4);
    shoot(&mut probe, "dock-16-close-group-frame4.png");
    probe.step(30);
    shoot(&mut probe, "dock-17-closed-group.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

const DOCK_MARGIN: f32 = 6.0;

fn named_like(probe: &ShellProbe, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = probe
        .elements
        .iter()
        .map(|(name, _)| name.clone())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.dedup();
    names
}

fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5
        && inner[1] >= outer[1] - 0.5
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

#[test]
fn dragging_tab_beside_view_creates_stack() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-split", false);
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let source = probe.rect("DockStack_tools").expect("the tools stack");
    let tab = probe.rect("Tab_Tools").expect("the Tools tab");

    lift(
        &mut probe,
        centre(tab),
        (hole[0] + 50.0, hole[1] + hole[3] / 2.0),
    );
    assert!(
        probe.holds("DockPreview"),
        "dock preview visible during drag"
    );
    assert!(probe.holds("DockChip"), "panel chip visible during drag");
    let preview = probe.rect("DockPreview").expect("the preview");
    assert!(
        preview[0] < hole[0] + 20.0 && preview[2] < hole[2] / 2.0,
        "dock preview must occupy viewport left edge: {preview:?} in {hole:?}"
    );
    probe.mouse_up(40);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("DockPreview") && !probe.holds("DockChip"),
        "drag indicators must be removed after drop"
    );

    let panel = probe
        .rect("DockPanel_Tools")
        .expect("Tools is still on show");
    let moved = probe.rect("EngineViewport").expect("the viewport");
    assert!(
        panel[0] + panel[2] <= moved[0],
        "Tools must be left of viewport: {panel:?} {moved:?}"
    );
    assert!(
        (panel[0] - hole[0]).abs() < 1.0,
        "Tools must start at the previous viewport edge"
    );
    assert!(
        probe
            .rect("DockStack_tools")
            .is_some_and(|rect| rect == source),
        "source stack position must remain unchanged"
    );
    assert!(
        probe.holds("DockPanel_Terrain"),
        "Terrain must become active in source stack"
    );
}

#[test]
fn dropping_tab_on_tab_row_joins_stack() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-join", false);
    let left = probe.rect("LeftDock").expect("the left dock");
    let tab = probe.rect("Tab_Output").expect("the Output tab");

    drag(
        &mut probe,
        centre(tab),
        (left[0] + left[2] - 20.0, left[1] + 18.0),
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let output = probe.rect("Tab_Output").expect("Output tab");
    assert!(
        inside(left, output),
        "Output tab must be within left dock: {output:?} in {left:?}"
    );
    let panel = probe.rect("DockPanel_Output").expect("Output panel");
    assert!(
        inside(left, panel),
        "Output panel must be within left dock: {panel:?} in {left:?}"
    );
    assert!(
        probe.holds("DockPanel_Problems"),
        "the next tab, Problems, must become active in source stack"
    );
}

#[test]
fn dragging_tab_reorders_tabs_in_stack() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-reorder", false);
    let output = probe.rect("Tab_Output").expect("Output");
    let find = probe.rect("Tab_Find").expect("Find");
    assert!(output[0] < find[0], "Output must initially precede Find");

    drag(
        &mut probe,
        centre(output),
        (find[0] + find[2] - 2.0, find[1] + find[3] / 2.0),
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let output = probe.rect("Tab_Output").expect("Output");
    let find = probe.rect("Tab_Find").expect("Find");
    assert!(
        output[0] > find[0],
        "Output must follow Find after reorder: {output:?} {find:?}"
    );
    assert!(probe.holds("DockPanel_Output"), "Output must remain active");
}

#[test]
fn floating_window_moves_resizes_and_redocks() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-float", false);
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let console = probe.rect("ConsoleDock").expect("the console");
    let tab = probe.rect("Tab_Output").expect("the Output tab");

    drag(&mut probe, centre(tab), centre(hole));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let windows = named_like(&probe, "FloatingDock_");
    assert_eq!(
        windows.len(),
        1,
        "expected one floating window: {windows:?}"
    );
    let id = windows[0].trim_start_matches("FloatingDock_").to_owned();
    let window = probe.rect(&windows[0]).expect("the window");
    let panel = probe.rect("DockPanel_Output").expect("Output panel");
    assert!(
        inside(window, panel),
        "Output panel must be within floating window"
    );

    let bar = probe
        .rect(&format!("FloatDrag_{id}"))
        .expect("the window's bar");
    drag(
        &mut probe,
        centre(bar),
        (centre(bar).0 - 120.0, centre(bar).1 + 40.0),
    );
    let moved = probe.rect(&windows[0]).expect("the window");
    assert_eq!(moved[0], window[0] - 120.0, "window horizontal position");
    assert_eq!(moved[1], window[1] + 40.0);
    assert_eq!(
        (moved[2], moved[3]),
        (window[2], window[3]),
        "window size must remain unchanged after moving"
    );

    let corner = probe
        .rect(&format!("FloatResize_corner_{id}"))
        .expect("the resize corner");
    drag(
        &mut probe,
        centre(corner),
        (centre(corner).0 + 60.0, centre(corner).1 + 30.0),
    );
    let grown = probe.rect(&windows[0]).expect("the window");
    assert_eq!(grown[2], moved[2] + 60.0, "window width after resize");
    assert_eq!(grown[3], moved[3] + 30.0, "window height after resize");
    assert_eq!(
        (grown[0], grown[1]),
        (moved[0], moved[1]),
        "window position must remain unchanged after corner resize"
    );

    assert!(
        probe.press(&format!("FloatDock_{id}"), 40),
        "floating window dock control"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        named_like(&probe, "FloatingDock_").is_empty(),
        "floating window must be removed after docking"
    );
    let tab = probe.rect("Tab_Output").expect("Output tab");
    assert!(
        inside(console, tab),
        "Output tab must return to console dock"
    );
}

#[test]
fn escape_cancels_tab_drag() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-escape", false);
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let tab = probe.rect("Tab_Explorer").expect("the Explorer tab");
    let before = probe.rect("LeftDock").expect("the left dock");

    lift(
        &mut probe,
        centre(tab),
        (hole[0] + hole[2] - 40.0, hole[1] + hole[3] / 2.0),
    );
    assert!(probe.holds("DockPreview"));
    probe.key("Escape", false, false, 5);
    probe.mouse_up(30);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        probe.rect("LeftDock"),
        Some(before),
        "left dock position must remain unchanged"
    );
    assert_eq!(probe.rect("EngineViewport"), Some(hole));
    let tab_after = probe.rect("Tab_Explorer").expect("the Explorer tab");
    assert!(
        inside(before, tab_after),
        "Explorer tab must remain in left dock"
    );
}

#[test]
fn dragging_tab_row_grip_moves_stack() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-stack", false);
    let grip = probe
        .rect("DockGrip_tools")
        .expect("the tools stack's free tab space");
    let edge = probe.rect("DockArea").expect("the dock area");

    lift(
        &mut probe,
        centre(grip),
        (edge[0] + 20.0, edge[1] + edge[3] / 2.0),
    );
    assert!(
        probe.holds("DockEdgeTile_left"),
        "edge drop target must be visible during drag"
    );
    probe.mouse_up(40);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let tools = probe.rect("DockPanel_Tools").expect("Tools");
    let explorer = probe.rect("DockPanel_Explorer").expect("Explorer");
    assert!(
        tools[0] + tools[2] <= explorer[0],
        "Tools stack must move left of Explorer: {tools:?} {explorer:?}"
    );
    for panel in ["Tab_Tools", "Tab_Terrain"] {
        let tab = probe.rect(panel).expect("stack tab");
        assert!(tab[0] < explorer[0], "{panel} must move with stack");
    }
}

#[test]
fn dragging_splitters_resizes_adjacent_regions() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-resize", false);
    let console = probe.rect("ConsoleDock").expect("the console");
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let splitter = probe.rect("ConsoleSplitter").expect("the console splitter");
    probe.drag(
        "ConsoleSplitter",
        centre(splitter),
        (centre(splitter).0, centre(splitter).1 - 150.0),
        10,
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let taller = probe.rect("ConsoleDock").expect("the console");
    assert_eq!(
        taller[3],
        console[3] + 150.0,
        "console height after splitter drag"
    );
    assert_eq!(
        probe.rect("EngineViewport").expect("the viewport")[3],
        hole[3] - 150.0,
        "viewport height after console resize"
    );

    let left = probe.rect("LeftDock").expect("the left dock");
    let splitter = probe.rect("LeftSplitter").expect("the left splitter");
    probe.drag(
        "LeftSplitter",
        centre(splitter),
        (centre(splitter).0 + 80.0, centre(splitter).1),
        10,
    );
    assert_eq!(
        probe.rect("LeftDock").expect("the left dock")[2],
        left[2] + 80.0,
        "left dock width after splitter drag"
    );
}

#[test]
fn panels_menu_reopens_closed_panel_in_previous_stack() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-close", false);
    let console = probe.rect("ConsoleDock").expect("the console");
    assert!(
        probe.press("TabClose_Output", 30),
        "Output tab close button must be selectable"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds("Tab_Output"), "Output is closed");
    assert!(
        probe.holds("DockPanel_Problems"),
        "the next tab, Problems, must become active after Output closes"
    );

    probe.press("Tab_View", 20);
    assert!(probe.press("Ribbon_panels", 20), "Panels menu must open");
    assert!(
        probe.holds("MenuEntry_dock-panel-output"),
        "Panels menu must list Output"
    );
    assert!(probe.press("MenuEntry_dock-panel-output", 30));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let tab = probe.rect("Tab_Output").expect("Output tab");
    assert!(
        inside(console, tab),
        "Output tab must return to console dock"
    );
    assert!(
        probe.holds("DockPanel_Output"),
        "Output panel must be active"
    );
}

#[test]
fn tab_menu_floats_panel_and_wide_preset_resets_layout() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-menus", false);
    assert!(
        probe.right_click("Tab_Explorer", 20),
        "Explorer tab menu must open"
    );
    assert!(
        probe.holds("MenuEntry_dock-tab-float"),
        "Explorer tab menu must contain Float"
    );
    assert!(probe.press("MenuEntry_dock-tab-float", 40));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let windows = named_like(&probe, "FloatingDock_");
    assert_eq!(
        windows.len(),
        1,
        "expected one floating window: {windows:?}"
    );
    let window = probe.rect(&windows[0]).expect("the window");
    let panel = probe.rect("DockPanel_Explorer").expect("the Explorer");
    assert!(inside(window, panel));

    probe.press("Tab_View", 20);
    assert!(probe.press("Ribbon_layouts", 20), "Layouts menu must open");
    assert!(
        probe.press("MenuEntry_dock-preset-wide", 40),
        "Wide preset must be selectable"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        named_like(&probe, "FloatingDock_").is_empty(),
        "Wide preset must clear floating windows"
    );
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let explorer = probe.rect("DockPanel_Explorer").expect("the Explorer");
    let properties = probe.rect("DockPanel_Properties").expect("the Properties");
    assert_eq!(hole[0], DOCK_MARGIN, "viewport left margin in Wide preset");
    assert!(
        explorer[0] > hole[0] + hole[2] && properties[0] > hole[0] + hole[2],
        "Explorer and Properties must be right of viewport"
    );
    assert!(
        explorer[1] + explorer[3] <= properties[1],
        "Explorer must be above Properties"
    );

    probe.press("Tab_View", 20);
    assert!(probe.press("Ribbon_layouts", 20));
    assert!(
        probe.press("MenuEntry_dock-reset", 40),
        "Reset layout menu entry"
    );
    assert!(probe.rect("LeftDock").is_some() && probe.rect("RightDock").is_some());
}

#[test]
fn layout_persists_across_shell_restart() {
    let path = asterune_testkit::scratch_path("studio-dock-layout").with_extension("json");
    let _ = std::fs::remove_file(&path);
    settings::pin_for_test(Some(path.clone()));
    let _process = asterune_engine::GpuLease::acquire();

    let (_host, mut probe) = mount("dock-persist", false);
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let tab = probe.rect("Tab_Properties").expect("the Properties tab");
    drag(
        &mut probe,
        centre(tab),
        (hole[0] + 50.0, hole[1] + hole[3] / 2.0),
    );
    let tab = probe.rect("Tab_Find").expect("the Find tab");
    drag(&mut probe, centre(tab), centre(hole));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let placed = probe
        .rect("DockPanel_Properties")
        .expect("Properties moved");
    let window = named_like(&probe, "FloatingDock_");
    assert_eq!(window.len(), 1, "Find must have one floating window");
    let floated = probe.rect(&window[0]).expect("the window");
    assert!(
        probe.step_until(5.0, |_| path.exists()),
        "debounced layout save did not write {}",
        path.display()
    );
    drop(probe);

    let saved = std::fs::read_to_string(&path).expect("saved layout file");
    assert!(
        saved.contains("workspace.layout"),
        "saved settings must contain workspace.layout: {saved}"
    );

    let (_host, probe) = mount("dock-persist-again", false);
    settings::pin_for_test(None);
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        probe.rect("DockPanel_Properties"),
        Some(placed),
        "Properties position must persist"
    );
    let window = named_like(&probe, "FloatingDock_");
    assert_eq!(window.len(), 1, "Find floating window must persist");
    assert_eq!(
        probe.rect(&window[0]),
        Some(floated),
        "Find window bounds must persist"
    );
    assert!(probe.holds("DockPanel_Find"));
}

#[test]
fn compass_target_docks_floating_window_into_stack() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-compass", false);
    assert!(probe.right_click("Tab_Output", 10));
    assert!(probe.press("MenuEntry_dock-tab-float", 40), "Output floats");
    let bar = probe
        .elements
        .iter()
        .find(|(name, _)| name.starts_with("FloatDrag_"))
        .map(|(_, rect)| *rect)
        .expect("the window's bar");
    let right = probe.rect("RightDock").expect("the right dock");
    let hole = probe.rect("EngineViewport").expect("the viewport");

    lift(
        &mut probe,
        centre(bar),
        (hole[0] + hole[2] / 2.0, hole[1] + 40.0),
    );
    assert!(
        !probe.holds("DockPreview") || probe.rect("DockPreview").is_some_and(|rect| rect[2] < 1.0),
        "open ground must not show a dock preview"
    );
    probe.mouse_move(centre(right), 20);
    let compass = probe
        .rect("DockCompass_center")
        .expect("center compass target");
    probe.mouse_move(centre(compass), 20);
    assert!(
        probe.holds("DockPreview"),
        "center compass target must show dock preview"
    );
    probe.mouse_up(40);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        named_like(&probe, "FloatingDock_").is_empty(),
        "floating window must be removed after docking"
    );
    let tab = probe.rect("Tab_Output").expect("Output");
    assert!(
        inside(right, tab),
        "Output tab must be within right dock: {tab:?} in {right:?}"
    );
}

#[test]
fn docking_during_focus_mode_restores_docked_panels() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-focus-drop", false);
    assert!(probe.right_click("Tab_Find", 10));
    assert!(probe.press("MenuEntry_dock-tab-float", 40), "Find floats");
    probe.key("KeyF", true, true, 40);
    let hole = probe.rect("EngineViewport").expect("the viewport");
    assert_eq!(
        hole[0], DOCK_MARGIN,
        "focus mode must expand viewport to left margin"
    );
    let tab = probe.rect("Tab_Find").expect("the floating Find tab");
    let area = probe.rect("DockArea").expect("the dock area");
    drag(
        &mut probe,
        centre(tab),
        (area[0] + area[2] - 12.0, area[1] + area[3] / 2.0),
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let find = probe.rect("DockPanel_Find").expect("Find is docked");
    assert!(
        find[0] > area[2] - 400.0,
        "Find must dock at right edge: {find:?}"
    );
    assert!(
        probe.rect("EngineViewport").expect("the viewport")[0] > DOCK_MARGIN,
        "docking must restore other docked panels"
    );
}

#[test]
fn saved_layout_can_be_restored_from_layouts_menu() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-saved", false);
    let hole = probe.rect("EngineViewport").expect("the viewport");
    let tab = probe.rect("Tab_Properties").expect("the Properties tab");
    drag(
        &mut probe,
        centre(tab),
        (hole[0] + 50.0, hole[1] + hole[3] / 2.0),
    );
    let arranged = probe
        .rect("DockPanel_Properties")
        .expect("Properties moved");

    probe.press("Tab_View", 10);
    assert!(probe.press("Ribbon_layouts", 20));
    assert!(
        probe.press("MenuEntry_dock-save", 20),
        "Save layout menu entry must open"
    );
    assert!(probe.holds("RenameDialog"), "Save layout dialog must open");
    assert!(
        probe.submit("RenameBox", "Sculpting", 30),
        "submitting layout name must succeed"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("RenameDialog"),
        "Save layout dialog must close"
    );

    probe.press("Tab_View", 10);
    assert!(probe.press("Ribbon_layouts", 20));
    assert!(
        probe.press("MenuEntry_dock-preset-default", 40),
        "Default preset must be selectable"
    );
    assert_ne!(probe.rect("DockPanel_Properties"), Some(arranged));

    probe.press("Tab_View", 10);
    assert!(probe.press("Ribbon_layouts", 20));
    assert!(
        probe
            .text_under("MenuEntry_dock-saved-1")
            .iter()
            .any(|text| text == "Sculpting"),
        "saved layout must appear by name in Layouts menu"
    );
    assert!(probe.press("MenuEntry_dock-saved-1", 40));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        probe.rect("DockPanel_Properties"),
        Some(arranged),
        "saved layout must restore Properties position"
    );
}

fn mount_with_layout(tag: &str, layout: serde_json::Value) -> ShellProbe {
    let path = asterune_testkit::scratch_path(&format!("studio-{tag}")).with_extension("json");
    std::fs::write(
        &path,
        serde_json::to_string(&serde_json::json!({ "workspace.layout": layout })).unwrap(),
    )
    .expect("write the settings");
    settings::pin_for_test(Some(path.clone()));
    let (_host, probe) = mount(tag, false);
    settings::pin_for_test(None);
    let _ = std::fs::remove_file(&path);
    probe
}

#[test]
fn invalid_saved_layout_is_normalized_or_replaced() {
    let _process = asterune_engine::GpuLease::acquire();

    let probe = mount_with_layout(
        "dock-mangled-no-document",
        serde_json::json!({
            "root": { "kind": "split", "axis": "x", "children": [
                { "kind": "stack", "panels": ["Explorer", "NotAPanel"] }
            ] }
        }),
    );
    assert!(
        probe.holds("LeftDock") && probe.holds("RightDock") && probe.holds("ConsoleDock"),
        "layout without document must use default docks"
    );

    let probe = mount_with_layout(
        "dock-mangled-doubles",
        serde_json::json!({
            "serial": "twelve",
            "root": { "kind": "split", "id": "a", "axis": "y", "sizes": [0, "wide", -40], "children": [
                { "kind": "document" },
                { "kind": "document" },
                { "kind": "stack", "id": "a", "panels": ["Output", "Output", "Explorer", 7], "active": "Nope" },
                { "kind": "split", "axis": "y", "children": [] }
            ] },
            "floating": [
                { "stack": { "kind": "stack", "panels": ["Explorer", "Find"] }, "x": 1e9, "y": -50, "w": 5, "h": 5 },
                "a window"
            ],
            "closed": { "Properties": { "stack": 4, "side": "diagonal" } }
        }),
    );
    let output = probe
        .rect("DockPanel_Output")
        .expect("normalized Output panel");
    let hole = probe.rect("EngineViewport").expect("one document");
    assert!(
        output[1] >= hole[1] + hole[3],
        "Output must be below viewport: {output:?} {hole:?}"
    );
    assert!(probe.holds("Tab_Explorer"), "Explorer must remain docked");
    let window = probe
        .elements
        .iter()
        .find(|(name, _)| name.starts_with("FloatingDock_"))
        .map(|(_, rect)| *rect)
        .expect("normalized Find floating window");
    assert!(
        window[0] < 1600.0 && window[1] >= 124.0 && window[2] >= 220.0 && window[3] >= 150.0,
        "floating window must have usable bounds: {window:?}"
    );
    assert!(
        !probe.holds("Tab_Properties"),
        "Properties must remain closed"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn layout_commands_preserve_snapshots_and_saved_preferences() {
    super::tasks::run_feature_spec(include_str!("layout_feature.astra"), "layout_feature");
}

#[test]
fn splitter_drag_does_not_reconcile_view() {
    let _process = asterune_engine::GpuLease::acquire();
    let config = crate::studio_assets::with_entry(
        config(),
        "Probe",
        r#"
local Astrux = require("@asterune/astrux")
local Splitter = require("@studio-internal/ui/Splitter")
local screen = script.Parent
local root = Astrux.createRoot(screen, "Splitter probe")
local moved = 0
root:render(Splitter.Splitter({
	Name = "ProbeSplitter",
	bare = true,
	axis = "x",
	Position = UDim2.fromOffset(100, 50),
	Size = UDim2.fromOffset(7, 100),
	onDrag = function(delta: number)
		moved += delta
	end,
}))
root.scope:connect(game:GetService("Time").Render, function()
	screen:SetAttribute("ProbeRenders", Astrux.renders())
	screen:SetAttribute("ProbeMovement", moved)
end)
"#,
    );
    let host = StudioHost::new(scratch_project("splitter-no-redraw"));
    let mut probe = shell::probe(&config, host, (1600, 900), 20, false).unwrap();
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
    let from = centre(probe.rect("ProbeSplitter").expect("the splitter mounted"));
    let renders = probe.counter("ProbeRenders");
    assert!(renders > 0.0);
    assert!(probe.drag("ProbeSplitter", from, (from.0 + 80.0, from.1), 5));
    assert_eq!(probe.counter("ProbeMovement"), 80.0);
    assert_eq!(probe.counter("ProbeRenders"), renders);
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
fn pinning_keeps_temporary_panels_open() {
    super::tasks::run_feature_spec(include_str!("panels_feature.astra"), "panels_feature");
}

// Resetting remounts panels mid-frame; a layout read must not act on a
// panel the reset took away.
#[test]
fn each_preset_applies_and_resets_cleanly() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("dock-presets", false);
    let standard: Vec<_> = [
        "LeftDock",
        "RightDock",
        "DockStack_tools",
        "ConsoleDock",
        "DockStack_assets",
    ]
    .into_iter()
    .map(|name| {
        probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} in the standard layout"))
    })
    .collect();
    for preset in ["wide", "scripting", "animation", "profiling"] {
        probe.press("Tab_View", 10);
        probe.press("Ribbon_layouts", 10);
        assert!(
            probe.press(&format!("MenuEntry_dock-preset-{preset}"), 40),
            "{preset}"
        );
        assert!(
            probe.holds("Tab_Properties"),
            "{preset} keeps the Inspector"
        );
        probe.press("Tab_View", 10);
        probe.press("Ribbon_layouts", 10);
        assert!(
            probe.press("MenuEntry_dock-reset", 40),
            "reset from {preset}"
        );
        assert!(
            probe.logs.is_empty(),
            "{preset} then reset logged: {:#?}",
            probe.logs
        );
        for (name, rect) in [
            "LeftDock",
            "RightDock",
            "DockStack_tools",
            "ConsoleDock",
            "DockStack_assets",
        ]
        .into_iter()
        .zip(&standard)
        {
            assert_eq!(
                probe.rect(name).as_ref(),
                Some(rect),
                "{name} back in place after {preset}"
            );
        }
    }
}

#[test]
fn closed_stack_restores_panel_beside_neighbor() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("dock-beside", false);
    let inspector = probe.rect("RightDock").expect("the Inspector's stack");
    let tools = probe.rect("DockStack_tools").expect("the tools stack");
    assert!(probe.press("TabClose_Properties", 30));
    assert!(probe.rect("RightDock").is_none(), "its stack goes with it");
    let alone = probe.rect("DockStack_tools").expect("the tools stack");
    assert!(
        alone[3] > tools[3],
        "the tools stack takes the room: {alone:?}"
    );
    host.mcp_call(
        "commands",
        &serde_json::json!({ "action": "run", "id": "layout.toggleProperties" }),
    )
    .expect("reopen the Inspector");
    probe.step(30);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        probe.rect("RightDock"),
        Some(inspector),
        "back over the tools"
    );
    assert_eq!(probe.rect("DockStack_tools"), Some(tools));
    assert!(probe.holds("DockPanel_Tools"), "the tools stay in front");
}
