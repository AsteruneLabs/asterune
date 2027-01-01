use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};

use crate::render::Gfx;

pub(crate) struct Gpu {
    pub(crate) device: wgpu::Device,
    _queue: wgpu::Queue,
}

/// The one place an owner's threads find the GPU, so that the owner can take
/// it back when it goes: a thread may have seconds left on its job, and must
/// not be the last to hold the device. A thread keeps what [`Self::read`]
/// gives until all it made is out of its hands.
#[derive(Clone, Default)]
pub(crate) struct GpuSlot(Arc<RwLock<Option<Gpu>>>);

impl GpuSlot {
    pub(crate) fn hold(&self, gfx: &Gfx) {
        let current = self.read().as_ref().map(|gpu| gpu.device == gfx.device);
        if current != Some(true) {
            *self.0.write().unwrap_or_else(PoisonError::into_inner) = Some(Gpu {
                device: gfx.device.clone(),
                _queue: gfx.queue.clone(),
            });
        }
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, Option<Gpu>> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn release(&self) {
        self.0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}
