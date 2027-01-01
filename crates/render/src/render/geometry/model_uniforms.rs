use std::cell::RefCell;
use std::num::NonZeroU64;
use std::ops::Range;
use std::rc::Rc;

use crate::render::Gfx;
use crate::render::uniforms::ModelUniforms;

const PAGE_SLOTS: usize = 256;
const MODEL_BYTES: usize = std::mem::size_of::<ModelUniforms>();

#[derive(Default)]
pub(crate) struct ModelUniformPool {
    pages: Vec<Rc<Page>>,
    next_available: usize,
    pub(crate) batching: bool,
    #[cfg(test)]
    allocation_page_visits: usize,
}

struct Page {
    buffer: wgpu::Buffer,
    stride: usize,
    state: RefCell<PageState>,
}

struct PageState {
    data: Vec<u8>,
    free: Vec<usize>,
    retired: Vec<usize>,
    dirty: Option<Range<usize>>,
}

pub(crate) struct ModelUniformSlot {
    page: Rc<Page>,
    slot: usize,
}

impl ModelUniformPool {
    pub(crate) fn allocate(&mut self, device: &wgpu::Device) -> ModelUniformSlot {
        let page = self.available_page();
        let page = page.or_else(|| {
            self.prune_empty_pages();
            self.available_page()
        });
        let page = match page {
            Some(page) => page,
            None => {
                let alignment = device.limits().min_uniform_buffer_offset_alignment as usize;
                let stride = MODEL_BYTES.div_ceil(alignment) * alignment;
                let size = stride * PAGE_SLOTS;
                let page = Rc::new(Page {
                    buffer: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("model_uniform_page"),
                        size: size as u64,
                        usage: wgpu::BufferUsages::UNIFORM
                            | wgpu::BufferUsages::COPY_DST
                            | if cfg!(any(test, feature = "test-support")) {
                                wgpu::BufferUsages::COPY_SRC
                            } else {
                                wgpu::BufferUsages::empty()
                            },
                        mapped_at_creation: false,
                    }),
                    stride,
                    state: RefCell::new(PageState {
                        data: vec![0; size],
                        free: (0..PAGE_SLOTS).rev().collect(),
                        retired: Vec::new(),
                        dirty: None,
                    }),
                });
                self.pages.push(Rc::clone(&page));
                page
            }
        };
        let slot = page
            .state
            .borrow_mut()
            .free
            .pop()
            .expect("page has a free slot");
        ModelUniformSlot { page, slot }
    }

    fn available_page(&mut self) -> Option<Rc<Page>> {
        while let Some(page) = self.pages.get(self.next_available) {
            #[cfg(test)]
            {
                self.allocation_page_visits += 1;
            }
            if !page.state.borrow().free.is_empty() {
                return Some(Rc::clone(page));
            }
            self.next_available += 1;
        }
        None
    }

    fn prune_empty_pages(&mut self) {
        let previous_len = self.pages.len();
        self.pages
            .retain(|page| Rc::strong_count(page) > 1 || page.state.borrow().dirty.is_some());
        if self.pages.len() != previous_len {
            self.next_available = 0;
        }
    }

    pub(crate) fn flush(&self, queue: &wgpu::Queue) {
        for page in &self.pages {
            page.flush(queue);
        }
    }

    pub(crate) fn submitted(&mut self) {
        self.batching = false;
        self.prune_empty_pages();
        self.next_available = 0;
        for page in &self.pages {
            let mut state = page.state.borrow_mut();
            let PageState { free, retired, .. } = &mut *state;
            free.append(retired);
        }
    }
}

impl Gfx {
    pub fn begin_model_updates(&self) {
        self.model_uniforms.borrow_mut().batching = true;
    }

    pub(crate) fn flush_model_updates(&self) {
        self.model_uniforms.borrow().flush(&self.queue);
    }

    pub(crate) fn submitted_model_updates(&self) {
        self.model_uniforms.borrow_mut().submitted();
    }
}

impl Page {
    fn flush(&self, queue: &wgpu::Queue) {
        let mut state = self.state.borrow_mut();
        if let Some(range) = state.dirty.take() {
            queue.write_buffer(&self.buffer, range.start as u64, &state.data[range]);
        }
    }
}

