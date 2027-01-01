pub(super) mod assemble;
pub(super) mod budgets;
pub(super) mod configure;
pub(crate) mod device;
pub(crate) mod device_health;
pub use device_health::DeviceLost;
pub mod gpu_scopes;
pub(super) mod gpu_timer;
pub(crate) mod paced;
#[cfg(target_family = "wasm")]
pub mod page_pipelines;
pub(crate) mod pipeline_cache;
mod rebuild;

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use crate::panel_draw::PanelMips;
use crate::render::effects;
use crate::render::frame::submitter::{GpuSubmitter, GuardedQueue};
use crate::render::frame::targets::FrameTargets;
use crate::render::geometry::bundle::OpaqueBundleCache;
use crate::render::geometry::dynamic_instances::DynamicInstances;
use crate::render::geometry::gpu_cull::GpuCull;
use crate::render::geometry::impostors::Impostors;
use crate::render::geometry::model_uniforms::ModelUniformPool;
use crate::render::geometry::skinning::PendingSkinning;
use crate::render::gfx::assemble::CameraBindResources;
use crate::render::gfx::device_health::DeviceHealth;
use crate::render::gfx::gpu_timer::{GpuPassTimings, GpuTimer};
use crate::render::gui::GuiPipeline;
use crate::render::gui::world_surfaces::WorldSurfaces;
use crate::render::lighting::environment_capture::EnvironmentCapture;
use crate::render::lighting::light_clusters::LightClusters;
use crate::render::lighting::light_probes::ReflectionProbes;
use crate::render::lighting::light_textures::LightTextures;
use crate::render::lighting::light_tree::LightTree;
use crate::render::lighting::probes::ProbeVolumes;
use crate::render::lighting::probes::bake::{BakeJob, BakeKit};
#[cfg(feature = "render-shadows")]
use crate::render::lighting::shadow::{LocalShadows, SunShadows};
use crate::render::materials::decals::{DecalTextures, Decals};
use crate::render::materials::material_library::MaterialPacks;
use crate::render::materials::material_variants::MaterialRows;
#[cfg(feature = "particles")]
use crate::render::particles::gpu_particles::{GpuParticlePipelines, GpuParticles};
use crate::render::particles::ribbons::Ribbons;
#[cfg(feature = "render-post")]
use crate::render::post::bloom::Bloom;
use crate::render::post::custom_effects::CustomEffects;
#[cfg(feature = "render-post")]
use crate::render::post::dof::DepthOfField;
use crate::render::post::exposure::AutoExposure;
use crate::render::post::glow::Glow;
#[cfg(feature = "render-post")]
use crate::render::post::lens_flare::LensFlare;
#[cfg(feature = "render-post")]
use crate::render::post::motion_blur::MotionBlur;
use crate::render::post::place_post::DepthOfFieldSettings;
use crate::render::post::post_process::PostProcessPass;
use crate::render::post::screen_space::ScreenSpace;
#[cfg(feature = "render-post")]
use crate::render::post::sun_rays::SunRays;
use crate::render::post::temporal::TemporalState;
use crate::render::post::tonemap::{Tonemap, Tonemapper};
use crate::render::post::upscale::{RenderScale, SpatialUpscale};
use crate::render::scene_view::SceneViews;
use crate::render::schedule::Pass;
use crate::render::sky::atmosphere::{Atmosphere, AtmosphereFrame};
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::clouds::Clouds;
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::volumetric_fog::VolumetricFog;
#[cfg(feature = "render-water")]
use crate::render::terrain::caustics::Caustics;
#[cfg(feature = "render-terrain")]
use crate::render::terrain::surface::TerrainPipelines;
#[cfg(feature = "render-water")]
use crate::render::terrain::water::Water;
use crate::render::translucency::oit::Oit;
use crate::render::translucency::transmission::Transmission;
use crate::render::uniforms::CameraUniforms;
use crate::render::world_variants::WorldVariants;
use crate::render::{gpu_lease, gui_images, overlay};

#[derive(Clone, Copy)]
pub struct RenderTimings {
    pub cull_ms: f64,
    pub acquire_ms: f64,
    pub local_shadow_ms: f64,
    pub sun_shadow_ms: f64,
    pub opaque_ms: f64,
    pub transparent_ms: f64,
    pub glow_ms: f64,
    pub post_ms: f64,
    pub gui_ms: f64,
    pub submit_ms: f64,
    pub static_instances: usize,
    pub pass_cpu_ms: [f64; Pass::COUNT],
    pub gpu: Option<GpuPassTimings>,
}

