use std::cell::{Cell, RefCell};
use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, UVec3, Vec3};

use crate::render::TerrainScene;
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::geometry::multi_draw::MultiDrawMeshes;
use crate::render::gfx::Gfx;
use crate::render::gfx::assemble::create_camera_bind_groups;
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::pipelines::{STATIC_VERTEX_ATTRIBUTES, static_vertex_buffers};
use crate::render::scene::Frustum;
use crate::render::shaders::{
    GI_DUMP_SHADER_SOURCE, GI_LIGHT_SHADER_SOURCE, GI_TRACE_SHADER_SOURCE,
    GI_VOXELIZE_SHADER_SOURCE,
};
use crate::render::uniforms::CameraUniforms;
use crate::render::{bind, buffers};

pub(crate) use super::gi_interface::*;

pub(crate) const GI_VOXEL: f32 = 0.25;
pub(crate) const TILE_TEXELS: u64 = 36;
pub(crate) const VIS_TILE_TEXELS: u64 = 64;

pub(crate) fn dynamic_gi_wanted(preset: bool, realistic: bool, place: Option<bool>) -> bool {
    let forced = asterune_env::DYNAMIC_GI.toggle();
    realistic
        && forced.unwrap_or(preset && place.unwrap_or(true))
        && !cfg!(any(target_os = "android", target_os = "ios"))
}

const MAX_RAYS: u32 = 128;
const MAX_UPDATES: u32 = 16384;
const SCRATCH_WORDS: u64 = 4;
const SLOT_WORDS: u64 = 10;
const VOXELIZE_SCALE: u32 = 2;
const SCHEDULE: [u32; 8] = [0, 1, 0, 2, 0, 3, 0, 4];
const VOXELIZE_TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
const STEP_STRIDE: u64 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GiConfig {
    res: u32,
    cascades: u32,
    stride: u32,
    probes: [u32; 3],
    slots: u32,
    periods: [u32; MAX_CASCADES],
}

impl GiConfig {
    fn for_resolution(resolution: u32) -> Self {
        if resolution >= 128 {
            Self {
                res: 128,
                cascades: 4,
                stride: 4,
                probes: [32, 16, 32],
                slots: 1 << 18,
                periods: [4, 8, 16, 16, 16, 16, 16, 16],
            }
        } else if resolution >= 96 {
            Self {
                res: 96,
                cascades: 5,
                stride: 4,
                probes: [24, 12, 24],
                slots: 1 << 17,
                periods: [2, 4, 8, 16, 16, 16, 16, 16],
            }
        } else if resolution >= 80 {
            Self {
                res: 96,
                cascades: 4,
                stride: 4,
                probes: [24, 12, 24],
                slots: 1 << 17,
                periods: [4, 8, 16, 16, 16, 16, 16, 16],
            }
        } else if resolution >= 64 {
            Self {
                res: 64,
                cascades: 5,
                stride: 4,
                probes: [16, 8, 16],
                slots: 1 << 16,
                periods: [1, 2, 4, 8, 8, 8, 8, 8],
            }
        } else {
            Self {
                res: 64,
                cascades: 4,
                stride: 4,
                probes: [16, 8, 16],
                slots: 1 << 16,
                periods: [2, 4, 8, 16, 16, 16, 16, 16],
            }
        }
    }

    fn probes_per_cascade(&self) -> u32 {
        self.probes.iter().product()
    }

    fn total_probes(&self) -> u32 {
        self.probes_per_cascade() * self.cascades
    }

    fn voxel_size(&self, cascade: u32) -> f32 {
        GI_VOXEL * (1u32 << cascade) as f32
    }

    fn probe_spacing(&self, cascade: u32) -> f32 {
        self.voxel_size(cascade) * self.stride as f32
    }

    fn placement(&self, cascade: u32, camera: Vec3) -> (Vec3, IVec3) {
        let spacing = self.probe_spacing(cascade);
        let centre = (camera / spacing).floor();
        let half_box = (self.res / self.stride / 2) as f32;
        let origin = (centre - Vec3::splat(half_box)) * spacing;
        let probes = UVec3::from_array(self.probes).as_vec3();
        let base = (centre - (probes * 0.5).floor()).as_ivec3();
        (origin, base)
    }

    fn schedule(&self, frame: u32) -> u32 {
        SCHEDULE[(frame % SCHEDULE.len() as u32) as usize].min(self.cascades - 1)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct GiVoxelTarget {
    origin: [f32; 4],
    size: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct GiBuildStep {
    cascade: u32,
    unused: [u32; 3],
}

fn dynamic_slot(binding: u32, buffer: &wgpu::Buffer, size: usize) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: NonZeroU64::new(size as u64),
        }),
    }
}

fn step_offset(cascade: u32) -> u32 {
    (u64::from(cascade) * STEP_STRIDE) as u32
}

struct GiWork {
    light_history: wgpu::Buffer,
    distance_history: wgpu::Buffer,
    keys: wgpu::Buffer,
    rays: wgpu::Buffer,
    update_list: wgpu::Buffer,
    dispatch_args: wgpu::Buffer,
    voxels: wgpu::Buffer,
    slots: wgpu::Buffer,
    slot_counts: wgpu::Buffer,
    scratch: wgpu::Buffer,
    flood_a: wgpu::Buffer,
    flood_b: wgpu::Buffer,
    sdf: wgpu::TextureView,
    sdf_sampler: wgpu::Sampler,
    steps: wgpu::Buffer,
    target: wgpu::Buffer,
    target_view: wgpu::TextureView,
    axis_cameras: Vec<wgpu::Buffer>,
}

impl GiWork {
    fn new(device: &wgpu::Device, config: &GiConfig) -> Self {
        let res = config.res;
        let voxels_per_cascade = u64::from(res).pow(3);
        let all_voxels = voxels_per_cascade * u64::from(config.cascades);
        let probes = u64::from(config.total_probes());
        let sdf = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gi_sdf"),
                size: wgpu::Extent3d {
                    width: res,
                    height: res,
                    depth_or_array_layers: res * config.cascades,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: SDF_FORMAT,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let target_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("gi_voxelize_target"),
                size: wgpu::Extent3d {
                    width: res * VOXELIZE_SCALE,
                    height: res * VOXELIZE_SCALE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: VOXELIZE_TARGET_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let camera_size = size_of::<CameraUniforms>() as u64;
        let cascades = u64::from(config.cascades);
        let voxel_storage = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | if cfg!(test) {
                        wgpu::BufferUsages::COPY_SRC
                    } else {
                        wgpu::BufferUsages::empty()
                    },
                mapped_at_creation: false,
            })
        };
        Self {
            light_history: buffers::storage(device, "gi_light_history", probes * TILE_TEXELS * 16),
            distance_history: buffers::storage(
                device,
                "gi_distance_history",
                probes * VIS_TILE_TEXELS * 4,
            ),
            keys: buffers::storage(device, "gi_probe_keys", probes * 16),
            rays: buffers::storage(
                device,
                "gi_rays",
                u64::from(MAX_UPDATES) * u64::from(MAX_RAYS) * 8,
            ),
            update_list: buffers::storage(device, "gi_update_list", u64::from(MAX_UPDATES) * 4),
            dispatch_args: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_dispatch_args"),
                size: 32,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::INDIRECT
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            voxels: buffers::storage(device, "gi_voxels", all_voxels * 4),
            slots: voxel_storage(
                "gi_slots",
                cascades * u64::from(config.slots) * SLOT_WORDS * 4,
            ),
            slot_counts: buffers::storage(device, "gi_slot_counts", MAX_CASCADES as u64 * 4),
            scratch: voxel_storage("gi_scratch", voxels_per_cascade * SCRATCH_WORDS * 4),
            flood_a: buffers::storage(device, "gi_flood_a", voxels_per_cascade * 4),
            flood_b: buffers::storage(device, "gi_flood_b", voxels_per_cascade * 4),
            sdf,
            sdf_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("gi_sdf_sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            steps: buffers::uniform(device, "gi_build_steps", STEP_STRIDE * cascades),
            target: buffers::uniform(device, "gi_voxel_target", STEP_STRIDE * cascades),
            target_view,
            axis_cameras: (0..config.cascades * 3)
                .map(|_| buffers::uniform(device, "gi_axis_camera", camera_size))
                .collect(),
        }
    }
}

