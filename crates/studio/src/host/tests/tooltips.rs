use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

const SIZE: (u32, u32) = (1600, 900);

const BUBBLES: &[&str] = &[
    "RibbonHint",
    "CellHint",
    "TabStripHint",
    "CommandHint",
    "DockTabHint",
    "ProfilerHint",
    "ProfilerViewHint",
    "DevicesHint",
    "AnimationHint",
    "AnimationViewHint",
    "GraphHint",
    "RigHint",
    "ExplorerHint",
    "AssetsHint",
    "LiveHint",
    "PlayHint",
    "HomeHint",
    "TerrainViewHint",
    "ScenesFlyoutHint",
    "Tooltip",
    "AnimationClipBarHint",
    "AnimationSelectionBarHint",
    "AnimationTransportHint",
    "AssetWorkspaceToolbarHint",
    "AssetsLocationHint",
    "BakeBarHint",
    "DebugToolbarHint",
    "DevicesToolbarHint",
    "EntitiesActionsHint",
    "ExplorerResultsHint",
    "ExplorerSearchRowHint",
    "FindBarHint",
    "GraphHelpHint",
    "GraphToolbarHint",
    "ImageFooterHint",
    "ImageToolbarHint",
    "InspectorBarHint",
    "LiveSearchRowHint",
    "NetworkActionsHint",
    "OutputToolbarHint",
    "ProblemsBarHint",
    "ProfilerDetailBarHint",
    "ProfilerToolbarHint",
    "ScheduleActionsHint",
    "SelectionBarHint",
    "TestsBarHint",
    "TexGraphBarHint",
];

struct Shot {
    open: &'static [&'static str],
    hover: &'static str,
}

const SHOTS: &[Shot] = &[
    Shot {
        open: &["Tab_Home"],
        hover: "Ribbon_save",
    },
    Shot {
        open: &[],
        hover: "Ribbon_import",
    },
    Shot {
        open: &[],
        hover: "Ribbon_library",
    },
    Shot {
        open: &[],
        hover: "Ribbon_undo",
    },
    Shot {
        open: &["Tab_Model"],
        hover: "Ribbon_probe-volume",
    },
    Shot {
        open: &[],
        hover: "Ribbon_lighting-scenario",
    },
    Shot {
        open: &["Tab_Test"],
        hover: "Ribbon_vr-sim",
    },
    Shot {
        open: &["Tab_View"],
        hover: "Ribbon_render-view",
    },
    Shot {
        open: &["Tab_Plugins"],
        hover: "Ribbon_plugins-manager",
    },
    Shot {
        open: &["Tab_Animate"],
        hover: "Ribbon_animate-timeline",
    },
    Shot {
        open: &["Tab_Terrain"],
        hover: "Ribbon_terrain-panel",
    },
    Shot {
        open: &[],
        hover: "Ribbon_terrain-select",
    },
    Shot {
        open: &["Tab_Home"],
        hover: "Camera_Show",
    },
    Shot {
        open: &[],
        hover: "Tool_Axes",
    },
    Shot {
        open: &[],
        hover: "Tool_Snap",
    },
    Shot {
        open: &[],
        hover: "PanelToggle",
    },
    Shot {
        open: &["Tab_Profiler"],
        hover: "ProfilerView_frames",
    },
    Shot {
        open: &[],
        hover: "ProfilerRecord",
    },
    Shot {
        open: &["Tab_Animation"],
        hover: "AnimationView_clip",
    },
    Shot {
        open: &[],
        hover: "AnimationView_graph",
    },
    Shot {
        open: &["Tab_Output"],
        hover: "OutputClear",
    },
    Shot {
        open: &[],
        hover: "OutputCopy",
    },
    Shot {
        open: &["Tab_Explorer"],
        hover: "ExplorerInsert",
    },
];

fn bubble(probe: &ShellProbe) -> Option<(&'static str, [f32; 4])> {
    BUBBLES
        .iter()
        .find_map(|name| probe.rect(name).map(|rect| (*name, rect)))
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn tooltip_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("tooltip-capture"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, SIZE, 120, true).unwrap();
    let mut report = String::new();
    for (index, shot) in SHOTS.iter().enumerate() {
        for name in shot.open {
            if let Some(panel @ ("Profiler" | "Animation")) = name.strip_prefix("Tab_") {
                show_panel(&host, &mut probe, panel);
            }
            probe.press(name, 20);
        }
        let Some(cell) = probe.rect(shot.hover) else {
            report.push_str(&format!("{index:02} {}: not mounted\n", shot.hover));
            continue;
        };
        probe.hover(
            shot.hover,
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            16,
        );
        for _ in 0..3 {
            probe.step(2);
            probe.capture();
        }
        probe.capture();
        let found = bubble(&probe);
        let said = found
            .map(|(name, _)| probe.text_under(name).join(" | "))
            .unwrap_or_default();
        report.push_str(&format!(
            "{index:02} {} cell={cell:?} bubble={:?} said={said}\n",
            shot.hover, found
        ));
        if let Some(rgba) = probe.rgba.take() {
            let image = image::RgbaImage::from_raw(SIZE.0, SIZE.1, rgba).unwrap();
            let mut area = cell;
            if let Some((_, rect)) = found {
                let x0 = area[0].min(rect[0]);
                let y0 = area[1].min(rect[1]);
                let x1 = (area[0] + area[2]).max(rect[0] + rect[2]);
                let y1 = (area[1] + area[3]).max(rect[1] + rect[3]);
                area = [x0, y0, x1 - x0, y1 - y0];
            }
            let pad = 24.0;
            let x0 = (area[0] - pad).max(0.0) as u32;
            let y0 = (area[1] - pad).max(0.0) as u32;
            let x1 = ((area[0] + area[2] + pad) as u32).min(SIZE.0);
            let y1 = ((area[1] + area[3] + pad) as u32).min(SIZE.1);
            image::imageops::crop_imm(&image, x0, y0, x1 - x0, y1 - y0)
                .to_image()
                .save(dir.join(format!("{index:02}-{}.png", shot.hover)))
                .unwrap();
        }
        probe.unhover(shot.hover, 8);
    }
    std::fs::write(dir.join("report.txt"), report).unwrap();
}

