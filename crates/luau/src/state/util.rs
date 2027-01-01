use std::os::raw::c_int;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::state::{ExtraData, RawLua};
use crate::util::{self, get_internal_metatable, WrappedFailure};

struct StateGuard<'a>(&'a RawLua, *mut ffi::lua_State);

impl<'a> StateGuard<'a> {
    fn new(inner: &'a RawLua, mut state: *mut ffi::lua_State) -> Self {
        state = inner.state.replace(state);
        Self(inner, state)
    }
}

impl Drop for StateGuard<'_> {
    fn drop(&mut self) {
        self.0.state.set(self.1);
    }
}

pub(super) unsafe fn callback_error_ext<F, R>(
    state: *mut ffi::lua_State,
    mut extra: *mut ExtraData,
    f: F,
) -> R
where
    F: FnOnce(*mut ExtraData, c_int) -> Result<R>,
{
    if extra.is_null() {
        extra = ExtraData::get(state);
    }

    let nargs = ffi::lua_gettop(state);

    enum PreallocatedFailure {
        New(*mut WrappedFailure),
        Reserved,
    }

    impl PreallocatedFailure {
        unsafe fn reserve(state: *mut ffi::lua_State, extra: *mut ExtraData) -> Self {
            if (*extra).wrapped_failure_top > 0 {
                (*extra).wrapped_failure_top -= 1;
                return PreallocatedFailure::Reserved;
            }

            // We need to check stack for Luau in case when callback is called from interrupt
            // See https://github.com/luau-lang/luau/issues/446 and mlua #142 and #153
            ffi::lua_rawcheckstack(state, 2);
            let ud = WrappedFailure::new_userdata(state);
            ffi::lua_insert(state, 1);
            PreallocatedFailure::New(ud)
        }

        #[cold]
        unsafe fn r#use(
            &self,
            state: *mut ffi::lua_State,
            extra: *mut ExtraData,
        ) -> *mut WrappedFailure {
            let ref_thread = (*extra).ref_thread;
            match *self {
                PreallocatedFailure::New(ud) => {
                    ffi::lua_settop(state, 1);
                    ud
                }
                PreallocatedFailure::Reserved => {
                    let index = (*extra).wrapped_failure_pool.pop().unwrap();
                    ffi::lua_settop(state, 0);
                    ffi::lua_rawcheckstack(state, 2);
                    ffi::lua_xpush(ref_thread, state, index);
                    ffi::lua_pushnil(ref_thread);
                    ffi::lua_replace(ref_thread, index);
                    (*extra).ref_free.push(index);
                    ffi::lua_touserdata(state, -1) as *mut WrappedFailure
                }
            }
        }

        unsafe fn release(self, state: *mut ffi::lua_State, extra: *mut ExtraData) {
            let ref_thread = (*extra).ref_thread;
            match self {
                PreallocatedFailure::New(_) => {
                    ffi::lua_rotate(state, 1, -1);
                    ffi::lua_xmove(state, ref_thread, 1);
                    let index = ref_stack_pop(extra);
                    (*extra).wrapped_failure_pool.push(index);
                    (*extra).wrapped_failure_top += 1;
                }
                PreallocatedFailure::Reserved => (*extra).wrapped_failure_top += 1,
            }
        }
    }

    let prealloc_failure = PreallocatedFailure::reserve(state, extra);

    match catch_unwind(AssertUnwindSafe(|| {
        let rawlua = (*extra).raw_lua();
        let _guard = StateGuard::new(rawlua, state);
        f(extra, nargs)
    })) {
        Ok(Ok(r)) => {
            prealloc_failure.release(state, extra);
            r
        }
        Ok(Err(err)) => {
            let wrapped_error = prealloc_failure.r#use(state, extra);

            let traceback = if ffi::lua_checkstack(state, ffi::LUA_TRACEBACK_STACK) != 0 {
                ffi::luaL_traceback(state, state, ptr::null(), 0);
                let traceback = util::to_string(state, -1);
                ffi::lua_pop(state, 1);
                traceback
            } else {
                "<not enough stack space for traceback>".to_string()
            };
            let cause = Arc::new(err);
            ptr::write(
                wrapped_error,
                WrappedFailure::Error(Error::CallbackError { traceback, cause }),
            );
            get_internal_metatable::<WrappedFailure>(state);
            ffi::lua_setmetatable(state, -2);

            ffi::lua_error(state)
        }
        Err(p) => {
            let wrapped_panic = prealloc_failure.r#use(state, extra);
            ptr::write(wrapped_panic, WrappedFailure::Panic(Some(p)));
            get_internal_metatable::<WrappedFailure>(state);
            ffi::lua_setmetatable(state, -2);
            ffi::lua_error(state)
        }
    }
}