impl Default for RenderTimings {
    fn default() -> Self {
        Self {
            cull_ms: 0.0,
            acquire_ms: 0.0,
            local_shadow_ms: 0.0,
            sun_shadow_ms: 0.0,
            opaque_ms: 0.0,
            transparent_ms: 0.0,
            glow_ms: 0.0,
            post_ms: 0.0,
            gui_ms: 0.0,
            submit_ms: 0.0,
            static_instances: 0,
            pass_cpu_ms: [0.0; Pass::COUNT],
            gpu: None,
        }
    }
}

impl RenderTimings {
    #[cfg(all(feature = "xr", not(target_os = "android")))]
    pub(crate) fn add_view(&mut self, view: Self) {
        self.cull_ms += view.cull_ms;
        self.acquire_ms += view.acquire_ms;
        self.local_shadow_ms += view.local_shadow_ms;
        self.sun_shadow_ms += view.sun_shadow_ms;
        self.opaque_ms += view.opaque_ms;
        self.transparent_ms += view.transparent_ms;
        self.glow_ms += view.glow_ms;
        self.post_ms += view.post_ms;
        self.gui_ms += view.gui_ms;
        self.submit_ms += view.submit_ms;
        self.static_instances = self.static_instances.max(view.static_instances);
        for (total, ms) in self.pass_cpu_ms.iter_mut().zip(view.pass_cpu_ms) {
            *total += ms;
        }
        self.gpu = view.gpu;
    }
    pub(super) fn gather_pass_buckets(&mut self) {
        let ms = |pass: Pass| self.pass_cpu_ms[pass.index()];
        #[cfg(feature = "render-shadows")]
        {
            self.local_shadow_ms = ms(Pass::LocalShadows);
            self.sun_shadow_ms = ms(Pass::SunShadows);
        }
        self.opaque_ms = atmosphere_ms(&ms)
            + ms(Pass::EnvironmentCapture)
            + water_ms(&ms)
            + ms(Pass::Cull)
            + ms(Pass::Prepass)
            + ms(Pass::DepthPyramid)
            + ms(Pass::ScreenLighting)
            + ms(Pass::Opaque);
        #[cfg(feature = "particles")]
        {
            self.transparent_ms += ms(Pass::Particles);
        }
        self.opaque_ms += ms(Pass::LightClusters);
        self.opaque_ms += ms(Pass::ReflectionProbes);
        #[cfg(feature = "render-reflections")]
        {
            self.transparent_ms += ms(Pass::Reflections);
        }
        self.transparent_ms +=
            ms(Pass::SceneSurfaces) + ms(Pass::Translucent) + ms(Pass::Viewmodel);
        self.glow_ms = ms(Pass::Glow);
        self.post_ms = ms(Pass::TemporalResolve)
            + lens_ms(&ms)
            + ms(Pass::Exposure)
            + ms(Pass::Tonemap)
            + ms(Pass::EdgeSmoothing)
            + ms(Pass::PlaceEffects);
        self.gui_ms = ms(Pass::SceneFrames) + ms(Pass::Interface) + ms(Pass::AccessibilityFilter);
    }
}

pub(super) enum RenderTarget {
    Surface(wgpu::Surface<'static>),
    Offscreen(wgpu::Texture),
    Detached,
}

pub(super) struct FrameCapture {
    pub(super) path: Option<std::path::PathBuf>,
    pub(super) schedule: RefCell<Vec<u32>>,
    pub(super) frame: Cell<u32>,
    pub(super) complete: Arc<std::sync::atomic::AtomicBool>,
    pub(super) numbered: bool,
}

impl FrameCapture {
    pub(super) fn from_environment() -> Self {
        Self {
            path: asterune_env::CAPTURE_PATH.os().map(Into::into),
            numbered: asterune_env::CAPTURE_FRAMES
                .string()
                .is_some_and(|value| !value.trim().is_empty()),
            schedule: RefCell::new(capture_schedule()),
            frame: Cell::new(0),
            complete: Arc::default(),
        }
    }
}

fn capture_schedule() -> Vec<u32> {
    let mut frames: Vec<u32> = asterune_env::CAPTURE_FRAMES
        .string()
        .map(|value| value.split(',').flat_map(capture_entry).collect())
        .unwrap_or_default();
    if frames.is_empty() {
        frames.push(asterune_env::CAPTURE_FRAME.parse().unwrap_or(120));
    }
    frames.sort_unstable();
    frames.dedup();
    frames.reverse();
    frames
}

fn capture_entry(entry: &str) -> Vec<u32> {
    let entry = entry.trim();
    let (range, step) = entry.split_once('/').unwrap_or((entry, "1"));
    let step: u32 = step.trim().parse().unwrap_or(1).max(1);
    match range.split_once('-') {
        Some((first, last)) => match (first.trim().parse::<u32>(), last.trim().parse::<u32>()) {
            (Ok(first), Ok(last)) if first <= last => {
                (first..=last).step_by(step as usize).collect()
            }
            _ => Vec::new(),
        },
        None => range.parse().ok().into_iter().collect(),
    }
}

pub(super) struct Skybox {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) world_pipeline: Option<wgpu::RenderPipeline>,
    pub(super) uniforms: wgpu::Buffer,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) layout: wgpu::BindGroupLayout,
    pub(super) sampler: wgpu::Sampler,
    pub(super) texture: wgpu::Texture,
}

