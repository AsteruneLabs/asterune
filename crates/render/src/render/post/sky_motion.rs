use bytemuck::{Pod, Zeroable};

use crate::render::depth::{DEPTH_CLEAR, DEPTH_FORMAT};
use crate::render::gfx::pipeline_cache;
use crate::render::post::temporal::MOTION_FORMAT;
use crate::render::{bind, buffers, layout};

const SHADER: &str = r#"
struct SkyMotion {
    // previous view-projection times the current one's inverse
    reprojection: mat4x4<f32>,
    // the world's rectangle in the target, in 0..1
    render: vec4<f32>,
    // xy: the motion target's size in pixels; z: the far plane's depth
    surface: vec4<f32>,
};
@group(0) @binding(0) var<uniform> sky: SkyMotion;

@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) @invariant vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, sky.surface.z, 1.0);
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = position.xy / sky.surface.xy;
    let local = (uv - sky.render.xy) / sky.render.zw;
    let ndc = vec2<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
    let previous = sky.reprojection * vec4<f32>(ndc, 0.0, 1.0);
    if previous.w <= 0.0 {
        return vec4<f32>(0.0);
    }
    let previous_ndc = previous.xy / previous.w;
    let previous_local = vec2<f32>(previous_ndc.x * 0.5 + 0.5, 0.5 - previous_ndc.y * 0.5);
    return vec4<f32>((local - previous_local) * sky.render.zw, 0.0, 0.0);
}
"#;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct SkyMotionUniforms {
    reprojection: [[f32; 4]; 4],
    render: [f32; 4],
    surface: [f32; 4],
}

pub(crate) struct SkyMotion {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl SkyMotion {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = crate::render::builtin_shaders::module(device, "sky_motion", SHADER);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky_motion"),
            entries: &[layout::uniform(
                0,
                wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            )],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky_motion"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky_motion"),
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
                    format: MOTION_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Equal),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let uniform = buffers::uniform(
            device,
            "sky_motion",
            std::mem::size_of::<SkyMotionUniforms>() as u64,
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky_motion"),
            layout: &layout,
            entries: &[bind::buffer(0, &uniform)],
        });
        Self {
            pipeline,
            uniform,
            bind_group,
        }
    }

    pub(crate) fn prepare(
        &self,
        queue: &wgpu::Queue,
        reprojection: glam::Mat4,
        render: [f32; 4],
        target: (u32, u32),
    ) {
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&SkyMotionUniforms {
                reprojection: reprojection.to_cols_array_2d(),
                render,
                surface: [target.0 as f32, target.1 as f32, DEPTH_CLEAR, 0.0],
            }),
        );
    }

    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shader_validates() {
        let module = naga::front::wgsl::parse_str(super::SHADER)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(super::SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }
}
