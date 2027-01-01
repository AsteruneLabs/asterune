use std::cell::Cell;

use crate::headset;
use crate::render::gfx::Gfx;
use crate::render::schedule::Pass;
use crate::render::{buffers, schedule};

const GPU_TIMER_SLOTS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuPassTimings {
    pub pass_ms: [f32; Pass::COUNT],
    pub span_ms: f32,
}

impl Default for GpuPassTimings {
    fn default() -> Self {
        Self {
            pass_ms: [0.0; Pass::COUNT],
            span_ms: 0.0,
        }
    }
}

impl GpuPassTimings {
    pub fn total_ms(&self) -> f32 {
        self.pass_ms.iter().sum()
    }

    pub fn costliest(&self) -> Vec<(&'static str, f32)> {
        let mut passes: Vec<_> = schedule::FRAME
            .iter()
            .map(|spec| (spec.label, self.pass_ms[spec.pass.index()]))
            .filter(|(_, ms)| *ms >= 0.005)
            .collect();
        passes.sort_by(|a, b| b.1.total_cmp(&a.1));
        passes
    }
}

const _: () = assert!(Pass::COUNT <= 128);

const MAP_PENDING: u8 = 0;
const MAP_READY: u8 = 1;
const MAP_FAILED: u8 = 2;

struct GpuTimerSlot {
    buffer: wgpu::Buffer,
    mapping: std::sync::Arc<std::sync::atomic::AtomicU8>,
    in_flight: Cell<bool>,
    view: Cell<usize>,
    serial: Cell<u64>,
    stamped: Cell<u128>,
}

pub(crate) struct GpuTimer {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    slots: [GpuTimerSlot; GPU_TIMER_SLOTS],
    period_ns: f32,
    recording: Cell<Option<usize>>,
    next: Cell<usize>,
    latest: [Cell<Option<GpuPassTimings>>; 2],
    latest_serial: [Cell<u64>; 2],
    frames: [Cell<u64>; 2],
    every_frame: Cell<bool>,
    serial: Cell<u64>,
    stamped: Cell<u128>,
}

const SAMPLE_INTERVAL: u64 = 8;
const WARMUP_FRAMES: u64 = 16;

pub(super) fn samples(view_frame: u64, every_frame: bool) -> bool {
    every_frame
        || view_frame <= WARMUP_FRAMES
        || view_frame.is_multiple_of(SAMPLE_INTERVAL)
        || asterune_env::GPU_SCOPES.flag()
}

pub(super) fn gpu_timer_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let wanted = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
    if adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        adapter.features() & wanted
    } else {
        wgpu::Features::empty()
    }
}

impl GpuTimer {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        let wanted =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !device.features().contains(wanted) {
            return None;
        }
        let count = 2 * Pass::COUNT as u32;
        let size = u64::from(count) * std::mem::size_of::<u64>() as u64;
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("gpu_pass_timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_pass_timestamps_resolve"),
            size,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let slots = std::array::from_fn(|_| GpuTimerSlot {
            buffer: buffers::readback(device, "gpu_pass_timestamps_readback", size),
            mapping: Default::default(),
            in_flight: Cell::new(false),
            view: Cell::new(0),
            serial: Cell::new(0),
            stamped: Cell::new(0),
        });
        Some(Self {
            queries,
            resolve,
            slots,
            period_ns: queue.get_timestamp_period(),
            recording: Cell::new(None),
            next: Cell::new(0),
            latest: [Cell::new(None), Cell::new(None)],
            latest_serial: [Cell::new(0), Cell::new(0)],
            frames: [Cell::new(0), Cell::new(0)],
            every_frame: Cell::new(false),
            serial: Cell::new(0),
            stamped: Cell::new(0),
        })
    }

    pub(crate) fn begin_frame(&self, device: &wgpu::Device, view: usize, poll: bool) {
        if poll {
            let _ = device.poll(wgpu::PollType::Poll);
        }
        use std::sync::atomic::Ordering;
        for slot in self.slots.iter().filter(|slot| slot.in_flight.get()) {
            match slot.mapping.load(Ordering::Acquire) {
                MAP_READY => {
                    let view = slot.view.get();
                    if slot.serial.get() > self.latest_serial[view].get() {
                        self.latest[view].set(Some(self.read(slot)));
                        self.latest_serial[view].set(slot.serial.get());
                    }
                    slot.buffer.unmap();
                }
                MAP_FAILED => {}
                _ => continue,
            }
            slot.mapping.store(MAP_PENDING, Ordering::Release);
            slot.in_flight.set(false);
        }
        let serial = self.serial.get() + 1;
        self.serial.set(serial);
        let view_frame = self.frames[view].get() + 1;
        self.frames[view].set(view_frame);
        let sample = samples(view_frame, self.every_frame.get());
        let next = self.next.get();
        if !sample || self.slots[next].in_flight.get() {
            self.recording.set(None);
        } else {
            self.slots[next].serial.set(serial);
            self.slots[next].view.set(view);
            self.recording.set(Some(next));
            self.stamped.set(0);
            self.next.set((next + 1) % GPU_TIMER_SLOTS);
        }
    }

    pub(crate) fn sample_every_frame(&self, every_frame: bool) {
        self.every_frame.set(every_frame);
    }

    fn read(&self, slot: &GpuTimerSlot) -> GpuPassTimings {
        let view = slot
            .buffer
            .slice(..)
            .get_mapped_range()
            .expect("buffer readback must be mapped");
        let ticks: &[u64] = bytemuck::cast_slice(&view);
        let mut timings = GpuPassTimings::default();
        let stamped = slot.stamped.get();
        let (mut first, mut last) = (u64::MAX, 0u64);
        for (pass, [begin, end]) in ticks.as_chunks::<2>().0.iter().enumerate() {
            if stamped & (1 << pass) == 0 {
                continue;
            }
            let elapsed = end.saturating_sub(*begin);
            timings.pass_ms[pass] = elapsed as f32 * self.period_ns / 1_000_000.0;
            first = first.min(*begin);
            last = last.max(*end);
        }
        if last > first {
            timings.span_ms = (last - first) as f32 * self.period_ns / 1_000_000.0;
        }
        timings
    }

    pub(crate) fn stamp(&self, encoder: &mut wgpu::CommandEncoder, pass: Pass, end: bool) {
        if self.recording.get().is_some() {
            let index = 2 * pass.index() as u32 + u32::from(end);
            encoder.write_timestamp(&self.queries, index);
            if end {
                self.stamped.set(self.stamped.get() | (1 << pass.index()));
            }
        }
    }

    pub(crate) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(slot) = self.recording.get() else {
            return;
        };
        let count = 2 * Pass::COUNT as u32;
        self.slots[slot].stamped.set(self.stamped.get());
        encoder.resolve_query_set(&self.queries, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(
            &self.resolve,
            0,
            &self.slots[slot].buffer,
            0,
            self.resolve.size(),
        );
    }

    pub(crate) fn after_submit(&self) {
        let Some(index) = self.recording.take() else {
            return;
        };
        let slot = &self.slots[index];
        slot.in_flight.set(true);
        let mapping = std::sync::Arc::clone(&slot.mapping);
        slot.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let state = if result.is_ok() {
                    MAP_READY
                } else {
                    MAP_FAILED
                };
                mapping.store(state, std::sync::atomic::Ordering::Release);
            });
    }
}

