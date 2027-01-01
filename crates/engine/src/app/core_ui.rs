mod arena;
mod install;
mod stats;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use asterune_game_core::instance::{InstanceArena, InstanceId};
use asterune_game_core::reflection::Variant;
use asterune_game_core::schedule::{EngineSystem, SystemTimings};

use crate::app::core_ui::arena::{gui_is_visible, gui_mut, set_text};
use crate::render::{BudgetWatch, GpuPassTimings};
use crate::settings;

pub(super) use self::stats::{StatFrame, StatOverlays};

const DEBUG_SAMPLE_COUNT: usize = 120;
const DEBUG_GRAPH_MAX_MS: f32 = 33.334;

const PANEL_BG: [f32; 3] = [0.070, 0.075, 0.095];
const PANEL_BORDER: [f32; 3] = [0.26, 0.28, 0.38];
const RADIUS_PANEL: f32 = 14.0;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CoreUiDebugStats {
    pub frame_ms: f32,
    pub gpu: Option<GpuPassTimings>,
    pub gpu_errors: usize,
    pub render_scale: f32,
    pub physics_ms: f32,
    pub systems: SystemTimings,
    pub render_ms: f32,
    pub part_count: usize,
    pub batch_count: usize,
    pub draw_count: usize,
}

pub(super) use asterune_game_core::session::{JoinStage, SessionStatus};

pub(super) const NOTICES_ATTRIBUTE: &str = "EngineNotices";
pub(super) const SESSION_ATTRIBUTE: &str = "SessionStatus";

pub(super) struct CoreUi {
    engine_ui: InstanceId,
    notice_sequence: Cell<u64>,
    notice_cursor: Cell<u64>,
    notices: RefCell<VecDeque<serde_json::Value>>,
    session_json: RefCell<String>,
    debug_root: InstanceId,
    debug_fps: InstanceId,
    debug_timing: InstanceId,
    debug_counts: InstanceId,
    debug_gpu: InstanceId,
    debug_passes: InstanceId,
    debug_budgets: [InstanceId; 2],
    debug_budget_watch: RefCell<BudgetWatch>,
    debug_graph_bars: Vec<InstanceId>,
    debug_samples: RefCell<VecDeque<f32>>,
    stats: RefCell<StatOverlays>,
}

impl CoreUi {
    pub(super) fn notify(
        &self,
        world: &mut asterune_game_core::world::World,
        category: &str,
        severity: &str,
        message: &str,
    ) {
        world.notify(asterune_game_core::world::Notice {
            category: category.to_owned(),
            severity: severity.to_owned(),
            title: None,
            message: message.to_owned(),
            duration: None,
        });
        self.sync_notices(world);
    }

    pub(super) fn sync_notices(&self, world: &mut asterune_game_core::world::World) {
        let (fresh, cursor) = {
            let log = world.notices();
            (
                log.since(self.notice_cursor.get())
                    .cloned()
                    .collect::<Vec<_>>(),
                log.end(),
            )
        };
        self.notice_cursor.set(cursor);
        if fresh.is_empty() {
            return;
        }
        let mut notices = self.notices.borrow_mut();
        for notice in fresh {
            let id = self.notice_sequence.get() + 1;
            self.notice_sequence.set(id);
            if notices.len() == 8 {
                notices.pop_front();
            }
            let mut record = serde_json::json!({ "id": id, "category": notice.category,
                "severity": notice.severity, "message": notice.message });
            if let Some(title) = notice.title {
                record["title"] = title.into();
            }
            if let Some(duration) = notice.duration {
                record["duration"] = duration.into();
            }
            notices.push_back(record);
        }
        let json = serde_json::to_string(&*notices).unwrap_or_else(|_| "[]".into());
        let _ = world.instances_mut().set_attribute(
            self.engine_ui,
            NOTICES_ATTRIBUTE,
            Variant::String(json),
        );
    }

    pub(super) fn sync(&self, arena: &mut InstanceArena, status: &SessionStatus) {
        let json = status.to_json();
        if *self.session_json.borrow() == json {
            return;
        }
        let _ = arena.set_attribute(
            self.engine_ui,
            SESSION_ATTRIBUTE,
            Variant::String(json.clone()),
        );
        *self.session_json.borrow_mut() = json;
    }

    pub(super) fn toggle_debug(&self, arena: &mut InstanceArena) {
        if let Some(gui) = gui_mut(arena, self.debug_root) {
            gui.visible = !gui.visible;
        }
    }

    pub(super) fn needs_stats(&self, state: &asterune_game_core::devtools::State) -> bool {
        self.stats.borrow().needs_frame(state)
    }

