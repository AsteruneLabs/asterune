use std::cell::{Cell, Ref, RefCell, RefMut};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use parking_lot::lock_api::ArcReentrantMutexGuard;
use parking_lot::{RawMutex, RawThreadId, ReentrantMutex};

use crate::phase;

type Inner<T> = std::sync::Arc<ReentrantMutex<RefCell<T>>>;
type Guard<T> = ArcReentrantMutexGuard<RawMutex, RawThreadId, RefCell<T>>;

pub struct Shared<T: 'static>(Inner<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Self(std::sync::Arc::new(ReentrantMutex::new(RefCell::new(
            value,
        ))))
    }

    pub fn borrow(&self) -> SharedRef<T> {
        let guard = self.0.lock_arc();
        // SAFETY: the borrow is taken from the `RefCell` inside the `Arc`
        // allocation that `guard` owns a strong reference to, so the referent
        // outlives this guard and therefore outlives the `SharedRef` that holds
        // both. `value` is declared before `_guard`, so the `Ref`'s borrow-flag
        // decrement runs before the mutex is released; a thread that then takes
        // the mutex sees the flag already restored.
        let value: Ref<'static, T> = unsafe { std::mem::transmute(guard.borrow()) };
        SharedRef {
            value,
            _guard: guard,
            _not_send: PhantomData,
        }
    }

    pub fn borrow_mut(&self) -> SharedRefMut<T> {
        let guard = self.0.lock_arc();
        // SAFETY: as in `borrow`.
        let value: RefMut<'static, T> = unsafe { std::mem::transmute(guard.borrow_mut()) };
        SharedRefMut {
            value,
            _guard: guard,
            _not_send: PhantomData,
        }
    }

    pub fn ptr_eq(left: &Self, right: &Self) -> bool {
        std::sync::Arc::ptr_eq(&left.0, &right.0)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<T: Default> Default for Shared<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&*self.borrow(), f)
    }
}

pub struct SharedRef<T: 'static> {
    value: Ref<'static, T>,
    _guard: Guard<T>,
    _not_send: PhantomData<*const ()>,
}

impl<T> Deref for SharedRef<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

pub struct SharedRefMut<T: 'static> {
    value: RefMut<'static, T>,
    _guard: Guard<T>,
    _not_send: PhantomData<*const ()>,
}

impl<T> Deref for SharedRefMut<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for SharedRefMut<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

pub struct SharedCell<T: Copy + 'static>(std::sync::Arc<ReentrantMutex<Cell<T>>>);

impl<T: Copy> SharedCell<T> {
    pub fn new(value: T) -> Self {
        Self(std::sync::Arc::new(ReentrantMutex::new(Cell::new(value))))
    }

    pub fn get(&self) -> T {
        self.0.lock().get()
    }

    pub fn set(&self, value: T) {
        self.0.lock().set(value);
    }

    pub fn replace(&self, value: T) -> T {
        self.0.lock().replace(value)
    }

    pub fn update(&self, change: impl FnOnce(T) -> T) -> T {
        let cell = self.0.lock();
        let next = change(cell.get());
        cell.set(next);
        next
    }
}

impl<T: Copy + Default> SharedCell<T> {
    pub fn take(&self) -> T {
        self.0.lock().take()
    }
}

