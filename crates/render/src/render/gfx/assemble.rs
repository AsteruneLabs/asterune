use std::cell::{Cell, RefCell};

use anyhow::Result;
use asterune_runtime::instance::DEFAULT_VIEW_DISTANCE;
use bytemuck::Zeroable;
use wgpu::util::DeviceExt;

use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER_OR_EQUAL};
use crate::render::frame::submitter::{GpuSubmitter, GuardedQueue};
use crate::render::frame::targets::create_frame_targets;
use crate::render::geometry::dynamic_instances::DynamicInstances;
use crate::render::geometry::mesh;
use crate::render::gfx::device::Built;
use crate::render::gfx::device_health::DeviceHealth;
use crate::render::gfx::gpu_timer::GpuTimer;
use crate::render::gfx::{FrameCapture, Gfx, RenderTarget, RenderTimings, Skybox, pipeline_cache};
use crate::render::lighting::dfg::create_dfg_table;
use crate::render::lighting::environment_capture::EnvironmentCapture;
use crate::render::lighting::environment_maps::{
    create_environment_texture, create_skybox_texture,
};
use crate::render::lighting::light_clusters::LightClusters;
use crate::render::lighting::light_probes::ReflectionProbes;
use crate::render::lighting::light_textures::{LightTextures, create_ltc_table};
use crate::render::lighting::light_tree::{
    GpuLocalLight, LightNode, LightTree, MAX_LIGHT_NODES, MAX_LOCAL_LIGHTS,
};
use crate::render::lighting::probes::ProbeVolumes;
use crate::render::materials::decals::{DecalTextures, Decals};
use crate::render::materials::material_library::{LoadedMaterials, PackTextureViews};
#[cfg(feature = "render-shadows")]
use crate::render::modules::ShadowParts;
use crate::render::modules::{PostParts, WaterParts};
use crate::render::multisample::world_sample_count;
use crate::render::particles::ribbons::Ribbons;
use crate::render::pipelines::{SKYBOX_SIZE, create_mipped_linear_texture, create_texture};
use crate::render::post::exposure::AutoExposure;
use crate::render::post::post_process::PostProcessPass;
use crate::render::post::screen_space::{SceneTargets, ScreenSpace};
use crate::render::post::temporal::{TemporalInputs, TemporalState, create_temporal_view_buffer};
use crate::render::post::tonemap::{HDR_FORMAT, Tonemap, Tonemapper};
use crate::render::post::upscale::{RenderScale, SpatialUpscale};
use crate::render::sky::atmosphere::{Atmosphere, AtmosphereBindings, AtmosphereFrame};
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::clouds::{CloudPipelines, Clouds};
#[cfg(feature = "render-atmosphere")]
use crate::render::sky::volumetric_fog::VolumetricFog;
use crate::render::translucency::transmission::Transmission;
use crate::render::uniforms::{CameraUniforms, ModelUniforms, SkyUniforms};
use crate::render::world_variants::WorldVariants;
use crate::render::{bind, buffers, effects, gpu_lease};
use crate::settings;

