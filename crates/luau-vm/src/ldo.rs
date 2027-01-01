use crate::debug;
use crate::func;
use crate::gc;
use crate::object::*;
use crate::state::*;
use crate::value::*;
use crate::vm;
use crate::{Status, VResult};

pub const PCRLUA: i32 = 0;
pub const PCRC: i32 = 1;
pub const PCRYIELD: i32 = 2;

pub const C_CALL_YIELD: i32 = -1;

#[inline(always)]
pub unsafe fn isyielded(l: *mut State) -> bool {
    unsafe { matches!((*l).status, LUA_YIELD | LUA_BREAK | SCHEDULED_REENTRY) }
}

#[inline(always)]
pub unsafe fn isyieldable(l: *mut State) -> bool {
    unsafe { (*l).n_ccalls <= (*l).base_ccalls }
}

pub unsafe fn precall(l: *mut State, func: *mut Value, nresults: i32) -> VResult<i32> {
    unsafe {
        let mut func = func;
        if !(*func).is_function() {
            let off = savestack(l, func);
            vm::tryfunctm(l, func)?;
            func = restorestack(l, off);
        }
        let ccl = (*func).cl();
        let ci = incr_ci(l)?;
        (*ci).func = func;
        (*ci).p = if (*ccl).is_c != 0 {
            std::ptr::null_mut()
        } else {
            (*ccl).p
        };
        (*ci).base = func.add(1);
        (*ci).top = (*l).top.add((*ccl).stacksize as usize);
        (*ci).savedpc = std::ptr::null();
        (*ci).flags = 0;
        (*ci).nresults = nresults;
        (*ci).errfunc = 0;
        (*l).base = (*ci).base;
        checkstack_for_new_ci(l, (*ccl).stacksize as i32)?;
        let ci = (*l).ci;
        if (*ccl).is_c == 0 {
            let p = (*ccl).p;
            (*p).execcount = (*p).execcount.wrapping_add(1);
            let mut argi = (*l).top;
            let argend = (*l).base.add((*p).numparams as usize);
            while argi < argend {
                *argi = Value::NIL;
                argi = argi.add(1);
            }
            (*l).top = if (*p).is_vararg != 0 { argi } else { (*ci).top };
            (*ci).savedpc = (*p).code.as_mut_ptr();
            Ok(PCRLUA)
        } else {
            let f = (*(*ccl).native()).f.unwrap_unchecked();
            let n = f(l)?;
            if n < 0 {
                return Ok(PCRYIELD);
            }
            let ci = (*l).ci;
            let cip = ci.sub(1);
            let mut res = (*ci).func;
            let mut vali = (*l).top.sub(n as usize);
            let valend = (*l).top;
            let mut i = nresults;
            while i != 0 && vali < valend {
                copy_value(res, vali);
                res = res.add(1);
                vali = vali.add(1);
                i -= 1;
            }
            while i > 0 {
                *res = Value::NIL;
                res = res.add(1);
                i -= 1;
            }
            (*l).ci = cip;
            (*l).base = (*cip).base;
            (*l).top = res;
            Ok(PCRC)
        }
    }
}

pub unsafe fn poscall(l: *mut State, first: *mut Value) {
    unsafe {
        let ci = (*l).ci;
        let cip = ci.sub(1);
        let mut res = (*ci).func;
        let mut vali = first;
        let valend = (*l).top;
        let mut i = (*ci).nresults;
        while i != 0 && vali < valend {
            copy_value(res, vali);
            res = res.add(1);
            vali = vali.add(1);
            i -= 1;
        }
        while i > 0 {
            *res = Value::NIL;
            res = res.add(1);
            i -= 1;
        }
        (*l).ci = cip;
        (*l).base = (*cip).base;
        (*l).top = if (*ci).nresults == LUA_MULTRET {
            res
        } else {
            (*cip).top
        };
    }
}