pub(super) struct WorldPipelines {
    pub(super) world: wgpu::RenderPipeline,
    pub(super) scene: Option<ScenePipelines>,
    pub(super) fade: [[wgpu::RenderPipeline; 2]; 2],
    pub(super) fade_prepass: [wgpu::RenderPipeline; 2],
    pub(super) static_world: wgpu::RenderPipeline,
    pub(super) moving_world: wgpu::RenderPipeline,
    pub(super) prepass: wgpu::RenderPipeline,
    pub(super) prepass_solid: wgpu::RenderPipeline,
    pub(super) static_prepass: wgpu::RenderPipeline,
    pub(super) static_prepass_solid: wgpu::RenderPipeline,
    pub(super) transparent: wgpu::RenderPipeline,
    pub(super) additive: wgpu::RenderPipeline,
    pub(super) premultiplied_alpha: wgpu::RenderPipeline,
    pub(super) multiply: wgpu::RenderPipeline,
    #[cfg(feature = "particles")]
    pub(super) particle_instanced: [wgpu::RenderPipeline; effects::BlendMode::COUNT],
    #[cfg(feature = "particles")]
    pub(super) particle_mesh: wgpu::RenderPipeline,
    #[cfg(feature = "particles")]
    pub(super) particle_motion: Option<wgpu::RenderPipeline>,
}

pub(super) struct ScenePipelines {
    pub(super) world: wgpu::RenderPipeline,
    pub(super) prepass: wgpu::RenderPipeline,
    pub(super) prepass_solid: wgpu::RenderPipeline,
}

impl WorldPipelines {
    pub(super) fn scene_world(&self) -> &wgpu::RenderPipeline {
        self.scene
            .as_ref()
            .map_or(&self.world, |scene| &scene.world)
    }

    pub(super) fn scene_prepass(&self, masked: bool) -> &wgpu::RenderPipeline {
        let (cut_out, solid) = match &self.scene {
            Some(scene) => (&scene.prepass, &scene.prepass_solid),
            None => (&self.prepass, &self.prepass_solid),
        };
        if masked { cut_out } else { solid }
    }
}

#[cfg(feature = "render-shadows")]
pub(super) struct ShadowPipelines {
    pub(super) sun: wgpu::RenderPipeline,
    pub(super) sun_solid: wgpu::RenderPipeline,
    pub(super) static_sun: wgpu::RenderPipeline,
    pub(super) static_sun_solid: wgpu::RenderPipeline,
    pub(super) point: wgpu::RenderPipeline,
    pub(super) point_solid: wgpu::RenderPipeline,
    pub(super) static_point: wgpu::RenderPipeline,
}