impl Gfx {
    pub(super) fn new_finish(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target: RenderTarget,
        config: wgpu::SurfaceConfiguration,
        format: wgpu::TextureFormat,
        gui_surface_format: wgpu::TextureFormat,
        camera_bgl: wgpu::BindGroupLayout,
        model_bgl: wgpu::BindGroupLayout,
        sky_bgl: wgpu::BindGroupLayout,
        #[cfg_attr(not(feature = "render-shadows"), allow(unused_variables))]
        shadow_camera_bgl: crate::render::modules::ShadowCameraLayout,
        #[cfg(all(feature = "render-terrain", feature = "render-gi"))]
        terrain_look: wgpu::BindGroupLayout,
        sky_shader: wgpu::ShaderModule,
        built: impl FnOnce() -> Result<Built>,
        lease: Option<gpu_lease::GpuLease>,
        watched: Option<DeviceHealth>,
        world_variants: impl FnOnce(&WaterParts) -> WorldVariants,
    ) -> Result<Self> {
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky_layout"),
            bind_group_layouts: &[Some(&sky_bgl)],
            immediate_size: 0,
        });
        let sky_pipeline_into = |label: &str, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sky_layout),
                vertex: wgpu::VertexState {
                    module: &sky_shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sky_shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: world_sample_count(),
                    ..Default::default()
                },
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let sky_colour = wgpu::ColorTargetState {
            format: HDR_FORMAT,
            blend: Some(wgpu::BlendState::REPLACE),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let sky_pipeline = sky_pipeline_into("sky_pipeline", &[Some(sky_colour.clone()), None]);
        let sky_world_pipeline = crate::render::multisample::world_resolved().then(|| {
            let targets: Vec<_> = crate::render::post::temporal::opaque_color_formats()
                .iter()
                .enumerate()
                .map(|(index, format)| {
                    format.map(|format| match index {
                        0 => sky_colour.clone(),
                        _ => wgpu::ColorTargetState {
                            format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::empty(),
                        },
                    })
                })
                .collect();
            sky_pipeline_into("sky_world_pipeline", &targets)
        });

        let camera_buf = buffers::uniform(
            &device,
            "camera_buf",
            std::mem::size_of::<CameraUniforms>() as u64,
        );
        let temporal_view_buf = create_temporal_view_buffer(&device);
        let legacy_light_grid_buf = buffers::storage(
            &device,
            "legacy_light_grid",
            (effects::LEGACY_LIGHT_GRID_CELL_COUNT * std::mem::size_of::<[f32; 4]>()) as u64,
        );
        let local_light_buf = buffers::storage(
            &device,
            "local_lights",
            (MAX_LOCAL_LIGHTS * std::mem::size_of::<GpuLocalLight>()) as u64,
        );
        let light_tree_buf = buffers::storage(
            &device,
            "light_tree",
            (MAX_LIGHT_NODES * std::mem::size_of::<LightNode>()) as u64,
        );
        let light_clusters = LightClusters::new(&device, &local_light_buf, &light_tree_buf);
        #[cfg(feature = "render-shadows")]
        let shadows = ShadowParts::new(&device, &shadow_camera_bgl);
        let environment_textures = ["environment_live", "environment_previous"]
            .map(|label| create_environment_texture(&device, label));
        let environment_views = environment_textures.each_ref().map(|texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("sky_environment_cube_view"),
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            })
        });
        let environment_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sky_environment_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let texture_anisotropy = settings::current().profile().texture_anisotropy;
        let sampler_repeat = create_mesh_sampler(&device, true, texture_anisotropy);
        let targets = create_frame_targets(&device, &config);
        let is_surface = !matches!(target, RenderTarget::Offscreen(_));
        let auto_exposure =
            AutoExposure::new(&device, &targets.hdr_view, config.width, config.height);
        let adapted = auto_exposure.adapted_views();
        let (
            transmission,
            decals,
            decal_textures,
            light_textures,
            probe_volumes,
            volumetric_fog,
            ribbons,
            environment_capture,
            post_effects,
            water,
            post,
            spatial_upscale,
            (tonemap, mut local_exposure),
            atmosphere,
            dynamic_gi,
            dfg_table,
            ltc,
            cloud_pipelines,
            (mut screen_space, temporal, msaa_resolve),
            ray_tracing,
        ) = asterune_platform::thread::scope(|scope| {
            let (device, camera_bgl, model_bgl) = (&device, &camera_bgl, &model_bgl);
            let (sky_bgl, sky_shader, environment_sampler) =
                (&sky_bgl, &sky_shader, &environment_sampler);
            let (width, height) = (config.width, config.height);
            let (queue, targets) = (&queue, &targets);
            let (depth_view, hdr_view) = (&targets.depth_view, &targets.hdr_view);
            let pool =
                super::pipeline_cache::Pool::new(scope, super::pipeline_cache::builder_threads());
            macro_rules! build {
                ($body:expr) => {
                    pool.submit(move || $body)
                };
            }
            let water = build!(WaterParts::new(
                device, camera_bgl, model_bgl, depth_view, width, height
            ));
            let post = build!(PostProcessPass::new(
                device,
                queue,
                format,
                gui_surface_format,
                width,
                height
            ));
            let spatial_upscale = build!(SpatialUpscale::new(device, hdr_view, width, height));
            let exposure = build!({
                let local_exposure =
                    crate::render::post::local_exposure::LocalExposure::new(device);
                let tonemap =
                    Tonemap::new(device, queue, format, hdr_view, adapted, &local_exposure);
                (tonemap, local_exposure)
            });
            let transmission = build!(Transmission::new(device, width, height));
            let decals = build!(Decals::new(device));
            let decal_textures = build!(DecalTextures::new(device));
            let light_textures = build!(LightTextures::new(device));
            let probe_volumes = build!(ProbeVolumes::new(device));
            let volumetric_fog = build!(make_fog(device, queue, camera_bgl));
            let ribbons = build!(Ribbons::new(device, camera_bgl, model_bgl));
            let environment_capture = build!(EnvironmentCapture::new(
                device,
                sky_bgl,
                sky_shader,
                environment_sampler
            ));
            let post_effects = build!(PostParts::new(device, width, height));
            let atmosphere = build!(Atmosphere::new(device));
            #[cfg(feature = "render-gi")]
            let gi_layouts = crate::render::lighting::dynamic_gi::GiLayouts {
                camera: camera_bgl,
                model: model_bgl,
                #[cfg(feature = "render-terrain")]
                terrain_look: &terrain_look,
            };
            let dynamic_gi = build!({
                #[cfg_attr(not(feature = "render-gi"), allow(unused_mut))]
                let mut gi = crate::render::lighting::dynamic_gi::DynamicGi::new(device);
                #[cfg(feature = "render-gi")]
                if crate::render::gfx::device::FIRST_FRAME_PIPELINES_AHEAD {
                    gi.prebuild(device, &settings::current().profile(), gi_layouts);
                }
                gi
            });
            let dfg_table = build!(create_dfg_table(device, queue));
            let ltc = build!(create_ltc_table(device, queue));
            let cloud_pipelines = build!({
                #[cfg(feature = "render-atmosphere")]
                CloudPipelines::new(device)
            });
            let screen_space = build!({
                ScreenSpace::new(
                    device,
                    camera_bgl,
                    SceneTargets {
                        depth: &targets.world_depth_view,
                        color: &targets.hdr_view,
                        surface: &targets.surface_view,
                        #[cfg(feature = "render-reflections")]
                        reflection: &targets.reflection_view,
                        #[cfg(feature = "render-reflections")]
                        adapted,
                    },
                    width,
                    height,
                )
            });
            let temporal = build!({
                TemporalState::new(
                    device,
                    width,
                    height,
                    TemporalInputs {
                        scene: &targets.hdr_view,
                        depth: &targets.depth_view,
                        adapted,
                    },
                    is_surface,
                )
            });
            let msaa_resolve = build!({
                crate::render::multisample::world_resolved().then(|| {
                    crate::render::post::msaa_resolve::MsaaResolve::new(device, targets, adapted)
                })
            });
            let ray_tracing = make_ray_tracing(device);
            (
                pool.join(transmission),
                pool.join(decals),
                pool.join(decal_textures),
                pool.join(light_textures),
                pool.join(probe_volumes),
                pool.join(volumetric_fog),
                pool.join(ribbons),
                pool.join(environment_capture),
                pool.join(post_effects),
                pool.join(water),
                pool.join(post),
                pool.join(spatial_upscale),
                pool.join(exposure),
                pool.join(atmosphere),
                pool.join(dynamic_gi),
                pool.join(dfg_table),
                pool.join(ltc),
                pool.join(cloud_pipelines),
                (
                    pool.join(screen_space),
                    pool.join(temporal),
                    pool.join(msaa_resolve),
                ),
                ray_tracing,
            )
        });
        #[cfg(not(feature = "render-reflections"))]
        let () = ray_tracing;
        #[cfg(not(feature = "render-atmosphere"))]
        let () = cloud_pipelines;
        #[cfg(not(any(feature = "particles", feature = "render-atmosphere")))]
        let () = volumetric_fog;
        let lightmaps = crate::render::lighting::lightmaps::Lightmaps::new(&device);
        let Built {
            materials:
                LoadedMaterials {
                    library: material_library,
                    textures: pack_materials,
                    rows: material_rows,
                    table: material_table_buf,
                },
            pipelines,
            #[cfg(feature = "render-shadows")]
            shadow_pipelines,
            impostors,
            probe_capturer,
            gui,
            glow,
            oit,
            gpu_cull,
            entity_cull,
            #[cfg(feature = "particles")]
            gpu_particle_pipelines,
            #[cfg(feature = "render-terrain")]
            terrain,
        } = built()?;
        let mut reflection_probes =
            ReflectionProbes::new(&device, probe_capturer, &environment_sampler);
        local_exposure.rebind(&device, &targets.hdr_view, auto_exposure.adapted_views());
        #[cfg(feature = "render-atmosphere")]
        let clouds = Clouds::new(
            &device,
            &queue,
            cloud_pipelines,
            &atmosphere.bindings(),
            &screen_space.depth_view,
            config.width,
            config.height,
            super::configure::cloud_resolution(&settings::current().profile(), is_surface),
        );
        let camera_resources = CameraBindResources {
            gi: dynamic_gi.bindings.clone(),
            environment_sh: environment_capture.sh_uniform.clone(),
            atmosphere: atmosphere.bindings(),
            #[cfg(feature = "render-atmosphere")]
            clouds: CloudBindings {
                panorama: clouds.panorama_view().clone(),
                shadow: clouds.shadow_view().clone(),
                view: clouds.view.texture_view().clone(),
                fog: volumetric_fog.integrated_view.clone(),
            },
            #[cfg(feature = "render-shadows")]
            shadow_array_view: shadows.array_view.clone(),
            #[cfg(feature = "render-shadows")]
            shadow_compare_sampler: shadows.compare_sampler.clone(),
            #[cfg(feature = "render-shadows")]
            shadow_point_sampler: shadows.point_sampler.clone(),
            environment_views,
            environment_sampler,
            #[cfg(feature = "render-shadows")]
            point_shadow_cube_array_view: shadows.point.sampled_view.clone(),
            #[cfg(feature = "render-shadows")]
            projected_shadow_array_view: shadows.projected.sampled_view.clone(),
            pack_materials,
            material_table_buf,
            material_sampler: create_material_sampler(&device, texture_anisotropy),
            dfg_table,
            screen_depth: screen_space.depth_view.clone(),
            screen_light: screen_space.light_view.clone(),
            screen_gi_light: screen_space.gi_light_view.clone(),
            screen_gi_dir: screen_space.gi_dir_view.clone(),
            screen_probe_light: screen_space.probes.light_view().clone(),
            screen_probe_geo: screen_space.probes.geo_view().clone(),
            probe_cubes: reflection_probes.array_view.clone(),
            probe_uniform: reflection_probes.uniform.clone(),
            light_textures: light_textures.view.clone(),
            ltc,
            probe_irradiance: probe_volumes.atlas.irradiance_view.clone(),
            probe_visibility: probe_volumes.atlas.visibility_view.clone(),
            probe_data: probe_volumes.atlas.data_view.clone(),
            probe_cells: probe_volumes.cells.view.clone(),
            lightmaps: lightmaps.view.clone(),
            transmission: transmission.view.clone(),
            decals: decals.buffer().clone(),
            decal_textures: decal_textures.view.clone(),
            #[cfg(feature = "render-water")]
            caustics: water.caustics.view.clone(),
            #[cfg(feature = "render-water")]
            caustic_window: water.caustics.window.clone(),
            #[cfg(feature = "render-water")]
            waterside: water.water.waterside.view.clone(),
            #[cfg(feature = "render-water")]
            waterside_window: water.water.waterside.window.clone(),
            light_clusters: light_clusters.buffer.clone(),
        };
        screen_space.rebind_gi(
            &device,
            &camera_buf,
            &camera_resources.gi,
            &camera_resources.environment_sampler,
        );
        let camera_bgs = create_camera_bind_groups(
            &device,
            &camera_bgl,
            &camera_buf,
            &temporal_view_buf,
            &legacy_light_grid_buf,
            &local_light_buf,
            &light_tree_buf,
            &camera_resources,
        );
        reflection_probes.capturer.bind_faces(
            &device,
            &camera_bgl,
            &legacy_light_grid_buf,
            &local_light_buf,
            &light_tree_buf,
            &camera_resources,
        );
        reflection_probes.capturer.bind_sky(
            &device,
            &camera_resources.environment_views[0],
            &camera_resources.environment_sampler,
        );
        let sky_buf = buffers::uniform(
            &device,
            "sky_buf",
            std::mem::size_of::<SkyUniforms>() as u64,
        );
        let sky_texture = create_skybox_texture(&device, SKYBOX_SIZE);
        let sky_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("skybox_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sky_bg = create_sky_bind_group(
            &device,
            &sky_bgl,
            &sky_buf,
            &sky_texture,
            &sky_sampler,
            &camera_resources,
        );

        let white_texture_view = create_texture(&device, &queue, &[255, 255, 255, 255], 1);
        let no_previous_positions_view = mesh::no_previous_positions(&device);
        let flat_normal_view = create_mipped_linear_texture(
            &device,
            &queue,
            &image::RgbaImage::from_raw(1, 1, vec![128, 128, 255, 255]).expect("one texel"),
            "flat_normal",
        );
        let sampler_clamp = create_mesh_sampler(&device, false, texture_anisotropy);
        let static_model_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("static_cluster_dummy_model"),
            contents: bytemuck::bytes_of(&ModelUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let static_model_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("static_cluster_model_bg"),
            layout: &model_bgl,
            entries: &[
                bind::buffer(0, &static_model_buf),
                bind::view(1, &white_texture_view),
                bind::sampler(2, &sampler_clamp),
                bind::view(3, &flat_normal_view),
                bind::view(4, &white_texture_view),
                bind::view(5, &white_texture_view),
                bind::view(6, &no_previous_positions_view),
            ],
        });

        #[cfg(not(feature = "render-post"))]
        let PostParts = post_effects;
        let world_variants = world_variants(&water);
        #[cfg(feature = "render-water")]
        let WaterParts { water, caustics } = water;
        let gpu_timer = GpuTimer::new(&device, &queue);
        let gpu_scopes = crate::render::gfx::gpu_scopes::GpuScopes::new(&device, &queue);
        let device_health = watched.unwrap_or_else(|| DeviceHealth::watch(&device));
        let alpha_mode = config.alpha_mode;
        let submitter = GpuSubmitter::new().map(std::rc::Rc::new);
        Ok(Self {
            target,
            device,
            queue: GuardedQueue::new(queue, submitter.clone()),
            model_uniforms: RefCell::new(Default::default()),
            config,
            present_modes: Vec::new(),
            gui_surface_format,
            pipelines,
            #[cfg(feature = "render-shadows")]
            shadow_pipelines,
            impostors,
            render_scale: RenderScale::default(),
            spatial_upscale,
            msaa_resolve,
            overlay: Default::default(),
            view_pass: Default::default(),
            probe_dots: Default::default(),
            gui,
            glow,
            #[cfg(feature = "render-water")]
            water,
            post,
            model_bgl,
            static_model_buf,
            static_model_bg,
            camera_buf,
            temporal_view_buf,
            temporal,
            legacy_light_grid_buf,
            light_grid_copies: Default::default(),
            local_light_buf,
            light_tree_buf,
            light_tree: RefCell::new(LightTree::default()),
            camera_bgs,
            targets,
            skybox: Skybox {
                pipeline: sky_pipeline,
                world_pipeline: sky_world_pipeline,
                uniforms: sky_buf,
                bind_group: sky_bg,
                layout: sky_bgl,
                sampler: sky_sampler,
                texture: sky_texture,
            },
            #[cfg(feature = "render-shadows")]
            sun_shadows: shadows.sun,
            tonemap,
            auto_exposure,
            local_exposure,
            weather: Cell::new([0.0; 3]),
            snow: Cell::new(0.0),
            place_fog: Cell::new(None),
            local_exposure_settings: Cell::new(Default::default()),
            #[cfg(feature = "render-shadows")]
            shadow_camera_bgl: shadow_camera_bgl.clone(),
            camera_bgl,
            camera_resources,
            dynamic_gi,
            material_library,
            texture_anisotropy,
            #[cfg(feature = "render-shadows")]
            point_shadows: shadows.point,
            #[cfg(feature = "render-shadows")]
            projected_shadows: shadows.projected,
            dynamic_opaque: DynamicInstances::new(true),
            oit_instances: [
                RefCell::new(DynamicInstances::new(true)),
                RefCell::new(DynamicInstances::new(true)),
            ],
            #[cfg(feature = "render-reflections")]
            planar_mirrors: Default::default(),
            #[cfg(feature = "render-reflections")]
            planar_batched: RefCell::new(
                crate::render::geometry::multi_draw::MultiDrawMeshes::new(true),
            ),
            frame_serial: Cell::new(0),
            multi_draw_rebuilt_at: Cell::new(u64::MAX),
            opaque_multi: RefCell::new(crate::render::geometry::multi_draw::MultiDrawMeshes::new(
                true,
            )),
            still_meshes: Default::default(),
            geometry_arena: RefCell::new(Default::default()),
            #[cfg(feature = "render-reflections")]
            ray_tracing,
            opaque_bundles: Default::default(),
            prepass_drawn: Cell::new(false),
            opaque_after_prepass: Cell::new(false),
            prepass_bundles: Default::default(),
            screen_space,
            screen_space_enabled: Cell::new(asterune_env::SCREEN_SPACE.toggle().unwrap_or(true)),
            world_bind_generation: Cell::new(0),
            reflection_probes,
            material_rows: RefCell::new(material_rows),
            transmission,
            #[cfg(feature = "render-terrain")]
            terrain,
            world_variants,
            #[cfg(feature = "render-water")]
            caustics,
            oit,
            gpu_cull,
            entity_cull,
            entity_meshes: None,
            lod_offset: glam::Vec3::ZERO,
            pending_skinning: Default::default(),
            light_clusters,
            decals,
            decal_textures,
            frame_camera: Cell::new(CameraUniforms::zeroed()),
            view_distance: Cell::new(DEFAULT_VIEW_DISTANCE),
            static_world_version: Cell::new(0),
            light_textures,
            probe_volumes,
            lightmaps,
            bake: None,
            bake_kit: None,
            #[cfg(feature = "render-shadows")]
            local_shadows_dirty: Cell::new(true),
            static_bundle_present: Cell::new(false),
            atmosphere,
            atmosphere_frame: Cell::new(AtmosphereFrame::default()),
            #[cfg(feature = "render-atmosphere")]
            clouds,
            #[cfg(feature = "render-atmosphere")]
            volumetric_fog,
            #[cfg(all(feature = "particles", not(feature = "render-atmosphere")))]
            fog_emission_stand_in: volumetric_fog,
            #[cfg(feature = "particles")]
            gpu_particle_pipelines,
            #[cfg(feature = "particles")]
            gpu_particles: None,
            ribbons,
            #[cfg(feature = "render-post")]
            bloom: post_effects.bloom,
            #[cfg(feature = "render-post")]
            sun_rays: post_effects.sun_rays,
            #[cfg(feature = "render-post")]
            lens_flare: post_effects.lens_flare,
            #[cfg(feature = "render-post")]
            motion_blur: post_effects.motion_blur,
            #[cfg(feature = "render-post")]
            fog_diffusion: post_effects.fog_diffusion,
            environment_textures,
            environment_capture,
            active_environment: Cell::new(0),
            custom_environment: Cell::new(false),
            #[cfg(feature = "render-atmosphere")]
            skybox_light: Cell::default(),
            white_texture_view,
            no_previous_positions_view,
            flat_normal_view,
            sampler_repeat,
            sampler_clamp,
            capture: FrameCapture::from_environment(),
            frame_stream: Default::default(),
            exposure: Cell::new(1.0),
            sun_light: Cell::new(glam::Vec3::ONE),
            auto_exposure_settings: Cell::new((false, -2.0, 2.0, 1.5)),
            frame_seconds: Cell::new(1.0 / 60.0),
            #[cfg(feature = "render-post")]
            dof: post_effects.dof,
            dof_settings: Cell::new(None),
            tonemapper: Cell::new(Tonemapper::default()),
            tonemap_source: RefCell::new(None),
            graph: RefCell::default(),
            plan: RefCell::new(crate::render::frame::passes::plan_steps(
                &crate::render::graph::RenderGraph::default(),
            )),
            graph_targets: RefCell::default(),
            render_timings: Cell::new(RenderTimings::default()),
            gpu_timer,
            gpu_scopes,
            submitter,
            timer_owed: Cell::new(false),
            threaded_submit: Cell::new(true),
            drawing_world_view: Cell::new(false),
            keep_scene_first: Cell::new(false),
            device_health,
            surface_frames_skipped: Cell::new(0),
            instance: None,
            report_instance: None,
            adapter: None,
            gui_scale: 1.0,
            gui_target: Cell::new(None),
            secondary_view: Cell::new(false),
            culling_mask: Cell::new(u32::MAX),
            custom_effects: Default::default(),
            world_views: Default::default(),
            world_view_scene: Default::default(),
            panel_mips: Default::default(),
            world_surfaces: Default::default(),
            editor_gizmo: Default::default(),
            window_edge: crate::render::window_edge::WindowEdgeLayer::new(alpha_mode),
            #[cfg(all(feature = "xr", not(target_os = "android")))]
            hidden_area: None,
            offscreen_readback: Cell::new(true),
            world_viewport: Cell::new(None),
            history_rect: Cell::new(None),
            interface_only: Cell::new(false),
            viewmodel_depth: Default::default(),
            held_world: Default::default(),
            world_clear: Cell::new([0.53, 0.71, 0.92, 1.0]),
            scene_views: None,
            gui_images: None,
            gui_image_atlas_unbound: true,
            _lease: lease,
        })
    }
}

