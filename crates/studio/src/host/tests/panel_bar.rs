use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

const SIZE: (u32, u32) = (1000, 400);

#[test]
fn panel_bar_plans_items() {
    super::tasks::run_feature_spec(include_str!("panel_bar_feature.astra"), "panel_bar_feature");
}

const PROBE: &str = r#"
--!strict
local Astrux = require("@asterune/astrux")
local UI = require("@studio-internal/ui/StudioUI")
local screen = script.Parent
UI.applyTheme({})
local root = Astrux.createRoot(screen, "Panel bar probe")
local ran = 0

local function items(prefix: string): { UI.BarItem }
	local function act(id: string, icon: string, label: string, group: string, priority: number?): UI.BarItem
		return {
			id = id,
			name = `{prefix}_{id}`,
			icon = icon,
			label = label,
			group = group,
			priority = priority,
			onActivated = function()
				ran += 1
				screen:SetAttribute(`Ran_{id}`, ran)
			end,
		}
	end
	return {
		act("clear", "trash", "Clear", "edit", 30),
		act("copy", "copy", "Copy log", "edit", 35),
		{ id = "wrap", name = `{prefix}_wrap`, kind = "toggle", icon = "clock", label = "Timestamps", group = "view", active = true, onActivated = function() end },
		{ id = "filter", name = `{prefix}_filter`, kind = "search", search = { placeholder = "Filter messages", icon = "filter" } },
		{ id = "errors", name = `{prefix}_errors`, kind = "filter", zone = "end", group = "kinds", icon = "error", label = "Errors", tint = UI.tokens.color.danger, count = 12, active = true, onActivated = function() end },
		{ id = "warnings", name = `{prefix}_warnings`, kind = "filter", zone = "end", group = "kinds", icon = "warning", label = "Warnings", tint = UI.tokens.color.warning, count = 3, active = false, onActivated = function() end },
		{ id = "lines", name = `{prefix}_lines`, kind = "readout", zone = "end", group = "info", label = "1,204 lines" },
	}
end

local function bar(name: string, width: number, y: number): Astrux.Element
	return UI.Frame({
		key = name,
		Name = `{name}Host`,
		Position = UDim2.fromOffset(20, y),
		Size = UDim2.fromOffset(width, UI.barHeight("toolbar")),
		BackgroundColor = UI.tokens.color.surface,
		BackgroundTransparency = 0,
		children = { UI.PanelBar({ key = "bar", Name = name, items = items(name) }) },
	})
end

root:render(UI.Frame({
	Size = UDim2.fromScale(1, 1),
	BackgroundColor = UI.tokens.color.ground,
	BackgroundTransparency = 0,
	children = {
		bar("Wide", 900, 40),
		bar("Medium", 380, 120),
		bar("Narrow", 150, 200),
		UI.PopoverHost({ key = "popovers", name = UI.popoverLayer, ZIndex = 95 }),
	},
}))
"#;

fn mount(name: &str, capture: bool) -> ShellProbe {
    let config = crate::studio_assets::with_entry(config(), "Probe", PROBE);
    let host = StudioHost::new(scratch_project(name));
    let probe = shell::probe(&config, host, SIZE, 20, capture).unwrap();
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
    probe
}

fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5 && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
}

#[test]
fn narrow_panel_bar_folds_into_overflow_menu() {
    let _process = asterune_engine::GpuLease::acquire();
    let mut probe = mount("panel-bar-fold", false);

    for id in ["clear", "copy", "wrap", "errors", "warnings", "lines"] {
        assert!(probe.holds(&format!("Wide_{id}")), "Wide_{id}");
    }
    assert!(!probe.holds("WideMore"), "nothing folded at 900 px");

    for bar in ["Wide", "Medium", "Narrow"] {
        let outer = probe.rect(bar).expect(bar);
        for id in ["clear", "copy", "wrap", "errors", "warnings"] {
            if let Some(cell) = probe.rect(&format!("{bar}_{id}")) {
                assert!(inside(outer, cell), "{bar}_{id} {cell:?} outside {outer:?}");
            }
        }
    }

    assert!(!probe.holds("Narrow_lines"));
    assert!(!probe.holds("Narrow_clear"));
    assert!(probe.holds("NarrowMore"), "the overflow button");

    assert!(probe.press("NarrowMore", 10));
    assert!(
        probe.holds("MenuEntry_clear"),
        "the folded action is a menu row"
    );
    assert!(probe.press("MenuEntry_clear", 10));
    assert_eq!(probe.counter("Ran_clear"), 1.0, "and choosing it runs it");
    assert!(!probe.holds("MenuEntry_clear"), "the menu closed");
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
fn collapsed_search_expands_across_panel_bar() {
    let _process = asterune_engine::GpuLease::acquire();
    let mut probe = mount("panel-bar-search", false);
    assert!(probe.holds("Wide_filter"), "a field at 900 px");
    assert!(probe.holds("Narrow_filterGlyph"), "a glyph at 150 px");
    assert!(probe.press("Narrow_filterGlyph", 10));
    let field = probe.rect("Narrow_filter").expect("the field opened");
    let bar = probe.rect("Narrow").expect("the bar");
    assert!(
        field[2] > bar[2] * 0.5,
        "it spans the bar: {field:?} in {bar:?}"
    );
    assert!(probe.press("BarSearchClose", 10));
    assert!(!probe.holds("Narrow_filter"));
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
#[ignore]
fn panel_bar_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the panel bar captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let mut probe = mount("panel-bar-capture", true);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(SIZE.0, SIZE.1, rgba).expect("rgba");
            sheet.save(dir.join(name)).expect("save the capture");
        }
    };
    shoot(&mut probe, "panel-bar-00.png");
    probe.press("NarrowMore", 10);
    shoot(&mut probe, "panel-bar-01-overflow.png");
}

#[test]
#[ignore = "writes captures"]
fn panel_bars_gallery() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the panel bar gallery");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    const PANELS: &[&str] = &[
        "Output",
        "Problems",
        "Find",
        "Tests",
        "Network",
        "Profiler",
        "Devices",
        "Debugger",
        "Bakes",
        "Animation",
        "Assets",
    ];
    for size in [(1600u32, 900u32), (1180, 760)] {
        let host = StudioHost::new(scratch_project(&format!("bar-gallery-{}", size.0)));
        host.force_profile("Client", 300);
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let mut probe = shell::probe(&config(), bridge, size, 120, true).expect("mount Studio");
        if let Some(splitter) = probe.rect("ConsoleSplitter") {
            let at = (
                splitter[0] + splitter[2] / 2.0,
                splitter[1] + splitter[3] / 2.0,
            );
            probe.drag("ConsoleSplitter", at, (at.0, at.1 - 200.0), 10);
        }
        for panel in PANELS {
            let shown = host.mcp_call(
                "commands",
                &serde_json::json!({ "action": "run", "id": "layout.reveal", "target": panel }),
            );
            if shown.is_err() {
                eprintln!("no panel {panel}");
                continue;
            }
            probe.step(6);
            probe.press(&format!("Tab_{panel}"), 20);
            probe.step(10);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                let sheet = image::RgbaImage::from_raw(size.0, size.1, rgba).expect("rgba");
                sheet
                    .save(dir.join(format!("bars-{}-{panel}.png", size.0)))
                    .expect("save the capture");
            }
        }
    }
}
