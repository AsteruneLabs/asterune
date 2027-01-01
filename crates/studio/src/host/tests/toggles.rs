use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

#[test]
fn active_controls_share_visual_style() {
    super::tasks::run_feature_spec(include_str!("toggles_feature.astra"), "toggles_feature");
}

const SIZE: (u32, u32) = (1000, 470);

const SHEET: &str = r##"
--!strict
local Astrux = require("@asterune/astrux")
local UI = require("@studio-internal/ui/StudioUI")
local Controls = require("@studio-internal/ui/ribbon/RibbonControls")
local Animation = require("@studio-internal/features/animation/AnimationParts")
local Terrain = require("@studio-internal/features/terrain/TerrainParts")
local Parts = require("@studio-internal/ui/InspectorParts")
local screen = script.Parent
local t = UI.tokens
local root = Astrux.createRoot(screen, "Toggle sheet")

local LOOKS = {
	{ theme = "ink", accent = "violet" },
	{ theme = "ink", accent = "teal" },
	{ theme = "ink", accent = "amber" },
	{ theme = "paper", accent = "violet" },
	{ theme = "contrast", accent = "violet" },
}
local look = 1
local draw: () -> ()
local function none() end

local function at(key: string, x: number, y: number, width: number, height: number, children: { any }): any
	return UI.Frame({ key = key, Position = UDim2.fromOffset(x, y), Size = UDim2.fromOffset(width, height), children = children })
end

local function row(key: string, x: number, y: number, width: number, height: number, children: { any }): any
	return at(key, x, y, width, height, { UI.stack({ flow = "row", gap = 4, align = "center" }), children })
end

local function ribbon(x: number, y: number, item: any, large: boolean, width: number): any
	return Controls.draw({
		key = item.id,
		item = item,
		large = large,
		width = width,
		Position = UDim2.fromOffset(x, y),
		Size = UDim2.fromOffset(width, if large then 48 else 24),
	})
end

