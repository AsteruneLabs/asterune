use wgpu::util::DeviceExt;

use crate::mesh::Vertex;
use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER_OR_EQUAL};
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::multisample::{sample_count, scene_multisampled, scene_resolve_target};
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::pipelines::static_vertex_buffers;
use crate::render::post::on_demand::OnDemand;
use crate::render::shaders::{GLOW_CHAIN_SHADER_SOURCE, GLOW_SOURCE_SHADER_SOURCE};
use crate::render::{bind, layout};

pub(crate) const GLOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const BASE_ROWS: f32 = 270.0;
const WIDEST_ROWS: f32 = 17.0;
const OCTAVE_WEIGHT: f32 = 0.8;
const MAX_LEVELS: u32 = 8;

struct GlowTargets {
    full_msaa: wgpu::TextureView,
    full: wgpu::TextureView,
    levels: Vec<wgpu::TextureView>,
    level_bgs: Vec<wgpu::BindGroup>,
    first_bg: wgpu::BindGroup,
    composite_bg: wgpu::BindGroup,
    composite_params: wgpu::Buffer,
    first_rows: u32,
    halo: std::cell::Cell<Option<(f32, f32)>>,
}

fn halo_divisor(height: u32) -> u32 {
    let octaves = (height.max(1) as f32 / BASE_ROWS)
        .log2()
        .round()
        .clamp(0.0, 2.0);
    1 << octaves as u32
}

fn halo_octaves(first_rows: u32, available: usize, reach: f32) -> (Vec<f32>, f32) {
    let reach = reach.clamp(0.05, 4.0);
    let octaves = (first_rows as f32 * reach / WIDEST_ROWS)
        .log2()
        .clamp(0.0, available.saturating_sub(1) as f32);
    let whole = octaves.ceil() as usize;
    let last = if octaves.fract() > 0.0 {
        octaves.fract()
    } else {
        1.0
    };
    let weights: Vec<f32> = (0..whole)
        .map(|level| OCTAVE_WEIGHT * if level + 1 == whole { last } else { 1.0 })
        .collect();
    let mut sum = 1.0;
    let mut carried = 1.0;
    for weight in &weights {
        carried *= weight;
        sum += carried;
    }
    (weights, 1.0 / sum)
}

impl GlowTargets {
    fn set_halo(&self, queue: &wgpu::Queue, strength: f32, reach: f32) -> Vec<f32> {
        let (weights, normal) = halo_octaves(self.first_rows, self.levels.len(), reach);
        if self.halo.get() != Some((strength, reach)) {
            self.halo.set(Some((strength, reach)));
            queue.write_buffer(
                &self.composite_params,
                0,
                bytemuck::cast_slice(&[strength, normal, 0.0, 0.0]),
            );
        }
        weights
    }
}

pub(crate) struct Glow {
    source_pipeline: wgpu::RenderPipeline,
    pub(crate) static_source_pipeline: wgpu::RenderPipeline,
    downsample_first_pipeline: wgpu::RenderPipeline,
    downsample_pipeline: wgpu::RenderPipeline,
    upsample_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    texture_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    targets: OnDemand<GlowTargets>,
}

impl Glow {
    pub(crate) fn new(
        device: &wgpu::Device,
        world_layout: &wgpu::PipelineLayout,
        surface_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let source_shader = crate::render::builtin_shaders::module(
            device,
            "glow_source_shader",
            GLOW_SOURCE_SHADER_SOURCE,
        );
        let source_pipeline = create_glow_source_pipeline(device, world_layout, &source_shader);
        let static_source_pipeline =
            create_static_glow_source_pipeline(device, world_layout, &source_shader);
        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glow_texture_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glow_post_layout"),
            bind_group_layouts: &[Some(&texture_bgl)],
            immediate_size: 0,
        });
        let chain_shader = crate::render::builtin_shaders::module(
            device,
            "glow_chain_shader",
            GLOW_CHAIN_SHADER_SOURCE,
        );
        let pipeline = |entry, format, blend| {
            create_glow_post_pipeline(device, &layout, &chain_shader, entry, format, blend)
        };
        let add = |src_factor| wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glow_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            source_pipeline,
            static_source_pipeline,
            downsample_first_pipeline: pipeline("downsample_first", GLOW_FORMAT, None),
            downsample_pipeline: pipeline("downsample", GLOW_FORMAT, None),
            upsample_pipeline: pipeline(
                "upsample",
                GLOW_FORMAT,
                Some(add(wgpu::BlendFactor::Constant)),
            ),
            composite_pipeline: pipeline(
                "composite",
                surface_format,
                Some(add(wgpu::BlendFactor::One)),
            ),
            texture_bgl,
            sampler,
            targets: OnDemand::new(width, height),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.targets.resize(width, height);
    }
}

