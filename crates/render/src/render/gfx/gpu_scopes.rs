use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::render::gfx::gpu_timer::{self, GpuPassTimings};
use crate::render::schedule::Pass;

const PASSES: u32 = 256;
const SLOTS: usize = 4;

const PENDING: u8 = 0;
const READY: u8 = 1;
const FAILED: u8 = 2;

type Name = (Option<Pass>, &'static str);

struct Slot {
    buffer: wgpu::Buffer,
    labels: Vec<Name>,
    state: Arc<AtomicU8>,
    in_flight: bool,
    main_view: bool,
}

struct Recording {
    queries: &'static wgpu::QuerySet,
    labels: Vec<Name>,
    stage: Option<Pass>,
}

#[derive(Default)]
struct Totals {
    passes: HashMap<Name, (f64, u64)>,
    frames: u64,
}

thread_local! {
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
    static TOTALS: RefCell<Totals> = RefCell::default();
}

struct Queries(*mut wgpu::QuerySet);

impl Queries {
    fn new(queries: wgpu::QuerySet) -> Self {
        Self(Box::into_raw(Box::new(queries)))
    }

    fn get(&self) -> &'static wgpu::QuerySet {
        // SAFETY: made by `Box::into_raw`, freed only by `Drop`. The
        // references go into pass descriptors, which wgpu reads (keeping a
        // handle of its own) before `begin_*_pass` returns, and into
        // `RECORDING`, which `Frame` clears before the renderer can go.
        unsafe { &*self.0 }
    }
}

impl Drop for Queries {
    fn drop(&mut self) {
        // SAFETY: from `Box::into_raw`, and dropped once.
        drop(unsafe { Box::from_raw(self.0) });
    }
}

pub(crate) struct GpuScopes {
    queries: Queries,
    resolve: wgpu::Buffer,
    slots: RefCell<Vec<Slot>>,
    recording: Cell<Option<usize>>,
    next_slot: Cell<usize>,
    period_ns: f32,
    reported: bool,
    overlap: bool,
    every_frame: Cell<bool>,
    frames: Cell<u64>,
    latest: Cell<Option<GpuPassTimings>>,
}

pub(crate) struct Frame;

impl Drop for Frame {
    fn drop(&mut self) {
        RECORDING.set(None);
    }
}

impl GpuScopes {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        let features = device.features();
        let reported = asterune_env::GPU_SCOPES.flag();
        let overlap = !features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
        if !features.contains(wgpu::Features::TIMESTAMP_QUERY) || !(reported || overlap) {
            return None;
        }
        let count = 2 * PASSES;
        let size = u64::from(count) * 8;
        let slots = (0..SLOTS)
            .map(|_| Slot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gpu_scopes_readback"),
                    size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                labels: Vec::new(),
                state: Arc::new(AtomicU8::new(PENDING)),
                in_flight: false,
                main_view: false,
            })
            .collect();
        if reported {
            tracing::info!("GPU scopes on: every labelled pass is timed");
        }
        Some(Self {
            queries: Queries::new(device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("gpu_scopes"),
                ty: wgpu::QueryType::Timestamp,
                count,
            })),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu_scopes_resolve"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            slots: RefCell::new(slots),
            recording: Cell::new(None),
            next_slot: Cell::new(0),
            period_ns: queue.get_timestamp_period(),
            reported,
            overlap,
            every_frame: Cell::new(false),
            frames: Cell::new(0),
            latest: Cell::new(None),
        })
    }

    pub(crate) fn sample_every_frame(&self, every_frame: bool) {
        self.every_frame.set(every_frame);
    }

    pub(crate) fn latest(&self) -> Option<GpuPassTimings> {
        self.latest.get()
    }

    pub(crate) fn begin_frame(&self, main_view: bool) -> Frame {
        let mut slots = self.slots.borrow_mut();
        for slot in slots.iter_mut().filter(|slot| slot.in_flight) {
            match slot.state.load(Ordering::Acquire) {
                READY => {
                    self.read(slot);
                    slot.buffer.unmap();
                }
                FAILED => {}
                _ => continue,
            }
            slot.state.store(PENDING, Ordering::Release);
            slot.in_flight = false;
        }
        let sampled = if self.reported {
            true
        } else if main_view {
            self.frames.set(self.frames.get() + 1);
            gpu_timer::samples(self.frames.get(), self.every_frame.get())
        } else {
            false
        };
        let next = self.next_slot.get();
        self.recording
            .set((sampled && !slots[next].in_flight).then_some(next));
        if self.recording.get().is_some() {
            let slot = &mut slots[next];
            slot.main_view = main_view;
            slot.labels.clear();
            RECORDING.set(Some(Recording {
                queries: self.queries.get(),
                labels: std::mem::take(&mut slot.labels),
                stage: None,
            }));
        }
        Frame
    }

    fn read(&self, slot: &Slot) {
        let view = slot
            .buffer
            .slice(..)
            .get_mapped_range()
            .expect("buffer readback must be mapped");
        let ticks: &[u64] = bytemuck::cast_slice(&view);
        let spans = &ticks.as_chunks::<2>().0[..slot.labels.len()];
        let busy = busy_ticks(spans, self.overlap);
        let ms = |ticks: u64| ticks as f32 * self.period_ns / 1_000_000.0;
        if self.reported {
            TOTALS.with_borrow_mut(|totals| {
                for (label, ticks) in slot.labels.iter().zip(&busy) {
                    let total = totals.passes.entry(*label).or_insert((0.0, 0));
                    total.0 += f64::from(ms(*ticks));
                    total.1 += 1;
                }
                totals.frames += 1;
            });
        }
        if slot.main_view {
            let mut timings = GpuPassTimings::default();
            for ((stage, _), ticks) in slot.labels.iter().zip(&busy) {
                if let Some(stage) = stage {
                    timings.pass_ms[stage.index()] += ms(*ticks);
                }
            }
            let timed = || spans.iter().filter(|span| written(span));
            let first = timed().map(|span| span[0]).min().unwrap_or(0);
            let last = timed().map(|span| span[1]).max().unwrap_or(0);
            timings.span_ms = ms(last - first);
            self.latest.set(Some(timings));
        }
    }

    pub(crate) fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(slot) = self.recording.get() else {
            return;
        };
        let labels = RECORDING
            .take()
            .map_or_else(Vec::new, |recording| recording.labels);
        let slot = &mut self.slots.borrow_mut()[slot];
        let count = 2 * labels.len() as u32;
        if count > 0 {
            encoder.resolve_query_set(self.queries.get(), 0..count, &self.resolve, 0);
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &slot.buffer, 0, u64::from(count) * 8);
        }
        slot.labels = labels;
    }

    pub(crate) fn after_submit(&self) {
        let Some(index) = self.recording.take() else {
            return;
        };
        self.next_slot.set((index + 1) % SLOTS);
        let slot = &mut self.slots.borrow_mut()[index];
        if slot.labels.is_empty() {
            return;
        }
        slot.in_flight = true;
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
}

