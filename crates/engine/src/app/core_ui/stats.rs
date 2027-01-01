use asterune_platform::time::{Duration, Instant};
use std::collections::VecDeque;
use std::fmt::Write;

use anyhow::Result;
use asterune_game_core::devtools::{Overlay, State};
use asterune_game_core::gui::{GuiObjectKind, TextXAlignment, TextYAlignment, rich_text};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

use super::arena::{add, gui, gui_mut, set_text};
use crate::app::performance::FrameStages;
use crate::network::NetworkStats;
use crate::render::GpuPassTimings;

const HISTORY: usize = 120;
const WINDOW: usize = 60;
const TEXT_EVERY: Duration = Duration::from_millis(250);
const SMOOTHING: f32 = 0.05;

const TEXT_SIZE: f32 = 13.0;
const LINE: i32 = 17;
const CHAR: i32 = 8;
const PAD: i32 = 8;
const MARGIN: i32 = 12;
const TOP: i32 = 64;
const GAP: i32 = 6;
const GRAPH_STEP: i32 = 3;
const GRAPH_WIDTH: i32 = HISTORY as i32 * GRAPH_STEP;
const GRAPH_HEIGHT: i32 = 120;
const DOT: i32 = 2;

const PANEL_BG: [f32; 3] = [0.035, 0.04, 0.05];

const SERIES: [(&str, &str, [f32; 3]); 4] = [
    ("Frame", "#6fe08a", [0.44, 0.88, 0.54]),
    ("Game", "#ff6b6b", [1.0, 0.42, 0.42]),
    ("Draw", "#6ea8ff", [0.43, 0.66, 1.0]),
    ("GPU", "#ffd166", [1.0, 0.82, 0.4]),
];
const MUTED: &str = "#9aa0aa";

#[derive(Default)]
pub(in crate::app) struct StatFrame {
    pub interval_ms: f32,
    pub cpu_ms: f32,
    pub game_ms: f32,
    pub draw_ms: f32,
    pub wait_ms: f32,
    pub gpu: Option<GpuPassTimings>,
    pub stages: Option<FrameStages>,
    pub budget_ms: f32,
    pub render_scale: f32,
    pub viewport: (u32, u32),
    pub parts: usize,
    pub instances: usize,
    pub draws: usize,
    pub static_submitted: usize,
    pub triangles: u64,
    pub particles: usize,
    pub decals: usize,
    pub local_lights: usize,
    pub shadowed_lights: usize,
    pub gui_elements: usize,
    pub astra_heap: Option<usize>,
    pub geometry_bytes: u64,
    pub shadow_cache_bytes: u64,
    pub network: Option<NetworkStats>,
}

#[derive(Clone, Copy)]
struct Sample {
    frame: f32,
    game: f32,
    draw: f32,
    gpu: Option<f32>,
    wait: f32,
}

impl Sample {
    fn series(&self) -> [Option<f32>; 4] {
        [Some(self.frame), Some(self.game), Some(self.draw), self.gpu]
    }
}

struct Panel {
    overlay: Overlay,
    frame: InstanceId,
    label: InstanceId,
    dots: Vec<[InstanceId; 4]>,
    lines: Vec<InstanceId>,
    size: (i32, i32),
}

pub(in crate::app) struct StatOverlays {
    screen: InstanceId,
    panels: Vec<Panel>,
    samples: VecDeque<Sample>,
    stage_average: Option<FrameStages>,
    pass_average: Option<GpuPassTimings>,
    text_at: Option<Instant>,
    laid_out: Vec<Overlay>,
    viewport: (u32, u32),
    resident: Option<u64>,
}

