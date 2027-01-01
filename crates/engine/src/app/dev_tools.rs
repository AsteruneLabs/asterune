use asterune_game_core::devtools::{self, Action, Overlay};
use glam::Vec3;

use crate::app::core_ui::StatFrame;
use crate::app::performance::{FrameCounters, FrameStages};
use crate::app::state::EngineState;
use crate::network::NetworkStats;
use crate::render::{self, GpuPassTimings};

const DEFAULT_BUDGET_MS: f32 = 1000.0 / 60.0;

#[derive(Default)]
pub(super) struct DevRuntime {
    reported: Option<u64>,
}

pub(super) struct Measured<'a> {
    pub interval_ms: f64,
    pub cpu_ms: f64,
    pub stages: &'a FrameStages,
    pub counters: &'a FrameCounters,
    pub gpu: Option<GpuPassTimings>,
    pub draws: usize,
    pub network: NetworkStats,
    pub frame_interval: Option<asterune_platform::time::Duration>,
}

impl EngineState {
    pub(super) fn dev_frame(&mut self) {
        for action in devtools::take_actions() {
            match action {
                Action::Console(visible) => {
                    if let Some(script) = &self.script {
                        script.request_console(visible);
                    }
                }
                Action::StartAt { position, yaw } => {
                    if !self.dev_teleport(Vec3::from_array(position), yaw) {
                        devtools::retry_start(position, yaw);
                    }
                }
            }
        }
        let (tools, revision) = devtools::snapshot();
        if self.dev.reported != Some(revision)
            && let Some(prefix) = crate::log_pipe()
        {
            self.dev.reported = Some(revision);
            asterune_log::pipe_line(prefix, serde_json::json!({ "devtools": tools.to_json() }));
        }
    }

    fn dev_teleport(&mut self, feet: Vec3, yaw: Option<f32>) -> bool {
        let mut world = self.world.borrow_mut();
        let Some(movement) = world.movement_of(self.local_player_id) else {
            return false;
        };
        let forward = self.camera.forward();
        let looking = forward.x.atan2(forward.z);
        let yaw = yaw.unwrap_or(looking);
        world.teleport_controller(movement, feet, yaw);
        world.turn_live_rig(yaw - looking);
        true
    }

    fn drawn_figures(&self) -> render::MeshFigures {
        let mut figures = render::MeshFigures::default();
        for mesh in self
            .parts_view
            .meshes
            .values()
            .chain(self.custom_meshes.meshes.values())
            .chain(self.imported.meshes.values())
            .chain(self.imported.far.values().map(|far| &far.mesh))
            .filter(|mesh| !mesh.is_hidden())
        {
            figures += mesh.geometry.figures();
        }
        if let Some(bundle) = &self.parts_view.bundle {
            figures += bundle.figures();
        }
        figures
    }

    pub(super) fn dev_stats(&mut self, measured: Measured<'_>) {
        let tools = devtools::state();
        if !self.core_ui.needs_stats(&tools) {
            return;
        }
        let counters = measured.counters;
        let frame = StatFrame {
            interval_ms: measured.interval_ms as f32,
            cpu_ms: measured.cpu_ms as f32,
            game_ms: measured.stages.game_ms() as f32,
            draw_ms: measured.stages.draw_ms() as f32,
            wait_ms: measured.stages.wait_ms() as f32,
            gpu: measured.gpu,
            stages: tools.shows(Overlay::Game).then_some(*measured.stages),
            budget_ms: measured
                .frame_interval
                .map_or(DEFAULT_BUDGET_MS, |interval| {
                    interval.as_secs_f32() * 1000.0
                }),
            render_scale: self.gfx.render_scale(),
            viewport: self.gfx.gui_viewport(),
            parts: counters.parts,
            instances: counters.instances,
            draws: measured.draws,
            static_submitted: counters.static_submitted,
            triangles: if tools.shows(Overlay::Scene) {
                self.drawn_figures().triangles
            } else {
                0
            },
            particles: counters.particles,
            decals: counters.decals,
            local_lights: counters.local_lights,
            shadowed_lights: counters.shadowed_lights,
            gui_elements: counters.gui_elements,
            astra_heap: (tools.shows(Overlay::Memory) || tools.shows(Overlay::Unit))
                .then(|| self.script.as_ref().map(|script| script.used_memory()))
                .flatten(),
            geometry_bytes: counters.geometry_arena_bytes,
            shadow_cache_bytes: counters.shadow_cache_bytes,
            network: self.network.is_some().then_some(measured.network),
        };
        let mut world = self.world.borrow_mut();
        self.core_ui
            .sync_stats(world.instances_mut(), frame, &tools);
    }
}
