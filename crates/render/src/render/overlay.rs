use std::cell::{Cell, RefCell};

use glam::Mat4;

use crate::render::layout::{self, Shape};
use crate::render::shaders::Wgsl;
use crate::render::{Gfx, bind, buffers};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct OverlayVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

impl OverlayVertex {
    pub fn new(position: glam::Vec3, color: [f32; 4]) -> Self {
        Self {
            position: position.to_array(),
            color,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayGrid {
    pub eye: glam::Vec3,
    pub reach: f32,
    pub minor: [f32; 4],
    pub major: [f32; 4],
    pub axis_x: [f32; 4],
    pub axis_z: [f32; 4],
    pub hole: Option<([f32; 2], [f32; 2])>,
}

const SHADER: Wgsl = Wgsl::new(|| wgsl!("overlay"));
const GRID_SHADER: Wgsl = Wgsl::new(|| wgsl!("editor_grid"));

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LinesUniform {
    view_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    depth_map: [f32; 4],
    steady: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GridUniform {
    view_proj: [[f32; 4]; 4],
    inverse_view_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    depth_map: [f32; 4],
    eye: [f32; 4],
    minor: [f32; 4],
    major: [f32; 4],
    axis_x: [f32; 4],
    axis_z: [f32; 4],
    hole: [f32; 4],
    steady: [f32; 4],
}

impl GridUniform {
    fn new(
        grid: &OverlayGrid,
        view_projection: Mat4,
        viewport: [f32; 4],
        depth_map: [f32; 4],
    ) -> Self {
        let relative =
            view_projection.as_dmat4() * glam::DMat4::from_translation(grid.eye.as_dvec3());
        let ([min_x, min_z], [max_x, max_z]) = grid.hole.unwrap_or(([1.0, 1.0], [-1.0, -1.0]));
        Self {
            view_proj: relative.as_mat4().to_cols_array_2d(),
            inverse_view_proj: relative.inverse().as_mat4().to_cols_array_2d(),
            viewport,
            depth_map,
            eye: grid.eye.extend(grid.reach).to_array(),
            minor: grid.minor,
            major: grid.major,
            axis_x: grid.axis_x,
            axis_z: grid.axis_z,
            hole: [min_x, min_z, max_x, max_z],
            steady: [0.0; 4],
        }
    }
}

struct Pipelines {
    occluded: wgpu::RenderPipeline,
    unoccluded: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    grid_uniform: wgpu::Buffer,
    segments: wgpu::Buffer,
    capacity: usize,
    held: wgpu::Buffer,
    held_capacity: usize,
}

check_on_demand!(|gfx| {
    Pipelines::new(
        &gfx.device,
        gfx.config.format,
        crate::render::scene_sample_count(),
    );
});

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let shader = crate::render::builtin_shaders::module(
            device,
            "overlay_lines",
            crate::render::scene_sampled_shader_for(SHADER.get(), samples),
        );
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay_lines"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::depth_texture(1, wgpu::ShaderStages::FRAGMENT).multisampled(samples > 1),
                layout::storage(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("overlay_lines"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |fragment: &str, label: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_line"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 2 * std::mem::size_of::<OverlayVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x4,
                            2 => Float32x3,
                            3 => Float32x4,
                        ],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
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
            })
        };
        let grid_shader = crate::render::builtin_shaders::module(
            device,
            "overlay_grid",
            crate::render::scene_sampled_shader_for(GRID_SHADER.get(), samples),
        );
        let grid = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay_grid_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &grid_shader,
                entry_point: Some("vs_grid"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &grid_shader,
                entry_point: Some("fs_grid"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            occluded: pipeline("fs_line_occluded", "overlay_occluded_pipeline"),
            unoccluded: pipeline("fs_line", "overlay_unoccluded_pipeline"),
            grid,
            layout,
            uniform: buffers::uniform(
                device,
                "overlay_lines",
                std::mem::size_of::<LinesUniform>() as u64,
            ),
            grid_uniform: buffers::uniform(
                device,
                "overlay_grid",
                std::mem::size_of::<GridUniform>() as u64,
            ),
            segments: segment_buffer(device, 0),
            capacity: 0,
            held: segment_buffer(device, 0),
            held_capacity: 0,
        }
    }
}

fn segment_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("overlay_lines"),
        size: (capacity.max(1) * 2 * std::mem::size_of::<OverlayVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[derive(Default)]
pub(crate) struct OverlayLines {
    pipelines: RefCell<Option<Pipelines>>,
    occluded_count: Cell<u32>,
    unoccluded_count: Cell<u32>,
    grid: Cell<Option<OverlayGrid>>,
    held_key: Cell<Option<u64>>,
    held_counts: Cell<(u32, u32)>,
}

impl Gfx {
    fn overlay_pipelines(&self) -> std::cell::RefMut<'_, Pipelines> {
        std::cell::RefMut::map(self.overlay.pipelines.borrow_mut(), |slot| {
            slot.get_or_insert_with(|| {
                Pipelines::new(
                    &self.device,
                    self.gui_surface_format,
                    crate::render::scene_sample_count(),
                )
            })
        })
    }

    pub fn set_overlay_grid(&self, grid: Option<OverlayGrid>) {
        if grid.is_some() {
            drop(self.overlay_pipelines());
        }
        self.overlay.grid.set(grid);
    }

    pub fn set_overlay_lines(&self, occluded: &[OverlayVertex], unoccluded: &[OverlayVertex]) {
        let lines = &self.overlay;
        let (occluded, unoccluded) = (
            &occluded[..occluded.len() / 2 * 2],
            &unoccluded[..unoccluded.len() / 2 * 2],
        );
        lines.occluded_count.set((occluded.len() / 2) as u32);
        lines.unoccluded_count.set((unoccluded.len() / 2) as u32);
        let segments = (occluded.len() + unoccluded.len()) / 2;
        if segments == 0 {
            return;
        }
        let mut pipelines = self.overlay_pipelines();
        if segments > pipelines.capacity {
            pipelines.capacity = segments.next_power_of_two();
            pipelines.segments = segment_buffer(&self.device, pipelines.capacity);
        }
        let size = std::mem::size_of::<OverlayVertex>() as u64;
        self.queue
            .write_buffer(&pipelines.segments, 0, bytemuck::cast_slice(occluded));
        if !unoccluded.is_empty() {
            self.queue.write_buffer(
                &pipelines.segments,
                occluded.len() as u64 * size,
                bytemuck::cast_slice(unoccluded),
            );
        }
    }

    pub fn set_overlay_held_lines(
        &self,
        key: u64,
        lines: impl FnOnce() -> (Vec<OverlayVertex>, Vec<OverlayVertex>),
    ) {
        let overlay = &self.overlay;
        if overlay.held_key.get() == Some(key) {
            return;
        }
        overlay.held_key.set(Some(key));
        let (occluded, unoccluded) = lines();
        let (occluded, unoccluded) = (
            &occluded[..occluded.len() / 2 * 2],
            &unoccluded[..unoccluded.len() / 2 * 2],
        );
        overlay
            .held_counts
            .set(((occluded.len() / 2) as u32, (unoccluded.len() / 2) as u32));
        let segments = (occluded.len() + unoccluded.len()) / 2;
        if segments == 0 {
            return;
        }
        let mut pipelines = self.overlay_pipelines();
        if segments > pipelines.held_capacity {
            pipelines.held_capacity = segments.next_power_of_two();
            pipelines.held = segment_buffer(&self.device, pipelines.held_capacity);
        }
        let size = std::mem::size_of::<OverlayVertex>() as u64;
        self.queue
            .write_buffer(&pipelines.held, 0, bytemuck::cast_slice(occluded));
        if !unoccluded.is_empty() {
            self.queue.write_buffer(
                &pipelines.held,
                occluded.len() as u64 * size,
                bytemuck::cast_slice(unoccluded),
            );
        }
    }

    pub(crate) fn draw_overlay_lines(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        view_projection: Mat4,
    ) {
        let lines = &self.overlay;
        let (occluded, unoccluded) = (lines.occluded_count.get(), lines.unoccluded_count.get());
        let (held_occluded, held_unoccluded) = lines.held_counts.get();
        let grid = lines.grid.get();
        if (occluded + unoccluded + held_occluded + held_unoccluded == 0 && grid.is_none())
            || self.secondary_view.get()
        {
            return;
        }
        let slot = lines.pipelines.borrow();
        let Some(pipelines) = slot.as_ref() else {
            return;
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
        let depth_map = [
            scale[0],
            scale[1],
            drawn_x - x * scale[0],
            drawn_y - y * scale[1],
        ];
        let steady = [
            f32::from(u8::from(self.temporal.steady_written.get())),
            0.0,
            0.0,
            0.0,
        ];
        self.queue.write_buffer(
            &pipelines.uniform,
            0,
            bytemuck::bytes_of(&LinesUniform {
                view_proj: view_projection.to_cols_array_2d(),
                viewport: shown,
                depth_map,
                steady,
            }),
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay_lines"),
            layout: &pipelines.layout,
            entries: &[
                bind::buffer(0, &pipelines.uniform),
                bind::view(1, self.scene_depth_view()),
                bind::buffer(2, &self.temporal.held.steady),
            ],
        });
        let grid_bind_group = grid.map(|grid| {
            self.queue.write_buffer(
                &pipelines.grid_uniform,
                0,
                bytemuck::bytes_of(&GridUniform {
                    steady,
                    ..GridUniform::new(&grid, view_projection, shown, depth_map)
                }),
            );
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("overlay_grid"),
                layout: &pipelines.layout,
                entries: &[
                    bind::buffer(0, &pipelines.grid_uniform),
                    bind::view(1, self.scene_depth_view()),
                    bind::buffer(2, &self.temporal.held.steady),
                ],
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("overlay_lines_pass"),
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
            timestamp_writes: crate::render::gpu_scopes::render("overlay_lines_pass"),
            ..Default::default()
        });
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        pass.set_scissor_rect(
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        );
        if let Some(grid_bind_group) = &grid_bind_group {
            pass.set_pipeline(&pipelines.grid);
            pass.set_bind_group(0, grid_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        pass.set_bind_group(0, &bind_group, &[]);
        for (buffer, occluded, unoccluded) in [
            (&pipelines.held, held_occluded, held_unoccluded),
            (&pipelines.segments, occluded, unoccluded),
        ] {
            if occluded + unoccluded == 0 {
                continue;
            }
            pass.set_vertex_buffer(0, Some(buffer.slice(..)));
            if occluded > 0 {
                pass.set_pipeline(&pipelines.occluded);
                pass.draw(0..6, 0..occluded);
            }
            if unoccluded > 0 {
                pass.set_pipeline(&pipelines.unoccluded);
                pass.draw(0..6, occluded..occluded + unoccluded);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(samples: u32) {
        let source = crate::render::scene_sampled_shader_for(GRID_SHADER.get(), samples);
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{samples} samples: {error:?}"));
    }

    #[test]
    fn grid_shader_validates_at_every_sample_count() {
        validate(1);
        validate(4);
    }

    fn shader_ground(uniform: &GridUniform, ndc: glam::Vec2) -> glam::Vec2 {
        let inverse = Mat4::from_cols_array_2d(&uniform.inverse_view_proj);
        let unproject = |depth: f32| inverse.project_point3(ndc.extend(depth));
        let (start, through) = (unproject(1.0), unproject(0.5));
        let ray = through - start;
        let eye = glam::Vec3::from_slice(&uniform.eye[..3]);
        let along = -(eye.y + start.y) / ray.y;
        glam::Vec2::new(eye.x, eye.z)
            + glam::Vec2::new(start.x, start.z)
            + glam::Vec2::new(ray.x, ray.z) * along
    }

    #[test]
    fn distant_camera_preserves_grid_floor_accuracy() {
        let eye = glam::DVec3::new(95_094.0, 21_579.0, -6_849.0);
        let focus = glam::DVec3::new(63_734.0, 0.0, -38_209.0);
        let view_projection =
            glam::dcamera::rh::proj::directx::perspective_infinite_reverse(1.2, 16.0 / 9.0, 0.1)
                * glam::dcamera::rh::view::look_at_mat4(eye, focus, glam::DVec3::Y);
        let grid = OverlayGrid {
            eye: eye.as_vec3(),
            reach: 1.0e6,
            minor: [0.0; 4],
            major: [0.0; 4],
            axis_x: [0.0; 4],
            axis_z: [0.0; 4],
            hole: None,
        };
        let uniform = GridUniform::new(&grid, view_projection.as_mat4(), [0.0; 4], [0.0; 4]);
        let exact_inverse = view_projection.inverse();
        for ndc in [
            glam::DVec2::new(0.0, 0.0),
            glam::DVec2::new(-0.7, -0.4),
            glam::DVec2::new(0.6, -0.9),
            glam::DVec2::new(0.31, 0.05),
        ] {
            let start = exact_inverse.project_point3(ndc.extend(1.0));
            let ray = exact_inverse.project_point3(ndc.extend(0.5)) - start;
            let exact = start + ray * (-start.y / ray.y);
            let found = shader_ground(&uniform, ndc.as_vec2());
            let error = found
                .as_dvec2()
                .distance(glam::DVec2::new(exact.x, exact.z));
            let distance = exact.distance(eye);
            assert!(
                error < distance * 1e-4,
                "at {ndc:?} the floor is {error} m off, {distance} m out"
            );
        }
    }

    #[test]
    fn absent_grid_hole_uses_inverted_bounds() {
        let grid = OverlayGrid {
            eye: glam::Vec3::new(0.0, 10.0, 0.0),
            reach: 400.0,
            minor: [0.0; 4],
            major: [0.0; 4],
            axis_x: [0.0; 4],
            axis_z: [0.0; 4],
            hole: None,
        };
        let uniform = GridUniform::new(&grid, Mat4::IDENTITY, [0.0; 4], [0.0; 4]);
        assert!(uniform.hole[0] > uniform.hole[2] && uniform.hole[1] > uniform.hole[3]);
        assert_eq!(uniform.eye, [0.0, 10.0, 0.0, 400.0]);
        let holed = GridUniform::new(
            &OverlayGrid {
                hole: Some(([-4.0, -2.0], [8.0, 6.0])),
                ..grid
            },
            Mat4::IDENTITY,
            [0.0; 4],
            [0.0; 4],
        );
        assert_eq!(holed.hole, [-4.0, -2.0, 8.0, 6.0]);
    }
}
