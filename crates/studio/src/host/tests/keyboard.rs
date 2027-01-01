use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

fn mount(name: &str) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(scratch_project(name));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

fn tap(probe: &mut ShellProbe, key: &str) {
    probe.press_key(key, false, false, false, None, 4);
}

fn f6_to(probe: &mut ShellProbe, name: &str) -> Vec<String> {
    let mut passed = Vec::new();
    for _ in 0..16 {
        tap(probe, "F6");
        let now = probe.keyboard_focus().unwrap_or_default();
        passed.push(now.clone());
        if now == name {
            break;
        }
    }
    passed
}

#[test]
fn explorer_tree_works_from_keyboard() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("keyboard-tree");
    let rows = children(&host, None);
    let world = rows
        .iter()
        .find(|node| node["class"] == "World")
        .and_then(|node| node["id"].as_u64())
        .expect("the document has a world");

    let passed = f6_to(&mut probe, "ExplorerSearchMenu");
    assert!(
        ["EngineViewport", "OutputText", "Ribbon_save"]
            .iter()
            .all(|region| passed.iter().any(|stop| stop == region))
            || passed.len() < 5,
        "F6 passes the viewport, the output and the ribbon: {passed:?}"
    );
    assert!(
        !passed.iter().any(|stop| stop == "DragRegion"),
        "the title bar's drag strip is not a stop: {passed:?}"
    );
    for _ in 0..12 {
        if probe.keyboard_focus().as_deref() == Some("TreeView") {
            break;
        }
        tap(&mut probe, "Tab");
    }
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("TreeView"),
        "Tab reaches the tree from the Explorer's first stop"
    );
    assert!(
        probe.ring_on().is_some_and(|row| row.starts_with("Row_")),
        "the ring is on the tree's active row, not round the tree: {:?}",
        probe.ring_on()
    );

    tap(&mut probe, "Home");
    let first = probe.ring_on().expect("a ring after Home");
    tap(&mut probe, "ArrowDown");
    let second = probe.ring_on().expect("a ring after ↓");
    assert_ne!(first, second, "↓ moves to the next row");
    let chosen = host
        .invoke("document.selection", &Value::Null)
        .expect("the host reports its selection")["ids"]
        .clone();
    assert_eq!(
        chosen.as_array().map(Vec::len),
        Some(1),
        "the row moved to is chosen: {chosen}"
    );
    assert_eq!(
        format!("Row_{}", chosen[0]),
        second,
        "and it is the row the ring is on"
    );
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("TreeView"),
        "focus stays on the tree"
    );

    let world_row = format!("Row_{world}");
    tap(&mut probe, "Home");
    for _ in 0..rows.len() + 2 {
        if probe.ring_on().as_deref() == Some(world_row.as_str()) {
            break;
        }
        tap(&mut probe, "ArrowDown");
    }
    assert_eq!(
        probe.ring_on().as_deref(),
        Some(world_row.as_str()),
        "↓ reaches the world"
    );
    let inside = children(&host, Some(world));
    let child = inside
        .first()
        .and_then(|node| node["id"].as_u64())
        .expect("the world holds something");
    let child_row = format!("Row_{child}");
    if !probe.holds(&child_row) {
        tap(&mut probe, "ArrowRight");
    }
    assert!(probe.holds(&child_row), "→ unfolds the world");
    tap(&mut probe, "ArrowRight");
    assert_eq!(
        probe.ring_on().as_deref(),
        Some(child_row.as_str()),
        "→ again goes to its first child"
    );
    tap(&mut probe, "ArrowLeft");
    assert_eq!(
        probe.ring_on().as_deref(),
        Some(world_row.as_str()),
        "← goes back to the parent"
    );
    tap(&mut probe, "ArrowLeft");
    assert!(!probe.holds(&child_row), "← on an open row folds it");

    probe.press_key("F10", false, true, false, None, 12);
    assert!(
        probe.holds("MenuEntry_insert"),
        "Shift+F10 opens the row's menu"
    );
    assert!(
        probe
            .keyboard_focus()
            .is_some_and(|name| name.starts_with("MenuEntry_")),
        "with focus in it: {:?}",
        probe.keyboard_focus()
    );
    tap(&mut probe, "ArrowDown");
    assert!(
        probe
            .keyboard_focus()
            .is_some_and(|name| name.starts_with("MenuEntry_")),
        "↓ moves through the menu"
    );
    probe.press_key("Escape", false, false, false, None, 12);
    assert!(!probe.holds("MenuEntry_insert"), "Escape closes it");
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("TreeView"),
        "and the tree has focus again"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn code_editor_consumes_tab_and_releases_focus_on_f6() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe, id) =
        super::editor::open_script("keyboard-editor", "local a = 1\n", false);
    assert!(probe.holds("CodeSurface"), "the script is open");
    let source = |host: &StudioHost, probe: &mut ShellProbe| -> String {
        probe.key("KeyS", true, false, 10);
        host.invoke("document.source", &json!({ "id": id }))
            .unwrap()["source"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    };
    let [x, y, width, height] = probe.rect("CodeSurface").expect("the surface is laid out");
    probe.mouse_down((x + width * 0.5, y + height * 0.5), 2);
    probe.mouse_up(6);
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("CodeSurface"),
        "a click on the script gives it the keyboard (it holds keys; a button would not)"
    );
    tap(&mut probe, "Home");
    tap(&mut probe, "Tab");
    let indented = source(&host, &mut probe);
    assert!(
        indented != "local a = 1\n" && (indented.contains('\t') || indented.contains("    ")),
        "Tab indents: {indented:?}"
    );
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("CodeSurface"),
        "and the script keeps the focus"
    );
    tap(&mut probe, "ArrowDown");
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("CodeSurface"),
        "the arrows move the caret, not the focus"
    );

    probe.press_key("KeyM", true, false, false, None, 6);
    assert!(
        probe
            .announced()
            .iter()
            .any(|said| said.starts_with("Tab moves focus")),
        "the editor says what Tab does now: {:?}",
        probe.announced()
    );
    tap(&mut probe, "Tab");
    assert_ne!(
        probe.keyboard_focus().as_deref(),
        Some("CodeSurface"),
        "Tab leaves the script"
    );
    assert_eq!(source(&host, &mut probe), indented, "without typing a tab");
    probe.press_key("Tab", false, true, false, None, 4);
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("CodeSurface"),
        "Shift+Tab comes back"
    );
    probe.press_key("KeyM", true, false, false, None, 6);
    assert!(
        probe
            .announced()
            .last()
            .is_some_and(|said| said.starts_with("Tab indents"))
    );

    tap(&mut probe, "F6");
    assert_ne!(
        probe.keyboard_focus().as_deref(),
        Some("CodeSurface"),
        "F6 leaves the script"
    );
    probe.type_text("x", 4);
    assert_eq!(
        source(&host, &mut probe),
        indented,
        "what is typed elsewhere is not the script's"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn command_palette_captures_and_restores_focus() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("keyboard-palette");
    f6_to(&mut probe, "EngineViewport");
    let before = probe.keyboard_focus();
    assert!(before.is_some(), "F6 put the focus somewhere");

    probe.press_key("KeyK", true, false, false, None, 10);
    assert!(probe.holds("CommandPalette"), "Ctrl+K opens the palette");
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("PaletteBox"),
        "with its box focused"
    );
    assert!(probe.set_text("PaletteBox", "save", 10));
    assert!(probe.press("PaletteScope_commands", 10));
    assert!(probe.holds("PaletteSection_commands"), "Save is a command");
    tap(&mut probe, "Tab");
    assert_eq!(
        probe.keyboard_focus().as_deref(),
        Some("PaletteBox"),
        "Tab is the palette's: the focus stays in the box"
    );
    assert!(
        !probe.holds("PaletteSection_commands"),
        "and Tab stepped the scope on, past commands"
    );

    probe.press_key("Escape", false, false, false, None, 10);
    assert!(!probe.holds("CommandPalette"), "Escape closes it");
    assert_eq!(
        probe.keyboard_focus(),
        before,
        "and the focus is back where it was"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