struct StillVoxels {
    sums: wgpu::Buffer,
    group: wgpu::BindGroup,
    from: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct GiLayouts<'a> {
    pub(crate) camera: &'a wgpu::BindGroupLayout,
    pub(crate) model: &'a wgpu::BindGroupLayout,
    #[cfg(feature = "render-terrain")]
    pub(crate) terrain_look: &'a wgpu::BindGroupLayout,
}

#[derive(Clone)]
struct GiPipelines {
    voxel_bgl: wgpu::BindGroupLayout,
    voxelize_dynamic: wgpu::RenderPipeline,
    voxelize_static: wgpu::RenderPipeline,
    #[cfg(feature = "render-terrain")]
    voxelize_terrain: wgpu::RenderPipeline,
    build_bgl: wgpu::BindGroupLayout,
    resolve: wgpu::ComputePipeline,
    distance: [wgpu::ComputePipeline; 3],
    rain_columns: wgpu::ComputePipeline,
    light_bgl: wgpu::BindGroupLayout,
    light: wgpu::ComputePipeline,
    uniform_bgl: wgpu::BindGroupLayout,
    select_bgl: wgpu::BindGroupLayout,
    select: wgpu::ComputePipeline,
    trace_bgl: wgpu::BindGroupLayout,
    trace: wgpu::ComputePipeline,
    blend_bgl: wgpu::BindGroupLayout,
    blend: wgpu::ComputePipeline,
}

impl GiPipelines {
    fn new(device: &wgpu::Device, layouts: GiLayouts<'_>) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let [
            voxel_module,
            build_module,
            light_module,
            select_module,
            trace_module,
            blend_module,
        ] = pipeline_cache::shader_modules(
            device,
            [
                ("gi_voxelize", GI_VOXELIZE_SHADER_SOURCE.get().into()),
                (
                    "gi_build",
                    [wgsl!("gi_common"), wgsl!("gi_build")].concat().into(),
                ),
                ("gi_light", GI_LIGHT_SHADER_SOURCE.get().into()),
                (
                    "gi_select",
                    [
                        wgsl!("gi_common"),
                        wgsl!("gi_trace"),
                        wgsl!("gi_probe_select"),
                    ]
                    .concat()
                    .into(),
                ),
                ("gi_trace", GI_TRACE_SHADER_SOURCE.get().into()),
                (
                    "gi_blend",
                    [wgsl!("gi_common"), wgsl!("gi_probe_blend")]
                        .concat()
                        .into(),
                ),
            ],
        );
        let bgl = |label: &str, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let pipeline_layout = |label: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let compute_pipeline = |label: &str,
                                layout: &wgpu::PipelineLayout,
                                module: &wgpu::ShaderModule,
                                entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };

        let voxel_bgl = bgl(
            "gi_voxel_bgl",
            &[
                layout::uniform(0, fragment).dynamic_offset(),
                layout::storage_mut(1, fragment),
            ],
        );
        let voxel_layout = pipeline_layout(
            "gi_voxelize_layout",
            &[
                Some(layouts.camera),
                Some(layouts.model),
                #[cfg(feature = "render-terrain")]
                Some(layouts.terrain_look),
                #[cfg(not(feature = "render-terrain"))]
                None,
                Some(&voxel_bgl),
            ],
        );
        let target = [Some(wgpu::ColorTargetState {
            format: VOXELIZE_TARGET_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
        })];
        let dynamic_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<crate::mesh::Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &STATIC_VERTEX_ATTRIBUTES,
        })];
        let static_buffers = static_vertex_buffers();
        #[cfg(feature = "render-terrain")]
        let terrain_buffers = crate::render::terrain::surface::vertex_layouts();
        let voxelize = |label: &str,
                        vertex: &str,
                        fragment: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&voxel_layout),
                vertex: wgpu::VertexState {
                    module: &voxel_module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &voxel_module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &target,
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let voxelize_dynamic = voxelize(
            "gi_voxelize_dynamic",
            "vs_main",
            "fs_gi_voxelize",
            &dynamic_buffers,
        );
        let voxelize_static = voxelize(
            "gi_voxelize_static",
            "vs_static",
            "fs_gi_voxelize",
            &static_buffers,
        );
        #[cfg(feature = "render-terrain")]
        let voxelize_terrain = voxelize(
            "gi_voxelize_terrain",
            "vs_terrain",
            "fs_gi_voxelize_terrain",
            &terrain_buffers,
        );

        let build_bgl = bgl(
            "gi_build_bgl",
            &[
                layout::uniform(66, compute),
                layout::uniform(0, compute).dynamic_offset(),
                layout::storage(1, compute),
                layout::storage_mut(2, compute),
                layout::storage_mut(3, compute),
                layout::storage_mut(4, compute),
                layout::storage_texture(5, compute, SDF_FORMAT).d3(),
                layout::storage_mut(6, compute),
                layout::storage_mut(7, compute),
                layout::storage_mut(8, compute),
            ],
        );
        let build_layout = pipeline_layout("gi_build_layout", &[Some(&build_bgl)]);
        let resolve = compute_pipeline("gi_resolve", &build_layout, &build_module, "resolve");
        let distance = ["distance_x", "distance_y", "distance_z"]
            .map(|entry| compute_pipeline("gi_distance", &build_layout, &build_module, entry));
        let rain_columns = compute_pipeline(
            "gi_rain_columns",
            &build_layout,
            &build_module,
            "rain_columns",
        );

        let field = [
            layout::texture(0, compute).d3(),
            layout::sampler(1, compute),
        ];
        let light_bgl = bgl(
            "gi_light_bgl",
            &[
                field[0],
                field[1],
                layout::storage(2, compute),
                layout::storage_mut(3, compute),
                layout::uniform(5, compute).dynamic_offset(),
                layout::storage(6, compute),
            ],
        );
        let light = compute_pipeline(
            "gi_light",
            &pipeline_layout("gi_light_layout", &[Some(layouts.camera), Some(&light_bgl)]),
            &light_module,
            "light",
        );

        let uniform_bgl = bgl("gi_uniform_bgl", &[layout::uniform(66, compute)]);
        let select_bgl = bgl(
            "gi_select_bgl",
            &[
                field[0],
                field[1],
                layout::storage_mut(5, compute),
                layout::storage_mut(6, compute),
                layout::storage_mut(7, compute),
                layout::storage_mut(8, compute),
            ],
        );
        let select = compute_pipeline(
            "gi_select",
            &pipeline_layout("gi_select_layout", &[Some(&uniform_bgl), Some(&select_bgl)]),
            &select_module,
            "select_probes",
        );

        let trace_bgl = bgl(
            "gi_trace_bgl",
            &[
                field[0],
                field[1],
                layout::storage(2, compute),
                layout::storage(3, compute),
                layout::storage_mut(4, compute),
                layout::storage(7, compute),
            ],
        );
        let trace = compute_pipeline(
            "gi_trace",
            &pipeline_layout("gi_trace_layout", &[Some(layouts.camera), Some(&trace_bgl)]),
            &trace_module,
            "trace",
        );

        let blend_bgl = bgl(
            "gi_blend_bgl",
            &[
                layout::uniform(66, compute),
                layout::storage(0, compute),
                layout::storage_mut(1, compute),
                layout::storage_mut(2, compute),
                layout::storage_texture(3, compute, ATLAS_FORMAT),
                layout::storage_texture(4, compute, ATLAS_FORMAT),
                layout::storage_mut(5, compute),
                layout::storage_mut(6, compute),
                layout::storage(7, compute),
            ],
        );
        let blend = compute_pipeline(
            "gi_blend",
            &pipeline_layout("gi_blend_layout", &[Some(&blend_bgl)]),
            &blend_module,
            "blend",
        );
        Self {
            voxel_bgl,
            voxelize_dynamic,
            voxelize_static,
            #[cfg(feature = "render-terrain")]
            voxelize_terrain,
            build_bgl,
            resolve,
            distance,
            rain_columns,
            light_bgl,
            light,
            uniform_bgl,
            select_bgl,
            select,
            trace_bgl,
            trace,
            blend_bgl,
            blend,
        }
    }
}

