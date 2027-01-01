use std::cell::{Cell, Ref, RefCell};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};

use super::screen_space::{
    REFLECTION_FADE, REFLECTION_THICKNESS, SCREEN_LIGHT_FORMAT, SCREEN_REFLECTIONS, SceneTargets,
    ScreenSpaceFrame,
};
use crate::render::depth::DEPTH_FORMAT;
use crate::render::frame::passes::FrameContext;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::multisample::scene_multisampled;
use crate::render::post::on_demand::OnDemand;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::uniforms::CameraUniforms;
use crate::render::{bind, buffers};

pub(crate) fn ray_traced_reflections_wanted(preset: bool) -> bool {
    asterune_env::RAY_TRACING.toggle().unwrap_or(preset)
}

fn ray_traced_reflection_source() -> String {
    [
        "enable wgpu_ray_query;\n",
        wgsl!("camera_uniforms"),
        crate::render::shaders::ATMOSPHERE.get(),
        wgsl!("screen_trace"),
        crate::render::shaders::LIGHTING.get(),
        wgsl!("light_probes"),
        &crate::render::lighting::dynamic_gi::gi_reflection_source(),
        wgsl!("gi_gather"),
        wgsl!("materials/common"),
        wgsl!("materials/table"),
        wgsl!("materials/pack"),
        wgsl!("ray_tracing"),
        wgsl!("reflections_common"),
        wgsl!("reflections"),
        wgsl!("reflections_rt"),
    ]
    .concat()
}

fn wavefront_source(sun: bool, terrain: bool) -> String {
    use crate::render::world_variants::off;
    let mut source = ray_traced_reflection_source() + wgsl!("reflections_rt_wavefront");
    let mut leave_out = |from: &str, to: &str| {
        debug_assert!(source.contains(from), "{from}");
        source = source.replacen(from, to, 1);
    };
    if !sun {
        let off = off::SUN_SHADOWS | off::CLOUD_SHADOWS;
        leave_out(
            "const WORLD_OFF: u32 = 0u;",
            &format!("const WORLD_OFF: u32 = {off}u;"),
        );
        leave_out(
            "const RT_SUN_SHADOW_RAY: bool = true;",
            "const RT_SUN_SHADOW_RAY: bool = false;",
        );
    }
    if !terrain {
        leave_out(
            "const RT_HAS_TERRAIN: bool = true;",
            "const RT_HAS_TERRAIN: bool = false;",
        );
    }
    source
}

const SHADE_JOB_BYTES: u64 = 64;
const SHADE_JOBS: u32 = 1 << 21;
const SHADE_TALLY_BYTES: u64 = 32;
const SHADE_TALLY_COUNT: u64 = 12;

fn shade_bands(width: u32, height: u32) -> Vec<[u32; 2]> {
    let rows = (SHADE_JOBS / width.max(1) / 8 * 8).max(8);
    (0..height)
        .step_by(rows as usize)
        .map(|first| [first, rows.min(height - first)])
        .collect()
}

struct WavefrontPipelines {
    trace_layout: wgpu::BindGroupLayout,
    shade_layout: wgpu::BindGroupLayout,
    trace: wgpu::ComputePipeline,
    trace_lattice: wgpu::ComputePipeline,
    prepare: wgpu::ComputePipeline,
    shade: wgpu::ComputePipeline,
    shade_no_terrain: wgpu::ComputePipeline,
    shade_no_sun_or_terrain: wgpu::ComputePipeline,
}

impl WavefrontPipelines {
    fn new(
        device: &wgpu::Device,
        camera: &wgpu::BindGroupLayout,
        trace: &wgpu::BindGroupLayout,
        scene: &wgpu::BindGroupLayout,
    ) -> Self {
        use wgpu::ShaderStages;
        let compute = ShaderStages::COMPUTE;
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_wavefront_trace_bgl"),
            entries: &[
                layout::storage_mut(0, compute),
                layout::storage_mut(1, compute),
            ],
        });
        let shade_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_wavefront_shade_bgl"),
            entries: &[layout::storage(0, compute), layout::storage(1, compute)],
        });
        let pipeline = |label, jobs, module: &wgpu::ShaderModule, entry| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(camera), Some(trace), Some(jobs), Some(scene)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let [full, no_terrain, no_sun_or_terrain] = pipeline_cache::shader_modules(
            device,
            [(true, true), (true, false), (false, false)].map(|(sun, terrain)| {
                (
                    "reflection_wavefront_shader",
                    wavefront_source(sun, terrain).into(),
                )
            }),
        );
        let [
            trace,
            trace_lattice,
            prepare,
            shade,
            shade_no_terrain,
            shade_no_sun_or_terrain,
        ] = pipeline_cache::build_each(
            [
                ("reflection_trace_rays", &trace_layout, &full, "trace_rays"),
                (
                    "reflection_trace_lattice",
                    &trace_layout,
                    &full,
                    "trace_lattice",
                ),
                (
                    "reflection_shade_args",
                    &trace_layout,
                    &full,
                    "prepare_shade",
                ),
                ("reflection_shade", &shade_layout, &full, "shade_hits"),
                ("reflection_shade", &shade_layout, &no_terrain, "shade_hits"),
                (
                    "reflection_shade",
                    &shade_layout,
                    &no_sun_or_terrain,
                    "shade_hits",
                ),
            ],
            |(label, jobs, module, entry)| pipeline(label, jobs, module, entry),
        );
        Self {
            trace,
            trace_lattice,
            prepare,
            shade,
            shade_no_terrain,
            shade_no_sun_or_terrain,
            trace_layout,
            shade_layout,
        }
    }

    fn bands(&self, device: &wgpu::Device, width: u32, height: u32) -> Vec<WavefrontBand> {
        let bands = shade_bands(width, height);
        let most = bands
            .iter()
            .map(|[_, rows]| rows * width)
            .max()
            .unwrap_or(1);
        let jobs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reflection_shade_jobs"),
            size: u64::from(most) * SHADE_JOB_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        bands
            .into_iter()
            .map(|[first, rows]| {
                use wgpu::util::DeviceExt;
                let words = [0, 0, 0, 0, first, rows, 0, 0];
                debug_assert_eq!(size_of_val(&words) as u64, SHADE_TALLY_BYTES);
                let tally = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("reflection_shade_tally"),
                    contents: bytemuck::bytes_of(&words),
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::INDIRECT
                        | wgpu::BufferUsages::COPY_DST,
                });
                let group = |layout| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("reflection_wavefront_bg"),
                        layout,
                        entries: &[bind::buffer(0, &jobs), bind::buffer(1, &tally)],
                    })
                };
                WavefrontBand {
                    trace: group(&self.trace_layout),
                    shade: group(&self.shade_layout),
                    tally,
                    first,
                    rows,
                }
            })
            .collect()
    }
}

