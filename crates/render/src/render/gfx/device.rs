use anyhow::{Context, Result, anyhow};

#[cfg(feature = "render-shadows")]
use crate::mesh::Vertex;
use crate::render::geometry::entity_meshes::{EntityCullPipelines, EntityMeshes};
use crate::render::geometry::gpu_cull::GpuCull;
use crate::render::geometry::impostors::Impostors;
#[cfg(feature = "render-shadows")]
use crate::render::gfx::ShadowPipelines;
use crate::render::gfx::device_health::DeviceHealth;
use crate::render::gfx::gpu_timer::gpu_timer_features;
#[cfg(feature = "render-shadows")]
use crate::render::gfx::pipeline_cache;
use crate::render::gfx::{Gfx, RenderTarget, WorldPipelines};
use crate::render::gui::GuiPipeline;
use crate::render::layout::{self, Shape};
use crate::render::lighting::light_probes::ProbeCapturer;
#[cfg(feature = "render-shadows")]
use crate::render::lighting::shadow::SHADOW_FORMAT;
use crate::render::materials::material_library::LoadedMaterials;
use crate::render::modules::WaterParts;
use crate::render::multisample::{choose_sample_count, scene_multisampled};
#[cfg(feature = "particles")]
use crate::render::particles::gpu_particles::GpuParticlePipelines;
use crate::render::pipelines::{
    create_fade_pipeline, create_particle_pipeline, create_prepass_pipeline,
    create_static_world_pipeline, create_texture, create_world_pipeline,
};
#[cfg(feature = "particles")]
use crate::render::pipelines::{
    create_instanced_particle_pipeline, create_mesh_particle_pipeline,
    create_particle_motion_pipeline,
};
#[cfg(feature = "render-shadows")]
use crate::render::pipelines::{
    create_point_shadow_pipeline, create_static_point_shadow_pipeline,
    create_static_sun_shadow_pipeline,
};
use crate::render::post::glow::Glow;
#[cfg(feature = "render-reflections")]
use crate::render::post::reflections::ray_traced_reflections_wanted;
use crate::render::post::tonemap::HDR_FORMAT;
#[cfg(feature = "render-shadows")]
use crate::render::shaders::SHADOW_SHADER_SOURCE;
use crate::render::shaders::{SKY_SHADER_SOURCE, WORLD_SHADER_SOURCE};
use crate::render::sky::atmosphere::atmosphere_layout_entries;
#[cfg(feature = "render-terrain")]
use crate::render::terrain::surface::{TerrainLayouts, TerrainPipelines};
use crate::render::translucency::oit::Oit;
use crate::render::ui_gfx::Opened;
use crate::render::world_variants::{VariantBuilder, WorldVariants};
use crate::render::{gpu_lease, pipelines};
use crate::settings;

pub(super) const FIRST_FRAME_PIPELINES_AHEAD: bool =
    !cfg!(any(target_os = "android", target_os = "ios"));

pub(super) struct Built {
    pub(super) materials: LoadedMaterials,
    pub(super) pipelines: WorldPipelines,
    #[cfg(feature = "render-shadows")]
    pub(super) shadow_pipelines: ShadowPipelines,
    pub(super) impostors: Impostors,
    pub(super) probe_capturer: ProbeCapturer,
    pub(super) gui: GuiPipeline,
    pub(super) glow: Glow,
    pub(super) oit: Option<Oit>,
    pub(super) gpu_cull: Option<GpuCull>,
    pub(super) entity_cull: Option<EntityCullPipelines>,
    #[cfg(feature = "particles")]
    pub(super) gpu_particle_pipelines: Option<GpuParticlePipelines>,
    #[cfg(feature = "render-terrain")]
    pub(super) terrain: TerrainPipelines,
}

const TRACED: wgpu::ShaderStages = if cfg!(target_family = "wasm") {
    wgpu::ShaderStages::NONE
} else {
    wgpu::ShaderStages::COMPUTE
};

impl Gfx {
    pub fn new(
        window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Clone + Send + Sync + 'static,
        (width, height): (u32, u32),
    ) -> Result<Self> {
        let mut lease = gpu_lease::GpuLease::acquire_if_enforced();
        if let Some((opened, surface)) = Opened::take_for(window.clone()) {
            return Self::new_drawing_to(
                lease,
                opened.instance,
                opened.adapter,
                opened.device,
                opened.queue,
                Output::Surface(surface),
                (width, height),
            );
        }
        on_first_backend(window, |instance, surface, _probed| {
            Self::new_target(
                lease.take(),
                instance,
                Some(surface),
                width,
                height,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            )
        })
    }

    pub fn new_offscreen(width: u32, height: u32) -> Result<Self> {
        Self::new_offscreen_as(width, height, wgpu::TextureFormat::Rgba8UnormSrgb)
    }

