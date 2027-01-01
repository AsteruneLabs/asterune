use std::cell::RefCell;

use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::multisample::{scene_multisampled, scene_sampled_shader};
use crate::render::post::on_demand::OnDemand;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::shaders::Wgsl;
use crate::render::sky::atmosphere::view;
use crate::render::{bind, buffers};

const MAX_LEVELS: u32 = 7;
const CHAIN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const ATMOSPHERE_BINDING: u32 = 28;

const SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("atmosphere_uniforms"),
        wgsl!("fog_grid"),
        wgsl!("fog_layer"),
        wgsl!("post/fog_diffusion"),
    )
});

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DiffusionUniforms {
    inv_view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
    display: [f32; 4],
    world: [f32; 4],
}

pub(crate) struct DiffusionFrame<'a> {
    pub(crate) strength: f32,
    pub(crate) size: f32,
    pub(crate) inv_view_proj: glam::Mat4,
    pub(crate) camera: glam::Vec3,
    pub(crate) display: [f32; 4],
    pub(crate) world: [f32; 4],
    pub(crate) depth: &'a wgpu::TextureView,
    pub(crate) froxels: &'a wgpu::TextureView,
    pub(crate) atmosphere: &'a wgpu::Buffer,
}

pub(crate) struct FogDiffusion {
    chain_layout: wgpu::BindGroupLayout,
    fog_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    first_pipeline: wgpu::RenderPipeline,
    down_pipeline: wgpu::RenderPipeline,
    up_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    #[cfg(not(feature = "render-atmosphere"))]
    pub(crate) no_froxels: wgpu::TextureView,
    chain: OnDemand<Chain>,
    bound: RefCell<Option<Bound>>,
}

struct Chain {
    levels: Vec<wgpu::TextureView>,
    level_groups: Vec<wgpu::BindGroup>,
    _output: wgpu::Texture,
    output_view: wgpu::TextureView,
}

struct Bound {
    key: [wgpu::TextureView; 3],
    first: wgpu::BindGroup,
    composite: wgpu::BindGroup,
}

