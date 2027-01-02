use std::cell::{Cell, OnceCell, RefCell};

use bytemuck::{Pod, Zeroable};

use crate::render::frame::passes::FrameContext;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::post::upscale::SpatialUpscale;
use crate::render::shaders::Wgsl;
use crate::render::{bind, buffers};

pub(crate) const T2X_JITTER: [[f32; 2]; 2] = [[-0.25, -0.25], [0.25, 0.25]];
const T2X_SUBSAMPLES: [[f32; 4]; 2] = [[1.0, 1.0, 1.0, 0.0], [2.0, 2.0, 2.0, 0.0]];
pub(crate) const T2X_SETTLE_FRAMES: u32 = 2;
pub(crate) const T2X_MIP_BIAS: f32 = -0.25;

const AREA_TABLE: &[u8] = include_bytes!("../../../data/smaa/area.bin");
const AREA_SIZE: (u32, u32) = (160, 560);
const SEARCH_TABLE: &[u8] = include_bytes!("../../../data/smaa/search.bin");
const SEARCH_SIZE: (u32, u32) = (64, 16);

const EDGES_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;
const WEIGHTS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SPEED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Stencil8;
const EDGE_MARK: u32 = 1;
const TILE: u32 = 8;

const EDGES_SHADER: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("post/smaa_common"),
        wgsl!("post/smaa_exposure"),
        wgsl!("post/smaa_edges")
    )
});
const WEIGHTS_SHADER: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("post/smaa_common"), wgsl!("post/smaa_weights")));
const BLEND_SHADER: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("post/smaa_common"),
        wgsl!("post/smaa_exposure"),
        wgsl!("post/smaa_blend")
    )
});
const RESOLVE_SHADER: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("post/smaa_common"),
        wgsl!("post/smaa_exposure"),
        wgsl!("post/smaa_resolve")
    )
});

/// Must stay byte-identical to `SmaaUniforms` in `post/smaa_common.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct SmaaUniforms {
    sky_reprojection: [[f32; 4]; 4],
    metrics: [f32; 4],
    render: [f32; 4],
    subsample: [f32; 4],
    state: [f32; 4],
    exposure: [f32; 4],
}

pub(crate) struct SmaaInputs<'a> {
    pub(crate) scene: &'a wgpu::TextureView,
    pub(crate) depth: &'a wgpu::TextureView,
    pub(crate) motion: &'a wgpu::TextureView,
    pub(crate) adapted: [&'a wgpu::TextureView; 2],
    pub(crate) upscale: &'a SpatialUpscale,
}

#[derive(Default)]
pub(crate) struct Smaa {
    pipelines: OnceCell<SmaaPipelines>,
    targets: RefCell<Option<SmaaTargets>>,
    last_resolved: Cell<Option<u64>>,
}

impl Smaa {
    pub(crate) fn release(&self) {
        self.targets.borrow_mut().take();
        self.last_resolved.set(None);
    }

    pub(crate) fn forget_history(&self) {
        self.last_resolved.set(None);
    }

    pub(crate) fn has_resolved(&self) -> bool {
        self.last_resolved.get().is_some()
    }
}

struct SmaaPipelines {
    edges: wgpu::RenderPipeline,
    weights: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    resolve: wgpu::ComputePipeline,
    edges_layout: wgpu::BindGroupLayout,
    weights_layout: wgpu::BindGroupLayout,
    blend_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    area: wgpu::TextureView,
    search: wgpu::TextureView,
}

check_on_demand!(|gfx| drop(SmaaPipelines::new(&gfx.device, &gfx.queue)));

