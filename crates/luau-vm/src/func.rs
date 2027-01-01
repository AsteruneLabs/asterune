use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::VResult;
use crate::gc;
use crate::object::*;
use crate::state::State;
use crate::value::*;

static NEXT_PROTO_UID: AtomicU64 = AtomicU64::new(1);

pub unsafe fn new_proto(l: *mut State) -> VResult<*mut Proto> {
    unsafe {
        let p: *mut Proto = gc::new_object(l, size_of::<Proto>(), T_PROTO as u8)?;
        let gch = std::ptr::read(&(*p).gch);
        let uid = NEXT_PROTO_UID.fetch_add(1, Ordering::Relaxed);
        std::ptr::write(
            p,
            Proto {
                gch,
                numparams: 0,
                is_vararg: 0,
                maxstacksize: 0,
                flags: 0,
                nups: 0,
                linegaplog2: 0,
                code: Vec::new(),
                debuginsn: Vec::new(),
                k: Vec::new(),
                p: Vec::new(),
                lineinfo: Vec::new(),
                abslineinfo: Vec::new(),
                locvars: Vec::new(),
                upvalues: Vec::new(),
                source: null_mut(),
                debugname: null_mut(),
                typeinfo: Vec::new(),
                linedefined: 0,
                bytecodeid: 0,
                uid,
                execcount: 0,
                native: std::ptr::null_mut(),
                native_failed: false,
                native_sites: Vec::new(),
                native_callees: Vec::new(),
                native_not_held: Vec::new(),
                native_by_ref: Vec::new(),
                native_job: 0,
                native_stale: false,
                native_entry_dirty: false,
                native_compiles: 0,
            },
        );
        (*(*l).global).live_protos.insert(uid, p);
        Ok(p)
    }
}

unsafe fn new_closure(
    l: *mut State,
    nelems: usize,
    native: bool,
    e: *mut Table,
) -> VResult<*mut Closure> {
    unsafe {
        let c: *mut Closure = gc::new_object(l, Closure::size(nelems, native), T_FUNCTION as u8)?;
        (*c).env = e;
        (*c).is_c = native as u8;
        (*c).nupvalues = nelems as u8;
        (*c).stacksize = 0;
        (*c).preload = 0;
        (*c).p = null_mut();
        for i in 0..nelems {
            *(*c).upval(i) = Value::NIL;
        }
        Ok(c)
    }
}

pub unsafe fn new_lclosure(
    l: *mut State,
    nelems: usize,
    e: *mut Table,
    p: *mut Proto,
) -> VResult<*mut Closure> {
    unsafe {
        let c = new_closure(l, nelems, false, e)?;
        (*c).p = p;
        (*c).stacksize = (*p).maxstacksize;
        Ok(c)
    }
}

pub unsafe fn new_cclosure(
    l: *mut State,
    nelems: usize,
    e: *mut Table,
    f: CFunction,
    cont: Option<Continuation>,
    debugname: &'static str,
) -> VResult<*mut Closure> {
    unsafe {
        let c = new_closure(l, nelems, true, e)?;
        (*c).native().write(NativeClosure {
            f: Some(f),
            cont,
            debugname,
            host: std::ptr::null(),
            host_cont: std::ptr::null(),
        });
        Ok(c)
    }
}

pub unsafe fn find_upval(l: *mut State, level: *mut Value) -> VResult<*mut UpVal> {
    unsafe {
        let mut pp: *mut *mut UpVal = &mut (*l).openupval;
        while !(*pp).is_null() && (**pp).v >= level {
            let p = *pp;
            if (*p).v == level {
                return Ok(p);
            }
            pp = &mut (*p).threadnext;
        }
        let uv: *mut UpVal = gc::new_object(l, size_of::<UpVal>(), T_UPVAL as u8)?;
        (*uv).v = level;
        (*uv).value = Value::NIL;
        (*uv).open = true;
        (*uv).threadnext = *pp;
        *pp = uv;
        Ok(uv)
    }
}

pub unsafe fn close_upvals(l: *mut State, level: *mut Value) {
    unsafe {
        while !(*l).openupval.is_null() && (*(*l).openupval).v >= level {
            let uv = (*l).openupval;
            (*l).openupval = (*uv).threadnext;
            (*uv).value = *(*uv).v;
            (*uv).v = &mut (*uv).value;
            (*uv).open = false;
            (*uv).threadnext = null_mut();
            gc::barrier(l, uv, &(*uv).value);
        }
    }
}

pub unsafe fn getlocal(p: *const Proto, local_number: i32, pc: i32) -> Option<&'static LocVar> {
    unsafe {
        let mut n = local_number;
        for lv in &(*p).locvars {
            if lv.startpc <= pc && pc < lv.endpc {
                n -= 1;
                if n == 0 {
                    return Some(&*(lv as *const LocVar));
                }
            }
        }
        None
    }
}