struct WavefrontBand {
    tally: wgpu::Buffer,
    trace: wgpu::BindGroup,
    shade: wgpu::BindGroup,
    first: u32,
    rows: u32,
}

const TRACED_RAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
const REUSED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Uint;
const FAST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

/// `reflections.wgsl`'s parameters. Must match `ReflectionParams`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ReflectionParams {
    ndc_to_world: [[f32; 4]; 4],
    history_view_proj: [[f32; 4]; 4],
    march: [f32; 4],
    shape: [f32; 4],
    history: [f32; 4],
    planar_view_proj: [[f32; 4]; 4],
    planar_plane: [f32; 4],
    planar_on: [f32; 4],
    planar_rect: [f32; 4],
    trace: [f32; 4],
    history_ndc_to_world: [[f32; 4]; 4],
    history_eye: [f32; 4],
    sampling: [f32; 4],
    jitter_shift: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CompositeParams {
    view: [f32; 4],
    exposure: [f32; 4],
    ray: [f32; 4],
    ray_x: [f32; 4],
    ray_y: [f32; 4],
    projection: [f32; 4],
}

struct ScreenReflections {
    trace_pipeline: wgpu::ComputePipeline,
    ray_traced_pipeline: Option<wgpu::ComputePipeline>,
    wavefront: Option<WavefrontPipelines>,
    trace_layout: wgpu::BindGroupLayout,
    reuse_pipeline: wgpu::ComputePipeline,
    reuse_layout: wgpu::BindGroupLayout,
    gi_layout: wgpu::BindGroupLayout,
    gi_group: RefCell<Option<(u32, wgpu::BindGroup)>>,
    resolve_pipeline: wgpu::ComputePipeline,
    resolve_layout: wgpu::BindGroupLayout,
    motion_layout: wgpu::BindGroupLayout,
    motion_group: RefCell<Option<(wgpu::TextureView, wgpu::BindGroup)>>,
    texels: RefCell<Option<TexelBindings>>,
    filter_pipeline: wgpu::ComputePipeline,
    filter_layout: wgpu::BindGroupLayout,
    filter_bind_groups: [wgpu::BindGroup; 2],
    composite_pipeline: wgpu::RenderPipeline,
    composite_layout: wgpu::BindGroupLayout,
    composite_bind_groups: [wgpu::BindGroup; 2],
    params: wgpu::Buffer,
    composite_params: wgpu::Buffer,
    blue_noise: wgpu::Texture,
    blue_noise_view: wgpu::TextureView,
    blue_noise_uploaded: Cell<bool>,
}