impl SmaaPipelines {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let compute = wgpu::ShaderStages::COMPUTE;
        let bgl = |label: &str, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let edges_layout = bgl(
            "smaa_edges_bgl",
            &[
                layout::uniform(0, fragment),
                layout::texture(1, fragment).unfilterable(),
                layout::texture(2, fragment).unfilterable(),
                layout::texture(3, fragment).unfilterable(),
            ],
        );
        let weights_layout = bgl(
            "smaa_weights_bgl",
            &[
                layout::uniform(0, fragment),
                layout::texture(1, fragment),
                layout::texture(2, fragment),
                layout::texture(3, fragment),
                layout::sampler(4, fragment),
            ],
        );
        let blend_layout = bgl(
            "smaa_blend_bgl",
            &[
                layout::uniform(0, fragment),
                layout::texture(1, fragment).unfilterable(),
                layout::texture(2, fragment),
                layout::sampler(3, fragment),
                layout::texture(4, fragment).unfilterable(),
                layout::texture(5, fragment).unfilterable(),
            ],
        );
        let resolve_layout = bgl(
            "smaa_resolve_bgl",
            &[
                layout::uniform(0, compute),
                layout::texture(1, compute),
                layout::texture(2, compute),
                layout::depth_texture(3, compute),
                layout::texture(4, compute).unfilterable(),
                layout::sampler(5, compute),
                layout::storage_texture(6, compute, HDR_FORMAT),
                layout::texture(7, compute).unfilterable(),
                layout::storage_texture(8, compute, SPEED_FORMAT),
                layout::texture(9, compute).unfilterable(),
                layout::texture(10, compute).unfilterable(),
            ],
        );
        let module = |label: &str, source: &str| {
            crate::render::builtin_shaders::module(device, label, source)
        };
        let pipeline_layout = |label: &str, layout: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            })
        };
        let stencil = |compare, pass_op| {
            let face = wgpu::StencilFaceState {
                compare,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op,
            };
            wgpu::DepthStencilState {
                format: MASK_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState {
                    front: face,
                    back: face,
                    read_mask: 0xff,
                    write_mask: 0xff,
                },
                bias: Default::default(),
            }
        };
        let render = |label: &str,
                      source: &str,
                      layout: &wgpu::BindGroupLayout,
                      entry: &str,
                      format: wgpu::TextureFormat,
                      depth_stencil: Option<wgpu::DepthStencilState>| {
            let shader = module(label, source);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout(label, layout)),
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
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil,
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let edges = render(
            "smaa_edges",
            EDGES_SHADER.get(),
            &edges_layout,
            "fs_edges",
            EDGES_FORMAT,
            Some(stencil(
                wgpu::CompareFunction::Always,
                wgpu::StencilOperation::Replace,
            )),
        );
        let weights = render(
            "smaa_weights",
            WEIGHTS_SHADER.get(),
            &weights_layout,
            "fs_weights",
            WEIGHTS_FORMAT,
            Some(stencil(
                wgpu::CompareFunction::Equal,
                wgpu::StencilOperation::Keep,
            )),
        );
        let blend = render(
            "smaa_blend",
            BLEND_SHADER.get(),
            &blend_layout,
            "fs_blend",
            HDR_FORMAT,
            None,
        );
        let resolve_shader = module("smaa_resolve", RESOLVE_SHADER.get());
        let resolve = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("smaa_resolve"),
            layout: Some(&pipeline_layout("smaa_resolve", &resolve_layout)),
            module: &resolve_shader,
            entry_point: Some("cs_resolve"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smaa_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = buffers::uniform(
            device,
            "smaa_uniforms",
            std::mem::size_of::<SmaaUniforms>() as u64,
        );
        let table = |label: &str, (width, height): (u32, u32), format, texel: u32, bytes: &[u8]| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            queue.write_texture(
                texture.as_image_copy(),
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * texel),
                    rows_per_image: Some(height),
                },
                texture.size(),
            );
            texture.create_view(&Default::default())
        };
        let area = table(
            "smaa_area",
            AREA_SIZE,
            wgpu::TextureFormat::Rg8Unorm,
            2,
            AREA_TABLE,
        );
        let search = table(
            "smaa_search",
            SEARCH_SIZE,
            wgpu::TextureFormat::R8Unorm,
            1,
            SEARCH_TABLE,
        );
        Self {
            edges,
            weights,
            blend,
            resolve,
            edges_layout,
            weights_layout,
            blend_layout,
            resolve_layout,
            sampler,
            uniform,
            area,
            search,
        }
    }
}

struct SmaaTargets {
    size: (u32, u32),
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    mask: wgpu::TextureView,
    frames: [wgpu::TextureView; 2],
    output: wgpu::TextureView,
    edges_bg: wgpu::BindGroup,
    weights_bg: wgpu::BindGroup,
    blend_bg: wgpu::BindGroup,
    resolve_bg: [wgpu::BindGroup; 2],
    upscale_bg: [wgpu::BindGroup; 3],
}