pub struct Gfx {
    pub(super) target: RenderTarget,
    pub device: wgpu::Device,
    pub queue: GuardedQueue,
    pub(crate) model_uniforms: RefCell<ModelUniformPool>,
    pub(super) config: wgpu::SurfaceConfiguration,
    present_modes: Vec<wgpu::PresentMode>,
    pub(super) adapter: Option<wgpu::Adapter>,
    pub(super) gui_surface_format: wgpu::TextureFormat,
    pub(super) impostors: Impostors,
    pub(super) render_scale: RenderScale,
    pub(super) spatial_upscale: SpatialUpscale,
    pub(super) msaa_resolve: Option<crate::render::post::msaa_resolve::MsaaResolve>,
    pub(super) pipelines: WorldPipelines,
    #[cfg(feature = "render-shadows")]
    pub(super) shadow_pipelines: ShadowPipelines,
    pub(super) skybox: Skybox,
    pub(super) overlay: overlay::OverlayLines,
    pub(super) view_pass: super::view_pass::ViewPassState,
    pub(super) probe_dots: super::probe_dots::ProbeDots,
    pub(super) gui: GuiPipeline,
    pub(super) glow: Glow,
    #[cfg(feature = "render-water")]
    pub(super) water: Water,
    pub(super) post: PostProcessPass,
    pub(super) model_bgl: wgpu::BindGroupLayout,
    pub(super) static_model_buf: wgpu::Buffer,
    pub(super) static_model_bg: wgpu::BindGroup,
    camera_buf: wgpu::Buffer,
    pub(super) temporal_view_buf: wgpu::Buffer,
    pub(super) temporal: TemporalState,
    pub(super) legacy_light_grid_buf: wgpu::Buffer,
    light_grid_copies: RefCell<Vec<effects::LegacyLightGridUpload>>,
    pub(super) local_light_buf: wgpu::Buffer,
    pub(super) light_tree_buf: wgpu::Buffer,
    pub(super) light_tree: RefCell<LightTree>,
    pub(super) camera_bgs: [wgpu::BindGroup; 2],
    #[cfg(feature = "render-shadows")]
    pub(super) sun_shadows: SunShadows,
    pub(super) targets: FrameTargets,
    pub(super) tonemap: Tonemap,
    pub(super) camera_bgl: wgpu::BindGroupLayout,
    #[cfg(feature = "render-shadows")]
    pub(super) shadow_camera_bgl: wgpu::BindGroupLayout,
    pub(super) camera_resources: CameraBindResources,
    pub(super) dynamic_gi: crate::render::lighting::dynamic_gi::DynamicGi,
    material_library: MaterialPacks,
    texture_anisotropy: u16,
    pub(super) dynamic_opaque: DynamicInstances,
    pub(super) oit_instances: [RefCell<DynamicInstances>; 2],
    pub(super) opaque_multi: RefCell<super::geometry::multi_draw::MultiDrawMeshes>,
    pub(super) still_meshes: RefCell<super::geometry::still_meshes::StillMeshes>,
    pub(super) frame_serial: Cell<u64>,
    pub(super) multi_draw_rebuilt_at: Cell<u64>,
    pub(super) geometry_arena: RefCell<super::geometry::multi_draw::GeometryArena>,
    #[cfg(feature = "render-reflections")]
    pub(super) ray_tracing: Option<super::ray_tracing::RayTracing>,
    pub(super) opaque_bundles: [OpaqueBundleCache; 4],
    pub(super) prepass_drawn: Cell<bool>,
    pub(crate) opaque_after_prepass: Cell<bool>,
    pub(super) prepass_bundles: [OpaqueBundleCache; 4],
    pub(super) screen_space: ScreenSpace,
    pub(super) screen_space_enabled: Cell<bool>,
    pub(super) world_bind_generation: Cell<u64>,
    pub(super) reflection_probes: ReflectionProbes,
    #[cfg(feature = "render-reflections")]
    pub(super) planar_mirrors: crate::render::post::planar_reflection::PlanarMirrors,
    #[cfg(feature = "render-reflections")]
    pub(super) planar_batched: RefCell<super::geometry::multi_draw::MultiDrawMeshes>,
    pub(super) material_rows: RefCell<MaterialRows>,
    pub(super) transmission: Transmission,
    #[cfg(feature = "render-terrain")]
    pub(super) terrain: TerrainPipelines,
    pub(super) world_variants: WorldVariants,
    #[cfg(feature = "render-water")]
    pub(super) caustics: Caustics,
    pub(super) oit: Option<Oit>,
    pub(super) decals: Decals,
    pub(super) decal_textures: DecalTextures,
    pub(super) frame_camera: Cell<CameraUniforms>,
    pub(super) view_distance: Cell<f32>,
    pub(super) static_world_version: Cell<u64>,
    pub(super) light_textures: LightTextures,
    pub(super) probe_volumes: ProbeVolumes,
    pub(super) lightmaps: crate::render::lighting::lightmaps::Lightmaps,
    pub(super) bake: Option<Box<BakeJob>>,
    #[cfg_attr(not(feature = "render-shadows"), allow(dead_code))]
    pub(super) bake_kit: Option<BakeKit>,
    #[cfg(feature = "render-shadows")]
    pub(super) point_shadows: LocalShadows,
    #[cfg(feature = "render-shadows")]
    pub(super) projected_shadows: LocalShadows,
    #[cfg(feature = "render-shadows")]
    pub(super) local_shadows_dirty: Cell<bool>,
    pub(super) static_bundle_present: Cell<bool>,
    pub(super) atmosphere: Atmosphere,
    atmosphere_frame: Cell<AtmosphereFrame>,
    #[cfg(feature = "render-atmosphere")]
    pub(super) clouds: Clouds,
    #[cfg(feature = "render-atmosphere")]
    pub(super) volumetric_fog: VolumetricFog,
    #[cfg(all(feature = "particles", not(feature = "render-atmosphere")))]
    fog_emission_stand_in: wgpu::Buffer,
    #[cfg(feature = "particles")]
    pub(super) gpu_particle_pipelines: Option<GpuParticlePipelines>,
    #[cfg(feature = "particles")]
    pub(super) gpu_particles: Option<GpuParticles>,
    pub(super) ribbons: Ribbons,
    pub(super) gpu_cull: Option<GpuCull>,
    pub(super) entity_cull: Option<super::geometry::entity_meshes::EntityCullPipelines>,
    pub(super) entity_meshes: Option<super::geometry::entity_meshes::EntityMeshes>,
    pub(super) lod_offset: glam::Vec3,
    pub(crate) pending_skinning: PendingSkinning,
    pub(super) light_clusters: LightClusters,
    #[cfg(feature = "render-post")]
    pub(super) bloom: Bloom,
    #[cfg(feature = "render-post")]
    pub(super) sun_rays: SunRays,
    #[cfg(feature = "render-post")]
    pub(super) lens_flare: LensFlare,
    #[cfg(feature = "render-post")]
    pub(super) motion_blur: MotionBlur,
    #[cfg(feature = "render-post")]
    pub(super) fog_diffusion: crate::render::post::fog_diffusion::FogDiffusion,
    pub(super) environment_textures: [wgpu::Texture; 2],
    pub(super) environment_capture: EnvironmentCapture,
    pub(super) active_environment: Cell<usize>,
    pub(super) custom_environment: Cell<bool>,
    #[cfg(feature = "render-atmosphere")]
    pub(super) skybox_light: Cell<crate::render::lighting::environment_maps::SkyboxLight>,
    pub(super) white_texture_view: wgpu::TextureView,
    pub(super) no_previous_positions_view: wgpu::TextureView,
    pub(super) flat_normal_view: wgpu::TextureView,
    pub(super) sampler_repeat: wgpu::Sampler,
    pub(super) sampler_clamp: wgpu::Sampler,
    pub(super) capture: FrameCapture,
    pub(super) frame_stream: std::cell::RefCell<super::frame_stream::FrameStream>,
    pub(super) exposure: Cell<f32>,
    pub(super) sun_light: Cell<glam::Vec3>,
    pub(super) auto_exposure: AutoExposure,
    pub(super) local_exposure: crate::render::post::local_exposure::LocalExposure,
    pub(super) weather: Cell<[f32; 3]>,
    pub(super) snow: Cell<f32>,
    pub(super) place_fog: Cell<Option<crate::render::sky::fog_layer::FogSettings>>,
    pub(super) local_exposure_settings:
        Cell<crate::render::post::local_exposure::LocalExposureSettings>,
    pub(super) auto_exposure_settings: Cell<(bool, f32, f32, f32)>,
    pub(super) frame_seconds: Cell<f32>,
    #[cfg(feature = "render-post")]
    pub(super) dof: DepthOfField,
    pub(super) dof_settings: Cell<Option<DepthOfFieldSettings>>,
    pub(super) tonemapper: Cell<Tonemapper>,
    pub(super) tonemap_source: RefCell<Option<wgpu::TextureView>>,
    pub(super) graph: RefCell<crate::render::graph::RenderGraph>,
    pub(super) plan: RefCell<Vec<crate::render::frame::passes::PlanStep>>,
    pub(super) graph_targets: RefCell<crate::render::frame::passes::GraphTargets>,
    pub(super) render_timings: Cell<RenderTimings>,
    pub(super) gpu_timer: Option<GpuTimer>,
    pub(super) gpu_scopes: Option<gpu_scopes::GpuScopes>,
    pub(super) submitter: Option<std::rc::Rc<GpuSubmitter>>,
    pub(super) timer_owed: Cell<bool>,
    pub(super) threaded_submit: Cell<bool>,
    pub(super) drawing_world_view: Cell<bool>,
    pub(super) keep_scene_first: Cell<bool>,
    device_health: DeviceHealth,
    pub(super) surface_frames_skipped: Cell<u32>,
    pub(super) instance: Option<wgpu::Instance>,
    pub(super) report_instance: Option<wgpu::Instance>,
    pub(super) gui_scale: f32,
    pub(super) gui_target: Cell<Option<(u32, u32)>>,
    pub(super) secondary_view: Cell<bool>,
    pub(super) culling_mask: Cell<u32>,
    pub(super) custom_effects: std::cell::RefCell<Option<CustomEffects>>,
    pub(super) world_views:
        std::cell::RefCell<std::collections::HashMap<u64, super::world_views::WorldViewPicture>>,
    pub(super) world_view_scene: std::cell::RefCell<Option<wgpu::Texture>>,
    pub(super) panel_mips: std::cell::RefCell<Option<PanelMips>>,
    pub(super) world_surfaces: WorldSurfaces,
    pub(super) editor_gizmo: crate::render::editor_gizmo::EditorGizmoLayer,
    pub(super) window_edge: crate::render::window_edge::WindowEdgeLayer,
    #[cfg(all(feature = "xr", not(target_os = "android")))]
    pub(super) hidden_area: Option<crate::render::frame::visibility::HiddenArea>,
    pub(super) offscreen_readback: Cell<bool>,
    pub(super) world_viewport: Cell<Option<[f32; 4]>>,
    pub(super) history_rect: Cell<Option<[f32; 4]>>,
    pub(super) interface_only: Cell<bool>,
    pub(crate) viewmodel_depth: crate::render::frame::viewmodel_depth::ViewmodelDepth,
    pub(crate) held_world: crate::render::frame::held_world::HeldWorld,
    pub(super) world_clear: Cell<[f32; 4]>,
    pub(super) scene_views: Option<SceneViews>,
    pub(super) gui_images: Option<gui_images::GuiImages>,
    pub(super) gui_image_atlas_unbound: bool,
    _lease: Option<gpu_lease::GpuLease>,
}