impl<T: Copy> Clone for SharedCell<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<T: Copy + Default> Default for SharedCell<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: Copy + std::fmt::Debug> std::fmt::Debug for SharedCell<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.get(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_refcell_semantics() {
        let shared = Shared::new(vec![1, 2, 3]);
        assert_eq!(shared.borrow().len(), 3);
        shared.borrow_mut().push(4);
        assert_eq!(*shared.borrow(), vec![1, 2, 3, 4]);

        let second = shared.clone();
        second.borrow_mut().clear();
        assert!(shared.borrow().is_empty(), "clones name one value");
        assert!(Shared::ptr_eq(&shared, &second));
    }

    #[test]
    fn nested_shared_borrows_allowed() {
        let shared = Shared::new(7u32);
        let outer = shared.borrow();
        let inner = shared.borrow();
        assert_eq!(*outer, 7);
        assert_eq!(*inner, 7);
    }

    #[test]
    #[should_panic(expected = "already borrowed")]
    fn write_during_read_panics() {
        let shared = Shared::new(7u32);
        let _read = shared.borrow();
        let _write = shared.borrow_mut();
    }

    #[test]
    #[should_panic(expected = "already mutably borrowed")]
    fn read_during_write_panics() {
        let shared = Shared::new(7u32);
        let _write = shared.borrow_mut();
        let _read = shared.borrow();
    }

    #[test]
    fn shared_cell_get_set_replace_take() {
        let cell = SharedCell::new(3u32);
        assert_eq!(cell.get(), 3);
        cell.set(9);
        assert_eq!(cell.replace(1), 9);
        assert_eq!(cell.get(), 1);
        let other = cell.clone();
        other.set(42);
        assert_eq!(cell.get(), 42);
        assert_eq!(cell.take(), 42);
        assert_eq!(cell.get(), 0);
    }

    #[test]
    fn concurrent_increments_atomic() {
        let shared = Shared::new(0u64);
        let cell = SharedCell::new(0u64);
        asterune_platform::thread::scope(|scope| {
            for _ in 0..8 {
                let shared = shared.clone();
                let cell = cell.clone();
                scope.spawn(move || {
                    for _ in 0..2_000 {
                        *shared.borrow_mut() += 1;
                        cell.update(|count| count + 1);
                    }
                });
            }
        });
        assert_eq!(*shared.borrow(), 16_000, "every increment landed");
        assert_eq!(cell.get(), 16_000);
    }
}

pub struct MainThreadOnly<T> {
    owner: asterune_platform::thread::ThreadId,
    value: std::mem::ManuallyDrop<T>,
}

impl<T> MainThreadOnly<T> {
    pub fn new(value: T) -> Self {
        Self {
            owner: asterune_platform::thread::current().id(),
            value: std::mem::ManuallyDrop::new(value),
        }
    }

    pub fn get(&self) -> Option<&T> {
        (asterune_platform::thread::current().id() == self.owner).then_some(&*self.value)
    }
}

impl<T> Drop for MainThreadOnly<T> {
    fn drop(&mut self) {
        if asterune_platform::thread::current().id() == self.owner {
            // SAFETY: the owning thread, and `value` is not touched again —
            // `self` is being dropped.
            unsafe { std::mem::ManuallyDrop::drop(&mut self.value) };
        }
    }
}

// SAFETY: `get` hands out `&T` only on the owning thread and `drop` only runs
// `T`'s destructor there, so no `T` — and nothing reachable through one — is
// ever accessed from a second thread. What crosses is the handle.
unsafe impl<T> Send for MainThreadOnly<T> {}
unsafe impl<T> Sync for MainThreadOnly<T> {}

#[cfg(test)]
mod main_thread_tests {
    use super::*;

    #[test]
    fn main_thread_only_thread_affinity() {
        let held = MainThreadOnly::new(std::rc::Rc::new(7u32));
        assert_eq!(held.get().map(|value| **value), Some(7));
        asterune_platform::thread::scope(|scope| {
            scope.spawn(|| {
                assert!(held.get().is_none(), "a worker must not reach the value");
            });
        });
        assert_eq!(held.get().map(|value| **value), Some(7), "and it survives");
    }

