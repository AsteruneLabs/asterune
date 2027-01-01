use std::cell::RefCell;

use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::layout;
use crate::render::post::bloom::BloomExposure;
use crate::render::post::on_demand::OnDemand;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::sky::atmosphere::view;
use crate::render::{bind, buffers};

const BLUR_STEP: f32 = 1.5;
const VEIL_LEVELS: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FlareUniforms {
    threshold: [f32; 4],
    exposure: [f32; 4],
    flare: [f32; 4],
    color: [f32; 4],
    display: [f32; 4],
    blur: [f32; 4],
    sun: [f32; 4],
    sun_light: [f32; 4],
}

const SUN_ANGULAR_RADIUS: f32 = 0.004_63;

pub(crate) struct FlareSun {
    pub(crate) uv: glam::Vec2,
    pub(crate) light: glam::Vec3,
    pub(crate) focal: f32,
}

pub(crate) struct LensFlareFrame<'a> {
    pub(crate) settings: [f32; 4],
    pub(crate) color: glam::Vec3,
    pub(crate) display: [f32; 4],
    pub(crate) aspect: f32,
    pub(crate) exposure: BloomExposure<'a>,
    pub(crate) sun: Option<FlareSun>,
}

impl LensFlareFrame<'_> {
    fn uniforms(&self, blur: [f32; 2]) -> FlareUniforms {
        let [intensity, threshold, halo, dirt] = self.settings;
        let threshold = threshold.max(0.0);
        let knee = (threshold * 0.5).max(1e-4);
        FlareUniforms {
            threshold: [threshold, threshold - knee, 2.0 * knee, 0.25 / knee],
            exposure: [
                self.exposure.manual.max(0.0),
                if self.exposure.automatic { 1.0 } else { 0.0 },
                0.0,
                0.0,
            ],
            flare: [
                intensity.max(0.0),
                halo.max(0.0),
                dirt.max(0.0),
                self.aspect.max(1e-3),
            ],
            color: self.color.max(glam::Vec3::ZERO).extend(0.0).to_array(),
            display: self.display,
            blur: [blur[0], blur[1], 0.0, 0.0],
            sun: self.sun.as_ref().map_or([0.0; 4], |sun| {
                let [x, y, width, height] = self.display;
                [
                    x + sun.uv.x * width,
                    y + sun.uv.y * height,
                    SUN_ANGULAR_RADIUS,
                    1.0,
                ]
            }),
            sun_light: self.sun.as_ref().map_or([0.0; 4], |sun| {
                let per_uv = 2.0 / sun.focal.max(1e-3) / self.display[3].max(1e-6);
                sun.light.max(glam::Vec3::ZERO).extend(per_uv).to_array()
            }),
        }
    }
}

pub(crate) struct LensFlare {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    prefilter_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    features_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    downsample_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    blur_uniforms: [wgpu::Buffer; 2],
    targets: OnDemand<Targets>,
    bound: RefCell<Option<Bound>>,
}

struct Targets {
    bright: wgpu::TextureView,
    across: wgpu::TextureView,
    veil: wgpu::TextureView,
    veil_levels: Vec<wgpu::TextureView>,
    output: wgpu::TextureView,
}

struct Bound {
    input: wgpu::TextureView,
    adapted: wgpu::TextureView,
    prefilter: [wgpu::BindGroup; 2],
    blur: [wgpu::BindGroup; 2],
    features: wgpu::BindGroup,
    composite: wgpu::BindGroup,
    downsample: Vec<wgpu::BindGroup>,
}

