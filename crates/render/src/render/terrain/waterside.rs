use std::cell::{Cell, RefCell};

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use wgpu::util::DeviceExt;

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

const SIDE: u32 = 512;
const ACROSS: f32 = 256.0;
const STRIDE: f32 = 16.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const CURRENT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// A block of a body of water. Must match `Block` in `shaders/waterside.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct SideBlock {
    pub place: [f32; 4],
    pub page: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Window(Vec3);

impl Window {
    pub(crate) fn round(eye: Vec3) -> Self {
        Self((eye / STRIDE).round() * STRIDE)
    }

    pub(crate) fn bounds(self) -> (Vec2, Vec2) {
        let middle = Vec2::new(self.0.x, self.0.z);
        (middle - ACROSS * 0.5, middle + ACROSS * 0.5)
    }

    fn uniform(self) -> [f32; 4] {
        [self.0.x, self.0.z, ACROSS, self.0.y]
    }
}

pub(crate) struct Waterside {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    pub(crate) view: wgpu::TextureView,
    pub(crate) current: wgpu::TextureView,
    pub(crate) window: wgpu::Buffer,
    shown: Cell<Option<(Window, u64)>>,
    pending: RefCell<Option<(Window, Vec<SideBlock>)>>,
}

impl Waterside {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("waterside"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::texture(2, wgpu::ShaderStages::FRAGMENT).unfilterable(),
            ],
        });
        let shader =
            crate::render::builtin_shaders::module(device, "waterside", wgsl!("waterside"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("waterside"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let highest = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("waterside"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SideBlock>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: Some(wgpu::BlendState {
                            color: highest,
                            alpha: highest,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: CURRENT_FORMAT,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let map = |label, format| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: SIDE,
                    height: SIDE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            texture.create_view(&Default::default())
        };
        Self {
            pipeline,
            layout,
            view: map("waterside", FORMAT),
            current: map("waterside_current", CURRENT_FORMAT),
            window: buffers::uniform(device, "waterside_window", 16),
            shown: Cell::new(None),
            pending: RefCell::new(None),
        }
    }

    pub(crate) fn ask(
        &self,
        eye: Vec3,
        version: u64,
        blocks: impl FnOnce(Window) -> Vec<SideBlock>,
    ) {
        let window = Window::round(eye);
        if self.shown.replace(Some((window, version))) != Some((window, version)) {
            self.pending.replace(Some((window, blocks(window))));
        }
    }

    pub(crate) fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pages: impl FnOnce() -> [wgpu::TextureView; 2],
    ) {
        let Some((window, blocks)) = self.pending.take() else {
            return;
        };
        if blocks.is_empty() {
            queue.write_buffer(&self.window, 0, bytemuck::bytes_of(&[0.0f32; 4]));
            return;
        }
        queue.write_buffer(&self.window, 0, bytemuck::bytes_of(&window.uniform()));
        let [heights, flow] = pages();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("waterside"),
            layout: &self.layout,
            entries: &[
                bind::buffer(0, &self.window),
                bind::view(1, &heights),
                bind::view(2, &flow),
            ],
        });
        let instances = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("waterside_blocks"),
            contents: bytemuck::cast_slice(&blocks),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let cleared = |view, [r, g, b]: [f64; 3]| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 0.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("waterside"),
            color_attachments: &[
                cleared(&self.view, [-1000.0, -1000.0, 0.0]),
                cleared(&self.current, [0.0, 0.0, 64.0]),
            ],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("waterside"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..4, 0..blocks.len() as u32);
    }
}