    #[test]
    fn drop_on_owner_thread_runs_destructor() {
        let witness = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        struct Flag(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Flag {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        drop(MainThreadOnly::new(Flag(witness.clone())));
        assert!(witness.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn drop_on_other_thread_leaks() {
        let witness = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        struct Flag(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Flag {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let held = MainThreadOnly::new(Flag(witness.clone()));
        asterune_platform::thread::scope(|scope| {
            scope.spawn(move || drop(held));
        });
        assert!(
            !witness.load(std::sync::atomic::Ordering::SeqCst),
            "the destructor must not run on a thread that does not own the value"
        );
    }
}

pub struct WorldLock<T>(std::sync::Arc<WorldInner<T>>);

pub struct WorldInner<T> {
    lock: parking_lot::RwLock<T>,
    owner: std::sync::atomic::AtomicUsize,
    borrows: std::cell::Cell<usize>,
}

// SAFETY: `borrows` is only touched by the thread named in `owner`, while it holds the
// lock exclusively; everything else is the lock's, which is Sync for these `T`.
unsafe impl<T: Send + Sync> Sync for WorldInner<T> {}

const WRITING: usize = usize::MAX;

#[inline(always)]
fn this_thread() -> usize {
    thread_local! { static MARK: u8 = const { 0 }; }
    MARK.with(|mark| mark as *const u8 as usize)
}

impl<T> Clone for WorldLock<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

enum Release<'a> {
    Lock(&'a parking_lot::RawRwLock),
    Session(&'a std::cell::Cell<usize>),
}

pub struct WorldLockRead<'a, T: ?Sized> {
    value: std::ptr::NonNull<T>,
    release: Release<'a>,
}

pub struct WorldLockWrite<'a, T: ?Sized> {
    value: std::ptr::NonNull<T>,
    release: Release<'a>,
    _value_type: std::marker::PhantomData<&'a mut T>,
}

// SAFETY: as for the lock's own guards — shared, a guard only hands out `&T`; it is
// released on the thread that took it (it is not `Send`).
unsafe impl<T: ?Sized + Sync> Sync for WorldLockRead<'_, T> {}
unsafe impl<T: ?Sized + Sync> Sync for WorldLockWrite<'_, T> {}

impl<T: ?Sized> std::ops::Deref for WorldLockRead<'_, T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: the borrow this guard holds keeps the value alive and unwritten.
        unsafe { self.value.as_ref() }
    }
}

impl<T: ?Sized> std::ops::Deref for WorldLockWrite<'_, T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        // SAFETY: this guard's borrow is the only one.
        unsafe { self.value.as_ref() }
    }
}

impl<T: ?Sized> std::ops::DerefMut for WorldLockWrite<'_, T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: this guard's borrow is the only one.
        unsafe { self.value.as_mut() }
    }
}

impl<T: ?Sized> Drop for WorldLockRead<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        use parking_lot::lock_api::RawRwLock as _;
        match self.release {
            Release::Session(borrows) => borrows.set(borrows.get() - 1),
            // SAFETY: this guard took a shared lock.
            Release::Lock(raw) => unsafe { raw.unlock_shared() },
        }
    }
}

impl<T: ?Sized> Drop for WorldLockWrite<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        use parking_lot::lock_api::RawRwLock as _;
        match self.release {
            Release::Session(borrows) => borrows.set(0),
            // SAFETY: this guard took the lock exclusively.
            Release::Lock(raw) => unsafe { raw.unlock_exclusive() },
        }
    }
}

impl<'a, T: ?Sized> WorldLockRead<'a, T> {
    #[inline]
    pub fn map<U: ?Sized>(this: Self, f: impl FnOnce(&T) -> &U) -> WorldLockRead<'a, U> {
        let value = std::ptr::NonNull::from(f(&this));
        let this = std::mem::ManuallyDrop::new(this);
        // SAFETY: moved out of a guard that is never dropped.
        let release = unsafe { std::ptr::read(&this.release) };
        WorldLockRead { value, release }
    }

    #[inline]
    pub fn try_map<U: ?Sized>(
        this: Self,
        f: impl FnOnce(&T) -> Option<&U>,
    ) -> Result<WorldLockRead<'a, U>, Self> {
        let Some(value) = f(&this).map(std::ptr::NonNull::from) else {
            return Err(this);
        };
        let this = std::mem::ManuallyDrop::new(this);
        // SAFETY: moved out of a guard that is never dropped.
        let release = unsafe { std::ptr::read(&this.release) };
        Ok(WorldLockRead { value, release })
    }
}

impl<'a, T: ?Sized> WorldLockWrite<'a, T> {
    #[inline]
    pub fn map<U: ?Sized>(
        mut this: Self,
        f: impl FnOnce(&mut T) -> &mut U,
    ) -> WorldLockWrite<'a, U> {
        let value = std::ptr::NonNull::from(f(&mut this));
        let this = std::mem::ManuallyDrop::new(this);
        // SAFETY: moved out of a guard that is never dropped.
        let release = unsafe { std::ptr::read(&this.release) };
        WorldLockWrite {
            value,
            release,
            _value_type: std::marker::PhantomData,
        }
    }

    #[inline]
    pub fn try_map<U: ?Sized>(
        mut this: Self,
        f: impl FnOnce(&mut T) -> Option<&mut U>,
    ) -> Result<WorldLockWrite<'a, U>, Self> {
        let Some(value) = f(&mut this).map(std::ptr::NonNull::from) else {
            return Err(this);
        };
        let this = std::mem::ManuallyDrop::new(this);
        // SAFETY: moved out of a guard that is never dropped.
        let release = unsafe { std::ptr::read(&this.release) };
        Ok(WorldLockWrite {
            value,
            release,
            _value_type: std::marker::PhantomData,
        })
    }
}

