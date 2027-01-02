use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::mesh::Vertex;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER_OR_EQUAL};
use crate::render::geometry::mesh::GpuMesh;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::multisample::world_sample_count;
use crate::render::pipelines::opaque_color_targets;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::shaders::Wgsl;
use crate::render::uniforms::ModelUniforms;
use crate::render::world_variants::{DrawNeeds, PairOf};
use crate::render::{bind, buffers};

const IMPOSTOR_CAPTURE_SHADER: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("model_uniforms"),
        wgsl!("materials/common"),
        wgsl!("materials/table"),
        wgsl!("impostor_capture"),
    )
});

const IMPOSTOR_HALVE_SHADER: Wgsl = Wgsl::new(|| wgsl!("impostor_halve"));

pub(crate) const IMPOSTOR_VIEWS: u32 = 8;
const IMPOSTOR_CELL: u32 = 128;
const IMPOSTOR_MIPS: u32 = 4;
const IMPOSTOR_ATLAS_WIDTH: u32 = 4096;
const IMPOSTOR_ATLAS_FIRST_HEIGHT: u32 = 1024;
const IMPOSTOR_ATLAS_LAST_HEIGHT: u32 = 8192;
const IMPOSTOR_STRIPS: u32 = IMPOSTOR_ATLAS_WIDTH / (IMPOSTOR_CELL * IMPOSTOR_VIEWS);

const fn slots_in(height: u32) -> u32 {
    IMPOSTOR_STRIPS * (height / IMPOSTOR_CELL)
}

pub const ENTITY_IMPOSTOR_SLOTS: u32 = 16;
const IMPOSTOR_ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const IMPOSTOR_NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const IMPOSTOR_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const IMPOSTOR_VIEW_STRIDE: u64 = 256;
pub(in crate::render) const IMPOSTOR_CAPTURE_SAMPLES: u32 = 4;
const IMPOSTOR_DEPTH_REACH: f32 = 1.1;
const MATERIAL_TABLE_BINDING: u32 = 22;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ImpostorInstance {
    center_fade: [f32; 4],
    size_slot: [f32; 4],
}

impl ImpostorInstance {
    pub fn new(center: glam::Vec3, half_size: glam::Vec2, slot: u32, parts_share: f32) -> Self {
        Self {
            center_fade: center.extend(parts_share.clamp(0.0, 1.0)).to_array(),
            size_slot: [half_size.x, half_size.y, slot as f32, 0.0],
        }
    }

    pub fn turned(mut self, yaw: f32) -> Self {
        self.size_slot[3] = yaw;
        self
    }
}

pub fn impostor_extent(
    center: glam::Vec3,
    points: impl IntoIterator<Item = glam::Vec3>,
) -> glam::Vec2 {
    let mut extent = glam::Vec2::splat(0.05);
    for point in points {
        let offset = point - center;
        extent.x = extent.x.max(glam::Vec2::new(offset.x, offset.z).length());
        extent.y = extent.y.max(offset.y.abs());
    }
    extent
}

pub(crate) struct Impostors {
    capture_pipelines: [wgpu::RenderPipeline; IMPOSTOR_CAPTURE_SAMPLES as usize],
    capture_layout: wgpu::BindGroupLayout,
    views: wgpu::Buffer,
    samples_albedo: wgpu::TextureView,
    samples_normal: wgpu::TextureView,
    samples_depth: wgpu::TextureView,
    scratch_albedo: wgpu::Texture,
    scratch_normal: wgpu::Texture,
    halve_pipeline: wgpu::RenderPipeline,
    halve_bind_groups: Vec<wgpu::BindGroup>,
    albedo: wgpu::Texture,
    normal: wgpu::Texture,
    card_pipelines: [wgpu::RenderPipeline; 2],
    draw_bind_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    count: u32,
    height: u32,
    last_height: u32,
    bind_parts: BindParts,
}

struct BindParts {
    model_bgl: wgpu::BindGroupLayout,
    white: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    no_previous: wgpu::TextureView,
}

