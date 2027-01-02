use std::cell::RefCell;

use glam::{Mat4, Vec3};

use crate::render::layout::{self, Shape};
use crate::render::shaders::Wgsl;
use crate::render::{Gfx, bind, buffers};

const SHADER: Wgsl = Wgsl::new(|| wgsl!("probe_dots"));
const MAX_DOTS: usize = 65_536;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DotsUniform {
    view_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    depth_map: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    eye: [f32; 4],
    sky: [f32; 4],
    steady: [f32; 4],
}

/// One ball. Must match `Dot` in `shaders/probe_dots.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Dot {
    corner: [f32; 4],
    rotation: [f32; 4],
    params: [u32; 4],
}

struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    instances: wgpu::Buffer,
    capacity: usize,
}

check_on_demand!(|gfx| {
    Pipeline::new(
        &gfx.device,
        gfx.config.format,
        crate::render::scene_sample_count(),
    );
});

impl Pipeline {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let shader = crate::render::builtin_shaders::module(
            device,
            "probe_dots",
            crate::render::scene_sampled_shader_for(SHADER.get(), samples),
        );
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probe_dots"),
            entries: &[
                layout::uniform(0, both),
                layout::depth_texture(1, wgpu::ShaderStages::FRAGMENT).multisampled(samples > 1),
                layout::texture(2, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::VERTEX).unfilterable(),
                layout::texture(4, wgpu::ShaderStages::FRAGMENT).cube_array(),
                layout::sampler(5, wgpu::ShaderStages::FRAGMENT),
                layout::storage(6, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("probe_dots"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("probe_dots"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_dot"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Dot>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x4,
                        1 => Float32x4,
                        2 => Uint32x4,
                    ],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_dot"),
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
        Self {
            pipeline,
            layout,
            uniform: buffers::uniform(
                device,
                "probe_dots",
                std::mem::size_of::<DotsUniform>() as u64,
            ),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("probe_dots"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            }),
            instances: instance_buffer(device, 0),
            capacity: 0,
        }
    }
}

fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe_dots"),
        size: (capacity.max(1) * std::mem::size_of::<Dot>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[derive(Default)]
pub(crate) struct ProbeDots {
    pipeline: RefCell<Option<Pipeline>>,
    volumes: RefCell<Vec<u64>>,
    reflection: RefCell<Vec<u64>>,
}

impl Gfx {
    pub fn set_probe_highlights(&self, volumes: Vec<u64>, reflection: Vec<u64>) {
        *self.probe_dots.volumes.borrow_mut() = volumes;
        *self.probe_dots.reflection.borrow_mut() = reflection;
    }

    fn probe_dot_instances(&self) -> Vec<Dot> {
        let mut dots = Vec::new();
        for id in self.probe_dots.volumes.borrow().iter() {
            let volumes = &self.probe_volumes;
            let entry = volumes
                .baking_entry(*id)
                .filter(|entry| entry.shown())
                .or_else(|| volumes.entry(*id).filter(|entry| entry.shown()));
            let Some(entry) = entry else {
                continue;
            };
            let volume = &entry.description;
            let radius = (volume.spacing().min_element() * 0.12).clamp(0.12, 1.5);
            let rotation = volume.rotation.to_array();
            for index in 0..volume.probe_count() {
                if dots.len() >= MAX_DOTS {
                    break;
                }
                let corner = volume.probe_corner(volume.probe_coordinate(index));
                let world = volume.position + volume.rotation * corner;
                dots.push(Dot {
                    corner: world.extend(radius).to_array(),
                    rotation,
                    params: [
                        crate::render::lighting::probes::slot_of(entry.first_row, index),
                        0,
                        0,
                        0,
                    ],
                });
            }
        }
        for id in self.probe_dots.reflection.borrow().iter() {
            if let Some((position, size, layer)) = self.reflection_probes.captured(*id) {
                dots.push(Dot {
                    corner: position
                        .extend((size.min_element() * 0.06).clamp(0.5, 3.0))
                        .to_array(),
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    params: [0, 1, layer as u32, 0],
                });
            }
        }
        dots
    }

    pub(crate) fn draw_probe_dots(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        view_projection: Mat4,
    ) {
        if self.secondary_view.get()
            || (self.probe_dots.volumes.borrow().is_empty()
                && self.probe_dots.reflection.borrow().is_empty())
        {
            return;
        }
        let dots = self.probe_dot_instances();
        if dots.is_empty() {
            return;
        }
        let mut slot = self.probe_dots.pipeline.borrow_mut();
        let pipeline = slot.get_or_insert_with(|| {
            Pipeline::new(
                &self.device,
                self.gui_surface_format,
                crate::render::scene_sample_count(),
            )
        });
        if dots.len() > pipeline.capacity {
            pipeline.capacity = dots.len().next_power_of_two();
            pipeline.instances = instance_buffer(&self.device, pipeline.capacity);
        }
        self.queue
            .write_buffer(&pipeline.instances, 0, bytemuck::cast_slice(&dots));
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
        let camera = self.frame_camera.get();
        let axis = |row: glam::Vec4| row.truncate().normalize_or(Vec3::X);
        self.queue.write_buffer(
            &pipeline.uniform,
            0,
            bytemuck::bytes_of(&DotsUniform {
                view_proj: view_projection.to_cols_array_2d(),
                viewport: shown,
                depth_map: [
                    scale[0],
                    scale[1],
                    drawn_x - x * scale[0],
                    drawn_y - y * scale[1],
                ],
                right: axis(view_projection.row(0)).extend(0.0).to_array(),
                up: axis(view_projection.row(1)).extend(0.0).to_array(),
                eye: [
                    camera.camera_pos[0],
                    camera.camera_pos[1],
                    camera.camera_pos[2],
                    camera.key_color[3].max(0.05),
                ],
                sky: [
                    camera.ambient[0] * (1.0 + camera.lighting_params[2]),
                    camera.ambient[1] * (1.0 + camera.lighting_params[2]),
                    camera.ambient[2] * (1.0 + camera.lighting_params[2]),
                    0.0,
                ],
                steady: [
                    f32::from(u8::from(self.temporal.steady_written.get())),
                    0.0,
                    0.0,
                    0.0,
                ],
            }),
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe_dots"),
            layout: &pipeline.layout,
            entries: &[
                bind::buffer(0, &pipeline.uniform),
                bind::view(1, self.scene_depth_view()),
                bind::view(2, &self.probe_volumes.atlas.irradiance_view),
                bind::view(3, &self.probe_volumes.atlas.data_view),
                bind::view(4, &self.reflection_probes.array_view),
                bind::sampler(5, &pipeline.sampler),
                bind::buffer(6, &self.temporal.held.steady),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("probe_dots_pass"),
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
            timestamp_writes: crate::render::gpu_scopes::render("probe_dots_pass"),
            ..Default::default()
        });
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        pass.set_scissor_rect(
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        );
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, Some(pipeline.instances.slice(..)));
        pass.draw(0..6, 0..dots.len() as u32);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shader_validates_at_both_sample_counts() {
        for samples in [1, 4] {
            let source = crate::render::scene_sampled_shader_for(super::SHADER.get(), samples);
            let module = naga::front::wgsl::parse_str(&source).expect("parses");
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .expect("validates");
        }
    }
}