impl ScreenReflections {
    fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        scene: &SceneViews,
        history: &ReflectionHistory,
    ) -> Self {
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_trace_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::texture(1, wgpu::ShaderStages::COMPUTE).uint(),
                layout::texture(2, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::storage_texture(3, wgpu::ShaderStages::COMPUTE, SCREEN_LIGHT_FORMAT),
                layout::texture(9, wgpu::ShaderStages::COMPUTE),
                layout::texture(11, wgpu::ShaderStages::COMPUTE),
                layout::depth_texture(12, wgpu::ShaderStages::COMPUTE),
                layout::sampler(13, wgpu::ShaderStages::COMPUTE),
                layout::texture(14, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::storage_texture(15, wgpu::ShaderStages::COMPUTE, TRACED_RAY_FORMAT),
                layout::texture(21, wgpu::ShaderStages::COMPUTE).unfilterable(),
            ],
        });
        let gi_layout = crate::render::lighting::dynamic_gi::gi_reflection_layout(device);
        let ray_traced = |scene_layout: &wgpu::BindGroupLayout| {
            let shader = crate::render::builtin_shaders::module(
                device,
                "reflection_ray_traced_shader",
                ray_traced_reflection_source(),
            );
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("reflection_ray_traced"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("reflection_ray_traced_layout"),
                        bind_group_layouts: &[
                            Some(camera_bgl),
                            Some(&trace_layout),
                            Some(&gi_layout),
                            Some(scene_layout),
                        ],
                        immediate_size: 0,
                    }),
                ),
                module: &shader,
                entry_point: Some("trace"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let scene_layout = device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
            .then(|| crate::render::ray_tracing::ray_tracing_layout(device));
        let ([trace_shader, composite_shader], ray_traced_pipeline, wavefront) =
            asterune_platform::thread::scope(|scope| {
                use pipeline_cache::{join, spawn};
                let (trace_layout, ray_traced) = (&trace_layout, &ray_traced);
                let rays = scene_layout.as_ref().map(|scene_layout| {
                    (
                        spawn(scope, move || ray_traced(scene_layout)),
                        spawn(scope, move || {
                            WavefrontPipelines::new(device, camera_bgl, trace_layout, scene_layout)
                        }),
                    )
                });
                let modules = pipeline_cache::shader_modules(
                    device,
                    [
                        (
                            "reflection_trace_shader",
                            [
                                wgsl!("camera_uniforms"),
                                wgsl!("screen_trace"),
                                &crate::render::lighting::dynamic_gi::gi_reflection_source(),
                                wgsl!("reflections_common"),
                                wgsl!("reflections"),
                                wgsl!("reflections_screen"),
                            ]
                            .concat()
                            .into(),
                        ),
                        (
                            "reflection_composite_shader",
                            wgsl_join!(wgsl!("reflections_common"), wgsl!("reflections_composite"))
                                .into(),
                        ),
                    ],
                );
                let (single, wavefront) = rays.unzip();
                (modules, single.map(join), wavefront.map(join))
            });
        let trace_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("reflection_trace"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("reflection_trace_layout"),
                        bind_group_layouts: &[
                            Some(camera_bgl),
                            Some(&trace_layout),
                            Some(&gi_layout),
                        ],
                        immediate_size: 0,
                    }),
                ),
                module: &trace_shader,
                entry_point: Some("trace"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let reuse_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_reuse_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::texture(4, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(9, wgpu::ShaderStages::COMPUTE),
                layout::texture(10, wgpu::ShaderStages::COMPUTE),
                layout::texture(16, wgpu::ShaderStages::COMPUTE).uint(),
                layout::storage_texture(22, wgpu::ShaderStages::COMPUTE, REUSED_FORMAT),
            ],
        });
        let reuse_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("reflection_reuse"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("reflection_reuse_layout"),
                        bind_group_layouts: &[Some(camera_bgl), Some(&reuse_layout)],
                        immediate_size: 0,
                    }),
                ),
                module: &trace_shader,
                entry_point: Some("reuse"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_resolve_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::texture(1, wgpu::ShaderStages::COMPUTE).uint(),
                layout::texture(5, wgpu::ShaderStages::COMPUTE),
                layout::texture(6, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::storage_texture(7, wgpu::ShaderStages::COMPUTE, SCREEN_LIGHT_FORMAT),
                layout::storage_texture(8, wgpu::ShaderStages::COMPUTE, SCREEN_LIGHT_FORMAT),
                layout::texture(16, wgpu::ShaderStages::COMPUTE).uint(),
                layout::storage_texture(17, wgpu::ShaderStages::COMPUTE, SCREEN_LIGHT_FORMAT),
                layout::texture(18, wgpu::ShaderStages::COMPUTE),
                layout::storage_texture(19, wgpu::ShaderStages::COMPUTE, FAST_FORMAT),
                layout::texture(20, wgpu::ShaderStages::COMPUTE).uint(),
                layout::texture(23, wgpu::ShaderStages::COMPUTE).uint(),
            ],
        });
        let motion_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_motion_bgl"),
            entries: &[layout::texture(0, wgpu::ShaderStages::COMPUTE).unfilterable()],
        });
        let resolve_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("reflection_resolve"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("reflection_resolve_layout"),
                        bind_group_layouts: &[
                            Some(camera_bgl),
                            Some(&resolve_layout),
                            Some(&motion_layout),
                        ],
                        immediate_size: 0,
                    }),
                ),
                module: &trace_shader,
                entry_point: Some("resolve"),
                compilation_options: crate::render::builtin_shaders::writes_before_reading(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let filter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_filter_bgl"),
            entries: &[
                layout::texture(1, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(2, wgpu::ShaderStages::COMPUTE).uint(),
                layout::texture(3, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(4, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::uniform(5, wgpu::ShaderStages::COMPUTE),
                layout::texture(6, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(7, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(8, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(9, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::storage_texture(10, wgpu::ShaderStages::COMPUTE, SCREEN_LIGHT_FORMAT),
            ],
        });
        let filter_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("reflection_filter"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("reflection_filter_layout"),
                        bind_group_layouts: &[Some(&filter_layout)],
                        immediate_size: 0,
                    }),
                ),
                module: &composite_shader,
                entry_point: Some("spatial_filter"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("reflection_composite_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(2, wgpu::ShaderStages::FRAGMENT).uint(),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(4, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::uniform(5, wgpu::ShaderStages::FRAGMENT),
                layout::texture(6, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(7, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(8, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(9, wgpu::ShaderStages::FRAGMENT).unfilterable(),
            ],
        });
        let composite_pipeline = || {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("reflection_composite"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("reflection_composite_layout"),
                        bind_group_layouts: &[Some(&composite_layout)],
                        immediate_size: 0,
                    }),
                ),
                vertex: wgpu::VertexState {
                    module: &composite_shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &composite_shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::One,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent::REPLACE,
                        }),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let (
            composite_pipeline,
            [
                trace_pipeline,
                reuse_pipeline,
                resolve_pipeline,
                filter_pipeline,
            ],
        ) = asterune_platform::thread::scope(|scope| {
            let composite = pipeline_cache::spawn(scope, composite_pipeline);
            let compute = pipeline_cache::compute_pipelines([
                &trace_pipeline,
                &reuse_pipeline,
                &resolve_pipeline,
                &filter_pipeline,
            ]);
            (pipeline_cache::join(composite), compute)
        });
        let params = buffers::uniform(
            device,
            "reflection_params",
            std::mem::size_of::<ReflectionParams>() as u64,
        );
        let composite_params = buffers::uniform(
            device,
            "reflection_composite_params",
            std::mem::size_of::<CompositeParams>() as u64,
        );
        let blue_noise = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("reflection_blue_noise"),
            size: wgpu::Extent3d {
                width: super::blue_noise::SIZE,
                height: super::blue_noise::SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let blue_noise_view = blue_noise.create_view(&Default::default());
        let filter_bind_groups = Self::filter_bind_groups(
            device,
            &filter_layout,
            &composite_params,
            scene,
            history,
            &blue_noise_view,
        );
        let composite_bind_groups = Self::composite_bind_groups(
            device,
            &composite_layout,
            &composite_params,
            scene,
            history,
            &blue_noise_view,
        );
        Self {
            trace_pipeline,
            ray_traced_pipeline,
            wavefront,
            trace_layout,
            reuse_pipeline,
            reuse_layout,
            gi_layout,
            gi_group: Default::default(),
            resolve_pipeline,
            resolve_layout,
            motion_layout,
            motion_group: RefCell::new(None),
            texels: RefCell::new(None),
            filter_pipeline,
            filter_layout,
            filter_bind_groups,
            composite_pipeline,
            composite_layout,
            composite_bind_groups,
            params,
            composite_params,
            blue_noise,
            blue_noise_view,
            blue_noise_uploaded: Cell::new(false),
        }
    }

    fn texel_bindings(
        &self,
        device: &wgpu::Device,
        scale: u32,
        size: [u32; 2],
        scene: &SceneViews,
        history: &ReflectionHistory,
        planar: &PlanarTargets,
    ) -> TexelBindings {
        let texture = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0].div_ceil(scale),
                        height: size[1].div_ceil(scale),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let traced = texture("screen_reflections_traced", SCREEN_LIGHT_FORMAT);
        let traced_ray = texture("screen_reflections_traced_ray", TRACED_RAY_FORMAT);
        let reused = texture("screen_reflections_reused", REUSED_FORMAT);
        let mirrored = planar.picture.made().unwrap_or(&planar.none);
        let trace = |adapted: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("reflection_trace_bg"),
                layout: &self.trace_layout,
                entries: &[
                    bind::buffer(0, &self.params),
                    bind::view(1, &scene.surface),
                    bind::view(2, &scene.color),
                    bind::view(3, &traced),
                    bind::view(9, adapted),
                    bind::view(11, &mirrored.color_view),
                    bind::view(12, &mirrored.depth_view),
                    bind::sampler(13, &planar.sampler),
                    bind::view(14, &scene.reflection),
                    bind::view(15, &traced_ray),
                    bind::view(21, &self.blue_noise_view),
                ],
            })
        };
        let reuse = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reflection_reuse_bg"),
            layout: &self.reuse_layout,
            entries: &[
                bind::buffer(0, &self.params),
                bind::view(4, &traced),
                bind::view(9, &scene.adapted[0]),
                bind::view(10, &scene.adapted[1]),
                bind::view(16, &traced_ray),
                bind::view(22, &reused),
            ],
        });
        let resolve = |slot: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("reflection_resolve_bg"),
                layout: &self.resolve_layout,
                entries: &[
                    bind::buffer(0, &self.params),
                    bind::view(1, &scene.surface),
                    bind::view(5, &history.resolved_views[1 - slot]),
                    bind::view(6, &history.state_views[1 - slot]),
                    bind::view(7, &history.resolved_views[slot]),
                    bind::view(8, &history.state_views[slot]),
                    bind::view(16, &traced_ray),
                    bind::view(17, &history.aux_views[slot]),
                    bind::view(18, &history.aux_views[1 - slot]),
                    bind::view(19, &history.fast_views[slot]),
                    bind::view(20, &history.fast_views[1 - slot]),
                    bind::view(23, &reused),
                ],
            })
        };
        let wavefront = self.wavefront.as_ref().map(|wavefront| {
            wavefront.bands(device, size[0].div_ceil(scale), size[1].div_ceil(scale))
        });
        TexelBindings {
            scale,
            trace: [trace(&scene.adapted[0]), trace(&scene.adapted[1])],
            reuse,
            resolve: [resolve(0), resolve(1)],
            wavefront,
        }
    }

    fn filter_bind_groups(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        composite_params: &wgpu::Buffer,
        scene: &SceneViews,
        history: &ReflectionHistory,
        blue_noise: &wgpu::TextureView,
    ) -> [wgpu::BindGroup; 2] {
        let filter = |slot: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("reflection_filter_bg"),
                layout,
                entries: &[
                    bind::view(1, &history.resolved_views[slot]),
                    bind::view(2, &scene.surface),
                    bind::view(3, &history.state_views[slot]),
                    bind::view(4, &history.aux_views[slot]),
                    bind::buffer(5, composite_params),
                    bind::view(6, &scene.adapted[0]),
                    bind::view(7, &scene.adapted[1]),
                    bind::view(8, &scene.depth),
                    bind::view(9, blue_noise),
                    bind::view(10, &history.filtered_view),
                ],
            })
        };
        [filter(0), filter(1)]
    }

    fn composite_bind_groups(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        composite_params: &wgpu::Buffer,
        scene: &SceneViews,
        history: &ReflectionHistory,
        blue_noise: &wgpu::TextureView,
    ) -> [wgpu::BindGroup; 2] {
        let composite = |slot: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("reflection_composite_bg"),
                layout,
                entries: &[
                    bind::view(0, &scene.reflection),
                    bind::view(1, &history.filtered_view),
                    bind::view(2, &scene.surface),
                    bind::view(3, &history.state_views[slot]),
                    bind::view(4, &history.aux_views[slot]),
                    bind::buffer(5, composite_params),
                    bind::view(6, &scene.adapted[0]),
                    bind::view(7, &scene.adapted[1]),
                    bind::view(8, &scene.depth),
                    bind::view(9, blue_noise),
                ],
            })
        };
        [composite(0), composite(1)]
    }

    fn rebind(&mut self, device: &wgpu::Device, scene: &SceneViews, history: &ReflectionHistory) {
        self.filter_bind_groups = Self::filter_bind_groups(
            device,
            &self.filter_layout,
            &self.composite_params,
            scene,
            history,
            &self.blue_noise_view,
        );
        self.composite_bind_groups = Self::composite_bind_groups(
            device,
            &self.composite_layout,
            &self.composite_params,
            scene,
            history,
            &self.blue_noise_view,
        );
        *self.texels.get_mut() = None;
    }
}