impl SmaaTargets {
    fn new(
        device: &wgpu::Device,
        pipelines: &SmaaPipelines,
        (width, height): (u32, u32),
        inputs: &SmaaInputs<'_>,
    ) -> Self {
        let texture = |label: &str, format, usage| {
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
                    format,
                    usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let storage = wgpu::TextureUsages::STORAGE_BINDING;
        let edges = texture("smaa_edges", EDGES_FORMAT, attachment);
        let mask = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("smaa_mask"),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: MASK_FORMAT,
                usage: attachment,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let weights = texture("smaa_weights", WEIGHTS_FORMAT, attachment);
        let frames = [
            texture("smaa_frame_a", HDR_FORMAT, attachment),
            texture("smaa_frame_b", HDR_FORMAT, attachment),
        ];
        let output = texture("smaa_output", HDR_FORMAT, storage);
        let speed = [
            texture("smaa_speed_a", SPEED_FORMAT, storage),
            texture("smaa_speed_b", SPEED_FORMAT, storage),
        ];
        let uniform = &pipelines.uniform;
        let edges_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("smaa_edges_bg"),
            layout: &pipelines.edges_layout,
            entries: &[
                bind::buffer(0, uniform),
                bind::view(1, inputs.scene),
                bind::view(2, inputs.adapted[0]),
                bind::view(3, inputs.adapted[1]),
            ],
        });
        let weights_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("smaa_weights_bg"),
            layout: &pipelines.weights_layout,
            entries: &[
                bind::buffer(0, uniform),
                bind::view(1, &edges),
                bind::view(2, &pipelines.area),
                bind::view(3, &pipelines.search),
                bind::sampler(4, &pipelines.sampler),
            ],
        });
        let blend_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("smaa_blend_bg"),
            layout: &pipelines.blend_layout,
            entries: &[
                bind::buffer(0, uniform),
                bind::view(1, inputs.scene),
                bind::view(2, &weights),
                bind::sampler(3, &pipelines.sampler),
                bind::view(4, inputs.adapted[0]),
                bind::view(5, inputs.adapted[1]),
            ],
        });
        let resolve_bg = std::array::from_fn(|written| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("smaa_resolve_bg"),
                layout: &pipelines.resolve_layout,
                entries: &[
                    bind::buffer(0, uniform),
                    bind::view(1, &frames[written]),
                    bind::view(2, &frames[1 - written]),
                    bind::view(3, inputs.depth),
                    bind::view(4, inputs.motion),
                    bind::sampler(5, &pipelines.sampler),
                    bind::view(6, &output),
                    bind::view(7, &speed[1 - written]),
                    bind::view(8, &speed[written]),
                    bind::view(9, inputs.adapted[0]),
                    bind::view(10, inputs.adapted[1]),
                ],
            })
        });
        let upscale_bg = [
            inputs.upscale.source(device, &frames[0]),
            inputs.upscale.source(device, &frames[1]),
            inputs.upscale.source(device, &output),
        ];
        Self {
            size: (width, height),
            edges,
            weights,
            mask,
            frames,
            output,
            edges_bg,
            weights_bg,
            blend_bg,
            resolve_bg,
            upscale_bg,
        }
    }
}