impl<T> WorldLock<T> {
    pub fn new(value: T) -> Self {
        Self(std::sync::Arc::new(WorldInner {
            lock: parking_lot::RwLock::new(value),
            owner: std::sync::atomic::AtomicUsize::new(0),
            borrows: std::cell::Cell::new(0),
        }))
    }

    #[inline(always)]
    fn in_session(&self) -> bool {
        self.0.owner.load(std::sync::atomic::Ordering::Relaxed) == this_thread()
    }

    #[inline(always)]
    fn data(&self) -> std::ptr::NonNull<T> {
        // SAFETY: the lock's value pointer is never null.
        unsafe { std::ptr::NonNull::new_unchecked(self.0.lock.data_ptr()) }
    }

    #[inline]
    pub fn borrow(&self) -> WorldLockRead<'_, T> {
        use parking_lot::lock_api::RawRwLockRecursive as _;
        if self.in_session() {
            let borrows = &self.0.borrows;
            if borrows.get() == WRITING {
                read_while_writing();
            }
            borrows.set(borrows.get() + 1);
            return WorldLockRead {
                value: self.data(),
                release: Release::Session(borrows),
            };
        }
        // SAFETY: taken here, released by the guard.
        let raw = unsafe { self.0.lock.raw() };
        raw.lock_shared_recursive();
        WorldLockRead {
            value: self.data(),
            release: Release::Lock(raw),
        }
    }

    pub fn borrow_mut(&self) -> WorldLockWrite<'_, T> {
        if phase::in_parallel() {
            written_in_parallel();
        }
        match self.write() {
            Some(guard) => guard,
            None => already_borrowed(),
        }
    }

    #[inline]
    pub fn try_borrow_mut(&self) -> Option<WorldLockWrite<'_, T>> {
        if phase::in_parallel() {
            return None;
        }
        self.write()
    }

    #[inline]
    fn write(&self) -> Option<WorldLockWrite<'_, T>> {
        use parking_lot::lock_api::RawRwLock as _;
        if self.in_session() {
            let borrows = &self.0.borrows;
            if borrows.get() != 0 {
                return None;
            }
            borrows.set(WRITING);
            return Some(WorldLockWrite {
                value: self.data(),
                release: Release::Session(borrows),
                _value_type: std::marker::PhantomData,
            });
        }
        // SAFETY: taken here, released by the guard.
        let raw = unsafe { self.0.lock.raw() };
        raw.try_lock_exclusive().then(|| WorldLockWrite {
            value: self.data(),
            release: Release::Lock(raw),
            _value_type: std::marker::PhantomData,
        })
    }

    pub fn session(&self, body: impl FnOnce()) {
        use parking_lot::lock_api::RawRwLock as _;
        if self.in_session() || phase::in_parallel() {
            return body();
        }
        // SAFETY: taken here, released below once no borrow of the session is left.
        let raw = unsafe { self.0.lock.raw() };
        if !raw.try_lock_exclusive() {
            return body();
        }
        struct End<'a, T>(&'a WorldInner<T>);
        impl<T> Drop for End<'_, T> {
            fn drop(&mut self) {
                use parking_lot::lock_api::RawRwLock as _;
                if self.0.borrows.get() != 0 {
                    if !asterune_platform::thread::panicking() {
                        panic!("a borrow of the world outlived the session it was taken in");
                    }
                    return;
                }
                self.0.owner.store(0, std::sync::atomic::Ordering::Relaxed);
                // SAFETY: the session took the lock exclusively, and no borrow of it is left.
                unsafe { self.0.lock.raw().unlock_exclusive() };
            }
        }
        self.0
            .owner
            .store(this_thread(), std::sync::atomic::Ordering::Relaxed);
        let _end = End(&self.0);
        body();
    }

    pub fn ptr_eq(left: &Self, right: &Self) -> bool {
        std::sync::Arc::ptr_eq(&left.0, &right.0)
    }

    pub fn session_open(&self) -> bool {
        self.0.owner.load(std::sync::atomic::Ordering::Relaxed) != 0
    }

    pub fn hold<R>(&self, body: impl FnOnce() -> R) -> R {
        let guard = self.borrow();
        let this = std::sync::Arc::as_ptr(&self.0) as *const ();
        let value = &*guard as *const T as *const ();
        struct Restore((*const (), *const ()));
        impl Drop for Restore {
            fn drop(&mut self) {
                HELD.with(|held| held.set(self.0));
            }
        }
        let _restore = Restore(HELD.with(|held| held.replace((this, value))));
        let result = body();
        drop(_restore);
        drop(guard);
        result
    }

    #[inline]
    pub fn with_read<R>(&self, body: impl FnOnce(&T) -> R) -> R {
        let (lock, value) = HELD.with(std::cell::Cell::get);
        if lock == std::sync::Arc::as_ptr(&self.0) as *const () {
            // SAFETY: `hold` set this pointer on this thread from a read guard
            // of this very lock, and that guard lives until `hold` returns —
            // after it has put the previous pointer back, on unwind as well.
            // `body` cannot keep the reference: it is borrowed for the call
            // only. A write on this thread in the meantime would have to take
            // the lock, which the held read refuses (`borrow_mut` panics), so
            // nothing can change the value under the reference.
            return body(unsafe { &*(value as *const T) });
        }
        body(&self.borrow())
    }
}