struct TexelBindings {
    scale: u32,
    trace: [wgpu::BindGroup; 2],
    reuse: wgpu::BindGroup,
    resolve: [wgpu::BindGroup; 2],
    wavefront: Option<Vec<WavefrontBand>>,
}

fn glossy_ray_share([width, height]: [u32; 2]) -> u32 {
    let times = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
    match times {
        ..1.5 => 1,
        1.5..3.0 => 2,
        _ => 4,
    }
}

struct SceneViews {
    depth: wgpu::TextureView,
    surface: wgpu::TextureView,
    reflection: wgpu::TextureView,
    color: wgpu::TextureView,
    adapted: [wgpu::TextureView; 2],
}

impl SceneViews {
    fn new(scene: &SceneTargets<'_>, depth: &wgpu::TextureView) -> Self {
        Self {
            depth: depth.clone(),
            surface: scene.surface.clone(),
            reflection: scene.reflection.clone(),
            color: scene.color.clone(),
            adapted: scene.adapted.map(Clone::clone),
        }
    }
}

struct PlanarTargets {
    picture: OnDemand<PlanarPicture>,
    none: PlanarPicture,
    sampler: wgpu::Sampler,
}

pub(crate) struct PlanarPicture {
    pub(crate) color_view: wgpu::TextureView,
    pub(crate) depth_view: wgpu::TextureView,
}

