use asterune_engine::shell::VIEWPORT_FRAME;

use super::*;

const DOCK_MARGIN: f32 = 6.0;
const DOCK_TOP: f32 = 2.0;
const DOCK_GAP: f32 = 6.0;

const RIBBON_TRAY_TOP: f32 = 4.0;

const RIBBON_TRAY_HEIGHT: f32 = 72.0;

const RIBBON_TRAY_GAP: f32 = 6.0;

const RIBBON_TRAY_PAD: f32 = 5.0;

const RIBBON_PAD: f32 = 6.0;

const RIBBON_CAPTION_TOP: f32 = 5.0;

const RIBBON_ITEM_TOP: f32 = 19.0;

const RIBBON_ITEM_HEIGHT: f32 = 48.0;

#[test]
fn chrome_matches_tokens() {
    let _process = asterune_engine::GpuLease::acquire();
    const WIDTH: f32 = 1920.0;
    let host = StudioHost::new(scratch_project("chrome"));
    let probe = shell::probe(&config(), host, (WIDTH as u32, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let titlebar = probe.rect("TitleBar").expect("the header mounted");
    assert_eq!(titlebar[1], 0.0, "the header is at the window's top");
    assert_eq!(
        titlebar[3] as f64,
        asterune_engine::STUDIO_HEADER,
        "and is the height the engine seats macOS's traffic lights in"
    );

    let command = probe.rect("CommandBar").expect("the command bar mounted");
    assert_eq!(
        command[1], 0.0,
        "the tab row is in the header, not under it"
    );
    assert_eq!(command[3], titlebar[3]);
    let mark = probe.rect("HeaderMark").expect("the mark mounted");
    assert!(
        mark[0] + mark[2] < command[0],
        "the mark leads the row, and the tab row starts after it: {mark:?} {command:?}"
    );
    let caption = probe.rect("CaptionButtons");
    assert_eq!(caption.is_none(), cfg!(target_os = "macos"));
    let end = caption.map_or(WIDTH, |caption| caption[0]);
    assert!(
        command[0] + command[2] <= end,
        "and ends before the window's own controls: {command:?} {caption:?}"
    );
    let drag = probe.rect("DragRegion").expect("the drag region mounted");
    assert_eq!(
        drag,
        [0.0, 0.0, WIDTH, titlebar[3]],
        "the whole row moves the window"
    );

    let ribbon = probe.rect("Ribbon").expect("the ribbon mounted");
    assert_eq!(ribbon[1], 44.0, "the ribbon sits under the header");
    assert_eq!(ribbon[3], 80.0, "and is the compact 80px band");

    let home = probe.rect("Tab_Home").expect("the Home tab mounted");
    assert_eq!(
        home[3], 44.0,
        "a tab is the full height of the row it is in"
    );
    let mark = probe
        .rect("TabUnderline")
        .expect("the travelling underline mounted");
    assert_eq!(
        mark[1] + mark[3],
        ribbon[1],
        "and its underline ends where the ribbon starts"
    );

    let group = probe
        .rect("RibbonGroup_edit")
        .expect("the Edit group mounted");

    assert_eq!(
        (group[1], group[3]),
        (ribbon[1] + RIBBON_TRAY_TOP, RIBBON_TRAY_HEIGHT),
        "a group is a tray with the same margin above and below it"
    );
    assert_eq!(
        RIBBON_TRAY_TOP * 2.0 + RIBBON_TRAY_HEIGHT,
        ribbon[3],
        "the trays and their margins are the whole band"
    );
    assert!(probe.holds("RibbonTray"), "and it is drawn as a card");

    let paste = probe.rect("Ribbon_paste").expect("Paste mounted");
    assert_eq!(
        paste[3], RIBBON_ITEM_HEIGHT,
        "a large item is its key and its label"
    );
    assert_eq!(
        (paste[0], paste[1]),
        (group[0] + RIBBON_TRAY_PAD, group[1] + RIBBON_ITEM_TOP),
        "and starts at the tray's padding, under the caption"
    );
    let key = probe
        .rect("RibbonKey")
        .expect("a large item stands on a key");
    assert_eq!((key[2], key[3]), (28.0, 28.0), "a square key");

    let copy = probe.rect("Ribbon_copy").expect("Copy mounted");
    assert_eq!(
        copy[3], RIBBON_ITEM_HEIGHT,
        "with room to spare, every command is a key over its label"
    );
    assert_eq!(
        copy[0],
        paste[0] + paste[2],
        "one after another along the tray"
    );
    let last = probe.rect("RibbonGroup_arrange").expect("the last group");
    assert_eq!(
        last[0] + last[2],
        WIDTH - RIBBON_PAD,
        "and spare room widens the keys, so the band ends where the panels do"
    );

    let caption = probe
        .rect("GroupLabel_edit")
        .expect("a group is named along its top");
    assert_eq!(
        caption[1],
        group[1] + RIBBON_CAPTION_TOP,
        "as a card carries its title"
    );
    assert!(
        caption[1] + caption[3] < paste[1],
        "clear of the items below it"
    );

    let next = probe
        .rect("RibbonGroup_insert")
        .expect("the group after it");
    assert_eq!(
        next[0],
        group[0] + group[2] + RIBBON_TRAY_GAP,
        "trays stand a gap apart, with no line between them"
    );

    if !cfg!(target_os = "macos") {
        let (button, height, gap, margin) = if cfg!(windows) {
            (46.0, 44.0, 0.0, 0.0)
        } else {
            (24.0, 24.0, 10.0, 12.0)
        };
        let close = probe
            .rect("Caption_close")
            .expect("the close button mounted");
        assert_eq!(close[2], button);
        assert_eq!(close[3], height);
        assert_eq!(
            close[0] + close[2],
            WIDTH - margin,
            "close leads the cluster, one margin in from the right edge"
        );
        assert_eq!(
            close[1] + close[3] / 2.0,
            titlebar[3] / 2.0,
            "on the header's centre line"
        );
        let minimize = probe
            .rect("Caption_minimize")
            .expect("the minimize button mounted");
        assert_eq!(
            close[0] - (minimize[0] + minimize[2]),
            button + 2.0 * gap,
            "and minimize is two gaps and a maximize away from it"
        );
    }

    assert!(
        probe.rect("WindowEdge").is_none(),
        "the engine draws the window's hairline, with its corners"
    );

    assert!(
        probe.rect("Title").is_none(),
        "no second copy of the project's name"
    );

    let viewport = probe
        .rect(VIEWPORT_FRAME)
        .expect("the viewport hole mounted");
    assert!(
        viewport[2] > 0.0 && viewport[3] > 0.0,
        "the hole has an area"
    );
    assert_eq!(
        viewport[1],
        160.0 + DOCK_TOP,
        "the hole starts below the chrome and its island's tab strip"
    );
    let covers = probe
        .rect("HoleCorners")
        .expect("no clip can round the hole, so its island's corners are covered");
    assert_eq!(
        covers[1] + covers[3],
        viewport[1] + viewport[3],
        "at the foot of the scene"
    );
    assert!(
        probe.draws_over("HoleCorners", "DocumentGroup_g1"),
        "and drawn over the island"
    );
}

#[test]
fn ribbon_hint_shows_shortcut() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("ribbon-hint"));
    let mut probe =
        shell::probe(&config(), host, (1600, 900), 12, false).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.rect("RibbonHint").is_none(),
        "nothing is said until the pointer rests somewhere"
    );

    let cell = probe.rect("Ribbon_save").expect("Save mounted");
    assert!(probe.hover(
        "Ribbon_save",
        (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
        20
    ));
    let hint = probe.rect("RibbonHint").expect("the hint arrived");
    assert!(
        hint[1] >= 44.0 + 80.0,
        "under the band rather than inside it, which would move a row of buttons: {}",
        hint[1]
    );
    assert!(
        hint[0] >= 0.0 && hint[0] + hint[2] <= 1600.0,
        "and inside the window, however near an edge the cell is: {hint:?}"
    );
    let said = probe.text_under("RibbonHint");
    assert!(
        said.iter().any(|line| line == "Save"),
        "it names the command: {said:?}"
    );
    let shortcut = |key: &str| {
        if cfg!(target_os = "macos") {
            format!("⌘{key}")
        } else {
            format!("Ctrl+{key}")
        }
    };
    assert!(
        said.iter().any(|line| *line == shortcut("S")),
        "and the key that does the same thing: {said:?}"
    );

    assert!(probe.unhover("Ribbon_save", 12));
    assert!(
        probe.rect("RibbonHint").is_none(),
        "and it goes away with the pointer"
    );

    let cell = probe.rect("Ribbon_export").expect("Export mounted");
    assert!(probe.hover(
        "Ribbon_export",
        (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
        20
    ));
    assert!(
        probe.rect("RibbonHint").is_none(),
        "Export is its own explanation"
    );
    probe.unhover("Ribbon_export", 8);

    let cell = probe.rect("Tool_Axes").expect("the viewport bar mounted");
    assert!(probe.hover(
        "Tool_Axes",
        (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
        20
    ));
    assert!(
        probe.rect("CellHint").is_some(),
        "a glyph with no label under it says what it is"
    );
    let said = probe.text_under("CellHint");
    assert!(
        said.iter().any(|line| line == "Local or world axes"),
        "it names the control: {said:?}"
    );
    assert!(
        said.iter().any(|line| *line == shortcut("L")),
        "and carries a keycap, which only the shared bubble draws: {said:?}"
    );
    for name in ["RibbonHint", "CellHint"] {
        let cell = probe.rect(if name == "RibbonHint" {
            "Ribbon_save"
        } else {
            "Tool_Axes"
        });
        let cell = cell.expect("the control mounted");
        assert!(probe.hover(
            if name == "RibbonHint" {
                "Ribbon_save"
            } else {
                "Tool_Axes"
            },
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            16
        ));
        assert!(
            probe.rect("TooltipLabel").is_some(),
            "{name} is built out of the shared bubble's own parts"
        );
    }
}

#[test]
fn command_bar_clusters_separated() {
    let mut named = None;
    for size in [1600_u32, 1280, 1180, 1120, 1100] {
        let width = size as f32;
        let _process = asterune_engine::GpuLease::acquire();
        let host = StudioHost::new(scratch_project("clusters"));
        let probe = shell::probe(&config(), host, (size, 800), 12, false)
            .expect("mount the Studio interface");
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

        let left = probe.rect("Commands").expect("the left cluster mounted");
        let right = probe
            .rect("ProjectTools")
            .expect("the right cluster mounted");
        assert!(
            left[0] + left[2] <= right[0],
            "at {width} the clusters overlap: left ends {}, right starts {}",
            left[0] + left[2],
            right[0]
        );
        assert!(
            right[0] + right[2] <= width,
            "and the right one runs off the window at {width}"
        );

        let run = probe.rect("RunToggle").expect("Run mounted");
        assert!(
            run[0] >= right[0],
            "at {width} Run is pushed out of the cluster that holds it: {} < {}",
            run[0],
            right[0]
        );

        let name = probe.rect("DocumentName").expect("the name mounted")[2];
        let natural = *named.get_or_insert(name);
        assert!(
            name <= natural,
            "at {width} the short name is widened: {name} > {natural}"
        );

        if width >= 1120.0 {
            let tabs = probe.rect("Tabs").expect("the tab row mounted");
            assert!(
                tabs[0] + tabs[2] <= left[0] + left[2],
                "at {width} the last tab is clipped: the row ends {}, its room ends {}",
                tabs[0] + tabs[2],
                left[0] + left[2]
            );
        }
    }
}

#[test]
fn tabs_take_priority_over_long_project_name() {
    const NAME: &str = "The Long Expedition Across the Northern Glaciers, Second Attempt";
    let _process = asterune_engine::GpuLease::acquire();
    let project = StudioProject::create(asterune_testkit::scratch_path("studio-long-name"), NAME)
        .expect("create the project");
    let host = StudioHost::new(project);
    let probe =
        shell::probe(&config(), host, (1280, 800), 12, false).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let left = probe.rect("Commands").expect("the left cluster mounted");
    let tabs = probe.rect("Tabs").expect("the tab row mounted");
    assert!(
        tabs[0] + tabs[2] <= left[0] + left[2],
        "the last tab is clipped: the row ends {}, its room ends {}",
        tabs[0] + tabs[2],
        left[0] + left[2]
    );
    let name = probe.rect("DocumentName").expect("the name mounted");
    assert!(name[2] >= 64.0, "some of the name is kept: {name:?}");
    assert_eq!(probe.content("DocumentName").as_deref(), Some(NAME));
}

#[test]
fn wide_ribbon_scrolls() {
    const WIDTH: f32 = 480.0;
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("ribbon-scroll"));
    let mut probe = shell::probe(&config(), host, (WIDTH as u32, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let right = probe
        .rect("RibbonScrollRight")
        .expect("the band says there is more of it");
    assert!(
        probe.rect("RibbonScrollLeft").is_none(),
        "and nothing behind the start of it"
    );
    assert_eq!(
        right[0] + right[2],
        WIDTH - 8.0,
        "the chevron floats just inside the window's right edge"
    );
    assert!(
        probe.rect("RibbonIndicator").is_none(),
        "and no scrollbar: the round button is what says there is more"
    );

    let before = probe.rect("Ribbon_save").expect("Save mounted")[0];
    assert!(probe.press("RibbonScrollRight", 20));
    let after = probe.rect("Ribbon_save").expect("Save is still mounted")[0];
    assert!(
        after < before,
        "a press pages the band along: {before} -> {after}"
    );
    assert!(
        probe.rect("RibbonScrollLeft").is_some(),
        "and now there is something behind it"
    );

    assert!(probe.press("RibbonScrollLeft", 20));
    assert_eq!(
        probe.rect("Ribbon_save").expect("Save is still mounted")[0],
        before,
        "and paging back puts it where it was"
    );
    assert!(probe.rect("RibbonScrollLeft").is_none());

    for name in ["Ribbon_save", "Ribbon_undo", "Ribbon_select-all"] {
        let cell = probe.rect(name).unwrap_or_else(|| panic!("{name} mounted"));
        assert!(probe.hover(name, (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5), 16));
        let hint = probe
            .rect("RibbonHint")
            .unwrap_or_else(|| panic!("{name} has a keystroke, so it has a hint"));
        assert!(
            hint[0] >= 0.0 && hint[0] + hint[2] <= WIDTH,
            "{name}'s hint ran off the window: {hint:?}"
        );
        probe.unhover(name, 8);
    }

    assert!(probe.press("RibbonScrollRight", 20));
    assert!(probe.press("Tab_Model", 20), "the tab row has a Model tab");
    assert!(
        probe.rect("RibbonScrollLeft").is_none(),
        "a new tab opens at its start"
    );
}

#[test]
fn narrow_ribbon_collapses_before_scrolling() {
    let _process = asterune_engine::GpuLease::acquire();
    let wide = StudioHost::new(scratch_project("ribbon-wide"));
    let probe =
        shell::probe(&config(), wide, (1920, 900), 12, false).expect("mount the Studio interface");
    assert!(
        probe.rect("Ribbon_lock").expect("Lock mounted")[2] > 40.0,
        "with room to spare a small command keeps its label"
    );
    assert!(
        probe
            .text_under("Ribbon_lock")
            .iter()
            .any(|text| !text.is_empty())
    );
    drop(probe);

    let narrow = StudioHost::new(scratch_project("ribbon-narrow"));
    let mut probe = shell::probe(&config(), narrow, (1350, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.rect("RibbonScrollRight").is_none(),
        "Home fits this window once its last group gives up its labels"
    );
    let paste = probe.rect("Ribbon_paste").expect("Paste mounted");
    let copy = probe.rect("Ribbon_copy").expect("Copy mounted");
    assert_eq!(copy[3], 22.0, "narrower, small commands are rows' pills");
    assert_eq!(
        copy[0],
        paste[0] + paste[2] + 1.0,
        "the column follows the key by its own width, inset one pixel so lit \
         neighbours stay separate pills"
    );
    let cut = probe.rect("Ribbon_cut").expect("Cut mounted");
    assert_eq!(copy[2], cut[2], "a column is one width");
    assert_eq!(cut[1], copy[1] + 24.0, "two rows to a column");
    let rename = probe.rect("Ribbon_rename").expect("Rename mounted");
    assert!(
        rename[2] != copy[2],
        "and two columns of different words are two different widths"
    );
    let cell = probe
        .rect("Ribbon_lock")
        .expect("Lock is still on the band");
    assert_eq!(cell[2], 24.0, "folded to its glyph");
    assert!(
        probe
            .text_under("Ribbon_lock")
            .iter()
            .all(|text| text.is_empty()),
        "with no label left"
    );
    assert!(probe.hover(
        "Ribbon_lock",
        (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
        16
    ));
    assert!(
        probe
            .text_under("RibbonHint")
            .iter()
            .any(|text| text == "Lock"),
        "and its hint says what it is"
    );
    assert!(
        probe.rect("Ribbon_copy").expect("Copy mounted")[2] > 40.0,
        "the groups that still fit keep theirs"
    );
}

#[test]
fn disabled_command_displays_reason() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("ribbon-why"));
    let mut probe =
        shell::probe(&config(), host, (1600, 900), 12, false).expect("mount the Studio interface");
    let cell = probe.rect("Ribbon_group").expect("Group mounted");
    assert!(probe.hover(
        "Ribbon_group",
        (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
        16
    ));
    assert!(
        probe
            .text_under("RibbonHint")
            .iter()
            .any(|text| text == "Select an item first"),
        "with nothing selected: {:?}",
        probe.text_under("RibbonHint")
    );
    probe.unhover("Ribbon_group", 8);
    assert!(probe.press("Tab_Test", 20));
    assert!(
        !probe.holds("RibbonGroup_devtools"),
        "the dev tools act on a running playtest, so they wait for one"
    );
}

#[test]
fn collapsed_ribbon_frees_space() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("collapse"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.holds("Ribbon"), "the ribbon is open to start with");
    assert!(
        probe.press("RibbonToggle", 20),
        "the tab row carries the collapse"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("Ribbon"),
        "a collapsed band is not drawn at all"
    );
    let viewport = probe
        .rect(VIEWPORT_FRAME)
        .expect("the viewport hole mounted");
    assert_eq!(
        viewport[1],
        80.0 + DOCK_TOP,
        "and everything under it moved up by the band's height"
    );

    assert!(probe.press("RibbonToggle", 20), "and it comes back");
    assert!(probe.holds("Ribbon"));
}

#[test]
fn view_tab_closes_explorer_and_toggles_focus_mode() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("panels"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    let left = probe.rect("LeftDock").expect("the Explorer is docked");
    let right = probe.rect("RightDock").expect("the Properties are docked");

    probe.press("Tab_View", 20);
    assert!(
        probe.press("Ribbon_panel-explorer", 20),
        "Explorer menu entry must be selectable"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("Tab_Explorer") && !probe.holds("DockPanel_Explorer"),
        "closing Explorer must remove its tab and panel"
    );
    assert!(
        !probe.holds("LeftDock"),
        "with nothing else on its side, the left dock goes"
    );

    assert!(probe.press("Ribbon_panel-explorer", 30));
    assert!(
        probe.holds("DockPanel_Explorer"),
        "reopening Explorer must activate its panel"
    );
    let back = probe.rect("DockPanel_Explorer").expect("the Explorer");
    assert!(
        back[0] + back[2] <= hole[0] + 0.5 && (back[2] - left[2]).abs() < 1.0,
        "Explorer comes back on the left at its width: {back:?} (was {left:?})"
    );

    assert!(
        probe.press("PanelToggle", 30),
        "Focus mode toggle must be selectable"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let wide = probe
        .rect("EngineViewport")
        .expect("the hole is still there");
    assert_eq!(
        wide[0], DOCK_MARGIN,
        "focus mode must move viewport to window margin"
    );
    assert_eq!(
        wide[2],
        hole[2] + left[2] + right[2] + 2.0 * DOCK_GAP,
        "focus mode must expand viewport across docked regions"
    );

    assert!(
        probe.press("PanelToggle", 30),
        "Focus mode toggle must restore docks"
    );
    assert!(
        probe.rect("DockPanel_Explorer").is_some() && probe.rect("RightDock").is_some(),
        "the Explorer and the right dock must be visible"
    );
    assert_eq!(
        probe.rect("EngineViewport").expect("the hole")[2],
        hole[2],
        "viewport width must return to initial value"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn menu_draws_above_opener() {
    let mut project = scratch_project("layers");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to select");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("AttributeAdd", 20), "the dialog opens");
    assert!(probe.holds("AttributeDialog"), "the sheet is up");
    assert!(probe.press("AttributeKind", 20), "the type dropdown opens");
    assert!(
        probe.holds("SelectPanel"),
        "the list is mounted: {:?}",
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
    );
    assert!(
        probe.draws_over("SelectPanel", "DialogSheet"),
        "a select inside a dialog opens over it, not behind it"
    );

    probe.press("AttributeCancel", 20);
    assert!(probe.press("Tab_Home", 20), "the tab row has a Home tab");
    assert!(probe.press("Ribbon_insert", 20), "Insert drops its menu");
    assert!(probe.holds("InsertMenu"), "the menu opened");
    assert!(
        probe.draws_over("InsertMenu", "Ribbon"),
        "the band a menu came out of does not paint over it"
    );
    assert!(
        probe.draws_over("InsertMenu", "RightSplitter"),
        "and neither does the handle between two docks"
    );
}

#[test]
fn keyboard_palette_open_dismisses_hint() {
    let project = scratch_project("hint-under-palette");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let chip = probe.rect("Tool_Axes").expect("the axes chip");
    let over = (chip[0] + chip[2] * 0.5, chip[1] + chip[3] * 0.5);
    assert!(probe.hover("Tool_Axes", over, 20));
    assert!(!probe.text_under("CellHint").is_empty());

    probe.key("KeyK", true, false, 20);
    assert!(probe.holds("CommandPalette"));
    assert_eq!(probe.text_under("CellHint"), Vec::<String>::new());
}

#[test]
fn focus_mode_hint_updates_without_pointer_movement() {
    let project = scratch_project("hints");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let chip = probe
        .rect("Tool_Axes")
        .expect("the axes chip is in the strip");
    assert!(
        probe.hover(
            "Tool_Axes",
            (chip[0] + chip[2] * 0.5, chip[1] + chip[3] * 0.5),
            20
        ),
        "the pointer rests on it"
    );
    let said = probe.text_under("CellHint");
    assert!(
        said.iter().any(|line| line.contains("World axes")),
        "the bubble says what the chip means: {said:?}"
    );

    assert!(probe.press("Tool_Axes", 20), "the chip toggles");
    let now = probe.text_under("CellHint");
    assert!(
        now.iter().any(|line| line.contains("Object-local axes")),
        "and the bubble followed it: {now:?}"
    );

    probe.unhover("Tool_Axes", 12);
    assert!(
        probe.text_under("CellHint").is_empty(),
        "and it goes away when the pointer does"
    );

    let toggle = probe
        .rect("PanelToggle")
        .expect("the panel toggle is in the strip");
    assert!(
        probe.hover("PanelToggle", (toggle[0] + 12.0, toggle[1] + 12.0), 20),
        "the pointer rests on it"
    );
    let said = probe.text_under("TabStripHint");
    assert!(
        said.iter().any(|line| line == "Focus mode"),
        "focus mode hint must be visible: {said:?}"
    );
    assert!(probe.press("PanelToggle", 20), "the docks go away");
    let now = probe.text_under("TabStripHint");
    assert!(
        now.iter().any(|line| line == "Show docked panels"),
        "focus mode hint must update without pointer movement: {now:?}"
    );
}

#[test]
fn flyout_flips_on_overflow() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("flyout-flip"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.right_click("Tab_Properties", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let list = probe.rect("MenuList").expect("the tab's menu is up");

    assert!(probe.hover("MenuEntry_dock-tab-move", (0.0, 0.0), 20));
    let flyout = probe.rect("MenuFlyout").expect("Move opens its list");
    assert!(
        flyout[0] + flyout[2] <= list[0],
        "the flyout went to the left of the list: {flyout:?} against {list:?}"
    );
    assert!(
        flyout[0] >= 0.0,
        "and stayed on screen doing it: {flyout:?}"
    );
}

#[test]
fn title_bar_clicks_respect_desktop_settings() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("titlebar"));
    let mut probe =
        shell::probe(&config(), host, (1600, 900), 12, false).expect("mount the Studio interface");
    let asked = |probe: &ShellProbe, operation: &str| {
        probe
            .window_requests()
            .iter()
            .filter(|request| *request == operation)
            .count()
    };

    let spot = (800.0, 22.0);
    assert!(probe.drag("DragRegion", spot, (801.0, 23.0), 1));
    assert_eq!(
        asked(&probe, "beginDrag"),
        0,
        "a press that barely moves is a click, not a window move (the compositor \
         would take the pointer, and the double-click with it)"
    );
    assert!(probe.drag("DragRegion", spot, spot, 1));
    assert_eq!(
        asked(&probe, "toggleMaximize"),
        1,
        "a second click on the same spot straight after is a double-click, which \
         maximizes by default"
    );

    assert!(probe.drag("DragRegion", (400.0, 22.0), (420.0, 24.0), 1));
    assert_eq!(
        asked(&probe, "beginDrag"),
        1,
        "a press that travels moves the window"
    );
    assert_eq!(asked(&probe, "toggleMaximize"), 1, "and is no click");

    assert!(probe.right_click("DragRegion", 1));
    let menu = asked(&probe, "showMenu");
    assert!(
        menu <= 1,
        "a right-click shows the window menu where the platform has one, once"
    );
}
