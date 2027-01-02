use std::cell::RefCell;
use std::rc::Rc;

use asterune_runtime::devtools::ViewPass;
use glam::Mat4;

use crate::mesh::Vertex;
use crate::render::geometry::mesh::Geometry;
use crate::render::layout::{self, Shape};
use crate::render::shaders::Wgsl;
use crate::render::{Gfx, bind, buffers};

const SHADER: Wgsl = Wgsl::new(|| wgsl!("view_pass"));

#[derive(Clone)]
pub struct ViewPassMesh {
    pub geometry: Rc<Geometry>,
    pub model: Mat4,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PassUniform {
    view_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    depth_map: [f32; 4],
    color: [f32; 4],
}

#[derive(Clone)]
pub struct ViewPassGroup {
    pub geometry: Rc<Geometry>,
    pub buffer: wgpu::Buffer,
    pub instances: std::ops::Range<u64>,
    pub count: u32,
}

pub struct ViewPassFrame {
    pub pass: ViewPass,
    pub color: [f32; 4],
    pub meshes: Vec<ViewPassMesh>,
    pub groups: Vec<ViewPassGroup>,
}

impl ViewPassFrame {
    pub fn color_for(pass: ViewPass, view: u32) -> [f32; 4] {
        use asterune_runtime::devtools::VIEW_WIREFRAME;
        match (pass, view) {
            (ViewPass::Wireframe, VIEW_WIREFRAME) => [0.10, 0.12, 0.16, 0.9],
            (ViewPass::Wireframe, _) => [0.95, 0.95, 1.0, 0.35],
            (ViewPass::Overdraw, _) => [0.12, 0.05, 0.015, 1.0],
        }
    }
}

struct Pipelines {
    wire: Option<[wgpu::RenderPipeline; 2]>,
    overdraw: [wgpu::RenderPipeline; 2],
    blank: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
}

#[derive(Default)]
pub(crate) struct ViewPassState {
    pipelines: RefCell<Option<Pipelines>>,
    frame: RefCell<Option<ViewPassFrame>>,
}

check_on_demand!(|gfx| {
    Pipelines::new(
        &gfx.device,
        gfx.config.format,
        crate::render::scene_sample_count(),
        false,
    );
});

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32, lines: bool) -> Self {
        let shader = crate::render::builtin_shaders::module(
            device,
            "view_pass",
            crate::render::scene_sampled_shader_for(SHADER.get(), samples),
        );
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view_pass"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::depth_texture(1, wgpu::ShaderStages::FRAGMENT).multisampled(samples > 1),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("view_pass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline =
            |fragment: &str, mode: wgpu::PolygonMode, blend: wgpu::BlendState, stride: u64| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(fragment),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_view"),
                        compilation_options: Default::default(),
                        buffers: &[
                            Some(wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<Vertex>() as u64,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                            }),
                            Some(wgpu::VertexBufferLayout {
                                array_stride: stride,
                                step_mode: wgpu::VertexStepMode::Instance,
                                attributes: &wgpu::vertex_attr_array![
                                    1 => Float32x4,
                                    2 => Float32x4,
                                    3 => Float32x4,
                                    4 => Float32x4,
                                ],
                            }),
                        ],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fragment),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: Some(blend),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState {
                        cull_mode: None,
                        polygon_mode: mode,
                        ..Default::default()
                    },
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let blank = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("view_pass_blank"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_blank"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_blank"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let loose = std::mem::size_of::<[[f32; 4]; 4]>() as u64;
        let bundled = std::mem::size_of::<crate::render::geometry::bundle::StaticInstance>() as u64;
        Self {
            wire: lines.then(|| {
                [loose, bundled].map(|stride| {
                    pipeline(
                        "fs_wire",
                        wgpu::PolygonMode::Line,
                        wgpu::BlendState::ALPHA_BLENDING,
                        stride,
                    )
                })
            }),
            overdraw: [loose, bundled]
                .map(|stride| pipeline("fs_overdraw", wgpu::PolygonMode::Fill, additive, stride)),
            blank,
            layout,
            uniform: buffers::uniform(
                device,
                "view_pass",
                std::mem::size_of::<PassUniform>() as u64,
            ),
        }
    }
}

impl Gfx {
    pub fn supports_wireframe(&self) -> bool {
        self.device
            .features()
            .contains(wgpu::Features::POLYGON_MODE_LINE)
    }

