use asterune_platform::time::{Duration, Instant};

use asterune_game_core::schedule::Role;
use asterune_game_core::session::{NetworkConnectionStats, NetworkRuntimeStats};
use asterune_game_core::world::ClientGraphics;

use crate::app::core_ui::CoreUiDebugStats;
use crate::app::performance::{FrameCounters, FrameStages, Stage};
use crate::app::profile_stream::FrameInput;
use crate::network::NetworkStats;
use crate::render::WorldRenderBundle;

use super::EngineState;

impl EngineState {
    pub(super) fn publish_frame_stats(
        &mut self,
        dt: f32,
        physics_ms: f64,
        counters: &mut FrameCounters,
    ) -> (usize, NetworkStats) {
        let (instance_count, part_count) = (
            self.world.borrow().instances().len(),
            self.parts_view.last_count,
        );
        counters.parts = part_count;
        counters.instances = instance_count;
        {
            let world = self.world.borrow();
            let entities = world.entities();
            let drawn = self.gfx.entity_draw_stats();
            counters.entities = entities.len();
            counters.entity_chunks = drawn.chunks;
            counters.entity_chunks_uploaded = drawn.chunks_uploaded;
            counters.entity_bytes_uploaded = drawn.bytes_uploaded;
            counters.entity_meshes = drawn.meshes;
            counters.entity_systems_ms = entities.phase_ms().iter().map(|&ms| f64::from(ms)).sum();
        }
        let network_stats = self
            .network
            .as_ref()
            .map(|network| network.stats())
            .unwrap_or_default();
        {
            use asterune_game_core::session::NetworkMode;
            let (mode, transport) = match self.network.as_ref() {
                Some(network) => (
                    if self.session.listen_port.is_some() {
                        NetworkMode::ListenServer
                    } else {
                        NetworkMode::Client
                    },
                    network.transport_kind().key().to_owned(),
                ),
                None => (NetworkMode::Offline, "offline".to_owned()),
            };
            let stats = NetworkRuntimeStats {
                port: self.session.listen_port.unwrap_or(0),
                connections: self
                    .network
                    .as_ref()
                    .map(|_| {
                        vec![NetworkConnectionStats {
                            peer: "game-server".to_owned(),
                            player_id: None,
                            bytes_sent: network_stats.bytes_sent,
                            bytes_received: network_stats.bytes_received,
                            ping_ms: network_stats.rtt_ms,
                            packet_loss_percent: network_stats.packet_loss_percent,
                            jitter_ms: network_stats.rtt_variance_ms,
                            retransmission_percent: network_stats.retransmission_percent,
                        }]
                    })
                    .unwrap_or_default(),
                mode,
                transport,
                server_time: asterune_game_protocol::server_tick_seconds(
                    self.world.borrow().remote_server_tick(),
                ),
                connected: self.network.is_some(),
            };
            match &self.script {
                Some(script) => script.set_network_stats(stats),
                None => {
                    self.world.borrow_mut().set_network_stats(stats);
                }
            }
        }
        let draw_count = 2
            + self.parts_view.meshes.len()
            + self.custom_meshes.meshes.len()
            + self.imported.meshes.len()
            + self.imported.far.len()
            + self.decals.meshes.len()
            + 1;
        self.world.borrow_mut().set_client_graphics(ClientGraphics {
            quality: self.settings.quality.wire(),
            anti_aliasing: self.gfx.anti_aliasing_in_force().wire(),
        });
        self.core_ui.sync_debug(
            self.world.borrow_mut().instances_mut(),
            CoreUiDebugStats {
                frame_ms: dt * 1_000.0,
                gpu: self.gfx.gpu_pass_timings(),
                gpu_errors: self.gfx.gpu_error_count(),
                render_scale: self.gfx.render_scale(),
                physics_ms: physics_ms as f32,
                systems: self.clock.frame_timings,
                render_ms: self.clock.last_render_ms,
                part_count,
                batch_count: self.parts_view.meshes.len()
                    + self
                        .parts_view
                        .bundle
                        .as_ref()
                        .map_or(0, WorldRenderBundle::batch_count),
                draw_count,
            },
        );
        (draw_count, network_stats)
    }

    pub(super) fn record_frame(
        &mut self,
        frame_start: Instant,
        interval: Duration,
        mut stages: FrameStages,
        mut counters: FrameCounters,
        draw_count: usize,
        network_stats: NetworkStats,
        rendered: bool,
    ) {
        #[cfg(openxr)]
        {
            stages[Stage::VrSubmit] = self.xr.headset.as_ref().map_or(0.0, |vr| vr.submit_ms);
        }
        stages[Stage::EntitySystems] = self
            .world
            .borrow()
            .entities()
            .phase_ms()
            .iter()
            .map(|&ms| f64::from(ms))
            .sum();
        stages[Stage::EntityWork] = stages[Stage::EntitySystems] + stages[Stage::Entities];
        let render = self.gfx.render_timings();
        stages[Stage::RenderCull] = render.cull_ms;
        stages[Stage::RenderAcquire] = render.acquire_ms;
        stages[Stage::RenderLocalShadows] = render.local_shadow_ms;
        stages[Stage::RenderSunShadows] = render.sun_shadow_ms;
        stages[Stage::RenderOpaque] = render.opaque_ms;
        stages[Stage::RenderTransparent] = render.transparent_ms;
        stages[Stage::RenderGlow] = render.glow_ms;
        stages[Stage::RenderPost] = render.post_ms;
        stages[Stage::RenderGui] = render.gui_ms;
        stages[Stage::RenderSubmitQueue] = render.submit_ms;
        counters.static_submitted = render.static_instances;
        self.clock.last_render_ms = stages[Stage::RenderSubmit] as f32;
        let cpu_ms = frame_start.elapsed().as_secs_f64() * 1_000.0;
        if rendered {
            self.dev_stats(crate::app::dev_tools::Measured {
                interval_ms: interval.as_secs_f64() * 1_000.0,
                cpu_ms,
                stages: &stages,
                counters: &counters,
                gpu: render.gpu,
                draws: draw_count,
                network: network_stats,
                frame_interval: self.settings.frame_interval(),
            });
            self.asset_loader.note_streaming();
            if self.performance.wants_gpu_resources() {
                self.performance.set_gpu_resources(self.gfx.gpu_resources());
            }
            asterune_telemetry::frame(
                (cpu_ms - stages.display_wait_ms()).max(0.0) as f32,
                render.gpu.as_ref().map(|gpu| gpu.total_ms()),
                || stages.hitch_parts(),
            );
            asterune_telemetry::scene(counters.instances, counters.parts, counters.entities);
            asterune_telemetry::tally("gpuErrors", self.gfx.gpu_error_count() as u64);
            asterune_telemetry::milestone("firstFrame");
            self.performance.record(
                interval.as_secs_f64() * 1_000.0,
                cpu_ms,
                stages,
                self.clock.frame_timings,
                counters,
                render.gpu,
            );
        } else {
            self.performance.pause();
        }
        if rendered && self.profile.active() {
            let role = if self.is_networked() {
                Role::Client
            } else {
                Role::Solo
            };
            self.profile.record(FrameInput {
                role,
                frame: self.clock.frame_index,
                interval_ms: interval.as_secs_f64() * 1_000.0,
                cpu_ms,
                stages: &stages,
                systems: &self.clock.frame_timings,
                gpu: render.gpu,
                counters: &counters,
                draws: draw_count,
                astra_heap: self.script.as_ref().map(|script| script.used_memory()),
                network: network_stats,
            });
        }
    }
}