    pub fn new_offscreen_as(width: u32, height: u32, format: wgpu::TextureFormat) -> Result<Self> {
        let lease = gpu_lease::GpuLease::acquire_if_enforced();
        Self::new_target(
            lease,
            wgpu::Instance::new(wgpu::InstanceDescriptor {
                flags: instance_flags(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            }),
            None,
            width,
            height,
            format,
        )
    }

    fn new_target(
        lease: Option<gpu_lease::GpuLease>,
        instance: wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
        width: u32,
        height: u32,
        offscreen_format: wgpu::TextureFormat,
    ) -> Result<Self> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            apply_limit_buckets: false,
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface.as_ref(),
            force_fallback_adapter: false,
        }))
        .context("no compatible GPU adapter found")?;
        let (device, queue) = open_device(&adapter)?;
        Self::new_on_device(
            lease,
            instance,
            adapter,
            device,
            queue,
            surface,
            width,
            height,
            offscreen_format,
        )
    }

    pub fn new_on_device(
        lease: Option<gpu_lease::GpuLease>,
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface: Option<wgpu::Surface<'static>>,
        width: u32,
        height: u32,
        offscreen_format: wgpu::TextureFormat,
    ) -> Result<Self> {
        let output = match surface {
            Some(surface) => Output::Surface(surface),
            None => Output::Texture(offscreen_format),
        };
        Self::new_drawing_to(
            lease,
            instance,
            adapter,
            device,
            queue,
            output,
            (width, height),
        )
    }

    pub(super) fn new_drawing_to(
        lease: Option<gpu_lease::GpuLease>,
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        output: Output,
        (width, height): (u32, u32),
    ) -> Result<Self> {
        let started = asterune_platform::time::Instant::now();
        crate::render::compressed::note_device(&device);
        let kept_adapter = adapter.clone();
        let adapter_info = adapter.get_info();
        note_adapter(adapter_info.clone());
        let driver = [adapter_info.driver.trim(), adapter_info.driver_info.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        tracing::info!(
            "GPU adapter: {} ({:?}, {:?}{})",
            adapter_info.name,
            adapter_info.backend,
            adapter_info.device_type,
            if driver.is_empty() {
                String::new()
            } else {
                format!(", driver {driver}")
            }
        );
        let settings = settings::current();
        let samples = choose_sample_count(&adapter, settings);
        tracing::info!(
            "Anti-aliasing: {}, {samples} sample(s) per pixel",
            settings.anti_aliasing().name()
        );
        let pipeline_cache = super::pipeline_cache::PipelineCacheFile::open(&device, &adapter_info)
            .map(std::sync::Arc::new);
        let _cached =
            super::pipeline_cache::scoped(pipeline_cache.as_ref().map(|file| &file.cache));

        let window_instance = (!matches!(output, Output::Texture(_))).then(|| instance.clone());
        let report_instance = instance.clone();
        let mut watched = None;
        let (target, config, available_present_modes) = match output {
            Output::Surface(surface) => {
                let (config, modes) = surface_configuration(&surface, &adapter, (width, height));
                tracing::debug!("Surface present modes: {modes:?}");
                configure_surface(&surface, &device, &config);
                (RenderTarget::Surface(surface), config, modes)
            }
            Output::HandedOver(config, health) => {
                watched = Some(health);
                (RenderTarget::Detached, config, Vec::new())
            }
            Output::Texture(format) => {
                let config = configuration(format, None, (width, height));
                let texture = create_offscreen_target(&device, &config);
                (RenderTarget::Offscreen(texture), config, Vec::new())
            }
        };
        let format = config.format;
        let gui_surface_format = format.remove_srgb_suffix();

        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera_bgl"),
            entries: &with_atmosphere([
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::uniform(26, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::uniform(35, wgpu::ShaderStages::FRAGMENT),
                layout::texture(27, wgpu::ShaderStages::FRAGMENT),
                #[cfg(feature = "render-shadows")]
                layout::depth_texture(1, wgpu::ShaderStages::FRAGMENT).array(),
                #[cfg(feature = "render-shadows")]
                layout::comparison_sampler(2, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT).cube(),
                layout::sampler(4, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(6, wgpu::ShaderStages::VERTEX_FRAGMENT),
                #[cfg(feature = "render-shadows")]
                layout::depth_texture(9, wgpu::ShaderStages::FRAGMENT).cube_array(),
                #[cfg(feature = "render-shadows")]
                layout::comparison_sampler(10, wgpu::ShaderStages::FRAGMENT),
                layout::storage(11, wgpu::ShaderStages::FRAGMENT),
                #[cfg(feature = "render-shadows")]
                layout::depth_texture(12, wgpu::ShaderStages::FRAGMENT).array(),
                #[cfg(feature = "render-shadows")]
                layout::comparison_sampler(13, wgpu::ShaderStages::FRAGMENT),
                #[cfg(feature = "render-shadows")]
                layout::sampler(18, wgpu::ShaderStages::FRAGMENT).non_filtering(),
                layout::storage(20, wgpu::ShaderStages::FRAGMENT),
                layout::storage(21, wgpu::ShaderStages::FRAGMENT),
                layout::texture(23, wgpu::ShaderStages::FRAGMENT).array(),
                layout::texture(24, wgpu::ShaderStages::FRAGMENT).array(),
                layout::texture(25, wgpu::ShaderStages::FRAGMENT).array(),
                layout::texture(39, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(41, wgpu::ShaderStages::FRAGMENT).cube_array(),
                layout::uniform(42, wgpu::ShaderStages::FRAGMENT),
                layout::texture(43, wgpu::ShaderStages::FRAGMENT).array(),
                #[cfg(feature = "render-water")]
                layout::texture(50, wgpu::ShaderStages::FRAGMENT),
                #[cfg(feature = "render-water")]
                layout::uniform(51, wgpu::ShaderStages::FRAGMENT),
                #[cfg(feature = "render-water")]
                layout::uniform(76, wgpu::ShaderStages::FRAGMENT),
                layout::storage(52, wgpu::ShaderStages::FRAGMENT),
                layout::texture(49, wgpu::ShaderStages::FRAGMENT).array(),
                layout::texture(47, wgpu::ShaderStages::FRAGMENT),
                layout::texture(46, wgpu::ShaderStages::VERTEX_FRAGMENT).array(),
                layout::texture(45, wgpu::ShaderStages::FRAGMENT),
                layout::texture(54, wgpu::ShaderStages::FRAGMENT),
                layout::texture(55, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(56, wgpu::ShaderStages::FRAGMENT)
                    .d3()
                    .uint(),
                layout::texture(44, wgpu::ShaderStages::FRAGMENT).array(),
                layout::texture(40, wgpu::ShaderStages::FRAGMENT),
                layout::texture(19, wgpu::ShaderStages::FRAGMENT).cube(),
                layout::texture(70, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(71, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(72, wgpu::ShaderStages::FRAGMENT).array(),
            ])
            .into_iter()
            .chain([
                layout::storage(22, wgpu::ShaderStages::VERTEX_FRAGMENT | TRACED),
                layout::storage(48, wgpu::ShaderStages::FRAGMENT | TRACED),
                layout::texture(73, wgpu::ShaderStages::FRAGMENT),
                layout::texture(74, wgpu::ShaderStages::FRAGMENT).array(),
                #[cfg(feature = "render-water")]
                layout::texture(75, wgpu::ShaderStages::FRAGMENT),
            ])
            .chain(crate::render::lighting::dynamic_gi::gi_layout_entries(
                wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
            ))
            .collect::<Vec<_>>(),
        });
        #[cfg(feature = "render-shadows")]
        let shadow_camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow_camera_bgl"),
            entries: &[layout::uniform(0, wgpu::ShaderStages::VERTEX)],
        });
        #[cfg(not(feature = "render-shadows"))]
        let shadow_camera_bgl: crate::render::modules::ShadowCameraLayout = ();
        let model_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(2, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT),
                layout::texture(4, wgpu::ShaderStages::FRAGMENT),
                layout::texture(5, wgpu::ShaderStages::FRAGMENT),
                layout::texture(6, wgpu::ShaderStages::VERTEX).unfilterable(),
            ],
        });
        let sky_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky_bgl"),
            entries: &with_atmosphere([
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT).cube(),
                layout::sampler(2, wgpu::ShaderStages::FRAGMENT),
            ]),
        });

        let (world_shader, sky_shader, shadow_shader) = asterune_platform::thread::scope(|scope| {
            let device = &device;
            let sky = super::pipeline_cache::spawn(scope, move || {
                crate::render::builtin_shaders::module(device, "sky_shader", SKY_SHADER_SOURCE)
            });
            #[cfg(feature = "render-shadows")]
            let shadow = super::pipeline_cache::spawn(scope, move || {
                crate::render::builtin_shaders::module(
                    device,
                    "shadow_shader",
                    SHADOW_SHADER_SOURCE,
                )
            });
            let world =
                crate::render::builtin_shaders::module(device, "world_shader", WORLD_SHADER_SOURCE);
            #[cfg(feature = "render-shadows")]
            let shadow_shader = super::pipeline_cache::join(shadow);
            #[cfg(not(feature = "render-shadows"))]
            let shadow_shader = ();
            (world, super::pipeline_cache::join(sky), shadow_shader)
        });
        #[cfg(not(feature = "render-shadows"))]
        let () = shadow_shader;

        let world_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world_layout"),
            bind_group_layouts: &[Some(&camera_bgl), Some(&model_bgl)],
            immediate_size: 0,
        });
        #[cfg(feature = "render-shadows")]
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow_layout"),
            bind_group_layouts: &[Some(&shadow_camera_bgl), Some(&model_bgl)],
            immediate_size: 0,
        });
        let white = create_texture(&device, &queue, &[255, 255, 255, 255], 1);
        let (width, height) = (config.width, config.height);
        #[cfg(any(feature = "particles", feature = "render-reflections"))]
        let profile = settings::current().profile();
        #[cfg(feature = "render-terrain")]
        let terrain_layouts = TerrainLayouts::new(&device, &camera_bgl, &model_bgl);
        #[cfg_attr(not(feature = "render-water"), allow(unused_variables))]
        let world_variants = {
            let (device, world_layout) = (device.clone(), world_layout.clone());
            #[cfg(feature = "render-terrain")]
            let terrain_layout = terrain_layouts.pipeline.clone();
            let pipeline_cache = pipeline_cache.clone();
            move |water: &WaterParts| {
                WorldVariants::new(VariantBuilder {
                    device,
                    world_layout,
                    #[cfg(feature = "render-terrain")]
                    terrain_layout,
                    #[cfg(feature = "render-water")]
                    water_layouts: water.water.layouts.clone(),
                    #[cfg(feature = "render-water")]
                    water_format: water.water.format,
                    pipeline_cache,
                })
            }
        };
        let mut gfx = asterune_platform::thread::scope(|scope| {
            let finish = {
                let (device, queue) = (device.clone(), queue.clone());
                let (camera_bgl, model_bgl) = (camera_bgl.clone(), model_bgl.clone());
                let sky_shader = sky_shader.clone();
                #[allow(clippy::clone_on_copy)]
                let shadow_camera_bgl = shadow_camera_bgl.clone();
                #[cfg(all(feature = "render-terrain", feature = "render-gi"))]
                let terrain_look = terrain_layouts.look.clone();
                move |built| {
                    Self::new_finish(
                        device,
                        queue,
                        target,
                        config,
                        format,
                        gui_surface_format,
                        camera_bgl,
                        model_bgl,
                        sky_bgl,
                        shadow_camera_bgl,
                        #[cfg(all(feature = "render-terrain", feature = "render-gi"))]
                        terrain_look,
                        sky_shader,
                        built,
                        lease,
                        watched,
                        world_variants,
                    )
                }
            };
            let (device, queue) = (&device, &queue);
            let (world_layout, world_shader) = (&world_layout, &world_shader);
            #[cfg(feature = "render-shadows")]
            let (shadow_layout, shadow_shader) = (&shadow_layout, &shadow_shader);
            #[cfg(feature = "particles")]
            let camera_bgl = &camera_bgl;
            let model_bgl = &model_bgl;
            #[cfg(feature = "render-terrain")]
            let shadow_camera_bgl = &shadow_camera_bgl;
            let (white, adapter) = (&white, &adapter);
            #[cfg(any(feature = "particles", feature = "render-reflections"))]
            let profile = &profile;
            let pool =
                super::pipeline_cache::Pool::new(scope, super::pipeline_cache::builder_threads());
            macro_rules! build {
                ($body:expr) => {
                    pool.submit(move || $body)
                };
            }
            let world_pipeline = build!(create_world_pipeline(
                device,
                world_layout,
                world_shader,
                HDR_FORMAT,
                false
            ));
            let materials = build!(LoadedMaterials::new(device, queue));
            let scene_pipelines = crate::render::multisample::world_resolved().then(|| {
                let prepass = |fragment| {
                    build!(create_prepass_pipeline(
                        device,
                        world_layout,
                        world_shader,
                        false,
                        fragment,
                        crate::render::multisample::sample_count(),
                    ))
                };
                let world = build!(pipelines::create_scene_world_pipeline(
                    device,
                    world_layout,
                    world_shader,
                    HDR_FORMAT,
                    true,
                ));
                (world, prepass(Some("fs_depth_mask")), prepass(None))
            });
            let fade_pipelines = [false, true].map(|after_prepass| {
                ["fs_fade", "fs_fade_out"].map(|fragment| {
                    build!(create_fade_pipeline(
                        device,
                        world_layout,
                        world_shader,
                        fragment,
                        after_prepass
                    ))
                })
            });
            let impostors = build!(Impostors::new(
                device,
                world_layout,
                world_shader,
                model_bgl,
                white,
            ));
            let static_world_pipeline = build!(create_static_world_pipeline(
                device,
                world_layout,
                world_shader,
                HDR_FORMAT
            ));
            let moving_world_pipeline = build!(pipelines::create_moving_world_pipeline(
                device,
                world_layout,
                world_shader,
                HDR_FORMAT
            ));
            let prepass_pipelines = [
                (false, Some("fs_depth_mask")),
                (false, None),
                (true, Some("fs_depth_mask")),
                (true, None),
            ]
            .map(|(static_only, fragment)| {
                build!(create_prepass_pipeline(
                    device,
                    world_layout,
                    world_shader,
                    static_only,
                    fragment,
                    crate::render::multisample::world_sample_count(),
                ))
            });
            let fade_prepass_pipelines = ["fs_depth_fade", "fs_depth_fade_out"].map(|fragment| {
                build!(create_prepass_pipeline(
                    device,
                    world_layout,
                    world_shader,
                    false,
                    Some(fragment),
                    crate::render::multisample::world_sample_count(),
                ))
            });
            let probe_capturer = build!(ProbeCapturer::new(device, world_layout, world_shader));
            let transparent_pipeline = build!(create_world_pipeline(
                device,
                world_layout,
                world_shader,
                HDR_FORMAT,
                true
            ));
            let particle_blends = [
                wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                },
                wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                },
                wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Dst,
                        dst_factor: wgpu::BlendFactor::Zero,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::REPLACE,
                },
            ];
            let particle_pipelines = particle_blends.map(|blend| {
                build!(create_particle_pipeline(
                    device,
                    world_layout,
                    world_shader,
                    HDR_FORMAT,
                    blend
                ))
            });
            #[cfg(feature = "particles")]
            let particle_instanced_pipelines = [
                wgpu::BlendState::ALPHA_BLENDING,
                particle_blends[0],
                particle_blends[1],
                particle_blends[2],
            ]
            .map(|blend| {
                build!(create_instanced_particle_pipeline(
                    device,
                    world_layout,
                    world_shader,
                    HDR_FORMAT,
                    blend,
                ))
            });
            #[cfg(feature = "particles")]
            let particle_mesh = build!(create_mesh_particle_pipeline(
                device,
                world_layout,
                world_shader,
                HDR_FORMAT,
            ));
            #[cfg(feature = "particles")]
            let particle_motion =
                build!((!scene_multisampled()).then(|| {
                    create_particle_motion_pipeline(device, world_layout, world_shader)
                }));
            let glow = build!(Glow::new(device, world_layout, HDR_FORMAT, width, height));
            let oit = build!((!scene_multisampled()).then(|| Oit::new(
                device,
                world_layout,
                world_shader,
                width,
                height
            )));
            let gpu_cull = build!(GpuCull::supported(adapter).then(|| GpuCull::new(device)));
            let ahead = FIRST_FRAME_PIPELINES_AHEAD;
            let entity_cull = build!(
                (ahead && GpuCull::supported(adapter) && EntityMeshes::supported(device, true))
                    .then(|| EntityCullPipelines::new(device))
            );
            #[cfg(feature = "particles")]
            let gpu_particle_pipelines = build!(
                ahead
                    .then(|| {
                        GpuParticlePipelines::for_profile(
                            device, adapter, profile, camera_bgl, model_bgl,
                        )
                    })
                    .flatten()
            );
            #[cfg(feature = "render-reflections")]
            let ray_warm_up = (ahead
                && ray_traced_reflections_wanted(profile.ray_traced_reflections))
            .then(|| {
                let nothing_cached = pipeline_cache.as_ref().is_some_and(|file| file.empty);
                build!({
                    use crate::render::ray_tracing::warm_up_builds;
                    if nothing_cached
                        && super::pipeline_cache::gives_way()
                        && let Ok((other, _queue)) = open_device(adapter)
                    {
                        warm_up_builds(&other);
                    }
                    warm_up_builds(device);
                })
            });
            let software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
            let gui = build!(
                GuiPipeline::new(device, queue, gui_surface_format).map(|mut gui| {
                    gui.set_software(software);
                    gui
                })
            );
            #[cfg(feature = "render-shadows")]
            let sun_shadow_pipeline = build!(create_sun_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader,
                true
            ));
            #[cfg(feature = "render-shadows")]
            let sun_shadow_solid_pipeline = build!(create_sun_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader,
                false
            ));
            #[cfg(feature = "render-shadows")]
            let static_sun_shadow_pipeline = build!(create_static_sun_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader,
                true
            ));
            #[cfg(feature = "render-shadows")]
            let static_sun_shadow_solid_pipeline = build!(create_static_sun_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader,
                false
            ));
            #[cfg(feature = "render-shadows")]
            let point_shadow_pipeline = build!(create_point_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader,
                true
            ));
            #[cfg(feature = "render-shadows")]
            let point_shadow_solid_pipeline = build!(create_point_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader,
                false
            ));
            #[cfg(feature = "render-shadows")]
            let static_point_shadow_pipeline = build!(create_static_point_shadow_pipeline(
                device,
                shadow_layout,
                shadow_shader
            ));
            #[cfg(feature = "render-terrain")]
            let terrain = build!(TerrainPipelines::new(
                device,
                terrain_layouts,
                shadow_camera_bgl,
                world_shader,
            ));
            finish(move || {
                let [additive, premultiplied_alpha, multiply] =
                    particle_pipelines.map(|s| pool.join(s));
                let [prepass, prepass_solid, static_prepass, static_prepass_solid] =
                    prepass_pipelines.map(|s| pool.join(s));
                let pipelines = WorldPipelines {
                    world: pool.join(world_pipeline),
                    scene: scene_pipelines.map(|(world, prepass, prepass_solid)| {
                        super::ScenePipelines {
                            world: pool.join(world),
                            prepass: pool.join(prepass),
                            prepass_solid: pool.join(prepass_solid),
                        }
                    }),
                    fade: fade_pipelines.map(|pair| pair.map(|s| pool.join(s))),
                    fade_prepass: fade_prepass_pipelines.map(|s| pool.join(s)),
                    static_world: pool.join(static_world_pipeline),
                    moving_world: pool.join(moving_world_pipeline),
                    prepass,
                    prepass_solid,
                    static_prepass,
                    static_prepass_solid,
                    transparent: pool.join(transparent_pipeline),
                    additive,
                    premultiplied_alpha,
                    multiply,
                    #[cfg(feature = "particles")]
                    particle_instanced: particle_instanced_pipelines.map(|s| pool.join(s)),
                    #[cfg(feature = "particles")]
                    particle_mesh: pool.join(particle_mesh),
                    #[cfg(feature = "particles")]
                    particle_motion: pool.join(particle_motion),
                };
                #[cfg(feature = "render-shadows")]
                let shadow_pipelines = ShadowPipelines {
                    sun: pool.join(sun_shadow_pipeline),
                    sun_solid: pool.join(sun_shadow_solid_pipeline),
                    static_sun: pool.join(static_sun_shadow_pipeline),
                    static_sun_solid: pool.join(static_sun_shadow_solid_pipeline),
                    point: pool.join(point_shadow_pipeline),
                    point_solid: pool.join(point_shadow_solid_pipeline),
                    static_point: pool.join(static_point_shadow_pipeline),
                };
                #[cfg(feature = "render-reflections")]
                if let Some(slot) = ray_warm_up {
                    pool.join(slot);
                }
                let materials = pool.join(materials);
                pool.join(gui).map(|gui| Built {
                    materials,
                    pipelines,
                    #[cfg(feature = "render-shadows")]
                    shadow_pipelines,
                    impostors: pool.join(impostors),
                    probe_capturer: pool.join(probe_capturer),
                    gui,
                    glow: pool.join(glow),
                    oit: pool.join(oit),
                    gpu_cull: pool.join(gpu_cull),
                    entity_cull: pool.join(entity_cull),
                    #[cfg(feature = "particles")]
                    gpu_particle_pipelines: pool.join(gpu_particle_pipelines),
                    #[cfg(feature = "render-terrain")]
                    terrain: pool.join(terrain),
                })
            })
        })?;
        gfx.present_modes = available_present_modes;
        gfx.world_variants.save_pipeline_cache();
        gfx.instance = window_instance;
        gfx.report_instance = Some(report_instance);
        gfx.adapter = Some(kept_adapter);
        tracing::info!("Renderer built in {:.2} s", started.elapsed().as_secs_f64());
        Ok(gfx)
    }
}