struct GiKit {
    pipelines: GiPipelines,
    voxel_bg: wgpu::BindGroup,
    still: RefCell<[Option<StillVoxels>; MAX_CASCADES]>,
    build_bg: wgpu::BindGroup,
    light_bg: wgpu::BindGroup,
    select_uniform_bg: wgpu::BindGroup,
    select_bg: wgpu::BindGroup,
    trace_bg: wgpu::BindGroup,
    blend_bg: wgpu::BindGroup,
}

impl GiKit {
    fn new(
        device: &wgpu::Device,
        pipelines: GiPipelines,
        work: &GiWork,
        bindings: &GiBindings,
    ) -> Self {
        let bind_group =
            |label: &str, layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry<'_>]| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout,
                    entries,
                })
            };
        let voxel_bg = bind_group(
            "gi_voxel_bg",
            &pipelines.voxel_bgl,
            &[
                dynamic_slot(0, &work.target, size_of::<GiVoxelTarget>()),
                bind::buffer(1, &work.scratch),
            ],
        );
        let build_bg = bind_group(
            "gi_build_bg",
            &pipelines.build_bgl,
            &[
                bind::buffer(66, &bindings.uniform),
                dynamic_slot(0, &work.steps, size_of::<GiBuildStep>()),
                bind::buffer(1, &work.scratch),
                bind::buffer(2, &work.voxels),
                bind::buffer(3, &work.flood_a),
                bind::buffer(4, &work.flood_b),
                bind::view(5, &work.sdf),
                bind::buffer(6, &work.slots),
                bind::buffer(7, &work.slot_counts),
                bind::buffer(8, &bindings.states),
            ],
        );
        let light_bg = bind_group(
            "gi_light_bg",
            &pipelines.light_bgl,
            &[
                bind::view(0, &work.sdf),
                bind::sampler(1, &work.sdf_sampler),
                bind::buffer(2, &work.voxels),
                bind::buffer(3, &work.slots),
                dynamic_slot(5, &work.steps, size_of::<GiBuildStep>()),
                bind::buffer(6, &work.slot_counts),
            ],
        );
        let select_uniform_bg = bind_group(
            "gi_uniform_bg",
            &pipelines.uniform_bgl,
            &[bind::buffer(66, &bindings.uniform)],
        );
        let select_bg = bind_group(
            "gi_select_bg",
            &pipelines.select_bgl,
            &[
                bind::view(0, &work.sdf),
                bind::sampler(1, &work.sdf_sampler),
                bind::buffer(5, &bindings.states),
                bind::buffer(6, &work.keys),
                bind::buffer(7, &work.update_list),
                bind::buffer(8, &work.dispatch_args),
            ],
        );
        let trace_bg = bind_group(
            "gi_trace_bg",
            &pipelines.trace_bgl,
            &[
                bind::view(0, &work.sdf),
                bind::sampler(1, &work.sdf_sampler),
                bind::buffer(2, &work.voxels),
                bind::buffer(3, &work.slots),
                bind::buffer(4, &work.rays),
                bind::buffer(7, &work.update_list),
            ],
        );
        let blend_bg = bind_group(
            "gi_blend_bg",
            &pipelines.blend_bgl,
            &[
                bind::buffer(66, &bindings.uniform),
                bind::buffer(0, &work.rays),
                bind::buffer(1, &work.light_history),
                bind::buffer(2, &work.distance_history),
                bind::view(3, &bindings.irradiance),
                bind::view(4, &bindings.visibility),
                bind::buffer(5, &bindings.states),
                bind::buffer(6, &work.keys),
                bind::buffer(7, &work.update_list),
            ],
        );
        Self {
            pipelines,
            voxel_bg,
            still: Default::default(),
            build_bg,
            light_bg,
            select_uniform_bg,
            select_bg,
            trace_bg,
            blend_bg,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct GiFrameState {
    frame: u32,
    running: u32,
    origins: [Vec3; MAX_CASCADES],
    probe_bases: [IVec3; MAX_CASCADES],
    focuses: [Vec3; MAX_CASCADES],
    inputs: [GiFingerprint; MAX_CASCADES],
    voxels_kept: [u8; MAX_CASCADES],
    settled: [u8; MAX_CASCADES],
    skipped: [u8; MAX_CASCADES],
    rebuild_elapsed: f32,
    turn: u32,
    avg_frame_seconds: f32,
}

const GI_SETTLE_REBUILDS: u8 = 8;
const GI_REFRESH_TURNS: u8 = 8;
const GI_VOXELS_KEPT: u8 = 15;
const GI_REBUILD_INTERVAL: f32 = 1.0 / 30.0;

struct GiInputs<'a> {
    config: &'a GiConfig,
    cascade: u32,
    origin: Vec3,
    meshes: &'a [&'a GpuMesh],
    static_world: Option<&'a WorldRenderBundle>,
    terrain: Option<u64>,
    camera: &'a CameraUniforms,
    lights: u64,
    place: PlaceGi,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct GiFingerprint {
    still: u64,
    moving: u64,
    light: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum GiRebuild {
    Light,
    Moving { still: u64, remake: bool },
    Voxels,
}

impl GiInputs<'_> {
    fn fingerprint(&self) -> GiFingerprint {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();
        let voxel = self.config.voxel_size(self.cascade);
        (self.config.res, self.config.cascades, self.cascade).hash(&mut hasher);
        self.origin.to_array().map(f32::to_bits).hash(&mut hasher);
        voxel.to_bits().hash(&mut hasher);
        let mut moving = rustc_hash::FxHasher::default();
        let low = self.origin;
        let high = self.origin + Vec3::splat(voxel * self.config.res as f32);
        for mesh in self.meshes {
            let bounds = mesh.bounds();
            let closest = bounds.center.clamp(low, high);
            if mesh.outside_gi()
                || closest.distance_squared(bounds.center) > bounds.radius * bounds.radius
            {
                continue;
            }
            let mut hasher = if mesh.static_shadow {
                &mut hasher
            } else {
                &mut moving
            };
            mesh.id.hash(&mut hasher);
            match mesh.written.borrow().as_ref() {
                Some(model) => {
                    let step = (voxel * 0.25).max(1.0e-3);
                    let [x, y, z, _] = model.model[3];
                    [x, y, z]
                        .map(|value| (value / step).round() as i64)
                        .hash(&mut hasher);
                    let axes = [0, 1, 2].map(|axis| {
                        let [x, y, z, _] = model.model[axis];
                        Vec3::new(x, y, z)
                    });
                    let scale = axes.iter().map(|axis| axis.length()).fold(1.0e-6, f32::max);
                    let reach =
                        (bounds.center.distance(Vec3::new(x, y, z)) + bounds.radius) / scale;
                    for axis in axes {
                        (axis * (reach / step))
                            .round()
                            .to_array()
                            .map(|value| value as i64)
                            .hash(&mut hasher);
                    }
                    let mut rest = *model;
                    rest.model = [[0.0; 4]; 4];
                    rest.previous_model = [[0.0; 4]; 4];
                    bytemuck::bytes_of(&rest).hash(&mut hasher);
                }
                None => 0u8.hash(&mut hasher),
            }
            (std::rc::Rc::as_ptr(&mesh.geometry) as usize).hash(&mut hasher);
            mesh.bind_group().hash(&mut hasher);
        }
        self.static_world
            .map(|world| (world.id(), world.generation()))
            .hash(&mut hasher);
        self.terrain.hash(&mut hasher);
        let still = hasher.finish();
        let mut hasher = rustc_hash::FxHasher::default();
        let camera = self.camera;
        for vector in [
            camera.sun_dir,
            camera.key_color,
            camera.ambient,
            camera.indoor_ambient,
            camera.lighting_params,
        ] {
            vector.map(f32::to_bits).hash(&mut hasher);
        }
        camera.local_meta[0].to_bits().hash(&mut hasher);
        self.lights.hash(&mut hasher);
        (self.place.enabled, self.place.intensity.to_bits()).hash(&mut hasher);
        GiFingerprint {
            still,
            moving: moving.finish(),
            light: hasher.finish(),
        }
    }
}

pub(crate) struct DynamicGi {
    pub(crate) bindings: GiBindings,
    config: Option<GiConfig>,
    work: Option<GiWork>,
    pipelines: Option<GiPipelines>,
    kit: Option<GiKit>,
    axis_bgs: RefCell<Option<Vec<wgpu::BindGroup>>>,
    state: Cell<GiFrameState>,
    pub(crate) place: Cell<PlaceGi>,
    generation: Cell<u32>,
    voxelize_multi: RefCell<[MultiDrawMeshes; MAX_CASCADES]>,
    dump: RefCell<Option<GiDump>>,
}