impl BindParts {
    fn bind(
        &self,
        device: &wgpu::Device,
        albedo: &wgpu::Texture,
        normal: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let albedo_view = albedo.create_view(&Default::default());
        let normal_view = normal.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor_atlas"),
            layout: &self.model_bgl,
            entries: &[
                bind::buffer(0, &self.uniforms),
                bind::view(1, &albedo_view),
                bind::sampler(2, &self.sampler),
                bind::view(3, &normal_view),
                bind::view(4, &self.white),
                bind::view(5, &self.white),
                bind::view(6, &self.no_previous),
            ],
        })
    }
}

fn atlas_texture(
    device: &wgpu::Device,
    label: &'static str,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: IMPOSTOR_ATLAS_WIDTH,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: IMPOSTOR_MIPS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn mip_view(texture: &wgpu::Texture, mip: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: mip,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

fn mip_copy(
    texture: &wgpu::Texture,
    mip: u32,
    (x, y): (u32, u32),
) -> wgpu::TexelCopyTextureInfo<'_> {
    wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: mip,
        origin: wgpu::Origin3d {
            x: x >> mip,
            y: y >> mip,
            z: 0,
        },
        aspect: wgpu::TextureAspect::All,
    }
}

impl Impostors {
    fn halve(&self, encoder: &mut wgpu::CommandEncoder) {
        for (mip, bind_group) in (1..).zip(&self.halve_bind_groups) {
            let (albedo, normal) = (
                mip_view(&self.scratch_albedo, mip),
                mip_view(&self.scratch_normal, mip),
            );
            let target = |view| {
                Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("impostor_halve"),
                color_attachments: &[target(&albedo), target(&normal)],
                timestamp_writes: crate::render::gpu_scopes::render("impostor_halve"),
                ..Default::default()
            });
            pass.set_pipeline(&self.halve_pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    pub fn new(
        device: &wgpu::Device,
        world_layout: &wgpu::PipelineLayout,
        world_shader: &wgpu::ShaderModule,
        model_bgl: &wgpu::BindGroupLayout,
        white: &wgpu::TextureView,
    ) -> Self {
        let texture = |label, (samples, mips), format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: IMPOSTOR_CELL * IMPOSTOR_VIEWS,
                    height: IMPOSTOR_CELL,
                    depth_or_array_layers: 1,
                },
                mip_level_count: mips,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let samples = |label, format| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
            texture(label, (IMPOSTOR_CAPTURE_SAMPLES, 1), format, usage)
                .create_view(&Default::default())
        };
        let samples_albedo = samples("impostor_samples_albedo", IMPOSTOR_ALBEDO_FORMAT);
        let samples_normal = samples("impostor_samples_normal", IMPOSTOR_NORMAL_FORMAT);
        let samples_depth = samples("impostor_samples_depth", IMPOSTOR_DEPTH_FORMAT);
        let scratch = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let scratch_albedo = texture(
            "impostor_scratch_albedo",
            (1, IMPOSTOR_MIPS),
            IMPOSTOR_ALBEDO_FORMAT,
            scratch,
        );
        let scratch_normal = texture(
            "impostor_scratch_normal",
            (1, IMPOSTOR_MIPS),
            IMPOSTOR_NORMAL_FORMAT,
            scratch,
        );
        let height = IMPOSTOR_ATLAS_FIRST_HEIGHT;
        let last_height = device
            .limits()
            .max_texture_dimension_2d
            .clamp(height, IMPOSTOR_ATLAS_LAST_HEIGHT);
        let albedo = atlas_texture(device, "impostor_albedo", height, IMPOSTOR_ALBEDO_FORMAT);
        let normal = atlas_texture(device, "impostor_normal", height, IMPOSTOR_NORMAL_FORMAT);

        let views = buffers::uniform(
            device,
            "impostor_views",
            IMPOSTOR_VIEW_STRIDE * u64::from(IMPOSTOR_VIEWS),
        );
        let capture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("impostor_capture_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX)
                    .dynamic_offset()
                    .min_size(wgpu::BufferSize::new(64)),
                layout::storage(MATERIAL_TABLE_BINDING, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let capture_shader = crate::render::builtin_shaders::module(
            device,
            "impostor_capture",
            IMPOSTOR_CAPTURE_SHADER,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("impostor_capture"),
            bind_group_layouts: &[Some(&capture_layout), Some(model_bgl)],
            immediate_size: 0,
        });
        let capture_pipelines = std::array::from_fn(|sample| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("impostor_capture"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &capture_shader,
                    entry_point: Some("vs_capture"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &Vertex::ATTRIBUTES,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &capture_shader,
                    entry_point: Some(if cfg!(target_vendor = "apple") {
                        "fs_capture_masked"
                    } else {
                        "fs_capture"
                    }),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[("CAPTURE_SAMPLE", sample as f64)],
                        ..Default::default()
                    },
                    targets: &[
                        Some(IMPOSTOR_ALBEDO_FORMAT.into()),
                        Some(IMPOSTOR_NORMAL_FORMAT.into()),
                    ],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: IMPOSTOR_DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: IMPOSTOR_CAPTURE_SAMPLES,
                    mask: 1 << sample,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        });

        let halve_shader =
            crate::render::builtin_shaders::module(device, "impostor_halve", IMPOSTOR_HALVE_SHADER);
        let halve_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("impostor_halve"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &halve_shader,
                entry_point: Some("vs_halve"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &halve_shader,
                entry_point: Some("fs_halve"),
                compilation_options: Default::default(),
                targets: &[
                    Some(IMPOSTOR_ALBEDO_FORMAT.into()),
                    Some(IMPOSTOR_NORMAL_FORMAT.into()),
                ],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let halve_layout = halve_pipeline.get_bind_group_layout(0);
        let halve_bind_groups = (0..IMPOSTOR_MIPS - 1)
            .map(|mip| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("impostor_halve"),
                    layout: &halve_layout,
                    entries: &[
                        bind::view(0, &mip_view(&scratch_albedo, mip)),
                        bind::view(1, &mip_view(&scratch_normal, mip)),
                    ],
                })
            })
            .collect();

        let card_pipelines = create_card_pipelines(device, world_layout, world_shader);
        let uniforms = ModelUniforms {
            model: glam::Mat4::IDENTITY.to_cols_array_2d(),
            previous_model: glam::Mat4::IDENTITY.to_cols_array_2d(),
            base_color: [1.0; 4],
            uv_scale: [1.0, 1.0],
            use_texture: 1,
            ..Zeroable::zeroed()
        };
        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("impostor_uniforms"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("impostor_atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let bind_parts = BindParts {
            model_bgl: model_bgl.clone(),
            white: white.clone(),
            uniforms: uniform_buffer,
            sampler,
            no_previous: crate::render::geometry::mesh::no_previous_positions(device),
        };
        let draw_bind_group = bind_parts.bind(device, &albedo, &normal);
        Self {
            capture_pipelines,
            capture_layout,
            views,
            samples_albedo,
            samples_normal,
            samples_depth,
            scratch_albedo,
            scratch_normal,
            halve_pipeline,
            halve_bind_groups,
            albedo,
            normal,
            card_pipelines,
            draw_bind_group,
            instances: Self::instance_buffer(device, 64),
            count: 0,
            height,
            last_height,
            bind_parts,
        }
    }

    pub(crate) fn slot_count(&self) -> u32 {
        slots_in(self.last_height)
    }

    fn instance_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("impostor_instances"),
            size: capacity * std::mem::size_of::<ImpostorInstance>() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn view_proj(center: glam::Vec3, extent: glam::Vec2, view: u32) -> glam::Mat4 {
        let turn = view as f32 * std::f32::consts::TAU / IMPOSTOR_VIEWS as f32;
        let toward = glam::Vec3::new(turn.sin(), 0.0, turn.cos());
        let distance = extent.x * IMPOSTOR_DEPTH_REACH;
        let look =
            glam::camera::rh::view::look_at_mat4(center + toward * distance, center, glam::Vec3::Y);
        let projection = glam::camera::rh::proj::directx::orthographic(
            -extent.x,
            extent.x,
            -extent.y,
            extent.y,
            0.0,
            distance * 2.0,
        );
        projection * look
    }
}

impl Gfx {
    pub fn impostor_slots(&self) -> u32 {
        self.impostors.slot_count()
    }

