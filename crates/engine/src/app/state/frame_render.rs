use super::drawn_terrain;
use asterune_platform::time::{Duration, Instant};

use anyhow::Result;
use asterune_game_core::gui::GuiLayoutStats;

use crate::app::performance::{FrameCounters, FrameStages, Stage, StageClock};
#[cfg(feature = "xr")]
use crate::app::vr::{PANEL_GUI_SCALE, PANEL_PIXELS};
use crate::render::world_views::WorldViewFrame;
#[cfg(feature = "xr")]
use crate::xr::panel_draw::PanelPlacement;

use super::EngineState;
use super::frame_gui::FrameGui;
use super::frame_scene::PreparedScene;

impl EngineState {
    pub(super) fn frame_finish(
        &mut self,
        frame_start: Instant,
        dt: f32,
        interval: Duration,
        mut stages: FrameStages,
        mut counters: FrameCounters,
        mut clock: StageClock,
    ) -> Result<()> {
        let view = self.prepare_frame_camera(dt, &mut stages, &mut clock);
        let scene = self.prepare_frame_scene(view, dt, &mut stages, &mut clock, &mut counters);
        let (draw_count, network_stats) =
            self.publish_frame_stats(dt, stages[Stage::Physics], &mut counters);
        stages[Stage::DebugStats] = clock.lap();
        let gui = self.build_frame_gui(scene.view_proj, dt);
        stages[Stage::GuiBuild] = clock.lap();
        let gui_layout = GuiLayoutStats::take();
        counters.gui_elements = gui.screen.quads.len();
        counters.gui_layout_requests = gui_layout.requests as usize;
        counters.gui_layout_passes = gui_layout.passes as usize;
        counters.gui_layout_rects = gui_layout.rects as usize;
        counters.render_scale_percent = (self.gfx.render_scale() * 100.0).round() as usize;
        let (meshes, calls, commands, shadows, arena, shadow_cache) = self.gfx.multi_draw_stats();
        counters.multi_draw_meshes = meshes;
        counters.multi_draw_calls = calls;
        counters.multi_draw_commands = commands;
        counters.multi_draw_shadow_calls = shadows;
        counters.geometry_arena_bytes = arena;
        counters.shadow_cache_bytes = shadow_cache;
        self.report_gui_writers();
        #[cfg(feature = "render-terrain")]
        {
            let world = self.world.borrow();
            self.terrain_scene.advance(dt);
            self.terrain_scene
                .sync(&self.gfx, world.terrain(), self.camera.lod_eye());
        }
        #[cfg(not(openxr))]
        let profile_rendered_frame = true;
        #[cfg(openxr)]
        let profile_rendered_frame = self.xr.headset.as_ref().is_none_or(|vr| {
            vr.frame().is_some_and(|frame| frame.should_render) && vr.eyes().is_some()
        });
        self.gfx.extract_render_graph(
            asterune_game_core::world_api::WorldRead::new(&self.world.borrow()).drawing(true),
        );
        let result = self.submit_frame(scene, gui);
        stages[Stage::RenderSubmit] = clock.lap();
        self.record_frame(
            frame_start,
            interval,
            stages,
            counters,
            draw_count,
            network_stats,
            profile_rendered_frame,
        );
        result
    }