fn dump_request() -> Option<[[f32; 4]; 3]> {
    static REQUEST: std::sync::OnceLock<Option<[[f32; 4]; 3]>> = std::sync::OnceLock::new();
    *REQUEST.get_or_init(|| {
        let text = asterune_env::GI_PROBE_DUMP.string()?;
        let parts: Vec<Vec<f32>> = text
            .split(';')
            .map(|part| {
                part.split(',')
                    .filter_map(|v| v.trim().parse().ok())
                    .collect()
            })
            .collect();
        let vector = |index: usize| -> Option<[f32; 3]> {
            let values = parts.get(index)?;
            (values.len() == 3).then(|| [values[0], values[1], values[2]])
        };
        let (point, normal, eye) = (vector(0)?, vector(1)?, vector(2)?);
        let cascade = parts
            .get(3)
            .and_then(|v| v.first().copied())
            .unwrap_or(-1.0);
        Some([
            [point[0], point[1], point[2], cascade],
            [normal[0], normal[1], normal[2], 0.0],
            [eye[0], eye[1], eye[2], 0.0],
        ])
    })
}

const DUMP_VEC4S: u64 = 1 + 8 * 6;

struct GiDump {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    input: wgpu::Buffer,
    output: wgpu::Buffer,
    readback: wgpu::Buffer,
    pending: Cell<bool>,
    frames: Cell<u32>,
}

impl DynamicGi {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            bindings: GiBindings::new(device, 0, 0),
            config: None,
            work: None,
            pipelines: None,
            kit: None,
            axis_bgs: RefCell::new(None),
            state: Cell::new(GiFrameState::default()),
            place: Cell::new(PlaceGi::default()),
            generation: Cell::new(0),
            voxelize_multi: RefCell::new(std::array::from_fn(|_| MultiDrawMeshes::new(true))),
            dump: RefCell::new(None),
        }
    }

    pub(crate) fn prebuild(
        &mut self,
        device: &wgpu::Device,
        profile: &crate::settings::QualityProfile,
        layouts: GiLayouts<'_>,
    ) {
        if dynamic_gi_wanted(profile.dynamic_gi, true, None) && profile.gi_rays > 0 {
            self.pipelines = Some(GiPipelines::new(device, layouts));
        }
    }

    pub(crate) fn generation(&self) -> u32 {
        self.generation.get()
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn reflection_bind_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        if let Some(work) = &self.work {
            return device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gi_reflection_bg"),
                layout,
                entries: &[
                    bind::view(0, &work.sdf),
                    bind::sampler(1, &work.sdf_sampler),
                    bind::buffer(2, &work.voxels),
                    bind::buffer(3, &work.slots),
                ],
            });
        }
        stand_in_reflection_group(device, layout)
    }

    pub(crate) fn forget_cameras(&self) {
        *self.axis_bgs.borrow_mut() = None;
    }

    pub(crate) fn forget_meshes(&self) {
        self.voxelize_multi
            .borrow_mut()
            .iter_mut()
            .for_each(MultiDrawMeshes::clear);
    }
}

check_on_demand!(|gfx| {
    let mut encoder = gfx.device.create_command_encoder(&Default::default());
    gfx.dump_gi_probes(&mut encoder, [[0.0; 4]; 3]);
});

impl Gfx {
    fn ensure_dynamic_gi(&mut self, config: GiConfig) {
        if self.dynamic_gi.config != Some(config) {
            self.dynamic_gi.bindings = GiBindings::new(
                &self.device,
                config.total_probes(),
                config.res * config.res * config.cascades,
            );
            self.dynamic_gi.config = Some(config);
            self.camera_resources.gi = self.dynamic_gi.bindings.clone();
            self.dynamic_gi.work = Some(GiWork::new(&self.device, &config));
            self.dynamic_gi
                .generation
                .set(self.dynamic_gi.generation.get().wrapping_add(1));
            self.dynamic_gi.kit = None;
            let mut state = self.dynamic_gi.state.get();
            state.running = 0;
            self.dynamic_gi.state.set(state);
            self.rebuild_world_bind_groups();
        }
        if self.dynamic_gi.kit.is_none() {
            let layouts = GiLayouts {
                camera: &self.camera_bgl,
                model: &self.model_bgl,
                #[cfg(feature = "render-terrain")]
                terrain_look: &self.terrain.look_layout,
            };
            let gi = &mut self.dynamic_gi;
            let pipelines = gi
                .pipelines
                .get_or_insert_with(|| GiPipelines::new(&self.device, layouts))
                .clone();
            let work = gi.work.as_ref().expect("made with the config");
            gi.kit = Some(GiKit::new(&self.device, pipelines, work, &gi.bindings));
        }
        if self.dynamic_gi.axis_bgs.borrow().is_none() {
            self.bind_gi_cameras();
        }
    }