impl Gfx {
    pub fn gpu_pass_timings(&self) -> Option<GpuPassTimings> {
        let Some(timer) = self.gpu_timer.as_ref() else {
            return self.gpu_scopes.as_ref()?.latest();
        };
        let mut timings = timer.latest[0].get()?;
        if headset::active() {
            let right = timer.latest[1].get()?;
            for (left, right) in timings.pass_ms.iter_mut().zip(right.pass_ms) {
                *left += right;
            }
            timings.span_ms += right.span_ms;
        }
        Some(timings)
    }
}

#[cfg(test)]
mod tests {
    use bytemuck::Zeroable;

    use super::*;
    use crate::render::depth::perspective_reverse_z;
    use crate::render::effects;
    use crate::render::geometry::mesh::{Geometry, GpuMesh};
    use crate::render::gui::GuiRenderData;
    use crate::render::particles::particle_batch::ParticleBatcher;
    use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};

    #[test]
    fn steady_state_samples_once_per_interval() {
        let sampled: Vec<u64> = (1..=40).filter(|&frame| samples(frame, false)).collect();
        let expected: Vec<u64> = (1..=16).chain([24, 32, 40]).collect();
        if !asterune_env::GPU_SCOPES.flag() {
            assert_eq!(sampled, expected);
        }
    }

    #[test]
    fn every_frame_samples_past_warmup() {
        assert!((17..=40).all(|frame| samples(frame, true)));
    }

    #[test]
    fn gpu_timer_reports_pass_costs() {
        let Ok(mut gfx) = Gfx::new_offscreen(64, 64) else {
            eprintln!("skipping GPU timing: no compatible GPU adapter");
            return;
        };
        if gfx.gpu_timer.is_none() {
            eprintln!("skipping GPU timing: this adapter cannot timestamp inside an encoder");
            return;
        }
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let cube = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(cube.clone());
        let mesh = GpuMesh::new(&gfx, cube, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -4.0)),
        );
        let view_projection = perspective_reverse_z(1.0, 1.0, 0.1, 100.0);
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_projection.to_cols_array_2d();
        camera.key_color = [1.0, 1.0, 1.0, 1.0];
        for eye in (0..50).map(|i| i % 2) {
            gfx.set_secondary_view(eye == 1);
            gfx.write_frame_uniforms(
                &camera,
                &SkyUniforms {
                    ndc_to_ray: sky_ray_matrix(view_projection),
                    ..Default::default()
                },
            );
            gfx.render(
                std::iter::once(&mesh),
                None,
                &particles,
                &GuiRenderData::default(),
                glam::Vec3::ZERO,
                view_projection,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        }
        let timer = gfx.gpu_timer.as_ref().unwrap();
        for eye in 0..2 {
            assert!(timer.latest[eye].get().unwrap().pass_ms[Pass::Opaque.index()] > 0.0);
            assert!(
                timer.latest_serial[eye].get() > 32,
                "eye {eye} must keep sampling past frame 16 (serial={})",
                timer.latest_serial[eye].get()
            );
        }
        assert_ne!(timer.latest_serial[0].get(), timer.latest_serial[1].get());
        let timings = gfx.gpu_pass_timings().expect("a frame has been read back");
        assert!(timings.pass_ms[Pass::Opaque.index()] > 0.0, "{timings:?}");
        assert!(timings.pass_ms[Pass::Tonemap.index()] > 0.0, "{timings:?}");
        #[cfg(feature = "render-post")]
        assert!(
            timings.pass_ms[Pass::DepthOfField.index()] < 0.05,
            "{timings:?}"
        );
        assert!(timings.total_ms() < 1_000.0, "{timings:?}");
    }
}