impl PlanarPicture {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let attachment = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        Self {
            color_view: attachment("planar_reflection_color", SCREEN_LIGHT_FORMAT),
            depth_view: attachment("planar_reflection_depth", DEPTH_FORMAT),
        }
    }
}

struct ReflectionHistory {
    resolved: [wgpu::Texture; 2],
    resolved_views: [wgpu::TextureView; 2],
    state_views: [wgpu::TextureView; 2],
    aux_views: [wgpu::TextureView; 2],
    fast_views: [wgpu::TextureView; 2],
    filtered_view: wgpu::TextureView,
}

pub(crate) struct Reflections {
    pipelines: ScreenReflections,
    scene: SceneViews,
    history: ReflectionHistory,
    slot: Cell<usize>,
    pub(crate) history_valid: Cell<bool>,
    view_proj: Cell<Option<Mat4>>,
    jitter: Cell<Vec2>,
    eye: Cell<Vec3>,
    planar: PlanarTargets,
    pub(crate) planar_view: Cell<Option<crate::render::post::planar_reflection::PlanarView>>,
    #[cfg(test)]
    pub(crate) rays: Cell<Option<u32>>,
    ray_share: Cell<u32>,
    #[cfg(test)]
    pub(crate) chosen_ray_share: Cell<Option<u32>>,
}

struct ReflectionTargets {
    history: ReflectionHistory,
    planar: PlanarTargets,
}

impl ReflectionTargets {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let traced_size = if scene_multisampled() {
            [1, 1]
        } else {
            [width.max(1), height.max(1)]
        };
        let size = wgpu::Extent3d {
            width: traced_size[0],
            height: traced_size[1],
            depth_or_array_layers: 1,
        };
        let texture = |label, format, copies: bool| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | if copies {
                        wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST
                    } else {
                        wgpu::TextureUsages::empty()
                    },
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let resolved =
            [(); 2].map(|()| texture("screen_reflections_resolved", SCREEN_LIGHT_FORMAT, true));
        Self {
            history: ReflectionHistory {
                resolved_views: [0, 1]
                    .map(|index| resolved[index].create_view(&Default::default())),
                state_views: [(); 2].map(|()| {
                    texture("screen_reflections_state", SCREEN_LIGHT_FORMAT, true)
                        .create_view(&Default::default())
                }),
                aux_views: [(); 2].map(|()| {
                    texture("screen_reflections_aux", SCREEN_LIGHT_FORMAT, false)
                        .create_view(&Default::default())
                }),
                fast_views: [(); 2].map(|()| {
                    texture("screen_reflections_fast", FAST_FORMAT, false)
                        .create_view(&Default::default())
                }),
                filtered_view: texture("screen_reflections_filtered", SCREEN_LIGHT_FORMAT, false)
                    .create_view(&Default::default()),
                resolved,
            },
            planar: PlanarTargets {
                picture: OnDemand::new(traced_size[0], traced_size[1]),
                none: PlanarPicture::new(device, 1, 1),
                sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("planar_reflection_sampler"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                }),
            },
        }
    }
}

impl Reflections {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        scene: &SceneTargets<'_>,
        depth: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let targets = ReflectionTargets::new(device, width, height);
        let scene = SceneViews::new(scene, depth);
        let pipelines = ScreenReflections::new(device, camera_bgl, &scene, &targets.history);
        Self {
            pipelines,
            scene,
            history: targets.history,
            slot: Cell::new(0),
            history_valid: Cell::new(false),
            view_proj: Cell::new(None),
            jitter: Cell::new(Vec2::ZERO),
            eye: Cell::new(Vec3::ZERO),
            planar: targets.planar,
            planar_view: Cell::new(None),
            #[cfg(test)]
            rays: Cell::new(None),
            ray_share: Cell::new(1),
            #[cfg(test)]
            chosen_ray_share: Cell::new(None),
        }
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        scene: &SceneTargets<'_>,
        depth: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        let targets = ReflectionTargets::new(device, width, height);
        self.scene = SceneViews::new(scene, depth);
        self.pipelines.rebind(device, &self.scene, &targets.history);
        self.history_valid.set(false);
        self.history = targets.history;
        self.planar = targets.planar;
        self.planar_view.set(None);
    }

    pub(crate) fn planar_picture(&self, device: &wgpu::Device) -> &PlanarPicture {
        self.planar.picture.get_or_make(|width, height| {
            *self.pipelines.texels.borrow_mut() = None;
            PlanarPicture::new(device, width, height)
        })
    }

    fn texels(&self, device: &wgpu::Device, scale: u32) -> Ref<'_, TexelBindings> {
        let pipelines = &self.pipelines;
        let stale = pipelines
            .texels
            .borrow()
            .as_ref()
            .is_none_or(|texels| texels.scale != scale);
        if stale {
            let resolved = &self.history.resolved[0];
            let size = [resolved.width(), resolved.height()];
            let texels = pipelines.texel_bindings(
                device,
                scale,
                size,
                &self.scene,
                &self.history,
                &self.planar,
            );
            *pipelines.texels.borrow_mut() = Some(texels);
        }
        Ref::map(pipelines.texels.borrow(), |texels| {
            texels.as_ref().expect("made above")
        })
    }

    #[cfg(test)]
    pub(crate) fn last_resolved(&self) -> &wgpu::Texture {
        &self.history.resolved[1 - self.slot.get()]
    }

    pub(crate) fn ray_traced_available(&self) -> bool {
        self.pipelines.ray_traced_pipeline.is_some()
    }
}