#[cfg(feature = "render-shadows")]
fn create_sun_shadow_pipeline(
    device: &wgpu::Device,
    shadow_layout: &wgpu::PipelineLayout,
    shadow_shader: &wgpu::ShaderModule,
    masked: bool,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if masked {
            "sun_shadow_pipeline"
        } else {
            "sun_shadow_solid_pipeline"
        }),
        layout: Some(shadow_layout),
        vertex: wgpu::VertexState {
            module: shadow_shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            })],
        },
        fragment: masked.then(|| wgpu::FragmentState {
            module: shadow_shader,
            entry_point: Some("fs_mask"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: 0,
                slope_scale: 0.0,
                clamp: 0.0,
            },
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

fn with_atmosphere<const N: usize>(
    entries: [wgpu::BindGroupLayoutEntry; N],
) -> Vec<wgpu::BindGroupLayoutEntry> {
    let mut entries = entries.to_vec();
    entries.extend(atmosphere_layout_entries(wgpu::ShaderStages::FRAGMENT));
    #[cfg(feature = "render-atmosphere")]
    {
        entries.push(layout::texture(38, wgpu::ShaderStages::FRAGMENT).d3());
        for binding in [36, 37] {
            entries.push(layout::texture(binding, wgpu::ShaderStages::FRAGMENT));
        }
        entries.push(layout::texture(53, wgpu::ShaderStages::FRAGMENT).array());
    }
    for entry in &mut entries {
        entry.visibility |= wgpu::ShaderStages::COMPUTE;
    }
    entries
}

pub(crate) fn backend_choices() -> Vec<wgpu::Backends> {
    if let Some(name) = asterune_env::GPU_BACKEND.string() {
        let pinned = match name.trim().to_ascii_lowercase().as_str() {
            "vulkan" | "vk" => Some(wgpu::Backends::VULKAN),
            "gl" | "gles" | "opengl" => Some(wgpu::Backends::GL),
            "metal" => Some(wgpu::Backends::METAL),
            "dx12" | "d3d12" => Some(wgpu::Backends::DX12),
            _ => {
                tracing::warn!(
                    "ASTERUNE_GPU_BACKEND={name} is not a known backend; trying all backends"
                );
                None
            }
        };
        if let Some(pinned) = pinned {
            return vec![pinned];
        }
    }
    if cfg!(target_os = "android") {
        vec![wgpu::Backends::VULKAN, wgpu::Backends::GL]
    } else {
        vec![wgpu::Backends::PRIMARY, wgpu::Backends::all()]
    }
}

pub(super) enum Output {
    Surface(wgpu::Surface<'static>),
    HandedOver(wgpu::SurfaceConfiguration, DeviceHealth),
    Texture(wgpu::TextureFormat),
}

pub(crate) fn surface_configuration(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
    size: (u32, u32),
) -> (wgpu::SurfaceConfiguration, Vec<wgpu::PresentMode>) {
    let capabilities = surface.get_capabilities(adapter);
    let format = capabilities
        .formats
        .iter()
        .copied()
        .find(wgpu::TextureFormat::has_srgb_suffix)
        .unwrap_or(capabilities.formats[0]);
    #[cfg(target_family = "wasm")]
    let format = format.add_srgb_suffix();
    (
        configuration(format, Some(&capabilities), size),
        capabilities.present_modes,
    )
}

pub(crate) fn configure_surface(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) {
    #[cfg(target_family = "wasm")]
    let config = &wgpu::SurfaceConfiguration {
        format: config.format.remove_srgb_suffix(),
        view_formats: vec![config.format],
        ..config.clone()
    };
    surface.configure(device, config);
}

pub(crate) fn configuration(
    format: wgpu::TextureFormat,
    capabilities: Option<&wgpu::SurfaceCapabilities>,
    (width, height): (u32, u32),
) -> wgpu::SurfaceConfiguration {
    let present_mode = chosen_present_mode(
        capabilities.map_or(&[], |value| value.present_modes.as_slice()),
        capabilities.is_some(),
    );
    let copied = match capabilities {
        _ if cfg!(target_family = "wasm") => wgpu::TextureUsages::COPY_SRC,
        Some(value) => value.usages & wgpu::TextureUsages::COPY_SRC,
        None => wgpu::TextureUsages::COPY_SRC,
    };
    let gui_format = format.remove_srgb_suffix();
    wgpu::SurfaceConfiguration {
        color_space: wgpu::SurfaceColorSpace::Auto,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | copied,
        format,
        width: width.max(1),
        height: height.max(1),
        present_mode,
        alpha_mode: capabilities.map_or(wgpu::CompositeAlphaMode::Opaque, |value| {
            crate::render::window_edge::alpha_mode(&value.alpha_modes)
        }),
        view_formats: if gui_format == format {
            Vec::new()
        } else {
            vec![gui_format]
        },
        desired_maximum_frame_latency: frame_latency_for(present_mode),
    }
}

pub(crate) fn open_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    pollster::block_on(request_device(adapter))
}

pub(crate) async fn request_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    let (mut required_features, mut required_limits) = device_request(adapter);
    let ray_tracing = ray_tracing_features(adapter);
    let info = adapter.get_info();
    settings::set_ray_traces_in_software(ray_traces_in_software(info.backend, &info.name));
    if !ray_tracing.is_empty() {
        required_features |= ray_tracing;
        required_limits = required_limits.using_acceleration_structure_values(adapter.limits());
    }
    let descriptor = wgpu::DeviceDescriptor {
        // SAFETY: ray queries are wgpu's experimental API; they are only
        // asked for where the adapter reports them (`ray_tracing_features`),
        // and the renderer keeps every ray-traced path optional.
        experimental_features: if ray_tracing.is_empty() {
            Default::default()
        } else {
            unsafe { wgpu::ExperimentalFeatures::enabled() }
        },
        trace: wgpu::Trace::Off,
        label: Some("engine_device"),
        required_features,
        required_limits,
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        default_queue: Default::default(),
    };
    adapter
        .request_device(&descriptor)
        .await
        .context("failed to acquire GPU device")
}

pub fn device_request(adapter: &wgpu::Adapter) -> (wgpu::Features, wgpu::Limits) {
    let use_bc_materials = adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        && !asterune_env::DISABLE_BC_MATERIALS.flag();
    let features = if use_bc_materials {
        wgpu::Features::TEXTURE_COMPRESSION_BC
    } else {
        wgpu::Features::empty()
    } | gpu_timer_features(adapter)
        | multi_draw_features(adapter)
        | (adapter.features()
            & (wgpu::Features::PIPELINE_CACHE
                | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                | wgpu::Features::RG11B10UFLOAT_RENDERABLE
                | wgpu::Features::POLYGON_MODE_LINE));
    (features, engine_limits(adapter))
}

fn ray_tracing_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let wanted = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
    let allowed = cfg!(feature = "render-reflections")
        && asterune_env::RAY_TRACING.toggle().unwrap_or(true)
        && !cfg!(any(target_os = "android", target_os = "ios"));
    if allowed && adapter.features().contains(wanted) {
        wanted
    } else {
        wgpu::Features::empty()
    }
}

