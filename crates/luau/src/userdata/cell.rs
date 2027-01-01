use std::cell::{Cell, UnsafeCell};
use std::mem::ManuallyDrop;

use crate::error::{Error, Result};

pub(crate) struct UserDataStorage<T> {
    pub(super) borrow: Cell<isize>,
    pub(super) value: UnsafeCell<ManuallyDrop<T>>,
}

// SAFETY: a state is used by one thread at a time.
unsafe impl<T> Send for UserDataStorage<T> {}
unsafe impl<T> Sync for UserDataStorage<T> {}

impl<T> Drop for UserDataStorage<T> {
    #[inline]
    fn drop(&mut self) {
        unsafe { ManuallyDrop::drop(self.value.get_mut()) };
    }
}

impl<T> UserDataStorage<T> {
    #[inline(always)]
    pub(crate) fn new(data: T) -> Self {
        UserDataStorage {
            borrow: Cell::new(0),
            value: UnsafeCell::new(ManuallyDrop::new(data)),
        }
    }

    #[inline(always)]
    pub(crate) fn as_ptr(&self) -> *mut T {
        unsafe { &mut **self.value.get() as *mut T }
    }

    #[inline(always)]
    pub(crate) fn is_safe_to_destroy(&self) -> bool {
        self.borrow.get() == 0
    }

    #[inline(always)]
    pub(crate) fn has_exclusive_access(&self) -> bool {
        self.borrow.get() == 0
    }

    #[inline(always)]
    pub(crate) fn try_lock_shared(&self) -> bool {
        let b = self.borrow.get();
        if b < 0 {
            return false;
        }
        self.borrow.set(b + 1);
        true
    }

    #[inline(always)]
    pub(crate) fn try_lock_exclusive(&self) -> bool {
        if self.borrow.get() != 0 {
            return false;
        }
        self.borrow.set(-1);
        true
    }

    #[inline(always)]
    pub(crate) fn unlock_shared(&self) {
        self.borrow.set(self.borrow.get() - 1);
    }

    #[inline(always)]
    pub(crate) fn unlock_exclusive(&self) {
        self.borrow.set(0);
    }

    #[inline(always)]
    pub(crate) fn borrow_shared(&self) -> Option<impl Drop + '_> {
        self.try_lock_shared().then(|| SharedGuard(self))
    }

    #[inline(always)]
    pub(crate) fn borrow_exclusive(&self) -> Option<impl Drop + '_> {
        self.try_lock_exclusive().then(|| ExclusiveGuard(self))
    }

    #[inline(always)]
    pub(crate) fn try_borrow_scoped<R>(&self, f: impl FnOnce(&T) -> R) -> Result<R> {
        if !self.try_lock_shared() {
            return Err(Error::UserDataBorrowError);
        }
        let _guard = SharedGuard(self);
        Ok(f(unsafe { &*self.as_ptr() }))
    }

    #[inline(always)]
    pub(crate) fn try_borrow_scoped_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> Result<R> {
        if !self.try_lock_exclusive() {
            return Err(Error::UserDataBorrowMutError);
        }
        let _guard = ExclusiveGuard(self);
        Ok(f(unsafe { &mut *self.as_ptr() }))
    }

    pub(crate) fn into_inner(self) -> Result<T> {
        if self.borrow.get() != 0 {
            return Err(Error::UserDataBorrowMutError);
        }
        let mut this = ManuallyDrop::new(self);
        Ok(unsafe { ManuallyDrop::take(this.value.get_mut()) })
    }
}

struct SharedGuard<'a, T>(&'a UserDataStorage<T>);

impl<T> Drop for SharedGuard<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        self.0.unlock_shared();
    }
}

struct ExclusiveGuard<'a, T>(&'a UserDataStorage<T>);

impl<T> Drop for ExclusiveGuard<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        self.0.unlock_exclusive();
    }
}