#[cold]
#[inline(never)]
fn written_in_parallel() -> ! {
    panic!(
        "cannot write to World during parallel phase (thread {:?}); defer writes until after \
         the parallel barrier.",
        asterune_platform::thread::current().id()
    );
}

#[cold]
#[inline(never)]
fn already_borrowed() -> ! {
    panic!(
        "World is already borrowed for reading on thread {:?} ({} phase); drop the read guard \
         before writing.",
        asterune_platform::thread::current().id(),
        phase::phase().name()
    );
}

#[cold]
#[inline(never)]
fn read_while_writing() -> ! {
    panic!(
        "the world is already borrowed: something is reading it while a write to it is \
         still live on this thread ({:?}, {} phase). Drop the write first.",
        asterune_platform::thread::current().id(),
        phase::phase().name()
    );
}

thread_local! {
    static HELD: std::cell::Cell<(*const (), *const ())> =
        const { std::cell::Cell::new((std::ptr::null(), std::ptr::null())) };
}
#[cfg(test)]
mod world_lock_tests {
    use super::*;

    #[test]
    fn concurrent_readers_share_lock() {
        let world = WorldLock::new(vec![1u32, 2, 3]);
        let inside = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        asterune_platform::thread::scope(|scope| {
            for _ in 0..8 {
                let world = world.clone();
                let inside = inside.clone();
                scope.spawn(move || {
                    let held = world.borrow();
                    inside.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    while inside.load(std::sync::atomic::Ordering::SeqCst) < 8 {
                        std::hint::spin_loop();
                    }
                    assert_eq!(held.len(), 3);
                });
            }
        });
        assert_eq!(inside.load(std::sync::atomic::Ordering::SeqCst), 8);
    }