    fn bind_gi_cameras(&self) {
        let Some(work) = self.dynamic_gi.work.as_ref() else {
            return;
        };
        let groups = work
            .axis_cameras
            .iter()
            .map(|camera| {
                let [group, _] = create_camera_bind_groups(
                    &self.device,
                    &self.camera_bgl,
                    camera,
                    &self.temporal_view_buf,
                    &self.legacy_light_grid_buf,
                    &self.local_light_buf,
                    &self.light_tree_buf,
                    &self.camera_resources,
                );
                group
            })
            .collect();
        *self.dynamic_gi.axis_bgs.borrow_mut() = Some(groups);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dynamic_gi_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        preset: bool,
        rays: u32,
        resolution: u32,
        camera: Vec3,
        meshes: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) {
        let frame_camera = self.frame_camera.get();
        let realistic = frame_camera.lighting_params[0] > 0.5;
        let place = self.dynamic_gi.place.get();
        let wanted = dynamic_gi_wanted(preset, realistic, place.enabled) && rays > 0;
        if !wanted {
            let mut state = self.dynamic_gi.state.get();
            state.running = 0;
            self.dynamic_gi.state.set(state);
            self.queue.write_buffer(
                &self.dynamic_gi.bindings.uniform,
                0,
                bytemuck::bytes_of(&GiUniforms::default()),
            );
            return;
        }
        let config = GiConfig::for_resolution(resolution);
        self.ensure_dynamic_gi(config);
        let mut state = self.dynamic_gi.state.get();
        let first = state.running == 0;
        let inputs = |cascade: u32| {
            GiInputs {
                config: &config,
                cascade,
                origin: config.placement(cascade, camera).0,
                meshes,
                static_world,
                terrain: terrain.map(TerrainScene::revision),
                camera: &frame_camera,
                lights: self.light_tree.borrow().revision(),
                place,
            }
            .fingerprint()
        };
        let rebuilt: Vec<(u32, GiRebuild)> = if first {
            for cascade in 0..config.cascades as usize {
                state.inputs[cascade] = inputs(cascade as u32);
                state.voxels_kept[cascade] = 0;
                state.settled[cascade] = 0;
                state.skipped[cascade] = 0;
            }
            state.rebuild_elapsed = 0.0;
            (0..config.cascades)
                .map(|cascade| (cascade, GiRebuild::Voxels))
                .collect()
        } else {
            // A cascade whose inputs have held for a few rebuilds is left as
            // it is (a still scene's voxels and their light do not change),
            // but for one turn in `GI_REFRESH_TURNS`. One the camera has not
            // shifted is rebuilt only for what moved or lit up in it, 30
            // times a second: a probe takes over a second to follow (it
            // blends in 4% every few frames).
            let cascade = config.schedule(state.turn);
            let at = cascade as usize;
            let (origin, base) = config.placement(cascade, camera);
            let moved = origin != state.origins[at] || base != state.probe_bases[at];
            let dt = self.frame_seconds.get();
            let paced_skip = if !moved && dt > 0.0 && dt.is_finite() {
                let elapsed = (state.rebuild_elapsed + dt).min(0.1);
                if elapsed < GI_REBUILD_INTERVAL * 0.99
                    || crate::render::gfx::paced::wait(
                        GI_REBUILD_INTERVAL,
                        elapsed - GI_REBUILD_INTERVAL * 0.99,
                    )
                {
                    state.rebuild_elapsed = elapsed;
                    true
                } else {
                    state.rebuild_elapsed = (elapsed - GI_REBUILD_INTERVAL).max(0.0);
                    false
                }
            } else {
                false
            };
            if paced_skip {
                Vec::new()
            } else {
                state.turn = state.turn.wrapping_add(1);
                let now = inputs(cascade);
                let before = state.inputs[at];
                if now == state.inputs[at] {
                    state.settled[at] = state.settled[at].saturating_add(1);
                } else {
                    state.inputs[at] = now;
                    state.settled[at] = 0;
                }
                if state.settled[at] >= GI_SETTLE_REBUILDS
                    && state.skipped[at] + 1 < GI_REFRESH_TURNS
                {
                    state.skipped[at] += 1;
                    Vec::new()
                } else {
                    state.skipped[at] = 0;
                    let held = now.still == before.still;
                    let keep = held && state.voxels_kept[at] < GI_VOXELS_KEPT;
                    state.voxels_kept[at] = if keep { state.voxels_kept[at] + 1 } else { 0 };
                    let rebuild = if keep && now.moving == before.moving {
                        GiRebuild::Light
                    } else if held && now.moving != 0 {
                        GiRebuild::Moving {
                            still: now.still,
                            remake: !keep,
                        }
                    } else {
                        GiRebuild::Voxels
                    };
                    vec![(cascade, rebuild)]
                }
            }
        };
        for &(cascade, _) in &rebuilt {
            let (origin, base) = config.placement(cascade, camera);
            state.origins[cascade as usize] = origin;
            state.probe_bases[cascade as usize] = base;
            state.focuses[cascade as usize] = camera;
        }
        let rays = rays.clamp(64, MAX_RAYS) / 64 * 64;
        let dt = self.frame_seconds.get();
        let rate_scale = if dt > 0.0 && dt.is_finite() {
            let avg = if state.avg_frame_seconds > 0.0 {
                state.avg_frame_seconds + (dt - state.avg_frame_seconds) * 0.05
            } else {
                dt
            };
            state.avg_frame_seconds = avg;
            ((1.0 / (60.0 * avg.max(1e-4))).round() as u32).clamp(1, 8)
        } else {
            1
        };
        let mut periods = [[0u32; 4]; 2];
        for (index, period) in config.periods.iter().enumerate() {
            periods[index / 4][index % 4] = period.saturating_mul(rate_scale);
        }
        let mut uniforms = GiUniforms {
            shape: [config.res, config.cascades, config.stride, rays],
            probes: [
                config.probes[0],
                config.probes[1],
                config.probes[2],
                config.probes_per_cascade(),
            ],
            frame: [state.frame, config.slots, 0, 1 | if first { 2 } else { 0 }],
            params: [0.96, frame_camera.lighting_params[2], 3.0, 1.0],
            periods,
            tune: [place.intensity.max(0.0), 0.0, 0.0, 0.0],
            ..Default::default()
        };
        for cascade in 0..config.cascades {
            let origin = state.origins[cascade as usize];
            let base = state.probe_bases[cascade as usize];
            uniforms.cascades[cascade as usize] = GiCascadeGpu {
                origin: origin.extend(config.voxel_size(cascade)).to_array(),
                probe_base: [base.x, base.y, base.z, 0],
                focus: state.focuses[cascade as usize].extend(0.0).to_array(),
            };
        }
        self.queue.write_buffer(
            &self.dynamic_gi.bindings.uniform,
            0,
            bytemuck::bytes_of(&uniforms),
        );

        for &(cascade, rebuild) in &rebuilt {
            if rebuild != GiRebuild::Light {
                self.voxelize_gi_cascade(
                    encoder,
                    &config,
                    cascade,
                    rebuild,
                    state.origins[cascade as usize],
                    meshes,
                    static_world,
                    terrain,
                    &frame_camera,
                );
                self.build_gi_cascade(encoder, &config, cascade);
            }
            self.light_gi_cascade(encoder, &config, cascade);
        }
        self.update_gi_probes(encoder, &config, rays);
        if let Some(request) = dump_request() {
            self.dump_gi_probes(encoder, request);
        }

        state.frame = state.frame.wrapping_add(1);
        state.running = state.running.saturating_add(1);
        self.dynamic_gi.state.set(state);
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "render-terrain"), allow(unused_variables))]
    fn voxelize_gi_cascade(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        config: &GiConfig,
        cascade: u32,
        rebuild: GiRebuild,
        origin: Vec3,
        meshes: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
        frame_camera: &CameraUniforms,
    ) {
        let gi = &self.dynamic_gi;
        let (Some(work), Some(kit)) = (gi.work.as_ref(), gi.kit.as_ref()) else {
            return;
        };
        let voxel = config.voxel_size(cascade);
        let half = voxel * config.res as f32 * 0.5;
        let centre = origin + Vec3::splat(half);
        let target_offset = u64::from(cascade) * STEP_STRIDE;
        self.queue.write_buffer(
            &work.target,
            target_offset,
            bytemuck::bytes_of(&GiVoxelTarget {
                origin: origin.extend(voxel).to_array(),
                size: [config.res; 4],
            }),
        );
        let projection = glam::camera::rh::proj::directx::orthographic(
            -half,
            half,
            -half,
            half,
            0.0,
            half * 2.0 + 2.0,
        );
        let views = [
            glam::camera::rh::view::look_at_mat4(centre + Vec3::X * (half + 1.0), centre, Vec3::Y),
            glam::camera::rh::view::look_at_mat4(centre + Vec3::Y * (half + 1.0), centre, Vec3::Z),
            glam::camera::rh::view::look_at_mat4(centre + Vec3::Z * (half + 1.0), centre, Vec3::Y),
        ];
        let view_projections = views.map(|view| projection * view);
        for (axis, view_proj) in view_projections.iter().enumerate() {
            let mut uniforms = *frame_camera;
            uniforms.view_proj = view_proj.to_cols_array_2d();
            uniforms.camera_pos = centre.extend(1.0).to_array();
            self.queue.write_buffer(
                &work.axis_cameras[cascade as usize * 3 + axis],
                0,
                bytemuck::bytes_of(&uniforms),
            );
        }
        let axis_bgs = gi.axis_bgs.borrow();
        let Some(axis_bgs) = axis_bgs.as_ref() else {
            return;
        };
        let low = origin;
        let high = origin + Vec3::splat(half * 2.0);
        let near_box = |mesh: &GpuMesh| {
            let bounds = mesh.bounds();
            let closest = bounds.center.clamp(low, high);
            closest.distance_squared(bounds.center) <= bounds.radius * bounds.radius
        };
        let (still, moving): (Vec<&GpuMesh>, Vec<&GpuMesh>) = meshes
            .iter()
            .copied()
            .filter(|mesh| !mesh.outside_gi() && near_box(mesh))
            .partition(|mesh| mesh.static_shadow);
        let target_offset = [target_offset as u32];
        let draw = |encoder: &mut wgpu::CommandEncoder,
                    group: &wgpu::BindGroup,
                    still: Option<&[&GpuMesh]>,
                    moving: &[&GpuMesh]| {
            let with_still = still.is_some();
            let mut multi = gi.voxelize_multi.borrow_mut();
            let batch = &mut multi[cascade as usize];
            let mut single = still.map(<[_]>::to_vec).unwrap_or_default();
            if with_still {
                batch.prepare(self, &mut single, None);
            }
            single.extend_from_slice(moving);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gi_voxelize"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &work.target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("gi_voxelize"),
                ..Default::default()
            });
            #[cfg(feature = "render-terrain")]
            pass.set_bind_group(2, &self.terrain.bind_group, &[]);
            pass.set_bind_group(3, group, &target_offset);
            for (axis, view_proj) in view_projections.iter().enumerate() {
                let camera = &axis_bgs[cascade as usize * 3 + axis];
                if with_still && batch.active() {
                    batch.draw_with(self, &mut pass, &kit.pipelines.voxelize_static, camera);
                }
                if !single.is_empty() {
                    pass.set_pipeline(&kit.pipelines.voxelize_dynamic);
                    pass.set_bind_group(0, camera, &[]);
                    for mesh in &single {
                        pass.set_bind_group(1, mesh.bind_group(), &[]);
                        pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                        pass.set_index_buffer(
                            mesh.geometry.ibuf.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
                    }
                }
                if !with_still {
                    continue;
                }
                if let Some(world) = static_world {
                    pass.set_pipeline(&kit.pipelines.voxelize_static);
                    pass.set_bind_group(0, camera, &[]);
                    pass.set_bind_group(1, &self.static_model_bg, &[]);
                    world.encode_cells_in(&mut pass, &Frustum::from_view_projection(*view_proj));
                }
                #[cfg(feature = "render-terrain")]
                if let Some(scene) = terrain {
                    self.draw_terrain_with(
                        &mut pass,
                        scene,
                        &kit.pipelines.voxelize_terrain,
                        camera,
                        *view_proj,
                        centre,
                        half * 4.0,
                    );
                    pass.set_bind_group(3, group, &target_offset);
                }
            }
        };
        let GiRebuild::Moving {
            still: from,
            remake,
        } = rebuild
        else {
            encoder.clear_buffer(&work.scratch, 0, None);
            draw(encoder, &kit.voxel_bg, Some(&still), &moving);
            return;
        };
        let mut kept = kit.still.borrow_mut();
        let made = kept[cascade as usize].is_some();
        let kept = kept[cascade as usize].get_or_insert_with(|| {
            let sums = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_still_sums"),
                size: work.scratch.size(),
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gi_still_bg"),
                layout: &kit.pipelines.voxel_bgl,
                entries: &[
                    dynamic_slot(0, &work.target, size_of::<GiVoxelTarget>()),
                    bind::buffer(1, &sums),
                ],
            });
            StillVoxels { sums, group, from }
        });
        if !made || remake || kept.from != from {
            kept.from = from;
            encoder.clear_buffer(&kept.sums, 0, None);
            draw(encoder, &kept.group, Some(&still), &[]);
        }
        encoder.copy_buffer_to_buffer(&kept.sums, 0, &work.scratch, 0, work.scratch.size());
        draw(encoder, &kit.voxel_bg, None, &moving);
    }

    fn build_gi_cascade(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        config: &GiConfig,
        cascade: u32,
    ) {
        let gi = &self.dynamic_gi;
        let (Some(work), Some(kit)) = (gi.work.as_ref(), gi.kit.as_ref()) else {
            return;
        };
        self.queue.write_buffer(
            &work.steps,
            u64::from(step_offset(cascade)),
            bytemuck::bytes_of(&GiBuildStep {
                cascade,
                ..Default::default()
            }),
        );
        encoder.clear_buffer(&work.slot_counts, u64::from(cascade) * 4, Some(4));
        let groups = config.res.div_ceil(4);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi_build"),
            timestamp_writes: crate::render::gpu_scopes::compute("gi_build"),
        });
        let offset = [step_offset(cascade)];
        pass.set_pipeline(&kit.pipelines.resolve);
        pass.set_bind_group(0, &kit.build_bg, &offset);
        pass.dispatch_workgroups(groups, groups, groups);
        for pipeline in &kit.pipelines.distance {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &kit.build_bg, &offset);
            pass.dispatch_workgroups(config.res, config.res, 1);
        }
        pass.set_pipeline(&kit.pipelines.rain_columns);
        pass.set_bind_group(0, &kit.build_bg, &offset);
        pass.dispatch_workgroups(config.res.div_ceil(8), config.res.div_ceil(8), 1);
    }

    fn light_gi_cascade(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        config: &GiConfig,
        cascade: u32,
    ) {
        let gi = &self.dynamic_gi;
        let Some(kit) = gi.kit.as_ref() else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi_light"),
            timestamp_writes: crate::render::gpu_scopes::compute("gi_light"),
        });
        pass.set_pipeline(&kit.pipelines.light);
        pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
        pass.set_bind_group(1, &kit.light_bg, &[step_offset(cascade)]);
        pass.dispatch_workgroups(config.slots.div_ceil(64), 1, 1);
    }

    fn dump_gi_probes(&self, encoder: &mut wgpu::CommandEncoder, request: [[f32; 4]; 3]) {
        let device = &self.device;
        let mut slot = self.dynamic_gi.dump.borrow_mut();
        let dump = slot.get_or_insert_with(|| {
            let compute = wgpu::ShaderStages::COMPUTE;
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("gi_dump_bgl"),
                entries: &[layout::uniform(0, compute), layout::storage_mut(1, compute)],
            });
            let module =
                crate::render::builtin_shaders::module(device, "gi_dump", GI_DUMP_SHADER_SOURCE);
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gi_dump_layout"),
                bind_group_layouts: &[Some(&self.camera_bgl), Some(&layout)],
                immediate_size: 0,
            });
            let size = DUMP_VEC4S * 16;
            GiDump {
                pipeline: device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("gi_dump"),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some("dump"),
                    compilation_options: Default::default(),
                    cache: None,
                }),
                layout,
                input: buffers::uniform(device, "gi_dump_input", 48),
                output: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gi_dump_output"),
                    size,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
                readback: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gi_dump_readback"),
                    size,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                pending: Cell::new(false),
                frames: Cell::new(0),
            }
        });
        if dump.pending.replace(false) {
            let slice = dump.readback.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            if let Ok(view) = slice.get_mapped_range() {
                let values: Vec<[f32; 4]> = bytemuck::cast_slice(&view).to_vec();
                drop(view);
                log_gi_dump(&values);
            }
            dump.readback.unmap();
        }
        let frames = dump.frames.get() + 1;
        dump.frames.set(frames);
        if !frames.is_multiple_of(60) {
            return;
        }
        self.queue
            .write_buffer(&dump.input, 0, bytemuck::cast_slice(&request));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_dump_bg"),
            layout: &dump.layout,
            entries: &[bind::buffer(0, &dump.input), bind::buffer(1, &dump.output)],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi_dump"),
                timestamp_writes: crate::render::gpu_scopes::compute("gi_dump"),
            });
            pass.set_pipeline(&dump.pipeline);
            pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&dump.output, 0, &dump.readback, 0, DUMP_VEC4S * 16);
        dump.pending.set(true);
    }

    fn update_gi_probes(&self, encoder: &mut wgpu::CommandEncoder, config: &GiConfig, rays: u32) {
        let gi = &self.dynamic_gi;
        let (Some(work), Some(kit)) = (gi.work.as_ref(), gi.kit.as_ref()) else {
            return;
        };
        self.queue.write_buffer(
            &work.dispatch_args,
            0,
            bytemuck::cast_slice(&[rays.div_ceil(64), 0u32, 1, 0, 1, 1, 0, 0]),
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi_select"),
                timestamp_writes: crate::render::gpu_scopes::compute("gi_select"),
            });
            pass.set_pipeline(&kit.pipelines.select);
            pass.set_bind_group(0, &kit.select_uniform_bg, &[]);
            pass.set_bind_group(1, &kit.select_bg, &[]);
            pass.dispatch_workgroups(config.total_probes().div_ceil(64), 1, 1);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi_trace"),
                timestamp_writes: crate::render::gpu_scopes::compute("gi_trace"),
            });
            pass.set_pipeline(&kit.pipelines.trace);
            pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            pass.set_bind_group(1, &kit.trace_bg, &[]);
            pass.dispatch_workgroups_indirect(&work.dispatch_args, 0);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi_blend"),
            timestamp_writes: crate::render::gpu_scopes::compute("gi_blend"),
        });
        pass.set_pipeline(&kit.pipelines.blend);
        pass.set_bind_group(0, &kit.blend_bg, &[]);
        pass.dispatch_workgroups_indirect(&work.dispatch_args, 12);
    }
}

