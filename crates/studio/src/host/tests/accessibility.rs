use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;
use asterune_game_core::gui::access::{AccessibleRole, Expanded};

use super::*;

fn mount(name: &str) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(scratch_project(name));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

#[test]
fn every_control_in_main_window_has_name_and_role() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, probe) = mount("access-main");
    let tree = probe.accessibility();
    assert!(
        tree.nodes.len() > 40,
        "the tree holds Studio: {} nodes",
        tree.nodes.len()
    );
    let missing = tree.unnamed_controls();
    assert!(missing.is_empty(), "controls with no name: {missing:#?}");

    let settings = tree.named("SettingsButton").expect("the settings button");
    assert_eq!(
        (settings.role, settings.name.as_str()),
        (AccessibleRole::Button, "Settings")
    );
    let viewport = tree
        .nodes
        .iter()
        .find(|node| node.role == AccessibleRole::Region && node.name == "Viewport")
        .expect("the viewport is a named region");
    assert!(
        !viewport.description.is_empty(),
        "it says how to fly: {viewport:?}"
    );
    for landmark in ["Ribbon", "TitleBar"] {
        let node = tree.named(landmark).expect(landmark);
        assert_eq!(node.role, AccessibleRole::Region, "{landmark}");
        assert!(!node.name.is_empty(), "{landmark} has a name");
    }
    let explorer = tree
        .nodes
        .iter()
        .find(|node| node.role == AccessibleRole::Tree)
        .expect("the Explorer tree");
    assert_eq!(explorer.name, "Explorer");
    let rows: Vec<_> = explorer
        .children
        .iter()
        .map(|&at| &tree.nodes[at])
        .filter(|node| node.role == AccessibleRole::TreeItem)
        .collect();
    assert!(!rows.is_empty(), "the tree has rows");
    assert!(
        rows.iter().any(|row| row.expanded != Expanded::None),
        "a row with children says whether it is open: {rows:#?}"
    );
    assert!(
        rows.iter().all(|row| !row.name.is_empty()),
        "every row is named"
    );
    let tab = tree
        .nodes
        .iter()
        .find(|node| node.role == AccessibleRole::Tab && node.selected)
        .expect("a shown dock tab");
    let list = tab.parent.map(|at| &tree.nodes[at]).expect("in a list");
    assert_eq!(list.role, AccessibleRole::TabList);

    let json = probe.accessibility_json();
    assert_eq!(
        json["role"], "Group",
        "the screen is the root: {}",
        json["role"]
    );
    assert!(
        json["children"]
            .as_array()
            .is_some_and(|children| !children.is_empty())
    );
}

#[test]
fn every_settings_page_names_controls() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("access-settings");
    assert!(probe.press("SettingsButton", 30), "Settings opens");
    let sheet = probe.accessibility();
    let dialog = sheet
        .nodes
        .iter()
        .find(|node| node.role == AccessibleRole::Dialog)
        .expect("Settings is a dialog");
    assert!(!dialog.name.is_empty(), "the dialog has a name: {dialog:?}");
    let pages: Vec<String> = sheet
        .nodes
        .iter()
        .filter(|node| node.element.starts_with("Rail_"))
        .map(|node| node.element.clone())
        .collect();
    assert!(pages.len() > 5, "the rail lists the pages: {pages:?}");
    let mut missing = Vec::new();
    for page in &pages {
        probe.press(page, 16);
        let tree = probe.accessibility();
        assert!(
            tree.named(page).is_some_and(|node| node.selected),
            "{page} says it is the one shown"
        );
        missing.extend(
            tree.unnamed_controls()
                .into_iter()
                .map(|control| format!("{page}: {control}")),
        );
        if page == "Rail_accessibility" {
            let status = tree
                .named("Fact_accessibility.screenReader")
                .expect("the page says whether a screen reader listens");
            assert_eq!(status.name, "None running", "no reader in a test");
        }
    }
    missing.dedup();
    assert!(missing.is_empty(), "controls with no name: {missing:#?}");
}

#[test]
fn every_theme_keeps_contrast() {
    super::tasks::run_feature_spec(include_str!("contrast_feature.astra"), "contrast_feature");
}

#[test]
fn controls_share_one_edge() {
    super::tasks::run_feature_spec(
        include_str!("control_edges_feature.astra"),
        "control_edges_feature",
    );
}