#[inline(always)]
unsafe fn performcall(
    l: *mut State,
    func: *mut Value,
    nresults: i32,
    preparereentry: bool,
) -> VResult<()> {
    unsafe {
        if precall(l, func, nresults)? == PCRLUA {
            (*(*l).ci).flags |= CALLINFO_RETURN;
            let oldactive = (*l).isactive;
            (*l).isactive = true;
            gc::thread_barrier(l);
            if preparereentry {
                (*l).status = SCHEDULED_REENTRY;
            } else {
                vm::execute(l)?;
            }
            if !oldactive {
                (*l).isactive = false;
            }
        }
        Ok(())
    }
}

pub unsafe fn performcally(l: *mut State, func: *mut Value, nresults: i32) -> VResult<bool> {
    unsafe {
        (*l).n_ccalls += 1;
        if (*l).n_ccalls >= LUAI_MAXCCALLS {
            check_cstack(l)?;
        }
        (*l).base_ccalls += 1;
        let cioffset = saveci(l, (*l).ci);
        performcall(l, func, nresults, false)?;
        if (*l).status != LUA_OK {
            let caller = restoreci(l, cioffset);
            (*caller).flags |= CALLINFO_OPYIELD;
            return Ok(true);
        }
        (*l).base_ccalls -= 1;
        (*l).n_ccalls -= 1;
        gc::check_gc(l);
        Ok(false)
    }
}

#[inline(always)]
pub unsafe fn callint(
    l: *mut State,
    func: *mut Value,
    nresults: i32,
    preparereentry: bool,
) -> VResult<()> {
    unsafe {
        (*l).n_ccalls += 1;
        if (*l).n_ccalls >= LUAI_MAXCCALLS {
            check_cstack(l)?;
        }
        let mut fromyieldableccall = false;
        if (*l).ci != (*l).base_ci {
            let ccl = (*(*(*l).ci).func).cl();
            if (*ccl).is_c != 0 && (*(*ccl).native()).cont.is_some() {
                fromyieldableccall = true;
                (*l).base_ccalls += 1;
            }
        }
        let funcoffset = savestack(l, func);
        let cioffset = saveci(l, (*l).ci);
        performcall(l, func, nresults, preparereentry)?;
        let yielded = isyielded(l);
        if fromyieldableccall {
            (*l).base_ccalls -= 1;
            if yielded {
                let callerci = restoreci(l, cioffset);
                (*callerci).top = restorestack(l, funcoffset).add(if nresults != LUA_MULTRET {
                    nresults as usize
                } else {
                    0
                });
            }
        }
        if nresults != LUA_MULTRET && !yielded {
            (*l).top = restorestack(l, funcoffset).add(nresults as usize);
        }
        (*l).n_ccalls -= 1;
        gc::check_gc(l);
        Ok(())
    }
}

#[inline]
pub unsafe fn call(l: *mut State, func: *mut Value, nresults: i32) -> VResult<()> {
    unsafe { callint(l, func, nresults, false) }
}

pub unsafe fn callny(l: *mut State, func: *mut Value, nresults: i32) -> VResult<()> {
    unsafe {
        (*l).n_ccalls += 1;
        if (*l).n_ccalls >= LUAI_MAXCCALLS {
            check_cstack(l)?;
        }
        let funcoffset = savestack(l, func);
        performcall(l, func, nresults, false)?;
        if nresults != LUA_MULTRET {
            (*l).top = restorestack(l, funcoffset).add(nresults as usize);
        }
        (*l).n_ccalls -= 1;
        gc::check_gc(l);
        Ok(())
    }
}

pub unsafe fn seterrorobj(l: *mut State, errcode: u8, oldtop: *mut Value) {
    unsafe {
        let g = (*l).global;
        match errcode {
            LUA_ERRMEM => *oldtop = Value::string((*g).memerrmsg),
            LUA_ERRERR => *oldtop = Value::string((*g).errerrmsg),
            _ => *oldtop = *(*l).top.sub(1),
        }
        (*l).top = oldtop.add(1);
    }
}

#[inline]
pub fn status_code(r: VResult<()>) -> u8 {
    match r {
        Ok(()) => LUA_OK,
        Err(s) => s as u8,
    }
}

unsafe fn callerrfunc(l: *mut State, errfunc: *mut Value) -> VResult<()> {
    unsafe {
        *(*l).top = *(*l).top.sub(1);
        *(*l).top.sub(1) = *errfunc;
        (*l).top = (*l).top.add(1);
        callny(l, (*l).top.sub(2), 1)
    }
}