    pub(super) fn sync_stats(
        &self,
        arena: &mut InstanceArena,
        frame: StatFrame,
        state: &asterune_game_core::devtools::State,
    ) {
        self.stats.borrow_mut().sync(arena, frame, state);
    }

    pub(super) fn sync_debug(&self, arena: &mut InstanceArena, stats: CoreUiDebugStats) {
        let mut samples = self.debug_samples.borrow_mut();
        if samples.len() == DEBUG_SAMPLE_COUNT {
            samples.pop_front();
        }
        samples.push_back(stats.frame_ms.max(0.0));
        let average =
            samples.iter().rev().take(30).copied().sum::<f32>() / samples.len().clamp(1, 30) as f32;
        let fps = if average > 0.0 {
            1_000.0 / average
        } else {
            0.0
        };
        if gui_is_visible(arena, self.debug_root) {
            set_text(
                arena,
                self.debug_fps,
                &format!("FPS {fps:>5.1}   Frame {average:>5.2} ms"),
            );
            set_text(
                arena,
                self.debug_timing,
                &format!(
                    "Scripts {:>5.2} ms   Physics {:>5.2} ms   Render {:>5.2} ms",
                    script_ms(&stats.systems),
                    stats.physics_ms,
                    stats.render_ms
                ),
            );
            set_text(
                arena,
                self.debug_counts,
                &format!(
                    "Objects {}   Batches {}   Draws {}",
                    stats.part_count, stats.batch_count, stats.draw_count
                ),
            );
            let scale = if stats.render_scale > 0.0 && stats.render_scale < 0.999 {
                format!("   drawn at {:.0}%", stats.render_scale * 100.0)
            } else {
                String::new()
            };
            let (gpu, passes) = match stats.gpu {
                Some(gpu) => (
                    format!("GPU {:>5.2} ms{scale}", gpu.total_ms()),
                    gpu.costliest()
                        .iter()
                        .take(4)
                        .map(|(pass, ms)| format!("{pass} {ms:.2}"))
                        .collect::<Vec<_>>()
                        .join("   "),
                ),
                None => (
                    "GPU time is not reported by this adapter".to_owned(),
                    String::new(),
                ),
            };
            let gpu = match stats.gpu_errors {
                0 => gpu,
                errors => format!("{gpu}   {errors} GPU error(s), see the log"),
            };
            set_text(arena, self.debug_gpu, &gpu);
            set_text(arena, self.debug_passes, &passes);
            let mut watch = self.debug_budget_watch.borrow_mut();
            if let Some(gpu) = &stats.gpu {
                watch.update(gpu);
            }
            let preset = settings::current().quality.label();
            let over = watch.over_budget();
            let lines: [String; 2] = std::array::from_fn(|line| match over.get(line) {
                Some((feature, cost, budget)) => {
                    format!(
                        "{feature} {cost:.1} ms at {preset} on this machine (budget {budget:.1})"
                    )
                }
                None if line == 0 && stats.gpu.is_some() => {
                    "Every feature within its budget".to_owned()
                }
                None => String::new(),
            });
            drop(watch);
            for (id, line) in self.debug_budgets.iter().zip(&lines) {
                set_text(arena, *id, line);
                if let Some(label) = gui_mut(arena, *id).and_then(|gui| gui.text.as_mut()) {
                    label.text_color = if over.is_empty() {
                        [0.55, 0.95, 0.65]
                    } else {
                        [1.0, 0.72, 0.3]
                    };
                }
            }
            let sample_start = DEBUG_SAMPLE_COUNT.saturating_sub(samples.len());
            for (index, id) in self.debug_graph_bars.iter().enumerate() {
                let sample = index
                    .checked_sub(sample_start)
                    .and_then(|sample_index| samples.get(sample_index))
                    .copied();
                if let Some(bar) = gui_mut(arena, *id) {
                    bar.visible = sample.is_some();
                    let sample = sample.unwrap_or(0.0);
                    bar.size[1].offset = (sample.min(DEBUG_GRAPH_MAX_MS) / DEBUG_GRAPH_MAX_MS
                        * 78.0)
                        .round()
                        .max(1.0) as i32;
                    bar.background_color = if sample < 16.0 {
                        [0.2, 0.95, 0.5]
                    } else if sample < 33.0 {
                        [1.0, 0.75, 0.15]
                    } else {
                        [1.0, 0.25, 0.2]
                    };
                }
            }
        }
        drop(samples);
    }
}

fn script_ms(systems: &SystemTimings) -> f32 {
    systems.sum(|system| matches!(system, EngineSystem::Script(_)))
}