impl LensFlare {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lens_flare_bgl"),
            entries: &[
                layout::texture(0, fragment),
                layout::sampler(1, fragment),
                layout::uniform(2, fragment),
                layout::texture(3, fragment),
                layout::texture(4, fragment),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lens_flare_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "lens_flare_shader",
            wgsl!("post/lens_flare"),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens_flare_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let size = std::mem::size_of::<FlareUniforms>() as u64;
        Self {
            prefilter_pipeline: pipeline("fs_prefilter"),
            blur_pipeline: pipeline("fs_blur"),
            features_pipeline: pipeline("fs_features"),
            composite_pipeline: pipeline("fs_composite"),
            downsample_pipeline: pipeline("fs_downsample"),
            layout,
            sampler,
            uniform: buffers::uniform(device, "lens_flare_uniform", size),
            blur_uniforms: std::array::from_fn(|_| {
                buffers::uniform(device, "lens_flare_blur_uniform", size)
            }),
            targets: OnDemand::new(width, height),
            bound: RefCell::new(None),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.targets.resize(width, height);
        *self.bound.borrow_mut() = None;
    }

    pub(crate) fn output_view(&self) -> &wgpu::TextureView {
        &self.targets.drawn().output
    }

    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::TextureView,
        frame: &LensFlareFrame<'_>,
    ) {
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&frame.uniforms([0.0; 2])),
        );
        for (buffer, direction) in self.blur_uniforms.iter().zip([[1.0, 0.0], [0.0, 1.0]]) {
            let step = [direction[0] * BLUR_STEP, direction[1] * BLUR_STEP];
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&frame.uniforms(step)));
        }

        let targets = self
            .targets
            .get_or_make(|width, height| Targets::new(device, width, height));
        let adapted = frame.exposure.adapted;
        let mut bound = self.bound.borrow_mut();
        if bound
            .as_ref()
            .is_none_or(|bound| &bound.input != input || &bound.adapted != adapted[0])
        {
            let group = |label: &str,
                         first: &wgpu::TextureView,
                         uniform: &wgpu::Buffer,
                         adapted: &wgpu::TextureView,
                         flare: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &self.layout,
                    entries: &[
                        view(0, first),
                        bind::sampler(1, &self.sampler),
                        bind::buffer(2, uniform),
                        view(3, adapted),
                        view(4, flare),
                    ],
                })
            };
            *bound = Some(Bound {
                input: input.clone(),
                adapted: adapted[0].clone(),
                prefilter: adapted.map(|adapted| {
                    group(
                        "lens_flare_prefilter_bg",
                        input,
                        &self.uniform,
                        adapted,
                        &targets.veil,
                    )
                }),
                blur: [
                    group(
                        "lens_flare_blur_bg",
                        &targets.bright,
                        &self.blur_uniforms[0],
                        adapted[0],
                        &targets.veil,
                    ),
                    group(
                        "lens_flare_blur_bg",
                        &targets.across,
                        &self.blur_uniforms[1],
                        adapted[0],
                        &targets.bright,
                    ),
                ],
                features: group(
                    "lens_flare_features_bg",
                    &targets.veil,
                    &self.uniform,
                    adapted[0],
                    &targets.across,
                ),
                composite: group(
                    "lens_flare_composite_bg",
                    input,
                    &self.uniform,
                    adapted[0],
                    &targets.bright,
                ),
                downsample: targets.veil_levels[..targets.veil_levels.len() - 1]
                    .iter()
                    .map(|level| {
                        group(
                            "lens_flare_downsample_bg",
                            level,
                            &self.uniform,
                            adapted[0],
                            &targets.across,
                        )
                    })
                    .collect(),
            });
        }
        let bound = bound.as_ref().expect("bound just above");
        let draw = |encoder: &mut wgpu::CommandEncoder,
                    target: &wgpu::TextureView,
                    pipeline: &wgpu::RenderPipeline,
                    group: &wgpu::BindGroup| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lens_flare_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("lens_flare_pass"),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        let index = frame.exposure.index.min(1);
        draw(
            encoder,
            &targets.bright,
            &self.prefilter_pipeline,
            &bound.prefilter[index],
        );
        draw(
            encoder,
            &targets.across,
            &self.blur_pipeline,
            &bound.blur[0],
        );
        draw(
            encoder,
            &targets.veil_levels[0],
            &self.blur_pipeline,
            &bound.blur[1],
        );
        for (level, group) in bound.downsample.iter().enumerate() {
            draw(
                encoder,
                &targets.veil_levels[level + 1],
                &self.downsample_pipeline,
                group,
            );
        }
        draw(
            encoder,
            &targets.bright,
            &self.features_pipeline,
            &bound.features,
        );
        draw(
            encoder,
            &targets.output,
            &self.composite_pipeline,
            &bound.composite,
        );
    }
}

impl Targets {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = |label: &str, width: u32, height: u32| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: width.max(1),
                        height: height.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: HDR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let (quarter_width, quarter_height) = (width.div_ceil(4), height.div_ceil(4));
        let levels = VEIL_LEVELS.min(quarter_width.min(quarter_height).max(1).ilog2() + 1);
        let veil = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens_flare_veil"),
            size: wgpu::Extent3d {
                width: quarter_width.max(1),
                height: quarter_height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let veil_levels = (0..levels)
            .map(|level| {
                veil.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("lens_flare_veil_level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        Self {
            bright: texture("lens_flare_bright", quarter_width, quarter_height),
            across: texture("lens_flare_across", quarter_width, quarter_height),
            veil: veil.create_view(&Default::default()),
            veil_levels,
            output: texture("lens_flare_output", width, height),
        }
    }
}