fn pixel_rays(view_proj: Mat4, eye: Vec3, viewport: [f32; 4], size: [u32; 2]) -> [Vec3; 3] {
    let ndc_to_world = view_proj.inverse();
    let w_row = view_proj.row(3);
    let ray_at = |x: f32, y: f32| {
        let world = ndc_to_world.project_point3(Vec3::new(x, y, 0.5));
        (world - eye) / w_row.dot(world.extend(1.0)).max(1e-6)
    };
    let origin = ray_at(0.0, 0.0);
    let per_ndc_x = ray_at(1.0, 0.0) - origin;
    let per_ndc_y = ray_at(0.0, 1.0) - origin;
    let [vx, vy, vw, vh] = viewport.map(|v| v.max(1e-6));
    let [w, h] = size.map(|s| s.max(1) as f32);
    let ndc_x = [2.0 * (0.5 / w - vx) / vw - 1.0, 2.0 / (w * vw)];
    let ndc_y = [1.0 - 2.0 * (0.5 / h - vy) / vh, -2.0 / (h * vh)];
    [
        origin + per_ndc_x * ndc_x[0] + per_ndc_y * ndc_y[0],
        per_ndc_x * ndc_x[1],
        per_ndc_y * ndc_y[1],
    ]
}

impl Gfx {
    pub(crate) fn write_reflection_params(&self, camera: &CameraUniforms, frame: ScreenSpaceFrame) {
        if frame.has(SCREEN_REFLECTIONS) {
            let view_proj = Mat4::from_cols_array_2d(&camera.view_proj);
            let reflections = &self.screen_space.reflections;
            let pipelines = &reflections.pipelines;
            if !pipelines.blue_noise_uploaded.replace(true) {
                let size = super::blue_noise::SIZE;
                self.queue.write_texture(
                    pipelines.blue_noise.as_image_copy(),
                    super::blue_noise::TILE,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size * 2),
                        rows_per_image: Some(size),
                    },
                    wgpu::Extent3d {
                        width: size,
                        height: size,
                        depth_or_array_layers: 1,
                    },
                );
            }
            let rays = frame.reflection_rays;
            #[cfg(test)]
            let rays = reflections.rays.get().unwrap_or(rays);
            let history_view_proj = reflections.view_proj.get().unwrap_or(view_proj);
            let history_valid = reflections.view_proj.get().is_some();
            let params = ReflectionParams {
                ndc_to_world: view_proj.inverse().to_cols_array_2d(),
                history_view_proj: history_view_proj.to_cols_array_2d(),
                history_ndc_to_world: history_view_proj.inverse().to_cols_array_2d(),
                history_eye: if history_valid {
                    reflections.eye.get().extend(1.0).to_array()
                } else {
                    [0.0; 4]
                },
                sampling: {
                    let sequence = self.temporal.sequence.get();
                    #[allow(unused_mut)]
                    let mut share = glossy_ray_share(self.screen_space.size());
                    #[cfg(test)]
                    if let Some(chosen) = reflections.chosen_ray_share.get() {
                        share = chosen;
                    }
                    if frame.reflection_scale < 2 || rays > 1 || !self.temporal.accumulates.get() {
                        share = 1;
                    }
                    reflections.ray_share.set(share);
                    let turn = (sequence + sequence / 4) % u64::from(share);
                    let [x, y] = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]][match share {
                        2 => turn as usize * 2,
                        _ => turn as usize,
                    }];
                    [rays.max(1) as f32, share as f32, x, y]
                },
                history: [
                    if self.temporal.accumulates.get() && reflections.history_valid.get() {
                        1.0
                    } else {
                        0.0
                    },
                    self.exposure.get(),
                    if self.auto_exposure_settings.get().0 && self.auto_exposure.is_primed() {
                        1.0
                    } else {
                        0.0
                    },
                    self.auto_exposure.adapted_index() as f32,
                ],
                march: [
                    frame.reflection_steps as f32,
                    frame.reflection_refinement as f32,
                    if self.temporal.accumulates.get() {
                        1.0
                    } else {
                        0.0
                    },
                    if self.temporal.accumulates.get() {
                        (self.temporal.sequence.get() % 65_536) as f32
                    } else {
                        0.0
                    },
                ],
                shape: [
                    REFLECTION_FADE[1],
                    0.0,
                    REFLECTION_THICKNESS[0],
                    REFLECTION_THICKNESS[1],
                ],
                planar_view_proj: reflections
                    .planar_view
                    .get()
                    .map_or(Mat4::IDENTITY, |view| view.view_proj)
                    .to_cols_array_2d(),
                planar_plane: reflections
                    .planar_view
                    .get()
                    .map_or([0.0; 4], |view| view.plane.to_array()),
                planar_on: [
                    if reflections.planar_view.get().is_some() {
                        1.0
                    } else {
                        0.0
                    },
                    0.0,
                    0.0,
                    0.0,
                ],
                planar_rect: reflections
                    .planar_view
                    .get()
                    .map_or([0.0; 4], |view| view.rect.to_array()),
                trace: {
                    let offset = if frame.reflection_scale > 1 && self.temporal.accumulates.get() {
                        [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]]
                            [(self.temporal.sequence.get() % 4) as usize]
                    } else {
                        [0.0, 0.0]
                    };
                    [
                        frame.reflection_scale as f32,
                        offset[0],
                        offset[1],
                        if frame.reflection_world_fallback {
                            1.0
                        } else {
                            0.0
                        },
                    ]
                },
                jitter_shift: if history_valid {
                    let shift =
                        reflections.jitter.get() - self.temporal.ndc_jitter(self.world_rect());
                    [shift.x, shift.y, 0.0, 0.0]
                } else {
                    [0.0; 4]
                },
            };
            self.queue
                .write_buffer(&pipelines.params, 0, bytemuck::bytes_of(&params));
            let focal =
                Vec3::new(view_proj.x_axis.y, view_proj.y_axis.y, view_proj.z_axis.y).length();
            let height = self.screen_space.size()[1].max(1) as f32;
            let [ray, ray_x, ray_y] = pixel_rays(
                view_proj,
                Vec3::from_slice(&camera.camera_pos[..3]),
                camera.viewport,
                self.screen_space.size(),
            );
            let composite = CompositeParams {
                view: [
                    2.0 / (height * focal.max(1e-3)),
                    REFLECTION_FADE[0],
                    REFLECTION_FADE[1],
                    reflections.ray_share.get() as f32,
                ],
                exposure: [params.history[1], params.history[2], params.history[3], 0.0],
                ray: ray.extend(0.0).to_array(),
                ray_x: ray_x.extend(0.0).to_array(),
                ray_y: ray_y.extend(0.0).to_array(),
                projection: camera.projection,
            };
            self.queue.write_buffer(
                &pipelines.composite_params,
                0,
                bytemuck::bytes_of(&composite),
            );
        }
    }

    pub(crate) fn reflections_pass(&self, frame: &mut FrameContext<'_>) {
        if !self.screen_space.frame.get().has(SCREEN_REFLECTIONS) {
            return;
        }
        let reflections = &self.screen_space.reflections;
        let pipelines = &reflections.pipelines;
        let [width, height] = self.screen_space.covered();
        let scale = self.screen_space.frame.get().reflection_scale;
        let texels = reflections.texels(&self.device, scale);
        let scene = pipelines
            .ray_traced_pipeline
            .as_ref()
            .filter(|_| ray_traced_reflections_wanted(frame.quality.ray_traced_reflections))
            .zip(self.ray_tracing.as_ref())
            .and_then(|(pipeline, ray_tracing)| {
                ray_tracing
                    .prepare(
                        &self.device,
                        &self.queue,
                        &mut frame.encoder,
                        &frame.draws.all_opaque,
                        frame.part_bundle,
                        frame.terrain,
                        self.frame_seconds.get(),
                    )
                    .map(|group| (pipeline, group))
            });
        let rays = self.screen_space.frame.get().reflection_rays;
        #[cfg(test)]
        let rays = reflections.rays.get().unwrap_or(rays);
        if let (Some((_, scene)), Some(wavefront), Some(bands)) = (
            scene.as_ref().filter(|_| rays <= 1),
            &pipelines.wavefront,
            &texels.wavefront,
        ) {
            let terrain = frame.terrain.is_some_and(|terrain| !terrain.is_empty());
            let sun = self.frame_camera.get().key_color[..3] != [0.0; 3];
            let shade = match (sun, terrain) {
                (_, true) => &wavefront.shade,
                (true, false) => &wavefront.shade_no_terrain,
                (false, false) => &wavefront.shade_no_sun_or_terrain,
            };
            for band in bands {
                let rows = band
                    .rows
                    .min(height.div_ceil(scale).saturating_sub(band.first));
                if rows == 0 {
                    break;
                }
                frame
                    .encoder
                    .clear_buffer(&band.tally, SHADE_TALLY_COUNT, Some(4));
                let mut begin = |label, jobs| {
                    let mut pass = frame
                        .encoder
                        .begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some(label),
                            timestamp_writes: crate::render::gpu_scopes::compute(label),
                        });
                    pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
                    pass.set_bind_group(1, &texels.trace[self.auto_exposure.adapted_index()], &[]);
                    pass.set_bind_group(2, jobs, &[]);
                    pass.set_bind_group(3, scene, &[]);
                    pass.forget_lifetime()
                };
                {
                    let mut pass = begin("reflection_trace", &band.trace);
                    pass.set_pipeline(&wavefront.trace);
                    pass.dispatch_workgroups(
                        width.div_ceil(scale).div_ceil(8),
                        rows.div_ceil(8),
                        1,
                    );
                    let share = reflections.ray_share.get();
                    if share > 1 {
                        pass.set_pipeline(&wavefront.trace_lattice);
                        let [across, down] = [width.div_ceil(scale), rows];
                        pass.dispatch_workgroups(
                            (across / 2 + 1).div_ceil(8),
                            if share == 2 { down } else { down / 2 + 1 }.div_ceil(8),
                            1,
                        );
                    }
                    pass.set_pipeline(&wavefront.prepare);
                    pass.dispatch_workgroups(1, 1, 1);
                }
                let mut pass = begin("reflection_shade", &band.shade);
                pass.set_pipeline(shade);
                pass.dispatch_workgroups_indirect(&band.tally, 0);
            }
        } else {
            let mut pass = frame
                .encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reflection_trace"),
                    timestamp_writes: crate::render::gpu_scopes::compute("reflection_trace"),
                });
            match &scene {
                Some((pipeline, group)) => {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(3, group, &[]);
                }
                None => pass.set_pipeline(&pipelines.trace_pipeline),
            }
            pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            pass.set_bind_group(1, &texels.trace[self.auto_exposure.adapted_index()], &[]);
            let generation = self.dynamic_gi.generation();
            let mut gi_group = pipelines.gi_group.borrow_mut();
            if gi_group.as_ref().map(|(made_for, _)| *made_for) != Some(generation) {
                let group = self
                    .dynamic_gi
                    .reflection_bind_group(&self.device, &pipelines.gi_layout);
                *gi_group = Some((generation, group));
            }
            if let Some((_, group)) = gi_group.as_ref() {
                pass.set_bind_group(2, group, &[]);
            }
            pass.dispatch_workgroups(
                width.div_ceil(scale).div_ceil(8),
                height.div_ceil(scale).div_ceil(8),
                1,
            );
        }
        {
            let mut pass = frame
                .encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reflection_reuse"),
                    timestamp_writes: crate::render::gpu_scopes::compute("reflection_reuse"),
                });
            pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            pass.set_pipeline(&pipelines.reuse_pipeline);
            pass.set_bind_group(1, &texels.reuse, &[]);
            pass.dispatch_workgroups(
                width.div_ceil(scale).div_ceil(8),
                height.div_ceil(scale).div_ceil(8),
                1,
            );
        }
        {
            let mut motion_cache = pipelines.motion_group.borrow_mut();
            if motion_cache
                .as_ref()
                .is_none_or(|(view, _)| view != &self.temporal.motion)
            {
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("reflection_motion_bg"),
                    layout: &pipelines.motion_layout,
                    entries: &[bind::view(0, &self.temporal.motion)],
                });
                *motion_cache = Some((self.temporal.motion.clone(), bg));
            }
            let (_, motion_bg) = motion_cache.as_ref().expect("populated above");
            let mut pass = frame
                .encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reflection_resolve"),
                    timestamp_writes: crate::render::gpu_scopes::compute("reflection_resolve"),
                });
            pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            pass.set_pipeline(&pipelines.resolve_pipeline);
            let slot = reflections.slot.get();
            pass.set_bind_group(1, &texels.resolve[slot], &[]);
            pass.set_bind_group(2, motion_bg, &[]);
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        let slot = reflections.slot.get();
        if self.temporal.keeps_history() {
            reflections.slot.set(1 - slot);
            reflections.history_valid.set(true);
            let camera = self.frame_camera.get();
            reflections
                .view_proj
                .set(Some(Mat4::from_cols_array_2d(&camera.view_proj)));
            reflections
                .jitter
                .set(self.temporal.ndc_jitter(self.world_rect()));
            reflections
                .eye
                .set(Vec3::from_slice(&camera.camera_pos[..3]));
        }
        {
            let mut pass = frame
                .encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("reflection_filter"),
                    timestamp_writes: crate::render::gpu_scopes::compute("reflection_filter"),
                });
            pass.set_pipeline(&pipelines.filter_pipeline);
            pass.set_bind_group(0, &pipelines.filter_bind_groups[slot], &[]);
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("reflection_composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.targets.scene_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(self.scene_depth_read_only_attachment()),
                timestamp_writes: crate::render::gpu_scopes::render("reflection_composite"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.set_pipeline(&pipelines.composite_pipeline);
        pass.set_bind_group(0, &pipelines.composite_bind_groups[slot], &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn screen_probe_pass(&self, frame: &mut FrameContext<'_>) {
        let probes = &self.screen_space.probes;
        if self.secondary_view.get() {
            return;
        }
        let ready = crate::render::post::screen_probes::screen_probes_wanted()
            && self.screen_space.frame.get().has(SCREEN_REFLECTIONS);
        if !ready {
            probes.forget();
            return;
        }
        let generation = self.dynamic_gi.generation();
        let mut gi_group = probes.gi_group.borrow_mut();
        if gi_group.as_ref().map(|(made_for, _)| *made_for) != Some(generation) {
            let group = self
                .dynamic_gi
                .reflection_bind_group(&self.device, &probes.gi_layout);
            *gi_group = Some((generation, group));
        }
        let Some((_, group)) = gi_group.as_ref() else {
            return;
        };
        let view_proj = Mat4::from_cols_array_2d(&self.frame_camera.get().view_proj);
        probes.trace(
            &self.queue,
            &mut frame.encoder,
            &self.camera_bgs[self.active_environment.get()],
            group,
            view_proj,
            self.temporal.frame.get() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    #[test]
    fn pixel_rays_reach_projected_points() {
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let view_proj = crate::render::depth::perspective_reverse_z(0.9, 1.6, 0.1, 500.0)
            * glam::camera::rh::view::look_at_mat4(eye, Vec3::new(-4.0, 0.5, -6.0), Vec3::Y);
        let viewport = [0.25, 0.1, 0.5, 0.8];
        let size = [400, 300];
        let [ray, ray_x, ray_y] = super::pixel_rays(view_proj, eye, viewport, size);
        for point in [
            Vec3::new(-4.0, 0.5, -6.0),
            Vec3::new(-2.0, 0.0, -1.0),
            Vec3::new(-9.0, 4.0, -20.0),
        ] {
            let clip = view_proj * point.extend(1.0);
            let ndc = clip.truncate().truncate() / clip.w;
            let local = Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            let uv =
                Vec2::new(viewport[0], viewport[1]) + local * Vec2::new(viewport[2], viewport[3]);
            let pixel = uv * Vec2::new(size[0] as f32, size[1] as f32) - 0.5;
            let reached = (ray + ray_x * pixel.x + ray_y * pixel.y) * clip.w;
            assert!(
                reached.distance(point - eye) < 1e-3 * clip.w,
                "{point}: reached {reached}, expected {}",
                point - eye
            );
        }
    }

    #[test]
    fn ray_traced_reflections_validate_without_ray_tracing_hardware() {
        let source = super::ray_traced_reflection_source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
    }
}