fn colored(color: &str, text: &str) -> String {
    format!("<font color=\"{color}\">{}</font>", rich_text::escape(text))
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn measure(text: &str) -> (i32, i32) {
    let parsed = rich_text::parse_cached(text);
    let content = parsed.as_ref().map_or(text, |rich| rich.content.as_str());
    content.lines().fold((0, 0), |(widest, rows), line| {
        (widest.max(line.chars().count() as i32), rows + 1)
    })
}

impl StatOverlays {
    pub(super) fn needs_frame(&self, state: &State) -> bool {
        state.overlays().next().is_some() || !self.laid_out.is_empty()
    }

    pub(in crate::app) fn new(screen: InstanceId) -> Self {
        Self {
            screen,
            panels: Vec::new(),
            samples: VecDeque::with_capacity(HISTORY),
            stage_average: None,
            pass_average: None,
            text_at: None,
            laid_out: Vec::new(),
            viewport: (0, 0),
            resident: None,
        }
    }

    fn build(&mut self, arena: &mut InstanceArena, shown: &[Overlay]) -> Result<()> {
        for &overlay in shown {
            if self.panels.iter().any(|panel| panel.overlay == overlay) {
                continue;
            }
            let mut frame = gui(
                GuiObjectKind::Frame,
                [(1.0, -MARGIN), (0.0, TOP)],
                [(0.0, 200), (0.0, 40)],
            );
            frame.anchor_point = [1.0, 0.0];
            frame.background_color = PANEL_BG;
            frame.background_transparency = 0.08;
            frame.border_size_pixel = 0;
            frame.corner_radius = 6.0;
            frame.z_index = 40;
            frame.visible = false;
            let name = format!("Stat_{}", overlay.name());
            let frame = add(arena, ClassId::Frame, &name, frame, self.screen)?;
            let mut label = gui(
                GuiObjectKind::TextLabel,
                [(0.0, PAD), (0.0, PAD)],
                [(1.0, -2 * PAD), (1.0, -2 * PAD)],
            );
            label.background_transparency = 1.0;
            label.border_size_pixel = 0;
            label.z_index = 41;
            let text = label.text.as_mut().expect("a label has text");
            text.font_mono = true;
            text.rich_text = true;
            text.font_size = TEXT_SIZE as u16;
            text.text_size = TEXT_SIZE;
            text.text_color = [0.92, 0.93, 0.95];
            text.text_x_alignment = TextXAlignment::Left;
            text.text_y_alignment = TextYAlignment::Top;
            let label = add(arena, ClassId::TextLabel, "StatText", label, frame)?;
            let mut dots = Vec::new();
            let mut lines = Vec::new();
            if overlay == Overlay::UnitGraph {
                for (index, color) in [[1.0, 0.35, 0.35], [0.6, 0.6, 0.6]].into_iter().enumerate() {
                    let mut line = gui(
                        GuiObjectKind::Frame,
                        [(0.0, PAD), (0.0, 0)],
                        [(0.0, GRAPH_WIDTH), (0.0, 1)],
                    );
                    line.background_color = color;
                    line.background_transparency = 0.35;
                    line.border_size_pixel = 0;
                    line.z_index = 41;
                    lines.push(add(
                        arena,
                        ClassId::Frame,
                        &format!("Budget{index}"),
                        line,
                        frame,
                    )?);
                }
                for _ in 0..HISTORY {
                    let mut row = [frame; 4];
                    for (slot, (_, _, color)) in row.iter_mut().zip(SERIES) {
                        let mut dot = gui(
                            GuiObjectKind::Frame,
                            [(0.0, 0), (0.0, 0)],
                            [(0.0, DOT), (0.0, DOT)],
                        );
                        dot.background_color = color;
                        dot.border_size_pixel = 0;
                        dot.z_index = 42;
                        dot.visible = false;
                        *slot = add(arena, ClassId::Frame, "Sample", dot, frame)?;
                    }
                    dots.push(row);
                }
            }
            self.panels.push(Panel {
                overlay,
                frame,
                label,
                dots,
                lines,
                size: (200, 40),
            });
        }
        self.panels.sort_by_key(|panel| panel.overlay as usize);
        Ok(())
    }

    pub(in crate::app) fn sync(
        &mut self,
        arena: &mut InstanceArena,
        frame: StatFrame,
        state: &State,
    ) {
        let shown: Vec<Overlay> = state.overlays().collect();
        if shown.is_empty() && self.laid_out.is_empty() {
            return;
        }
        if let Err(error) = self.build(arena, &shown) {
            tracing::error!("Cannot build stat overlays: {error:#}");
            return;
        }
        if shown.is_empty() {
            self.samples.clear();
            self.stage_average = None;
            self.pass_average = None;
            self.text_at = None;
        } else {
            self.note(&frame, state.shows(Overlay::Gpu));
        }
        let now = Instant::now();
        let changed = shown != self.laid_out;
        let due = changed
            || self
                .text_at
                .is_none_or(|at| now.duration_since(at) >= TEXT_EVERY);
        let mut relayout = changed || frame.viewport != self.viewport;
        if due && !shown.is_empty() {
            self.text_at = Some(now);
            if shown.contains(&Overlay::Unit) || shown.contains(&Overlay::Memory) {
                self.resident = asterune_game_core::profiler::resident_bytes();
            }
            for index in 0..self.panels.len() {
                let overlay = self.panels[index].overlay;
                if !shown.contains(&overlay) {
                    continue;
                }
                let text = self.text(overlay, &frame);
                let (columns, rows) = measure(&text);
                let mut size = (columns * CHAR + 2 * PAD, rows * LINE + 2 * PAD);
                if overlay == Overlay::UnitGraph {
                    size.0 = size.0.max(GRAPH_WIDTH + 2 * PAD);
                    size.1 += GRAPH_HEIGHT + PAD;
                }
                let panel = &mut self.panels[index];
                set_text(arena, panel.label, &text);
                if panel.size != size {
                    panel.size = size;
                    relayout = true;
                }
            }
        }
        if shown.contains(&Overlay::UnitGraph) {
            self.draw_graph(arena, frame.budget_ms);
        }
        if relayout {
            self.viewport = frame.viewport;
            self.laid_out = shown.clone();
            let bottom = frame.viewport.1 as i32 - MARGIN;
            let (mut x, mut y, mut widest) = (MARGIN, TOP, 0);
            for panel in &self.panels {
                let visible = shown.contains(&panel.overlay);
                if visible && y > TOP && y + panel.size.1 > bottom {
                    x += widest + GAP;
                    y = TOP;
                    widest = 0;
                }
                if let Some(gui) = gui_mut(arena, panel.frame) {
                    gui.visible = visible;
                    gui.position[0].offset = -x;
                    gui.position[1].offset = y;
                    gui.size[0].offset = panel.size.0;
                    gui.size[1].offset = panel.size.1;
                }
                if visible {
                    y += panel.size.1 + GAP;
                    widest = widest.max(panel.size.0);
                }
            }
        }
    }

    fn note(&mut self, frame: &StatFrame, gpu_passes: bool) {
        if self.samples.len() == HISTORY {
            self.samples.pop_front();
        }
        let gpu = frame.gpu.map(|gpu| gpu.total_ms());
        self.samples.push_back(Sample {
            frame: frame.interval_ms,
            game: frame.game_ms,
            draw: frame.draw_ms,
            gpu,
            wait: frame.wait_ms,
        });
        if let Some(stages) = &frame.stages {
            match &mut self.stage_average {
                Some(average) => average.follow(stages, f64::from(SMOOTHING)),
                None => self.stage_average = Some(*stages),
            }
        }
        if gpu_passes && let Some(gpu) = &frame.gpu {
            match &mut self.pass_average {
                Some(average) => {
                    for (average, current) in average.pass_ms.iter_mut().zip(gpu.pass_ms) {
                        *average += (current - *average) * SMOOTHING;
                    }
                }
                None => self.pass_average = Some(*gpu),
            }
        }
    }

    fn window(&self, pick: impl Fn(&Sample) -> Option<f32>) -> Option<(f32, f32)> {
        let (sum, worst, count) = self
            .samples
            .iter()
            .rev()
            .take(WINDOW)
            .filter_map(pick)
            .fold((0.0, 0.0_f32, 0), |(sum, worst, count), value| {
                (sum + value, worst.max(value), count + 1)
            });
        (count > 0).then_some((sum / count as f32, worst))
    }

    fn text(&self, overlay: Overlay, frame: &StatFrame) -> String {
        let mut text = String::new();
        match overlay {
            Overlay::Fps => {
                let (average, _) = self.window(|sample| Some(sample.frame)).unwrap_or_default();
                let fps = if average > 0.0 { 1000.0 / average } else { 0.0 };
                let _ = write!(
                    text,
                    "{} {fps:6.1}  {average:6.2} ms",
                    colored(SERIES[0].1, "FPS")
                );
            }
            Overlay::Unit => {
                let _ = writeln!(text, "{:<7}{:>9}{:>9}", "", "Avg", "Max");
                let picks: [&dyn Fn(&Sample) -> Option<f32>; 4] = [
                    &|sample: &Sample| Some(sample.frame),
                    &|sample: &Sample| Some(sample.game),
                    &|sample: &Sample| Some(sample.draw),
                    &|sample: &Sample| sample.gpu,
                ];
                for ((name, color, _), pick) in SERIES.iter().zip(picks) {
                    let cells = match self.window(pick) {
                        Some((average, worst)) => format!("{average:6.2} ms{worst:6.2} ms"),
                        None => format!("{:>9}{:>9}", "n/a", "n/a"),
                    };
                    let _ = writeln!(text, "{}{cells}", colored(color, &format!("{name:<7}")));
                }
                if let Some((average, worst)) = self.window(|sample| Some(sample.wait)) {
                    let _ = writeln!(
                        text,
                        "{}{average:6.2} ms{worst:6.2} ms",
                        colored(MUTED, &format!("{:<7}", "Wait"))
                    );
                }
                let (average, _) = self.window(|sample| Some(sample.frame)).unwrap_or_default();
                let fps = if average > 0.0 { 1000.0 / average } else { 0.0 };
                let _ = writeln!(
                    text,
                    "{}{fps:6.1}   budget {:.2} ms",
                    colored(MUTED, &format!("{:<7}", "FPS")),
                    frame.budget_ms
                );
                let _ = writeln!(
                    text,
                    "{}{:>9}   Astra {}",
                    colored(MUTED, &format!("{:<7}", "Mem")),
                    self.resident.map_or("n/a".to_owned(), megabytes),
                    frame
                        .astra_heap
                        .map_or("n/a".to_owned(), |bytes| megabytes(bytes as u64))
                );
                let _ = writeln!(
                    text,
                    "{}{:>9}   Objects {}",
                    colored(MUTED, &format!("{:<7}", "Draws")),
                    frame.draws,
                    frame.parts
                );
                let _ = write!(
                    text,
                    "{}{:>8.0}%   {}x{}",
                    colored(MUTED, &format!("{:<7}", "Res")),
                    frame.render_scale * 100.0,
                    frame.viewport.0,
                    frame.viewport.1
                );
            }
            Overlay::UnitGraph => {
                let legend: Vec<String> = SERIES
                    .iter()
                    .map(|(name, color, _)| colored(color, name))
                    .collect();
                let _ = writeln!(text, "{}", legend.join("  "));
                let _ = write!(
                    text,
                    "{}",
                    colored(
                        MUTED,
                        &format!(
                            "budget {:.1} ms (red), {:.1} ms (grey)",
                            frame.budget_ms,
                            frame.budget_ms * 2.0
                        )
                    )
                );
            }
            Overlay::Gpu => {
                let total = self.window(|sample| sample.gpu);
                match total {
                    None => {
                        let _ = write!(text, "GPU time is not reported by this adapter");
                    }
                    Some((average, worst)) => {
                        let _ = writeln!(
                            text,
                            "{}  {average:6.2} ms  (max {worst:.2})",
                            colored(SERIES[3].1, &format!("{:<22}", "GPU total"))
                        );
                        let passes = self
                            .pass_average
                            .map(|gpu| gpu.costliest())
                            .unwrap_or_default();
                        let passes: Vec<String> = passes
                            .iter()
                            .filter(|(_, ms)| *ms >= 0.01)
                            .take(18)
                            .map(|(name, ms)| format!("{:<24}{ms:6.2} ms", rich_text::escape(name)))
                            .collect();
                        let _ = write!(text, "{}", passes.join("\n"));
                    }
                }
            }
            Overlay::Game => {
                let _ = writeln!(
                    text,
                    "{}  {:6.2} ms",
                    colored(SERIES[1].1, &format!("{:<22}", "CPU frame")),
                    frame.cpu_ms
                );
                let mut stages: Vec<_> = self
                    .stage_average
                    .as_ref()
                    .into_iter()
                    .flat_map(FrameStages::named)
                    .filter(|(name, ms)| !name.starts_with(' ') && *ms >= 0.01)
                    .collect();
                stages.sort_by(|a, b| b.1.total_cmp(&a.1));
                let rows: Vec<String> = stages
                    .iter()
                    .take(16)
                    .map(|(name, ms)| format!("{:<24}{ms:6.2} ms", rich_text::escape(name)))
                    .collect();
                if rows.is_empty() {
                    let _ = write!(text, "{}", colored(MUTED, "measuring…"));
                } else {
                    let _ = write!(text, "{}", rows.join("\n"));
                }
            }
            Overlay::Scene => {
                let rows = [
                    ("Objects", frame.parts),
                    ("Instances", frame.instances),
                    ("Draws", frame.draws),
                    ("Static drawn", frame.static_submitted),
                    ("Triangles", frame.triangles as usize),
                    ("Particles", frame.particles),
                    ("Decals", frame.decals),
                    ("Local lights", frame.local_lights),
                    ("Shadowed lights", frame.shadowed_lights),
                    ("GUI elements", frame.gui_elements),
                ];
                let rows: Vec<String> = rows
                    .iter()
                    .map(|(name, value)| {
                        format!("{}{value:>10}", colored(MUTED, &format!("{name:<16}")))
                    })
                    .collect();
                let _ = write!(text, "{}", rows.join("\n"));
            }
            Overlay::Memory => {
                let rows = [
                    ("Process", self.resident.map(megabytes)),
                    (
                        "Astra heap",
                        frame.astra_heap.map(|bytes| megabytes(bytes as u64)),
                    ),
                    ("Geometry (GPU)", Some(megabytes(frame.geometry_bytes))),
                    ("Shadow cache", Some(megabytes(frame.shadow_cache_bytes))),
                    ("Instances", Some(frame.instances.to_string())),
                ];
                let rows: Vec<String> = rows
                    .iter()
                    .map(|(name, value)| {
                        format!(
                            "{}{:>12}",
                            colored(MUTED, &format!("{name:<16}")),
                            value.as_deref().unwrap_or("n/a")
                        )
                    })
                    .collect();
                let _ = write!(text, "{}", rows.join("\n"));
            }
            Overlay::Net => match &frame.network {
                None => {
                    let _ = write!(text, "{}", colored(MUTED, "offline: no connection"));
                }
                Some(network) => {
                    let rows = [
                        ("Round trip", format!("{:.1} ms", network.rtt_ms)),
                        ("Jitter", format!("{:.1} ms", network.rtt_variance_ms)),
                        (
                            "Packet loss",
                            format!("{:.1}%", network.packet_loss_percent),
                        ),
                        ("Resent", format!("{:.1}%", network.retransmission_percent)),
                        ("Sent", megabytes(network.bytes_sent)),
                        ("Received", megabytes(network.bytes_received)),
                        ("Bad packets", network.invalid_integrity_drops.to_string()),
                    ];
                    let rows: Vec<String> = rows
                        .iter()
                        .map(|(name, value)| {
                            format!("{}{value:>12}", colored(MUTED, &format!("{name:<14}")))
                        })
                        .collect();
                    let _ = write!(text, "{}", rows.join("\n"));
                }
            },
        }
        text
    }

    fn draw_graph(&self, arena: &mut InstanceArena, budget_ms: f32) {
        let Some(panel) = self
            .panels
            .iter()
            .find(|panel| panel.overlay == Overlay::UnitGraph)
        else {
            return;
        };
        let top = PAD + 2 * LINE + PAD / 2;
        let scale = (budget_ms * 2.5).max(1.0);
        let height =
            |ms: f32| top + GRAPH_HEIGHT - ((ms / scale).min(1.0) * GRAPH_HEIGHT as f32) as i32;
        for (line, ms) in panel.lines.iter().zip([budget_ms, budget_ms * 2.0]) {
            if let Some(gui) = gui_mut(arena, *line) {
                gui.position[1].offset = height(ms);
            }
        }
        let start = HISTORY - self.samples.len();
        for (index, row) in panel.dots.iter().enumerate() {
            let sample = index.checked_sub(start).and_then(|at| self.samples.get(at));
            let values = sample.map(Sample::series).unwrap_or_default();
            for (dot, value) in row.iter().zip(values) {
                if let Some(gui) = gui_mut(arena, *dot) {
                    gui.visible = value.is_some();
                    if let Some(ms) = value {
                        gui.position[0].offset = PAD + index as i32 * GRAPH_STEP;
                        gui.position[1].offset = height(ms) - DOT / 2;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measuring_skips_markup() {
        let text = format!("{} 12\n{}", colored("#fff", "a<b"), "xyz");
        assert_eq!(measure(&text), (6, 2));
    }

    #[test]
    fn inactive_gpu_passes_decay_instead_of_retaining_last_cost() {
        use crate::render::schedule::Pass;

        let mut overlays = StatOverlays::new(0);
        let mut gpu = GpuPassTimings::default();
        gpu.pass_ms[Pass::Opaque.index()] = 5.0;
        overlays.note(
            &StatFrame {
                gpu: Some(gpu),
                ..Default::default()
            },
            true,
        );
        for _ in 0..200 {
            overlays.note(
                &StatFrame {
                    gpu: Some(GpuPassTimings::default()),
                    ..Default::default()
                },
                true,
            );
        }
        assert!(overlays.pass_average.unwrap().costliest().is_empty());
    }

    #[test]
    fn overlays_build_on_demand_and_follow_viewport_changes() {
        use super::super::arena::get_text;
        use asterune_game_core::datamodel::{DataModel, RuntimeContext};
        use asterune_game_core::devtools;

        if !devtools::available() {
            return;
        }
        let mut model = DataModel::new(RuntimeContext::Client);
        let core = super::super::CoreUi::install(&mut model, false).unwrap();
        let mut overlays = core.stats.borrow_mut();
        devtools::apply(&serde_json::json!({ "enabled": true, "overlays": ["fps", "net"] }))
            .unwrap();
        let state = devtools::state();
        let frame = |height| StatFrame {
            viewport: (1600, height),
            interval_ms: 16.0,
            ..Default::default()
        };
        overlays.sync(&mut model.instances, frame(900), &state);
        assert_eq!(
            overlays.panels.len(),
            2,
            "unused panels and graph dots stay unbuilt"
        );
        assert!(overlays.panels.iter().all(|panel| panel.dots.is_empty()));
        let net = overlays
            .panels
            .iter()
            .find(|panel| panel.overlay == Overlay::Net)
            .unwrap()
            .frame;
        assert_eq!(
            gui_mut(&mut model.instances, net).unwrap().position[0].offset,
            -MARGIN
        );
        overlays.sync(&mut model.instances, frame(120), &state);
        assert!(gui_mut(&mut model.instances, net).unwrap().position[0].offset < -MARGIN);

        devtools::apply(&serde_json::json!({ "stat": "memory" })).unwrap();
        overlays.sync(&mut model.instances, frame(900), &devtools::state());
        let memory = overlays
            .panels
            .iter()
            .find(|panel| panel.overlay == Overlay::Memory)
            .unwrap();
        assert!(
            get_text(&model.instances, memory.label).contains("Astra heap"),
            "new overlays show their text immediately"
        );

        devtools::apply(&serde_json::json!({ "stat": "none" })).unwrap();
        overlays.sync(&mut model.instances, frame(900), &devtools::state());
        assert!(overlays.samples.is_empty());
        assert!(
            overlays
                .panels
                .iter()
                .all(|panel| !super::super::arena::gui_is_visible(&model.instances, panel.frame))
        );
    }
}