#[inline(always)]
pub unsafe fn pcall(
    l: *mut State,
    f: impl FnOnce(*mut State) -> VResult<()>,
    old_top: isize,
    ef: isize,
) -> u8 {
    unsafe {
        let old_n_ccalls = (*l).n_ccalls;
        let old_base_ccalls = (*l).base_ccalls;
        let old_ci = saveci(l, (*l).ci);
        let oldactive = (*l).isactive;
        let mut status = status_code(f(l));
        if status != LUA_OK {
            let mut errstatus = status;
            if ef != 0 {
                if status != LUA_ERRRUN {
                    seterrorobj(l, status, (*l).top);
                }
                let err = status_code(callerrfunc(l, restorestack(l, ef)));
                if err == LUA_OK {
                    errstatus = LUA_ERRRUN;
                } else if status == LUA_ERRMEM && err == LUA_ERRMEM {
                    errstatus = LUA_ERRMEM;
                } else {
                    errstatus = LUA_ERRERR;
                    status = LUA_ERRERR;
                }
            }
            if !oldactive {
                (*l).isactive = false;
            }
            let yieldable = isyieldable(l);
            (*l).n_ccalls = old_n_ccalls;
            (*l).base_ccalls = old_base_ccalls;
            if yieldable && let Some(cb) = (*(*l).global).cb.debugprotectederror {
                cb(l);
                if (*l).status == LUA_BREAK {
                    return LUA_OK;
                }
            }
            let oldtop = restorestack(l, old_top);
            func::close_upvals(l, oldtop);
            seterrorobj(l, errstatus, oldtop);
            (*l).ci = restoreci(l, old_ci);
            (*l).base = (*(*l).ci).base;
            restore_stack_limit(l);
        }
        status
    }
}

pub unsafe fn pcallyieldable(
    l: *mut State,
    nargs: i32,
    nresults: i32,
    errfunc: i32,
) -> VResult<i32> {
    unsafe {
        let cl = (*(*(*l).ci).func).cl();
        (*(*l).ci).errfunc = errfunc;
        (*(*l).ci).flags |= CALLINFO_HANDLE;
        let func = (*l).top.sub(nargs as usize + 1);
        let savedfunc = savestack(l, func);
        let savederrfunc = if errfunc != 0 {
            savestack(l, (*l).base.add(errfunc as usize - 1))
        } else {
            0
        };
        let status = pcall(
            l,
            |l| {
                let yieldable = isyieldable(l);
                callint(l, restorestack(l, savedfunc), nresults, yieldable)
            },
            savedfunc,
            savederrfunc,
        );
        expandstacklimit(l, (*l).top);
        if status == LUA_OK && isyielded(l) {
            return Ok(C_CALL_YIELD);
        }
        (*(*l).ci).flags &= !CALLINFO_HANDLE;
        ((*(*cl).native()).cont.unwrap_unchecked())(l, status as i32)
    }
}

#[inline(always)]
unsafe fn resume_continue(l: *mut State) -> VResult<()> {
    unsafe {
        while ((*l).status == LUA_OK || (*l).status == SCHEDULED_REENTRY) && (*l).ci > (*l).base_ci
        {
            (*l).status = LUA_OK;
            let cl = curr_func(l);
            if (*cl).is_c != 0 {
                (*(*l).ci).flags &= !CALLINFO_HANDLE;
                let n = ((*(*cl).native()).cont.unwrap_unchecked())(l, 0)?;
                if (*l).status == LUA_BREAK || (*l).status == LUA_YIELD {
                    break;
                }
                if (*l).status == SCHEDULED_REENTRY {
                    continue;
                }
                poscall(l, (*l).top.sub(n as usize));
            } else {
                if (*(*l).ci).flags & CALLINFO_OPYIELD != 0 {
                    vm::finishop(l);
                }
                vm::execute(l)?;
            }
        }
        Ok(())
    }
}

