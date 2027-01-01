use std::any::Any;
use std::fmt::Write as _;
use std::mem::MaybeUninit;
use std::os::raw::{c_int, c_void};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::memory::MemoryState;
use crate::state::ExtraData;
use crate::util::{
    check_stack, get_internal_userdata, init_internal_metatable, push_internal_userdata,
    push_string, push_table, rawset_field, to_string, TypeKey, DESTRUCTED_USERDATA_METATABLE,
};

static WRAPPED_FAILURE_TYPE_KEY: u8 = 0;

pub(crate) enum WrappedFailure {
    None,
    Error(Error),
    Panic(Option<Box<dyn Any + Send + 'static>>),
}

impl TypeKey for WrappedFailure {
    #[inline(always)]
    fn type_key() -> *const c_void {
        &WRAPPED_FAILURE_TYPE_KEY as *const u8 as *const c_void
    }
}

impl WrappedFailure {
    pub(crate) unsafe fn new_userdata(state: *mut ffi::lua_State) -> *mut Self {
        push_internal_userdata(state, WrappedFailure::None, false).unwrap()
    }
}

// The stack must initially hold only the callback arguments. Error handling reserves
// slots below them so `pop_error` can resume a panic after Lua unwinds.
unsafe fn callback_error<F, R>(state: *mut ffi::lua_State, f: F) -> R
where
    F: FnOnce(c_int) -> Result<R>,
{
    let nargs = ffi::lua_gettop(state);

    let extra_stack = if nargs < 2 { 2 - nargs } else { 1 };
    ffi::luaL_checkstack(
        state,
        extra_stack,
        cstr!("not enough stack space for callback error handling"),
    );

    let ud = WrappedFailure::new_userdata(state);
    ffi::lua_rotate(state, 1, 1);

    match catch_unwind(AssertUnwindSafe(|| f(nargs))) {
        Ok(Ok(r)) => {
            ffi::lua_remove(state, 1);
            r
        }
        Ok(Err(err)) => {
            ffi::lua_settop(state, 1);

            let traceback = if ffi::lua_checkstack(state, ffi::LUA_TRACEBACK_STACK) != 0 {
                ffi::luaL_traceback(state, state, ptr::null(), 0);
                let traceback = to_string(state, -1);
                ffi::lua_pop(state, 1);
                traceback
            } else {
                "<not enough stack space for traceback>".to_string()
            };
            let cause = Arc::new(err);
            let wrapped_error = WrappedFailure::Error(Error::CallbackError { traceback, cause });
            ptr::write(ud, wrapped_error);
            ffi::lua_error(state)
        }
        Err(p) => {
            ffi::lua_settop(state, 1);
            ptr::write(ud, WrappedFailure::Panic(Some(p)));
            ffi::lua_error(state)
        }
    }
}

pub(crate) unsafe fn pop_error(state: *mut ffi::lua_State, err_code: c_int) -> Error {
    mlua_debug_assert!(
        err_code != ffi::LUA_OK && err_code != ffi::LUA_YIELD,
        "pop_error called with non-error return code"
    );

    match get_internal_userdata::<WrappedFailure>(state, -1, ptr::null()).as_mut() {
        Some(WrappedFailure::Error(err)) => {
            ffi::lua_pop(state, 1);
            err.clone()
        }
        Some(WrappedFailure::Panic(panic)) => {
            if let Some(p) = panic.take() {
                resume_unwind(p);
            } else {
                Error::PreviouslyResumedPanic
            }
        }
        _ => {
            let err_string = to_string(state, -1);
            ffi::lua_pop(state, 1);

            match err_code {
                ffi::LUA_ERRRUN => Error::RuntimeError(err_string),
                ffi::LUA_ERRSYNTAX => Error::SyntaxError {
                    incomplete_input: err_string.ends_with("<eof>")
                        || err_string.ends_with("'<eof>'"),
                    message: err_string,
                },
                ffi::LUA_ERRERR => Error::RuntimeError(err_string),
                ffi::LUA_ERRMEM => Error::MemoryError(err_string),
                _ => mlua_panic!("unrecognized lua error code"),
            }
        }
    }
}

// The caller must reserve two extra stack slots for the protected call.
pub(crate) unsafe fn protect_lua_call(
    state: *mut ffi::lua_State,
    nargs: c_int,
    f: unsafe extern "C-unwind" fn(*mut ffi::lua_State) -> c_int,
) -> Result<()> {
    let stack_start = ffi::lua_gettop(state) - nargs;

    let extra = ExtraData::get(state);
    if extra.is_null() {
        MemoryState::relax_limit_with(state, || {
            ffi::lua_pushcfunction(state, error_traceback);
            ffi::lua_pushcfunction(state, f);
        });
    } else {
        let ref_thread = (*extra).ref_thread;
        push_from_ref_thread(state, ref_thread, ExtraData::ERROR_TRACEBACK_IDX);
        let index = (*extra).protected_function(f as usize, |ref_thread| {
            MemoryState::relax_limit_with(ref_thread, || ffi::lua_pushcfunction(ref_thread, f));
        });
        push_from_ref_thread(state, ref_thread, index);
    }
    if nargs > 0 {
        ffi::lua_rotate(state, stack_start + 1, 2);
    }

    let ret = ffi::lua_pcall(state, nargs, ffi::LUA_MULTRET, stack_start + 1);
    ffi::lua_remove(state, stack_start + 1);

    if ret == ffi::LUA_OK {
        Ok(())
    } else {
        Err(pop_error(state, ret))
    }
}

#[inline(always)]
unsafe fn push_from_ref_thread(
    state: *mut ffi::lua_State,
    ref_thread: *mut ffi::lua_State,
    index: c_int,
) {
    *(*state).top = *(*ref_thread).base.add(index as usize - 1);
    (*state).top = (*state).top.add(1);
}

// The closure shares the current frame. Use top-relative indices, leave exactly
// `nresults` results and reserve one extra slot (three during setup). The closure
// must never panic or hold Drop values across a Lua unwind.
pub(crate) unsafe fn protect_lua_closure<F, R>(
    state: *mut ffi::lua_State,
    nargs: c_int,
    nresults: c_int,
    f: F,
) -> Result<R>
where
    F: FnOnce(*mut ffi::lua_State) -> R,
    R: Copy,
{
    use asterune_luau_vm::{api, ldo, state::savestack};

    let extra = ExtraData::get(state);
    if extra.is_null() {
        return protect_lua_closure_framed(state, nargs, nresults, f);
    }

    let stack_start = ffi::lua_gettop(state) - nargs;
    push_from_ref_thread(state, (*extra).ref_thread, ExtraData::ERROR_TRACEBACK_IDX);
    if nargs > 0 {
        ffi::lua_rotate(state, stack_start + 1, 1);
    }
    let handler = (*state).base.add(stack_start as usize);
    let ef = savestack(state, handler);
    let old_top = savestack(state, handler.add(1));

    let mut result = MaybeUninit::<R>::uninit();
    let mut done = false;
    let status = ldo::pcall(
        state,
        |l| {
            api::rawcheckstack(l, ffi::LUA_MINSTACK)?;
            ldo::catch(|| {
                result.write(f(l));
                done = true;
            })
        },
        old_top,
        ef,
    );

    if status == ffi::LUA_OK as u8 && done {
        let top = ffi::lua_gettop(state);
        let n = if nresults == ffi::LUA_MULTRET {
            top - stack_start - 1
        } else {
            nresults
        };
        let dst = (*state).base.add(stack_start as usize);
        ptr::copy((*state).top.sub(n as usize), dst, n as usize);
        (*state).top = dst.add(n as usize);
        Ok(result.assume_init())
    } else if status == ffi::LUA_OK as u8 {
        ffi::lua_settop(state, stack_start);
        Err(Error::RuntimeError(
            "a protected host call was interrupted".to_string(),
        ))
    } else {
        ffi::lua_remove(state, stack_start + 1);
        Err(pop_error(state, status as c_int))
    }
}

pub(crate) unsafe fn protect_lua_closure_framed<F, R>(
    state: *mut ffi::lua_State,
    nargs: c_int,
    nresults: c_int,
    f: F,
) -> Result<R>
where
    F: FnOnce(*mut ffi::lua_State) -> R,
    R: Copy,
{
    struct Params<F, R: Copy> {
        function: Option<F>,
        result: MaybeUninit<R>,
        nresults: c_int,
    }

    unsafe extern "C-unwind" fn do_call<F, R>(state: *mut ffi::lua_State) -> c_int
    where
        F: FnOnce(*mut ffi::lua_State) -> R,
        R: Copy,
    {
        let params = ffi::lua_touserdata(state, -1) as *mut Params<F, R>;
        ffi::lua_pop(state, 1);

        let f = (*params).function.take().unwrap();
        (*params).result.write(f(state));

        if (*params).nresults == ffi::LUA_MULTRET {
            ffi::lua_gettop(state)
        } else {
            (*params).nresults
        }
    }

    let stack_start = ffi::lua_gettop(state) - nargs;

    MemoryState::relax_limit_with(state, || {
        ffi::lua_pushcfunction(state, error_traceback);
        ffi::lua_pushcfunction(state, do_call::<F, R>);
    });
    if nargs > 0 {
        ffi::lua_rotate(state, stack_start + 1, 2);
    }

    let mut params = Params {
        function: Some(f),
        result: MaybeUninit::uninit(),
        nresults,
    };

    ffi::lua_pushlightuserdata(state, &mut params as *mut Params<F, R> as *mut c_void);
    let ret = ffi::lua_pcall(state, nargs + 1, nresults, stack_start + 1);
    ffi::lua_remove(state, stack_start + 1);

    if ret == ffi::LUA_OK {
        Ok(params.result.assume_init())
    } else {
        Err(pop_error(state, ret))
    }
}

pub(crate) unsafe extern "C-unwind" fn error_traceback(state: *mut ffi::lua_State) -> c_int {
    // Luau calls error handler for memory allocation errors, skip it
    // See https://github.com/luau-lang/luau/issues/880
    if MemoryState::limit_reached(state) {
        return 0;
    }

    if ffi::lua_checkstack(state, 2) == 0 {
        return 1;
    }

    if get_internal_userdata::<WrappedFailure>(state, -1, ptr::null()).is_null() {
        let s = ffi::luaL_tolstring(state, -1, ptr::null_mut());
        if ffi::lua_checkstack(state, ffi::LUA_TRACEBACK_STACK) != 0 {
            ffi::luaL_traceback(state, state, s, 0);
            ffi::lua_remove(state, -2);
        }
    }

    1
}

// A variant of `error_traceback` that can safely inspect another (yielded) thread stack
pub(crate) unsafe fn error_traceback_thread(
    state: *mut ffi::lua_State,
    thread: *mut ffi::lua_State,
) {
    ffi::lua_xmove(thread, state, 1);

    if get_internal_userdata::<WrappedFailure>(state, -1, ptr::null()).is_null() {
        let s = ffi::luaL_tolstring(state, -1, ptr::null_mut());
        if ffi::lua_checkstack(state, ffi::LUA_TRACEBACK_STACK) != 0 {
            ffi::luaL_traceback(state, thread, s, 0);
            ffi::lua_remove(state, -2);
        }
    }
}

pub(crate) unsafe fn init_error_registry(state: *mut ffi::lua_State) -> Result<()> {
    check_stack(state, 7)?;

    static ERROR_PRINT_BUFFER_KEY: u8 = 0;

    unsafe extern "C-unwind" fn error_tostring(state: *mut ffi::lua_State) -> c_int {
        callback_error(state, |_| {
            check_stack(state, 3)?;

            let err_buf =
                match get_internal_userdata::<WrappedFailure>(state, -1, ptr::null()).as_ref() {
                    Some(WrappedFailure::Error(error)) => {
                        let err_buf_key = &ERROR_PRINT_BUFFER_KEY as *const u8 as *const c_void;
                        ffi::lua_rawgetp(state, ffi::LUA_REGISTRYINDEX, err_buf_key);
                        let err_buf = ffi::lua_touserdata(state, -1) as *mut String;
                        ffi::lua_pop(state, 2);

                        (*err_buf).clear();
                        let _ = write!(&mut (*err_buf), "{error}");
                        Ok(err_buf)
                    }
                    Some(WrappedFailure::Panic(Some(ref panic))) => {
                        let err_buf_key = &ERROR_PRINT_BUFFER_KEY as *const u8 as *const c_void;
                        ffi::lua_rawgetp(state, ffi::LUA_REGISTRYINDEX, err_buf_key);
                        let err_buf = ffi::lua_touserdata(state, -1) as *mut String;
                        (*err_buf).clear();
                        ffi::lua_pop(state, 2);

                        if let Some(msg) = panic.downcast_ref::<&str>() {
                            let _ = write!(&mut (*err_buf), "{msg}");
                        } else if let Some(msg) = panic.downcast_ref::<String>() {
                            let _ = write!(&mut (*err_buf), "{msg}");
                        } else {
                            let _ = write!(&mut (*err_buf), "<panic>");
                        };
                        Ok(err_buf)
                    }
                    Some(WrappedFailure::Panic(None)) => Err(Error::PreviouslyResumedPanic),
                    _ => Err(Error::UserDataTypeMismatch),
                }?;

            push_string(state, (*err_buf).as_bytes(), true)?;
            (*err_buf).clear();

            Ok(1)
        })
    }

    init_internal_metatable::<WrappedFailure>(
        state,
        Some(|state| {
            ffi::lua_pushcfunction(state, error_tostring);
            rawset_field(state, -2, "__tostring")
        }),
    )?;

    unsafe extern "C-unwind" fn destructed_error(state: *mut ffi::lua_State) -> c_int {
        callback_error(state, |_| Err(Error::UserDataDestructed))
    }

    push_table(state, 0, 26, true)?;
    ffi::lua_pushcfunction(state, destructed_error);
    for &method in &[
        "__add",
        "__sub",
        "__mul",
        "__div",
        "__mod",
        "__pow",
        "__unm",
        "__idiv",
        "__concat",
        "__len",
        "__eq",
        "__lt",
        "__le",
        "__index",
        "__newindex",
        "__call",
        "__tostring",
        "__iter",
    ] {
        ffi::lua_pushvalue(state, -1);
        rawset_field(state, -3, method)?;
    }
    ffi::lua_pop(state, 1);

    protect_lua!(state, 1, 0, fn(state) {
        let destructed_mt_key = &DESTRUCTED_USERDATA_METATABLE as *const u8 as *const c_void;
        ffi::lua_rawsetp(state, ffi::LUA_REGISTRYINDEX, destructed_mt_key);
    })?;

    init_internal_metatable::<String>(state, None)?;
    push_internal_userdata(state, String::new(), true)?;
    protect_lua!(state, 1, 0, fn(state) {
        let err_buf_key = &ERROR_PRINT_BUFFER_KEY as *const u8 as *const c_void;
        ffi::lua_rawsetp(state, ffi::LUA_REGISTRYINDEX, err_buf_key);
    })?;

    Ok(())
}