#[derive(Clone)]
pub(crate) struct CameraBindResources {
    #[cfg(feature = "render-shadows")]
    pub(crate) shadow_array_view: wgpu::TextureView,
    #[cfg(feature = "render-shadows")]
    shadow_compare_sampler: wgpu::Sampler,
    #[cfg(feature = "render-shadows")]
    shadow_point_sampler: wgpu::Sampler,
    pub(crate) environment_views: [wgpu::TextureView; 2],
    pub(crate) environment_sampler: wgpu::Sampler,
    #[cfg(feature = "render-shadows")]
    pub(crate) point_shadow_cube_array_view: wgpu::TextureView,
    #[cfg(feature = "render-shadows")]
    pub(crate) projected_shadow_array_view: wgpu::TextureView,
    pub(super) pack_materials: PackTextureViews,
    pub(crate) material_table_buf: wgpu::Buffer,
    pub(super) material_sampler: wgpu::Sampler,
    dfg_table: wgpu::TextureView,
    atmosphere: AtmosphereBindings,
    #[cfg(feature = "render-atmosphere")]
    pub(super) clouds: CloudBindings,
    environment_sh: wgpu::Buffer,
    pub(super) screen_depth: wgpu::TextureView,
    pub(super) screen_light: wgpu::TextureView,
    pub(super) screen_gi_light: wgpu::TextureView,
    pub(super) screen_gi_dir: wgpu::TextureView,
    pub(super) screen_probe_light: wgpu::TextureView,
    pub(super) screen_probe_geo: wgpu::TextureView,
    pub(crate) probe_cubes: wgpu::TextureView,
    pub(crate) probe_uniform: wgpu::Buffer,
    light_textures: wgpu::TextureView,
    ltc: wgpu::TextureView,
    pub(crate) probe_irradiance: wgpu::TextureView,
    pub(crate) probe_visibility: wgpu::TextureView,
    pub(crate) probe_data: wgpu::TextureView,
    pub(crate) probe_cells: wgpu::TextureView,
    pub(crate) lightmaps: wgpu::TextureView,
    pub(super) transmission: wgpu::TextureView,
    pub(crate) decals: wgpu::Buffer,
    decal_textures: wgpu::TextureView,
    #[cfg(feature = "render-water")]
    caustics: wgpu::TextureView,
    #[cfg(feature = "render-water")]
    caustic_window: wgpu::Buffer,
    #[cfg(feature = "render-water")]
    waterside: wgpu::TextureView,
    #[cfg(feature = "render-water")]
    waterside_window: wgpu::Buffer,
    light_clusters: wgpu::Buffer,
    pub(crate) gi: crate::render::lighting::dynamic_gi::GiBindings,
}