fn log_gi_dump(values: &[[f32; 4]]) {
    let [cascade, px, py, pz] = values[0];
    tracing::info!("GI dump: cascade {cascade}, shaded at ({px:.2}, {py:.2}, {pz:.2})");
    for corner in 0..8 {
        let at = 1 + corner * 6;
        let [x, y, z, slot] = values[at];
        if slot < 0.0 {
            tracing::info!("  corner {corner}: probe ({x}, {y}, {z}) outside the cascade");
            continue;
        }
        let [ox, oy, oz, used] = values[at + 1];
        let [distance, mean, square, seen] = values[at + 2];
        let [wrap, near, weight, facing] = values[at + 3];
        let [r, g, b, sky] = values[at + 4];
        let [dx, dy, dz, _] = values[at + 5];
        tracing::info!(
            "  corner {corner}: probe ({x:.2}, {y:.2}, {z:.2}) slot {slot} moved ({ox:.2}, {oy:.2}, {oz:.2}) in use {used} | to it ({dx:.2}, {dy:.2}, {dz:.2}) dist {distance:.2} map {mean:.2} (sd {:.2}) seen {seen:.3} | wrap {wrap:.2} facing {facing:.2} tri {near:.3} weight {weight:.2e} | light ({r:.3}, {g:.3}, {b:.3}) sky {sky:.2}",
            (square - mean * mean).max(0.0).sqrt()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;

    #[test]
    fn dynamic_gi_rebuilds_and_rebinds_across_quality_changes() {
        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut camera = gfx.frame_camera.get();
        camera.lighting_params = [1.0, 0.0, 1.0, 0.0];
        gfx.frame_camera.set(camera);
        let (vertices, indices) = crate::mesh::cuboid(Vec3::splat(2.0));
        let geometry = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let mesh = GpuMesh::new(
            &gfx,
            geometry,
            None,
            [0.5, 0.2, 0.1, 1.0],
            [1.0; 2],
            false,
            1,
        );
        mesh.write_model(&gfx, Mat4::IDENTITY);
        let scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut generation = gfx.dynamic_gi.generation();
        for (resolution, enabled) in [(32, true), (96, true), (96, false), (32, true)] {
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            gfx.dynamic_gi_pass(
                &mut encoder,
                enabled,
                64,
                resolution,
                Vec3::ZERO,
                &[&mesh],
                None,
                None,
            );
            gfx.queue.submit(Some(encoder.finish()));
            gfx.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            assert_eq!(gfx.dynamic_gi.state.get().running > 0, enabled);
            if enabled {
                assert!(gfx.dynamic_gi.generation() > generation);
                generation = gfx.dynamic_gi.generation();
            }
        }
        assert!(
            pollster::block_on(scope.pop()).is_none(),
            "GI resources and dispatches must validate"
        );
        assert_eq!(gfx.gpu_error_count(), 0);
    }

    #[test]
    fn config_change_keeps_gi_pipelines() {
        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut trace = |resolution| {
            gfx.ensure_dynamic_gi(GiConfig::for_resolution(resolution));
            let kit = gfx.dynamic_gi.kit.as_ref().expect("made with the config");
            (kit.pipelines.trace.clone(), kit.trace_bg.clone())
        };
        let (before, old_group) = trace(32);
        let (after, new_group) = trace(96);
        assert!(new_group != old_group, "the new config has its own buffers");
        assert!(after == before);
    }

    #[test]
    fn settled_cascades_rest_until_inputs_change() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut camera = gfx.frame_camera.get();
        camera.lighting_params = [1.0, 0.0, 1.0, 0.0];
        gfx.frame_camera.set(camera);
        let (vertices, indices) = crate::mesh::cuboid(Vec3::splat(2.0));
        let geometry = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let mesh = GpuMesh::new(
            &gfx,
            geometry,
            None,
            [0.5, 0.2, 0.1, 1.0],
            [1.0; 2],
            false,
            1,
        );
        mesh.write_model(&gfx, Mat4::IDENTITY);
        gfx.set_frame_seconds(GI_REBUILD_INTERVAL);
        let mut gfx = gfx;
        let run = |gfx: &mut Gfx, frames: usize| {
            for _ in 0..frames {
                let mut encoder = gfx.device.create_command_encoder(&Default::default());
                gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, Vec3::ZERO, &[&mesh], None, None);
                gfx.queue.submit(Some(encoder.finish()));
            }
            gfx.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        };
        run(&mut gfx, SCHEDULE.len() * (GI_SETTLE_REBUILDS as usize + 4));
        let cascades = gfx.dynamic_gi.config.expect("configured").cascades as usize;
        let state = gfx.dynamic_gi.state.get();
        assert!(
            (0..cascades).all(|cascade| state.settled[cascade] >= GI_SETTLE_REBUILDS),
            "a still scene settles: {:?}",
            &state.settled[..cascades]
        );
        assert!(state.skipped[..cascades].iter().any(|skipped| *skipped > 0));
        mesh.write_model(&gfx, Mat4::from_translation(Vec3::new(0.5, 0.0, 0.0)));
        run(&mut gfx, SCHEDULE.len());
        let state = gfx.dynamic_gi.state.get();
        assert!(
            (0..cascades).all(|cascade| state.settled[cascade] < GI_SETTLE_REBUILDS),
            "a moved mesh unsettles every cascade it is in: {:?}",
            &state.settled[..cascades]
        );
        run(&mut gfx, SCHEDULE.len() * (GI_SETTLE_REBUILDS as usize + 4));
        let state = gfx.dynamic_gi.state.get();
        assert!((0..cascades).all(|cascade| state.settled[cascade] >= GI_SETTLE_REBUILDS));
        assert_eq!(gfx.gpu_error_count(), 0);
    }

    #[test]
    fn rebuilds_run_at_30_hz_until_camera_shifts_cascade() {
        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut camera = gfx.frame_camera.get();
        camera.lighting_params = [1.0, 0.0, 1.0, 0.0];
        gfx.frame_camera.set(camera);
        gfx.set_frame_seconds(1.0 / 120.0);
        let mut turns = |frames: usize, camera: Vec3| {
            let before = gfx.dynamic_gi.state.get().turn;
            for _ in 0..frames {
                crate::render::gfx::paced::begin_frame(1.0 / 120.0);
                let mut encoder = gfx.device.create_command_encoder(&Default::default());
                gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, camera, &[], None, None);
                gfx.queue.submit(Some(encoder.finish()));
            }
            gfx.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            gfx.dynamic_gi.state.get().turn - before
        };
        turns(1, Vec3::ZERO);
        let second = turns(120, Vec3::ZERO);
        assert!((29..=31).contains(&second), "{second} turns in a second");
        assert_eq!(turns(2, Vec3::splat(500.0)), 2, "a shift does not wait");
    }

    fn voxel_sums(gfx: &Gfx, rebuild: GiRebuild, meshes: &[&GpuMesh]) -> Vec<u32> {
        let config = gfx.dynamic_gi.config.expect("configured");
        let origin = gfx.dynamic_gi.state.get().origins[0];
        let scratch = &gfx.dynamic_gi.work.as_ref().expect("made").scratch;
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        gfx.voxelize_gi_cascade(
            &mut encoder,
            &config,
            0,
            rebuild,
            origin,
            meshes,
            None,
            None,
            &gfx.frame_camera.get(),
        );
        read_words(gfx, encoder, scratch, scratch.size())
    }

    fn read_words(
        gfx: &Gfx,
        mut encoder: wgpu::CommandEncoder,
        buffer: &wgpu::Buffer,
        size: u64,
    ) -> Vec<u32> {
        let staging = buffers::readback(&gfx.device, "gi_readback", size);
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, size);
        gfx.queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        let mapped = staging.slice(..).get_mapped_range().expect("mapped");
        bytemuck::cast_slice(&mapped).to_vec()
    }

    #[test]
    fn incremental_voxelization_matches_full_rebuild() {
        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut camera = gfx.frame_camera.get();
        camera.lighting_params = [1.0, 0.0, 1.0, 0.0];
        gfx.frame_camera.set(camera);
        let (vertices, indices) = crate::mesh::cuboid(Vec3::splat(2.0));
        let geometry = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let cube = |still: bool, x: f32| {
            let colour = [0.5, 0.2 + x * 0.05, 0.1, 1.0];
            let mut mesh = GpuMesh::new(&gfx, geometry.clone(), None, colour, [1.0; 2], false, 1);
            mesh.static_shadow = still;
            mesh.write_model(&gfx, Mat4::from_translation(Vec3::X * x));
            mesh
        };
        let meshes = [cube(true, -3.0), cube(true, 1.0), cube(false, 2.0)];
        let drawn: Vec<&GpuMesh> = meshes.iter().collect();
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, Vec3::ZERO, &drawn, None, None);
        gfx.queue.submit(Some(encoder.finish()));

        let sums = |rebuild, meshes: &[&GpuMesh]| voxel_sums(&gfx, rebuild, meshes);
        let moving = |still, remake| GiRebuild::Moving { still, remake };
        let everything = sums(GiRebuild::Voxels, &drawn);
        assert!(everything.iter().any(|sum| *sum != 0));
        assert!(sums(moving(1, false), &drawn) == everything, "first kept");
        assert!(sums(moving(1, false), &drawn) == everything, "kept");

        meshes[2].write_model(&gfx, Mat4::from_translation(Vec3::new(-2.0, 1.0, 0.5)));
        let moved = sums(GiRebuild::Voxels, &drawn);
        assert!(moved != everything);
        assert!(
            sums(moving(1, false), &drawn) == moved,
            "moved over the kept"
        );

        let fewer = [&meshes[1], &meshes[2]];
        let without = sums(GiRebuild::Voxels, &fewer);
        assert!(sums(moving(2, false), &fewer) == without, "other inputs");
        assert!(sums(moving(2, true), &drawn) == moved, "made again");
        assert_eq!(gfx.gpu_error_count(), 0);
    }

    #[test]
    fn voxels_glow_only_through_emissive_mask() {
        use asterune_core_types::materials::MaterialChannels;

        use crate::render::materials::material_variants::{
            SurfaceAppearanceDescription, surface_appearance_slot,
        };
        use crate::render::{SURFACE_APPEARANCE, SURFACE_EMISSIVE, SURFACE_EMISSIVE_MISSING};

        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut camera = gfx.frame_camera.get();
        camera.lighting_params = [1.0, 0.0, 1.0, 0.0];
        gfx.frame_camera.set(camera);
        let surface = SurfaceAppearanceDescription {
            part: 1,
            color: [0.5; 3],
            roughness: 1.0,
            metalness: 0.0,
            channels: MaterialChannels {
                emissive_color: [1.0, 0.0, 0.0],
                emissive_strength: 1000.0,
                ..Default::default()
            },
            variant: None,
        };
        let slot = surface_appearance_slot(&surface);
        gfx.set_material_variants(Vec::new(), vec![surface]);
        let (vertices, indices) = crate::mesh::cuboid(Vec3::splat(2.0));
        let geometry = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let mut mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.set_surface_appearance_slot(slot);
        mesh.write_model(&gfx, Mat4::IDENTITY);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, Vec3::ZERO, &[&mesh], None, None);
        gfx.queue.submit(Some(encoder.finish()));

        let clear = gfx.upload_texture(&[255, 255, 255, 0], 1);
        let opaque = gfx.upload_texture(&[255, 255, 255, 255], 1);
        let mut voxels = |map: Option<&wgpu::TextureView>, flags: u32| {
            mesh.set_surface_maps(&gfx, None, None, map, None, flags);
            mesh.rewrite(&gfx);
            let sums = voxel_sums(&gfx, GiRebuild::Voxels, &[&mesh]);
            let filled = sums.chunks(4).filter(|voxel| voxel[1] >> 16 != 0);
            let glowing = filled.clone().filter(|voxel| voxel[2] != 0).count();
            (filled.count(), glowing)
        };
        let (filled, glowing) = voxels(None, SURFACE_APPEARANCE);
        assert!(
            filled > 0 && glowing == filled,
            "unmasked: {glowing} of {filled}"
        );
        let opaque_mask = voxels(Some(&opaque), SURFACE_APPEARANCE | SURFACE_EMISSIVE);
        assert_eq!(opaque_mask, (filled, filled), "an opaque mask");
        let clear_mask = voxels(Some(&clear), SURFACE_APPEARANCE | SURFACE_EMISSIVE);
        assert_eq!(clear_mask, (filled, 0), "a clear mask");
        let missing = voxels(None, SURFACE_APPEARANCE | SURFACE_EMISSIVE_MISSING);
        assert_eq!(missing, (filled, 0), "a missing mask");
        assert_eq!(gfx.gpu_error_count(), 0);
    }

    #[test]
    fn voxel_bounce_respects_projector_and_shadow() {
        use crate::render::{SkyUniforms, effects, pack_local_lights};

        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let green = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 255, 0, 255]));
        let lamp = effects::LocalLight {
            kind: effects::LightKind::Spot {
                direction: Vec3::NEG_Y,
                angle: 90.0,
            },
            position: Vec3::Y * 21.0,
            reference: Vec3::X,
            color: Vec3::ONE,
            brightness: 200.0,
            range: 30.0,
            shadows: true,
            textures: gfx.upload_light_texture("green", &green) + 1,
            ..Default::default()
        };
        let lights = pack_local_lights(&[(lamp, 0.05)], Vec3::ZERO, true);
        gfx.write_local_lights(&lights.uniforms);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = Mat4::IDENTITY.to_cols_array_2d();
        camera.lighting_params[0] = 1.0;
        camera.local_meta[0] = 1.0;
        camera.local_shadow_matrices = lights.shadow_matrices;
        gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
        let (vertices, indices) = crate::mesh::cuboid(Vec3::splat(2.0));
        let geometry = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(&gfx, Mat4::IDENTITY);
        let depth = gfx.projected_shadows.sampled_view.texture().create_view(
            &wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                array_layer_count: Some(1),
                ..Default::default()
            },
        );
        let clear_shadow = |encoder: &mut wgpu::CommandEncoder, value| {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(value),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
        };
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        clear_shadow(&mut encoder, 1.0);
        gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, Vec3::ZERO, &[&mesh], None, None);
        let slots = &gfx.dynamic_gi.work.as_ref().unwrap().slots;
        let words = read_words(&gfx, encoder, slots, 512 * SLOT_WORDS * 4);
        let mut lit = 0;
        for slot in words.as_chunks::<{ SLOT_WORDS as usize }>().0 {
            let rgb = slot[6];
            assert_eq!(rgb & 511, 0, "red");
            assert_eq!((rgb >> 18) & 511, 0, "blue");
            if (rgb >> 9) & 511 != 0 {
                lit += 1;
            }
        }
        assert!(lit >= 32, "lit top voxels {lit}");

        let blocker = lights.projected_shadow_casters[0]
            .view
            .project_point3(Vec3::Y * 1.2);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        clear_shadow(&mut encoder, blocker.z);
        gfx.light_gi_cascade(&mut encoder, &gfx.dynamic_gi.config.unwrap(), 0);
        let shaded = read_words(&gfx, encoder, slots, 512 * SLOT_WORDS * 4);
        assert!(
            shaded
                .as_chunks::<{ SLOT_WORDS as usize }>()
                .0
                .iter()
                .all(|slot| slot[6] == 0),
            "light leaked through the blocker"
        );
        assert_eq!(gfx.gpu_error_count(), 0);
    }

    #[test]
    fn voxel_cutouts_respect_alpha_threshold() {
        let mut gfx = Gfx::new_offscreen(32, 32).expect("GI test device");
        let mut camera = gfx.frame_camera.get();
        camera.lighting_params[0] = 1.0;
        gfx.frame_camera.set(camera);
        let (vertices, indices) = crate::mesh::cuboid(Vec3::splat(2.0));
        let geometry = crate::render::Geometry::new(&gfx, &vertices, &indices);
        let mut mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(&gfx, Mat4::IDENTITY);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        gfx.dynamic_gi_pass(&mut encoder, true, 64, 32, Vec3::ZERO, &[&mesh], None, None);
        gfx.queue.submit([encoder.finish()]);

        let cutout = crate::render::SURFACE_APPEARANCE | (2 << 6) | (16384 << 8);
        let mut occupied = |alpha, flags| {
            let map = gfx.upload_texture(&[255, 255, 255, alpha], 1);
            mesh.set_surface_maps(&gfx, Some(&map), None, None, None, flags);
            mesh.rewrite(&gfx);
            voxel_sums(&gfx, GiRebuild::Voxels, &[&mesh])
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|v| v[1] >> 16 != 0)
                .count()
        };
        let filled = occupied(128, cutout);
        assert!(filled > 0);
        assert_eq!(occupied(127, cutout), 0);
        assert_eq!(
            occupied(0, crate::render::SURFACE_APPEARANCE | (1 << 6)),
            filled
        );
        assert_eq!(gfx.gpu_error_count(), 0);
    }
}
