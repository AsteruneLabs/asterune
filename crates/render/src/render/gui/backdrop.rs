use std::cell::Cell;

use crate::render::gfx::pipeline_cache;
use crate::render::layout::Shape;
use crate::render::shaders::Wgsl;
use crate::render::{bind, layout};

const SHADER: Wgsl = Wgsl::new(|| wgsl!("gui_backdrop"));

pub(super) const MAX_LEVELS: usize = 6;

pub(super) const MAX_CAPTURES: usize = 8;

const STEPS_PER_CAPTURE: usize = MAX_LEVELS * 2 - 1;
const CAPTURE_SLOTS: usize = MAX_CAPTURES * 2;
const BLUR_STEP_STRIDE: usize = 256;

const LEVEL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(super) fn levels_for(reach: f32) -> usize {
    if reach <= 0.0 {
        return 0;
    }
    ((reach / 2.0).max(1.0).log2().ceil() as usize).clamp(1, MAX_LEVELS)
}

struct Level {
    view: wgpu::TextureView,
    size: (u32, u32),
}

struct Chain {
    size: (u32, u32),
    copy_format: wgpu::TextureFormat,
    copy: wgpu::Texture,
    copy_view: wgpu::TextureView,
    levels: Vec<Level>,
    down: Vec<wgpu::BindGroup>,
    up: Vec<wgpu::BindGroup>,
}

fn level_size(size: (u32, u32), level: usize) -> (u32, u32) {
    (
        (size.0 >> (level + 1)).max(1),
        (size.1 >> (level + 1)).max(1),
    )
}

/// How far from a pixel a blur reaching `reach` over a picture of `size` looks.
pub(super) fn support(size: (u32, u32), reach: f32) -> [u32; 2] {
    let levels = levels_for(reach);
    if levels == 0 {
        return [0; 2];
    }
    let axis = |of: fn((u32, u32)) -> u32| {
        let pitch = |level: usize| of(size) as f32 / of(level_size(size, level)) as f32;
        let halved = 1.0 + (1..levels).map(|level| pitch(level - 1)).sum::<f32>();
        let doubled = (1..levels).map(pitch).sum::<f32>();
        (2.0 * halved + 3.0 * doubled + pitch(0)).ceil() as u32
    };
    [axis(|size| size.0), axis(|size| size.1)]
}

impl Chain {
    fn level_region(&self, level: usize, [x, y, w, h]: [u32; 4]) -> [u32; 4] {
        let size = self.levels[level].size;
        let axis = |start: u32, length: u32, full: u32, texels: u32| {
            let scaled = |at: u32| u64::from(at) * u64::from(texels);
            let first = scaled(start) / u64::from(full);
            let end = scaled(start + length).div_ceil(u64::from(full));
            (first as u32, (end - first) as u32)
        };
        let (x, w) = axis(x, w, self.size.0, size.0);
        let (y, h) = axis(y, h, self.size.1, size.1);
        [x, y, w, h]
    }
}

pub(super) struct GuiBackdrop {
    format: wgpu::TextureFormat,
    place_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    down: wgpu::ComputePipeline,
    up: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    place: wgpu::RenderPipeline,
    blur_steps: wgpu::Buffer,
    capture_slot: Cell<usize>,
    chain: Option<Chain>,
}