    #[test]
    fn writer_blocks_readers() {
        let world = WorldLock::new(0u64);
        let mut held = world.borrow_mut();
        let read = asterune_platform::thread::scope(|scope| {
            let reader = scope.spawn(|| *world.borrow());
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(20));
            *held = 7;
            drop(held);
            reader.join().expect("the reader thread panicked")
        });
        assert_eq!(
            read, 7,
            "the reader saw the write, and only after it was done"
        );
    }

    #[test]
    fn contended_write_panics_immediately() {
        let world = WorldLock::new(0u64);
        let _read = world.borrow();
        let started = asterune_platform::time::Instant::now();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _write = world.borrow_mut();
        }));
        let message = match outcome {
            Ok(()) => panic!("a write inside a live read was handed the lock"),
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default(),
        };
        assert!(
            started.elapsed() < asterune_platform::time::Duration::from_secs(1),
            "the write waited"
        );
        assert!(message.contains("already borrowed"), "{message}");
        assert!(
            message.contains("serial phase"),
            "the report names the phase: {message}"
        );
    }

    fn panic_message(outcome: asterune_platform::thread::Result<()>) -> String {
        match outcome {
            Ok(()) => panic!("expected a panic"),
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default(),
        }
    }

    #[test]
    fn session_enforces_refcell_borrow_rules() {
        let world = WorldLock::new(vec![1u32]);
        world.session(|| {
            assert!(world.session_open());
            {
                let a = world.borrow();
                let b = world.borrow();
                assert_eq!((a[0], b[0]), (1, 1));
                assert!(world.try_borrow_mut().is_none(), "a write past live reads");
            }
            world.borrow_mut().push(2);
            {
                let write = world.borrow_mut();
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _read = world.borrow();
                }));
                assert!(panic_message(outcome).contains("already borrowed"));
                drop(write);
            }
            let read = world.borrow();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _write = world.borrow_mut();
            }));
            let message = panic_message(outcome);
            assert!(message.contains("already borrowed"), "{message}");
            drop(read);
            world.session(|| world.borrow_mut().push(3));
        });
        assert!(!world.session_open());
        assert_eq!(*world.borrow(), vec![1, 2, 3]);
        drop(world.borrow_mut());
    }

    #[test]
    fn session_blocks_other_threads() {
        let world = WorldLock::new(0u64);
        let entered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let read = asterune_platform::thread::scope(|scope| {
            let mut reader = None;
            world.session(|| {
                *world.borrow_mut() = 1;
                reader = Some(scope.spawn(|| {
                    entered.store(true, std::sync::atomic::Ordering::SeqCst);
                    *world.borrow()
                }));
                while !entered.load(std::sync::atomic::Ordering::SeqCst) {
                    std::hint::spin_loop();
                }
                asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(
                    20,
                ));
                *world.borrow_mut() = 7;
            });
            reader.unwrap().join().expect("the reader thread panicked")
        });
        assert_eq!(
            read, 7,
            "the reader saw the session's last write, after it ended"
        );
    }

    #[test]
    fn active_borrow_prevents_session() {
        let world = WorldLock::new(0u64);
        let outer = world.borrow();
        world.session(|| {
            assert!(!world.session_open());
            assert_eq!(*world.borrow(), 0);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _write = world.borrow_mut();
            }));
            assert!(panic_message(outcome).contains("already borrowed"));
        });
        drop(outer);
        let write = world.borrow_mut();
        world.session(|| assert!(!world.session_open()));
        drop(write);
    }

    #[test]
    fn borrow_outliving_session_is_rejected() {
        let world = WorldLock::new(0u64);
        let mut kept = None;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            world.session(|| kept = Some(world.borrow()));
        }));
        assert!(panic_message(outcome).contains("outlived the session"));
        assert!(world.session_open());
        assert_eq!(**kept.as_ref().unwrap(), 0);
    }

    #[test]
    fn mapped_guards_work_across_session_boundaries() {
        let world = WorldLock::new((1u32, Some(2u32)));
        let check = || {
            let first = WorldLockRead::map(world.borrow(), |pair| &pair.0);
            assert_eq!(*first, 1);
            let missing = WorldLockRead::try_map(world.borrow(), |_| None::<&u32>);
            assert_eq!(missing.err().map(|guard| guard.0), Some(1));
            drop(first);
            {
                let mut second =
                    WorldLockWrite::try_map(world.borrow_mut(), |pair| pair.1.as_mut())
                        .ok()
                        .unwrap();
                *second += 1;
            }
            world.hold(|| {
                assert_eq!(world.with_read(|pair| pair.1), Some(3));
                assert!(world.try_borrow_mut().is_none(), "a write under a hold");
            });
            *WorldLockWrite::map(world.borrow_mut(), |pair| &mut pair.1) = Some(2);
        };
        check();
        world.session(check);
        check();
    }

    #[test]
    fn parallel_phase_write_panics() {
        let world = WorldLock::new(0u64);
        let _phase = crate::phase::PhaseGuard::parallel();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _write = world.borrow_mut();
        }));
        let message = match outcome {
            Ok(()) => panic!("a write in the parallel phase was handed the lock"),
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default(),
        };
        assert!(message.contains("parallel phase"), "{message}");
    }
}