    pub fn set_view_pass(&self, pass: Option<ViewPassFrame>) {
        *self.view_pass.frame.borrow_mut() = pass;
    }

    pub(crate) fn draw_view_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        view_projection: Mat4,
    ) {
        let frame = self.view_pass.frame.borrow();
        let Some(ViewPassFrame {
            pass,
            color,
            meshes,
            groups,
        }) = frame.as_ref()
        else {
            return;
        };
        if (meshes.is_empty() && groups.is_empty()) || self.secondary_view.get() {
            return;
        }
        let mut slot = self.view_pass.pipelines.borrow_mut();
        let pipelines = slot.get_or_insert_with(|| {
            Pipelines::new(
                &self.device,
                self.gui_surface_format,
                crate::render::scene_sample_count(),
                self.supports_wireframe(),
            )
        });
        if *pass == ViewPass::Wireframe && pipelines.wire.is_none() {
            return;
        }
        let pipelines = &*pipelines;
        let [loose, bundled] = match pass {
            ViewPass::Wireframe => pipelines.wire.as_ref().unwrap_or(&pipelines.overdraw),
            ViewPass::Overdraw => &pipelines.overdraw,
        };
        let (width, height) = self.frame_size();
        let shown @ [x, y, w, h] = self.display_rect();
        let left = x.clamp(0.0, width as f32);
        let top = y.clamp(0.0, height as f32);
        let right = (x + w).clamp(left, width as f32);
        let bottom = (y + h).clamp(top, height as f32);
        if right - left < 1.0 || bottom - top < 1.0 {
            return;
        }
        let [drawn_x, drawn_y, drawn_w, drawn_h] = self.world_rect();
        let scale = [drawn_w / w.max(1.0), drawn_h / h.max(1.0)];
        self.queue.write_buffer(
            &pipelines.uniform,
            0,
            bytemuck::bytes_of(&PassUniform {
                view_proj: view_projection.to_cols_array_2d(),
                viewport: shown,
                depth_map: [
                    scale[0],
                    scale[1],
                    drawn_x - x * scale[0],
                    drawn_y - y * scale[1],
                ],
                color: *color,
            }),
        );
        let instances: Vec<[[f32; 4]; 4]> = meshes
            .iter()
            .map(|mesh| mesh.model.to_cols_array_2d())
            .collect::<Vec<_>>();
        let instances = if instances.is_empty() {
            vec![[[0.0; 4]; 4]]
        } else {
            instances
        };
        let instance_buffer = wgpu::util::DeviceExt::create_buffer_init(
            &self.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("view_pass_instances"),
                contents: bytemuck::cast_slice(&instances),
                usage: wgpu::BufferUsages::VERTEX,
            },
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view_pass"),
            layout: &pipelines.layout,
            entries: &[
                bind::buffer(0, &pipelines.uniform),
                bind::view(1, self.scene_depth_view()),
            ],
        });
        let mut render = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("view_pass"),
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
            timestamp_writes: crate::render::gpu_scopes::render("view_pass"),
            ..Default::default()
        });
        render.set_viewport(x, y, w, h, 0.0, 1.0);
        render.set_scissor_rect(
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        );
        render.set_bind_group(0, &bind_group, &[]);
        if *pass == ViewPass::Overdraw {
            render.set_pipeline(&pipelines.blank);
            render.draw(0..3, 0..1);
        }
        render.set_pipeline(loose);
        render.set_vertex_buffer(1, Some(instance_buffer.slice(..)));
        for (index, mesh) in meshes.iter().enumerate() {
            let geometry = &mesh.geometry;
            if geometry.index_count == 0 {
                continue;
            }
            render.set_vertex_buffer(0, Some(geometry.vbuf.slice(..)));
            render.set_index_buffer(geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            let instance = index as u32;
            render.draw_indexed(0..geometry.index_count, 0, instance..instance + 1);
        }
        render.set_pipeline(bundled);
        for group in groups {
            if group.geometry.index_count == 0 || group.count == 0 {
                continue;
            }
            render.set_vertex_buffer(0, Some(group.geometry.vbuf.slice(..)));
            render.set_index_buffer(group.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            render.set_vertex_buffer(1, Some(group.buffer.slice(group.instances.clone())));
            render.draw_indexed(0..group.geometry.index_count, 0, 0..group.count);
        }
    }
}