impl Drop for Gfx {
    fn drop(&mut self) {
        if let Some(submitter) = &self.submitter {
            submitter.wait();
        }
    }
}

impl Gfx {
    pub fn render_timings(&self) -> RenderTimings {
        self.render_timings.get()
    }

    pub fn multi_draw_stats(&self) -> (usize, usize, usize, usize, u64, u64) {
        let (meshes, calls, commands) = match self.still_meshes.borrow().counts() {
            (0, ..) => self.opaque_multi.borrow().counts(),
            held => held,
        };
        #[cfg(feature = "render-shadows")]
        let (shadows, shadow_cache) = (
            self.sun_shadows
                .multi
                .borrow()
                .iter()
                .map(|batch| batch.counts().1)
                .sum(),
            self.sun_shadows.cache.borrow().bytes(),
        );
        #[cfg(not(feature = "render-shadows"))]
        let (shadows, shadow_cache) = (0, 0);
        (
            meshes,
            calls,
            commands,
            shadows,
            self.geometry_arena.borrow().reserved_bytes() + self.ray_tracing_bytes(),
            shadow_cache,
        )
    }

    #[cfg(all(feature = "xr", not(target_os = "android")))]
    pub fn finish_stereo_timings(&self, mut left: RenderTimings) {
        left.add_view(self.render_timings());
        left.gpu = self.gpu_pass_timings();
        self.render_timings.set(left);
    }

