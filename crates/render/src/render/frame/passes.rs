use std::rc::Rc;

use anyhow::Result;

use crate::render::depth::{DEPTH_CLEAR, DEPTH_FORMAT};
use crate::render::frame::draw::sort_back_to_front;
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::entity_meshes::CasterMaps;
use crate::render::geometry::gpu_cull::{GpuCullWorld, gpu_culling_enabled};
use crate::render::geometry::mesh::GpuMesh;
use crate::render::geometry::still_meshes::View;
use crate::render::gfx::Gfx;
use crate::render::gui::GuiRenderData;
use crate::render::multisample::{
    scene_multisampled, scene_resolve_target, world_multisampled, world_resolved,
    world_sample_count,
};
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::post_process::PostSource;
#[cfg(feature = "particles")]
use crate::render::post::temporal::NO_TRANSLUCENT_DISTANCE;
use crate::render::post::temporal::{UPSCALE_SHARPNESS, opaque_color_formats};
use crate::render::schedule::Pass;
use crate::render::world_variants::{DrawNeeds, PairOf};
use crate::render::{TerrainScene, effects};
use crate::settings;
use crate::settings::QualityProfile;

pub(crate) struct FrameDraws<'a> {
    pub(crate) opaque: Vec<&'a GpuMesh>,
    pub(super) still: Vec<&'a GpuMesh>,
    pub(crate) fading: Vec<&'a GpuMesh>,
    pub(crate) all_opaque: Vec<&'a GpuMesh>,
    pub(crate) transparent: Vec<&'a GpuMesh>,
    pub(crate) transmissive: Vec<&'a GpuMesh>,
    #[cfg(feature = "render-water")]
    pub(super) water: Vec<&'a GpuMesh>,
    #[cfg(feature = "render-water")]
    pub(super) sheets: crate::render::terrain::water::SheetDraws,
    pub(super) viewmodel_opaque: Vec<&'a GpuMesh>,
    pub(super) viewmodel_transparent: Vec<&'a GpuMesh>,
    #[cfg(feature = "render-shadows")]
    pub(super) shadow_casters: Vec<&'a GpuMesh>,
    pub(crate) static_cells: Vec<usize>,
}

impl FrameDraws<'_> {
    pub(super) fn shadow_caster_count(&self) -> usize {
        #[cfg(feature = "render-shadows")]
        return self.shadow_casters.len();
        #[cfg(not(feature = "render-shadows"))]
        0
    }

    pub(super) fn has_water(&self) -> bool {
        #[cfg(feature = "render-water")]
        {
            !self.water.is_empty() || !self.sheets.is_empty()
        }
        #[cfg(not(feature = "render-water"))]
        false
    }

    fn has_viewmodel(&self) -> bool {
        !self.viewmodel_opaque.is_empty() || !self.viewmodel_transparent.is_empty()
    }
}

pub(super) struct DisplayChain {
    pub(super) edge_smoothing: bool,
    pub(super) place_effects: bool,
    pub(super) custom_effects: usize,
    pub(super) writers: usize,
    pub(super) filter: [f32; 2],
    pub(super) current: PostSource,
}

impl DisplayChain {
    pub(super) fn wants_filter(&self) -> bool {
        self.filter != [0.0, 0.0]
    }

    fn last_writer(&self) -> bool {
        self.writers <= 1 && !self.wants_filter()
    }

    fn produced(&mut self) {
        self.writers = self.writers.saturating_sub(1);
    }