    pub fn make_impostor_room(&mut self, slot: u32) -> bool {
        let impostors = &mut self.impostors;
        if slot < slots_in(impostors.height) {
            return true;
        }
        if slot >= slots_in(impostors.last_height) {
            return false;
        }
        let mut height = impostors.height;
        while slot >= slots_in(height) {
            height = (height * 2).min(impostors.last_height);
        }
        let albedo = atlas_texture(
            &self.device,
            "impostor_albedo",
            height,
            IMPOSTOR_ALBEDO_FORMAT,
        );
        let normal = atlas_texture(
            &self.device,
            "impostor_normal",
            height,
            IMPOSTOR_NORMAL_FORMAT,
        );
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("impostor_atlas_grow"),
            });
        for (from, to) in [(&impostors.albedo, &albedo), (&impostors.normal, &normal)] {
            for mip in 0..IMPOSTOR_MIPS {
                encoder.copy_texture_to_texture(
                    mip_copy(from, mip, (0, 0)),
                    mip_copy(to, mip, (0, 0)),
                    wgpu::Extent3d {
                        width: IMPOSTOR_ATLAS_WIDTH >> mip,
                        height: impostors.height >> mip,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        self.queue.submit([encoder.finish()]);
        impostors.draw_bind_group = impostors.bind_parts.bind(&self.device, &albedo, &normal);
        impostors.albedo = albedo;
        impostors.normal = normal;
        impostors.height = height;
        true
    }

    pub fn capture_impostor(
        &self,
        slot: u32,
        meshes: &[&GpuMesh],
        center: glam::Vec3,
        extent: glam::Vec2,
    ) {
        let impostors = &self.impostors;
        if slot >= slots_in(impostors.height) {
            return;
        }
        let mut views = vec![0_u8; (IMPOSTOR_VIEW_STRIDE * u64::from(IMPOSTOR_VIEWS)) as usize];
        for view in 0..IMPOSTOR_VIEWS {
            let matrix = Impostors::view_proj(center, extent, view).to_cols_array();
            let start = (u64::from(view) * IMPOSTOR_VIEW_STRIDE) as usize;
            views[start..start + 64].copy_from_slice(bytemuck::cast_slice(&matrix));
        }
        self.queue.write_buffer(&impostors.views, 0, &views);
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("impostor_capture"),
            layout: &impostors.capture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &impostors.views,
                        offset: 0,
                        size: wgpu::BufferSize::new(64),
                    }),
                },
                bind::buffer(
                    MATERIAL_TABLE_BINDING,
                    &self.camera_resources.material_table_buf,
                ),
            ],
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("impostor_capture"),
            });
        {
            let albedo = mip_view(&impostors.scratch_albedo, 0);
            let normal = mip_view(&impostors.scratch_normal, 0);
            let resolved = |view, target| {
                Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view,
                    resolve_target: Some(target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Discard,
                    },
                })
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("impostor_capture"),
                color_attachments: &[
                    resolved(&impostors.samples_albedo, &albedo),
                    resolved(&impostors.samples_normal, &normal),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &impostors.samples_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("impostor_capture"),
                ..Default::default()
            });
            for view in 0..IMPOSTOR_VIEWS {
                let offset = (u64::from(view) * IMPOSTOR_VIEW_STRIDE) as u32;
                pass.set_viewport(
                    (view * IMPOSTOR_CELL) as f32,
                    0.0,
                    IMPOSTOR_CELL as f32,
                    IMPOSTOR_CELL as f32,
                    0.0,
                    1.0,
                );
                pass.set_bind_group(0, &bind_group, &[offset]);
                for mesh in meshes {
                    pass.set_bind_group(1, mesh.bind_group(), &[]);
                    pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                    pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    for pipeline in &impostors.capture_pipelines {
                        pass.set_pipeline(pipeline);
                        pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
                    }
                }
            }
        }
        impostors.halve(&mut encoder);
        let corner = (
            (slot % IMPOSTOR_STRIPS) * IMPOSTOR_CELL * IMPOSTOR_VIEWS,
            (slot / IMPOSTOR_STRIPS) * IMPOSTOR_CELL,
        );
        for (from, to) in [
            (&impostors.scratch_albedo, &impostors.albedo),
            (&impostors.scratch_normal, &impostors.normal),
        ] {
            for mip in 0..IMPOSTOR_MIPS {
                encoder.copy_texture_to_texture(
                    mip_copy(from, mip, (0, 0)),
                    mip_copy(to, mip, corner),
                    wgpu::Extent3d {
                        width: (IMPOSTOR_CELL * IMPOSTOR_VIEWS) >> mip,
                        height: IMPOSTOR_CELL >> mip,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        self.flush_model_updates();
        self.queue.submit([encoder.finish()]);
    }

    pub fn set_impostors(&mut self, instances: &[ImpostorInstance]) {
        let impostors = &mut self.impostors;
        impostors.count = instances.len() as u32;
        if instances.is_empty() {
            return;
        }
        let needed = std::mem::size_of_val(instances) as u64;
        if impostors.instances.size() < needed {
            let capacity = (instances.len() as u64).next_power_of_two();
            impostors.instances = Impostors::instance_buffer(&self.device, capacity);
        }
        self.queue
            .write_buffer(&impostors.instances, 0, bytemuck::cast_slice(instances));
    }

    pub(crate) fn draw_impostors<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        environment: usize,
    ) {
        let impostors = &self.impostors;
        let count = impostors.count;
        if count == 0 {
            return;
        }
        let [variant, _] = self.card_pipelines();
        pass.set_pipeline(&variant);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        pass.set_bind_group(1, &impostors.draw_bind_group, &[]);
        let size = u64::from(count) * std::mem::size_of::<ImpostorInstance>() as u64;
        pass.set_vertex_buffer(0, Some(impostors.instances.slice(..size)));
        pass.draw(0..4, 0..count);
    }
}

pub(crate) fn create_card_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> [wgpu::RenderPipeline; 2] {
    use crate::render::geometry::bundle::StaticInstance;
    [
        ("impostor_draw", std::mem::size_of::<ImpostorInstance>()),
        (
            "entity_impostor_draw",
            std::mem::size_of::<StaticInstance>(),
        ),
    ]
    .map(|(label, stride)| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_impostor"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: stride as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_impostor"),
                compilation_options: Default::default(),
                targets: &opaque_color_targets(HDR_FORMAT),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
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
    })
}