#[test]
fn default_focus_ring_shows_on_black_and_on_white() {
    fn luminance([r, g, b]: [f32; 3]) -> f32 {
        let linear = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }
    let ring = luminance(asterune_game_core::instance::FOCUS_RING_COLOR);
    let on_black = (ring + 0.05) / 0.05;
    let on_white = 1.05 / (ring + 0.05);
    assert!(
        on_black >= 3.0 && on_white >= 3.0,
        "{on_black:.2}:1 on black, {on_white:.2}:1 on white"
    );
}

#[test]
fn keyboard_reaches_every_control_in_main_window() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("reach-main");
    assert!(probe.focus_stops().len() > 20, "Studio has stops");
    let (problems, rested) = crate::test_support::keyboard_reach(&mut probe, None);
    assert!(problems.is_empty(), "{problems:#?}");
    assert!(rested > 20, "Tab walks the window: {rested} stops");
}

#[test]
fn settings_sheet_traps_focus_and_reaches_all_controls() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("reach-settings");
    assert!(probe.press("SettingsButton", 30), "Settings opens");
    let trap = probe
        .focus_stops()
        .iter()
        .find_map(|stop| stop.trap)
        .expect("Settings is a trap");
    let pages: Vec<String> = probe
        .accessibility()
        .nodes
        .iter()
        .filter(|node| node.element.starts_with("Rail_"))
        .map(|node| node.element.clone())
        .collect();
    let mut problems = Vec::new();
    for page in &pages {
        probe.press(page, 16);
        let (found, rested) = crate::test_support::keyboard_reach(&mut probe, Some(trap));
        assert!(
            rested > 3,
            "{page}: Tab walks the page, the rail and the search ({rested})"
        );
        problems.extend(
            found
                .into_iter()
                .map(|problem| format!("{page}: {problem}")),
        );
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn screen_reader_sets_slider_and_types_into_field() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("access-set-value");
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_camera", 20));
    let node = probe.accessibility();
    let slider = node.named("Slider_camera.speed").expect("the speed slider");
    let (min, max) = slider.range.expect("it says its range");
    let wanted = min + (max - min) * 0.75;
    assert!(probe.reader_set_value("Slider_camera.speed", wanted, 8));
    let speed = asterune_studio_services::settings::resolved()["camera.speed"]
        .as_f64()
        .unwrap();
    assert!(
        (speed - wanted).abs() <= (max - min) * 0.02,
        "the speed is {speed}, asked {wanted}"
    );
    let said = probe.accessibility();
    let value = said
        .named("Slider_camera.speed")
        .and_then(|node| node.value)
        .unwrap();
    assert!(
        (value - speed).abs() < 1e-6,
        "it says the value it took: {value} vs {speed}"
    );

    assert!(probe.reader_set_text("SettingsSearchBox", "autosave", 8));
    assert_eq!(
        probe.content("SettingsSearchBox").as_deref(),
        Some("autosave")
    );
    assert_eq!(probe.keyboard_focus().as_deref(), Some("SettingsSearchBox"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn screen_reader_reads_whole_script_and_moves_caret() {
    let _process = asterune_engine::GpuLease::acquire();
    let source = "local a = 1\nprint(a)\n";
    let (_host, mut probe, _id) = super::editor::open_script("access-editor-text", source, false);
    let quiet = probe.accessibility();
    let surface = quiet.named("CodeSurface").expect("the code surface");
    assert_eq!(
        surface.text, None,
        "no reader: the script is not copied out"
    );

    probe.set_screen_reader(true, 12);
    let tree = probe.accessibility();
    let surface = tree.named("CodeSurface").expect("the code surface");
    assert_eq!(surface.role, AccessibleRole::TextInput);
    assert_eq!(
        surface.text.as_deref(),
        Some(source),
        "a reader gets the whole script"
    );
    assert_eq!(surface.caret, Some((0, 0)), "the caret starts at the top");

    assert!(probe.reader_place_caret("CodeSurface", 12, 12));
    let tree = probe.accessibility();
    let surface = tree.named("CodeSurface").unwrap();
    assert_eq!(
        surface.caret,
        Some((12, 12)),
        "the caret followed the reader"
    );
    assert!(
        tree.named("CodeSurface").unwrap().description.contains('2'),
        "and the line it says is the second: {:?}",
        surface.description
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
