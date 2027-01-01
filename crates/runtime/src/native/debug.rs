use std::cell::RefCell;
use std::ffi::{CString, c_char};
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::world::World;

static WORLD: AtomicPtr<World> = AtomicPtr::new(std::ptr::null_mut());

pub(crate) struct Running;

impl Running {
    pub(crate) fn note(world: &World) -> Self {
        WORLD.store(world as *const World as *mut World, Ordering::Relaxed);
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        WORLD.store(std::ptr::null_mut(), Ordering::Relaxed);
    }
}

/// For a debugger, with the game stopped inside a system: instance `id`'s
/// path and class (`World.Arena.Door (Part)`), or null when no system is
/// running or there is no such instance. Never called by the game.
///
/// # Safety
///
/// Only a debugger calls it, while every thread is stopped: the world it
/// reads is the one the stopped system holds.
#[unsafe(no_mangle)]
pub extern "C" fn asterune_debug_instance(id: u64) -> *const c_char {
    thread_local! {
        static TEXT: RefCell<CString> = RefCell::new(CString::default());
    }
    let world = WORLD.load(Ordering::Relaxed);
    if world.is_null() {
        return std::ptr::null();
    }
    // SAFETY: see above: the program is stopped by the debugger.
    let world = unsafe { &*world };
    let Some(node) = world.instances().get(id) else {
        return std::ptr::null();
    };
    let path = world
        .instances()
        .full_name(id)
        .unwrap_or_else(|| node.name.clone());
    let text = format!("{path} ({})", node.class.name());
    TEXT.with(|cell| {
        *cell.borrow_mut() = CString::new(text).unwrap_or_default();
        cell.borrow().as_ptr()
    })
}

pub(crate) fn keep() {
    std::hint::black_box(asterune_debug_instance as extern "C" fn(u64) -> *const c_char);
}
