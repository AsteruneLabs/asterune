use std::cell::{Cell, RefCell};

use wgpu::util::DeviceExt as _;

use crate::render::Gfx;
use crate::render::layout;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GizmoVertex {
    pub position: [f32; 2],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    size: [f32; 2],
    offset: [f32; 2],
}

struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    capacity: usize,
}

check_on_demand!(|gfx| drop(Pipeline::new(&gfx.device, gfx.config.format, 1)));

impl Pipeline {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, capacity: usize) -> Self {
        let shader =
            crate::render::builtin_shaders::module(device, "editor_gizmo", wgsl!("editor_gizmo"));
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("editor_gizmo"),
            entries: &[layout::uniform(0, wgpu::ShaderStages::VERTEX)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("editor_gizmo"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("editor_gizmo"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_gizmo"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GizmoVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_gizmo"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("editor_gizmo_frame"),
            contents: bytemuck::bytes_of(&FrameUniform {
                size: [1.0, 1.0],
                offset: [0.0, 0.0],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("editor_gizmo"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            uniform,
            bind_group,
            vertices: vertex_buffer(device, capacity),
            capacity,
        }
    }
}

fn vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("editor_gizmo_vertices"),
        size: (capacity * std::mem::size_of::<GizmoVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[derive(Default)]
pub(crate) struct EditorGizmoLayer {
    pipeline: RefCell<Option<Pipeline>>,
    count: Cell<u32>,
}

impl Gfx {
    pub fn set_editor_gizmo(&self, vertices: &[GizmoVertex]) {
        let layer = &self.editor_gizmo;
        let count = vertices.len() / 3 * 3;
        layer.count.set(count as u32);
        if count == 0 {
            return;
        }
        let mut slot = layer.pipeline.borrow_mut();
        let pipeline = slot.get_or_insert_with(|| {
            Pipeline::new(
                &self.device,
                self.gui_surface_format,
                count.next_power_of_two(),
            )
        });
        if count > pipeline.capacity {
            pipeline.capacity = count.next_power_of_two();
            pipeline.vertices = vertex_buffer(&self.device, pipeline.capacity);
        }
        self.queue.write_buffer(
            &pipeline.vertices,
            0,
            bytemuck::cast_slice(&vertices[..count]),
        );
    }

    pub(crate) fn draw_editor_gizmo(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
    ) {
        let layer = &self.editor_gizmo;
        let count = layer.count.get();
        if count == 0 || self.secondary_view.get() {
            return;
        }
        let slot = layer.pipeline.borrow();
        let Some(pipeline) = slot.as_ref() else {
            return;
        };
        let (width, height) = self.frame_size();
        let [x, y, w, h] =
            self.world_viewport
                .get()
                .unwrap_or([0.0, 0.0, width as f32, height as f32]);
        let left = x.clamp(0.0, width as f32);
        let top = y.clamp(0.0, height as f32);
        let right = (x + w).clamp(left, width as f32);
        let bottom = (y + h).clamp(top, height as f32);
        if right - left < 1.0 || bottom - top < 1.0 {
            return;
        }
        self.queue.write_buffer(
            &pipeline.uniform,
            0,
            bytemuck::bytes_of(&FrameUniform {
                size: [width.max(1) as f32, height.max(1) as f32],
                offset: [x, y],
            }),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("editor_gizmo_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("editor_gizmo_pass"),
            ..Default::default()
        });
        pass.set_scissor_rect(
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        );
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &pipeline.bind_group, &[]);
        pass.set_vertex_buffer(0, Some(pipeline.vertices.slice(..)));
        pass.draw(0..count, 0..1);
    }
}
