use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::render::effects::{MAX_LOCAL_SHADOW_CASTERS, MAX_PROJECTED_SHADOW_LAYERS};
use crate::render::gfx::pipeline_cache;
use crate::render::shaders::Wgsl;
use crate::render::{bind, buffers, layout};

const SHADER: Wgsl = Wgsl::new(|| wgsl!("light_sight"));

const LAMPS: usize = MAX_LOCAL_SHADOW_CASTERS + MAX_PROJECTED_SHADOW_LAYERS;
const _: () = assert!(LAMPS == 24);

const BLOCK: u32 = 8;

const IDLE: u8 = 0;
const READY: u8 = 1;
const FAILED: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SightFrame {
    ndc_to_world: [[f32; 4]; 4],
    viewport: [f32; 4],
    pixel: [u32; 4],
    lamps: [[f32; 4]; LAMPS],
    views: [[[f32; 4]; 4]; MAX_PROJECTED_SHADOW_LAYERS],
}

struct Slot {
    buffer: wgpu::Buffer,
    in_flight: Cell<bool>,
    state: Arc<AtomicU8>,
    lamps: RefCell<[Vec<(Vec3, f32)>; 2]>,
}

pub(crate) struct LightSight {
    pipeline: wgpu::ComputePipeline,
    uniform: wgpu::Buffer,
    seen: wgpu::Buffer,
    group: wgpu::BindGroup,
    slots: [Slot; 4],
    recording: Cell<Option<usize>>,
    frame: Cell<u32>,
}

impl LightSight {
    pub(crate) fn new(device: &wgpu::Device, pyramid: &wgpu::BindGroupLayout) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("light_sight_bgl"),
            entries: &[layout::uniform(0, compute), layout::storage_mut(1, compute)],
        });
        let module = crate::render::builtin_shaders::module(device, "light_sight", SHADER.get());
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("light_sight"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("light_sight_layout"),
                    bind_group_layouts: &[Some(&group_layout), Some(pyramid)],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("look"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let uniform = buffers::uniform(device, "light_sight_frame", size_of::<SightFrame>() as u64);
        let seen = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("light_sight_seen"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light_sight_bg"),
            layout: &group_layout,
            entries: &[bind::buffer(0, &uniform), bind::buffer(1, &seen)],
        });
        Self {
            pipeline,
            uniform,
            seen,
            group,
            slots: std::array::from_fn(|_| Slot {
                buffer: buffers::readback(device, "light_sight_readback", 4),
                in_flight: Cell::new(false),
                state: Arc::new(AtomicU8::new(IDLE)),
                lamps: RefCell::default(),
            }),
            recording: Cell::new(None),
            frame: Cell::new(0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn look(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pyramid: &wgpu::BindGroup,
        size: [u32; 2],
        viewport: [f32; 4],
        view_proj: Mat4,
        lamps: [&[(Vec3, f32)]; 2],
        views: &[Mat4],
    ) {
        if self.recording.get().is_some() {
            return;
        }
        let Some(index) = self.slots.iter().position(|slot| !slot.in_flight.get()) else {
            return;
        };
        let mut looked = self.slots[index].lamps.borrow_mut();
        for (looked, lamps) in looked.iter_mut().zip(lamps) {
            looked.clear();
            looked.extend_from_slice(lamps);
        }
        if lamps.iter().all(|lamps| lamps.is_empty()) {
            return;
        }
        let turn = self.frame.get();
        self.frame.set(turn.wrapping_add(1));
        let pixel = turn.wrapping_mul(37) % (BLOCK * BLOCK);
        let mut frame = SightFrame {
            ndc_to_world: view_proj.inverse().to_cols_array_2d(),
            viewport,
            pixel: [pixel % BLOCK, pixel / BLOCK, 0, 0],
            lamps: [[0.0; 4]; LAMPS],
            views: [[[0.0; 4]; 4]; MAX_PROJECTED_SHADOW_LAYERS],
        };
        let (point, projected) = frame.lamps.split_at_mut(MAX_LOCAL_SHADOW_CASTERS);
        for (slots, lamps) in [point, projected].into_iter().zip(lamps) {
            for (slot, (position, range)) in slots.iter_mut().zip(lamps) {
                *slot = position.extend(*range).to_array();
            }
        }
        for (slot, view) in frame.views.iter_mut().zip(views) {
            *slot = view.to_cols_array_2d();
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&frame));
        encoder.clear_buffer(&self.seen, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("light_sight"),
                timestamp_writes: crate::render::gpu_scopes::compute("light_sight"),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_bind_group(1, pyramid, &[]);
            let groups = |pixels: u32| pixels.div_ceil(BLOCK * 8);
            pass.dispatch_workgroups(groups(size[0]), groups(size[1]), 1);
        }
        encoder.copy_buffer_to_buffer(&self.seen, 0, &self.slots[index].buffer, 0, 4);
        self.recording.set(Some(index));
    }

    pub(crate) fn after_submit(&self) {
        let Some(index) = self.recording.take() else {
            return;
        };
        let slot = &self.slots[index];
        slot.in_flight.set(true);
        let state = Arc::clone(&slot.state);
        slot.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                state.store(
                    if result.is_ok() { READY } else { FAILED },
                    Ordering::Release,
                );
            });
    }

    pub(crate) fn answers(&self, mut each: impl FnMut(&[Vec<(Vec3, f32)>; 2], [u32; 2])) {
        for slot in &self.slots {
            match slot.state.swap(IDLE, Ordering::Acquire) {
                READY => {
                    let seen = slot
                        .buffer
                        .get_mapped_range(..)
                        .ok()
                        .map(|bytes| bytemuck::pod_read_unaligned::<u32>(&bytes));
                    if let Some(seen) = seen {
                        each(
                            &slot.lamps.borrow(),
                            [seen, seen >> MAX_LOCAL_SHADOW_CASTERS],
                        );
                    }
                    slot.buffer.unmap();
                    slot.in_flight.set(false);
                }
                FAILED => slot.in_flight.set(false),
                _ => {}
            }
        }
    }
}
