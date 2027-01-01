use glam::{Mat4, Quat, Vec2, Vec3};

use crate::render;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

const SEGMENTS: u32 = 48;

pub(crate) const PANEL_VERTEX: &str = r#"
struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) index: u32) -> Out {
    return panel_vertex(index);
}

fn panel_vertex(index: u32) -> Out {
    // Two triangles for each column of the panel.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let columns = panel.shape.w;
    let column = f32(index / 6u);
    let corner = corners[index % 6u];
    let uv = vec2<f32>((column + corner.x) / columns, corner.y);
    let width = panel.shape.x;
    let height = panel.shape.y;
    let radius = panel.shape.z;
    let across = (uv.x - 0.5) * width;
    var local = vec4<f32>(across, (0.5 - uv.y) * height, 0.0, 1.0);
    if (radius > 0.0) {
        // A slice of a cylinder round (0, y, radius): the edges come
        // towards the viewer.
        let angle = across / radius;
        local.x = radius * sin(angle);
        local.z = radius * (1.0 - cos(angle));
    }
    var out: Out;
    out.position = panel.view_proj * (panel.model * local);
    out.uv = uv;
    return out;
}
"#;

const SHADER: &str = r#"
struct Panel {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    // width, height, curve radius (0 flat), columns
    shape: vec4<f32>,
    // the target's size in pixels; z: drawn over everything (1)
    viewport: vec4<f32>,
};
@group(0) @binding(0) var<uniform> panel: Panel;
@group(0) @binding(1) var gui: texture_2d<f32>;
@group(0) @binding(2) var gui_sampler: sampler;
@group(0) @binding(3) var scene_depth: texture_depth_multisampled_2d;

@fragment
fn fs(in: Out, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (!front) {
        discard;
    }
    // Reversed depth: a larger value is nearer. Anything nearer than the
    // panel at this pixel hides it. (The scene may be drawn smaller than
    // the target it is shown on.)
    let depth_size = vec2<f32>(textureDimensions(scene_depth));
    let texel = vec2<i32>(in.position.xy * depth_size / panel.viewport.xy);
    let scene = textureLoad(scene_depth, clamp(texel, vec2<i32>(0), vec2<i32>(depth_size) - 1), 0);
    if (panel.viewport.z < 0.5 && scene > in.position.z * 1.0005) {
        discard;
    }
    return textureSample(gui, gui_sampler, in.uv);
}
"#;

fn overlay_shader() -> String {
    format!("{SHADER}{PANEL_VERTEX}")
}

#[derive(Clone, Copy, Debug)]
pub struct PanelPlacement {
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec2,
    pub radius: f32,
}

pub struct PanelPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

pub struct PanelImage {
    pub texture: wgpu::Texture,
    pub uniforms: [wgpu::Buffer; 2],
}

impl PanelImage {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, size: (u32, u32)) -> Self {
        let linear = format.remove_srgb_suffix();
        let uniform = |label| buffers::uniform(device, label, 192);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gui_world_image"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_levels(size),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[linear],
            texture_binding_view_dimension: None,
        });
        Self {
            texture,
            uniforms: [uniform("gui_world_left"), uniform("gui_world_right")],
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.texture.width(), self.texture.height())
    }
}

pub(crate) fn panel_sampler(label: &str) -> wgpu::SamplerDescriptor<'_> {
    wgpu::SamplerDescriptor {
        label: Some(label),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: 16,
        ..Default::default()
    }
}

pub(crate) fn mip_levels(size: (u32, u32)) -> u32 {
    32 - size.0.max(size.1).max(1).leading_zeros()
}

const MIP_SHADER: &str = r#"
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;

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

// One bilinear tap between four source texels averages the 2x2 block (the
// image is premultiplied, so a plain average is right). Odd sizes take
// three taps across, so no column or row is dropped.
@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(source));
    let texel = 1.0 / size;
    let odd = vec2<f32>(textureDimensions(source) % vec2<u32>(2u));
    if (odd.x + odd.y == 0.0) {
        return textureSampleLevel(source, source_sampler, in.uv, 0.0);
    }
    let reach = mix(vec2<f32>(0.0), texel * 0.5, odd);
    var total = vec4<f32>(0.0);
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            total += textureSampleLevel(source, source_sampler, in.uv + vec2<f32>(f32(x), f32(y)) * reach, 0.0);
        }
    }
    return total / 9.0;
}
"#;

pub struct PanelMips {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    format: wgpu::TextureFormat,
}

