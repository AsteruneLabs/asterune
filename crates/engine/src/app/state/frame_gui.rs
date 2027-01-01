use asterune_game_core::enums::SCENE_RENDER_MANUAL;
use asterune_game_core::gui;
use asterune_game_core::instance::ClassId;
use glam::Mat4;

use crate::render::world_views::{WorldView, WorldViewFrame};
use crate::render::{
    self, Gfx, GuiInteraction, GuiRenderData, GuiSceneView, WorldLayerCamera, WorldSurface,
};

use super::EngineState;

pub(super) struct FrameGui {
    pub(super) screen: GuiRenderData,
    pub(super) eyes: Option<[GuiRenderData; 2]>,
    pub(super) sim_screen: Option<GuiRenderData>,
    pub(super) surface_world_views: Vec<GuiSceneView>,
    pub(super) screen_scale: f32,
}

impl EngineState {
    pub(super) fn build_frame_gui(&mut self, view_proj: Mat4, dt: f32) -> FrameGui {
        {
            let mut world = self.world.borrow_mut();
            gui::advance_scene_orbits(world.instances_mut(), dt);
        }
        self.refresh_gui_layouts();
        let screen_gui_scale = if self.xr.sim_panel.is_some() {
            super::input::gui_scale_for(&self.window, self.settings.ui_scale)
        } else {
            self.gfx.gui_scale()
        };
        let screen_viewport = if self.xr.sim_panel.is_some() {
            let (width, height) = self.gfx.frame_size();
            (
                (width as f32 / screen_gui_scale).round().max(1.0) as u32,
                (height as f32 / screen_gui_scale).round().max(1.0) as u32,
            )
        } else {
            self.gfx.gui_viewport()
        };
        let mut sim_screen_gui: Option<GuiRenderData> = None;
        let mut world_surfaces: Vec<WorldSurface> = Vec::new();
        let (gui_render_data, _eye_guis) = if self.automation.capture_hide_ui {
            (GuiRenderData::default(), None)
        } else {
            let world = self.world.borrow();
            let focus_ring = crate::render::GuiFocusRing::of(&world);
            let eye = self.camera.eye_position();
            let frame_index = self.clock.frame_index;
            let cache = &self.world_layer_occlusion;
            let own_character: std::cell::OnceCell<std::collections::HashSet<u64>> =
                std::cell::OnceCell::new();
            const REFRESH_FRAMES: u64 = 8;
            let occluded = |target: glam::Vec3, anchor: u64| {
                let delta = target - eye;
                let distance = delta.length();
                if distance <= 0.05 {
                    return false;
                }
                let due = frame_index.wrapping_add(anchor % REFRESH_FRAMES);
                if let Some((taken, verdict)) = cache.borrow().get(&anchor).copied()
                    && due.saturating_sub(taken) < REFRESH_FRAMES
                {
                    return verdict;
                }
                let base = own_character.get_or_init(|| {
                    world
                        .player_body(self.local_player_id)
                        .map(|model| world.instances().descendants(model).into_iter().collect())
                        .unwrap_or_default()
                });
                let mut ignored = base.clone();
                ignored.insert(anchor);
                let verdict = world
                    .find_part_on_ray(eye, delta, &ignored)
                    .is_some_and(|hit| (hit.position - eye).length() < distance - 0.25);
                cache.borrow_mut().insert(anchor, (due, verdict));
                verdict
            };
            let world_layers = if self.has_headset() {
                Default::default()
            } else {
                render::collect_world_layer_layouts(
                    world.instances(),
                    screen_viewport,
                    view_proj,
                    &WorldLayerCamera {
                        eye,
                        occluded: &occluded,
                        viewer: world.data_model.player_instance(self.local_player_id),
                    },
                )
            };
            let interaction = || GuiInteraction {
                hovered: self.gui.active_hovered(),
                pressed: self.gui.pressed(),
                focused: self.gui.focused_text_box(),
                focus_ring,
                caret_visible: ((self.clock.elapsed_time * 2.0) as u32).is_multiple_of(2),
                composition: self.gui.composition(),
            };
            world_surfaces = render::collect_world_surfaces(world.instances(), eye, 48)
                .into_iter()
                .map(|surface| WorldSurface::laid_out(world.instances(), surface, interaction()))
                .collect();
            let layouts = self.gui.layouts();
            let game_layouts: Vec<_>;
            let screen_layouts: Vec<&[_]> = if self.automation.capture_hide_screen_ui {
                Vec::new()
            } else if self.automation.capture_hide_core_ui
                && let Some(core) = world.data_model.get_service(ClassId::EngineUI)
            {
                game_layouts = layouts
                    .iter()
                    .filter(|layout| !world.instances().is_descendant_of(layout.instance_id, core))
                    .cloned()
                    .collect();
                vec![game_layouts.as_slice()]
            } else {
                layouts.layers().collect()
            };
            let data = if self.xr.sim_panel.is_some() {
                sim_screen_gui = Some(GuiRenderData::from_screen_and_world_layouts(
                    world.instances(),
                    &[],
                    &world_layers.drawn,
                    interaction(),
                ));
                GuiRenderData::from_screen_layers_and_world_layouts(
                    world.instances(),
                    &screen_layouts,
                    &[],
                    interaction(),
                )
            } else {
                GuiRenderData::from_screen_layers_and_world_layouts(
                    world.instances(),
                    &screen_layouts,
                    &world_layers.drawn,
                    interaction(),
                )
            };
            drop(screen_layouts);
            drop(layouts);
            #[cfg(openxr)]
            let eye_guis = self.xr.headset.as_ref().and_then(|vr| {
                let eyes = vr.eyes()?;
                let (width, height) = vr.session.eye_size()?;
                let scale = vr.eye_gui_scale();
                let viewport = (
                    (width as f32 / scale).round().max(1.0) as u32,
                    (height as f32 / scale).round().max(1.0) as u32,
                );
                Some(eyes.map(|eye| {
                    let (view_projection, position) = vr.eye_view_projection(&eye);
                    let layers = render::collect_world_layer_layouts(
                        world.instances(),
                        viewport,
                        view_projection,
                        &WorldLayerCamera {
                            eye: position,
                            occluded: &occluded,
                            viewer: world.data_model.player_instance(self.local_player_id),
                        },
                    );
                    GuiRenderData::from_screen_and_world_layouts(
                        world.instances(),
                        &[],
                        &layers.drawn,
                        interaction(),
                    )
                }))
            });
            drop(world);
            self.gui.set_world_layouts(world_layers.interactive);
            #[cfg(not(openxr))]
            let eye_guis: Option<[GuiRenderData; 2]> = None;
            (data, eye_guis)
        };
        let surface_world_views: Vec<GuiSceneView> = world_surfaces
            .iter()
            .flat_map(|surface| &surface.data.scene_views)
            .filter(|view| view.world.is_some())
            .cloned()
            .collect();
        if let Err(error) = self.gfx.prepare_world_surfaces(world_surfaces) {
            tracing::warn!("Cannot draw SurfaceGuis: {error:#}");
        }
        FrameGui {
            screen: gui_render_data,
            eyes: _eye_guis,
            sim_screen: sim_screen_gui,
            surface_world_views,
            screen_scale: screen_gui_scale,
        }
    }
}