pub(super) struct OpenLayer<'a> {
    pub(super) binding: &'a wgpu::BindGroup,
    pub(super) bounds: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Step {
    texel: [f32; 2],
    _padding: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurStep {
    texel: [f32; 2],
    inv_dst: [f32; 2],
    origin: [u32; 2],
    extent: [u32; 2],
}

impl GuiBackdrop {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let place_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui_backdrop_place_layout"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui_backdrop_blur_layout"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::COMPUTE),
                layout::sampler(1, wgpu::ShaderStages::COMPUTE),
                layout::storage_texture(3, wgpu::ShaderStages::COMPUTE, LEVEL_FORMAT),
                layout::uniform(4, wgpu::ShaderStages::COMPUTE).dynamic_offset(),
            ],
        });
        let shader = crate::render::builtin_shaders::module(device, "gui_backdrop_shader", SHADER);
        let blur_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gui_backdrop_blur_pipeline_layout"),
            bind_group_layouts: &[Some(&blur_layout)],
            immediate_size: 0,
        });
        let compute = |entry: &str, label: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&blur_pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let down = compute("cs_down", "gui_backdrop_down");
        let up = compute("cs_up", "gui_backdrop_up");
        let place_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gui_backdrop_place_pipeline_layout"),
                bind_group_layouts: &[Some(&place_layout)],
                immediate_size: 0,
            });
        let place = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gui_backdrop_place"),
            layout: Some(&place_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_place"),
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
            cache: pipeline_cache::current().as_ref(),
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gui_backdrop_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blur_steps = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui_backdrop_blur_steps"),
            size: (CAPTURE_SLOTS * STEPS_PER_CAPTURE * BLUR_STEP_STRIDE) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            format,
            place_layout,
            blur_layout,
            down,
            up,
            sampler,
            place,
            blur_steps,
            capture_slot: Cell::new(0),
            chain: None,
        }
    }

    pub(super) fn layer_binding(
        &self,
        device: &wgpu::Device,
        picture: &wgpu::TextureView,
    ) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gui_backdrop_layer_share"),
            size: std::mem::size_of::<Step>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gui_backdrop_layer"),
            layout: &self.place_layout,
            entries: &[
                bind::view(0, picture),
                bind::sampler(1, &self.sampler),
                bind::buffer(2, &buffer),
            ],
        });
        (buffer, bind_group)
    }

    pub(super) fn place_layer(
        queue: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        bounds: [u32; 4],
        texture: (u32, u32),
    ) {
        let step = Step {
            texel: [
                bounds[2] as f32 / texture.0.max(1) as f32,
                bounds[3] as f32 / texture.1.max(1) as f32,
            ],
            _padding: [0.0; 2],
        };
        queue.write_buffer(buffer, 0, bytemuck::bytes_of(&step));
    }

    pub(super) fn can_capture(target: &wgpu::Texture) -> bool {
        target.usage().contains(wgpu::TextureUsages::COPY_SRC) && target.sample_count() == 1
    }

    pub(super) fn fit(&mut self, device: &wgpu::Device, target: &wgpu::Texture) -> bool {
        let size = (target.width().max(1), target.height().max(1));
        let copy_format = target.format();
        if self
            .chain
            .as_ref()
            .is_some_and(|chain| chain.size == size && chain.copy_format == copy_format)
        {
            return false;
        }
        self.chain = Some(self.make_chain(device, size, copy_format));
        true
    }

    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.chain
            .as_ref()
            .and_then(|chain| chain.levels.first())
            .map(|level| &level.view)
    }

    pub(super) fn sharp_view(&self) -> Option<&wgpu::TextureView> {
        self.chain.as_ref().map(|chain| &chain.copy_view)
    }

    pub(super) fn capture(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        reach: f32,
        open: &[OpenLayer<'_>],
        region: Option<[u32; 4]>,
    ) {
        let Some(chain) = &self.chain else {
            return;
        };
        let levels = levels_for(reach).min(chain.levels.len());
        if levels == 0 {
            return;
        }
        let whole = [0, 0, chain.size.0, chain.size.1];
        let [x, y, w, h] = match region {
            None => whole,
            Some([_, _, 0, _] | [_, _, _, 0]) => return,
            Some([x, y, w, h]) => {
                let [across, down] = support(chain.size, reach);
                let (left, top) = (x.saturating_sub(across), y.saturating_sub(down));
                let right = (x + w + across).min(chain.size.0);
                let bottom = (y + h + down).min(chain.size.1);
                [left, top, right - left, bottom - top]
            }
        };
        let origin = wgpu::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                origin,
                ..target.as_image_copy()
            },
            wgpu::TexelCopyTextureInfo {
                origin,
                ..chain.copy.as_image_copy()
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let read = [x, y, w, h];
        for layer in open {
            let [x, y, w, h] = layer.bounds;
            if w == 0 || h == 0 || x + w > chain.size.0 || y + h > chain.size.1 {
                continue;
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gui_backdrop_place"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &chain.copy_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::render::gpu_scopes::render("gui_backdrop_place"),
                ..Default::default()
            });
            pass.set_pipeline(&self.place);
            pass.set_bind_group(0, layer.binding, &[]);
            pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(read[0], read[1], read[2], read[3]);
            pass.draw(0..3, 0..1);
        }

        let slot = self.capture_slot.get();
        self.capture_slot.set((slot + 1) % CAPTURE_SLOTS);
        let base = slot * STEPS_PER_CAPTURE * BLUR_STEP_STRIDE;
        let halvings = (0..levels).map(|level| (level.checked_sub(1), level));
        let doublings = (1..levels).rev().map(|level| (Some(level), level - 1));
        let mut uniforms = [0u8; STEPS_PER_CAPTURE * BLUR_STEP_STRIDE];
        let mut steps = Vec::with_capacity(STEPS_PER_CAPTURE);
        for (index, (source, level)) in halvings.chain(doublings).enumerate() {
            let source = source.map_or(chain.size, |level| chain.levels[level].size);
            let size = chain.levels[level].size;
            let [x, y, w, h] = chain.level_region(level, read);
            let step = BlurStep {
                texel: [1.0 / source.0 as f32, 1.0 / source.1 as f32],
                inv_dst: [1.0 / size.0 as f32, 1.0 / size.1 as f32],
                origin: [x, y],
                extent: [w, h],
            };
            let at = index * BLUR_STEP_STRIDE;
            uniforms[at..at + size_of::<BlurStep>()].copy_from_slice(bytemuck::bytes_of(&step));
            steps.push(((base + at) as u32, [w.div_ceil(8), h.div_ceil(8)]));
        }
        queue.write_buffer(
            &self.blur_steps,
            base as u64,
            &uniforms[..steps.len() * BLUR_STEP_STRIDE],
        );

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gui_backdrop_blur"),
            timestamp_writes: crate::render::gpu_scopes::compute("gui_backdrop_blur"),
        });
        let (halvings, doublings) = steps.split_at(levels);
        pass.set_pipeline(&self.down);
        for (group, &(offset, [across, down])) in chain.down.iter().zip(halvings) {
            pass.set_bind_group(0, group, &[offset]);
            pass.dispatch_workgroups(across, down, 1);
        }
        pass.set_pipeline(&self.up);
        for (group, &(offset, [across, down])) in chain.up[..levels - 1].iter().rev().zip(doublings)
        {
            pass.set_bind_group(0, group, &[offset]);
            pass.dispatch_workgroups(across, down, 1);
        }
    }

    fn make_chain(
        &self,
        device: &wgpu::Device,
        size: (u32, u32),
        copy_format: wgpu::TextureFormat,
    ) -> Chain {
        let view_formats: &[wgpu::TextureFormat] = if copy_format == self.format {
            &[]
        } else {
            std::slice::from_ref(&self.format)
        };
        let copy = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gui_backdrop_copy"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: copy_format,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats,
            texture_binding_view_dimension: None,
        });
        let copy_view = copy.create_view(&wgpu::TextureViewDescriptor {
            label: Some("gui_backdrop_copy_view"),
            format: Some(self.format),
            ..Default::default()
        });
        let levels: Vec<Level> = (0..MAX_LEVELS)
            .map(|index| {
                let size = level_size(size, index);
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("gui_backdrop_level"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: LEVEL_FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                Level {
                    view: texture.create_view(&Default::default()),
                    size,
                }
            })
            .collect();
        let group = |source: &wgpu::TextureView, dest: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gui_backdrop_blur_bg"),
                layout: &self.blur_layout,
                entries: &[
                    bind::view(0, source),
                    bind::sampler(1, &self.sampler),
                    bind::view(3, dest),
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.blur_steps,
                            offset: 0,
                            size: wgpu::BufferSize::new(size_of::<BlurStep>() as u64),
                        }),
                    },
                ],
            })
        };
        let down: Vec<wgpu::BindGroup> = (0..MAX_LEVELS)
            .map(|index| {
                if index == 0 {
                    group(&copy_view, &levels[0].view)
                } else {
                    group(&levels[index - 1].view, &levels[index].view)
                }
            })
            .collect();
        let up: Vec<wgpu::BindGroup> = (1..MAX_LEVELS)
            .map(|index| group(&levels[index].view, &levels[index - 1].view))
            .collect();
        Chain {
            size,
            copy_format,
            copy,
            copy_view,
            levels,
            down,
            up,
        }
    }
}
