use crate::api::*;
use crate::ldo;
use crate::state::{
    LUA_BREAK, LUA_ERRERR, LUA_ERRERRMSG, LUA_ERRMEM, LUA_MEMERRMSG, LUA_MINSTACK, LUA_OK,
    LUA_YIELD, LUAI_MAXCSTACK, State, resetthread,
};
use crate::value::*;
use crate::{Status, VResult};

const STATNAMES: [&str; 5] = ["running", "suspended", "normal", "dead", "dead"];
const CO_STATUS_ERROR: i32 = -1;
const CO_STATUS_BREAK: i32 = -2;
const CO_STATUS_FINALIZE: i32 = -3;

const FINISHED: i32 = 0;
const ERROR: i32 = 1;
const CANCELLED: i32 = 2;

unsafe fn prepare_finalize_state(l: *mut State, co: *mut State, result: i32) -> VResult<()> {
    unsafe {
        rawcheckstack(l, 3)?;
        push(l, Value::table((*co).finalizers));
        pushinteger(l, crate::table::getn((*co).finalizers));
        pushinteger(l, result);
        (*co).finalizers = std::ptr::null_mut();
        Ok(())
    }
}

unsafe fn prepare_finalize(l: *mut State, co: *mut State, result: i32) -> VResult<()> {
    unsafe {
        let nres = if result == FINISHED {
            (*co).top.offset_from((*co).base) as i32
        } else {
            1
        };
        if !checkstack(l, nres + 3) {
            return Err(crate::debug::runerror(
                l,
                "too many results to invoke finalizer",
            ));
        }
        prepare_finalize_state(l, co, result)?;
        xmove(co, l, nres);
        Ok(())
    }
}

unsafe fn run_finalizers(l: *mut State, returnstatus: bool) -> VResult<i32> {
    unsafe {
        let results = gettop(l) - 4;
        let position = tointegerx(l, 3).unwrap_or(0);
        let status = tointegerx(l, 4).unwrap_or(0);
        if position != 0 {
            if !checkstack(l, results + 2) {
                return Err(error_msg(l, "too many results to invoke finalizer"));
            }
            pushinteger(l, position - 1);
            replace(l, 3);
            rawgeti(l, 2, position);
            pushstring(
                l,
                match status {
                    CANCELLED => "cancelled",
                    FINISHED => "finished",
                    _ => "error",
                },
            )?;
            for i in 0..results {
                pushvalue(l, 5 + i);
            }
            return ldo::pcallyieldable(l, results + 1, 0, 0);
        }
        if returnstatus {
            *(*l).base.add(3) = Value::boolean(status != ERROR);
            return Ok(results + 1);
        }
        if status == ERROR {
            return Err(Status::Run);
        }
        Ok(results)
    }
}

pub unsafe fn add_finalizer(l: *mut State, co: *mut State, idx: i32) -> VResult<()> {
    unsafe {
        if co == mainthread(l) {
            return Err(crate::debug::runerror(
                l,
                "cannot register a finalizer on the main thread",
            ));
        }
        let st = costatus(l, co);
        if st == LUA_COFIN || st == LUA_COERR {
            return Err(crate::debug::runerror(
                l,
                "cannot register a finalizer on dead coroutine",
            ));
        }
        let cb = *index2addr(l, idx);
        if (*co).finalizers.is_null() {
            (*co).finalizers = crate::table::new(l, 1, 0)?;
        }
        let list = (*co).finalizers;
        let slot = crate::table::setnum(l, list, crate::table::getn(list) + 1)?;
        *slot = cb;
        crate::gc::barrier_t(l, list, &cb);
        Ok(())
    }
}

unsafe fn run_finalizer_function(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = tothread(l, upvalueindex(1));
        let result = tointegerx(l, upvalueindex(2)).unwrap_or(0);
        if co.is_null() {
            return Err(crate::debug::runerror(
                l,
                "finalizer function has already been called",
            ));
        }
        if co == l {
            return Err(crate::debug::runerror(l, "cannot finalize running thread"));
        }
        if (*co).finalizers.is_null() {
            return Err(crate::debug::runerror(
                l,
                "coroutine has no pending finalizers",
            ));
        }
        settop(l, 0);
        pushvalue(l, upvalueindex(1));
        *index2addr(l, upvalueindex(1)) = Value::NIL;
        if result == CANCELLED {
            prepare_finalize_state(l, co, result)?;
            resetthread(co);
        } else {
            prepare_finalize(l, co, result)?;
        }
        run_finalizers(l, false)
    }
}

unsafe fn run_finalizer_cont(l: *mut State, status: i32) -> VResult<i32> {
    unsafe {
        if status != 0 {
            return Err(match status {
                4 => Status::Mem,
                5 => Status::ErrErr,
                _ => Status::Run,
            });
        }
        run_finalizers(l, false)
    }
}