#[derive(Default)]
pub(crate) struct WorldViewState {
    cursor: usize,
    drawn_requests: rustc_hash::FxHashMap<u64, u32>,
    drawn_at: rustc_hash::FxHashMap<u64, asterune_platform::time::Instant>,
}

const WORLD_VIEWS_PER_FRAME: usize = 1;

const WORLD_VIEW_INTERVAL: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_micros(16_667);

impl WorldViewState {
    pub(super) fn is_empty(&self) -> bool {
        self.drawn_requests.is_empty() && self.drawn_at.is_empty()
    }

    pub(super) fn render(
        &mut self,
        gfx: &mut Gfx,
        views: &[GuiSceneView],
        frame: &WorldViewFrame<'_>,
    ) {
        if views.is_empty() && self.is_empty() {
            return;
        }
        let world: Vec<&GuiSceneView> = views.iter().filter(|view| view.world.is_some()).collect();
        let live: std::collections::HashSet<u64> =
            world.iter().map(|view| view.instance_id).collect();
        gfx.retain_world_views(&live);
        self.drawn_requests.retain(|id, _| live.contains(id));
        self.drawn_at.retain(|id, _| live.contains(id));
        let now = asterune_platform::time::Instant::now();
        let due: Vec<&&GuiSceneView> = world
            .iter()
            .filter(|view| {
                let never = gfx.world_view_texture(view.instance_id).is_none();
                if view.render_mode == SCENE_RENDER_MANUAL {
                    never
                        || self.drawn_requests.get(&view.instance_id) != Some(&view.redraw_request)
                } else {
                    never
                        || crate::fixed_timestep().is_some()
                        || self
                            .drawn_at
                            .get(&view.instance_id)
                            .is_none_or(|at| now.duration_since(*at) >= WORLD_VIEW_INTERVAL)
                }
            })
            .collect();
        if due.is_empty() {
            return;
        }
        gfx.finish_gpu_work();
        gfx.keep_main_scene();
        let count = due.len().min(WORLD_VIEWS_PER_FRAME);
        for step in 0..count {
            let view = due[(self.cursor + step) % due.len()];
            let rendered = gfx.render_world_view(
                &WorldView {
                    id: view.instance_id,
                    eye: glam::Vec3::from_array(view.eye),
                    view_proj: glam::Mat4::from_cols_array_2d(&view.view_proj),
                    culling_mask: view.world.unwrap_or(u32::MAX),
                    pixels: view.pixels,
                },
                frame,
                step + 1 == count,
            );
            match rendered {
                Ok(()) => {
                    self.drawn_requests
                        .insert(view.instance_id, view.redraw_request);
                    self.drawn_at.insert(view.instance_id, now);
                }
                Err(error) => tracing::warn!("Cannot draw world view: {error:#}"),
            }
        }
        self.cursor = (self.cursor + WORLD_VIEWS_PER_FRAME) % due.len().max(1);
    }
}