local function sheet(): any
	local brush = Color.fromHex("#E0A15A")
	local function tool(key: string, props: any): any
		props.key = key
		props.Name = key
		props.onActivated = none
		return UI.ToolButton(props)
	end
	return UI.Frame({
		key = `sheet-{look}`,
		Size = UDim2.fromScale(1, 1),
		BackgroundColor = t.color.ground,
		BackgroundTransparency = 0,
		children = {
			at("tray", 20, 16, 960, 72, {
				UI.Frame({ key = "tray", Size = UDim2.fromScale(1, 1), BackgroundColor = UI.studio.tray, BackgroundTransparency = 0, CornerRadius = 12 }),
				ribbon(10, 14, { id = "off", label = "Set start", icon = "flag", active = false, run = none }, true, 80),
				ribbon(90, 14, { id = "start", label = "Set start scene", icon = "flag", active = true, run = none }, true, 104),
				ribbon(200, 14, { id = "move", label = "Move", icon = "arrow-move", active = true, run = none }, true, 60),
				ribbon(260, 14, { id = "brush", label = "Raise", icon = "terrain", tint = brush, active = true, run = none }, true, 60),
				ribbon(320, 14, { id = "grey", label = "Disabled", icon = "flag", active = true, disabled = true, run = none }, true, 70),
				ribbon(400, 14, { id = "grid", label = "Grid", icon = "grid", active = true, run = none }, false, 100),
				ribbon(400, 38, { id = "markers", label = "Markers", icon = "eye", active = true, menu = true, run = none }, false, 100),
				ribbon(500, 14, { id = "guis", label = "GUIs", icon = "class/cube", active = false, run = none }, false, 100),
				ribbon(500, 38, { id = "paint", label = "Paint", icon = "class/cube", tint = brush, active = true, run = none }, false, 100),
			}),
			at("bar", 20, 104, 960, 36, {
				UI.Frame({ key = "ground", Size = UDim2.fromScale(1, 1), BackgroundColor = t.color.surface, BackgroundTransparency = 0 }),
				UI.PanelBar({ key = "bar", Name = "Sheet", items = {
					{ id = "clear", icon = "trash", label = "Clear", group = "log", onActivated = none },
					{ id = "collapse", kind = "toggle", icon = "class/list-bullets", label = "Collapse", group = "view", active = true, onActivated = none },
					{ id = "time", kind = "toggle", icon = "clock", label = "Timestamps", group = "view", active = false, onActivated = none },
					{ id = "layout", kind = "choice", group = "layout", choices = { { id = "a", label = "Grid" }, { id = "b", label = "List" } }, value = "a", onChoose = none },
					{ id = "output", kind = "filter", zone = "end", group = "kinds", icon = "chat", label = "Output", tint = t.color.icon, count = 14, active = true, onActivated = none },
					{ id = "errors", kind = "filter", zone = "end", group = "kinds", icon = "error", label = "Errors", tint = t.color.danger, count = 3, active = true, onActivated = none },
					{ id = "warnings", kind = "filter", zone = "end", group = "kinds", icon = "warning", label = "Warnings", tint = t.color.warning, count = 12, active = true, onActivated = none },
					{ id = "studio", kind = "filter", zone = "end", group = "kinds", icon = "info", label = "Studio", tint = t.color.info, count = 2, active = true, onActivated = none },
				} }),
			}),
			at("bar2", 20, 148, 960, 36, {
				UI.Frame({ key = "ground", Size = UDim2.fromScale(1, 1), BackgroundColor = t.color.surface, BackgroundTransparency = 0 }),
				UI.PanelBar({ key = "bar", Name = "Quiet", items = {
					{ id = "output", kind = "filter", zone = "end", group = "kinds", icon = "chat", label = "Output", tint = t.color.icon, count = 0, active = true, onActivated = none },
					{ id = "errors", kind = "filter", zone = "end", group = "kinds", icon = "error", label = "Errors", tint = t.color.danger, count = 0, active = true, onActivated = none },
					{ id = "warnings", kind = "filter", zone = "end", group = "kinds", icon = "warning", label = "Warnings", tint = t.color.warning, count = 0, active = false, onActivated = none },
					{ id = "studio", kind = "filter", zone = "end", group = "kinds", icon = "info", label = "Studio", tint = t.color.info, count = 2, active = false, onActivated = none },
				} }),
			}),
			at("tools", 20, 196, 960, 36, {
				UI.Frame({ key = "ground", Size = UDim2.fromScale(1, 1), BackgroundColor = t.color.surface, BackgroundTransparency = 0 }),
				row("cells", 10, 0, 940, 36, {
					tool("OffTool", { icon = "arrow-move", active = false }),
					tool("OnTool", { icon = "arrow-move", active = true }),
					tool("OnMode", { icon = "mesh", label = "Edit mesh", tone = "mode", active = true, chevron = "close" }),
					tool("OffMode", { icon = "mesh", label = "Edit mesh", tone = "mode", active = false }),
					tool("OnRecord", { icon = "recording", label = "Record", tone = "danger", active = true }),
					tool("OnSlow", { label = "0.5x", tone = "warning", mono = true, active = true, CornerRadius = 999 }),
					tool("OnChoice", { icon = "magnet", label = "1 m", tone = "choice", active = true, chevron = true }),
					tool("OffChoice", { icon = "magnet", label = "Off", tone = "choice", active = false, chevron = true }),
					UI.Chip({ key = "chip-on", label = "Selected chip", selected = true, onActivated = none }),
					UI.Chip({ key = "chip-off", label = "Chip", onActivated = none }),
					UI.IconButton({ key = "icon-on", label = "Pin", icon = "pin", kind = "ghost", active = true, onActivated = none }),
					UI.IconButton({ key = "icon-off", label = "Pin", icon = "pin", kind = "ghost", onActivated = none }),
					UI.Switch({ key = "switch", on = true }),
				}),
			}),
			at("panel", 20, 244, 470, 200, {
				UI.Frame({ key = "ground", Size = UDim2.fromScale(1, 1), BackgroundColor = t.color.surface, BackgroundTransparency = 0, CornerRadius = 12 }),
				at("modes", 0, 6, 470, 34, { Parts.modeSwitch(1, "Edge", none, none) }),
				row("tiles", 10, 48, 450, 56, {
					Parts.ToolTile({ key = "a", id = "a", armed = true, fraction = 0.2, shave = 4, onArm = none, icon = "mesh", label = "Extrude" }),
					Parts.ToolTile({ key = "b", id = "b", armed = false, fraction = 0.2, shave = 4, onArm = none, icon = "combine", label = "Bevel" }),
					Parts.ToolTile({ key = "c", id = "c", armed = true, danger = true, fraction = 0.2, shave = 4, onArm = none, icon = "trash", label = "Delete" }),
				}),
				at("segments", 10, 112, 450, 28, { Terrain.Segments({ key = "s", prefix = "Sheet", items = { { id = "a", label = "Controls", icon = "ik" }, { id = "b", label = "Retarget", icon = "class/swap" } }, value = "a", onPick = none }) }),
				row("biomes", 10, 150, 450, 30, {
					Terrain.BiomeChip({ key = "a", id = "a", order = 1, chosen = true, color = Color.fromHex("#4FBF67"), label = "Meadow", onToggle = none }),
					Terrain.BiomeChip({ key = "b", id = "b", order = 2, chosen = false, color = Color.fromHex("#D9B36A"), label = "Desert", onToggle = none }),
				}),
			}),
			at("rows", 510, 244, 470, 40, {
				UI.Frame({ key = "ground", Size = UDim2.fromScale(1, 1), BackgroundColor = t.color.surface, BackgroundTransparency = 0, CornerRadius = 12 }),
				Animation.RowToggle({ key = "a", Name = "RowSolo", right = -60, icon = "eye", on = true, onActivated = none }),
				Animation.RowToggle({ key = "b", Name = "RowRecord", right = -40, icon = "recording", on = true, tone = "record", onActivated = none }),
				Animation.RowToggle({ key = "c", Name = "RowOff", right = -20, icon = "eye", on = false, onActivated = none }),
			}),
			UI.Pressable({ key = "next", Name = "NextLook", Position = UDim2.new(1, -4, 1, -4), Size = UDim2.fromOffset(4, 4), onActivated = function()
				look = look % #LOOKS + 1
				draw()
			end }),
		},
	})