    fn submit_frame(&mut self, scene: PreparedScene, gui: FrameGui) -> Result<()> {
        let PreparedScene {
            view_proj,
            camera: camera_uniforms,
            sky: sky_uniforms,
            post: post_settings,
            underwater,
        } = scene;
        #[cfg_attr(not(feature = "xr"), allow(unused_variables))]
        let FrameGui {
            screen: gui_render_data,
            eyes: _eye_guis,
            sim_screen: sim_screen_gui,
            surface_world_views,
            screen_scale: screen_gui_scale,
        } = gui;
        self.apply_view_mode();
        let draw_list = self
            .parts_view
            .meshes
            .values()
            .chain(self.custom_meshes.meshes.values())
            .chain(self.imported.meshes.values())
            .chain(self.imported.far.values().map(|far| &far.mesh))
            .chain(self.decals.meshes.values());
        #[allow(unused_labels)]
        let result = 'render: {
            #[cfg(openxr)]
            if let Some(vr) = self.xr.headset.as_mut().filter(|vr| vr.frame().is_some()) {
                let draws: Vec<_> = draw_list.collect();
                break 'render crate::app::vr::render_eyes(
                    vr,
                    &mut self.gfx,
                    crate::app::vr::EyeScene {
                        draws: &draws,
                        gui: &gui_render_data,
                        eye_guis: _eye_guis.as_ref(),
                        part_bundle: self.parts_view.bundle.as_ref(),
                        terrain: drawn_terrain!(self),
                        particles: &self.effects.batcher,
                        camera: camera_uniforms,
                        sky: sky_uniforms,
                        post: post_settings,
                        underwater,
                    },
                )
                .map(|()| None);
            }
            #[cfg(feature = "xr")]
            if let (Some(panel), Some(screen_gui)) =
                (self.xr.sim_panel.as_ref(), sim_screen_gui.as_ref())
            {
                let shown = self.world.borrow().vr().gui_panel_visible
                    && panel.panel.is_placed()
                    && !gui_render_data.quads.is_empty();
                let scale = self.vr_simulator_scale();
                let placement = PanelPlacement {
                    position: panel.panel.pose.position * scale,
                    rotation: panel.panel.pose.orientation,
                    size: panel.panel.size * scale,
                    radius: panel.panel.radius * scale,
                };
                let panel_result = if shown {
                    self.gfx
                        .render_gui_panel(&panel.draw.texture, &gui_render_data)
                } else {
                    Ok(())
                };
                self.gfx.set_gui_target_size(None);
                self.gfx.set_gui_scale(screen_gui_scale);
                let drawn = panel_result.and_then(|()| {
                    self.gfx.render_with_terrain_and_overlay(
                        draw_list,
                        self.parts_view.bundle.as_ref(),
                        drawn_terrain!(self),
                        &self.effects.batcher,
                        screen_gui,
                        self.camera.eye_position(),
                        view_proj,
                        post_settings,
                        underwater,
                        |gfx, encoder, target| {
                            if shown {
                                panel.draw.encode(
                                    &gfx.device,
                                    &gfx.queue,
                                    encoder,
                                    target,
                                    gfx.scene_depth_view(),
                                    0,
                                    view_proj,
                                    placement,
                                );
                            }
                        },
                    )
                });
                self.gfx.set_gui_target_size(Some(PANEL_PIXELS));
                self.gfx.set_gui_scale(PANEL_GUI_SCALE);
                break 'render drawn;
            }
            {
                let has_world_views = gui_render_data
                    .scene_views
                    .iter()
                    .chain(&surface_world_views)
                    .any(|view| view.world.is_some());
                if !has_world_views && self.world_view_state.is_empty() {
                    self.gfx.render_with_terrain(
                        draw_list,
                        self.parts_view.bundle.as_ref(),
                        drawn_terrain!(self),
                        &self.effects.batcher,
                        &gui_render_data,
                        self.camera.eye_position(),
                        view_proj,
                        post_settings,
                        underwater,
                    )
                } else {
                    let draws: Vec<_> = draw_list.collect();
                    let drawn = self.gfx.render_with_terrain(
                        draws.iter().copied(),
                        self.parts_view.bundle.as_ref(),
                        drawn_terrain!(self),
                        &self.effects.batcher,
                        &gui_render_data,
                        self.camera.eye_position(),
                        view_proj,
                        post_settings,
                        underwater,
                    );
                    if drawn.is_ok() {
                        let frame = WorldViewFrame {
                            camera: camera_uniforms,
                            sky: sky_uniforms,
                            post: post_settings,
                            meshes: &draws,
                            part_bundle: self.parts_view.bundle.as_ref(),
                            terrain: drawn_terrain!(self),
                            particles: &self.effects.batcher,
                        };
                        let views: Vec<_> = gui_render_data
                            .scene_views
                            .iter()
                            .chain(&surface_world_views)
                            .cloned()
                            .collect();
                        self.world_view_state.render(&mut self.gfx, &views, &frame);
                    }
                    drawn
                }
            }
        };
        result.map(|_| ())
    }
}