impl PanelMips {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let format = format.remove_srgb_suffix();
        let shader = crate::render::builtin_shaders::module(device, "panel_mips", MIP_SHADER);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("panel_mips"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("panel_mips"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("panel_mips"),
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
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("panel_mips"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
            format,
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) {
        let level = |mip| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("panel_mip"),
                format: Some(self.format),
                base_mip_level: mip,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        for mip in 1..texture.mip_level_count() {
            let source = level(mip - 1);
            let target = level(mip);
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("panel_mips"),
                layout: &self.layout,
                entries: &[bind::view(0, &source), bind::sampler(1, &self.sampler)],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                multiview_mask: None,
                label: Some("panel_mips"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::render::gpu_scopes::render("panel_mips"),
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

impl PanelPipeline {
    pub fn new(device: &wgpu::Device, frame_format: wgpu::TextureFormat, samples: u32) -> Self {
        let source = render::scene_sampled_shader_for(&overlay_shader(), samples);
        let shader = crate::render::builtin_shaders::module(device, "vr_panel", source);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vr_panel"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                layout::texture(1, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(2, wgpu::ShaderStages::FRAGMENT),
                layout::depth_texture(3, wgpu::ShaderStages::FRAGMENT).multisampled(samples > 1),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vr_panel"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let linear = frame_format.remove_srgb_suffix();
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vr_panel"),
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
                    format: linear,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                front_face: wgpu::FrontFace::Cw,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&panel_sampler("vr_panel"));
        Self {
            pipeline,
            layout,
            sampler,
        }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        image: &PanelImage,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        scene_depth: &wgpu::TextureView,
        eye: usize,
        view_projection: Mat4,
        placement: PanelPlacement,
        on_top: bool,
        viewport: Option<[f32; 4]>,
    ) {
        let model = Mat4::from_rotation_translation(placement.rotation, placement.position);
        let uniform = &image.uniforms[eye.min(1)];
        let mut bytes = [0.0f32; 40];
        bytes[..16].copy_from_slice(&view_projection.to_cols_array());
        bytes[16..32].copy_from_slice(&model.to_cols_array());
        bytes[32..36].copy_from_slice(&[
            placement.size.x,
            placement.size.y,
            placement.radius,
            if placement.radius > 0.0 {
                SEGMENTS as f32
            } else {
                1.0
            },
        ]);
        bytes[36..40].copy_from_slice(&[
            target_size.0 as f32,
            target_size.1 as f32,
            if on_top { 1.0 } else { 0.0 },
            0.0,
        ]);
        queue.write_buffer(uniform, 0, bytemuck::cast_slice(&bytes));
        let gui = image.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(image.texture.format().remove_srgb_suffix()),
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui_world"),
            layout: &self.layout,
            entries: &[
                bind::buffer(0, uniform),
                bind::view(1, &gui),
                bind::sampler(2, &self.sampler),
                bind::view(3, scene_depth),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            multiview_mask: None,
            label: Some("gui_world"),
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
            timestamp_writes: crate::render::gpu_scopes::render("gui_world"),
            occlusion_query_set: None,
        });
        if let Some([x, y, width, height]) = viewport {
            let (frame_width, frame_height) = (target_size.0 as f32, target_size.1 as f32);
            let left = x.clamp(0.0, frame_width);
            let top = y.clamp(0.0, frame_height);
            let right = (x + width).clamp(left, frame_width);
            let bottom = (y + height).clamp(top, frame_height);
            if right - left < 1.0 || bottom - top < 1.0 {
                return;
            }
            pass.set_viewport(x, y, width, height, 0.0, 1.0);
            pass.set_scissor_rect(
                left as u32,
                top as u32,
                (right - left) as u32,
                (bottom - top) as u32,
            );
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        let columns = if placement.radius > 0.0 { SEGMENTS } else { 1 };
        pass.draw(0..6 * columns, 0..1);
    }
}

#[cfg(feature = "xr")]
pub struct PanelDraw {
    pipeline: PanelPipeline,
    image: PanelImage,
    pub texture: wgpu::Texture,
}

#[cfg(feature = "xr")]
impl PanelDraw {
    pub fn new(
        device: &wgpu::Device,
        eye_format: wgpu::TextureFormat,
        samples: u32,
        size: (u32, u32),
    ) -> Self {
        let image = PanelImage::new(device, eye_format, size);
        Self {
            pipeline: PanelPipeline::new(device, eye_format, samples),
            texture: image.texture.clone(),
            image,
        }
    }

    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        scene_depth: &wgpu::TextureView,
        eye: usize,
        view_projection: Mat4,
        placement: PanelPlacement,
    ) {
        let view = target.create_view(&wgpu::TextureViewDescriptor {
            format: Some(target.format().remove_srgb_suffix()),
            ..Default::default()
        });
        self.pipeline.encode(
            device,
            queue,
            encoder,
            &self.image,
            &view,
            (target.width(), target.height()),
            scene_depth,
            eye,
            view_projection,
            placement,
            false,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn panel_shader_validates_at_every_sample_count() {
        for samples in [1, 4] {
            let source = crate::render::scene_sampled_shader_for(&super::overlay_shader(), samples);
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|error| panic!("{samples} samples: {error:?}"));
        }
    }
}
