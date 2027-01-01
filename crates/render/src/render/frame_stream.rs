use asterune_platform::thread::JoinHandle;
use asterune_platform::time::{Duration, Instant};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

use crate::render::Gfx;
use crate::render::buffers;

const SLOTS: usize = 3;

const WATCH: Duration = Duration::from_micros(150);

const FREE: u8 = 0;
const BUSY: u8 = 1;
const MAPPED: u8 = 2;
const FAILED: u8 = 3;

pub struct StreamedFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub rows: &'a [u8],
    pub stamp: u64,
}

pub type FrameSink = Box<dyn FnMut(StreamedFrame<'_>) + Send>;

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

#[derive(Default)]
struct InFlight {
    count: Mutex<usize>,
    fewer: Condvar,
}

impl InFlight {
    fn add(&self) {
        *self.count.lock().unwrap_or_else(|p| p.into_inner()) += 1;
    }

    fn done(&self) {
        let mut count = self.count.lock().unwrap_or_else(|p| p.into_inner());
        *count = count.saturating_sub(1);
        self.fewer.notify_all();
    }
}

pub(crate) struct Handover {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    in_flight: Arc<InFlight>,
    width: u32,
    height: u32,
    padded: u32,
    stamp: u64,
}

impl Handover {
    fn bytes(&self) -> u64 {
        u64::from(self.padded) * u64::from(self.height)
    }

    fn release(&self) {
        self.state.store(FREE, Ordering::Release);
        self.in_flight.done();
    }
}

#[derive(Default)]
pub(crate) struct FrameStream {
    jobs: Option<mpsc::Sender<Handover>>,
    slots: Vec<Slot>,
    stamp: u64,
    in_flight: Arc<InFlight>,
    worker: Option<JoinHandle<()>>,
}

impl FrameStream {
    /// Waits for the handover thread to end: it holds the device, which must
    /// not be let go by a thread of its own while the process exits.
    fn stop(&mut self) {
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Gfx {
    pub fn stream_frames(&self, sink: Option<FrameSink>) {
        let mut stream = self.frame_stream.borrow_mut();
        stream.stop();
        stream.slots.clear();
        stream.in_flight = Arc::default();
        let Some(sink) = sink else { return };
        let (jobs, inbox) = mpsc::channel();
        let device = self.device.clone();
        let started = asterune_platform::thread::Builder::new()
            .name("frame-handover".into())
            .spawn(move || hand_over(&device, &inbox, sink));
        match started {
            Ok(worker) => {
                stream.jobs = Some(jobs);
                stream.worker = Some(worker);
            }
            Err(error) => tracing::error!("No frame handover thread: {error}"),
        }
    }

    pub(crate) fn streaming_frames(&self) -> bool {
        self.frame_stream.borrow().jobs.is_some()
    }

    pub fn wait_for_streamed_frames(&self, most: usize, timeout: Duration) {
        let in_flight = Arc::clone(&self.frame_stream.borrow().in_flight);
        let until = Instant::now() + timeout;
        let mut count = in_flight.count.lock().unwrap_or_else(|p| p.into_inner());
        while *count >= most.max(1) {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return;
            };
            count = in_flight
                .fewer
                .wait_timeout(count, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    pub fn stamp_streamed_frame(&self, stamp: u64) {
        self.frame_stream.borrow_mut().stamp = stamp;
    }

    pub(crate) fn stream_copy(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Option<(mpsc::Sender<Handover>, Handover)> {
        let mut stream = self.frame_stream.borrow_mut();
        let jobs = stream.jobs.clone()?;
        let (width, height) = (texture.width(), texture.height());
        let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let size = u64::from(padded) * u64::from(height);
        let index = match stream
            .slots
            .iter()
            .position(|slot| slot.state.load(Ordering::Acquire) == FREE)
        {
            Some(index) => index,
            None if stream.slots.len() < SLOTS => {
                stream.slots.push(Slot {
                    buffer: buffers::readback(&self.device, "frame_stream", size),
                    state: Arc::new(AtomicU8::new(FREE)),
                });
                stream.slots.len() - 1
            }
            None => return None,
        };
        let stamp = stream.stamp;
        let slot = &mut stream.slots[index];
        if slot.buffer.size() < size {
            slot.buffer = buffers::readback(&self.device, "frame_stream", size);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &slot.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        slot.state.store(BUSY, Ordering::Release);
        let in_flight = Arc::clone(&stream.in_flight);
        in_flight.add();
        let slot = &stream.slots[index];
        Some((
            jobs,
            Handover {
                buffer: slot.buffer.clone(),
                state: Arc::clone(&slot.state),
                in_flight,
                width,
                height,
                padded,
                stamp,
            },
        ))
    }
}

pub(crate) fn submitted((jobs, handover): (mpsc::Sender<Handover>, Handover)) {
    if let Err(mpsc::SendError(handover)) = jobs.send(handover) {
        handover.release();
    }
}

fn hand_over(device: &wgpu::Device, inbox: &mpsc::Receiver<Handover>, mut sink: FrameSink) {
    let mut mapping: VecDeque<Handover> = VecDeque::new();
    let start = |handover: Handover, mapping: &mut VecDeque<Handover>| {
        let state = Arc::clone(&handover.state);
        handover
            .buffer
            .slice(..handover.bytes())
            .map_async(wgpu::MapMode::Read, move |result| {
                state.store(
                    if result.is_ok() { MAPPED } else { FAILED },
                    Ordering::Release,
                );
            });
        mapping.push_back(handover);
    };
    loop {
        if mapping.is_empty() {
            match inbox.recv() {
                Ok(handover) => start(handover, &mut mapping),
                Err(_) => return,
            }
        }
        loop {
            match inbox.try_recv() {
                Ok(handover) => start(handover, &mut mapping),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let _ = device.poll(wgpu::PollType::Poll);
        let done = mapping
            .iter()
            .take_while(|handover| {
                matches!(handover.state.load(Ordering::Acquire), MAPPED | FAILED)
            })
            .count();
        if done == 0 {
            asterune_platform::thread::sleep(WATCH);
            continue;
        }
        for (index, handover) in mapping.drain(..done).enumerate() {
            if handover.state.load(Ordering::Acquire) == MAPPED {
                if index + 1 == done {
                    let slice = handover.buffer.slice(..handover.bytes());
                    if let Ok(range) = slice.get_mapped_range() {
                        sink(StreamedFrame {
                            width: handover.width,
                            height: handover.height,
                            stride: handover.padded as usize,
                            rows: &range,
                            stamp: handover.stamp,
                        });
                    }
                }
                handover.buffer.unmap();
            }
            handover.release();
        }
    }
}

#[cfg(test)]
mod tests {
    use asterune_platform::time::Duration;
    use std::sync::mpsc;

    use super::StreamedFrame;
    use crate::render::{Geometry, Gfx, GuiRenderData, ParticleBatcher};

    fn frame(gfx: &mut Gfx, particles: &ParticleBatcher) -> Option<Vec<u8>> {
        gfx.render(
            std::iter::empty(),
            None,
            particles,
            &GuiRenderData::default(),
            glam::Vec3::ZERO,
            glam::Mat4::IDENTITY,
            crate::render::effects::PostProcess::default(),
            None,
        )
        .expect("offscreen frame")
    }

    #[test]
    fn stream_delivers_final_frame_without_redraw() {
        let Ok(mut gfx) = Gfx::new_offscreen(64, 32) else {
            eprintln!("skipping frame stream test: no compatible GPU adapter");
            return;
        };
        gfx.set_temporal_accumulation(false);
        gfx.set_window_shape(Some(crate::render::window_edge::WindowShape {
            radius: 0.0,
            edge_width: 1.0,
            edge_color: [1.0, 1.0, 1.0, 1.0],
        }));
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
        let (sent, frames) = mpsc::channel();
        gfx.stream_frames(Some(Box::new(move |frame: StreamedFrame<'_>| {
            let row = frame.width as usize * 4;
            let pixels: Vec<u8> = (0..frame.height as usize)
                .flat_map(|y| frame.rows[y * frame.stride..y * frame.stride + row].to_vec())
                .collect();
            let _ = sent.send((frame.width, frame.height, frame.stamp, pixels));
        })));
        gfx.set_offscreen_readback(false);
        gfx.stamp_streamed_frame(42);
        assert!(frame(&mut gfx, &particles).is_none());
        let (width, height, stamp, streamed) = frames
            .recv_timeout(Duration::from_secs(10))
            .expect("the frame, with nothing more drawn");
        assert_eq!((width, height, stamp), (64, 32, 42));
        gfx.set_offscreen_readback(true);
        gfx.stamp_streamed_frame(43);
        let read = frame(&mut gfx, &particles).expect("pixels");
        let (_, _, stamp, again) = frames
            .recv_timeout(Duration::from_secs(10))
            .expect("the second frame");
        assert_eq!(stamp, 43);
        assert_eq!(again, read, "streamed pixels are the frame's");
        assert_eq!(streamed, read, "and the first frame was the same");
        let left = 16 * 64 * 4;
        assert_eq!(&read[left..left + 3], &[255; 3], "the hairline drawn");
        gfx.stream_frames(None);
    }

    #[test]
    fn renderer_drop_joins_device_workers() {
        let Ok(mut gfx) = Gfx::new_offscreen(32, 16) else {
            eprintln!("skipping frame stream test: no compatible GPU adapter");
            return;
        };
        let released = crate::render::tests::released_with(&gfx.device);
        gfx.set_offscreen_readback(false);
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
        gfx.stream_frames(Some(Box::new(|_| {
            asterune_platform::thread::sleep(Duration::from_millis(50));
        })));
        frame(&mut gfx, &particles);
        drop(particles);
        drop(gfx);
        assert_eq!(released.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn streaming_resumes_after_renderer_recreation() {
        let Ok(mut gfx) = Gfx::new_offscreen(32, 16) else {
            eprintln!("skipping frame stream test: no compatible GPU adapter");
            return;
        };
        gfx.set_temporal_accumulation(false);
        gfx.set_offscreen_readback(false);
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let particles = ParticleBatcher::new(Geometry::new(&gfx, &vertices, &indices));
        let (sent, frames) = mpsc::channel();
        gfx.stream_frames(Some(Box::new(move |frame: StreamedFrame<'_>| {
            let _ = sent.send(frame.stamp);
        })));
        gfx.stamp_streamed_frame(1);
        frame(&mut gfx, &particles);
        assert_eq!(frames.recv_timeout(Duration::from_secs(10)), Ok(1));
        let shaders = crate::render::builtin_shaders::current().unwrap_or_else(|| {
            std::sync::Arc::new(crate::render::builtin_shaders::ShaderSet::new(Vec::new()))
        });
        let mut next = gfx.rebuilt(shaders).expect("the renderer made again");
        drop(gfx);
        let particles = ParticleBatcher::new(Geometry::new(&next, &vertices, &indices));
        next.stamp_streamed_frame(2);
        frame(&mut next, &particles);
        assert_eq!(
            frames.recv_timeout(Duration::from_secs(10)),
            Ok(2),
            "the new renderer's frame reached the same sink"
        );
        next.stream_frames(None);
    }
}