impl ModelUniformSlot {
    pub(crate) fn binding(&self) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.page.buffer,
            offset: (self.slot * self.page.stride) as u64,
            size: NonZeroU64::new(MODEL_BYTES as u64),
        })
    }

    pub(crate) fn write(&self, queue: &wgpu::Queue, value: &ModelUniforms, batching: bool) {
        let start = self.slot * self.page.stride;
        let end = start + MODEL_BYTES;
        {
            let mut state = self.page.state.borrow_mut();
            state.data[start..end].copy_from_slice(bytemuck::bytes_of(value));
            match &mut state.dirty {
                Some(range) => {
                    range.start = range.start.min(start);
                    range.end = range.end.max(end);
                }
                None => state.dirty = Some(start..end),
            }
        }
        if !batching {
            self.page.flush(queue);
        }
    }
}

impl Drop for ModelUniformSlot {
    fn drop(&mut self) {
        self.page.state.borrow_mut().retired.push(self.slot);
    }
}

#[cfg(test)]
mod tests {
    use bytemuck::Zeroable;

    use super::*;
    use crate::render::buffers;

    #[test]
    fn dropped_mesh_keeps_pending_upload_until_submission() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut pool = ModelUniformPool::default();
        let mut slots: Vec<_> = (0..PAGE_SLOTS).map(|_| pool.allocate(&device)).collect();
        let mut expected = ModelUniforms::zeroed();
        expected.model[0][0] = 42.0;
        slots[0].write(&queue, &expected, true);
        let readback =
            buffers::readback(&device, "dropped_mesh_uniform_readback", MODEL_BYTES as u64);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&slots[0].page.buffer, 0, &readback, 0, MODEL_BYTES as u64);
        slots.clear();
        let replacement = pool.allocate(&device);
        assert_eq!(
            pool.pages.len(),
            2,
            "the encoded mesh's pending upload survives"
        );
        pool.flush(&queue);
        queue.submit([encoder.finish()]);
        pool.submitted();
        assert_eq!(
            pool.pages.len(),
            1,
            "the empty page is reclaimed after upload"
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| {
            sender.send(result).unwrap()
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        receiver.recv().unwrap().unwrap();
        assert_eq!(
            &*readback.get_mapped_range(..).unwrap(),
            bytemuck::bytes_of(&expected)
        );

        let more: Vec<_> = (0..PAGE_SLOTS * 20)
            .map(|_| pool.allocate(&device))
            .collect();
        assert!(
            pool.allocation_page_visits < more.len() + PAGE_SLOTS * 2,
            "bulk allocations must advance through full pages instead of rescanning them"
        );
        drop((replacement, more));
        pool.submitted();
        assert!(pool.pages.is_empty());
    }

    #[test]
    fn batched_uniform_pages_upload_and_retire_safely() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter =
            pollster::block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut pool = ModelUniformPool {
            batching: true,
            ..Default::default()
        };
        let mut slots: Vec<_> = (0..PAGE_SLOTS + 1)
            .map(|_| pool.allocate(&device))
            .collect();
        assert_eq!(pool.pages.len(), 2);
        let mut expected = Vec::new();
        for (index, slot) in slots.iter().enumerate() {
            let mut value = ModelUniforms::zeroed();
            let bytes: &mut [f32] = bytemuck::cast_slice_mut(std::slice::from_mut(&mut value));
            bytes[0] = index as f32 + 1.0;
            slot.write(&queue, &value, true);
            expected.push(value);
        }
        expected[0] = expected[1];
        slots[0].write(&queue, &expected[0], true);
        let retired = slots.remove(1);
        let retired_slot = retired.slot;
        drop(retired);
        assert!(pool.pages[0].state.borrow().free.is_empty());
        assert_eq!(pool.pages[0].state.borrow().retired, vec![retired_slot]);
        pool.flush(&queue);
        let size = pool.pages[0].stride * PAGE_SLOTS;
        let readback = buffers::readback(&device, "uniform_page_readback", (size * 2) as u64);
        let mut encoder = device.create_command_encoder(&Default::default());
        for (index, page) in pool.pages.iter().enumerate() {
            encoder.copy_buffer_to_buffer(
                &page.buffer,
                0,
                &readback,
                (index * size) as u64,
                size as u64,
            );
        }
        queue.submit([encoder.finish()]);
        pool.submitted();
        let reused = pool.allocate(&device);
        assert_eq!(reused.slot, retired_slot);
        assert!(Rc::ptr_eq(&reused.page, &pool.pages[0]));
        let (sender, receiver) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| {
            sender.send(result).unwrap()
        });
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        receiver.recv().unwrap().unwrap();
        let data = readback.get_mapped_range(..).unwrap();
        for (index, value) in expected.iter().enumerate() {
            let offset = (index / PAGE_SLOTS) * size + (index % PAGE_SLOTS) * pool.pages[0].stride;
            assert_eq!(
                &data[offset..offset + MODEL_BYTES],
                bytemuck::bytes_of(value)
            );
        }
    }
}