fn ray_traces_in_software(backend: wgpu::Backend, name: &str) -> bool {
    let mut words = name.split_whitespace();
    backend == wgpu::Backend::Metal
        && words.next() == Some("Apple")
        && matches!(words.next(), Some("M1" | "M2"))
}

#[test]
fn only_m1_and_m2_ray_trace_in_software() {
    use wgpu::Backend::{Metal, Vulkan};
    for name in ["Apple M1", "Apple M2 Pro"] {
        assert!(ray_traces_in_software(Metal, name), "{name}");
    }
    for (backend, name) in [
        (Metal, "Apple M3 Max"),
        (Metal, "Apple M10"),
        (Metal, "AMD Radeon Pro 5500M"),
        (Vulkan, "Apple M1"),
    ] {
        assert!(!ray_traces_in_software(backend, name), "{name}");
    }
}

fn multi_draw_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features() & crate::render::geometry::still_meshes::StillCull::FEATURES
}

fn engine_limits(adapter: &wgpu::Adapter) -> wgpu::Limits {
    let available = adapter.limits();
    let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(available.clone());
    limits.max_sampled_textures_per_shader_stage = available
        .max_sampled_textures_per_shader_stage
        .min(48)
        .max(limits.max_sampled_textures_per_shader_stage);
    limits.max_storage_buffers_per_shader_stage = available
        .max_storage_buffers_per_shader_stage
        .min(16)
        .max(limits.max_storage_buffers_per_shader_stage);
    limits.max_storage_buffer_binding_size = available
        .max_storage_buffer_binding_size
        .min(1 << 30)
        .max(limits.max_storage_buffer_binding_size);
    limits.max_buffer_size = available
        .max_buffer_size
        .min(1 << 31)
        .max(limits.max_buffer_size);
    limits
}