#[cfg(feature = "render-atmosphere")]
#[derive(Clone)]
pub(crate) struct CloudBindings {
    panorama: wgpu::TextureView,
    shadow: wgpu::TextureView,
    pub(super) view: wgpu::TextureView,
    pub(crate) fog: wgpu::TextureView,
}

impl CameraBindResources {
    fn cloud_entries(&self) -> Vec<wgpu::BindGroupEntry<'_>> {
        #[cfg(feature = "render-atmosphere")]
        {
            vec![
                bind::view(53, &self.clouds.view),
                bind::view(38, &self.clouds.fog),
                bind::view(36, &self.clouds.panorama),
                bind::view(37, &self.clouds.shadow),
            ]
        }
        #[cfg(not(feature = "render-atmosphere"))]
        Vec::new()
    }
}

#[cfg(feature = "render-reflections")]
fn make_ray_tracing(device: &wgpu::Device) -> Option<crate::render::ray_tracing::RayTracing> {
    crate::render::ray_tracing::RayTracing::new(device)
}

#[cfg(not(feature = "render-reflections"))]
fn make_ray_tracing(_device: &wgpu::Device) {}

#[cfg(feature = "render-atmosphere")]
fn make_fog(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    camera_bgl: &wgpu::BindGroupLayout,
) -> VolumetricFog {
    let fog_size =
        crate::render::sky::volumetric_fog::fog_grid(settings::current().profile().fog_resolution);
    VolumetricFog::new(device, queue, camera_bgl, fog_size)
}