impl FogDiffusion {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let chain_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog_diffusion_chain_bgl"),
            entries: &[
                layout::texture(0, fragment),
                layout::sampler(1, fragment),
                layout::uniform(2, fragment),
            ],
        });
        let fog_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fog_diffusion_fog_bgl"),
            entries: &[
                layout::texture(0, fragment),
                layout::sampler(1, fragment),
                layout::uniform(2, fragment),
                layout::texture(3, fragment),
                layout::depth_texture(4, fragment).multisampled(scene_multisampled()),
                layout::texture(5, fragment).dimension(wgpu::TextureViewDimension::D3),
                layout::uniform(ATMOSPHERE_BINDING, fragment),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fog_diffusion_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "fog_diffusion_shader",
            scene_sampled_shader(SHADER_SOURCE.get()),
        );
        let layout_of = |group: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("fog_diffusion_layout"),
                bind_group_layouts: &[Some(group)],
                immediate_size: 0,
            })
        };
        let chain_pipeline_layout = layout_of(&chain_layout);
        let fog_pipeline_layout = layout_of(&fog_layout);
        let pipeline = |entry: &str,
                        layout: &wgpu::PipelineLayout,
                        format: wgpu::TextureFormat,
                        blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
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
        let spread = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        };
        let spread = wgpu::BlendState {
            color: spread,
            alpha: spread,
        };
        let uniform = buffers::uniform(
            device,
            "fog_diffusion_uniform",
            std::mem::size_of::<DiffusionUniforms>() as u64,
        );
        #[cfg(not(feature = "render-atmosphere"))]
        let no_froxels = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("fog_diffusion_no_froxels"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        Self {
            first_pipeline: pipeline("downsample_first", &fog_pipeline_layout, CHAIN_FORMAT, None),
            down_pipeline: pipeline("downsample", &chain_pipeline_layout, CHAIN_FORMAT, None),
            up_pipeline: pipeline(
                "upsample",
                &chain_pipeline_layout,
                CHAIN_FORMAT,
                Some(spread),
            ),
            composite_pipeline: pipeline("composite", &fog_pipeline_layout, HDR_FORMAT, None),
            chain_layout,
            fog_layout,
            sampler,
            uniform,
            #[cfg(not(feature = "render-atmosphere"))]
            no_froxels,
            chain: OnDemand::new(width, height),
            bound: RefCell::new(None),
        }
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.chain.resize(width, height);
        *self.bound.borrow_mut() = None;
    }

    pub(crate) fn output_view(&self) -> &wgpu::TextureView {
        &self.chain.drawn().output_view
    }

    pub(crate) fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        frame: &DiffusionFrame<'_>,
    ) {
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&DiffusionUniforms {
                inv_view_proj: frame.inv_view_proj.to_cols_array_2d(),
                camera: frame
                    .camera
                    .extend(frame.strength.clamp(0.0, 1.0))
                    .to_array(),
                display: frame.display,
                world: frame.world,
            }),
        );
        let chain = self.chain.get_or_make(|width, height| {
            Chain::new(
                device,
                &self.chain_layout,
                &self.sampler,
                &self.uniform,
                width,
                height,
            )
        });
        let key = [source.clone(), frame.depth.clone(), frame.froxels.clone()];
        let mut bound = self.bound.borrow_mut();
        if bound.as_ref().is_none_or(|bound| bound.key != key) {
            let group = |input: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("fog_diffusion_fog_bg"),
                    layout: &self.fog_layout,
                    entries: &[
                        view(0, input),
                        bind::sampler(1, &self.sampler),
                        bind::buffer(2, &self.uniform),
                        view(3, source),
                        view(4, frame.depth),
                        view(5, frame.froxels),
                        bind::buffer(ATMOSPHERE_BINDING, frame.atmosphere),
                    ],
                })
            };
            *bound = Some(Bound {
                first: group(source),
                composite: group(&chain.levels[0]),
                key,
            });
        }
        let bound = bound.as_ref().expect("bound just above");
        let reach = f64::from(0.4 + 0.5 * frame.size.clamp(0.0, 1.0));
        let draw = |encoder: &mut wgpu::CommandEncoder,
                    target: &wgpu::TextureView,
                    load: wgpu::LoadOp<wgpu::Color>,
                    pipeline: &wgpu::RenderPipeline,
                    group: &wgpu::BindGroup,
                    label: &'static str| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render(label),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.set_blend_constant(wgpu::Color {
                r: reach,
                g: reach,
                b: reach,
                a: reach,
            });
            pass.draw(0..3, 0..1);
        };
        // A clear of each target cost a 4K frame 0.03 ms, and a load costs a
        // tiled GPU a read of it.
        // SAFETY: each pass started so draws one triangle over its whole
        // target, unblended and with no discard, before anything reads it.
        let overwrite = wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() });
        let levels = &chain.levels;
        draw(
            encoder,
            &levels[0],
            overwrite,
            &self.first_pipeline,
            &bound.first,
            "fog_diffusion_first",
        );
        for level in 1..levels.len() {
            draw(
                encoder,
                &levels[level],
                overwrite,
                &self.down_pipeline,
                &chain.level_groups[level - 1],
                "fog_diffusion_down",
            );
        }
        for level in (1..levels.len()).rev() {
            draw(
                encoder,
                &levels[level - 1],
                wgpu::LoadOp::Load,
                &self.up_pipeline,
                &chain.level_groups[level],
                "fog_diffusion_up",
            );
        }
        draw(
            encoder,
            &chain.output_view,
            overwrite,
            &self.composite_pipeline,
            &bound.composite,
            "fog_diffusion_composite",
        );
    }
}

impl Chain {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        uniform: &wgpu::Buffer,
        width: u32,
        height: u32,
    ) -> Self {
        let base = [(width / 2).max(1), (height / 2).max(1)];
        let count = (base[0].min(base[1]).max(1).ilog2() + 1).min(MAX_LEVELS);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fog_diffusion_chain"),
            size: wgpu::Extent3d {
                width: base[0],
                height: base[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CHAIN_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let levels: Vec<_> = (0..count)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("fog_diffusion_level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fog_diffusion_output"),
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
                    label: Some("fog_diffusion_level_bg"),
                    layout,
                    entries: &[
                        view(0, level),
                        bind::sampler(1, sampler),
                        bind::buffer(2, uniform),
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
