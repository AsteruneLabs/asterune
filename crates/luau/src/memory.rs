use asterune_luau_vm::gc::Collector;

#[repr(transparent)]
pub(crate) struct MemoryState(Collector);

impl MemoryState {
    #[inline]
    pub(crate) unsafe fn get(state: *mut ffi::lua_State) -> *mut Self {
        &mut (*(*state).global).gc as *mut Collector as *mut MemoryState
    }

    #[inline]
    pub(crate) fn used_memory(&self) -> usize {
        self.0.totalbytes
    }

    #[inline]
    pub(crate) fn memory_limit(&self) -> usize {
        if self.0.limit == usize::MAX {
            0
        } else {
            self.0.limit
        }
    }

    #[inline]
    pub(crate) fn set_memory_limit(&mut self, limit: usize) -> usize {
        let previous = self.memory_limit();
        self.0.limit = if limit == 0 { usize::MAX } else { limit };
        previous
    }

    #[inline]
    pub(crate) unsafe fn relax_limit_with(state: *mut ffi::lua_State, f: impl FnOnce()) {
        let mem_state = Self::get(state);
        let limit = (*mem_state).0.limit;
        (*mem_state).0.limit = usize::MAX;
        f();
        (*mem_state).0.limit = limit;
    }

    #[inline]
    pub(crate) unsafe fn limit_reached(state: *mut ffi::lua_State) -> bool {
        (*Self::get(state)).0.limit_reached
    }
}