pub(crate) fn frame_latency_for(present_mode: wgpu::PresentMode) -> u32 {
    if cfg!(target_os = "windows") && present_mode != wgpu::PresentMode::Fifo {
        3
    } else {
        2
    }
}

pub(crate) fn on_first_backend<T>(
    window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Clone + Send + Sync + 'static,
    mut build: impl FnMut(wgpu::Instance, wgpu::Surface<'static>, Option<wgpu::Adapter>) -> Result<T>,
) -> Result<T> {
    if cfg!(target_family = "wasm") {
        return Err(anyhow!("the graphics device was not opened with the page"));
    }
    let choices = backend_choices();
    for (index, backends) in choices.iter().enumerate() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: *backends,
            flags: instance_flags(),
            ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
        });
        let surface = instance
            .create_surface(window.clone())
            .context("failed to create render surface")?;
        let last = index + 1 == choices.len();
        let probed = if last {
            None
        } else {
            match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                apply_limit_buckets: false,
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })) {
                Ok(adapter) => Some(adapter),
                Err(_) => continue,
            }
        };
        return build(instance, surface, probed);
    }
    Err(anyhow!("no compatible GPU adapter found"))
}

pub(crate) fn chosen_present_mode(
    available: &[wgpu::PresentMode],
    on_surface: bool,
) -> wgpu::PresentMode {
    let wanted = match asterune_env::PRESENT_MODE
        .string()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" => present_mode_for(settings::current().vsync, available),
        "fifo" | "vsync" => wgpu::PresentMode::Fifo,
        "mailbox" => wgpu::PresentMode::Mailbox,
        "immediate" | "uncapped" | "off" => wgpu::PresentMode::Immediate,
        other => {
            tracing::warn!(
                "Unknown ASTERUNE_PRESENT_MODE {other:?}; expected fifo, mailbox or immediate"
            );
            wgpu::PresentMode::Fifo
        }
    };
    if on_surface && !available.contains(&wanted) {
        wgpu::PresentMode::Fifo
    } else {
        wanted
    }
}