pub unsafe fn push_finalizer_function(l: *mut State, co: *mut State, toclose: bool) -> VResult<()> {
    unsafe {
        rawcheckstack(l, 2)?;
        push(l, Value::thread(co));
        pushinteger(
            l,
            if toclose {
                CANCELLED
            } else if (*co).status == LUA_OK {
                FINISHED
            } else {
                ERROR
            },
        );
        pushcclosurek(
            l,
            run_finalizer_function,
            "finalize",
            2,
            Some(run_finalizer_cont),
        )
    }
}

unsafe fn finally(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = checkthread(l, 1)?;
        if type_(l, 2) <= T_NIL as i32 {
            return Err(error_msg(l, "missing argument #2"));
        }
        add_finalizer(l, co, 2)?;
        Ok(0)
    }
}

unsafe fn checkthread(l: *mut State, narg: i32) -> VResult<*mut State> {
    unsafe {
        let co = tothread(l, narg);
        if co.is_null() {
            return Err(typeerror(l, narg, "thread"));
        }
        Ok(co)
    }
}

unsafe fn status(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = checkthread(l, 1)?;
        pushstring(l, STATNAMES[costatus(l, co) as usize])?;
        Ok(1)
    }
}

unsafe fn interrupt_thread(l: *mut State, co: *mut State) -> VResult<i32> {
    unsafe {
        if let Some(cb) = (*(*l).global).cb.debuginterrupt {
            crate::debug::call_hook(l, cb, co as *mut std::ffi::c_void);
        }
        ldo::break_(l)
    }
}

#[inline(always)]
unsafe fn auxresume(l: *mut State, co: *mut State, narg: i32) -> VResult<i32> {
    unsafe {
        if (*co).status != LUA_YIELD {
            let st = costatus(l, co);
            if st != LUA_COSUS {
                pushstring(
                    l,
                    &format!("cannot resume {} coroutine", STATNAMES[st as usize]),
                )?;
                return Ok(CO_STATUS_ERROR);
            }
        }
        if narg != 0 {
            if !checkstack(co, narg) {
                return Err(error_msg(l, "too many arguments to resume"));
            }
            xmove(l, co, narg);
        } else if (*co).top.offset_from((*co).base) as i32 > LUAI_MAXCSTACK {
            return Err(error_msg(l, "too many arguments to resume"));
        }
        (*co).singlestep = (*l).singlestep;
        let status = ldo::resume(co, l, narg);
        if status != LUA_YIELD
            && status != LUA_BREAK
            && status == (*co).status
            && !(*co).finalizers.is_null()
        {
            return Ok(CO_STATUS_FINALIZE);
        }
        if status == LUA_OK || status == LUA_YIELD {
            let nres = (*co).top.offset_from((*co).base) as i32;
            if nres != 0 {
                if nres + 1 > LUA_MINSTACK && !checkstack(l, nres + 1) {
                    return Err(error_msg(l, "too many results to resume"));
                }
                xmove(co, l, nres);
            }
            Ok(nres)
        } else if status == LUA_BREAK {
            Ok(CO_STATUS_BREAK)
        } else {
            xmove(co, l, 1);
            Ok(CO_STATUS_ERROR)
        }
    }
}

unsafe fn auxresumecont(l: *mut State, co: *mut State) -> VResult<i32> {
    unsafe {
        if (*co).status == 0 || (*co).status == LUA_YIELD {
            let nres = (*co).top.offset_from((*co).base) as i32;
            if !checkstack(l, nres + 1) {
                return Err(error_msg(l, "too many results to resume"));
            }
            xmove(co, l, nres);
            Ok(nres)
        } else {
            rawcheckstack(l, 2)?;
            xmove(co, l, 1);
            Ok(CO_STATUS_ERROR)
        }
    }
}

unsafe fn resumefinish(l: *mut State, r: i32) -> VResult<i32> {
    unsafe {
        if r < 0 {
            pushboolean(l, false);
            insert(l, -2);
            Ok(2)
        } else {
            pushboolean(l, true);
            insert(l, -(r + 1));
            Ok(r + 1)
        }
    }
}

unsafe fn resumey(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = checkthread(l, 1)?;
        let narg = (*l).top.offset_from((*l).base) as i32 - 1;
        let r = auxresume(l, co, narg)?;
        if r == CO_STATUS_BREAK {
            return interrupt_thread(l, co);
        }
        if r == CO_STATUS_FINALIZE {
            return begin_finalizers(l, co);
        }
        resumefinish(l, r)
    }
}

unsafe fn begin_finalizers(l: *mut State, co: *mut State) -> VResult<i32> {
    unsafe {
        prepare_finalize(
            l,
            co,
            if (*co).status == LUA_OK {
                FINISHED
            } else {
                ERROR
            },
        )?;
        run_finalizers(l, true)
    }
}