    #[cfg(any(all(feature = "xr", not(target_os = "android")), test))]
    pub fn dynamic_instance_counts(&self) -> (usize, usize) {
        self.dynamic_opaque.counts()
    }

    pub fn set_offscreen_readback(&self, enabled: bool) {
        self.offscreen_readback.set(enabled);
    }

    pub fn set_interface_only(&self, interface_only: bool) {
        self.interface_only.set(interface_only);
    }

    pub fn set_world_viewport(&self, rect: Option<[f32; 4]>) {
        self.world_viewport
            .set(rect.filter(|[.., w, h]| *w >= 1.0 && *h >= 1.0));
    }

    pub fn set_world_clear(&self, color: [f32; 4]) {
        self.world_clear.set(color);
    }

    #[cfg(test)]
    pub(crate) fn scene_draws(&self) -> usize {
        self.scene_views.as_ref().map_or(0, SceneViews::draws)
    }

    #[cfg(test)]
    pub(crate) fn scene_geometry_count(&self) -> usize {
        self.scene_views
            .as_ref()
            .map_or(0, SceneViews::geometry_count)
    }
}

#[cfg_attr(not(feature = "render-atmosphere"), allow(unused_variables))]
fn atmosphere_ms(ms: &impl Fn(Pass) -> f64) -> f64 {
    #[cfg(feature = "render-atmosphere")]
    {
        ms(Pass::Atmosphere) + ms(Pass::Clouds) + ms(Pass::VolumetricFog)
    }
    #[cfg(not(feature = "render-atmosphere"))]
    0.0
}