end

draw = function()
	UI.applyTheme(LOOKS[look])
	root:render(sheet())
end
draw()
"##;

fn shoot(probe: &mut ShellProbe, path: &std::path::Path) {
    probe.capture();
    let rgba = probe.rgba.take().expect("a captured frame");
    image::RgbaImage::from_raw(SIZE.0, SIZE.1, rgba)
        .expect("rgba")
        .save(path)
        .expect("save the capture");
}

#[test]
#[ignore = "writes captures"]
fn toggles_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the toggle captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let config = crate::studio_assets::with_entry(config(), "Sheet", SHEET);
    let host = StudioHost::new(scratch_project("toggles-capture"));
    let mut probe = shell::probe(&config, host, SIZE, 20, true).unwrap();
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
    for name in ["ink", "ink-teal", "ink-amber", "paper", "contrast"] {
        shoot(&mut probe, &dir.join(format!("toggles-{name}.png")));
        assert!(probe.press("NextLook", 10));
    }
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
#[ignore = "writes captures"]
fn toggles_in_studio_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the toggle captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("toggles-in-studio"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let size = (1600, 900);
    let mut probe = shell::probe(&config(), bridge, size, 120, true).expect("mount Studio");
    for tab in ["View", "Test", "Terrain"] {
        assert!(probe.press(&format!("Tab_{tab}"), 20), "{tab}");
        probe.capture();
        let rgba = probe.rgba.take().expect("a captured frame");
        image::RgbaImage::from_raw(size.0, size.1, rgba)
            .expect("rgba")
            .save(dir.join(format!("studio-{tab}.png")))
            .expect("save the capture");
    }
}
