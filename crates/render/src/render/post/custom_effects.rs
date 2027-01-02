use std::cell::RefCell;
use std::collections::HashMap;

use asterune_runtime::shaders;

use crate::render::layout::{self, Shape};
use crate::render::materials::surface_shaders;
use crate::render::{bind, buffers};

const PARAMETERS: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct CustomEffectSpec {
    pub source: String,
    pub params: Vec<[f32; 4]>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EffectUniform {
    params: [[f32; 4]; PARAMETERS],
    resolution: [f32; 4],
    time: [f32; 4],
}

const TEMPLATE_HEAD: &str = r#"
struct EffectUniforms {
    params: array<vec4<f32>, 16>,
    resolution: vec4<f32>,
    time: vec4<f32>,
}

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var scene_depth: texture_2d<f32>;
@group(0) @binding(3) var<uniform> effect_data: EffectUniforms;

/// Parameter slot `index` (0 to 15): `ShaderEffect:SetParameter`.
fn param(index: u32) -> vec4<f32> {
    return effect_data.params[min(index, 15u)];
}

/// Seconds since the engine started.
fn time() -> f32 {
    return effect_data.time.x;
}

/// The picture's size in pixels.
fn resolution() -> vec2<f32> {
    return effect_data.resolution.xy;
}

fn sample_color(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(scene_color, scene_sampler, uv, 0.0);
}

/// The scene's depth there (1 nearest, 0 at infinity), or 0 when the frame
/// has none.
fn sample_depth(uv: vec2<f32>) -> f32 {
    if effect_data.time.y < 0.5 {
        return 0.0;
    }
    let size = vec2<i32>(textureDimensions(scene_depth));
    let texel = clamp(vec2<i32>(uv * vec2<f32>(size)), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(scene_depth, texel, 0).r;
}

/// Metres from the camera to what is drawn there (very far for the sky).
fn linear_depth(uv: vec2<f32>) -> f32 {
    let depth = sample_depth(uv);
    if depth <= 0.0 {
        return 1.0e9;
    }
    return effect_data.time.z / depth;
}
"#;

const TEMPLATE_TAIL: &str = r#"
struct EffectOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn effect_vs(@builtin(vertex_index) index: u32) -> EffectOut {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0), vec2<f32>(-1.0, 1.0));
    var out: EffectOut;
    out.position = vec4<f32>(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    return out;
}

@fragment
fn effect_fs(in: EffectOut) -> @location(0) vec4<f32> {
    return effect(in.uv, sample_color(in.uv));
}
"#;

pub(crate) fn wrap(source: &str) -> String {
    format!("{TEMPLATE_HEAD}\n{source}\n{TEMPLATE_TAIL}")
}

pub(crate) fn reads_depth(source: &str) -> bool {
    source.contains("sample_depth")
        || source.contains("linear_depth")
        || source.contains("scene_depth")
}

pub(crate) fn validate(source: &str) -> Result<(), String> {
    surface_shaders::refuse_declarations(source, "a ShaderEffect")?;
    let full = wrap(source);
    let module =
        naga::front::wgsl::parse_str(&full).map_err(|error| error.emit_to_string(&full))?;
    if !module
        .functions
        .iter()
        .any(|(_, function)| function.name.as_deref() == Some("effect"))
    {
        return Err(
            "a ShaderEffect defines fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32>".into(),
        );
    }
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| error.emit_to_string(&full))?;
    Ok(())
}

pub(crate) struct CustomEffects {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    no_depth: wgpu::TextureView,
    pipelines: HashMap<u64, Option<wgpu::RenderPipeline>>,
    uniforms: Vec<wgpu::Buffer>,
    active: RefCell<Vec<(u64, [[f32; 4]; PARAMETERS])>>,
    wants_depth: bool,
    near: f32,
    started: asterune_platform::time::Instant,
}

check_on_demand!(|gfx| {
    let source =
        "fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return color * param(0u); }";
    CustomEffects::new(&gfx.device, gfx.config.format).build(&gfx.device, source);
});

