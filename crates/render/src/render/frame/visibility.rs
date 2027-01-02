use wgpu::util::DeviceExt;

use crate::render::depth::{DEPTH_CLEAR, DEPTH_FORMAT};
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::multisample::world_sample_count;
use crate::render::{bind, layout};

const SHADER: &str = r#"
@group(0) @binding(0) var<uniform> projection: mat4x4<f32>;
@vertex fn vs(@location(0) tangent: vec2<f32>) -> @builtin(position) vec4<f32> {
    let clip = projection * vec4<f32>(tangent, -1.0, 1.0);
    // Reversed depth: one occludes every fragment behind the near plane.
    return vec4<f32>(clip.xy, clip.w, clip.w);
}

"#;

struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    projection: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

pub(crate) struct HiddenArea {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    eyes: [Option<Mesh>; 2],
}

check_on_demand!(|gfx| drop(HiddenArea::new(&gfx.device)));

impl HiddenArea {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("headset_hidden_area"),
            entries: &[layout::uniform(0, wgpu::ShaderStages::VERTEX)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("headset_hidden_area"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = crate::render::builtin_shaders::module(device, "headset_hidden_area", SHADER);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("headset_hidden_area"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 8,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                })],
            },
            fragment: None,
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: world_sample_count(),
                ..Default::default()
            },
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        Self {
            pipeline,
            layout,
            eyes: [None, None],
        }
    }
}

impl Gfx {
    pub fn set_hidden_area_mesh(&mut self, eye: usize, vertices: &[[f32; 2]], indices: &[u32]) {
        let hidden = self
            .hidden_area
            .get_or_insert_with(|| HiddenArea::new(&self.device));
        if vertices.is_empty() || indices.is_empty() {
            hidden.eyes[eye] = None;
            return;
        }
        let buffer = |label: &str, contents: &[u8], usage| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
        };
        let projection = buffer(
            "hidden_area_projection",
            bytemuck::cast_slice(&glam::Mat4::IDENTITY.to_cols_array()),
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("headset_hidden_area"),
            layout: &hidden.layout,
            entries: &[bind::buffer(0, &projection)],
        });
        hidden.eyes[eye] = Some(Mesh {
            vertices: buffer(
                "hidden_area_vertices",
                bytemuck::cast_slice(vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                "hidden_area_indices",
                bytemuck::cast_slice(indices),
                wgpu::BufferUsages::INDEX,
            ),
            count: indices.len() as u32,
            projection,
            bind_group,
        });
    }

    pub fn set_hidden_area_projection(&self, eye: usize, projection: glam::Mat4) {
        if let Some(mesh) = self
            .hidden_area
            .as_ref()
            .and_then(|area| area.eyes[eye].as_ref())
        {
            self.queue.write_buffer(
                &mesh.projection,
                0,
                bytemuck::cast_slice(&projection.to_cols_array()),
            );
        }
    }

    pub(crate) fn has_hidden_area(&self) -> bool {
        self.hidden_area
            .as_ref()
            .is_some_and(|area| area.eyes[usize::from(self.secondary_view.get())].is_some())
    }

    pub(super) fn draw_hidden_area(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(area) = &self.hidden_area else {
            return;
        };
        let Some(mesh) = &area.eyes[usize::from(self.secondary_view.get())] else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("headset_hidden_area"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.targets.world_depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: crate::render::gpu_scopes::render("headset_hidden_area"),
            ..Default::default()
        });
        self.apply_world_viewport(&mut pass);
        pass.set_pipeline(&area.pipeline);
        pass.set_bind_group(0, &mesh.bind_group, &[]);
        pass.set_vertex_buffer(0, Some(mesh.vertices.slice(..)));
        pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use bytemuck::Zeroable;

    use super::*;
    use crate::render::{
        CameraUniforms, Geometry, GpuMesh, GuiRenderData, ParticleBatcher, SkyUniforms,
    };

    #[test]
    fn hidden_area_occlusion_is_eye_local_and_removable() {
        let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
            return;
        };
        gfx.set_temporal_accumulation(false);
        gfx.set_offscreen_readback(true);
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::splat(8.0));
        let geometry = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(geometry.clone());
        let mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -6.0)),
        );
        let projection = crate::render::perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = projection.to_cols_array_2d();
        camera.projection = [0.1 / 99.9, 10.0 / 99.9, 1.0, 0.0];
        camera.ambient = [1.0; 4];
        camera.indoor_ambient = camera.ambient;
        camera.key_color = [0.0, 0.0, 0.0, 1.0];
        camera.fog_params = [1e6, 1e6, 0.0, 0.0];
        let draw = |gfx: &mut Gfx, secondary| {
            gfx.set_secondary_view(secondary);
            gfx.write_frame_uniforms(&camera, &SkyUniforms::default());
            gfx.render(
                std::iter::once(&mesh),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                projection,
                crate::render::effects::PostProcess::default(),
                None,
            )
            .unwrap()
            .unwrap()
        };
        for enabled in [false, true] {
            gfx.set_screen_space(enabled);
            gfx.set_hidden_area_mesh(
                0,
                &[[-1.0, -1.0], [0.0, -1.0], [0.0, 1.0], [-1.0, 1.0]],
                &[0, 1, 2, 0, 2, 3],
            );
            gfx.set_hidden_area_projection(0, glam::Mat4::IDENTITY);
            let left = draw(&mut gfx, false);
            let right = draw(&mut gfx, true);
            let pixel = |image: &[u8], x: usize| image[(32 * 64 + x) * 4];
            assert!(
                i32::from(pixel(&left, 16)) + 30 < i32::from(pixel(&left, 48)),
                "hidden half must reject world shading"
            );
            assert_eq!(
                pixel(&right, 16),
                pixel(&right, 48),
                "left mask must not occlude right eye"
            );
            gfx.set_hidden_area_mesh(0, &[], &[]);
            let removed = draw(&mut gfx, false);
            assert_eq!(
                pixel(&removed, 16),
                pixel(&right, 16),
                "runtime invalidation must remove old mask"
            );
        }
    }
}
