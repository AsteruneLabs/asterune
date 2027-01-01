use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Entity;
use crate::archetype::{Archetype, CHUNK_BYTES};

const CHUNK_ALIGN: usize = 64;

pub(crate) struct Chunk {
    pub ptr: NonNull<u8>,
    pub len: u32,
}

impl Chunk {
    #[inline]
    pub fn column_ptr(&self, archetype: &Archetype, column: usize) -> *mut u8 {
        // SAFETY: the archetype laid this chunk out; the offset is in bounds.
        unsafe {
            self.ptr
                .as_ptr()
                .add(archetype.columns[column].offset as usize)
        }
    }

    #[inline]
    pub fn entities_ptr(&self, archetype: &Archetype) -> *mut Entity {
        // SAFETY: as above.
        unsafe {
            self.ptr
                .as_ptr()
                .add(archetype.entities_offset as usize)
                .cast()
        }
    }

    #[inline]
    pub fn entities<'a>(&'a self, archetype: &Archetype) -> &'a [Entity] {
        // SAFETY: the first `len` entities are written.
        unsafe { std::slice::from_raw_parts(self.entities_ptr(archetype), self.len as usize) }
    }

    #[inline]
    pub fn tick(&self, index: usize) -> &AtomicU64 {
        // SAFETY: the ticks sit at the start of the chunk, 8-aligned, one per
        // component.
        unsafe { &*self.ptr.as_ptr().cast::<AtomicU64>().add(index) }
    }

    #[inline]
    fn rows_tick(&self, archetype: &Archetype) -> &AtomicU64 {
        self.tick(archetype.components.len())
    }

    #[inline]
    fn column_tick(&self, archetype: &Archetype, column: usize) -> &AtomicU64 {
        self.tick(archetype.components.len() + 1 + column)
    }

    #[inline]
    pub fn field_tick(&self, archetype: &Archetype, column: usize) -> u64 {
        self.column_tick(archetype, column)
            .load(Ordering::Relaxed)
            .max(self.rows_tick(archetype).load(Ordering::Relaxed))
    }

    #[inline]
    pub fn mark(&self, archetype: &Archetype, index: usize, tick: u64) {
        self.tick(index).store(tick, Ordering::Relaxed);
        for column in archetype.component_columns(index) {
            self.column_tick(archetype, column)
                .store(tick, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn mark_column(&self, archetype: &Archetype, column: usize, tick: u64) {
        self.column_tick(archetype, column)
            .store(tick, Ordering::Relaxed);
        let index = archetype.columns[column].component_index as usize;
        self.tick(index).store(tick, Ordering::Relaxed);
    }

    pub fn clear_ticks(&self, archetype: &Archetype) {
        for index in 0..=archetype.components.len() + archetype.columns.len() {
            self.tick(index).store(0, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn mark_all(&self, archetype: &Archetype, tick: u64) {
        for index in 0..=archetype.components.len() {
            self.tick(index).store(tick, Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
pub(crate) struct ChunkPool {
    free: Vec<NonNull<u8>>,
    pub live: usize,
}

impl ChunkPool {
    pub fn take(&mut self, bytes: usize) -> NonNull<u8> {
        self.live += 1;
        if bytes == CHUNK_BYTES
            && let Some(ptr) = self.free.pop()
        {
            return ptr;
        }
        if bytes == CHUNK_BYTES {
            self.free.reserve(self.live);
        }
        let layout = Layout::from_size_align(bytes, CHUNK_ALIGN).expect("a chunk layout");
        // SAFETY: the layout has a non-zero size.
        let ptr = unsafe { alloc(layout) };
        NonNull::new(ptr).unwrap_or_else(|| handle_alloc_error(layout))
    }

    pub fn give(&mut self, ptr: NonNull<u8>, bytes: usize) {
        self.live -= 1;
        if bytes == CHUNK_BYTES {
            self.free.push(ptr);
        } else {
            // SAFETY: allocated by `take` with this layout.
            unsafe {
                dealloc(
                    ptr.as_ptr(),
                    Layout::from_size_align_unchecked(bytes, CHUNK_ALIGN),
                )
            };
        }
    }

    pub fn spare(&self) -> usize {
        self.free.len()
    }

    pub fn trim(&mut self) {
        for ptr in self.free.drain(..) {
            // SAFETY: every pooled chunk is standard-size.
            unsafe {
                dealloc(
                    ptr.as_ptr(),
                    Layout::from_size_align_unchecked(CHUNK_BYTES, CHUNK_ALIGN),
                )
            };
        }
    }
}

impl Drop for ChunkPool {
    fn drop(&mut self) {
        self.trim();
    }
}

#[inline]
pub(crate) unsafe fn copy_untrusted(
    kind: crate::FieldKind,
    src: *const u8,
    dst: *mut u8,
    size: usize,
) {
    // SAFETY: as for `copy_element`.
    unsafe {
        if kind == crate::FieldKind::Bool {
            *dst = (*src != 0) as u8;
        } else {
            copy_element(src, dst, size);
        }
    }
}

#[inline(always)]
pub(crate) unsafe fn copy_element(src: *const u8, dst: *mut u8, size: usize) {
    // SAFETY: the caller passes valid, non-overlapping elements.
    unsafe {
        match size {
            4 => dst
                .cast::<[u8; 4]>()
                .write_unaligned(src.cast::<[u8; 4]>().read_unaligned()),
            8 => dst
                .cast::<[u8; 8]>()
                .write_unaligned(src.cast::<[u8; 8]>().read_unaligned()),
            12 => dst
                .cast::<[u8; 12]>()
                .write_unaligned(src.cast::<[u8; 12]>().read_unaligned()),
            16 => dst
                .cast::<[u8; 16]>()
                .write_unaligned(src.cast::<[u8; 16]>().read_unaligned()),
            1 => *dst = *src,
            2 => dst
                .cast::<[u8; 2]>()
                .write_unaligned(src.cast::<[u8; 2]>().read_unaligned()),
            _ => std::ptr::copy_nonoverlapping(src, dst, size),
        }
    }
}
