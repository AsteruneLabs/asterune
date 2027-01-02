use std::cell::{Cell, OnceCell, RefCell};
use std::sync::Arc;

#[cfg(feature = "render-shadows")]
use asterune_runtime::baked_lighting::BakeOwner;
use asterune_runtime::baked_lighting::{self, ProbeGridOrCube, ScenarioWeights, f16_bits};
use asterune_runtime::instance::object::ComponentKind;
use asterune_runtime::world::World;
use glam::Mat4;
use wgpu::util::DeviceExt;

use crate::mesh::Vertex;
use crate::render::depth::{
    DEPTH_CLEAR, DEPTH_FORMAT, DEPTH_NEARER, DEPTH_NEARER_OR_EQUAL, perspective_reverse_z,
};
use crate::render::frame::passes::FrameContext;
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::geometry::multi_draw::MultiDrawMeshes;
use crate::render::gfx::assemble::{CameraBindResources, create_camera_bind_groups};
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::lighting::environment_maps::{ENVIRONMENT_FORMAT, EnvironmentPrefilter};
use crate::render::lighting::probes::{
    GpuReflectionProbe, MAX_REFLECTION_PROBES, box_world_to_local,
};
use crate::render::pipelines::{
    ENVIRONMENT_MIP_LEVELS, ENVIRONMENT_SIZE, STATIC_VERTEX_ATTRIBUTES, static_vertex_buffers,
};
use crate::render::post::temporal::create_temporal_view_buffer;
use crate::render::scene::Frustum;
use crate::render::uniforms::CameraUniforms;
use crate::render::{bind, buffers};
use crate::settings;

const PROBE_SIZE: u32 = ENVIRONMENT_SIZE;
const PROBE_MIP_LEVELS: u32 = ENVIRONMENT_MIP_LEVELS;

pub(crate) const PROBE_NEAR: f32 = 0.028;
pub(crate) const PROBE_FAR: f32 = 560.0;

pub const UPDATE_BAKED: u8 = 0;
pub(crate) const UPDATE_ON_CHANGE: u8 = 2;
pub(crate) const UPDATE_ALWAYS: u8 = 3;

#[derive(Clone, Debug)]
pub struct ReflectionProbeDescription {
    pub id: u64,
    pub position: glam::Vec3,
    pub rotation: glam::Quat,
    pub size: glam::Vec3,
    pub blend_distance: f32,
    pub intensity: f32,
    pub parallax: bool,
    pub update_mode: u8,
    pub projection_size: glam::Vec3,
    pub projection_offset: glam::Vec3,
    pub priority: i32,
    pub bake: Option<Arc<ProbeGridOrCube>>,
    pub baked_lighting: String,
    pub bake_request: u32,
    pub reflection_only: bool,
}

impl PartialEq for ReflectionProbeDescription {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.position == other.position
            && self.rotation == other.rotation
            && self.size == other.size
            && self.blend_distance == other.blend_distance
            && self.intensity == other.intensity
            && self.parallax == other.parallax
            && self.update_mode == other.update_mode
            && self.projection_size == other.projection_size
            && self.projection_offset == other.projection_offset
            && self.priority == other.priority
            && self.baked_lighting == other.baked_lighting
            && self.bake_request == other.bake_request
            && self.reflection_only == other.reflection_only
            && match (&self.bake, &other.bake) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl ReflectionProbeDescription {
    pub fn inputs(&self, world: &World, quality: u8) -> u64 {
        baked_lighting::BakeInputs {
            kind: 2,
            position: self.position,
            rotation: self.rotation,
            size: self.size,
            settings: vec![f32::from(quality)],
        }
        .hash(world)
    }

    pub fn cube(&self) -> Option<&baked_lighting::ReflectionBake> {
        (self.update_mode == UPDATE_BAKED)
            .then_some(self.bake.as_deref()?.as_cube()?)
            .filter(|cube| cube.size == PROBE_SIZE && cube.mips.len() == PROBE_MIP_LEVELS as usize)
    }

    fn world_bounds(&self) -> (glam::Vec3, glam::Vec3) {
        let half = self.size * 0.5 + glam::Vec3::splat(self.blend_distance);
        let axes = [
            self.rotation * glam::Vec3::X,
            self.rotation * glam::Vec3::Y,
            self.rotation * glam::Vec3::Z,
        ];
        let extent = axes[0].abs() * half.x + axes[1].abs() * half.y + axes[2].abs() * half.z;
        (self.position - extent, self.position + extent)
    }

    fn capture_key(&self) -> u64 {
        [
            self.position.to_array().as_slice(),
            self.rotation.to_array().as_slice(),
            self.size.to_array().as_slice(),
        ]
        .concat()
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, value| {
            (hash ^ u64::from(value.to_bits())).wrapping_mul(0x100_0000_01b3)
        })
    }
}

pub fn reflection_probes(world: &World) -> Vec<ReflectionProbeDescription> {
    world
        .instances()
        .regions(ComponentKind::ReflectionProbe)
        .filter_map(|(id, object, region)| {
            let probe = object.reflection_probe().filter(|probe| probe.enabled)?;
            let region = region.at_least(0.5);
            let bake = (probe.update_mode == UPDATE_BAKED)
                .then(|| {
                    world
                        .runtime_bake((id, ComponentKind::ReflectionProbe))
                        .cloned()
                })
                .flatten()
                .or_else(|| {
                    (probe.update_mode == UPDATE_BAKED)
                        .then(|| baked_lighting::load(&probe.baked_lighting))
                        .flatten()
                });
            Some(ReflectionProbeDescription {
                id,
                position: region.position,
                rotation: region.rotation,
                size: region.size,
                blend_distance: probe.blend_distance.max(0.0),
                intensity: probe.intensity.clamp(0.0, 16.0),
                parallax: probe.parallax_correction,
                update_mode: probe.update_mode.min(UPDATE_ALWAYS),
                projection_size: glam::Vec3::from_array(probe.projection_size)
                    .max(glam::Vec3::ZERO),
                projection_offset: glam::Vec3::from_array(probe.projection_offset),
                priority: probe.priority,
                bake,
                baked_lighting: probe.baked_lighting.clone(),
                bake_request: probe.bake_request,
                reflection_only: false,
            })
        })
        .collect()
}