fn create_static_glow_source_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("static_cluster_glow_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_static"),
            compilation_options: Default::default(),
            buffers: &static_vertex_buffers(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: GLOW_FORMAT,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: sample_count(),
            ..Default::default()
        },
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

fn create_glow_source_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("glow_source_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: GLOW_FORMAT,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: sample_count(),
            ..Default::default()
        },
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    })
}

impl Gfx {
    #[cfg_attr(not(feature = "particles"), allow(unused_variables))]
    pub(crate) fn render_glow(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame_view: &wgpu::TextureView,
        opaque: &[&GpuMesh],
        transparent: &[&GpuMesh],
        part_bundle: Option<(&WorldRenderBundle, &[usize])>,
        gpu_culled: bool,
        still_culled: bool,
        particles: &ParticleBatcher,
        strength: f32,
        reach: f32,
    ) {
        let world_share =
            (self.world_rect()[3] / self.config.height.max(1) as f32).clamp(0.05, 1.0);
        let glow = &self.glow;
        let targets = glow.targets.get_or_make(|width, height| {
            create_glow_targets(
                &self.device,
                &glow.texture_bgl,
                &glow.sampler,
                width,
                height,
            )
        });
        let weights = targets.set_halo(&self.queue, strength, reach * world_share);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glow_source_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &targets.full_msaa,
                    resolve_target: scene_resolve_target(&targets.full),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: if scene_multisampled() {
                            wgpu::StoreOp::Discard
                        } else {
                            wgpu::StoreOp::Store
                        },
                    },
                })],
                depth_stencil_attachment: Some(self.scene_depth_read_only_attachment()),
                timestamp_writes: crate::render::gpu_scopes::render("glow_source_pass"),
                ..Default::default()
            });
            self.apply_world_viewport(&mut pass);
            pass.set_pipeline(&self.glow.source_pipeline);
            pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            for mesh in opaque.iter().filter(|mesh| mesh.is_neon()) {
                encode_glow_mesh(&mut pass, mesh);
            }
            if still_culled {
                self.still_meshes.borrow().draw_glow(
                    self,
                    &mut pass,
                    &self.glow.static_source_pipeline,
                );
                pass.set_pipeline(&self.glow.source_pipeline);
                pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            } else if self.opaque_multi.borrow().glows() {
                self.opaque_multi.borrow().draw_glow(
                    self,
                    &mut pass,
                    &self.glow.static_source_pipeline,
                );
                pass.set_pipeline(&self.glow.source_pipeline);
                pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            }
            if let Some((bundle, cells)) = part_bundle {
                if let Some(world) = bundle.gpu().filter(|_| gpu_culled) {
                    self.draw_gpu_culled(
                        &mut pass,
                        world,
                        &self.glow.static_source_pipeline,
                        self.active_environment.get(),
                        0..2,
                    );
                } else {
                    pass.set_pipeline(&self.glow.static_source_pipeline);
                    pass.set_bind_group(1, &self.static_model_bg, &[]);
                    bundle.encode_glow_cells(&mut pass, cells);
                }
                pass.set_pipeline(&self.glow.source_pipeline);
                pass.set_bind_group(0, &self.camera_bgs[self.active_environment.get()], &[]);
            }
            for mesh in transparent {
                encode_glow_mesh(&mut pass, mesh);
            }
            #[cfg(feature = "particles")]
            self.draw_particle_glow(&mut pass, particles);
        }
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        glow_fullscreen_pass(
            encoder,
            "glow_downsample_first_pass",
            &targets.levels[0],
            &self.glow.downsample_first_pipeline,
            &targets.first_bg,
            clear,
            None,
        );
        let used = weights.len() + 1;
        for level in 1..used {
            glow_fullscreen_pass(
                encoder,
                "glow_downsample_pass",
                &targets.levels[level],
                &self.glow.downsample_pipeline,
                &targets.level_bgs[level - 1],
                clear,
                None,
            );
        }
        for level in (1..used).rev() {
            glow_fullscreen_pass(
                encoder,
                "glow_upsample_pass",
                &targets.levels[level - 1],
                &self.glow.upsample_pipeline,
                &targets.level_bgs[level],
                wgpu::LoadOp::Load,
                Some(weights[level - 1]),
            );
        }
        glow_fullscreen_pass(
            encoder,
            "glow_composite_pass",
            frame_view,
            &self.glow.composite_pipeline,
            &targets.composite_bg,
            wgpu::LoadOp::Load,
            None,
        );
    }
}