unsafe fn resumecont(l: *mut State, status: i32) -> VResult<i32> {
    unsafe {
        if status != 0 {
            pushboolean(l, false);
            insert(l, -2);
            return Ok(2);
        }
        let co = checkthread(l, 1)?;
        if gettop(l) == 1 {
            if (*co).status == LUA_BREAK {
                return interrupt_thread(l, co);
            }
            if !(*co).finalizers.is_null() && (*co).status != LUA_YIELD {
                return begin_finalizers(l, co);
            }
            let r = auxresumecont(l, co)?;
            return resumefinish(l, r);
        }
        run_finalizers(l, true)
    }
}

#[inline(always)]
unsafe fn wrapfinish(l: *mut State, r: i32) -> VResult<i32> {
    unsafe {
        if r < 0 {
            if isstring(l, -1) {
                let w = where_(l, 1);
                pushstring(l, &w)?;
                insert(l, -2);
                concat(l, 2)?;
            }
            return Err(Status::Run);
        }
        Ok(r)
    }
}

unsafe fn wrapy(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = tothread(l, upvalueindex(1));
        let narg = (*l).top.offset_from((*l).base) as i32;
        let r = auxresume(l, co, narg)?;
        if r == CO_STATUS_BREAK {
            return interrupt_thread(l, co);
        }
        if r == CO_STATUS_FINALIZE {
            return Err(error_msg(
                l,
                "cannot run finalizers from a wrapped coroutine",
            ));
        }
        wrapfinish(l, r)
    }
}

unsafe fn wrapcont(l: *mut State, _status: i32) -> VResult<i32> {
    unsafe {
        let co = tothread(l, upvalueindex(1));
        if (*co).status == LUA_BREAK {
            return interrupt_thread(l, co);
        }
        let r = auxresumecont(l, co)?;
        wrapfinish(l, r)
    }
}

unsafe fn create(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_FUNCTION)?;
        let nl = newthread(l)?;
        xpush(l, nl, 1);
        Ok(1)
    }
}

unsafe fn wrap(l: *mut State) -> VResult<i32> {
    unsafe {
        create(l)?;
        pushcclosurek(l, wrapy, "", 1, Some(wrapcont))?;
        Ok(1)
    }
}

pub(crate) unsafe fn yield_(l: *mut State) -> VResult<i32> {
    unsafe {
        let nres = (*l).top.offset_from((*l).base) as i32;
        ldo::yield_(l, nres)
    }
}

unsafe fn running(l: *mut State) -> VResult<i32> {
    unsafe {
        if pushthread(l) {
            pushnil(l);
        }
        Ok(1)
    }
}

unsafe fn yieldable(l: *mut State) -> VResult<i32> {
    unsafe {
        pushboolean(l, isyieldable(l));
        Ok(1)
    }
}

unsafe fn closecont(l: *mut State, status: i32) -> VResult<i32> {
    unsafe {
        if status != 0 {
            pushboolean(l, false);
            insert(l, -2);
            return Ok(2);
        }
        run_finalizers(l, true)
    }
}

unsafe fn close(l: *mut State) -> VResult<i32> {
    unsafe {
        let co = checkthread(l, 1)?;
        let st = costatus(l, co);
        if st != LUA_COFIN && st != LUA_COERR && st != LUA_COSUS {
            return Err(error_msg(
                l,
                &format!("cannot close {} coroutine", STATNAMES[st as usize]),
            ));
        }
        if (*co).status == LUA_OK || (*co).status == LUA_YIELD {
            if !(*co).finalizers.is_null() {
                settop(l, 1);
                prepare_finalize_state(l, co, CANCELLED)?;
                resetthread(co);
                return run_finalizers(l, true);
            }
            pushboolean(l, true);
            resetthread(co);
            Ok(1)
        } else {
            pushboolean(l, false);
            if (*co).status == LUA_ERRMEM {
                pushstring(l, LUA_MEMERRMSG)?;
            } else if (*co).status == LUA_ERRERR {
                pushstring(l, LUA_ERRERRMSG)?;
            } else if gettop(co) != 0 {
                xmove(co, l, 1);
            }
            resetthread(co);
            Ok(2)
        }
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "coroutine",
            &[
                ("create", create),
                ("running", running),
                ("status", status),
                ("wrap", wrap),
                ("yield", yield_),
                ("isyieldable", yieldable),
                ("finally", finally),
            ],
        )?;
        pushcclosurek(l, resumey, "resume", 0, Some(resumecont))?;
        setfield(l, -2, "resume")?;
        pushcclosurek(l, close, "close", 0, Some(closecont))?;
        setfield(l, -2, "close")?;
        pop(l, 1);
        Ok(())
    }
}