struct ProbeSlot {
    description: ReflectionProbeDescription,
    layer: usize,
    captured: bool,
    capture_key: u64,
    scene_key: u64,
    baked: Option<usize>,
    composed: Vec<f32>,
    seen: Vec<f32>,
    captured_at: u64,
}

fn recompose(composed: &[f32], seen: &[f32], now: &[f32]) -> bool {
    if composed.len() != now.len() {
        return true;
    }
    let far = composed
        .iter()
        .zip(now)
        .any(|(was, is)| (was - is).abs() >= 0.125);
    far || (now == seen && composed != now)
}

impl ProbeSlot {
    fn gpu(&self) -> GpuReflectionProbe {
        let probe = &self.description;
        let projection_half = if probe.projection_size.min_element() > 0.0 {
            probe.projection_size * 0.5
        } else {
            probe.size * 0.5
        };
        GpuReflectionProbe {
            world_to_local: box_world_to_local(probe.position, probe.rotation),
            extent: (probe.size * 0.5).extend(probe.blend_distance).to_array(),
            params: [
                self.layer as f32,
                probe.intensity,
                if probe.parallax { 1.0 } else { 0.0 },
                if probe.reflection_only { 1.0 } else { 0.0 },
            ],
            projection: probe.projection_offset.extend(0.0).to_array(),
            projection_extent: projection_half.extend(0.0).to_array(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CaptureJob {
    id: u64,
    step: u32,
}

struct FaceCamera {
    buffer: wgpu::Buffer,
    temporal: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

pub(crate) struct CaptureCube {
    pub texture: wgpu::Texture,
    pub(crate) face_views: Vec<wgpu::TextureView>,
    pub(crate) fine: wgpu::TextureView,
    pub(crate) depth: wgpu::TextureView,
    resolve: wgpu::RenderPipeline,
    resolve_bind_group: wgpu::BindGroup,
}

const CAPTURE_SUPERSAMPLE: u32 = 2;

impl CaptureCube {
    pub(crate) fn new(device: &wgpu::Device, size: u32, mips: u32, label: &str) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ENVIRONMENT_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let face_views = (0..6)
            .map(|face| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("capture_face"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: 0,
                    mip_level_count: Some(1),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let fine_size = wgpu::Extent3d {
            width: size * CAPTURE_SUPERSAMPLE,
            height: size * CAPTURE_SUPERSAMPLE,
            depth_or_array_layers: 1,
        };
        let fine = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("capture_fine"),
                size: fine_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: ENVIRONMENT_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("capture_depth"),
                size: fine_size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let shader = crate::render::builtin_shaders::module(
            device,
            "probe_capture_resolve",
            wgsl!("probe_capture_resolve"),
        );
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probe_capture_resolve"),
            entries: &[layout::texture(0, wgpu::ShaderStages::FRAGMENT)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("probe_capture_resolve"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let resolve = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("probe_capture_resolve"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: ENVIRONMENT_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let resolve_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe_capture_resolve"),
            layout: &bind_layout,
            entries: &[bind::view(0, &fine)],
        });
        Self {
            texture,
            face_views,
            fine,
            depth,
            resolve,
            resolve_bind_group,
        }
    }

    pub(crate) fn resolve_face(&self, encoder: &mut wgpu::CommandEncoder, face: u32) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe_capture_resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &self.face_views[face as usize],
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("probe_capture_resolve"),
            ..Default::default()
        });
        pass.set_pipeline(&self.resolve);
        pass.set_bind_group(0, &self.resolve_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

pub(crate) fn cube_face_view_proj(position: glam::Vec3, face: u32) -> Mat4 {
    use glam::Vec3;
    let (forward, up) = match face {
        0 => (Vec3::X, Vec3::Y),
        1 => (-Vec3::X, Vec3::Y),
        2 => (Vec3::Y, -Vec3::Z),
        3 => (-Vec3::Y, Vec3::Z),
        4 => (Vec3::Z, Vec3::Y),
        _ => (-Vec3::Z, Vec3::Y),
    };
    Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
        * perspective_reverse_z(std::f32::consts::FRAC_PI_2, 1.0, PROBE_NEAR, PROBE_FAR)
        * glam::camera::rh::view::look_to_mat4(position, forward, up)
}

pub(crate) struct ProbeCapturer {
    dynamic_pipeline: wgpu::RenderPipeline,
    static_pipeline: wgpu::RenderPipeline,
    dynamic_depth: wgpu::RenderPipeline,
    static_depth: wgpu::RenderPipeline,
    #[cfg(feature = "render-reflections")]
    planar: PlanarCapture,
    sky_pipeline: wgpu::RenderPipeline,
    sky_layout: wgpu::BindGroupLayout,
    sky_bind_groups: Vec<wgpu::BindGroup>,
    faces: Vec<FaceCamera>,
    #[cfg_attr(not(feature = "render-shadows"), allow(dead_code))]
    pub(crate) world_layout: wgpu::PipelineLayout,
    #[cfg_attr(
        not(any(feature = "render-shadows", feature = "render-terrain")),
        allow(dead_code)
    )]
    pub(crate) world_shader: wgpu::ShaderModule,
    #[cfg(feature = "render-terrain")]
    terrain_pipeline: OnceCell<wgpu::RenderPipeline>,
}

#[cfg(feature = "render-terrain")]
check_on_demand!(|gfx| {
    let capturer = &gfx.reflection_probes.capturer;
    capturer.terrain_pipeline(&gfx.device, &gfx.terrain.layout);
});

impl ProbeCapturer {
    pub(crate) fn new(
        device: &wgpu::Device,
        world_layout: &wgpu::PipelineLayout,
        world_shader: &wgpu::ShaderModule,
    ) -> Self {
        let capture_key = crate::render::world_variants::VariantKey {
            off: crate::render::world_variants::off::DEBUG_VIEWS
                | crate::render::world_variants::off::OUTLINES
                | crate::render::world_variants::off::MOTION_VECTORS
                | crate::render::world_variants::off::TRANSMISSION,
            screen_off: u32::MAX,
            family: crate::render::world_variants::Family::World,
            scripts: 0,
        };
        let capture_shader = crate::render::builtin_shaders::create_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("probe_capture_world_shader"),
                source: wgpu::ShaderSource::Wgsl(capture_key.source().into()),
            },
            capture_key.scripts == 0,
        );
        let pipeline = |(instanced, entry): (bool, &'static str)| {
            let depth_only = entry == "fs_depth_mask";
            let shaded_after_depth = entry == "fs_main";
            let dynamic_buffers = [Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &STATIC_VERTEX_ATTRIBUTES,
            })];
            let static_buffers = static_vertex_buffers();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if entry == "fs_planar" {
                    "planar_reflection_pipeline"
                } else {
                    "probe_capture_pipeline"
                }),
                layout: Some(world_layout),
                vertex: wgpu::VertexState {
                    module: &capture_shader,
                    entry_point: Some(if instanced { "vs_static" } else { "vs_main" }),
                    compilation_options: Default::default(),
                    buffers: if instanced {
                        &static_buffers
                    } else {
                        &dynamic_buffers
                    },
                },
                fragment: Some(wgpu::FragmentState {
                    module: &capture_shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    // The face's colour target, written by the shading draw
                    // alone (one pass: a pipeline must match its targets).
                    targets: &[Some(wgpu::ColorTargetState {
                        format: ENVIRONMENT_FORMAT,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: if depth_only {
                            wgpu::ColorWrites::empty()
                        } else {
                            wgpu::ColorWrites::ALL
                        },
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Front),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!shaded_after_depth),
                    depth_compare: Some(if shaded_after_depth {
                        DEPTH_NEARER_OR_EQUAL
                    } else {
                        DEPTH_NEARER
                    }),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        #[cfg(feature = "render-reflections")]
        let [
            dynamic_pipeline,
            static_pipeline,
            dynamic_depth,
            static_depth,
            planar_dynamic,
            planar_static,
        ] = pipeline_cache::build_each(
            [
                (false, "fs_main"),
                (true, "fs_main"),
                (false, "fs_depth_mask"),
                (true, "fs_depth_mask"),
                (false, "fs_planar"),
                (true, "fs_planar"),
            ],
            pipeline,
        );
        #[cfg(not(feature = "render-reflections"))]
        let [
            dynamic_pipeline,
            static_pipeline,
            dynamic_depth,
            static_depth,
        ] = pipeline_cache::build_each(
            [
                (false, "fs_main"),
                (true, "fs_main"),
                (false, "fs_depth_mask"),
                (true, "fs_depth_mask"),
            ],
            pipeline,
        );
        #[cfg(feature = "render-reflections")]
        let planar_sky_shader = crate::render::builtin_shaders::module(
            device,
            "planar_sky_shader",
            wgsl!("planar_sky"),
        );
        #[cfg(feature = "render-reflections")]
        let planar_sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("planar_sky_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT).cube(),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        #[cfg(feature = "render-reflections")]
        let planar_sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("planar_sky_pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("planar_sky_layout"),
                    bind_group_layouts: &[Some(&planar_sky_layout)],
                    immediate_size: 0,
                }),
            ),
            vertex: wgpu::VertexState {
                module: &planar_sky_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &planar_sky_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(ENVIRONMENT_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let sky_shader =
            crate::render::builtin_shaders::module(device, "probe_sky_shader", wgsl!("probe_sky"));
        let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probe_sky_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT).cube(),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("probe_sky_pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("probe_sky_layout"),
                    bind_group_layouts: &[Some(&sky_layout)],
                    immediate_size: 0,
                }),
            ),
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
                targets: &[Some(ENVIRONMENT_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        Self {
            dynamic_pipeline,
            static_pipeline,
            dynamic_depth,
            static_depth,
            #[cfg(feature = "render-reflections")]
            planar: PlanarCapture {
                dynamic: planar_dynamic,
                stationary: planar_static,
                sky_pipeline: planar_sky_pipeline,
                sky_layout: planar_sky_layout,
                sky: None,
            },
            sky_pipeline,
            sky_layout,
            sky_bind_groups: Vec::new(),
            faces: Vec::new(),
            world_layout: world_layout.clone(),
            world_shader: world_shader.clone(),
            #[cfg(feature = "render-terrain")]
            terrain_pipeline: OnceCell::new(),
        }
    }

    #[cfg(feature = "render-terrain")]
    fn terrain_pipeline(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
    ) -> &wgpu::RenderPipeline {
        self.terrain_pipeline.get_or_init(|| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("probe_capture_terrain"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &self.world_shader,
                    entry_point: Some("vs_terrain"),
                    compilation_options: Default::default(),
                    buffers: &crate::render::terrain::surface::vertex_layouts(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &self.world_shader,
                    entry_point: Some("fs_terrain"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: ENVIRONMENT_FORMAT,
                        blend: Some(wgpu::BlendState::REPLACE),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Front),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(DEPTH_NEARER),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        })
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn draw_sky<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, face: u32) {
        let Some(sky) = self.sky_bind_groups.get(face as usize) else {
            return;
        };
        pass.set_pipeline(&self.sky_pipeline);
        pass.set_bind_group(0, sky, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(crate) fn bind_sky(
        &mut self,
        device: &wgpu::Device,
        environment: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        #[cfg(feature = "render-reflections")]
        {
            let planar = buffers::uniform(device, "planar_sky", 80);
            let planar_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("planar_sky_bg"),
                layout: &self.planar.sky_layout,
                entries: &[
                    bind::view(0, environment),
                    bind::sampler(1, sampler),
                    bind::buffer(2, &planar),
                ],
            });
            self.planar.sky = Some((planar, planar_group));
        }
        self.sky_bind_groups = (0..6_u32)
            .map(|face| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("probe_sky_face"),
                    contents: bytemuck::bytes_of(&[face, 0, 0, 0]),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("probe_sky_bg"),
                    layout: &self.sky_layout,
                    entries: &[
                        bind::view(0, environment),
                        bind::sampler(1, sampler),
                        bind::buffer(2, &buffer),
                    ],
                })
            })
            .collect();
    }

    pub(crate) fn bind_faces(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        legacy_light_grid: &wgpu::Buffer,
        local_lights: &wgpu::Buffer,
        light_tree: &wgpu::Buffer,
        resources: &CameraBindResources,
    ) {
        let faces = std::mem::take(&mut self.faces);
        self.faces = (0..CAPTURE_FACES)
            .map(|face| {
                let (buffer, temporal) = match faces.get(face) {
                    Some(camera) => (camera.buffer.clone(), camera.temporal.clone()),
                    None => (
                        buffers::uniform(
                            device,
                            "probe_face_camera",
                            std::mem::size_of::<CameraUniforms>() as u64,
                        ),
                        create_temporal_view_buffer(device),
                    ),
                };
                let [bind_group, _] = create_camera_bind_groups(
                    device,
                    layout,
                    &buffer,
                    &temporal,
                    legacy_light_grid,
                    local_lights,
                    light_tree,
                    resources,
                );
                FaceCamera {
                    buffer,
                    temporal,
                    bind_group,
                }
            })
            .collect();
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "render-terrain"), allow(unused_variables))]
    pub(crate) fn draw_face(
        &self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        cube: &CaptureCube,
        face: u32,
        position: glam::Vec3,
        frame: &CameraUniforms,
        meshes: &[&GpuMesh],
        batched: &MultiDrawMeshes,
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&crate::render::TerrainScene>,
    ) {
        let queue = &gfx.queue;
        let static_model = &gfx.static_model_bg;
        let camera = &self.faces[face as usize];
        let view_proj = cube_face_view_proj(position, face);
        let mut uniforms = *frame;
        uniforms.view_proj = view_proj.to_cols_array_2d();
        uniforms.camera_pos[..3].copy_from_slice(&position.to_array());
        uniforms.projection = [0.0; 4];
        uniforms.viewport = [0.0; 4];
        uniforms.screen_space = [0.0; 4];
        uniforms.local_meta[3] = 0.0;
        queue.write_buffer(&camera.buffer, 0, bytemuck::bytes_of(&uniforms));
        let frustum = Frustum::from_view_projection(view_proj);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe_capture_face"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &cube.fine,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &cube.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: crate::render::gpu_scopes::render("probe_capture_face"),
            ..Default::default()
        });
        let visible: Vec<&GpuMesh> = meshes
            .iter()
            .copied()
            .filter(|mesh| frustum.intersects(mesh.bounds()))
            .collect();
        for (dynamic, stationary) in [
            (&self.dynamic_depth, &self.static_depth),
            (&self.dynamic_pipeline, &self.static_pipeline),
        ] {
            pass.set_bind_group(0, &camera.bind_group, &[]);
            pass.set_pipeline(dynamic);
            for mesh in &visible {
                pass.set_bind_group(1, mesh.bind_group(), &[]);
                pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
            }
            batched.draw_with(gfx, &mut pass, stationary, &camera.bind_group);
            if let Some(world) = static_world {
                pass.set_pipeline(stationary);
                pass.set_bind_group(0, &camera.bind_group, &[]);
                pass.set_bind_group(1, static_model, &[]);
                world.encode_cells_in(&mut pass, &frustum);
            }
        }
        #[cfg(feature = "render-terrain")]
        if let Some(scene) = terrain {
            gfx.draw_terrain_with(
                &mut pass,
                scene,
                self.terrain_pipeline(&gfx.device, &gfx.terrain.layout),
                &camera.bind_group,
                view_proj,
                position,
                PROBE_FAR,
            );
        }
        pass.set_pipeline(&self.sky_pipeline);
        pass.set_bind_group(0, &self.sky_bind_groups[face as usize], &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        cube.resolve_face(encoder, face);
    }
}