    fn advanced(&mut self) {
        self.writers = self.writers.saturating_sub(1);
        self.current = self.current.other();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanStep {
    Builtin(Pass),
    Game { pass: usize, step: usize },
}

pub(crate) fn plan_steps(graph: &crate::render::graph::RenderGraph) -> Vec<PlanStep> {
    graph
        .steps()
        .iter()
        .enumerate()
        .map(|(step, planned)| match planned {
            crate::render::graph::Step::Builtin(id) => {
                PlanStep::Builtin(Pass::from_id(id).expect("the plan's built-ins are this build's"))
            }
            crate::render::graph::Step::Game(pass) => PlanStep::Game { pass: *pass, step },
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct GraphTargets {
    lens: Vec<Option<(wgpu::Texture, wgpu::TextureView)>>,
    scene: Vec<Option<(wgpu::Texture, wgpu::TextureView)>>,
}

impl GraphTargets {
    fn slot(
        &mut self,
        kind: crate::render::graph::TransientKind,
        slot: usize,
    ) -> &mut Option<(wgpu::Texture, wgpu::TextureView)> {
        let pool = match kind {
            crate::render::graph::TransientKind::Lens => &mut self.lens,
            crate::render::graph::TransientKind::Scene => &mut self.scene,
        };
        if pool.len() <= slot {
            pool.resize_with(slot + 1, || None);
        }
        &mut pool[slot]
    }

    #[cfg(test)]
    pub(crate) fn made(&self) -> (usize, usize) {
        let count = |pool: &[Option<(wgpu::Texture, wgpu::TextureView)>]| {
            pool.iter().filter(|slot| slot.is_some()).count()
        };
        (count(&self.lens), count(&self.scene))
    }
}

fn graph_target(
    device: &wgpu::Device,
    slot: &mut Option<(wgpu::Texture, wgpu::TextureView)>,
    like: &wgpu::Texture,
    label: &'static str,
) -> wgpu::TextureView {
    let fits = slot.as_ref().is_some_and(|(texture, _)| {
        texture.size() == like.size() && texture.format() == like.format()
    });
    if !fits {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: like.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: like.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        *slot = Some((texture, view));
    }
    slot.as_ref().expect("just made").1.clone()
}

pub(crate) struct FrameContext<'a> {
    pub(crate) encoder: wgpu::CommandEncoder,
    pub(crate) quality: QualityProfile,
    pub(crate) draw_distance: f32,
    pub(crate) camera: glam::Vec3,
    pub(crate) view_projection: glam::Mat4,
    pub(crate) draws: FrameDraws<'a>,
    pub(crate) part_bundle: Option<&'a WorldRenderBundle>,
    pub(crate) terrain: Option<&'a TerrainScene>,
    pub(super) particles: &'a ParticleBatcher,
    pub(super) gui: &'a GuiRenderData,
    pub(super) post: effects::PostProcess,
    pub(super) underwater: Option<[f32; 3]>,
    pub(super) background_clear: wgpu::Color,
    #[cfg(feature = "render-shadows")]
    pub(super) refresh_local_shadows: bool,
    #[cfg(feature = "render-shadows")]
    pub(super) casters: Option<crate::render::lighting::shadow::Casters<'a>>,
    pub(crate) temporal: bool,
    pub(crate) smaa: Option<bool>,
    pub(crate) upscaled: bool,
    pub(crate) gpu_culled: bool,
    pub(crate) still_culled: bool,
    pub(super) frame_texture: wgpu::Texture,
    pub(super) frame_view: wgpu::TextureView,
    pub(crate) lens_output: wgpu::TextureView,
    pub(crate) direct_tonemap: bool,
    pub(super) display: DisplayChain,
    pub(super) scene_uvs: Vec<[f32; 4]>,
    pub(super) world_tail: WorldTail,
}

impl FrameContext<'_> {
    pub(crate) fn reprojects(&self) -> bool {
        self.temporal || self.smaa == Some(true)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WorldTail {
    #[default]
    Opaque,
    Sky,
    #[cfg(feature = "render-water")]
    WaterSource,
    TransmissionSource,
    Everything,
}

impl Gfx {
    pub(super) fn run_pass(&mut self, pass: Pass, frame: &mut FrameContext<'_>) -> Result<()> {
        if self.secondary_view.get() && pass.once_per_frame() {
            return Ok(());
        }
        match pass {
            Pass::EntityCull => self.entity_cull_pass(frame),
            #[cfg(feature = "render-shadows")]
            Pass::LocalShadows => self.local_shadow_pass(frame),
            #[cfg(feature = "render-shadows")]
            Pass::SunShadows => self.sun_shadow_pass(frame),
            #[cfg(feature = "render-atmosphere")]
            Pass::Atmosphere => self.atmosphere_pass(frame),
            #[cfg(feature = "render-atmosphere")]
            Pass::Clouds => self.clouds_pass(frame),
            #[cfg(feature = "render-atmosphere")]
            Pass::CloudView => self.clouds.view.run(&mut frame.encoder),
            Pass::EnvironmentCapture => self.environment_capture_pass(frame),
            #[cfg(feature = "render-water")]
            Pass::Caustics => self.caustics.run(&self.queue, &mut frame.encoder),
            #[cfg(feature = "render-water")]
            Pass::Ocean => self
                .water
                .run(&self.device, &self.queue, &mut frame.encoder),
            #[cfg(feature = "render-atmosphere")]
            Pass::VolumetricFog => self
                .volumetric_fog
                .run(&mut frame.encoder, &self.camera_bgs[0]),
            Pass::ReflectionProbes => self.reflection_probe_pass(frame),
            #[cfg(feature = "render-gi")]
            Pass::GlobalIllumination => self.global_illumination_pass(frame),
            Pass::Cull => self.cull_pass(frame),
            Pass::Prepass => self.prepass(frame),
            Pass::DepthPyramid => self.depth_pyramid_pass(frame),
            Pass::ScreenLighting => self.screen_lighting_pass(frame),
            #[cfg(feature = "particles")]
            Pass::Particles => self.particles_pass(frame),
            Pass::LightClusters => self.light_clusters.run(&mut frame.encoder),
            #[cfg(feature = "render-reflections")]
            Pass::PlanarReflection => self.planar_reflection_pass(frame),
            Pass::Opaque => self.opaque_pass(frame),
            #[cfg(feature = "render-reflections")]
            Pass::Reflections => {
                self.reflections_pass(frame);
                self.screen_probe_pass(frame);
            }
            Pass::SceneSurfaces => self.draw_world_surfaces_in_scene(&mut frame.encoder),
            Pass::Translucent => self.translucent_pass(frame),
            Pass::Viewmodel => self.viewmodel_pass(frame),
            Pass::Glow => self.glow_pass(frame),
            Pass::TemporalResolve => self.temporal_resolve_pass(frame),
            #[cfg(feature = "render-post")]
            Pass::FogDiffusion => self.fog_diffusion_pass(frame),
            #[cfg(feature = "render-post")]
            Pass::MotionBlur => self.motion_blur_pass(frame),
            #[cfg(feature = "render-post")]
            Pass::DepthOfField => self.depth_of_field_pass(frame),
            #[cfg(feature = "render-post")]
            Pass::HdrEffects => self.hdr_effects_pass(frame),
            Pass::Exposure => self.exposure_pass(frame),
            Pass::Tonemap => self.tonemap_pass(frame),
            Pass::EdgeSmoothing => self.edge_smoothing_pass(frame),
            Pass::PlaceEffects => self.place_effects_pass(frame),
            Pass::CustomEffects => self.custom_effects_pass(frame),
            Pass::SceneFrames => self.scene_frames_pass(frame),
            Pass::Interface => return self.interface_pass(frame),
            Pass::AccessibilityFilter => self.accessibility_filter_pass(frame),
        }
        Ok(())
    }

    #[cfg(feature = "render-gi")]
    fn global_illumination_pass(&mut self, frame: &mut FrameContext<'_>) {
        let draws = &frame.draws;
        self.dynamic_gi_pass(
            &mut frame.encoder,
            frame.quality.dynamic_gi,
            frame.quality.gi_rays,
            frame.quality.gi_resolution,
            frame.camera,
            &draws.all_opaque,
            frame.part_bundle,
            frame.terrain,
        );
    }

    #[cfg(feature = "render-atmosphere")]
    fn atmosphere_pass(&self, frame: &mut FrameContext<'_>) {
        if self.atmosphere.active() {
            self.atmosphere.build(&mut frame.encoder);
        }
    }

    #[cfg(feature = "render-atmosphere")]
    fn clouds_pass(&self, frame: &mut FrameContext<'_>) {
        self.clouds.run(
            &mut frame.encoder,
            self.atmosphere.clouds_active(),
            crate::settings::current().profile().cloud_panorama_block,
        );
    }

    fn environment_capture_pass(&self, frame: &mut FrameContext<'_>) {
        let [live, previous] = &self.environment_textures;
        self.environment_capture
            .run(&mut frame.encoder, &self.skybox.bind_group, live, previous);
    }

    #[cfg(feature = "particles")]
    fn particles_pass(&self, frame: &mut FrameContext<'_>) {
        let Some(particles) = &self.gpu_particles else {
            return;
        };
        let depth = self.screen_space.frame.get().wants_depth();
        let realistic = self.frame_camera.get().lighting_params[0] > 0.5;
        particles.simulate(
            &self.queue,
            &mut frame.encoder,
            &self.camera_bgs[0],
            self.fog_particle_emission(),
            self.temporal.view_proj.get(),
            frame.camera,
            depth,
            realistic,
            self.fog_rays(),
            self.world_rect()[3],
        );
    }

    #[cfg(feature = "particles")]
    fn particle_motion_pass(&self, frame: &mut FrameContext<'_>) {
        let gpu = self
            .gpu_particles
            .as_ref()
            .filter(|particles| particles.active() && particles.has_motion_pipeline());
        let cpu = self
            .pipelines
            .particle_motion
            .as_ref()
            .filter(|_| frame.particles.instance_count() > 0);
        if (gpu.is_none() && cpu.is_none()) || !frame.reprojects() {
            return;
        }
        let temporal = &self.temporal;
        let current = temporal.view_proj.get();
        let previous = temporal.previous_view_proj.get().unwrap_or(current);
        let size = temporal.motion_texture.size();
        temporal.sky_motion.prepare(
            &self.queue,
            previous * current.inverse(),
            self.rect_uv(self.world_rect()),
            (size.width, size.height),
        );
        temporal.sky_motion_written.set(true);
        let environment = self.active_environment.get();
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particle_motion_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.temporal.motion,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(self.scene_depth_read_only_attachment()),
                timestamp_writes: crate::render::gpu_scopes::render("particle_motion_pass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        temporal.sky_motion.draw(&mut pass);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        if let Some(particles) = gpu {
            particles.draw_motion(&mut pass, frame.particles);
        }
        if let Some(pipeline) = cpu {
            let batcher = frame.particles;
            pass.set_pipeline(pipeline);
            pass.set_vertex_buffer(0, Some(batcher.quad.vbuf.slice(..)));
            pass.set_index_buffer(batcher.quad.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            for (bind_group, buffer, range, _) in batcher.drawable() {
                pass.set_bind_group(1, bind_group, &[]);
                pass.set_vertex_buffer(1, Some(buffer.slice(..)));
                pass.draw_indexed(0..batcher.quad.index_count, 0, range);
            }
        }
    }

    #[cfg(feature = "particles")]
    fn particle_distance_pass(&self, frame: &mut FrameContext<'_>) {
        self.temporal.translucent_distance_written.set(false);
        let Some(particles) = self
            .gpu_particles
            .as_ref()
            .filter(|particles| particles.active())
        else {
            return;
        };
        if self.dof_settings.get().is_none() || !frame.quality.glow {
            return;
        }
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particle_distance_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.temporal.translucent_distance,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: NO_TRANSLUCENT_DISTANCE,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("particle_distance_pass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
        particles.draw_distance(&mut pass, frame.particles);
        self.temporal.translucent_distance_written.set(true);
    }

    fn entity_cull_pass(&self, frame: &mut FrameContext<'_>) {
        let Some(meshes) = self.entity_meshes.as_ref().filter(|m| !m.is_empty()) else {
            return;
        };
        #[cfg(feature = "render-shadows")]
        let shadows = if frame.quality.shadows {
            crate::render::lighting::shadow::ShadowQuality::from_environment().distance()
        } else {
            0.0
        };
        #[cfg(not(feature = "render-shadows"))]
        let shadows = 0.0;
        let camera = self.frame_camera.get();
        meshes.cull(
            &self.queue,
            &mut frame.encoder,
            glam::Mat4::from_cols_array_2d(&camera.view_proj),
            frame.camera + self.lod_offset,
            frame.draw_distance,
            self.world_rect()[3],
            &CasterMaps {
                distance: shadows,
                resolution: self.shadow_resolution(),
                cascades: camera.cascade_view_proj,
                blend: camera.cascade_blend,
            },
            self.secondary_view.get(),
        );
    }

    fn draw_entity_meshes(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        environment: usize,
        choose: &dyn Fn(&DrawNeeds) -> Option<wgpu::RenderPipeline>,
    ) {
        let Some(meshes) = self.entity_meshes.as_ref().filter(|m| !m.is_empty()) else {
            return;
        };
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        meshes.draw(pass, None, true, &self.static_model_bg, |needs| {
            Some(choose(needs).unwrap_or_else(|| self.pipelines.moving_world.clone()))
        });
    }

    fn cull_pass(&self, frame: &mut FrameContext<'_>) {
        let Some(cull) = &self.gpu_cull else {
            return;
        };
        let [x, y, width, height] = self.world_rect();
        let target = [self.config.width as f32, self.config.height as f32];
        let viewport = [
            x / target[0],
            y / target[1],
            width / target[0],
            height / target[1],
        ];
        let target = [self.config.width, self.config.height];
        let view_proj = glam::Mat4::from_cols_array_2d(&self.frame_camera.get().view_proj);
        if frame.still_culled {
            self.still_meshes.borrow_mut().cull_early(
                self,
                cull,
                &mut frame.encoder,
                View {
                    view_proj,
                    eye: frame.camera,
                    draw_distance: frame.draw_distance,
                    viewport,
                    target,
                },
            );
        }
        let Some(world) = frame.part_bundle.and_then(WorldRenderBundle::gpu) else {
            return;
        };
        if !self.can_cull_by_depth() {
            return;
        }
        frame.gpu_culled = true;
        cull.cull_early(
            &self.queue,
            &mut frame.encoder,
            world,
            view_proj,
            frame.camera,
            frame.draw_distance,
            viewport,
            target,
        );
    }

    pub(super) fn can_cull_by_depth(&self) -> bool {
        gpu_culling_enabled()
            && !world_multisampled()
            && self.screen_space.frame.get().wants_depth()
    }

    pub(crate) fn draw_gpu_culled<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        world: &'a GpuCullWorld,
        pipeline: &wgpu::RenderPipeline,
        environment: usize,
        phases: std::ops::Range<u32>,
    ) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        pass.set_bind_group(1, &self.static_model_bg, &[]);
        for phase in phases {
            world.draw(pass, phase);
        }
    }

    fn opaque_pass(&mut self, frame: &mut FrameContext<'_>) {
        let after_prepass = self.prepass_drawn.replace(false);
        self.opaque_after_prepass.set(after_prepass);
        let environment = self.active_environment.get();
        let opaque = &frame.draws.opaque;
        let frame_key = self.world_variants.frame_key();
        let _ = self.world_variants.pipelines(frame_key);
        let rows = self.material_rows.borrow();
        let cache_index = usize::from(self.secondary_view.get()) * 2 + environment;
        let cached = &mut self.opaque_bundles[cache_index];
        let mut needs_rebuild = !cached.matches(opaque) || cached.after_prepass != after_prepass;
        let mut chosen = Vec::new();
        if !needs_rebuild {
            let mut last_wanted = None;
            let mut last_resolved = None;
            for (mesh, &prev_key) in opaque.iter().zip(&cached.variants) {
                let needs = mesh.draw_needs();
                let wanted = frame_key.for_draw(needs.off(&rows));
                let resolved = if last_wanted == Some(wanted) {
                    last_resolved
                } else {
                    let r = self.world_variants.resolve_key(frame_key, &needs, &rows);
                    last_wanted = Some(wanted);
                    last_resolved = r;
                    r
                };
                if resolved != prev_key {
                    needs_rebuild = true;
                    break;
                }
            }
        }
        if needs_rebuild {
            chosen.reserve(opaque.len());
            let mut last_wanted = None;
            let mut last_resolved = None;
            for mesh in opaque {
                let needs = mesh.draw_needs();
                let wanted = frame_key.for_draw(needs.off(&rows));
                let resolved = if last_wanted == Some(wanted) {
                    last_resolved
                } else {
                    let r = self.world_variants.resolve_key(frame_key, &needs, &rows);
                    last_wanted = Some(wanted);
                    last_resolved = r;
                    r
                };
                chosen.push(resolved);
            }
            let mut bundle =
                self.device
                    .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                        label: Some("dynamic_opaque_bundle"),
                        color_formats: opaque_color_formats(),
                        depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                            format: DEPTH_FORMAT,
                            depth_read_only: false,
                            stencil_read_only: true,
                        }),
                        sample_count: world_sample_count(),
                        multiview: None,
                    });
            bundle.set_bind_group(0, &self.camera_bgs[environment], &[]);
            let mut last = None;
            for (mesh, &key) in opaque.iter().zip(&chosen) {
                if last != Some(key) {
                    let pipeline = key.and_then(|k| {
                        self.world_variants
                            .pipeline_for(k, |p| p.dynamic_for(after_prepass).clone())
                    });
                    match &pipeline {
                        Some(p) => bundle.set_pipeline(p),
                        None => bundle.set_pipeline(&self.pipelines.world),
                    }
                    last = Some(key);
                }
                bundle.set_bind_group(1, mesh.bind_group(), &[]);
                bundle.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                bundle.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                bundle.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
            }
            cached.meshes.clear();
            cached.meshes.extend(
                opaque
                    .iter()
                    .map(|mesh| (mesh.id, Rc::clone(&mesh.geometry))),
            );
            cached.bundle = Some(bundle.finish(&wgpu::RenderBundleDescriptor {
                label: Some("dynamic_opaque_bundle"),
            }));
            cached.variants = chosen;
            cached.after_prepass = after_prepass;
        }
        let depth_load = if self.screen_space.frame.get().draws_prepass() || self.has_hidden_area()
        {
            wgpu::LoadOp::Load
        } else {
            wgpu::LoadOp::Clear(DEPTH_CLEAR)
        };
        let tail = self.world_tail(frame);
        let color_attachments = if tail == WorldTail::Opaque || world_resolved() {
            self.opaque_attachments(
                wgpu::LoadOp::Clear(frame.background_clear),
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                wgpu::StoreOp::Store,
                true,
            )
        } else {
            let resolve_target = match tail {
                #[cfg(feature = "render-water")]
                WorldTail::WaterSource => Some(&self.water.scene_view),
                WorldTail::TransmissionSource | WorldTail::Everything => {
                    Some(&self.targets.hdr_view)
                }
                WorldTail::Opaque | WorldTail::Sky => None,
            };
            vec![
                Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.targets.msaa_view,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(frame.background_clear),
                        store: if tail == WorldTail::Everything {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                }),
                None,
            ]
        };
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("opaque_world_pass"),
                color_attachments: &color_attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.world_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: depth_load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("opaque_world_pass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.execute_bundles(self.opaque_bundles[cache_index].bundle.iter());
        self.dynamic_opaque.draw(self, &mut pass, false);
        if frame.still_culled {
            self.still_meshes.borrow().draw_opaque(self, &mut pass);
        } else {
            self.opaque_multi.borrow().draw(self, &mut pass, false);
        }
        if let Some(bundle) = frame.part_bundle {
            match bundle.gpu().filter(|_| frame.gpu_culled) {
                Some(world) => {
                    let pipelines: Vec<wgpu::RenderPipeline> = world
                        .needs()
                        .iter()
                        .map(|needs| {
                            self.world_variants
                                .resolve_key(frame_key, needs, &rows)
                                .and_then(|k| {
                                    self.world_variants
                                        .pipeline_for(k, |p| p.static_for(after_prepass).clone())
                                })
                                .unwrap_or_else(|| self.pipelines.static_world.clone())
                        })
                        .collect();
                    pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                    pass.set_bind_group(1, &self.static_model_bg, &[]);
                    for phase in 0..2 {
                        world.draw_groups(&mut pass, phase, |group| pipelines.get(group));
                    }
                }
                None => {
                    pass.execute_bundles(
                        bundle.opaque_bundle(self, &frame.draws.static_cells).iter(),
                    );
                }
            }
        }
        self.draw_entity_meshes(&mut pass, environment, &|needs| {
            self.world_variants
                .resolve_key(frame_key, needs, &rows)
                .and_then(|k| {
                    self.world_variants
                        .pipeline_for(k, |p| p.moving_for(after_prepass).clone())
                })
        });
        self.draw_fading(&mut pass, &frame.draws.fading, environment, &|needs| {
            self.world_variants
                .pair(
                    PairOf::Fade { after_prepass },
                    self.world_variants.frame_key(),
                    needs,
                    &rows,
                )
                .unwrap_or_else(|| self.pipelines.fade[usize::from(after_prepass)].clone())
        });
        #[cfg(feature = "render-terrain")]
        if let Some(terrain) = frame.terrain {
            let terrain_needs = terrain.draw_needs();
            let terrain_variant = self
                .world_variants
                .resolve_key(frame_key, &terrain_needs, &rows)
                .and_then(|k| {
                    self.world_variants
                        .pipeline_for(k, |p| p.terrain_for(after_prepass).cloned())
                        .flatten()
                });
            let lights_bounds = self.world_variants.local_lights_bounds();
            let terrain_no_lights =
                if frame_key.off & crate::render::world_variants::off::LOCAL_LIGHTS == 0
                    && lights_bounds.is_some()
                {
                    self.world_variants
                        .resolve_key(frame_key.without_local_lights(), &terrain_needs, &rows)
                        .and_then(|k| {
                            self.world_variants
                                .pipeline_for(k, |p| p.terrain_for(after_prepass).cloned())
                                .flatten()
                        })
                } else {
                    None
                };
            self.draw_terrain_opaque(
                &mut pass,
                terrain,
                terrain_variant.as_ref(),
                terrain_no_lights.as_ref().zip(lights_bounds),
                after_prepass,
                environment,
                frame.view_projection,
                frame.camera,
                frame.draw_distance,
            );
        }
        self.draw_impostors(&mut pass, environment);
        self.draw_entity_impostors(&mut pass, environment);
        if let Some(sky) = self.skybox.world_pipeline.as_ref()
            && frame.underwater.is_none()
        {
            pass.set_pipeline(sky);
            pass.set_bind_group(0, &self.skybox.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if tail != WorldTail::Opaque && !world_resolved() {
            if frame.underwater.is_none() {
                self.draw_sky(&mut pass);
            }
            if tail == WorldTail::Everything {
                pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                self.draw_blended(&mut pass, &frame.draws, frame.particles, frame.camera);
            }
        }
        drop(pass);
        self.opaque_after_prepass.set(false);
        if world_resolved() {
            self.resolve_world(frame);
        }
        frame.world_tail = tail;
    }

    pub(crate) fn draw_fading<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        fading: &[&'a GpuMesh],
        environment: usize,
        choose: &dyn Fn(&DrawNeeds) -> [wgpu::RenderPipeline; 2],
    ) {
        if fading.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        let mut chosen: Vec<(DrawNeeds, [wgpu::RenderPipeline; 2])> = Vec::new();
        let picks: Vec<usize> = fading
            .iter()
            .map(|mesh| {
                let needs = mesh.draw_needs();
                let known = chosen.iter().position(|(known, _)| *known == needs);
                known.unwrap_or_else(|| {
                    let pipelines = choose(&needs);
                    chosen.push((needs, pipelines));
                    chosen.len() - 1
                })
            })
            .collect();
        for (stage, echo) in [false, true].into_iter().enumerate() {
            let mut last = None;
            for (mesh, pick) in fading.iter().zip(&picks) {
                if last != Some(pick) {
                    pass.set_pipeline(&chosen[*pick].1[stage]);
                    last = Some(pick);
                }
                let geometry = if echo {
                    match &mesh.lod_echo {
                        Some(geometry) => geometry,
                        None => continue,
                    }
                } else {
                    &mesh.geometry
                };
                pass.set_bind_group(1, mesh.bind_group(), &[]);
                pass.set_vertex_buffer(0, Some(geometry.vbuf.slice(..)));
                pass.set_index_buffer(geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..geometry.index_count, 0, 0..1);
            }
        }
    }

    fn world_tail(&self, frame: &FrameContext<'_>) -> WorldTail {
        if !world_multisampled() {
            return WorldTail::Opaque;
        }
        if world_resolved() {
            return WorldTail::Sky;
        }
        #[cfg(feature = "render-water")]
        if frame.draws.has_water() {
            return WorldTail::WaterSource;
        }
        if !frame.draws.transmissive.is_empty() && self.frame_refracts() {
            WorldTail::TransmissionSource
        } else if !self.frame_uses_oit() && !frame.draws.has_viewmodel() {
            WorldTail::Everything
        } else {
            WorldTail::Sky
        }
    }

    pub(crate) fn opaque_attachments(
        &self,
        scene: wgpu::LoadOp<wgpu::Color>,
        surface: wgpu::LoadOp<wgpu::Color>,
        surface_store: wgpu::StoreOp,
        world: bool,
    ) -> Vec<Option<wgpu::RenderPassColorAttachment<'_>>> {
        let attachment = |view, load, store| {
            Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view,
                resolve_target: None,
                ops: wgpu::Operations { load, store },
            })
        };
        let targets = &self.targets;
        let mut attachments = vec![attachment(
            if world {
                &targets.msaa_view
            } else {
                &targets.scene_view
            },
            scene,
            wgpu::StoreOp::Store,
        )];
        if scene_multisampled() {
            attachments.push(None);
            return attachments;
        }
        match targets.world.as_ref().filter(|_| world) {
            Some(world) => {
                attachments.push(attachment(&world.surface, surface, wgpu::StoreOp::Store));
                attachments.push(attachment(&world.motion, surface, wgpu::StoreOp::Store));
                #[cfg(feature = "render-reflections")]
                attachments.push(attachment(&world.reflection, surface, wgpu::StoreOp::Store));
            }
            None => {
                attachments.push(attachment(&targets.surface_view, surface, surface_store));
                attachments.push(attachment(
                    &self.temporal.motion,
                    surface,
                    wgpu::StoreOp::Store,
                ));
                #[cfg(feature = "render-reflections")]
                attachments.push(attachment(&targets.reflection_view, surface, surface_store));
            }
        }
        attachments
    }