pub(crate) fn present_mode_for(vsync: bool, available: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    if vsync {
        return synced_present_mode(settings::current().vsync_mode, available);
    }
    if available.is_empty() {
        return wgpu::PresentMode::Immediate;
    }
    [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
        .into_iter()
        .find(|mode| available.contains(mode))
        .unwrap_or(wgpu::PresentMode::Fifo)
}

pub(crate) fn synced_present_mode(
    mode: settings::VsyncMode,
    available: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    let wanted = match mode {
        settings::VsyncMode::Fifo => wgpu::PresentMode::Fifo,
        settings::VsyncMode::Adaptive => wgpu::PresentMode::FifoRelaxed,
        settings::VsyncMode::Mailbox => wgpu::PresentMode::Mailbox,
    };
    if available.contains(&wanted) {
        wanted
    } else {
        wgpu::PresentMode::Fifo
    }
}

pub(crate) fn create_offscreen_target(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen_frame"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: config.usage,
        view_formats: &config.view_formats,
        texture_binding_view_dimension: None,
    })
}

pub(crate) fn instance_flags() -> wgpu::InstanceFlags {
    let mut flags = wgpu::InstanceFlags::from_build_config();
    flags.remove(wgpu::InstanceFlags::DEBUG);
    if !cfg!(debug_assertions) {
        flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    }
    flags.with_env()
}

static CURRENT_ADAPTER: std::sync::Mutex<Option<wgpu::AdapterInfo>> = std::sync::Mutex::new(None);

pub(crate) fn note_adapter(info: wgpu::AdapterInfo) {
    *CURRENT_ADAPTER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(info);
}

pub fn current_adapter() -> Option<wgpu::AdapterInfo> {
    CURRENT_ADAPTER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}