pub(super) unsafe fn ref_stack_pop(extra: *mut ExtraData) -> c_int {
    let extra = &mut *extra;
    if let Some(free) = extra.ref_free.pop() {
        ffi::lua_replace(extra.ref_thread, free);
        return free;
    }

    if extra.ref_stack_top >= extra.ref_stack_size {
        let mut inc = extra.ref_stack_size;
        while inc > 0 && !ffi::lua_growstack(extra.ref_thread, inc) {
            inc /= 2;
        }
        if inc == 0 {
            ffi::lua_pop(extra.ref_thread, 1);
            let top = extra.ref_stack_top;
            panic!(
                "cannot create a Lua reference, out of auxiliary stack space (used {top} slots)"
            );
        }
        extra.ref_stack_size += inc;
    }
    extra.ref_stack_top += 1;
    extra.ref_stack_top
}

#[inline]
pub(crate) unsafe fn run_host<R>(
    state: *mut ffi::lua_State,
    f: impl FnOnce(&RawLua) -> Result<R>,
) -> asterune_luau_vm::VResult<R> {
    run_host_boxed(state, |rawlua| f(rawlua).map_err(crate::types::boxed_error))
}

#[inline]
pub(crate) unsafe fn run_host_boxed<R>(
    state: *mut ffi::lua_State,
    f: impl FnOnce(&RawLua) -> std::result::Result<R, Box<Error>>,
) -> asterune_luau_vm::VResult<R> {
    let extra = ExtraData::get(state);
    let rawlua = (*extra).raw_lua();
    let previous = rawlua.state.replace(state);
    let result = catch_unwind(AssertUnwindSafe(|| f(rawlua)));
    rawlua.state.set(previous);
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(raise_error(state, *err)),
        Err(payload) => Err(raise_panic(state, payload)),
    }
}

#[cold]
#[inline(never)]
unsafe fn raise_error(state: *mut ffi::lua_State, err: Error) -> asterune_luau_vm::Status {
    let traceback = if ffi::lua_checkstack(state, ffi::LUA_TRACEBACK_STACK) != 0 {
        ffi::luaL_traceback(state, state, ptr::null(), 0);
        let traceback = util::to_string(state, -1);
        ffi::lua_pop(state, 1);
        traceback
    } else {
        "<not enough stack space for traceback>".to_string()
    };
    let cause = Arc::new(err);
    push_failure(
        state,
        WrappedFailure::Error(Error::CallbackError { traceback, cause }),
    )
}

#[cold]
#[inline(never)]
unsafe fn raise_panic(
    state: *mut ffi::lua_State,
    payload: Box<dyn std::any::Any + Send>,
) -> asterune_luau_vm::Status {
    let payload = match payload.downcast::<asterune_luau_vm::ldo::LuaThrow>() {
        Ok(thrown) => return thrown.0,
        Err(payload) => payload,
    };
    push_failure(state, WrappedFailure::Panic(Some(payload)))
}

unsafe fn push_failure(
    state: *mut ffi::lua_State,
    failure: WrappedFailure,
) -> asterune_luau_vm::Status {
    let _ = ffi::lua_checkstack(state, 2);
    match asterune_luau_vm::ldo::catch(|| {
        crate::util::push_internal_userdata(state, failure, false)
    }) {
        Ok(_) => asterune_luau_vm::Status::Run,
        Err(status) => status,
    }
}