    pub(crate) fn scene_attachment(
        &self,
        last_world_pass: bool,
    ) -> wgpu::RenderPassColorAttachment<'_> {
        let resolve_target =
            scene_resolve_target(&self.targets.hdr_view).filter(|_| last_world_pass);
        wgpu::RenderPassColorAttachment {
            depth_slice: None,
            view: &self.targets.scene_view,
            resolve_target,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: if resolve_target.is_some() {
                    wgpu::StoreOp::Discard
                } else {
                    wgpu::StoreOp::Store
                },
            },
        }
    }

    pub(crate) fn world_depth_attachment(&self) -> wgpu::RenderPassDepthStencilAttachment<'_> {
        wgpu::RenderPassDepthStencilAttachment {
            view: &self.targets.world_depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }
    }

    pub(crate) fn scene_depth_attachment(&self) -> wgpu::RenderPassDepthStencilAttachment<'_> {
        wgpu::RenderPassDepthStencilAttachment {
            view: &self.targets.depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }
    }

    pub(crate) fn scene_depth_read_only_attachment(
        &self,
    ) -> wgpu::RenderPassDepthStencilAttachment<'_> {
        wgpu::RenderPassDepthStencilAttachment {
            view: &self.targets.depth_view,
            depth_ops: None,
            stencil_ops: None,
        }
    }

    pub(crate) fn draw_sky(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.skybox.pipeline);
        pass.set_bind_group(0, &self.skybox.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    fn translucent_pass(&self, frame: &mut FrameContext<'_>) {
        self.translucent_world(frame);
        #[cfg(feature = "particles")]
        {
            self.particle_motion_pass(frame);
            self.particle_distance_pass(frame);
        }
    }

    fn translucent_world(&self, frame: &mut FrameContext<'_>) {
        let tail = frame.world_tail;
        if tail == WorldTail::Everything {
            return;
        }
        let last_world_pass = !frame.draws.has_viewmodel();
        let environment = self.active_environment.get();
        let refracting = !frame.draws.transmissive.is_empty() && self.frame_refracts();
        let oit = self.frame_uses_oit();
        let sky = tail == WorldTail::Opaque && frame.underwater.is_none();
        if !frame.draws.has_water() {
            if sky || (!refracting && !oit) {
                let mut pass = frame
                    .encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("sky_and_transparent_pass"),
                        color_attachments: &[
                            Some(self.scene_attachment(last_world_pass && !refracting && !oit)),
                            None,
                        ],
                        depth_stencil_attachment: Some(if !refracting && !oit {
                            self.scene_depth_attachment()
                        } else {
                            self.scene_depth_read_only_attachment()
                        }),
                        timestamp_writes: crate::render::gpu_scopes::render(
                            "sky_and_transparent_pass",
                        ),
                        ..Default::default()
                    });
                self.apply_world_viewport(&mut pass);
                if sky {
                    self.draw_sky(&mut pass);
                }
                if !refracting && !oit {
                    pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                    self.draw_blended(&mut pass, &frame.draws, frame.particles, frame.camera);
                    return;
                }
            }
        } else {
            #[cfg(feature = "render-water")]
            {
                self.water.resolve_depth(&mut frame.encoder);
                if tail == WorldTail::Opaque {
                    let mut pass = frame
                        .encoder
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("water_scene_resolve_pass"),
                            color_attachments: &[
                                Some(wgpu::RenderPassColorAttachment {
                                    depth_slice: None,
                                    view: &self.targets.scene_view,
                                    resolve_target: scene_resolve_target(&self.water.scene_view),
                                    ops: wgpu::Operations {
                                        load: wgpu::LoadOp::Load,
                                        store: wgpu::StoreOp::Store,
                                    },
                                }),
                                None,
                            ],
                            depth_stencil_attachment: Some(self.scene_depth_attachment()),
                            timestamp_writes: crate::render::gpu_scopes::render(
                                "water_scene_resolve_pass",
                            ),
                            ..Default::default()
                        });
                    self.apply_world_viewport(&mut pass);
                    if frame.underwater.is_none() {
                        self.draw_sky(&mut pass);
                    }
                }
                if !scene_multisampled() {
                    frame.encoder.copy_texture_to_texture(
                        self.targets.hdr_texture.as_image_copy(),
                        self.water.scene_texture.as_image_copy(),
                        self.targets.hdr_texture.size(),
                    );
                }
                let multisampled = scene_multisampled();
                let blended_here = multisampled && !refracting && !oit;
                let motion = (!multisampled).then_some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.temporal.motion,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                });
                let attachments = [
                    Some(self.scene_attachment(blended_here && last_world_pass)),
                    None,
                    motion,
                ];
                let label = if blended_here {
                    "water_and_transparent_pass"
                } else {
                    "water_pass"
                };
                let mut pass = frame
                    .encoder
                    .begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some(label),
                        color_attachments: if multisampled {
                            &attachments[..2]
                        } else {
                            &attachments
                        },
                        depth_stencil_attachment: Some(self.scene_depth_attachment()),
                        timestamp_writes: crate::render::gpu_scopes::render(label),
                        ..Default::default()
                    });
                self.apply_world_viewport(&mut pass);
                pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                let water_key = {
                    let fk = self.world_variants.frame_key();
                    if fk.off & crate::render::world_variants::off::LOCAL_LIGHTS == 0
                        && let Some((lmin, lmax)) = self.world_variants.local_lights_bounds()
                    {
                        let sheets_hit = frame.draws.sheets.intersects_xz(lmin, lmax);
                        let meshes_hit = !sheets_hit
                            && frame.draws.water.iter().any(|mesh| {
                                let b = mesh.bounds();
                                b.center.x + b.radius >= lmin[0]
                                    && b.center.x - b.radius <= lmax[0]
                                    && b.center.y + b.radius >= lmin[1]
                                    && b.center.y - b.radius <= lmax[1]
                                    && b.center.z + b.radius >= lmin[2]
                                    && b.center.z - b.radius <= lmax[2]
                            });
                        if !sheets_hit && !meshes_hit {
                            fk.without_local_lights()
                        } else {
                            fk
                        }
                    } else {
                        fk
                    }
                };
                let variant = self.world_variants.water_for(water_key);
                self.water.draw(
                    &mut pass,
                    variant.as_ref().unwrap_or(&self.water.pipelines),
                    &frame.draws.water,
                    frame.draws.sheets,
                );
                if blended_here {
                    pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                    self.draw_blended(&mut pass, &frame.draws, frame.particles, frame.camera);
                    return;
                }
                drop(pass);
                if !refracting && !oit {
                    let mut pass = frame
                        .encoder
                        .begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("transparent_pass"),
                            color_attachments: &[
                                Some(self.scene_attachment(last_world_pass)),
                                None,
                            ],
                            depth_stencil_attachment: Some(self.scene_depth_attachment()),
                            timestamp_writes: crate::render::gpu_scopes::render("transparent_pass"),
                            ..Default::default()
                        });
                    self.apply_world_viewport(&mut pass);
                    pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                    self.draw_blended(&mut pass, &frame.draws, frame.particles, frame.camera);
                    return;
                }
            }
        }
        if refracting {
            if tail == WorldTail::TransmissionSource {
                self.transmission
                    .copy_from(&mut frame.encoder, &self.targets.hdr_texture);
                self.transmission.build_mips(&mut frame.encoder);
            } else {
                self.capture_transmission_source(&mut frame.encoder);
            }
            let mut pass = frame
                .encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("transmissive_and_transparent_pass"),
                    color_attachments: &[
                        Some(self.scene_attachment(last_world_pass && !oit)),
                        None,
                    ],
                    depth_stencil_attachment: Some(self.scene_depth_attachment()),
                    timestamp_writes: crate::render::gpu_scopes::render(
                        "transmissive_and_transparent_pass",
                    ),
                    ..Default::default()
                });
            self.apply_world_viewport(&mut pass);
            pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
            self.draw_transparent_meshes(&mut pass, &frame.draws.transmissive);
            if !oit {
                self.draw_blended(&mut pass, &frame.draws, frame.particles, frame.camera);
                return;
            }
        }
        self.draw_oit(
            &mut frame.encoder,
            &frame.draws,
            frame.particles,
            frame.camera,
            last_world_pass,
            !refracting,
        );
    }

    fn frame_refracts(&self) -> bool {
        settings::current().profile().transmission_taps > 0
    }

    fn draw_blended<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        draws: &FrameDraws<'a>,
        particles: &'a ParticleBatcher,
        camera: glam::Vec3,
    ) {
        if !self.frame_refracts() {
            let mut blended: Vec<&GpuMesh> = draws
                .transmissive
                .iter()
                .chain(&draws.transparent)
                .copied()
                .collect();
            sort_back_to_front(&mut blended, camera);
            self.draw_transparent_meshes(pass, &blended);
        } else {
            self.draw_transparent_meshes(pass, &draws.transparent);
        }
        #[cfg(feature = "particles")]
        {
            self.draw_mesh_particles(pass, particles);
            if let Some(gpu) = &self.gpu_particles {
                gpu.draw_meshes(pass, particles, &self.pipelines.particle_mesh);
            }
            self.draw_particle_batches(pass, particles);
            if let Some(gpu) = &self.gpu_particles {
                gpu.draw(pass, particles, false);
            }
        }
        self.ribbons.draw(pass, particles, false);
    }

    fn capture_transmission_source(&self, encoder: &mut wgpu::CommandEncoder) {
        if scene_multisampled() {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("transmission_resolve_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.targets.msaa_view,
                    resolve_target: Some(self.transmission.base_level()),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::render::gpu_scopes::render("transmission_resolve_pass"),
                ..Default::default()
            });
            drop(pass);
        } else {
            self.transmission
                .copy_from(encoder, &self.targets.hdr_texture);
        }
        self.transmission.build_mips(encoder);
    }

    fn viewmodel_prepass(&self, frame: &mut FrameContext<'_>, environment: usize) {
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewmodel_prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(
                    self.viewmodel_depth_attachment(wgpu::LoadOp::Clear(DEPTH_CLEAR)),
                ),
                timestamp_writes: crate::render::gpu_scopes::render("viewmodel_prepass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        let mut masked = None;
        for mesh in &frame.draws.viewmodel_opaque {
            let needs_mask = mesh.alpha_masked();
            if masked != Some(needs_mask) {
                pass.set_pipeline(self.pipelines.scene_prepass(needs_mask));
                masked = Some(needs_mask);
            }
            mesh.draw_whole(&mut pass);
        }
    }

    fn viewmodel_depth_attachment(
        &self,
        load: wgpu::LoadOp<f32>,
    ) -> wgpu::RenderPassDepthStencilAttachment<'_> {
        wgpu::RenderPassDepthStencilAttachment {
            view: &self.targets.viewmodel_depth_view,
            depth_ops: Some(wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }
    }

    fn viewmodel_opaque_pass(&self, frame: &mut FrameContext<'_>, environment: usize) {
        let after_prepass = self.screen_space.frame.get().draws_prepass();
        if after_prepass {
            self.viewmodel_prepass(frame, environment);
        }
        let frame_key = self.world_variants.frame_key().without_screen_gi();
        let rows = self.material_rows.borrow();
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewmodel_opaque_pass"),
                color_attachments: &self.opaque_attachments(
                    wgpu::LoadOp::Load,
                    wgpu::LoadOp::Load,
                    wgpu::StoreOp::Discard,
                    false,
                ),
                depth_stencil_attachment: Some(self.viewmodel_depth_attachment(if after_prepass {
                    wgpu::LoadOp::Load
                } else {
                    wgpu::LoadOp::Clear(DEPTH_CLEAR)
                })),
                timestamp_writes: crate::render::gpu_scopes::render("viewmodel_opaque_pass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        let mut last = None;
        for mesh in &frame.draws.viewmodel_opaque {
            let wanted = frame_key.for_draw(mesh.draw_needs().off(&rows));
            if last != Some(wanted) {
                let (variants, needs) = (&self.world_variants, mesh.draw_needs());
                let variant = if world_resolved() {
                    variants
                        .pair(PairOf::Scene, frame_key, &needs, &rows)
                        .map(|[alone, after]| if after_prepass { after } else { alone })
                } else {
                    variants
                        .resolve_key(frame_key, &needs, &rows)
                        .and_then(|key| {
                            variants.pipeline_for(key, |p| p.dynamic_for(after_prepass).clone())
                        })
                };
                pass.set_pipeline(variant.as_ref().unwrap_or(self.pipelines.scene_world()));
                last = Some(wanted);
            }
            mesh.draw_whole(&mut pass);
        }
    }

    fn viewmodel_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.draws.has_viewmodel() {
            return;
        }
        let environment = self.active_environment.get();
        self.viewmodel_opaque_pass(frame, environment);
        if !frame.draws.viewmodel_opaque.is_empty() {
            self.compose_viewmodel_depth(frame);
        }
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewmodel_transparent_pass"),
                color_attachments: &[Some(self.scene_attachment(true)), None],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.viewmodel_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("viewmodel_transparent_pass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        self.draw_transparent_meshes(&mut pass, &frame.draws.viewmodel_transparent);
    }

    fn glow_pass(&self, frame: &mut FrameContext<'_>) {
        let draws = &frame.draws;
        let has_glow = frame.quality.glow
            && frame.post.glow_halo > 0.0
            && (draws
                .opaque
                .iter()
                .chain(&draws.transparent)
                .any(|mesh| mesh.is_neon())
                || if frame.still_culled {
                    self.still_meshes.borrow().glows()
                } else {
                    self.opaque_multi.borrow().glows()
                }
                || frame.part_bundle.is_some_and(|bundle| bundle.has_glow()));
        if has_glow {
            self.render_glow(
                &mut frame.encoder,
                &self.targets.hdr_view,
                &draws.opaque,
                &draws.transparent,
                frame
                    .part_bundle
                    .map(|bundle| (bundle, draws.static_cells.as_slice())),
                frame.gpu_culled,
                frame.still_culled,
                frame.particles,
                frame.post.glow_halo,
                frame.post.glow_halo_size,
            );
        }
    }

    fn exposure_pass(&self, frame: &mut FrameContext<'_>) {
        let (automatic, min_exposure, max_exposure, adaptation_speed) =
            self.auto_exposure_settings.get();
        if automatic {
            self.auto_exposure.measure(
                &self.queue,
                &mut frame.encoder,
                min_exposure,
                max_exposure,
                adaptation_speed,
                self.frame_seconds.get(),
                self.world_rect(),
                self.frame_camera.get().lighting_params[0] > 0.5,
            );
        }
    }

    pub(crate) fn wants_lens_output(&self, frame: &FrameContext<'_>) -> bool {
        #[cfg(feature = "render-post")]
        {
            if let Some(fog) = self.place_fog.get()
                && fog.diffusion > 0.0
                && frame.quality.glow
                && self.world_variants.fog_in_view()
            {
                return true;
            }
            if frame.quality.motion_blur_samples > 0
                && frame.post.motion_blur > 0.0
                && !scene_multisampled()
            {
                return true;
            }
            if self.dof_settings.get().is_some() && frame.quality.glow {
                return true;
            }
            if frame.quality.glow
                && (frame.post.wants_rays()
                    || frame.post.wants_bloom()
                    || frame.post.wants_lens_flare())
            {
                return true;
            }
        }
        #[cfg(not(feature = "render-post"))]
        let _ = frame;
        false
    }

    fn tonemap_pass(&mut self, frame: &mut FrameContext<'_>) {
        let followed = !frame.display.last_writer();
        let automatic = self.auto_exposure_settings.get().0;
        let target = if followed {
            self.post.view(frame.display.current)
        } else {
            &frame.frame_view
        };
        if frame.direct_tonemap {
            self.tonemap.ensure_history_bind_groups(
                &self.device,
                self.temporal.history_views(),
                self.temporal.dilated_view(),
                self.auto_exposure.adapted_views(),
            );
            let moving_frames = if crate::render::multisample::world_resolved() {
                4.0
            } else {
                8.0
            };
            self.tonemap.render_history(
                &self.queue,
                &mut frame.encoder,
                target,
                self.exposure.get(),
                automatic && self.auto_exposure.is_primed(),
                self.auto_exposure.adapted_index(),
                self.temporal.written_history(),
                if self.temporal.sharpens() { 1.0 } else { 0.0 },
                moving_frames,
                self.world_texels(),
                self.tonemapper.get(),
                crate::render::post::tonemap::white_balance(
                    frame.post.white_balance[0],
                    frame.post.white_balance[1],
                ),
            );
            frame.display.produced();
            return;
        }
        if self.tonemap_source.borrow().as_ref() != Some(&frame.lens_output) {
            self.tonemap.rebind(
                &self.device,
                &frame.lens_output,
                self.auto_exposure.adapted_views(),
                &self.local_exposure,
            );
            self.local_exposure.rebind(
                &self.device,
                &frame.lens_output,
                self.auto_exposure.adapted_views(),
            );
            *self.tonemap_source.borrow_mut() = Some(frame.lens_output.clone());
        }
        let local_settings = self.local_exposure_settings.get().with_env();
        let local = if local_settings.active() {
            let size = frame.lens_output.texture().size();
            self.local_exposure.build(
                &self.queue,
                &mut frame.encoder,
                size.width,
                size.height,
                self.exposure.get(),
                automatic && self.auto_exposure.is_primed(),
                self.auto_exposure.adapted_index(),
            );
            Some((local_settings, (size.width, size.height)))
        } else {
            None
        };
        self.tonemap.render(
            &self.queue,
            &mut frame.encoder,
            target,
            self.exposure.get(),
            automatic && self.auto_exposure.is_primed(),
            self.auto_exposure.adapted_index(),
            if !frame.temporal && frame.upscaled {
                UPSCALE_SHARPNESS
            } else {
                0.0
            },
            self.tonemapper.get(),
            local,
            crate::render::post::tonemap::white_balance(
                frame.post.white_balance[0],
                frame.post.white_balance[1],
            ),
        );
        frame.display.produced();
    }

    fn edge_smoothing_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.display.edge_smoothing {
            return;
        }
        let next = frame.display.current.other();
        self.post.render_fxaa(
            &mut frame.encoder,
            frame.display.current,
            if frame.display.last_writer() {
                &frame.frame_view
            } else {
                self.post.view(next)
            },
        );
        frame.display.advanced();
    }

    fn place_effects_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.display.place_effects {
            return;
        }
        let next = frame.display.current.other();
        self.post.render(
            &self.queue,
            &mut frame.encoder,
            frame.display.current,
            if frame.display.last_writer() {
                &frame.frame_view
            } else {
                self.post.view(next)
            },
            frame.post,
            [0.0, 0.0],
            self.rect_uv(self.display_rect()),
        );
        frame.display.advanced();
    }

    fn custom_effects_pass(&self, frame: &mut FrameContext<'_>) {
        self.shader_effects(frame);
    }

    fn shader_effects(&self, frame: &mut FrameContext<'_>) {
        let count = frame.display.custom_effects;
        if count == 0 {
            return;
        }
        let effects = self.custom_effects.borrow();
        let Some(effects) = effects.as_ref() else {
            return;
        };
        let depth = self
            .screen_space
            .frame
            .get()
            .wants_depth()
            .then_some(&self.screen_space.depth_view);
        let size = self.post.size();
        for index in 0..count {
            let next = frame.display.current.other();
            let last = frame.display.last_writer();
            effects.run(
                &self.device,
                &self.queue,
                &mut frame.encoder,
                index,
                self.post.view(frame.display.current),
                if last {
                    &frame.frame_view
                } else {
                    self.post.view(next)
                },
                depth,
                size,
            );
            frame.display.advanced();
        }
    }

    fn scene_frames_pass(&mut self, frame: &mut FrameContext<'_>) {
        frame.scene_uvs = self.render_gui_scene_views(&mut frame.encoder, &frame.gui.scene_views);
    }

    pub(super) fn clear_under_interface(&self, frame: &mut FrameContext<'_>) {
        let view = if frame.display.wants_filter() {
            self.post.view(frame.display.current).clone()
        } else {
            frame.frame_view.clone()
        };
        let _ = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("interface_only_clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(frame.background_clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("interface_only_clear"),
                ..Default::default()
            });
    }

    fn interface_pass(&mut self, frame: &mut FrameContext<'_>) -> Result<()> {
        let gui_texture = if frame.display.wants_filter() {
            self.post.texture(frame.display.current).clone()
        } else {
            frame.frame_texture.clone()
        };
        let gui_view = if frame.display.wants_filter() {
            self.post.gui_view(frame.display.current)
        } else {
            frame
                .frame_texture
                .create_view(&wgpu::TextureViewDescriptor {
                    label: Some("frame_gui_view"),
                    format: Some(self.gui_surface_format),
                    ..Default::default()
                })
        };
        self.draw_probe_dots(&mut frame.encoder, &gui_view, frame.view_projection);
        self.draw_view_pass(&mut frame.encoder, &gui_view, frame.view_projection);
        self.draw_overlay_lines(&mut frame.encoder, &gui_view, frame.view_projection);
        self.draw_world_surfaces(&mut frame.encoder, &gui_view, frame.view_projection);
        self.draw_editor_gizmo(&mut frame.encoder, &gui_view);
        self.draw_gui(
            &mut frame.encoder,
            &gui_view,
            Some(&gui_texture),
            frame.gui,
            &frame.scene_uvs,
        )
    }

    fn accessibility_filter_pass(&self, frame: &mut FrameContext<'_>) {
        if !frame.display.wants_filter() {
            return;
        }
        self.post.render(
            &self.queue,
            &mut frame.encoder,
            frame.display.current,
            &frame.frame_view,
            effects::PostProcess::default(),
            frame.display.filter,
            [0.0, 0.0, 1.0, 1.0],
        );
    }

    pub(super) fn run_graph_pass(&self, pass: usize, step: usize, frame: &mut FrameContext<'_>) {
        use crate::render::graph::{Resource, Scope};
        let mut graph = self.graph.borrow_mut();
        let contract = graph.contract(step).clone();
        if self.secondary_view.get() && contract.scope == Scope::Frame {
            return;
        }
        let Some(&picture) = contract.writes.first() else {
            return;
        };
        let modifies = contract.reads.contains(&picture);
        let depth = contract
            .reads
            .contains(&Resource::SceneDepth)
            .then_some(&self.screen_space.depth_view);
        let exposure = self.exposure.get();
        let time = self.frame_seconds.get();
        let device = &self.device;
        let transient = graph.transient_at(step);
        let mut targets = self.graph_targets.borrow_mut();
        let (input, input_format, output, output_format, size) = match picture {
            Resource::Display => {
                let size = self.post.size();
                let output = if frame.display.last_writer() {
                    frame.frame_view.clone()
                } else if modifies {
                    self.post.view(frame.display.current.other()).clone()
                } else {
                    self.post.view(frame.display.current).clone()
                };
                let output_format = if frame.display.last_writer() {
                    self.config.format
                } else {
                    self.post.format()
                };
                let (input, input_format) = if modifies {
                    (
                        self.post.view(frame.display.current).clone(),
                        self.post.format(),
                    )
                } else {
                    (
                        frame.lens_output.clone(),
                        frame.lens_output.texture().format(),
                    )
                };
                (Some(input), input_format, output, output_format, size)
            }
            Resource::LensColor => {
                let like = frame.lens_output.texture().clone();
                let transient = transient.expect("the plan gives a lens writer its target");
                let output = graph_target(
                    device,
                    targets.slot(transient.kind, transient.slot),
                    &like,
                    "graph_lens",
                );
                let input = if modifies {
                    Some(frame.lens_output.clone())
                } else if contract.reads.contains(&Resource::SceneColor) {
                    Some(self.targets.hdr_view.clone())
                } else {
                    None
                };
                let size = like.size();
                (
                    input,
                    like.format(),
                    output,
                    like.format(),
                    (size.width, size.height),
                )
            }
            Resource::SceneColor => {
                let like = self.targets.hdr_texture.clone();
                let size = like.size();
                if modifies {
                    let transient = transient.expect("the plan gives a scene modifier its target");
                    let output = graph_target(
                        device,
                        targets.slot(transient.kind, transient.slot),
                        &like,
                        "graph_scene",
                    );
                    (
                        Some(self.targets.hdr_view.clone()),
                        like.format(),
                        output,
                        like.format(),
                        (size.width, size.height),
                    )
                } else {
                    (
                        None,
                        like.format(),
                        self.targets.hdr_view.clone(),
                        like.format(),
                        (size.width, size.height),
                    )
                }
            }
            _ => return,
        };
        drop(targets);
        let extracted = std::mem::take(graph.extracted_mut());
        {
            let mut context = crate::render::graph::PassContext {
                device: &self.device,
                queue: &self.queue,
                encoder: &mut frame.encoder,
                input: input.as_ref(),
                input_format,
                output: &output,
                output_format,
                depth,
                size,
                exposure,
                time,
                extracted: &extracted,
            };
            graph.pass_mut(pass).record(&mut context);
        }
        *graph.extracted_mut() = extracted;
        match picture {
            Resource::Display if modifies => frame.display.advanced(),
            Resource::Display => frame.display.produced(),
            Resource::LensColor => frame.lens_output = output,
            Resource::SceneColor if modifies => {
                let transient = transient.expect("the plan gave it its target");
                let mut targets = self.graph_targets.borrow_mut();
                let (scene, _) = targets
                    .slot(transient.kind, transient.slot)
                    .as_ref()
                    .expect("the pass wrote it");
                frame.encoder.copy_texture_to_texture(
                    scene.as_image_copy(),
                    self.targets.hdr_texture.as_image_copy(),
                    scene.size(),
                );
            }
            _ => {}
        }
    }
}