fn written(&[begin, end]: &[u64; 2]) -> bool {
    begin > 0 && end >= begin && end != u64::MAX
}

fn busy_ticks(spans: &[[u64; 2]], overlap: bool) -> Vec<u64> {
    let mut busy = vec![0; spans.len()];
    let mut order: Vec<usize> = (0..spans.len())
        .filter(|&index| written(&spans[index]))
        .collect();
    if overlap {
        order.sort_by_key(|&index| spans[index][1]);
    }
    let mut covered = 0;
    for index in order {
        let [begin, end] = spans[index];
        busy[index] = end.saturating_sub(begin.max(covered));
        if overlap {
            covered = end;
        }
    }
    busy
}

fn next(label: &'static str) -> Option<(&'static wgpu::QuerySet, u32)> {
    RECORDING.with_borrow_mut(|recording| {
        let recording = recording.as_mut()?;
        let index = recording.labels.len() as u32;
        if index >= PASSES {
            return None;
        }
        recording.labels.push((recording.stage, label));
        Some((recording.queries, 2 * index))
    })
}

pub(crate) fn compute(label: &'static str) -> Option<wgpu::ComputePassTimestampWrites<'static>> {
    let (query_set, first) = next(label)?;
    Some(wgpu::ComputePassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: Some(first),
        end_of_pass_write_index: Some(first + 1),
    })
}

pub(crate) fn render(label: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'static>> {
    let (query_set, first) = next(label)?;
    Some(wgpu::RenderPassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: Some(first),
        end_of_pass_write_index: Some(first + 1),
    })
}

pub(crate) fn set_stage(stage: Option<Pass>) {
    RECORDING.with_borrow_mut(|recording| {
        if let Some(recording) = recording {
            recording.stage = stage;
        }
    });
}

pub fn reset() {
    TOTALS.take();
}

pub fn report() -> Vec<(&'static str, &'static str, f64, f64)> {
    TOTALS.with_borrow(|totals| {
        if totals.frames == 0 {
            return Vec::new();
        }
        let frames = totals.frames as f64;
        let mut passes: Vec<_> = totals
            .passes
            .iter()
            .map(|((stage, label), (ms, count))| {
                (
                    stage.map_or("", Pass::label),
                    *label,
                    ms / frames,
                    *count as f64 / frames,
                )
            })
            .collect();
        passes.sort_by(|a, b| b.2.total_cmp(&a.2));
        passes
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_passes_share_busy_time() {
        let spans = [[10, 50], [20, 90], [30, 60], [100, 110]];
        assert_eq!(busy_ticks(&spans, true), [40, 30, 10, 10]);
        assert_eq!(busy_ticks(&spans, false), [40, 70, 30, 10]);
    }

    #[test]
    fn unwritten_timestamps_contribute_zero() {
        let spans = [[0, 0], [u64::MAX, u64::MAX], [5, u64::MAX], [10, 30]];
        assert_eq!(busy_ticks(&spans, true), [0, 0, 0, 20]);
    }
}
