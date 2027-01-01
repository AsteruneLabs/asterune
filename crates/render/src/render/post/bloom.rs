use std::cell::RefCell;

use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::post::on_demand::OnDemand;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::sky::atmosphere::view;
use crate::render::{bind, buffers, effects, layout};

const BLOOM_MAX_LEVELS: u32 = 7;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BloomUniforms {
    threshold: [f32; 4],
    composite: [f32; 4],
    exposure: [f32; 4],
    sun: [f32; 4],
    sun_light: [f32; 4],
}

const SUN_ANGULAR_RADIUS: f32 = 0.004_63;

pub(crate) struct BloomSun {
    pub(crate) uv: glam::Vec2,
    pub(crate) light: glam::Vec3,
    pub(crate) per_uv: f32,
    pub(crate) aspect: f32,
}

pub(crate) struct BloomExposure<'a> {
    pub(crate) manual: f32,
    pub(crate) automatic: bool,
    pub(crate) adapted: [&'a wgpu::TextureView; 2],
    pub(crate) index: usize,
}

pub(crate) struct Bloom {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    first_pipeline: wgpu::RenderPipeline,
    down_pipeline: wgpu::RenderPipeline,
    up_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    chain_format: wgpu::TextureFormat,
    chain: OnDemand<BloomChain>,
    source: RefCell<Option<BoundSource>>,
}

struct BoundSource {
    source: wgpu::TextureView,
    adapted: wgpu::TextureView,
    first: [wgpu::BindGroup; 2],
    composite: wgpu::BindGroup,
}

struct BloomChain {
    levels: Vec<wgpu::TextureView>,
    level_groups: Vec<wgpu::BindGroup>,
    _output: wgpu::Texture,
    output_view: wgpu::TextureView,
}

impl Bloom {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let texture = |binding| layout::texture(binding, fragment);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom_bgl"),
            entries: &[
                texture(0),
                layout::sampler(1, fragment),
                layout::uniform(2, fragment),
                texture(3),
                texture(4),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bloom_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader =
            crate::render::builtin_shaders::module(device, "bloom_shader", wgsl!("post/bloom"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let chain_format = if device
            .features()
            .contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
        {
            wgpu::TextureFormat::Rg11b10Ufloat
        } else {
            HDR_FORMAT
        };
        let pipeline =
            |entry: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>| {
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
                            format,
                            blend,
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
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let uniform = buffers::uniform(
            device,
            "bloom_uniform",
            std::mem::size_of::<BloomUniforms>() as u64,
        );
        Self {
            first_pipeline: pipeline("downsample_first", chain_format, None),
            down_pipeline: pipeline("downsample", chain_format, None),
            up_pipeline: pipeline("upsample", chain_format, Some(additive)),
            composite_pipeline: pipeline("composite", HDR_FORMAT, None),
            layout,
            sampler,
            uniform,
            chain_format,
            chain: OnDemand::new(width, height),
            source: RefCell::new(None),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.chain.resize(width, height);
        *self.source.borrow_mut() = None;
    }

    pub(crate) fn output_view(&self) -> &wgpu::TextureView {
        &self.chain.drawn().output_view
    }

    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        settings: &effects::PostProcess,
        exposure: BloomExposure<'_>,
        sun: Option<BloomSun>,
    ) {
        let chain = self.chain.get_or_make(|width, height| {
            BloomChain::new(
                device,
                &self.layout,
                &self.sampler,
                &self.uniform,
                self.chain_format,
                width,
                height,
            )
        });
        let available = chain.levels.len() as u32;
        let levels =
            ((settings.bloom_size.max(1.0).log2() + 2.4).round() as u32).clamp(2, available);
        let energy = settings.bloom_energy_conserving;
        let threshold = if energy {
            0.0
        } else {
            settings.bloom_threshold.max(0.0)
        };
        let knee = (threshold * 0.5).max(1e-4);
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&BloomUniforms {
                threshold: [threshold, threshold - knee, 2.0 * knee, 0.25 / knee],
                composite: [
                    settings.bloom_intensity.max(0.0),
                    if energy { 1.0 } else { 0.0 },
                    levels as f32,
                    sun.as_ref().map_or(1.0, |sun| sun.aspect.max(1e-3)),
                ],
                exposure: [
                    exposure.manual.max(0.0),
                    if exposure.automatic { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                ],
                sun: sun.as_ref().map_or([0.0; 4], |sun| {
                    [sun.uv.x, sun.uv.y, SUN_ANGULAR_RADIUS, 1.0]
                }),
                sun_light: sun.as_ref().map_or([0.0; 4], |sun| {
                    sun.light
                        .max(glam::Vec3::ZERO)
                        .extend(sun.per_uv)
                        .to_array()
                }),
            }),
        );
        let mut bound = self.source.borrow_mut();
        if bound
            .as_ref()
            .is_none_or(|bound| &bound.source != source || &bound.adapted != exposure.adapted[0])
        {
            let group = |input: &wgpu::TextureView, adapted: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("bloom_source_bg"),
                    layout: &self.layout,
                    entries: &[
                        view(0, input),
                        bind::sampler(1, &self.sampler),
                        bind::buffer(2, &self.uniform),
                        view(3, source),
                        view(4, adapted),
                    ],
                })
            };
            *bound = Some(BoundSource {
                source: source.clone(),
                adapted: exposure.adapted[0].clone(),
                first: exposure.adapted.map(|adapted| group(source, adapted)),
                composite: group(&chain.levels[0], exposure.adapted[0]),
            });
        }
        let bound = bound.as_ref().expect("bound just above");
        let (first_group, composite_group) =
            (&bound.first[exposure.index.min(1)], &bound.composite);
        let draw = |encoder: &mut wgpu::CommandEncoder,
                    target: &wgpu::TextureView,
                    load: wgpu::LoadOp<wgpu::Color>,
                    pipeline: &wgpu::RenderPipeline,
                    group: &wgpu::BindGroup| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("bloom_pass"),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        let levels = levels as usize;
        draw(
            encoder,
            &chain.levels[0],
            clear,
            &self.first_pipeline,
            first_group,
        );
        for level in 1..levels {
            draw(
                encoder,
                &chain.levels[level],
                clear,
                &self.down_pipeline,
                &chain.level_groups[level - 1],
            );
        }
        for level in (1..levels).rev() {
            draw(
                encoder,
                &chain.levels[level - 1],
                wgpu::LoadOp::Load,
                &self.up_pipeline,
                &chain.level_groups[level],
            );
        }
        draw(
            encoder,
            &chain.output_view,
            clear,
            &self.composite_pipeline,
            composite_group,
        );
    }
}

impl BloomChain {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        uniform: &wgpu::Buffer,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let base = [(width / 2).max(1), (height / 2).max(1)];
        let count = (base[0].min(base[1]).max(1).ilog2() + 1).min(BLOOM_MAX_LEVELS);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bloom_chain"),
            size: wgpu::Extent3d {
                width: base[0],
                height: base[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let levels: Vec<_> = (0..count)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("bloom_level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bloom_output"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let output_view = output.create_view(&Default::default());
        let level_groups = levels
            .iter()
            .map(|level| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("bloom_level_bg"),
                    layout,
                    entries: &[
                        view(0, level),
                        bind::sampler(1, sampler),
                        bind::buffer(2, uniform),
                        view(3, level),
                        view(4, level),
                    ],
                })
            })
            .collect();
        Self {
            levels,
            level_groups,
            _output: output,
            output_view,
        }
    }
}
