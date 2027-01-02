use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use wgpu::util::DeviceExt as _;

use crate::render::Gfx;
use crate::render::layout;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowShape {
    pub radius: f32,
    pub edge_width: f32,
    pub edge_color: [f32; 4],
}

static TRANSPARENCY_WANTED: AtomicBool = AtomicBool::new(false);

pub fn set_window_transparency(wanted: bool) {
    TRANSPARENCY_WANTED.store(wanted, Ordering::Relaxed);
}

pub fn alpha_mode(supported: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    let premultiplied = wgpu::CompositeAlphaMode::PreMultiplied;
    if TRANSPARENCY_WANTED.load(Ordering::Relaxed) && supported.contains(&premultiplied) {
        premultiplied
    } else if supported.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        supported
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Opaque)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct EdgeUniform {
    size: [f32; 2],
    radius: f32,
    width: f32,
    color: [f32; 4],
}

struct Pipelines {
    edge: wgpu::RenderPipeline,
    mask: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    written: Cell<Option<EdgeUniform>>,
}

check_on_demand!(|gfx| drop(Pipelines::new(&gfx.device, gfx.config.format)));

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader =
            crate::render::builtin_shaders::module(device, "window_edge", wgsl!("window_edge"));
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("window_edge"),
            entries: &[layout::uniform(0, wgpu::ShaderStages::FRAGMENT)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("window_edge"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, blend: wgpu::BlendState, write_mask: wgpu::ColorWrites| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_edge"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let edge = pipeline(
            "fs_edge",
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            wgpu::ColorWrites::COLOR,
        );
        let mask = pipeline(
            "fs_mask",
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::SrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::Zero,
                    operation: wgpu::BlendOperation::Add,
                },
            },
            wgpu::ColorWrites::ALL,
        );
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("window_edge"),
            contents: bytemuck::bytes_of(&EdgeUniform {
                size: [1.0, 1.0],
                radius: 0.0,
                width: 0.0,
                color: [0.0; 4],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("window_edge"),
            layout: &bind_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            edge,
            mask,
            uniform,
            bind_group,
            written: Cell::new(None),
        }
    }
}

#[derive(Default)]
pub(crate) struct WindowEdgeLayer {
    shape: Cell<Option<WindowShape>>,
    changed: Cell<bool>,
    transparent: Cell<bool>,
    pipelines: RefCell<Option<Pipelines>>,
}

impl WindowEdgeLayer {
    pub(crate) fn new(alpha_mode: wgpu::CompositeAlphaMode) -> Self {
        Self {
            transparent: Cell::new(alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied),
            ..Self::default()
        }
    }

    pub(crate) fn set_shape(&self, shape: Option<WindowShape>) {
        if self.shape.replace(shape) != shape {
            self.changed.set(true);
        }
    }

    pub(crate) fn take_changed(&self) -> bool {
        self.changed.take()
    }

    pub(crate) fn is_transparent(&self) -> bool {
        self.transparent.get()
    }

    pub(crate) fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
        (width, height): (u32, u32),
        gui_surface_format: wgpu::TextureFormat,
    ) {
        let Some(shape) = self.shape.get() else {
            return;
        };
        let masked = self.transparent.get();
        let edged = shape.edge_width > 0.0 && shape.edge_color[3] > 0.0;
        if !(masked || edged) {
            return;
        }
        let mut slot = self.pipelines.borrow_mut();
        let pipelines = slot.get_or_insert_with(|| Pipelines::new(device, gui_surface_format));
        let uniform = EdgeUniform {
            size: [width.max(1) as f32, height.max(1) as f32],
            radius: if masked {
                shape.radius.max(0.0).min(width.min(height) as f32 * 0.5)
            } else {
                0.0
            },
            width: shape.edge_width,
            color: shape.edge_color,
        };
        if pipelines.written.replace(Some(uniform)) != Some(uniform) {
            queue.write_buffer(&pipelines.uniform, 0, bytemuck::bytes_of(&uniform));
        }
        let view = frame.create_view(&wgpu::TextureViewDescriptor {
            label: Some("window_edge_view"),
            format: Some(gui_surface_format),
            ..Default::default()
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("window_edge_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("window_edge_pass"),
            ..Default::default()
        });
        pass.set_bind_group(0, &pipelines.bind_group, &[]);
        if edged {
            pass.set_pipeline(&pipelines.edge);
            pass.draw(0..3, 0..1);
        }
        if masked {
            pass.set_pipeline(&pipelines.mask);
            pass.draw(0..3, 0..1);
        }
    }
}

impl Gfx {
    pub fn set_window_shape(&self, shape: Option<WindowShape>) {
        self.window_edge.shape.set(shape);
    }

    pub fn transparent_window(&self) -> bool {
        self.window_edge.transparent.get()
    }

    pub(crate) fn draw_window_edge(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
    ) {
        if self.secondary_view.get() {
            return;
        }
        self.window_edge.draw(
            &self.device,
            &self.queue,
            encoder,
            frame,
            self.frame_size(),
            self.gui_surface_format,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Geometry, GuiRenderData, ParticleBatcher};

    fn frame(gfx: &mut Gfx, particles: &ParticleBatcher) -> Vec<u8> {
        gfx.render(
            std::iter::empty(),
            None,
            particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::IDENTITY,
            crate::render::effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
        .expect("pixels")
    }

    #[test]
    fn hairline_and_round_corners() {
        const WIDTH: usize = 64;
        let Ok(mut gfx) = Gfx::new_offscreen(WIDTH as u32, 48) else {
            return;
        };
        gfx.set_temporal_accumulation(false);
        gfx.set_offscreen_readback(true);
        gfx.set_world_clear([0.02, 0.02, 0.02, 1.0]);
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
        let pixel = |pixels: &[u8], x: usize, y: usize| {
            let at = (y * WIDTH + x) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
        };

        let plain = frame(&mut gfx, &particles);
        gfx.set_window_shape(Some(WindowShape {
            radius: 10.0,
            edge_width: 1.0,
            edge_color: [1.0, 1.0, 1.0, 1.0],
        }));
        let edged = frame(&mut gfx, &particles);
        assert_eq!(
            pixel(&edged, 0, 24)[0],
            255,
            "a white hairline down the side"
        );
        assert_eq!(pixel(&edged, 32, 47)[1], 255, "and along the foot");
        assert_eq!(
            pixel(&edged, 32, 24),
            pixel(&plain, 32, 24),
            "and nothing inside"
        );
        assert_eq!(
            pixel(&edged, 0, 0)[0],
            255,
            "an opaque window keeps its corners square"
        );

        gfx.window_edge.transparent.set(true);
        let rounded = frame(&mut gfx, &particles);
        assert_eq!(
            pixel(&rounded, 0, 0),
            [0; 4],
            "a transparent window cuts its corner"
        );
        assert_eq!(pixel(&rounded, 63, 47), [0; 4], "every corner");
        assert_eq!(pixel(&rounded, 32, 24)[3], 255, "and is opaque inside");
        let arc = pixel(&rounded, 0, 6);
        assert!(
            arc[3] > 0 && arc[3] < 255,
            "with an antialiased arc between: {arc:?}"
        );
        assert!(
            arc[0] <= arc[3] && arc[1] <= arc[3],
            "premultiplied: {arc:?}"
        );
        assert!(
            arc[3].abs_diff(arc[0]) <= 1,
            "the white hairline is covered once at its outer arc: {arc:?}"
        );
    }
}