#[test]
fn hints_wrap_and_open_on_side() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("tooltip-sides"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, SIZE, 12, false).unwrap();
    let hover = |probe: &mut ShellProbe, name: &str| -> [f32; 4] {
        let cell = probe.rect(name).unwrap_or_else(|| panic!("{name} mounted"));
        assert!(probe.hover(name, (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5), 16));
        cell
    };

    assert!(probe.press("Tab_Home", 20));
    hover(&mut probe, "Ribbon_import");
    let hint = probe.rect("RibbonHint").expect("Import has a hint");
    assert!(hint[2] <= 320.0, "a long hint keeps to its width: {hint:?}");
    assert!(
        hint[3] > 26.0,
        "and wraps its detail under the label: {hint:?}"
    );
    probe.unhover("Ribbon_import", 8);

    show_panel(&host, &mut probe, "Profiler");
    assert!(probe.press("Tab_Profiler", 20));
    let tile = hover(&mut probe, "ProfilerView_frames");
    let hint = probe.rect("ProfilerViewHint").expect("a view names itself");
    assert!(
        hint[0] >= tile[0] + tile[2],
        "beside the rail, not over the toolbar under the glyph: {tile:?} {hint:?}"
    );
    assert!(
        hint[1] >= tile[1],
        "and no higher than the glyph, where the dock's tab strip is: {tile:?} {hint:?}"
    );
    probe.unhover("ProfilerView_frames", 8);

    assert!(probe.press("Tab_Output", 20));
    let cell = hover(&mut probe, "OutputClear");
    let hint = probe.rect("OutputToolbarHint").expect("Clear has a hint");
    assert!(
        hint[1] >= cell[1] + cell[3],
        "below the bar at the panel's head: {cell:?} {hint:?}"
    );
    probe.unhover("OutputClear", 8);

    assert!(probe.press("Tab_View", 20));
    let cell = hover(&mut probe, "Ribbon_render-view");
    assert!(probe.rect("RibbonHint").is_some(), "Render View has a hint");
    assert!(probe.press("Ribbon_render-view", 10));
    assert!(
        probe.rect("RibbonHint").is_none(),
        "the menu opened over a hint that stayed: {cell:?}"
    );
}