impl Gfx {
    fn card_pipelines(&self) -> [wgpu::RenderPipeline; 2] {
        let needs = DrawNeeds::of_meta([1, 0, 0, 0]);
        self.world_variants
            .pair(
                PairOf::Cards,
                self.world_variants.frame_key(),
                &needs,
                &self.material_rows.borrow(),
            )
            .unwrap_or_else(|| self.impostors.card_pipelines.clone())
    }

    pub(crate) fn draw_entity_impostors<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        environment: usize,
    ) {
        let Some(meshes) = self
            .entity_meshes
            .as_ref()
            .filter(|m| !m.is_empty() && m.has_impostors())
        else {
            return;
        };
        let [_, variant] = self.card_pipelines();
        pass.set_pipeline(&variant);
        pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
        pass.set_bind_group(1, &self.impostors.draw_bind_group, &[]);
        meshes.draw_impostors(pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::geometry::mesh::Geometry;

    #[test]
    fn impostor_atlas_layout_matches_shader() {
        let shader = wgsl!("world");
        assert!(shader.contains(&format!("const IMPOSTOR_STRIPS: u32 = {IMPOSTOR_STRIPS}u;")));
        assert!(shader.contains(&format!(
            "const IMPOSTOR_CELL_TEXELS: f32 = {IMPOSTOR_CELL}.0;"
        )));
        assert!(shader.contains(&format!("const IMPOSTOR_VIEWS: f32 = {IMPOSTOR_VIEWS}.0;")));
        assert!(shader.contains(&format!(
            "const IMPOSTOR_DEPTH_REACH: f32 = {IMPOSTOR_DEPTH_REACH};"
        )));
        assert!(shader.contains(&format!(
            "const IMPOSTOR_LAST_MIP: f32 = {}.0;",
            IMPOSTOR_MIPS - 1
        )));
        assert_eq!(slots_in(IMPOSTOR_ATLAS_FIRST_HEIGHT), 32);
        assert_eq!(slots_in(IMPOSTOR_ATLAS_LAST_HEIGHT), 256);
    }

    #[test]
    fn impostor_extent_contains_meshes() {
        let center = glam::Vec3::new(10.0, 5.0, 0.0);
        let extent = impostor_extent(
            center,
            [
                glam::Vec3::new(13.0, 5.0, 4.0),
                glam::Vec3::new(10.0, -2.0, 0.0),
            ],
        );
        assert!((extent.x - 5.0).abs() < 1e-4, "{extent}");
        assert!((extent.y - 7.0).abs() < 1e-4, "{extent}");
    }

    fn picture(gfx: &Gfx, slot: u32) -> Vec<[f32; 4]> {
        let row = IMPOSTOR_CELL * 4;
        let buffer = buffers::readback(
            &gfx.device,
            "impostor_picture",
            u64::from(row * IMPOSTOR_CELL),
        );
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &gfx.impostors.albedo,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: (slot % IMPOSTOR_STRIPS) * IMPOSTOR_CELL * IMPOSTOR_VIEWS,
                    y: (slot / IMPOSTOR_STRIPS) * IMPOSTOR_CELL,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: IMPOSTOR_CELL,
                height: IMPOSTOR_CELL,
                depth_or_array_layers: 1,
            },
        );
        gfx.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gfx.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap();
        let linear = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                [
                    linear(p[0]),
                    linear(p[1]),
                    linear(p[2]),
                    f32::from(p[3]) / 255.0,
                ]
            })
            .collect()
    }

    fn cube_picture(
        gfx: &Gfx,
        texture: Option<(&[u8], u32)>,
        dress: impl FnOnce(&mut GpuMesh),
    ) -> Vec<[f32; 4]> {
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let geometry = Geometry::new(gfx, &vertices, &indices);
        let mut mesh = GpuMesh::new(gfx, geometry, texture, [1.0; 4], [1.0, 1.0], false, 0);
        dress(&mut mesh);
        mesh.write_model(gfx, glam::Mat4::from_scale(glam::Vec3::splat(2.0)));
        gfx.capture_impostor(3, &[&mesh], glam::Vec3::ZERO, glam::Vec2::ONE);
        picture(gfx, 3)
    }

    #[test]
    fn impostor_preserves_cutouts() {
        let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
            return;
        };
        let size = 64u32;
        let texels: Vec<u8> = (0..size * size)
            .flat_map(|i| {
                if i % size < size / 2 {
                    [0, 255, 0, 255]
                } else {
                    [255, 0, 0, 0]
                }
            })
            .collect();
        let picture = cube_picture(&gfx, Some((&texels, size)), |mesh| {
            let mask = crate::render::SURFACE_APPEARANCE | (2 << 6) | (16_383 << 8);
            mesh.set_surface_maps(&gfx, None, None, None, None, mask);
        });
        let middle = (IMPOSTOR_CELL / 2 * IMPOSTOR_CELL) as usize;
        let row = &picture[middle..middle + IMPOSTOR_CELL as usize];
        let leaf = row.iter().filter(|p| p[3] > 0.99 && p[1] > 0.9).count();
        let gap = row.iter().filter(|p| p[3] < 0.01).count();
        assert!((60..=65).contains(&leaf), "{leaf} leaf texels");
        assert!((60..=65).contains(&gap), "{gap} empty texels");
    }

    #[test]
    fn soft_cutout_keeps_colour() {
        let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
            return;
        };
        let size = 64u32;
        let texels = [137, 137, 137, 64].repeat((size * size) as usize);
        let picture = cube_picture(&gfx, Some((&texels, size)), |mesh| {
            let mask = crate::render::SURFACE_APPEARANCE | (2 << 6) | (16_383 << 8);
            mesh.set_surface_maps(&gfx, None, None, None, None, mask);
        });
        let middle = IMPOSTOR_CELL / 4..IMPOSTOR_CELL * 3 / 4;
        let texels: Vec<[f32; 4]> = middle
            .clone()
            .flat_map(|y| {
                middle
                    .clone()
                    .map(move |x| (y * IMPOSTOR_CELL + x) as usize)
            })
            .map(|index| picture[index])
            .collect();
        let sum = |channel: usize| texels.iter().map(|p| p[channel]).sum::<f32>();
        let covered = sum(3) / texels.len() as f32;
        assert!((covered - 0.5).abs() < 0.1, "{covered} covered");
        let colour = sum(0) / sum(3);
        assert!((colour - 0.25).abs() < 0.03, "{colour} of the light");
    }

    #[test]
    fn impostor_uses_material_color() {
        let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
            return;
        };
        let middle = (IMPOSTOR_CELL / 2 * IMPOSTOR_CELL + IMPOSTOR_CELL / 2) as usize;
        let painted = |material: &str| {
            let id = asterune_core_types::enums::material_id(material).unwrap();
            cube_picture(&gfx, None, |mesh| mesh.set_material(id, ""))[middle]
        };
        let [red, green, blue, _] = painted("Plastic");
        assert!(red.min(green).min(blue) > 0.99, "white Plastic is white");
        let [red, _, blue, _] = painted("Bark");
        assert!(red > blue * 1.4, "white Bark is brown: {red} {blue}");
        let [red, green, blue, _] = painted("Grass");
        assert!(green > red && green > blue * 2.0, "white Grass is green");
    }

    #[test]
    fn impostor_capture_and_draw_validate() {
        let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let geometry = Geometry::new(&gfx, &vertices, &indices);
        let mesh = GpuMesh::new(
            &gfx,
            geometry,
            None,
            [0.2, 0.6, 0.2, 1.0],
            [1.0, 1.0],
            false,
            1,
        );
        mesh.write_model(&gfx, glam::Mat4::from_scale(glam::Vec3::new(2.0, 6.0, 2.0)));
        gfx.capture_impostor(3, &[&mesh], glam::Vec3::ZERO, glam::Vec2::new(1.5, 3.0));
        let far = gfx.impostor_slots() - 1;
        assert!(gfx.make_impostor_room(far));
        assert!(!gfx.make_impostor_room(gfx.impostor_slots()));
        gfx.capture_impostor(far, &[&mesh], glam::Vec3::ZERO, glam::Vec2::new(1.5, 3.0));
        gfx.set_impostors(&[
            ImpostorInstance::new(
                glam::Vec3::new(0.0, 0.0, -20.0),
                glam::Vec2::new(1.5, 3.0),
                3,
                0.0,
            ),
            ImpostorInstance::new(
                glam::Vec3::new(4.0, 0.0, -20.0),
                glam::Vec2::new(1.5, 3.0),
                far,
                0.0,
            )
            .turned(1.0),
        ]);
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(gfx.gpu_error_count(), 0);
    }
}
