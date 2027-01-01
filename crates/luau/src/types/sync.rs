use std::cell::Cell;
use std::ops::Deref;
use std::sync::{Arc, Weak};

pub(crate) type XRc<T> = Arc<T>;
pub(crate) type XWeak<T> = Weak<T>;

pub(crate) struct ReentrantMutex<T> {
    pub(crate) live_refs: Cell<usize>,
    value: T,
}

// SAFETY: The engine confines each Luau state and its handles to one thread at a time.
unsafe impl<T> Send for ReentrantMutex<T> {}
unsafe impl<T> Sync for ReentrantMutex<T> {}

impl<T> ReentrantMutex<T> {
    pub(crate) fn new(value: T) -> Self {
        ReentrantMutex {
            live_refs: Cell::new(0),
            value,
        }
    }

    #[inline(always)]
    pub(crate) fn data_ptr(&self) -> *const T {
        &self.value
    }

    #[inline(always)]
    pub(crate) fn lock(&self) -> ReentrantMutexGuard<'_, T> {
        ReentrantMutexGuard(&self.value)
    }
}

pub(crate) struct ReentrantMutexGuard<'a, T>(&'a T);

impl<T> Deref for ReentrantMutexGuard<'_, T> {
    type Target = T;

    #[inline(always)]
    fn deref(&self) -> &T {
        self.0
    }
}