impl CustomEffects {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("custom_effect_layout"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::texture(2, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::uniform(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("custom_effect_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("custom_effect_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let no_depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("custom_effect_no_depth"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        Self {
            format,
            layout,
            pipeline_layout,
            sampler,
            no_depth,
            pipelines: HashMap::new(),
            uniforms: Vec::new(),
            active: RefCell::new(Vec::new()),
            wants_depth: false,
            near: 0.05,
            started: asterune_platform::time::Instant::now(),
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.active.borrow().len()
    }

    pub(crate) fn wants_depth(&self) -> bool {
        self.wants_depth && self.count() > 0
    }

    pub(crate) fn set(&mut self, device: &wgpu::Device, specs: &[CustomEffectSpec], near: f32) {
        self.near = near;
        self.wants_depth = specs.iter().any(|spec| reads_depth(&spec.source));
        if self.pipelines.len() > 256 {
            let live: std::collections::HashSet<_> = specs
                .iter()
                .map(|spec| shaders::source_hash(&spec.source))
                .collect();
            self.pipelines.retain(|hash, _| live.contains(hash));
        }
        let mut active = Vec::with_capacity(specs.len());
        for spec in specs {
            let hash = shaders::source_hash(&spec.source);
            if !self.pipelines.contains_key(&hash) {
                let built = match validate(&spec.source) {
                    Ok(()) => {
                        crate::render::shader_reports::report(&spec.source, None);
                        Some(self.build(device, &spec.source))
                    }
                    Err(error) => {
                        crate::render::shader_reports::report(&spec.source, Some(error));
                        None
                    }
                };
                self.pipelines.insert(hash, built);
            }
            if matches!(self.pipelines.get(&hash), Some(Some(_))) {
                let mut params = [[0.0; 4]; PARAMETERS];
                for (slot, value) in params.iter_mut().zip(&spec.params) {
                    *slot = *value;
                }
                active.push((hash, params));
            }
        }
        while self.uniforms.len() < active.len() {
            self.uniforms.push(buffers::uniform(
                device,
                "custom_effect_uniform",
                std::mem::size_of::<EffectUniform>() as u64,
            ));
        }
        *self.active.borrow_mut() = active;
    }

    fn build(&self, device: &wgpu::Device, source: &str) -> wgpu::RenderPipeline {
        let shader = device.create_shader_module(crate::render::builtin_shaders::for_browsers(
            wgpu::ShaderModuleDescriptor {
                label: Some("custom_effect_shader"),
                source: crate::render::builtin_shaders::wgsl(wrap(source).into()),
            },
        ));
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("custom_effect_pipeline"),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("effect_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("effect_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    pub(crate) fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        index: usize,
        source: &wgpu::TextureView,
        target: &wgpu::TextureView,
        depth: Option<&wgpu::TextureView>,
        size: (u32, u32),
    ) {
        let active = self.active.borrow();
        let Some((hash, params)) = active.get(index) else {
            return;
        };
        let Some(Some(pipeline)) = self.pipelines.get(hash) else {
            return;
        };
        let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let uniform = EffectUniform {
            params: *params,
            resolution: [width, height, 1.0 / width, 1.0 / height],
            time: [
                self.started.elapsed().as_secs_f32(),
                if depth.is_some() { 1.0 } else { 0.0 },
                self.near,
                0.0,
            ],
        };
        queue.write_buffer(&self.uniforms[index], 0, bytemuck::bytes_of(&uniform));
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("custom_effect_bind_group"),
            layout: &self.layout,
            entries: &[
                bind::view(0, source),
                bind::sampler(1, &self.sampler),
                bind::view(2, depth.unwrap_or(&self.no_depth)),
                bind::buffer(3, &self.uniforms[index]),
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("custom_effect_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::render::gpu_scopes::render("custom_effect_pass"),
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_validated_against_template() {
        assert!(validate("fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return color * param(0u) * time(); }").is_ok());
        assert!(validate("fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return vec4<f32>(linear_depth(uv)); }").is_ok());
        let error =
            validate("fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return colour; }")
                .unwrap_err();
        assert!(error.contains("colour"), "{error}");
        assert!(
            validate("fn other() {}").is_err(),
            "an effect function is required"
        );
        assert!(reads_depth("linear_depth(uv)") && !reads_depth("return color;"));
    }

    #[test]
    fn effect_modifies_final_frame() {
        use bytemuck::Zeroable;

        use crate::render::gui::GuiRenderData;
        use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
        use crate::render::{Geometry, Gfx, ParticleBatcher, effects, perspective_reverse_z};

        let Ok(mut gfx) = Gfx::new_offscreen(32, 32) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube);
        let view_projection = perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_projection.to_cols_array_2d();
        let frame = |gfx: &mut Gfx| {
            gfx.write_frame_uniforms(
                &camera,
                &SkyUniforms {
                    ndc_to_ray: sky_ray_matrix(view_projection),
                    ..Default::default()
                },
            );
            gfx.offscreen_readback.set(true);
            gfx.render(
                std::iter::empty(),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_projection,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels")
        };
        let source = "fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return vec4<f32>(param(0u).xyz, 1.0); }";
        let red = CustomEffectSpec {
            source: source.to_owned(),
            params: vec![[1.0, 0.0, 0.0, 0.0]],
        };
        gfx.set_custom_effects(std::slice::from_ref(&red), 0.05);
        assert_eq!(
            crate::render::shader_reports::compile_result(source),
            Some(None)
        );
        let pixels = frame(&mut gfx);
        let centre = ((16 * 32 + 16) * 4) as usize;
        let (r, g, b) = (pixels[centre], pixels[centre + 1], pixels[centre + 2]);
        assert!(
            (r > 240 && g < 16 && b < 16) || (b > 240 && g < 16 && r < 16),
            "{:?}",
            &pixels[centre..centre + 4]
        );
        {
            let mut effects = gfx.custom_effects.borrow_mut();
            let effects = effects.as_mut().unwrap();
            for hash in 0..257 {
                effects.pipelines.entry(hash).or_insert(None);
            }
        }
        let pass_through = CustomEffectSpec {
            source: "fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return color; }"
                .to_owned(),
            params: Vec::new(),
        };
        gfx.set_custom_effects(&[red.clone(), pass_through], 0.05);
        let pixels = frame(&mut gfx);
        let (r, g, b) = (pixels[centre], pixels[centre + 1], pixels[centre + 2]);
        assert!(
            (r > 240 && g < 16 && b < 16) || (b > 240 && g < 16 && r < 16),
            "cache eviction must preserve every active effect: {:?}",
            &pixels[centre..centre + 4]
        );
        let broken = CustomEffectSpec {
            source: "fn effect(uv: vec2<f32>, color: vec4<f32>) -> vec4<f32> { return nope; }"
                .to_owned(),
            params: Vec::new(),
        };
        gfx.set_custom_effects(std::slice::from_ref(&broken), 0.05);
        assert!(matches!(
            crate::render::shader_reports::compile_result(&broken.source),
            Some(Some(_))
        ));
        let pixels = frame(&mut gfx);
        assert!(
            pixels[centre] < 240 || pixels[centre + 2] < 240,
            "a broken effect is skipped"
        );
    }
}
