use std::fmt;
use std::os::raw::{c_int, c_void};
use std::sync::Arc;

use crate::state::{Lua, LuaGuard, RawLua};
use crate::types::ReentrantMutex;

pub struct ValueRef {
    pub(crate) lua: RefLua,
    pub(crate) index: c_int,
    pub(crate) drop: bool,
}

// SAFETY: a state is used by one thread at a time.
unsafe impl Send for ValueRef {}
unsafe impl Sync for ValueRef {}

#[derive(Clone, Copy)]
pub(crate) struct RefLua(*const ReentrantMutex<RawLua>);

impl RefLua {
    #[track_caller]
    #[inline(always)]
    pub(crate) fn lock(&self) -> LuaGuard {
        assert!(self.alive(), "Lua instance is destroyed");
        LuaGuard::borrowed(unsafe { (*self.0).lock() })
    }

    #[inline(always)]
    pub(crate) fn try_lock(&self) -> Option<LuaGuard> {
        if self.alive() {
            Some(LuaGuard::borrowed(unsafe { (*self.0).lock() }))
        } else {
            None
        }
    }

    #[inline(always)]
    fn alive(&self) -> bool {
        // SAFETY: the allocation lives while any handle does, whether or not the
        // state does; reading the strong count needs only the allocation.
        let arc = std::mem::ManuallyDrop::new(unsafe { Arc::from_raw(self.0) });
        Arc::strong_count(&arc) != 0
    }

    #[track_caller]
    pub(crate) fn upgrade(&self) -> Lua {
        assert!(self.alive(), "Lua instance is destroyed");
        // SAFETY: as in `alive`, and the strong count isn't zero.
        unsafe {
            Arc::increment_strong_count(self.0);
            Lua::from_arc(Arc::from_raw(self.0))
        }
    }

    #[inline(always)]
    pub(crate) fn ptr(&self) -> *const ReentrantMutex<RawLua> {
        self.0
    }

    #[inline(always)]
    fn acquire(ptr: *const ReentrantMutex<RawLua>) {
        unsafe {
            let live = &(*ptr).live_refs;
            if live.get() == 0 {
                let arc = std::mem::ManuallyDrop::new(Arc::from_raw(ptr));
                std::mem::forget(Arc::downgrade(&arc));
            }
            live.set(live.get() + 1);
        }
    }

    #[inline(always)]
    fn release(ptr: *const ReentrantMutex<RawLua>) {
        unsafe {
            let live = &(*ptr).live_refs;
            live.set(live.get() - 1);
            if live.get() == 0 {
                drop(std::sync::Weak::from_raw(ptr));
            }
        }
    }
}

impl PartialEq for RefLua {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl ValueRef {
    #[inline]
    pub(crate) fn new(lua: &RawLua, index: c_int) -> Self {
        let ptr = lua.self_ptr();
        RefLua::acquire(ptr);
        ValueRef {
            lua: RefLua(ptr),
            index,
            drop: true,
        }
    }

    #[inline]
    pub(crate) fn to_pointer(&self) -> *const c_void {
        let lua = self.lua.lock();
        unsafe { ffi::lua_topointer(lua.ref_thread(), self.index) }
    }

    #[inline]
    pub(crate) fn copy(&self) -> Self {
        RefLua::acquire(self.lua.0);
        ValueRef {
            lua: self.lua,
            index: self.index,
            drop: false,
        }
    }
}

impl fmt::Debug for ValueRef {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Ref({:p})", self.to_pointer())
    }
}

impl Clone for ValueRef {
    fn clone(&self) -> Self {
        unsafe { self.lua.lock().clone_ref(self) }
    }
}

impl Drop for ValueRef {
    fn drop(&mut self) {
        if self.drop {
            if let Some(lua) = self.lua.try_lock() {
                unsafe { lua.drop_ref(self) };
            }
        }
        RefLua::release(self.lua.0);
    }
}

impl PartialEq for ValueRef {
    fn eq(&self, other: &Self) -> bool {
        assert!(
            self.lua == other.lua,
            "Lua instance passed Value created from a different main Lua state"
        );
        let lua = self.lua.lock();
        unsafe { ffi::lua_rawequal(lua.ref_thread(), self.index, other.index) == 1 }
    }
}
