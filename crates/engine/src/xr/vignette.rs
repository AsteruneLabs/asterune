use glam::Vec2;

use crate::render::{bind, buffers, layout};

const SHADER: &str = r#"
struct Vignette {
    // centre (uv), aspect (width / height), strength
    centre_aspect_strength: vec4<f32>,
    // inner/outer radius (uv, at the shorter side), head collision fade
    radii: vec4<f32>,
};
@group(0) @binding(0) var<uniform> vignette: Vignette;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) index: u32) -> Out {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Out;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let centre = vignette.centre_aspect_strength.xy;
    let aspect = vignette.centre_aspect_strength.z;
    let strength = vignette.centre_aspect_strength.w;
    let offset = (in.uv - centre) * vec2<f32>(aspect, 1.0);
    let distance = length(offset);
    let dark = max(smoothstep(vignette.radii.x, vignette.radii.y, distance) * strength, vignette.radii.z);
    // Premultiplied black.
    return vec4<f32>(0.0, 0.0, 0.0, dark);
}
"#;

pub(crate) struct Vignette {
    pipeline: wgpu::RenderPipeline,
    bind_groups: [wgpu::BindGroup; 2],
    uniforms: [wgpu::Buffer; 2],
}

impl Vignette {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vr_vignette"),
            source: crate::render::builtin_shaders::wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vr_vignette"),
            entries: &[layout::uniform(0, wgpu::ShaderStages::FRAGMENT)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vr_vignette"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vr_vignette"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = |label| buffers::uniform(device, label, 32);
        let uniforms = [uniform("vr_vignette_left"), uniform("vr_vignette_right")];
        let bind_groups = std::array::from_fn(|eye| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vr_vignette"),
                layout: &layout,
                entries: &[bind::buffer(0, &uniforms[eye])],
            })
        });
        Self {
            pipeline,
            bind_groups,
            uniforms,
        }
    }

    pub(crate) fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        eye: usize,
        centre: Vec2,
        strength: f32,
        collision_fade: f32,
    ) {
        if strength <= 0.003 && collision_fade <= 0.003 {
            return;
        }
        let aspect = target.width() as f32 / target.height().max(1) as f32;
        let inner = 0.62 - 0.30 * strength;
        let outer = inner + 0.22;
        let uniform = self.uniforms[eye.min(1)].clone();
        queue.write_buffer(
            &uniform,
            0,
            bytemuck::cast_slice(&[
                centre.x,
                centre.y,
                aspect,
                strength.min(1.0),
                inner,
                outer,
                collision_fade.clamp(0.0, 1.0),
                0.0,
            ]),
        );
        let view = target.create_view(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                multiview_mask: None,
                label: Some("vr_vignette"),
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
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_groups[eye.min(1)], &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

pub fn optical_centre(fov: super::EyeFov) -> Vec2 {
    Vec2::new(
        -fov.left / (fov.right - fov.left),
        fov.up / (fov.up - fov.down),
    )
}

pub fn motion_strength(setting: f32, speed: f32, turn: f32) -> f32 {
    let moving = (speed / 14.0).clamp(0.0, 1.0);
    let turning = (turn.abs() / 1.6).clamp(0.0, 1.0);
    setting.clamp(0.0, 1.0) * moving.max(turning)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asymmetric_frustum_offsets_optical_center() {
        let symmetric = super::super::EyeFov::symmetric(1.5, 0.9);
        assert!((optical_centre(symmetric) - Vec2::splat(0.5)).length() < 1e-5);
        let left_eye = super::super::EyeFov {
            left: -1.4,
            right: 0.9,
            up: 1.4,
            down: -1.4,
        };
        assert!(optical_centre(left_eye).x > 0.55);
    }

    #[test]
    fn stationary_view_disables_vignette() {
        assert_eq!(motion_strength(1.0, 0.0, 0.0), 0.0);
        assert!(motion_strength(0.5, 16.0, 0.0) > 0.49);
        assert_eq!(motion_strength(0.0, 16.0, 3.0), 0.0, "off is off");
    }
}