impl Gfx {
    pub(crate) fn smaa_pass(&self, frame: &mut FrameContext<'_>, t2x: bool) {
        let temporal = &self.temporal;
        let smaa = &temporal.smaa;
        let pipelines = smaa
            .pipelines
            .get_or_init(|| SmaaPipelines::new(&self.device, &self.queue));
        let size = (self.config.width, self.config.height);
        let mut targets = smaa.targets.borrow_mut();
        if targets.as_ref().is_none_or(|targets| targets.size != size) {
            *targets = Some(SmaaTargets::new(
                &self.device,
                pipelines,
                size,
                &SmaaInputs {
                    scene: &self.targets.hdr_view,
                    depth: &self.targets.depth_view,
                    motion: &temporal.motion,
                    adapted: self.auto_exposure.adapted_views(),
                    upscale: &self.spatial_upscale,
                },
            ));
            smaa.last_resolved.set(None);
        }
        let targets = targets.as_ref().expect("made above");

        if t2x && temporal.holding() && smaa.has_resolved() {
            frame.lens_output = targets.output.clone();
            self.spatial_upscale_from(frame, Some(&targets.upscale_bg[2]));
            return;
        }

        let index = temporal.frame.get();
        let written = (index % 2) as usize;
        let has_previous = t2x
            && temporal.history_valid.get()
            && smaa.last_resolved.get() == Some(index.wrapping_sub(1));
        let current = temporal.view_proj.get();
        let previous = temporal.previous_view_proj.get().unwrap_or(current);
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let automatic = self.auto_exposure_settings.get().0 && self.auto_exposure.is_primed();
        let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
        self.queue.write_buffer(
            &pipelines.uniform,
            0,
            bytemuck::bytes_of(&SmaaUniforms {
                sky_reprojection: (previous * current.inverse()).to_cols_array_2d(),
                metrics: [1.0 / width, 1.0 / height, width, height],
                render: self.rect_uv(self.world_rect()),
                subsample: if t2x {
                    T2X_SUBSAMPLES[written]
                } else {
                    [0.0; 4]
                },
                state: [
                    flag(!has_previous),
                    flag(temporal.sky_motion_written.replace(false)),
                    0.0,
                    0.0,
                ],
                exposure: [
                    self.exposure.get(),
                    flag(automatic),
                    self.auto_exposure.adapted_index() as f32,
                    0.0,
                ],
            }),
        );

        let [x, y, rect_width, rect_height] = self.world_rect();
        let mut fullscreen = |label: &'static str,
                              view: &wgpu::TextureView,
                              pipeline: &wgpu::RenderPipeline,
                              bind_group: &wgpu::BindGroup,
                              world_only: bool,
                              mask: Option<wgpu::LoadOp<u32>>| {
            let mut pass = frame
                .encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: mask.map(|load| {
                        wgpu::RenderPassDepthStencilAttachment {
                            view: &targets.mask,
                            depth_ops: None,
                            stencil_ops: Some(wgpu::Operations {
                                load,
                                store: wgpu::StoreOp::Store,
                            }),
                        }
                    }),
                    timestamp_writes: crate::render::gpu_scopes::render(label),
                    ..Default::default()
                });
            if world_only {
                pass.set_viewport(x, y, rect_width, rect_height, 0.0, 1.0);
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.set_stencil_reference(EDGE_MARK);
            pass.draw(0..3, 0..1);
        };
        fullscreen(
            "smaa_edges",
            &targets.edges,
            &pipelines.edges,
            &targets.edges_bg,
            true,
            Some(wgpu::LoadOp::Clear(0)),
        );
        fullscreen(
            "smaa_weights",
            &targets.weights,
            &pipelines.weights,
            &targets.weights_bg,
            true,
            Some(wgpu::LoadOp::Load),
        );
        fullscreen(
            "smaa_blend",
            &targets.frames[written],
            &pipelines.blend,
            &targets.blend_bg,
            false,
            None,
        );

        if !t2x {
            frame.lens_output = targets.frames[written].clone();
            self.spatial_upscale_from(frame, Some(&targets.upscale_bg[written]));
            return;
        }
        {
            let mut pass = frame
                .encoder
                .begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("smaa_resolve"),
                    timestamp_writes: crate::render::gpu_scopes::compute("smaa_resolve"),
                });
            pass.set_pipeline(&pipelines.resolve);
            pass.set_bind_group(0, &targets.resolve_bg[written], &[]);
            pass.dispatch_workgroups(size.0.div_ceil(TILE), size.1.div_ceil(TILE), 1);
        }
        smaa.last_resolved.set(Some(index));
        frame.lens_output = targets.output.clone();
        self.spatial_upscale_from(frame, Some(&targets.upscale_bg[2]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> naga::Module {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
        module
    }

    #[test]
    fn smaa_shaders_validate_and_share_uniforms() {
        for source in [EDGES_SHADER, WEIGHTS_SHADER, BLEND_SHADER, RESOLVE_SHADER] {
            let module = parse(source.get());
            let (_, uniforms) = module
                .global_variables
                .iter()
                .find(|(_, global)| global.name.as_deref() == Some("smaa"))
                .expect("the SMAA uniforms are bound");
            let mut layouter = naga::proc::Layouter::default();
            layouter
                .update(module.to_ctx())
                .expect("the module lays out");
            assert_eq!(
                layouter[uniforms.ty].size as usize,
                std::mem::size_of::<SmaaUniforms>()
            );
        }
    }

    #[test]
    fn lookup_tables_match_reference_sizes() {
        assert_eq!(AREA_TABLE.len() as u32, AREA_SIZE.0 * AREA_SIZE.1 * 2);
        assert_eq!(SEARCH_TABLE.len() as u32, SEARCH_SIZE.0 * SEARCH_SIZE.1);
    }

    #[test]
    fn t2x_jitter_centers_half_pixel_offset() {
        let [a, b] = T2X_JITTER;
        assert_eq!([a[0] + b[0], a[1] + b[1]], [0.0, 0.0]);
        assert_eq!([b[0] - a[0], b[1] - a[1]], [0.5, 0.5]);
    }
}