#[test]
fn panel_bar_hints_draw_over_content_below() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("tooltip-order"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, SIZE, 12, false).unwrap();
    for (panel, control, hint, content) in [
        (
            "Output",
            "OutputClear",
            "OutputToolbarHint",
            "OutputContent",
        ),
        (
            "Assets",
            "LibraryImport",
            "AssetsLocationHint",
            "AssetsBody",
        ),
    ] {
        show_panel(&host, &mut probe, panel);
        let [x, y, width, height] = probe.rect(control).expect(control);
        assert!(probe.hover(control, (x + width * 0.5, y + height * 0.5), 16));
        let bubble = probe.rect(hint).expect(hint);
        let below = probe.rect(content).expect(content);
        assert!(
            bubble[1] + bubble[3] > below[1],
            "{hint} reaches over {content}: {bubble:?} {below:?}"
        );
        assert!(probe.draws_over(hint, content), "{hint} is under {content}");
        assert!(
            bubble[1] >= y + height && bubble[0] < x + width && bubble[0] + bubble[2] > x,
            "{hint} opens under {control}: {bubble:?}"
        );
        probe.unhover(control, 8);
        assert!(!probe.holds(hint), "{hint} closes with the hover");
    }
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
fn command_bar_hint_draws_without_redrawing_root() {
    let _process = asterune_engine::GpuLease::acquire();
    let config = crate::studio_assets::with_entry(
        config(),
        "Probe",
        r#"
--!strict
local Astrux = require("@asterune/astrux")
local CommandBar = require("@studio-internal/ui/CommandBar")
local screen = script.Parent
local root = Astrux.createRoot(screen, "Command hint probe", { localState = true })
root:render(Astrux.h("Frame", {
	Size = UDim2.new(1, 0, 0, 44),
}, CommandBar.CommandBar({ document = "Scratch", onSearch = function() end })))
-- Destroy a second bar before its first deferred measurement.
local temporary = Instance.new("Frame")
temporary.Parent = screen
local temporaryRoot = Astrux.createRoot(temporary, "Closing hint probe")
temporaryRoot:render(CommandBar.CommandBar({}))
temporary:Destroy()

root.scope:connect(game:GetService("Time").Render, function()
	screen:SetAttribute("HintRootDraws", Astrux.renders())
end)
"#,
    );
    let host = StudioHost::new(scratch_project("command-hint-redraw"));
    let mut probe = shell::probe(&config, host, SIZE, 20, false).unwrap();
    let [x, y, width, height] = probe
        .rect("ProjectSearch")
        .expect("the search trigger mounted");
    let draws = probe.counter("HintRootDraws");
    assert!(draws > 0.0);
    assert!(!probe.holds("CommandHint"));

    assert!(probe.hover("ProjectSearch", (x + width / 2.0, y + height / 2.0), 16));
    assert!(probe.holds("CommandHint"));
    assert_eq!(probe.counter("HintRootDraws"), draws);
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
fn relayed_hint_draws_without_redrawing_host() {
    let _process = asterune_engine::GpuLease::acquire();
    let config = crate::studio_assets::with_entry(
        config(),
        "Probe",
        r#"
--!strict
local Astrux = require("@asterune/astrux")
local CoreUI = require("@asterune/ui")
local UI = require("@studio-internal/ui/StudioUI")
local screen = script.Parent
local draws = 0
local Host = Astrux.component<<{}>>("RelayProbe.Host", function(self)
	local hostRef = Astrux.ref<<GuiObject>>()
	local sink: { current: CoreUI.Report? } = { current = nil }
	local report = CoreUI.tooltipRelay(sink)
	return function()
		draws += 1
		screen:SetAttribute("RelayHostDraws", draws)
		return UI.Frame({
			Size = UDim2.fromScale(1, 1),
			BackgroundTransparency = 1,
			[Astrux.Ref] = hostRef,
			children = {
			UI.ToolButton({
				key = "button",
				Name = "RelayButton",
				Position = UDim2.fromOffset(200, 200),
				label = "Fit",
				hint = { label = "Frame every state" },
				onHint = report,
			}),
				CoreUI.RelayedTooltip({ key = "hint", Name = "RelayHint", ZIndex = 80, host = hostRef, sink = sink }),
			},
		})
	end
end)
local root = Astrux.createRoot(screen, "Relay probe", { localState = true })
root:render(Host({}))
"#,
    );
    let host = StudioHost::new(scratch_project("relayed-hint-redraw"));
    let mut probe = shell::probe(&config, host, SIZE, 20, false).unwrap();
    let [x, y, width, height] = probe.rect("RelayButton").expect("the button mounted");
    let draws = probe.counter("RelayHostDraws");
    assert!(draws > 0.0);
    assert!(!probe.holds("RelayHint"));

    assert!(probe.hover("RelayButton", (x + width / 2.0, y + height / 2.0), 16));
    assert!(probe.holds("RelayHint"));
    assert_eq!(probe.counter("RelayHostDraws"), draws);
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}

#[test]
fn scrolling_tree_reuses_mount_without_redrawing_root() {
    let _process = asterune_engine::GpuLease::acquire();
    let config = crate::studio_assets::with_entry(
        config(),
        "Probe",
        r#"
--!strict
local Astrux = require("@asterune/astrux")
local TreeView = require("@studio-internal/ui/TreeView")
local screen = script.Parent
local root = Astrux.createRoot(screen, "Tree scroll probe", { localState = true })
local rows: { TreeView.Row } = {}
for id = 1, 200 do
	rows[id] = { id = id, name = `Item {id}`, class = "Folder", depth = 0 }
end
root:render(TreeView.TreeView({ rows = rows, Size = UDim2.fromOffset(360, 240) }))
root.scope:connect(game:GetService("Time").Render, function()
	screen:SetAttribute("TreeRootDraws", Astrux.renders())
end)
"#,
    );
    let host = StudioHost::new(scratch_project("tree-scroll-redraw"));
    let mut probe = shell::probe(&config, host, SIZE, 20, false).unwrap();
    let tree = probe.instance_id("TreeView").expect("the tree mounted");
    let [x, y, width, height] = probe.rect("TreeView").expect("the tree has bounds");
    let draws = probe.counter("TreeRootDraws");
    assert!(draws > 0.0);
    assert!(probe.holds("Row_1"));
    assert!(!probe.holds("Row_200"));

    probe.scroll_at((x + width / 2.0, y + height / 2.0), -24.0, 20);
    assert!(
        !probe.holds("Row_1"),
        "the first row scrolled out of the pool"
    );
    assert_eq!(probe.instance_id("TreeView"), Some(tree));
    assert_eq!(probe.counter("TreeRootDraws"), draws);
    assert!(probe.logs.is_empty(), "{:#?}", probe.logs);
}