#[cfg_attr(not(feature = "render-water"), allow(unused_variables))]
fn water_ms(ms: &impl Fn(Pass) -> f64) -> f64 {
    #[cfg(feature = "render-water")]
    {
        ms(Pass::Caustics) + ms(Pass::Ocean)
    }
    #[cfg(not(feature = "render-water"))]
    0.0
}

#[cfg_attr(not(feature = "render-post"), allow(unused_variables))]
fn lens_ms(ms: &impl Fn(Pass) -> f64) -> f64 {
    #[cfg(feature = "render-post")]
    {
        ms(Pass::FogDiffusion)
            + ms(Pass::MotionBlur)
            + ms(Pass::DepthOfField)
            + ms(Pass::HdrEffects)
    }
    #[cfg(not(feature = "render-post"))]
    0.0
}

impl Gfx {
    #[cfg(any(feature = "render-reflections", feature = "render-terrain"))]
    pub(crate) fn keeps_instances_for_ray_tracing(&self) -> bool {
        #[cfg(feature = "render-reflections")]
        {
            self.ray_tracing.is_some()
        }
        #[cfg(not(feature = "render-reflections"))]
        false
    }

    fn ray_tracing_bytes(&self) -> u64 {
        #[cfg(feature = "render-reflections")]
        {
            self.ray_tracing
                .as_ref()
                .map_or(0, super::ray_tracing::RayTracing::reserved_bytes)
        }
        #[cfg(not(feature = "render-reflections"))]
        0
    }
}

impl Gfx {
    #[cfg(feature = "particles")]
    pub(crate) fn fog_particle_emission(&self) -> &wgpu::Buffer {
        #[cfg(feature = "render-atmosphere")]
        {
            &self.volumetric_fog.particle_emission
        }
        #[cfg(not(feature = "render-atmosphere"))]
        {
            &self.fog_emission_stand_in
        }
    }

    #[cfg(feature = "particles")]
    pub(crate) fn fog_rays(&self) -> Option<([[f32; 4]; 4], f32)> {
        #[cfg(feature = "render-atmosphere")]
        {
            self.volumetric_fog.rays()
        }
        #[cfg(not(feature = "render-atmosphere"))]
        None
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct GpuResources {
    pub buffers: usize,
    pub textures: usize,
    pub texture_views: usize,
    pub samplers: usize,
    pub bind_groups: usize,
    pub bind_group_layouts: usize,
    pub render_pipelines: usize,
    pub compute_pipelines: usize,
    pub shader_modules: usize,
    pub allocated_bytes: Option<u64>,
}

impl Gfx {
    pub fn gpu_resources(&self) -> Option<GpuResources> {
        self.report_instance.as_ref()?;
        let hal = self.device.get_internal_counters().hal;
        let live =
            |counter: &wgpu::wgt::InternalCounter| usize::try_from(counter.read()).unwrap_or(0);
        Some(GpuResources {
            buffers: live(&hal.buffers),
            textures: live(&hal.textures),
            texture_views: live(&hal.texture_views),
            samplers: live(&hal.samplers),
            bind_groups: live(&hal.bind_groups),
            bind_group_layouts: live(&hal.bind_group_layouts),
            render_pipelines: live(&hal.render_pipelines),
            compute_pipelines: live(&hal.compute_pipelines),
            shader_modules: live(&hal.shader_modules),
            allocated_bytes: self
                .device
                .generate_allocator_report()
                .map(|allocator| allocator.total_allocated_bytes),
        })
    }
}
