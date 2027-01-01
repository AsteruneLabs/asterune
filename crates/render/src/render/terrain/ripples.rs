use std::cell::Cell;

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Vec2, Vec3};

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

use super::waterside::Waterside;

/// Texels along the square. Must match `SIDE` in the shader.
const SIDE: u32 = 256;
const CELL: f32 = 0.25;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const MOST_STIRS: usize = 64;
pub const STIR_REACH: f32 = SIDE as f32 * CELL * 0.5;
const LASTING: f32 = 14.0;
const LONGEST_STEP: f32 = 1.0 / 30.0;

/// Something that is in the water. Must match `Stir` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Stir {
    pub before: [f32; 2],
    pub now: [f32; 2],
    pub along: [f32; 2],
    pub deep: [f32; 2],
    pub radius: f32,
    pub foam: f32,
    pub unused: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Step {
    corner: [i32; 2],
    before: [i32; 2],
    seconds: f32,
    cell: f32,
    stirs: u32,
    unused: u32,
}

pub(crate) struct Ripples {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    step: wgpu::Buffer,
    stirs: wgpu::Buffer,
    kept: wgpu::Texture,
    made: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    corner: Cell<Option<IVec2>>,
    left: Cell<f32>,
    pending: Cell<bool>,
}

impl Ripples {
    pub(crate) fn new(device: &wgpu::Device, waterside: &Waterside) -> Self {
        let texture = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: SIDE,
                    height: SIDE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let kept = texture(
            "ripples",
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
        );
        let made = texture(
            "ripples_made",
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let view = kept.create_view(&Default::default());
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ripples"),
            entries: &[
                layout::uniform(0, compute),
                layout::uniform(1, compute),
                layout::storage(2, compute),
                layout::texture(3, compute).unfilterable(),
                layout::texture(4, compute),
                layout::sampler(5, compute),
                layout::storage_texture(6, compute, FORMAT),
            ],
        });
        let step = buffers::uniform(device, "ripples_step", std::mem::size_of::<Step>() as u64);
        let stirs = buffers::storage(
            device,
            "ripples_stirs",
            (MOST_STIRS * std::mem::size_of::<Stir>()) as u64,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ripples"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ripples"),
            layout: &layout,
            entries: &[
                bind::buffer(0, &step),
                bind::buffer(1, &waterside.window),
                bind::buffer(2, &stirs),
                bind::view(3, &view),
                bind::view(4, &waterside.current),
                bind::sampler(5, &sampler),
                bind::view(6, &made.create_view(&Default::default())),
            ],
        });
        let shader = crate::render::builtin_shaders::module(device, "ripples", wgsl!("ripples"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ripples"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ripples"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        Self {
            pipeline,
            group,
            step,
            stirs,
            kept,
            made,
            view,
            corner: Cell::new(None),
            left: Cell::new(0.0),
            pending: Cell::new(false),
        }
    }

    pub(crate) fn stir(&self, queue: &wgpu::Queue, eye: Vec3, seconds: f32, stirs: &[Stir]) {
        if seconds <= 0.0 {
            return;
        }
        let stirs = &stirs[..stirs.len().min(MOST_STIRS)];
        let left = if stirs.is_empty() {
            self.left.get() - seconds
        } else {
            LASTING
        };
        self.left.set(left.max(0.0));
        if left <= 0.0 {
            self.corner.set(None);
            return;
        }
        let middle = (Vec2::new(eye.x, eye.z) / CELL).floor().as_ivec2();
        let corner = middle - SIDE as i32 / 2;
        let before = self.corner.replace(Some(corner));
        let before = before.unwrap_or(corner + 2 * SIDE as i32);
        let step = Step {
            corner: corner.to_array(),
            before: before.to_array(),
            seconds: seconds.min(LONGEST_STEP),
            cell: CELL,
            stirs: stirs.len() as u32,
            unused: 0,
        };
        queue.write_buffer(&self.step, 0, bytemuck::bytes_of(&step));
        queue.write_buffer(&self.stirs, 0, bytemuck::cast_slice(stirs));
        self.pending.set(true);
    }

    pub(crate) fn place(&self) -> [f32; 4] {
        self.corner.get().map_or([0.0; 4], |corner| {
            let corner = corner.as_vec2() * CELL;
            [corner.x, corner.y, 1.0 / (SIDE as f32 * CELL), 1.0]
        })
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder) {
        if !self.pending.replace(false) {
            return;
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("ripples"),
                timestamp_writes: crate::render::gpu_scopes::compute("ripples"),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups(SIDE / 8, SIDE / 8, 1);
        }
        encoder.copy_texture_to_texture(
            self.made.as_image_copy(),
            self.kept.as_image_copy(),
            self.kept.size(),
        );
    }
}

#[cfg(test)]
mod tests;