#[inline(always)]
unsafe fn resume_body(l: *mut State, first_arg: *mut Value) -> VResult<()> {
    unsafe {
        let mut first_arg = first_arg;
        if (*l).status == LUA_OK {
            if first_arg == (*l).base {
                return Err(debug::runerror(l, "cannot resume dead coroutine"));
            }
            let r = precall(l, first_arg.sub(1), LUA_MULTRET)?;
            if (*l).status == SCHEDULED_REENTRY {
                first_arg = (*l).base;
            } else {
                if r != PCRLUA {
                    return Ok(());
                }
                (*(*l).ci).flags |= CALLINFO_RETURN;
            }
        }
        if (*l).status != LUA_OK {
            (*l).status = LUA_OK;
            let cl = curr_func(l);
            if (*cl).is_c != 0 {
                if (*(*cl).native()).cont.is_none() {
                    poscall(l, first_arg);
                } else {
                    (*l).base = (*(*l).ci).base;
                }
            } else {
                (*l).base = (*(*l).ci).base;
            }
        }
        resume_continue(l)
    }
}

unsafe fn resume_findhandler(l: *mut State) -> *mut CallInfo {
    unsafe {
        let mut ci = (*l).ci;
        while ci > (*l).base_ci {
            if (*ci).flags & CALLINFO_HANDLE != 0 {
                return ci;
            }
            ci = ci.sub(1);
        }
        std::ptr::null_mut()
    }
}

unsafe fn resume_handle(l: *mut State, ci: *mut CallInfo) -> VResult<()> {
    unsafe {
        let cl = (*(*ci).func).cl();
        (*ci).flags &= !CALLINFO_HANDLE;
        let mut status = (*l).status;
        (*l).status = LUA_OK;
        if status != LUA_ERRRUN {
            seterrorobj(l, status, (*l).top);
        }
        let mut ci = ci;
        if (*ci).errfunc != 0 {
            let old_ci = saveci(l, ci);
            let errfunc = (*ci).base.add((*ci).errfunc as usize - 1);
            let err = status_code(callerrfunc(l, errfunc));
            status = if err == LUA_OK {
                LUA_ERRRUN
            } else if status == LUA_ERRMEM && err == LUA_ERRMEM {
                LUA_ERRMEM
            } else {
                LUA_ERRERR
            };
            seterrorobj(l, status, (*l).top.sub(1));
            ci = restoreci(l, old_ci);
            (*ci).errfunc = 0;
        }
        (*l).n_ccalls = (*l).base_ccalls;
        (*l).ci = ci;
        func::close_upvals(l, (*ci).base);
        (*l).base = (*ci).base;
        (*ci).top = (*l).top;
        restore_stack_limit(l);
        let n = ((*(*cl).native()).cont.unwrap_unchecked())(l, status as i32)?;
        if (*l).status == SCHEDULED_REENTRY {
            return resume_continue(l);
        }
        if (*l).status != LUA_OK {
            return Ok(());
        }
        poscall(l, (*l).top.sub(n as usize));
        resume_continue(l)
    }
}

unsafe fn resume_error(l: *mut State, msg: &str, narg: i32) -> u8 {
    unsafe {
        (*l).top = (*l).top.sub(narg as usize);
        match crate::string::new_str(l, msg) {
            Ok(s) => {
                *(*l).top = Value::string(s);
                (*l).top = (*l).top.add(1);
                LUA_ERRRUN
            }
            Err(_) => LUA_ERRMEM,
        }
    }
}

#[inline(always)]
unsafe fn resume_start(l: *mut State, from: *mut State, nargs: i32) -> u8 {
    unsafe {
        if (*l).status != LUA_YIELD
            && (*l).status != LUA_BREAK
            && ((*l).status != 0 || (*l).ci != (*l).base_ci)
        {
            return resume_error(l, "cannot resume non-suspended coroutine", nargs);
        }
        (*l).n_ccalls = if from.is_null() { 0 } else { (*from).n_ccalls };
        if (*l).n_ccalls >= LUAI_MAXCCALLS {
            return resume_error(l, "C stack overflow", nargs);
        }
        (*l).n_ccalls += 1;
        (*l).base_ccalls = (*l).n_ccalls;
        (*l).isactive = true;
        gc::thread_barrier(l);
        LUA_OK
    }
}