fn encode_glow_mesh<'a>(pass: &mut wgpu::RenderPass<'a>, mesh: &'a GpuMesh) {
    pass.set_bind_group(1, mesh.bind_group(), &[]);
    pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
    pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
}

fn glow_fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &'static str,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bind_group: &wgpu::BindGroup,
    load: wgpu::LoadOp<wgpu::Color>,
    blend_constant: Option<f32>,
) {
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
        depth_stencil_attachment: None,
        timestamp_writes: crate::render::gpu_scopes::render(label),
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    if let Some(weight) = blend_constant {
        let weight = f64::from(weight);
        pass.set_blend_constant(wgpu::Color {
            r: weight,
            g: weight,
            b: weight,
            a: weight,
        });
    }
    pass.set_bind_group(0, bind_group, &[]);
    pass.draw(0..3, 0..1);
}

fn create_glow_post_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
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
}

fn create_glow_targets(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
) -> GlowTargets {
    let width = width.max(1);
    let height = height.max(1);
    let full = glow_texture_view(device, "glow_full", width, height, 1);
    let full_msaa = if scene_multisampled() {
        glow_texture_view(device, "glow_full_msaa", width, height, sample_count())
    } else {
        full.clone()
    };
    let divisor = halo_divisor(height);
    let first = [(width / divisor).max(1), (height / divisor).max(1)];
    let count = (first[0].min(first[1]).max(2).ilog2()).min(MAX_LEVELS);
    let chain = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("glow_chain"),
        size: wgpu::Extent3d {
            width: first[0],
            height: first[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: GLOW_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let levels: Vec<_> = (0..count)
        .map(|level| {
            chain.create_view(&wgpu::TextureViewDescriptor {
                label: Some("glow_level"),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    let spread = divisor as f32 * 0.5;
    let first_params = glow_params_buffer(
        device,
        [0.0, 0.0, spread / width as f32, spread / height as f32],
        "glow_first_params",
    );
    let composite_params = glow_params_buffer(device, [1.0; 4], "glow_composite_params");
    let group = |input: &wgpu::TextureView, params: &wgpu::Buffer, neon: &wgpu::TextureView| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow_bg"),
            layout: bgl,
            entries: &[
                bind::view(0, input),
                bind::sampler(1, sampler),
                bind::buffer(2, params),
                bind::view(3, neon),
            ],
        })
    };
    let level_bgs = levels
        .iter()
        .map(|level| group(level, &first_params, level))
        .collect();
    GlowTargets {
        first_bg: group(&full, &first_params, &full),
        composite_bg: group(&levels[0], &composite_params, &full),
        full_msaa,
        full,
        levels,
        level_bgs,
        composite_params,
        first_rows: first[1],
        halo: std::cell::Cell::new(None),
    }
}

fn glow_texture_view(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    sample_count: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count,
            dimension: wgpu::TextureDimension::D2,
            format: GLOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | if sample_count == 1 {
                    wgpu::TextureUsages::TEXTURE_BINDING
                } else {
                    wgpu::TextureUsages::empty()
                },
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

fn glow_params_buffer(device: &wgpu::Device, params: [f32; 4], label: &str) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(&params),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    })
}

#[cfg(test)]
mod tests {
    use super::{halo_divisor, halo_octaves};

    #[test]
    fn halo_chain_starts_near_quarter_hd_resolution() {
        assert_eq!(halo_divisor(540), 2);
        assert_eq!(halo_divisor(1080), 4);
        assert_eq!(
            halo_divisor(2160),
            4,
            "at most four: the 13 taps leave no gaps"
        );
        assert_eq!(halo_divisor(200), 1);
    }

    #[test]
    fn halo_octaves_widen_with_reach_and_fade_in_smoothly() {
        let (usual, normal) = halo_octaves(270, 8, 1.0);
        assert_eq!(usual.len(), 4, "270 rows down to about 17");
        let total: f32 = (0..=usual.len())
            .map(|level| usual[..level].iter().product::<f32>())
            .sum();
        assert!((normal * total - 1.0).abs() < 1e-5, "levels sum to one");
        assert_eq!(
            halo_octaves(540, 8, 1.0).0.len(),
            5,
            "a finer first level, one more octave"
        );
        assert!(halo_octaves(270, 8, 4.0).0.len() > usual.len());
        assert!(halo_octaves(270, 8, 0.25).0.len() < usual.len());
        assert!(
            halo_octaves(270, 3, 4.0).0.len() <= 2,
            "never past the levels there are"
        );
        let (wider, _) = halo_octaves(270, 8, 1.05);
        assert_eq!(wider.len(), 5);
        assert!(*wider.last().unwrap() < 0.1);
    }
}