#[cfg(feature = "render-reflections")]
impl ProbeCapturer {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_planar(
        &self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        view_proj: Mat4,
        eye: glam::Vec3,
        plane: glam::Vec4,
        rect: glam::Vec4,
        frame: &CameraUniforms,
        meshes: &[&GpuMesh],
        batched: &MultiDrawMeshes,
        static_world: Option<&WorldRenderBundle>,
    ) {
        let Some(camera) = self.faces.get(PLANAR_FACE) else {
            return;
        };
        let mut uniforms = *frame;
        uniforms.view_proj = view_proj.to_cols_array_2d();
        uniforms.camera_pos[..3].copy_from_slice(&eye.to_array());
        uniforms.projection = [0.0; 4];
        uniforms.viewport = [0.0; 4];
        uniforms.screen_space = [0.0; 4];
        uniforms.local_meta[3] = 0.0;
        uniforms.clip_plane = plane.to_array();
        gfx.queue
            .write_buffer(&camera.buffer, 0, bytemuck::bytes_of(&uniforms));
        if let Some((buffer, _)) = &self.planar.sky {
            let sky = PlanarSkyUniforms {
                ndc_to_world: view_proj.inverse().to_cols_array_2d(),
                eye: eye.extend(1.0).to_array(),
            };
            gfx.queue.write_buffer(buffer, 0, bytemuck::bytes_of(&sky));
        }
        let frustum = Frustum::from_view_projection(
            crate::render::post::planar_reflection::narrowed(view_proj, rect),
        )
        .bounded_by(plane);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("planar_reflection"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: color,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: crate::render::gpu_scopes::render("planar_reflection"),
            ..Default::default()
        });
        let size = color.texture().size();
        let to_pixels =
            |ndc: f32, extent: u32| ((ndc * 0.5 + 0.5) * extent as f32).clamp(0.0, extent as f32);
        let left = to_pixels(rect.x, size.width).floor() as u32;
        let right = to_pixels(rect.z, size.width).ceil() as u32;
        let top = (size.height as f32 - to_pixels(rect.w, size.height))
            .floor()
            .max(0.0) as u32;
        let bottom = (size.height as f32 - to_pixels(rect.y, size.height)).ceil() as u32;
        if right <= left || bottom <= top {
            return;
        }
        pass.set_scissor_rect(left, top, right - left, bottom.min(size.height) - top);
        pass.set_bind_group(0, &camera.bind_group, &[]);
        pass.set_pipeline(&self.planar.dynamic);
        for mesh in meshes {
            if !frustum.intersects(mesh.bounds()) {
                continue;
            }
            pass.set_bind_group(1, mesh.bind_group(), &[]);
            pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
            pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
        }
        batched.draw_with(gfx, &mut pass, &self.planar.stationary, &camera.bind_group);
        if let Some(world) = static_world {
            pass.set_pipeline(&self.planar.stationary);
            pass.set_bind_group(0, &camera.bind_group, &[]);
            pass.set_bind_group(1, &gfx.static_model_bg, &[]);
            world.encode_cells_in(&mut pass, &frustum);
        }
        if let Some((_, group)) = &self.planar.sky {
            pass.set_pipeline(&self.planar.sky_pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(feature = "render-reflections")]
const PLANAR_FACE: usize = 6;

#[cfg(feature = "render-reflections")]
const CAPTURE_FACES: usize = 7;
#[cfg(not(feature = "render-reflections"))]
const CAPTURE_FACES: usize = 6;

#[cfg(feature = "render-reflections")]
struct PlanarCapture {
    dynamic: wgpu::RenderPipeline,
    stationary: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    sky_layout: wgpu::BindGroupLayout,
    sky: Option<(wgpu::Buffer, wgpu::BindGroup)>,
}

#[cfg(feature = "render-reflections")]
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PlanarSkyUniforms {
    ndc_to_world: [[f32; 4]; 4],
    eye: [f32; 4],
}

pub(crate) struct ReflectionProbes {
    array: Option<wgpu::Texture>,
    pub(crate) array_view: wgpu::TextureView,
    capacity: usize,
    pub(crate) uniform: wgpu::Buffer,
    slots: RefCell<Vec<ProbeSlot>>,
    job: Cell<Option<CaptureJob>>,
    work: CaptureCube,
    prefilter: EnvironmentPrefilter,
    pub(crate) capturer: ProbeCapturer,
    scene_key: Cell<u64>,
    pending: RefCell<Option<Vec<ReflectionProbeDescription>>>,
    shown_weights: RefCell<ScenarioWeights>,
    #[cfg_attr(not(feature = "render-shadows"), allow(dead_code))]
    bake_cube: OnceCell<(CaptureCube, EnvironmentPrefilter)>,
    #[cfg_attr(not(feature = "render-shadows"), allow(dead_code))]
    sampler: wgpu::Sampler,
    batched: RefCell<MultiDrawMeshes>,
    pub(crate) captures: Cell<u64>,
    hero_elapsed: Cell<f32>,
    step_credit: Cell<f32>,
    heroes: RefCell<Vec<ReflectionProbeDescription>>,
    pub(crate) steady_from: Cell<u64>,
    pub(crate) unsettled: Cell<bool>,
}

impl ReflectionProbes {
    fn capture_owed(&self, frustum: Frustum) -> bool {
        if self.job.get().is_some() {
            return true;
        }
        let scene = self.scene_key.get();
        let since = self.steady_from.get();
        self.slots.borrow().iter().any(|slot| {
            let stale = slot.description.update_mode >= UPDATE_ON_CHANGE
                && (slot.capture_key != slot.description.capture_key() || slot.scene_key != scene);
            let live =
                slot.description.update_mode == UPDATE_ALWAYS && slot.captured_at <= since && {
                    let (low, high) = slot.description.world_bounds();
                    frustum.intersects(crate::render::scene::BoundingSphere {
                        center: (low + high) * 0.5,
                        radius: (high - low).length() * 0.5,
                    })
                };
            !slot.captured || stale || live
        })
    }

    pub(crate) fn forget_meshes(&self) {
        self.batched.borrow_mut().clear();
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        capturer: ProbeCapturer,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let work = CaptureCube::new(device, PROBE_SIZE, PROBE_MIP_LEVELS, "probe_capture_work");
        let prefilter = EnvironmentPrefilter::new(device, &work.texture, sampler);
        let (array, array_view) = create_probe_array(device, 1);
        drop(array);
        Self {
            array: None,
            array_view,
            capacity: 0,
            uniform: buffers::uniform(
                device,
                "light_probes",
                std::mem::size_of::<crate::render::lighting::probes::LightProbesUniform>() as u64,
            ),
            slots: RefCell::new(Vec::new()),
            job: Cell::new(None),
            work,
            prefilter,
            capturer,
            scene_key: Cell::new(0),
            pending: RefCell::new(None),
            shown_weights: RefCell::new(ScenarioWeights::default()),
            bake_cube: OnceCell::new(),
            sampler: sampler.clone(),
            batched: RefCell::new(MultiDrawMeshes::new(true)),
            captures: Cell::new(0),
            hero_elapsed: Cell::new(0.0),
            step_credit: Cell::new(0.0),
            heroes: RefCell::new(Vec::new()),
            steady_from: Cell::new(0),
            unsettled: Cell::new(false),
        }
    }

    fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut probes: Vec<ReflectionProbeDescription>,
        camera: glam::Vec3,
        enabled: bool,
        weights: &ScenarioWeights,
    ) -> bool {
        if !enabled {
            probes.clear();
        }
        if probes.len() > MAX_REFLECTION_PROBES {
            probes.sort_by(|a, b| {
                a.position
                    .distance_squared(camera)
                    .total_cmp(&b.position.distance_squared(camera))
            });
            probes.truncate(MAX_REFLECTION_PROBES);
        }
        let wanted = probes.len().next_power_of_two().max(1);
        let mut reallocated = false;
        if !probes.is_empty() && (wanted > self.capacity || self.array.is_none()) {
            let (array, view) = create_probe_array(device, wanted);
            self.array = Some(array);
            self.array_view = view;
            self.capacity = wanted;
            reallocated = true;
        }
        let mut slots = self.slots.borrow_mut();
        slots.retain(|slot| probes.iter().any(|probe| probe.id == slot.description.id));
        if reallocated {
            for slot in slots.iter_mut() {
                slot.captured = false;
                slot.baked = None;
            }
            self.job.set(None);
        }
        for probe in probes {
            let index = match slots
                .iter()
                .position(|slot| slot.description.id == probe.id)
            {
                Some(index) => {
                    if slots[index].description.bake_request != probe.bake_request {
                        slots[index].captured = false;
                        slots[index].baked = None;
                    }
                    slots[index].description = probe;
                    index
                }
                None => {
                    let layer = (0..self.capacity)
                        .find(|layer| slots.iter().all(|slot| slot.layer != *layer))
                        .expect("the array holds every probe");
                    slots.push(ProbeSlot {
                        description: probe,
                        layer,
                        captured: false,
                        capture_key: 0,
                        scene_key: 0,
                        baked: None,
                        composed: Vec::new(),
                        seen: Vec::new(),
                        captured_at: 0,
                    });
                    slots.len() - 1
                }
            };
            let slot = &mut slots[index];
            let identity = slot
                .description
                .cube()
                .map(|cube| cube as *const baked_lighting::ReflectionBake as usize);
            let now: Vec<f32> = slot.description.cube().map_or_else(Vec::new, |cube| {
                cube.scenarios
                    .iter()
                    .map(|layer| weights.get(&layer.scenario))
                    .collect()
            });
            if identity != slot.baked {
                match (slot.description.cube(), self.array.as_ref()) {
                    (Some(cube), Some(array)) => {
                        upload_cube(queue, array, slot.layer, cube, weights);
                        slot.captured = true;
                    }
                    _ => slot.captured = false,
                }
                slot.baked = identity;
                slot.composed = now.clone();
            } else if let (Some(cube), Some(array)) = (slot.description.cube(), self.array.as_ref())
                && recompose(&slot.composed, &slot.seen, &now)
            {
                upload_cube(queue, array, slot.layer, cube, weights);
                slot.composed = now.clone();
            }
            slot.seen = now;
        }
        if let Some(job) = self.job.get()
            && !slots.iter().any(|slot| slot.description.id == job.id)
        {
            self.job.set(None);
        }
        reallocated
    }

    pub(crate) fn gpu_probes_with_reach(
        &self,
    ) -> (Vec<GpuReflectionProbe>, Vec<(glam::Vec3, glam::Vec3)>) {
        self.gpu_probes_with_reach_of(|_| true)
    }

    fn gpu_probes_with_reach_of(
        &self,
        keep: impl Fn(u64) -> bool,
    ) -> (Vec<GpuReflectionProbe>, Vec<(glam::Vec3, glam::Vec3)>) {
        let slots = self.slots.borrow();
        let mut captured: Vec<&ProbeSlot> = slots
            .iter()
            .filter(|slot| slot.captured && keep(slot.description.id))
            .collect();
        let volume = |slot: &ProbeSlot| {
            let size = slot.description.size;
            size.x * size.y * size.z
        };
        captured.sort_by(|a, b| {
            b.description
                .priority
                .cmp(&a.description.priority)
                .then(volume(a).total_cmp(&volume(b)))
                .then(a.description.id.cmp(&b.description.id))
        });
        (
            captured.iter().map(|slot| slot.gpu()).collect(),
            captured
                .iter()
                .map(|slot| slot.description.world_bounds())
                .collect(),
        )
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn gpu_probes_except(&self, hidden: &[BakeOwner]) -> Vec<GpuReflectionProbe> {
        self.gpu_probes_with_reach_of(|id| !hidden.contains(&(id, ComponentKind::ReflectionProbe)))
            .0
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn show_bake(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: u64,
        bake: &Arc<ProbeGridOrCube>,
    ) {
        let (Some(array), Some(cube)) = (self.array.as_ref(), bake.as_cube()) else {
            return;
        };
        let mut slots = self.slots.borrow_mut();
        if let Some(slot) = slots.iter_mut().find(|slot| slot.description.id == id)
            && cube.size == PROBE_SIZE
        {
            let weights = self.shown_weights.borrow();
            upload_cube(queue, array, slot.layer, cube, &weights);
            slot.composed = cube
                .scenarios
                .iter()
                .map(|layer| weights.get(&layer.scenario))
                .collect();
            slot.captured = true;
        }
    }

    pub(crate) fn captured(&self, id: u64) -> Option<(glam::Vec3, glam::Vec3, usize)> {
        self.slots
            .borrow()
            .iter()
            .find(|slot| slot.description.id == id && slot.captured)
            .map(|slot| (slot.description.position, slot.description.size, slot.layer))
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn bake_cube(&self, device: &wgpu::Device) -> &CaptureCube {
        &self
            .bake_cube
            .get_or_init(|| {
                let cube =
                    CaptureCube::new(device, PROBE_SIZE, PROBE_MIP_LEVELS, "probe_bake_cube");
                let prefilter = EnvironmentPrefilter::new(device, &cube.texture, &self.sampler);
                (cube, prefilter)
            })
            .0
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn filter_bake(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let _ = self.bake_cube(device);
        let Some((_, prefilter)) = self.bake_cube.get() else {
            return;
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("reflection_bake_filter"),
        });
        prefilter.run(&mut encoder, 1..PROBE_MIP_LEVELS);
        queue.submit(std::iter::once(encoder.finish()));
    }

    fn next_job(&self, camera: glam::Vec3, frustum: Frustum) -> Option<CaptureJob> {
        let scene = self.scene_key.get();
        let slots = self.slots.borrow();
        let due = |slot: &ProbeSlot| {
            !slot.captured
                || (slot.description.update_mode >= UPDATE_ON_CHANGE
                    && (slot.capture_key != slot.description.capture_key()
                        || slot.scene_key != scene))
        };
        let in_view = |slot: &ProbeSlot| {
            let (low, high) = slot.description.world_bounds();
            let center = (low + high) * 0.5;
            let radius = (high - low).length() * 0.5;
            frustum.intersects(crate::render::scene::BoundingSphere { center, radius })
        };
        let nearest = |a: &&ProbeSlot, b: &&ProbeSlot| {
            a.description
                .position
                .distance_squared(camera)
                .total_cmp(&b.description.position.distance_squared(camera))
        };
        slots
            .iter()
            .filter(|slot| !slot.captured)
            .min_by(nearest)
            .or_else(|| slots.iter().filter(|slot| due(slot)).min_by(nearest))
            .or_else(|| {
                slots
                    .iter()
                    .filter(|slot| slot.description.update_mode == UPDATE_ALWAYS && in_view(slot))
                    .min_by(|a, b| a.captured_at.cmp(&b.captured_at).then(nearest(a, b)))
            })
            .map(|slot| CaptureJob {
                id: slot.description.id,
                step: 0,
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn capture(
        &self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        budget: u32,
        camera: glam::Vec3,
        frustum: Frustum,
        frame: &CameraUniforms,
        meshes: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&crate::render::TerrainScene>,
    ) {
        let Some(array) = self.array.as_ref() else {
            return;
        };
        if self.job.get().is_none() && self.next_job(camera, frustum).is_none() {
            return;
        }
        let mut remaining = self.paced_steps(budget, gfx.frame_seconds.get());
        let mut individual: Option<Vec<&GpuMesh>> = None;
        let mut hero_drawn = false;
        while remaining > 0 {
            let Some(mut job) = self.job.get().or_else(|| self.next_job(camera, frustum)) else {
                break;
            };
            let slot = self
                .slots
                .borrow()
                .iter()
                .find(|slot| slot.description.id == job.id)
                .map(|slot| (slot.description.position, slot.layer));
            let Some((position, layer)) = slot else {
                self.job.set(None);
                break;
            };
            if job.id & HERO_ID != 0 {
                const HERO_STEP_INTERVAL: f32 = 1.0 / 60.0;
                if hero_drawn {
                    break;
                }
                let dt = gfx.frame_seconds.get();
                if dt > 0.0 && dt.is_finite() {
                    let elapsed = (self.hero_elapsed.get() + dt).min(0.1);
                    if elapsed < HERO_STEP_INTERVAL * 0.99 {
                        self.hero_elapsed.set(elapsed);
                        break;
                    }
                    self.hero_elapsed
                        .set((elapsed - HERO_STEP_INTERVAL).max(0.0));
                }
                hero_drawn = true;
            }
            if job.step < 6 {
                let individual = individual.get_or_insert_with(|| {
                    let mut individual = meshes.to_vec();
                    self.batched
                        .borrow_mut()
                        .prepare(gfx, &mut individual, None);
                    individual
                });
                self.capturer.draw_face(
                    gfx,
                    encoder,
                    &self.work,
                    job.step,
                    position,
                    frame,
                    individual,
                    &self.batched.borrow(),
                    static_world,
                    terrain,
                );
                job.step += 1;
                self.job.set(Some(job));
            } else {
                self.prefilter.run(encoder, 1..PROBE_MIP_LEVELS);
                for level in 0..PROBE_MIP_LEVELS {
                    let size = (PROBE_SIZE >> level).max(1);
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &self.work.texture,
                            mip_level: level,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: array,
                            mip_level: level,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: layer as u32 * 6,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width: size,
                            height: size,
                            depth_or_array_layers: 6,
                        },
                    );
                }
                let scene = self.scene_key.get();
                if let Some(slot) = self
                    .slots
                    .borrow_mut()
                    .iter_mut()
                    .find(|slot| slot.description.id == job.id)
                {
                    slot.captured = true;
                    slot.capture_key = slot.description.capture_key();
                    slot.scene_key = scene;
                    let count = self.captures.get() + 1;
                    self.captures.set(count);
                    slot.captured_at = count;
                }
                self.job.set(None);
                break;
            }
            remaining -= 1;
        }
    }
}

impl ReflectionProbes {
    fn paced_steps(&self, budget: u32, dt: f32) -> u32 {
        const STEP_RATE: f32 = 60.0;
        if budget == 0 || !(dt > 0.0 && dt.is_finite()) {
            return budget;
        }
        let credit = (self.step_credit.get() + dt * STEP_RATE * budget as f32).min(budget as f32);
        let steps = ((credit + 0.01).floor() as u32).min(budget);
        if steps > 0 {
            let late = (credit - 1.0).max(0.0) / (STEP_RATE * budget as f32);
            if crate::render::gfx::paced::wait(1.0 / STEP_RATE, late) {
                self.step_credit.set(credit);
                self.hero_elapsed
                    .set((self.hero_elapsed.get() + dt).min(0.1));
                return 0;
            }
        }
        self.step_credit.set((credit - steps as f32).max(0.0));
        steps
    }
}

fn upload_cube(
    queue: &wgpu::Queue,
    array: &wgpu::Texture,
    layer: usize,
    cube: &baked_lighting::ReflectionBake,
    weights: &ScenarioWeights,
) {
    for (level, mip) in cube.composed_mips(weights).iter().enumerate() {
        let edge = (cube.size >> level).max(1);
        let mut bytes = Vec::with_capacity(mip.len() * 8);
        for [r, g, b] in mip {
            for value in [*r, *g, *b, 1.0] {
                bytes.extend_from_slice(&f16_bits(value).to_le_bytes());
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: array,
                mip_level: level as u32,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer as u32 * 6,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(edge * 8),
                rows_per_image: Some(edge),
            },
            wgpu::Extent3d {
                width: edge,
                height: edge,
                depth_or_array_layers: 6,
            },
        );
    }
}

fn create_probe_array(device: &wgpu::Device, cubes: usize) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("reflection_probe_array"),
        size: wgpu::Extent3d {
            width: PROBE_SIZE,
            height: PROBE_SIZE,
            depth_or_array_layers: 6 * cubes as u32,
        },
        mip_level_count: PROBE_MIP_LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ENVIRONMENT_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("reflection_probe_array_view"),
        dimension: Some(wgpu::TextureViewDimension::CubeArray),
        ..Default::default()
    });
    (texture, view)
}

impl Gfx {
    pub fn set_reflection_probes(&self, probes: Vec<ReflectionProbeDescription>) {
        *self.reflection_probes.pending.borrow_mut() = Some(probes);
    }

    pub(crate) fn take_reflection_probes(&mut self) {
        let Some(mut probes) = self.reflection_probes.pending.borrow_mut().take() else {
            return;
        };
        probes.extend(self.reflection_probes.heroes.borrow().iter().cloned());
        let enabled = settings::current().profile().reflection_probe_faces > 0;
        let camera = glam::Vec3::from_slice(&self.frame_camera.get().camera_pos[..3]);
        let weights = if self.bake.is_some() {
            ScenarioWeights::default()
        } else {
            self.probe_volumes.scenario_weights.borrow().clone()
        };
        *self.reflection_probes.shown_weights.borrow_mut() = weights.clone();
        if self.reflection_probes.update(
            &self.device,
            &self.queue,
            probes,
            camera,
            enabled,
            &weights,
        ) {
            self.camera_resources.probe_cubes = self.reflection_probes.array_view.clone();
            self.rebuild_world_bind_groups();
        }
    }

    fn probe_scene_key(&self, camera: &CameraUniforms) -> u64 {
        let quantized = |values: &[f32], step: f32| {
            values.iter().fold(0_u64, |hash, value| {
                (hash ^ ((value / step).round() as i64 as u64)).wrapping_mul(0x100_0000_01b3)
            })
        };
        quantized(&camera.sun_dir[..3], 0.01)
            ^ quantized(&camera.key_color[..3], 0.02).rotate_left(13)
            ^ quantized(&camera.ambient, 0.02).rotate_left(27)
            ^ self.static_world_version.get().rotate_left(41)
    }

    pub(crate) fn reflection_probe_pass(&self, frame: &mut FrameContext<'_>) {
        let budget = frame.quality.reflection_probe_faces;
        let camera = self.frame_camera.get();
        let ray_traced = self.ray_traced_reflections(frame.quality.ray_traced_reflections);
        let heroes = frame.quality.reflection_heroes as usize;
        *self.reflection_probes.heroes.borrow_mut() = if budget > 0 && heroes > 0 && !ray_traced {
            hero_probes(
                frame.camera,
                &frame.draws.all_opaque,
                frame.part_bundle,
                heroes,
            )
        } else {
            Vec::new()
        };
        self.reflection_probes
            .scene_key
            .set(self.probe_scene_key(&camera));
        let frustum = Frustum::from_view_projection(frame.view_projection);
        if budget > 0 {
            self.reflection_probes.capture(
                self,
                &mut frame.encoder,
                budget,
                frame.camera,
                frustum,
                &camera,
                &frame.draws.all_opaque,
                frame.part_bundle,
                frame.terrain,
            );
        }
        self.reflection_probes
            .unsettled
            .set(budget > 0 && self.reflection_probes.capture_owed(frustum));
        self.write_light_probes();
    }
}

const HERO_REFLECTANCE: f32 = 0.5;
const HERO_LARGEST: f32 = 12.0;
const HERO_REACH: f32 = 80.0;
const HERO_ID: u64 = 1 << 62;

fn hero_probes(
    camera: glam::Vec3,
    meshes: &[&GpuMesh],
    static_world: Option<&WorldRenderBundle>,
    count: usize,
) -> Vec<ReflectionProbeDescription> {
    let mut candidates: Vec<(f32, u64, Mat4)> = Vec::new();
    let mut consider = |id: u64, model: Mat4| {
        let (scale, _, centre) = model.to_scale_rotation_translation();
        if scale.max_element() > HERO_LARGEST || scale.min_element() <= 0.0 {
            return;
        }
        let distance = centre.distance(camera);
        if distance <= HERO_REACH {
            candidates.push((distance, id, model));
        }
    };
    if let Some(world) = static_world {
        for (index, model) in world.mirror_like(HERO_REFLECTANCE) {
            consider(HERO_ID | (world.id() << 32) ^ u64::from(index), model);
        }
    }
    for mesh in meshes {
        if mesh.reflectance() >= HERO_REFLECTANCE
            && let Some(model) = *mesh.written.borrow()
        {
            let model = Mat4::from_cols_array_2d(&model.model);
            consider(HERO_ID | (1 << 61) | mesh.id, model);
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    candidates
        .into_iter()
        .take(count)
        .map(|(_, id, model)| {
            let (scale, rotation, centre) = model.to_scale_rotation_translation();
            let half = scale * 0.5;
            let low = -half.y + 0.02;
            let high = half.y * 1.02;
            let size = glam::Vec3::new(scale.x * 1.02, high - low, scale.z * 1.02);
            let position = centre + rotation * glam::Vec3::new(0.0, (high + low) * 0.5, 0.0);
            ReflectionProbeDescription {
                id,
                position,
                rotation,
                size,
                blend_distance: 0.01,
                intensity: 1.0,
                parallax: false,
                update_mode: UPDATE_ALWAYS,
                projection_size: glam::Vec3::ZERO,
                projection_offset: glam::Vec3::ZERO,
                priority: i32::MAX / 2,
                bake: None,
                baked_lighting: String::new(),
                bake_request: 0,
                reflection_only: true,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_face_matches_cube_sampler() {
        let direction = |face: u32, s: f32, t: f32| -> glam::Vec3 {
            match face {
                0 => glam::Vec3::new(1.0, -t, -s),
                1 => glam::Vec3::new(-1.0, -t, s),
                2 => glam::Vec3::new(s, 1.0, t),
                3 => glam::Vec3::new(s, -1.0, -t),
                4 => glam::Vec3::new(s, -t, 1.0),
                _ => glam::Vec3::new(-s, -t, -1.0),
            }
            .normalize()
        };
        let eye = glam::Vec3::new(3.0, -2.0, 7.0);
        for face in 0..6 {
            let view_proj = cube_face_view_proj(eye, face);
            for (x, y) in [(0.0, 0.0), (0.5, -0.25), (-0.75, 0.6), (0.9, 0.9)] {
                let world = eye + direction(face, x, -y) * 10.0;
                let clip = view_proj * world.extend(1.0);
                let ndc = clip.truncate() / clip.w;
                assert!(
                    (ndc.x - x).abs() < 1e-4 && (ndc.y - y).abs() < 1e-4,
                    "face {face} put ({x}, {y}) at ({}, {})",
                    ndc.x,
                    ndc.y
                );
            }
        }
    }
}