#[cfg(all(feature = "particles", not(feature = "render-atmosphere")))]
fn make_fog(
    device: &wgpu::Device,
    _queue: &wgpu::Queue,
    _camera_bgl: &wgpu::BindGroupLayout,
) -> wgpu::Buffer {
    buffers::storage(device, "fog_particle_emission_stand_in", 16)
}

#[cfg(not(any(feature = "particles", feature = "render-atmosphere")))]
fn make_fog(_device: &wgpu::Device, _queue: &wgpu::Queue, _camera_bgl: &wgpu::BindGroupLayout) {}

pub(super) fn create_sky_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sky_buf: &wgpu::Buffer,
    sky_texture: &wgpu::Texture,
    sky_sampler: &wgpu::Sampler,
    resources: &CameraBindResources,
) -> wgpu::BindGroup {
    let sky_view = sky_texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    });
    let mut entries = vec![
        bind::buffer(0, sky_buf),
        bind::view(1, &sky_view),
        bind::sampler(2, sky_sampler),
    ];
    entries.extend(resources.atmosphere.entries());
    entries.extend(resources.cloud_entries());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sky_bg"),
        layout,
        entries: &entries,
    })
}

pub(super) fn create_mesh_sampler(
    device: &wgpu::Device,
    repeat: bool,
    anisotropy: u16,
) -> wgpu::Sampler {
    let address = if repeat {
        wgpu::AddressMode::Repeat
    } else {
        wgpu::AddressMode::ClampToEdge
    };
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some(if repeat {
            "sampler_repeat"
        } else {
            "sampler_clamp"
        }),
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: anisotropy.max(1),
        ..Default::default()
    })
}