#[inline(always)]
unsafe fn resume_finish(l: *mut State, status: u8, old_n_ccalls: u16) -> u8 {
    unsafe {
        let mut status = status;
        while status != LUA_OK {
            let ch = resume_findhandler(l);
            if ch.is_null() {
                break;
            }
            if isyieldable(l)
                && let Some(cb) = (*(*l).global).cb.debugprotectederror
            {
                cb(l);
                if (*l).status == LUA_BREAK {
                    status = LUA_OK;
                    break;
                }
            }
            (*l).base_ccalls = old_n_ccalls;
            (*l).status = status;
            status = status_code(resume_handle(l, ch));
        }
        (*l).n_ccalls = old_n_ccalls - 1;
        (*l).base_ccalls = (*l).n_ccalls;
        (*l).isactive = false;
        if status != LUA_OK {
            (*l).status = status;
            seterrorobj(l, status, (*l).top);
            (*(*l).ci).top = (*l).top;
        } else if (*l).status == LUA_OK {
            expandstacklimit(l, (*l).top);
        }
        (*l).status
    }
}

#[inline(always)]
pub unsafe fn resume(l: *mut State, from: *mut State, nargs: i32) -> u8 {
    unsafe {
        let starterror = resume_start(l, from, nargs);
        if starterror != LUA_OK {
            return starterror;
        }
        let old_n_ccalls = (*l).n_ccalls;
        let first = (*l).top.sub(nargs as usize);
        let status = status_code(resume_body(l, first));
        resume_finish(l, status, old_n_ccalls)
    }
}

pub unsafe fn resumeerror(l: *mut State, from: *mut State) -> u8 {
    unsafe {
        let starterror = resume_start(l, from, 1);
        if starterror != LUA_OK {
            return starterror;
        }
        let old_n_ccalls = (*l).n_ccalls;
        let mut status = LUA_ERRRUN;
        let ci = resume_findhandler(l);
        if !ci.is_null() {
            (*l).status = status;
            status = status_code(resume_handle(l, ci));
        }
        resume_finish(l, status, old_n_ccalls)
    }
}

pub unsafe fn yield_(l: *mut State, nresults: i32) -> VResult<i32> {
    unsafe {
        if (*l).n_ccalls > (*l).base_ccalls {
            return Err(debug::runerror(
                l,
                "attempt to yield across metamethod/C-call boundary",
            ));
        }
        (*l).base = (*l).top.sub(nresults as usize);
        (*l).status = LUA_YIELD;
        Ok(-1)
    }
}

pub unsafe fn break_(l: *mut State) -> VResult<i32> {
    unsafe {
        if (*l).n_ccalls > (*l).base_ccalls {
            return Err(debug::runerror(
                l,
                "attempt to break across metamethod/C-call boundary",
            ));
        }
        (*l).status = LUA_BREAK;
        Ok(-1)
    }
}

pub unsafe fn pcall_api(l: *mut State, nargs: i32, nresults: i32, errfunc: i32) -> u8 {
    unsafe {
        let func = (*l).top.sub(nargs as usize + 1);
        let funcoff = savestack(l, func);
        let ef = if errfunc == 0 {
            0
        } else {
            let idx = if errfunc > 0 {
                (*l).base.add(errfunc as usize - 1)
            } else {
                (*l).top.offset(errfunc as isize)
            };
            savestack(l, idx)
        };
        let status = pcall(
            l,
            |l| call(l, restorestack(l, funcoff), nresults),
            funcoff,
            ef,
        );
        expandstacklimit(l, (*l).top);
        status
    }
}

pub struct LuaThrow(pub Status);

pub fn throw(status: Status) -> ! {
    std::panic::resume_unwind(Box::new(LuaThrow(status)))
}

#[inline]
pub fn catch<R>(f: impl FnOnce() -> R) -> VResult<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => Ok(r),
        Err(payload) => match payload.downcast::<LuaThrow>() {
            Ok(t) => Err(t.0),
            Err(payload) => std::panic::resume_unwind(payload),
        },
    }
}