pub(super) fn create_material_sampler(device: &wgpu::Device, anisotropy: u16) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("material_sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: anisotropy.max(1),
        ..Default::default()
    })
}

pub(crate) fn create_camera_bind_groups(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    camera_buf: &wgpu::Buffer,
    temporal_view_buf: &wgpu::Buffer,
    legacy_light_grid_buf: &wgpu::Buffer,
    local_light_buf: &wgpu::Buffer,
    light_tree_buf: &wgpu::Buffer,
    resources: &CameraBindResources,
) -> [wgpu::BindGroup; 2] {
    std::array::from_fn(|_| {
        let mut entries = vec![
            bind::buffer(0, camera_buf),
            bind::buffer(26, temporal_view_buf),
            bind::view(27, &resources.dfg_table),
            #[cfg(feature = "render-shadows")]
            bind::view(1, &resources.shadow_array_view),
            #[cfg(feature = "render-shadows")]
            bind::sampler(2, &resources.shadow_compare_sampler),
            bind::view(3, &resources.environment_views[0]),
            bind::sampler(4, &resources.environment_sampler),
            bind::sampler(6, &resources.material_sampler),
            #[cfg(feature = "render-shadows")]
            bind::view(9, &resources.point_shadow_cube_array_view),
            #[cfg(feature = "render-shadows")]
            bind::sampler(10, &resources.shadow_compare_sampler),
            bind::buffer(11, legacy_light_grid_buf),
            #[cfg(feature = "render-shadows")]
            bind::view(12, &resources.projected_shadow_array_view),
            #[cfg(feature = "render-shadows")]
            bind::sampler(13, &resources.shadow_compare_sampler),
            #[cfg(feature = "render-shadows")]
            bind::sampler(18, &resources.shadow_point_sampler),
            bind::buffer(20, local_light_buf),
            bind::buffer(21, light_tree_buf),
            bind::view(19, &resources.environment_views[1]),
            bind::buffer(35, &resources.environment_sh),
            bind::buffer(22, &resources.material_table_buf),
            bind::view(23, &resources.pack_materials.color),
            bind::view(24, &resources.pack_materials.normal),
            bind::view(25, &resources.pack_materials.surface),
        ];
        entries.push(bind::view(39, &resources.screen_depth));
        entries.push(bind::view(40, &resources.screen_light));
        entries.push(bind::view(73, &resources.screen_gi_light));
        entries.push(bind::view(74, &resources.screen_gi_dir));
        entries.push(bind::view(70, &resources.screen_probe_light));
        entries.push(bind::view(71, &resources.screen_probe_geo));
        entries.push(bind::view(41, &resources.probe_cubes));
        entries.push(bind::buffer(42, &resources.probe_uniform));
        entries.push(bind::view(43, &resources.light_textures));
        entries.push(bind::view(44, &resources.ltc));
        entries.push(bind::view(45, &resources.probe_irradiance));
        entries.push(bind::view(54, &resources.probe_visibility));
        entries.push(bind::view(55, &resources.probe_data));
        entries.push(bind::view(56, &resources.probe_cells));
        entries.push(bind::view(72, &resources.lightmaps));
        entries.push(bind::view(46, &resources.pack_materials.height));
        entries.push(bind::view(47, &resources.transmission));
        entries.push(bind::buffer(48, &resources.decals));
        entries.push(bind::view(49, &resources.decal_textures));
        #[cfg(feature = "render-water")]
        entries.push(bind::view(50, &resources.caustics));
        #[cfg(feature = "render-water")]
        entries.push(bind::buffer(51, &resources.caustic_window));
        #[cfg(feature = "render-water")]
        entries.push(bind::view(75, &resources.waterside));
        #[cfg(feature = "render-water")]
        entries.push(bind::buffer(76, &resources.waterside_window));
        entries.push(bind::buffer(52, &resources.light_clusters));
        entries.extend(resources.gi.entries());
        entries.extend(resources.atmosphere.entries());
        entries.extend(resources.cloud_entries());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera_bg"),
            layout,
            entries: &entries,
        })
    })
}
