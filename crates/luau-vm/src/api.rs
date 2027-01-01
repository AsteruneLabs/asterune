use std::ffi::c_void;

use crate::debug;
use crate::func;
use crate::gc;
use crate::ldo;
use crate::num;
use crate::object::*;
use crate::state::*;
use crate::string;
use crate::table;
use crate::tm;
use crate::value::*;
use crate::vm;
use crate::{Status, VResult};

pub const LUA_REGISTRYINDEX: i32 = -LUAI_MAXCSTACK - 2000;
pub const LUA_ENVIRONINDEX: i32 = -LUAI_MAXCSTACK - 2001;
pub const LUA_GLOBALSINDEX: i32 = -LUAI_MAXCSTACK - 2002;

#[inline(always)]
pub const fn upvalueindex(i: i32) -> i32 {
    LUA_GLOBALSINDEX - i
}

#[inline(always)]
pub fn ispseudo(i: i32) -> bool {
    i <= LUA_REGISTRYINDEX
}

static NONE: Value = Value::NIL;

/// The slot for `idx` (a pointer to a shared nil for absent stack slots).
pub unsafe fn index2addr(l: *mut State, idx: i32) -> *mut Value {
    unsafe {
        if idx > 0 {
            let o = (*l).base.add(idx as usize - 1);
            if o >= (*l).top {
                &NONE as *const Value as *mut Value
            } else {
                o
            }
        } else if idx > LUA_REGISTRYINDEX {
            (*l).top.offset(idx as isize)
        } else {
            let g = (*l).global;
            match idx {
                LUA_REGISTRYINDEX => &mut (*g).registry,
                LUA_ENVIRONINDEX => {
                    (*g).pseudotemp = Value::table((*curr_func(l)).env);
                    &mut (*g).pseudotemp
                }
                LUA_GLOBALSINDEX => {
                    (*g).pseudotemp = Value::table((*l).gt);
                    &mut (*g).pseudotemp
                }
                _ => {
                    let func = curr_func(l);
                    let i = LUA_GLOBALSINDEX - idx;
                    if i <= (*func).nupvalues as i32 {
                        (*func).upval(i as usize - 1)
                    } else {
                        &NONE as *const Value as *mut Value
                    }
                }
            }
        }
    }
}

#[inline]
pub unsafe fn toobject(l: *mut State, idx: i32) -> Option<*mut Value> {
    unsafe {
        let p = index2addr(l, idx);
        if std::ptr::eq(p, &NONE) {
            None
        } else {
            Some(p)
        }
    }
}

#[inline(always)]
pub unsafe fn push(l: *mut State, v: Value) {
    unsafe {
        *(*l).top = v;
        (*l).top = (*l).top.add(1);
    }
}

pub unsafe fn checkstack(l: *mut State, size: i32) -> bool {
    unsafe {
        if size > LUAI_MAXCSTACK || ((*l).top.offset_from((*l).base) as i32 + size) > LUAI_MAXCSTACK
        {
            return false;
        }
        if size > 0 {
            if crate::state::checkstack(l, size).is_err() {
                return false;
            }
            expandstacklimit(l, (*l).top.add(size as usize));
        }
        true
    }
}

#[inline]
pub unsafe fn rawcheckstack(l: *mut State, size: i32) -> VResult<()> {
    unsafe {
        crate::state::checkstack(l, size)?;
        expandstacklimit(l, (*l).top.add(size as usize));
        Ok(())
    }
}

#[inline]
pub unsafe fn gettop(l: *mut State) -> i32 {
    unsafe { (*l).top.offset_from((*l).base) as i32 }
}

#[inline]
pub unsafe fn settop(l: *mut State, idx: i32) {
    unsafe {
        if idx >= 0 {
            while (*l).top < (*l).base.add(idx as usize) {
                *(*l).top = Value::NIL;
                (*l).top = (*l).top.add(1);
            }
            (*l).top = (*l).base.add(idx as usize);
        } else {
            (*l).top = (*l).top.offset(idx as isize + 1);
        }
    }
}

#[inline]
pub unsafe fn pop(l: *mut State, n: i32) {
    unsafe { settop(l, -n - 1) }
}

#[inline]
pub unsafe fn absindex(l: *mut State, idx: i32) -> i32 {
    unsafe {
        if idx > 0 || ispseudo(idx) {
            idx
        } else {
            gettop(l) + idx + 1
        }
    }
}

#[inline]
pub unsafe fn remove(l: *mut State, idx: i32) {
    unsafe {
        let mut p = index2addr(l, idx);
        while p.add(1) < (*l).top {
            copy_value(p, p.add(1));
            p = p.add(1);
        }
        (*l).top = (*l).top.sub(1);
    }
}

#[inline]
pub unsafe fn insert(l: *mut State, idx: i32) {
    unsafe {
        let p = index2addr(l, idx);
        let mut q = (*l).top;
        while q > p {
            copy_value(q, q.sub(1));
            q = q.sub(1);
        }
        copy_value(p, (*l).top);
    }
}

pub unsafe fn replace(l: *mut State, idx: i32) {
    unsafe {
        let o = index2addr(l, idx);
        if idx == LUA_ENVIRONINDEX {
            let func = curr_func(l);
            (*func).env = (*(*l).top.sub(1)).h();
            gc::barrier_ref(l, func, (*func).env);
        } else if idx == LUA_GLOBALSINDEX {
            (*l).gt = (*(*l).top.sub(1)).h();
        } else {
            copy_value(o, (*l).top.sub(1));
            if idx < LUA_GLOBALSINDEX {
                gc::barrier(l, curr_func(l), (*l).top.sub(1));
            }
        }
        (*l).top = (*l).top.sub(1);
    }
}

#[inline]
pub unsafe fn pushvalue(l: *mut State, idx: i32) {
    unsafe {
        copy_value((*l).top, index2addr(l, idx));
        (*l).top = (*l).top.add(1);
    }
}

pub unsafe fn xmove(from: *mut State, to: *mut State, n: i32) {
    unsafe {
        if from == to {
            return;
        }
        let ttop = (*to).top;
        let ftop = (*from).top.sub(n as usize);
        for i in 0..n as usize {
            copy_value(ttop.add(i), ftop.add(i));
        }
        (*from).top = ftop;
        (*to).top = ttop.add(n as usize);
    }
}

#[inline]
pub unsafe fn xpush(from: *mut State, to: *mut State, idx: i32) {
    unsafe { push(to, *index2addr(from, idx)) }
}

#[inline]
pub unsafe fn type_(l: *mut State, idx: i32) -> i32 {
    unsafe {
        match toobject(l, idx) {
            Some(o) => (*o).tt as i32,
            None => T_NONE,
        }
    }
}

#[inline]
pub unsafe fn isnumber(l: *mut State, idx: i32) -> bool {
    unsafe { toobject(l, idx).and_then(|o| vm::tonumber(o)).is_some() }
}

#[inline]
pub unsafe fn isstring(l: *mut State, idx: i32) -> bool {
    unsafe { matches!(type_(l, idx) as u32, T_STRING | T_NUMBER) && type_(l, idx) >= 0 }
}

#[inline]
pub unsafe fn iscfunction(l: *mut State, idx: i32) -> bool {
    unsafe {
        let o = index2addr(l, idx);
        (*o).is_function() && (*(*o).cl()).is_c != 0
    }
}

#[inline]
pub unsafe fn rawequal(l: *mut State, i1: i32, i2: i32) -> bool {
    unsafe {
        match (toobject(l, i1), toobject(l, i2)) {
            (Some(a), Some(b)) => (*a).raw_equal(&*b),
            _ => false,
        }
    }
}

#[inline]
pub unsafe fn equal(l: *mut State, i1: i32, i2: i32) -> VResult<bool> {
    unsafe {
        match (toobject(l, i1), toobject(l, i2)) {
            (Some(a), Some(b)) => vm::equalobj(l, a, b),
            _ => Ok(false),
        }
    }
}

#[inline]
pub unsafe fn lessthan(l: *mut State, i1: i32, i2: i32) -> VResult<bool> {
    unsafe {
        match (toobject(l, i1), toobject(l, i2)) {
            (Some(a), Some(b)) => vm::lessthan(l, a, b),
            _ => Ok(false),
        }
    }
}

#[inline]
pub unsafe fn tonumberx(l: *mut State, idx: i32) -> Option<f64> {
    unsafe { toobject(l, idx).and_then(|o| vm::tonumber(o)) }
}

#[inline]
pub unsafe fn tonumber(l: *mut State, idx: i32) -> f64 {
    unsafe { tonumberx(l, idx).unwrap_or(0.0) }
}

#[inline]
pub unsafe fn tointegerx(l: *mut State, idx: i32) -> Option<i32> {
    unsafe { tonumberx(l, idx).map(|n| n as i32) }
}

#[inline]
pub unsafe fn tounsignedx(l: *mut State, idx: i32) -> Option<u32> {
    unsafe { tonumberx(l, idx).map(|n| (n as i64) as u32) }
}

#[inline]
pub unsafe fn toboolean(l: *mut State, idx: i32) -> bool {
    unsafe { !(*index2addr(l, idx)).is_false() }
}

pub unsafe fn tolstring(l: *mut State, idx: i32) -> VResult<Option<*mut LString>> {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_STRING {
            return Ok(Some((*o).ts()));
        }
        if (*o).tt == T_NUMBER {
            gc::check_gc(l);
            let o = index2addr(l, idx);
            vm::tostring_inplace(l, o)?;
            return Ok(Some((*o).ts()));
        }
        Ok(None)
    }
}

#[inline]
pub unsafe fn tostringatom(l: *mut State, idx: i32) -> Option<(*mut LString, i16)> {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_STRING {
            Some(((*o).ts(), (*(*o).ts()).atom))
        } else {
            None
        }
    }
}

#[inline]
pub unsafe fn namecallatom(l: *mut State) -> Option<(*mut LString, i16)> {
    unsafe {
        let s = (*l).namecall;
        if s.is_null() {
            None
        } else {
            Some((s, (*s).atom))
        }
    }
}

#[inline]
pub unsafe fn tovector(l: *mut State, idx: i32) -> Option<[f32; 3]> {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_VECTOR {
            Some((*o).vec())
        } else {
            None
        }
    }
}

#[inline]
pub unsafe fn objlen(l: *mut State, idx: i32) -> i32 {
    unsafe {
        let o = index2addr(l, idx);
        match (*o).tt {
            T_STRING => (*(*o).ts()).len as i32,
            T_USERDATA => (*(*o).u()).len as i32,
            T_BUFFER => (*(*o).buf()).len as i32,
            T_TABLE => table::getn((*o).h()),
            _ => 0,
        }
    }
}

#[inline]
pub unsafe fn tocfunction(l: *mut State, idx: i32) -> Option<CFunction> {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).is_function() && (*(*o).cl()).is_c != 0 {
            (*(*(*o).cl()).native()).f
        } else {
            None
        }
    }
}

#[inline]
pub unsafe fn tolightuserdata(l: *mut State, idx: i32) -> *mut c_void {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_LIGHTUSERDATA {
            (*o).p()
        } else {
            std::ptr::null_mut()
        }
    }
}

#[inline]
pub unsafe fn touserdata(l: *mut State, idx: i32) -> *mut c_void {
    unsafe {
        let o = index2addr(l, idx);
        match (*o).tt {
            T_USERDATA => (*(*o).u()).data() as *mut c_void,
            T_LIGHTUSERDATA => (*o).p(),
            _ => std::ptr::null_mut(),
        }
    }
}

#[inline]
pub unsafe fn touserdatatagged(l: *mut State, idx: i32, tag: u8) -> *mut c_void {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_USERDATA && (*(*o).u()).tag == tag {
            (*(*o).u()).data() as *mut c_void
        } else {
            std::ptr::null_mut()
        }
    }
}

#[inline]
pub unsafe fn userdatatag(l: *mut State, idx: i32) -> i32 {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_USERDATA {
            (*(*o).u()).tag as i32
        } else {
            -1
        }
    }
}

#[inline]
pub unsafe fn tothread(l: *mut State, idx: i32) -> *mut State {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_THREAD {
            (*o).th()
        } else {
            std::ptr::null_mut()
        }
    }
}

#[inline]
pub unsafe fn tobuffer(l: *mut State, idx: i32) -> Option<(*mut u8, usize)> {
    unsafe {
        let o = index2addr(l, idx);
        if (*o).tt == T_BUFFER {
            Some(((*(*o).buf()).data(), (*(*o).buf()).len as usize))
        } else {
            None
        }
    }
}

#[inline]
pub unsafe fn topointer(l: *mut State, idx: i32) -> *const c_void {
    unsafe {
        let o = index2addr(l, idx);
        match (*o).tt {
            T_USERDATA => (*(*o).u()).data() as *const c_void,
            T_LIGHTUSERDATA => (*o).p(),
            tt if tt >= T_STRING => (*o).gco() as *const c_void,
            _ => std::ptr::null(),
        }
    }
}

#[inline]
pub unsafe fn encodepointer(l: *mut State, p: usize) -> u64 {
    unsafe {
        let key = (*(*l).global).ptrenckey;
        let mut x = p as u64;
        x = x.wrapping_mul(key[0]);
        x ^= x >> 31;
        x = x.wrapping_add(key[1]);
        x = x.wrapping_mul(key[2] | 1);
        x ^= x >> 29;
        x.wrapping_add(key[3])
    }
}

#[inline]
pub unsafe fn pushnil(l: *mut State) {
    unsafe { push(l, Value::NIL) }
}
#[inline]
pub unsafe fn pushnumber(l: *mut State, n: f64) {
    unsafe { push(l, Value::number(n)) }
}
#[inline]
pub unsafe fn pushinteger(l: *mut State, n: i32) {
    unsafe { push(l, Value::number(n as f64)) }
}
#[inline]
pub unsafe fn pushunsigned(l: *mut State, n: u32) {
    unsafe { push(l, Value::number(n as f64)) }
}
#[inline]
pub unsafe fn pushinteger64(l: *mut State, n: i64) {
    unsafe { push(l, Value::integer(n)) }
}
#[inline]
pub unsafe fn pushboolean(l: *mut State, b: bool) {
    unsafe { push(l, Value::boolean(b)) }
}
#[inline]
pub unsafe fn pushvector(l: *mut State, x: f32, y: f32, z: f32) {
    unsafe { push(l, Value::vector(x, y, z)) }
}
#[inline]
pub unsafe fn pushlightuserdata(l: *mut State, p: *mut c_void, tag: u32) {
    unsafe { push(l, Value::light(p, tag)) }
}

#[inline]
pub unsafe fn pushlstring(l: *mut State, s: &[u8]) -> VResult<()> {
    unsafe {
        gc::check_gc(l);
        let ts = string::new_lstr(l, s)?;
        push(l, Value::string(ts));
        Ok(())
    }
}

#[inline]
pub unsafe fn pushstring(l: *mut State, s: &str) -> VResult<()> {
    unsafe { pushlstring(l, s.as_bytes()) }
}

pub unsafe fn pushcclosurek(
    l: *mut State,
    f: CFunction,
    debugname: &'static str,
    nup: i32,
    cont: Option<Continuation>,
) -> VResult<()> {
    unsafe {
        gc::check_gc(l);
        let cl = func::new_cclosure(l, nup as usize, getcurrenv(l), f, cont, debugname)?;
        (*l).top = (*l).top.sub(nup as usize);
        for i in 0..nup as usize {
            copy_value((*cl).upval(i), (*l).top.add(i));
        }
        push(l, Value::closure(cl));
        Ok(())
    }
}

#[inline]
pub unsafe fn pushcfunction(l: *mut State, f: CFunction, debugname: &'static str) -> VResult<()> {
    unsafe { pushcclosurek(l, f, debugname, 0, None) }
}

#[inline]
pub unsafe fn pushthread(l: *mut State) -> bool {
    unsafe {
        push(l, Value::thread(l));
        (*(*l).global).mainthread == l
    }
}

unsafe fn getcurrenv(l: *mut State) -> *mut Table {
    unsafe {
        if (*l).ci == (*l).base_ci {
            (*l).gt
        } else {
            (*curr_func(l)).env
        }
    }
}

#[inline]
pub unsafe fn gettable(l: *mut State, idx: i32) -> VResult<i32> {
    unsafe {
        let t = index2addr(l, idx);
        vm::gettable(l, t, (*l).top.sub(1), (*l).top.sub(1))?;
        Ok((*(*l).top.sub(1)).tt as i32)
    }
}

#[inline]
pub unsafe fn getfield(l: *mut State, idx: i32, k: &str) -> VResult<i32> {
    unsafe {
        let t = *index2addr(l, idx);
        let key = Value::string(string::new_str(l, k)?);
        push(l, key);
        vm::gettable(l, &t, &key, (*l).top.sub(1))?;
        Ok((*(*l).top.sub(1)).tt as i32)
    }
}

#[inline]
pub unsafe fn rawgetfield(l: *mut State, idx: i32, k: &str) -> VResult<i32> {
    unsafe {
        let t = index2addr(l, idx);
        let key = string::new_str(l, k)?;
        let v = *table::getstr((*t).h(), key);
        push(l, v);
        Ok(v.tt as i32)
    }
}

#[inline]
pub unsafe fn rawget(l: *mut State, idx: i32) -> i32 {
    unsafe {
        let t = index2addr(l, idx);
        let v = *table::get((*t).h(), &*(*l).top.sub(1));
        *(*l).top.sub(1) = v;
        v.tt as i32
    }
}

#[inline]
pub unsafe fn rawgeti(l: *mut State, idx: i32, n: i32) -> i32 {
    unsafe {
        let t = index2addr(l, idx);
        let v = *table::getnum((*t).h(), n);
        push(l, v);
        v.tt as i32
    }
}

#[inline]
pub unsafe fn createtable(l: *mut State, narray: i32, nrec: i32) -> VResult<()> {
    unsafe {
        gc::check_gc(l);
        let t = table::new(l, narray, nrec)?;
        push(l, Value::table(t));
        Ok(())
    }
}

#[inline]
pub unsafe fn clonetable(l: *mut State, idx: i32) -> VResult<()> {
    unsafe {
        gc::check_gc(l);
        let t = table::clone(l, (*index2addr(l, idx)).h())?;
        push(l, Value::table(t));
        Ok(())
    }
}

#[inline]
pub unsafe fn newtable(l: *mut State) -> VResult<()> {
    unsafe { createtable(l, 0, 0) }
}

#[inline]
pub unsafe fn setreadonly(l: *mut State, idx: i32, enabled: bool) -> VResult<()> {
    unsafe {
        let t = index2addr(l, idx);
        table::setreadonly(l, (*t).h(), enabled)
    }
}

#[inline]
pub unsafe fn getreadonly(l: *mut State, idx: i32) -> bool {
    unsafe { (*(*index2addr(l, idx)).h()).readonly != 0 }
}

#[inline]
pub unsafe fn setsafeenv(l: *mut State, idx: i32, enabled: bool) {
    unsafe { (*(*index2addr(l, idx)).h()).safeenv = enabled as u8 }
}

#[inline]
pub unsafe fn getmetatable(l: *mut State, idx: i32) -> bool {
    unsafe {
        let o = index2addr(l, idx);
        let mt = tm::getmetatable(l, o);
        if mt.is_null() {
            false
        } else {
            push(l, Value::table(mt));
            true
        }
    }
}

#[inline]
pub unsafe fn getfenv(l: *mut State, idx: i32) {
    unsafe {
        let o = index2addr(l, idx);
        match (*o).tt {
            T_FUNCTION => push(l, Value::table((*(*o).cl()).env)),
            T_THREAD => push(l, Value::table((*(*o).th()).gt)),
            _ => push(l, Value::NIL),
        }
    }
}

#[inline]
pub unsafe fn settable(l: *mut State, idx: i32) -> VResult<()> {
    unsafe {
        let t = index2addr(l, idx);
        vm::settable(l, t, (*l).top.sub(2), (*l).top.sub(1))?;
        (*l).top = (*l).top.sub(2);
        Ok(())
    }
}

#[inline]
pub unsafe fn setfield(l: *mut State, idx: i32, k: &str) -> VResult<()> {
    unsafe {
        let t = *index2addr(l, idx);
        let key = Value::string(string::new_str(l, k)?);
        vm::settable(l, &t, &key, (*l).top.sub(1))?;
        (*l).top = (*l).top.sub(1);
        Ok(())
    }
}

pub unsafe fn rawsetfield(l: *mut State, idx: i32, k: &str) -> VResult<()> {
    unsafe {
        let t = (*index2addr(l, idx)).h();
        if (*t).readonly != 0 {
            return Err(debug::readonlyerror(l));
        }
        let key = string::new_str(l, k)?;
        let slot = table::setstr(l, t, key)?;
        copy_value(slot, (*l).top.sub(1));
        gc::barrier_t(l, t, (*l).top.sub(1));
        (*l).top = (*l).top.sub(1);
        Ok(())
    }
}

#[inline]
pub unsafe fn rawset(l: *mut State, idx: i32) -> VResult<()> {
    unsafe {
        let t = (*index2addr(l, idx)).h();
        if (*t).readonly != 0 {
            return Err(debug::readonlyerror(l));
        }
        let slot = table::set(l, t, &*(*l).top.sub(2))?;
        copy_value(slot, (*l).top.sub(1));
        gc::barrier_t(l, t, (*l).top.sub(1));
        (*l).top = (*l).top.sub(2);
        Ok(())
    }
}

#[inline]
pub unsafe fn rawseti(l: *mut State, idx: i32, n: i32) -> VResult<()> {
    unsafe {
        let t = (*index2addr(l, idx)).h();
        if (*t).readonly != 0 {
            return Err(debug::readonlyerror(l));
        }
        let slot = table::setnum(l, t, n)?;
        copy_value(slot, (*l).top.sub(1));
        gc::barrier_t(l, t, (*l).top.sub(1));
        (*l).top = (*l).top.sub(1);
        Ok(())
    }
}

pub unsafe fn setmetatable(l: *mut State, idx: i32) -> VResult<()> {
    unsafe {
        let obj = index2addr(l, idx);
        let mtv = (*l).top.sub(1);
        let mt = if (*mtv).is_nil() {
            std::ptr::null_mut()
        } else {
            (*mtv).h()
        };
        match (*obj).tt {
            T_TABLE => {
                let h = (*obj).h();
                if (*h).readonly != 0 {
                    return Err(debug::readonlyerror(l));
                }
                (*h).metatable = mt;
                gc::barrier_ref(l, h, mt);
            }
            T_USERDATA => {
                (*(*obj).u()).metatable = mt;
                gc::barrier_ref(l, (*obj).u(), mt);
            }
            tt => (*(*l).global).mt[tt as usize] = mt,
        }
        (*l).top = (*l).top.sub(1);
        Ok(())
    }
}

pub unsafe fn setfenv(l: *mut State, idx: i32) -> bool {
    unsafe {
        let o = index2addr(l, idx);
        let env = (*(*l).top.sub(1)).h();
        let ok = match (*o).tt {
            T_FUNCTION => {
                (*(*o).cl()).env = env;
                gc::barrier_ref(l, (*o).cl(), env);
                true
            }
            T_THREAD => {
                (*(*o).th()).gt = env;
                true
            }
            _ => false,
        };
        (*l).top = (*l).top.sub(1);
        ok
    }
}

#[inline]
pub unsafe fn call(l: *mut State, nargs: i32, nresults: i32) -> VResult<()> {
    unsafe {
        let func = (*l).top.sub(nargs as usize + 1);

        ldo::call(l, func, nresults)?;
        if nresults == LUA_MULTRET {
            expandstacklimit(l, (*l).top);
        }
        Ok(())
    }
}

#[inline]
pub unsafe fn callyieldable(l: *mut State, nargs: i32, nresults: i32) -> VResult<i32> {
    unsafe {
        let cl = (*(*(*l).ci).func).cl();
        call(l, nargs, nresults)?;
        if ldo::isyielded(l) {
            return Ok(ldo::C_CALL_YIELD);
        }
        ((*(*cl).native()).cont.unwrap_unchecked())(l, crate::state::LUA_OK as i32)
    }
}

#[inline]
pub unsafe fn pcall(l: *mut State, nargs: i32, nresults: i32, errfunc: i32) -> u8 {
    unsafe { ldo::pcall_api(l, nargs, nresults, errfunc) }
}

#[inline]
pub unsafe fn error(_l: *mut State) -> Status {
    Status::Run
}
#[inline]
pub unsafe fn next(l: *mut State, idx: i32) -> VResult<bool> {
    unsafe {
        let t = index2addr(l, idx);
        let more = table::next(l, (*t).h(), (*l).top.sub(1))?;
        if more {
            (*l).top = (*l).top.add(1);
        } else {
            (*l).top = (*l).top.sub(1);
        }
        Ok(more)
    }
}

pub unsafe fn rawiter(l: *mut State, idx: i32, iter: i32) -> i32 {
    unsafe {
        let h = (*index2addr(l, idx)).h();
        let sizearray = (*h).sizearray;
        let mut i = iter;
        while i < sizearray {
            let e = (*h).array.add(i as usize);
            if !(*e).is_nil() {
                push(l, Value::number((i + 1) as f64));
                push(l, *e);
                return i + 1;
            }
            i += 1;
        }
        let sizenode = (*h).sizenode();
        while i - sizearray < sizenode {
            let n = (*h).node.add((i - sizearray) as usize);
            if !(*n).val.is_nil() {
                push(l, (*n).key.value());
                push(l, (*n).val);
                return i + 1;
            }
            i += 1;
        }
        -1
    }
}

#[inline]
pub unsafe fn concat(l: *mut State, n: i32) -> VResult<()> {
    unsafe {
        if n >= 2 {
            gc::check_gc(l);
            vm::concat(l, n, (*l).top.offset_from((*l).base) as i32 - 1)?;
            (*l).top = (*l).top.sub(n as usize - 1);
        } else if n == 0 {
            push(l, Value::string(string::new_str(l, "")?));
        }
        Ok(())
    }
}

pub unsafe fn newuserdatatagged(l: *mut State, sz: usize, tag: u8) -> VResult<*mut c_void> {
    unsafe {
        gc::check_gc(l);
        let u: *mut Udata = gc::new_object(l, size_of::<Udata>() + sz, T_USERDATA as u8)?;
        (*u).tag = tag;
        (*u).len = sz as u32;
        (*u).metatable = std::ptr::null_mut();
        (*u).dtor = None;
        (*u).class = std::ptr::null();
        if (tag as usize) < UTAG_LIMIT {
            (*u).metatable = (*(*l).global).udatamt[tag as usize];
        }
        push(l, Value::userdata(u));
        Ok((*u).data() as *mut c_void)
    }
}

#[inline]
pub unsafe fn newuserdata(l: *mut State, sz: usize) -> VResult<*mut c_void> {
    unsafe { newuserdatatagged(l, sz, 0) }
}

#[inline]
pub unsafe fn newuserdatadtor(l: *mut State, sz: usize, dtor: UdataDtor) -> VResult<*mut c_void> {
    unsafe {
        let p = newuserdatatagged(l, sz, 0)?;
        (*(*(*l).top.sub(1)).u()).dtor = Some(dtor);
        Ok(p)
    }
}

pub unsafe fn newbuffer(l: *mut State, sz: usize) -> VResult<*mut u8> {
    unsafe {
        if sz > crate::stdlib::buffer::MAX_BUFFER_SIZE {
            return Err(debug::runerror(l, "memory allocation error: block too big"));
        }
        gc::check_gc(l);
        let b: *mut Buffer = gc::new_object_zeroed(
            l,
            size_of::<Buffer>(),
            size_of::<Buffer>() + sz,
            T_BUFFER as u8,
        )?;
        (*b).len = sz as u32;
        push(l, Value::buffer(b));
        Ok((*b).data())
    }
}

#[inline]
pub unsafe fn newthread(l: *mut State) -> VResult<*mut State> {
    unsafe {
        gc::check_gc(l);
        let l1 = crate::state::newthread(l)?;
        push(l, Value::thread(l1));
        Ok(l1)
    }
}

#[inline]
pub unsafe fn mainthread(l: *mut State) -> *mut State {
    unsafe { (*(*l).global).mainthread }
}

#[inline]
pub unsafe fn status(l: *mut State) -> u8 {
    unsafe { (*l).status }
}

pub const LUA_CORUN: i32 = 0;
pub const LUA_COSUS: i32 = 1;
pub const LUA_CONOR: i32 = 2;
pub const LUA_COFIN: i32 = 3;
pub const LUA_COERR: i32 = 4;

pub unsafe fn costatus(l: *mut State, co: *mut State) -> i32 {
    unsafe {
        if co == l {
            return LUA_CORUN;
        }
        if (*co).status == LUA_YIELD {
            return LUA_COSUS;
        }
        if (*co).status == LUA_BREAK {
            return LUA_CONOR;
        }
        if (*co).status != 0 {
            return LUA_COERR;
        }
        if (*co).ci != (*co).base_ci {
            return LUA_CONOR;
        }
        if (*co).top == (*co).base {
            return LUA_COFIN;
        }
        LUA_COSUS
    }
}

#[inline]
pub unsafe fn isyieldable(l: *mut State) -> bool {
    unsafe { ldo::isyieldable(l) }
}

pub const LUA_NOREF: i32 = -1;
pub const LUA_REFNIL: i32 = 0;

pub unsafe fn ref_(l: *mut State, idx: i32) -> VResult<i32> {
    unsafe {
        let p = index2addr(l, idx);
        if (*p).is_nil() {
            return Ok(LUA_REFNIL);
        }
        let g = (*l).global;
        let reg = (*g).registry.h();
        let r;
        if (*g).registryfree != 0 {
            r = (*g).registryfree;
            let next = *table::getnum(reg, r);
            (*g).registryfree = next.n() as i32;
        } else {
            r = table::getn(reg) + 1;
        }
        let v = *p;
        *table::setnum(l, reg, r)? = v;
        gc::barrier_t(l, reg, &v);
        Ok(r)
    }
}

#[inline]
pub unsafe fn unref(l: *mut State, r: i32) {
    unsafe {
        if r <= LUA_REFNIL {
            return;
        }
        let g = (*l).global;
        let reg = (*g).registry.h();
        if let Ok(slot) = table::setnum(l, reg, r) {
            *slot = Value::number((*g).registryfree as f64);
            (*g).registryfree = r;
        }
    }
}

#[inline]
pub unsafe fn getref(l: *mut State, r: i32) -> i32 {
    unsafe { rawgeti(l, LUA_REGISTRYINDEX, r) }
}

pub const LUA_GCSTOP: i32 = 0;
pub const LUA_GCRESTART: i32 = 1;
pub const LUA_GCCOLLECT: i32 = 2;
pub const LUA_GCCOUNT: i32 = 3;
pub const LUA_GCCOUNTB: i32 = 4;
pub const LUA_GCISRUNNING: i32 = 5;
pub const LUA_GCSTEP: i32 = 6;
pub const LUA_GCSETGOAL: i32 = 7;
pub const LUA_GCSETSTEPMUL: i32 = 8;
pub const LUA_GCSETSTEPSIZE: i32 = 9;

pub unsafe fn gc(l: *mut State, what: i32, data: i32) -> i32 {
    unsafe {
        let c = &mut (*(*l).global).gc;
        match what {
            LUA_GCSTOP => {
                c.stopped = true;
                0
            }
            LUA_GCRESTART => {
                c.stopped = false;
                c.threshold = c.totalbytes;
                0
            }
            LUA_GCCOLLECT => {
                gc::full_gc(l);
                0
            }
            LUA_GCCOUNT => (c.totalbytes >> 10) as i32,
            LUA_GCCOUNTB => (c.totalbytes & 1023) as i32,
            LUA_GCISRUNNING => (!c.stopped) as i32,
            LUA_GCSTEP => {
                c.step_credit += (data.max(0) as usize + 1) * 1024;
                if c.step_credit * 4 < c.totalbytes {
                    return 0;
                }
                c.step_credit = 0;
                gc::full_gc(l);
                1
            }
            LUA_GCSETGOAL => {
                let old = c.goal;
                c.goal = data;
                old
            }
            LUA_GCSETSTEPMUL => {
                let old = c.stepmul;
                c.stepmul = data;
                old
            }
            LUA_GCSETSTEPSIZE => {
                let old = c.stepsize;
                c.stepsize = data;
                old
            }
            _ => -1,
        }
    }
}

#[inline]
pub unsafe fn clonefunction(l: *mut State, idx: i32) -> VResult<()> {
    unsafe {
        gc::check_gc(l);
        let cl = (*index2addr(l, idx)).cl();
        let new = crate::func::new_lclosure(l, (*cl).nupvalues as usize, (*l).gt, (*cl).p)?;
        for i in 0..(*cl).nupvalues as usize {
            *(*new).upval(i) = *(*cl).upval(i);
        }
        push(l, Value::closure(new));
        Ok(())
    }
}

#[inline]
pub unsafe fn newhostclass(l: *mut State, class: HostClass) -> *const HostClass {
    unsafe {
        let class = Box::new(class);
        let p: *const HostClass = &*class;
        (*(*l).global).host_classes.push(class);
        p
    }
}

pub unsafe fn currfuncname(l: *mut State) -> Option<String> {
    unsafe {
        if (*l).ci <= (*l).base_ci {
            return None;
        }
        let cl = curr_func(l);
        if (*cl).is_c == 0 || (*(*cl).native()).debugname.is_empty() {
            return None;
        }
        let name = (*(*cl).native()).debugname;
        if name == "__namecall" {
            let nc = (*l).namecall;
            return if nc.is_null() {
                None
            } else {
                Some((*nc).as_str_lossy().into_owned())
            };
        }
        Some(name.to_owned())
    }
}

#[inline]
pub unsafe fn where_(l: *mut State, level: i32) -> String {
    unsafe {
        if let Some((ar, _)) = debug::getinfo(l, level, "sl")
            && ar.currentline > 0
        {
            return format!("{}:{}: ", ar.short_src, ar.currentline);
        }
        String::new()
    }
}

#[cold]
pub unsafe fn error_msg(l: *mut State, msg: &str) -> Status {
    unsafe {
        let full = format!("{}{}", where_(l, 1), msg);
        debug::push_message(l, full.as_bytes())
    }
}

#[cold]
pub unsafe fn argerror(l: *mut State, narg: i32, extramsg: &str) -> Status {
    unsafe {
        match currfuncname(l) {
            Some(fname) => error_msg(
                l,
                &format!("invalid argument #{narg} to '{fname}' ({extramsg})"),
            ),
            None => error_msg(l, &format!("invalid argument #{narg} ({extramsg})")),
        }
    }
}

#[cold]
pub unsafe fn typeerror(l: *mut State, narg: i32, tname: &str) -> Status {
    unsafe {
        let fname = currfuncname(l);
        match toobject(l, narg) {
            Some(o) => {
                let got = tm::objtypename(l, o);
                match fname {
                    Some(f) => error_msg(
                        l,
                        &format!("invalid argument #{narg} to '{f}' ({tname} expected, got {got})"),
                    ),
                    None => error_msg(
                        l,
                        &format!("invalid argument #{narg} ({tname} expected, got {got})"),
                    ),
                }
            }
            None => match fname {
                Some(f) => error_msg(
                    l,
                    &format!("missing argument #{narg} to '{f}' ({tname} expected)"),
                ),
                None => error_msg(l, &format!("missing argument #{narg} ({tname} expected)")),
            },
        }
    }
}

#[inline]
pub unsafe fn checktype(l: *mut State, narg: i32, t: Tag) -> VResult<()> {
    unsafe {
        if type_(l, narg) != t as i32 {
            return Err(typeerror(l, narg, type_name(t as i32)));
        }
        Ok(())
    }
}

#[inline]
pub unsafe fn checkany(l: *mut State, narg: i32) -> VResult<()> {
    unsafe {
        if type_(l, narg) == T_NONE {
            return Err(error_msg(l, &format!("missing argument #{narg}")));
        }
        Ok(())
    }
}

#[inline]
pub unsafe fn checknumber(l: *mut State, narg: i32) -> VResult<f64> {
    unsafe {
        match tonumberx(l, narg) {
            Some(n) => Ok(n),
            None => Err(typeerror(l, narg, "number")),
        }
    }
}

#[inline]
pub unsafe fn optnumber(l: *mut State, narg: i32, def: f64) -> VResult<f64> {
    unsafe {
        if type_(l, narg) <= T_NIL as i32 {
            Ok(def)
        } else {
            checknumber(l, narg)
        }
    }
}

#[inline]
pub unsafe fn checkinteger(l: *mut State, narg: i32) -> VResult<i32> {
    unsafe {
        match tonumberx(l, narg) {
            Some(n) => Ok(n as i32),
            None => Err(typeerror(l, narg, "number")),
        }
    }
}

#[inline]
pub unsafe fn optinteger(l: *mut State, narg: i32, def: i32) -> VResult<i32> {
    unsafe {
        if type_(l, narg) <= T_NIL as i32 {
            Ok(def)
        } else {
            checkinteger(l, narg)
        }
    }
}

#[inline]
pub unsafe fn checkunsigned(l: *mut State, narg: i32) -> VResult<u32> {
    unsafe {
        match tounsignedx(l, narg) {
            Some(n) => Ok(n),
            None => Err(typeerror(l, narg, "number")),
        }
    }
}

#[inline]
pub unsafe fn checkboolean(l: *mut State, narg: i32) -> VResult<bool> {
    unsafe {
        if type_(l, narg) != T_BOOLEAN as i32 {
            return Err(typeerror(l, narg, "boolean"));
        }
        Ok(toboolean(l, narg))
    }
}

#[inline]
pub unsafe fn optboolean(l: *mut State, narg: i32, def: bool) -> VResult<bool> {
    unsafe {
        if type_(l, narg) <= T_NIL as i32 {
            Ok(def)
        } else {
            checkboolean(l, narg)
        }
    }
}

#[inline]
pub unsafe fn checklstring<'a>(l: *mut State, narg: i32) -> VResult<&'a [u8]> {
    unsafe {
        match tolstring(l, narg)? {
            Some(s) => Ok((*s).as_bytes()),
            None => Err(typeerror(l, narg, "string")),
        }
    }
}

#[inline]
pub unsafe fn checkstring_obj(l: *mut State, narg: i32) -> VResult<*mut LString> {
    unsafe {
        match tolstring(l, narg)? {
            Some(s) => Ok(s),
            None => Err(typeerror(l, narg, "string")),
        }
    }
}

#[inline]
pub unsafe fn optlstring(l: *mut State, narg: i32, def: &[u8]) -> VResult<&[u8]> {
    unsafe {
        if type_(l, narg) <= T_NIL as i32 {
            Ok(def)
        } else {
            checklstring(l, narg)
        }
    }
}

#[inline]
pub unsafe fn checkvector(l: *mut State, narg: i32) -> VResult<[f32; 3]> {
    unsafe {
        match tovector(l, narg) {
            Some(v) => Ok(v),
            None => Err(typeerror(l, narg, "vector")),
        }
    }
}

#[inline]
pub unsafe fn checkbuffer(l: *mut State, narg: i32) -> VResult<(*mut u8, usize)> {
    unsafe {
        match tobuffer(l, narg) {
            Some(b) => Ok(b),
            None => Err(typeerror(l, narg, "buffer")),
        }
    }
}

#[inline]
pub unsafe fn checkstack_msg(l: *mut State, sz: i32, msg: &str) -> VResult<()> {
    unsafe {
        if !checkstack(l, sz) {
            return Err(error_msg(l, &format!("stack overflow ({msg})")));
        }
        Ok(())
    }
}

pub unsafe fn checkoption(
    l: *mut State,
    narg: i32,
    def: Option<&str>,
    options: &[&str],
) -> VResult<usize> {
    unsafe {
        let name: Vec<u8> = match def {
            Some(d) => optlstring(l, narg, d.as_bytes())?.to_vec(),
            None => checklstring(l, narg)?.to_vec(),
        };
        for (i, o) in options.iter().enumerate() {
            if o.as_bytes() == name.as_slice() {
                return Ok(i);
            }
        }
        let msg = format!("invalid option '{}'", String::from_utf8_lossy(&name));
        Err(argerror(l, narg, &msg))
    }
}

pub unsafe fn getmetafield(l: *mut State, obj: i32, e: &str) -> VResult<bool> {
    unsafe {
        if !getmetatable(l, obj) {
            return Ok(false);
        }
        let key = string::new_str(l, e)?;
        let v = *table::getstr((*(*l).top.sub(1)).h(), key);
        if v.is_nil() {
            pop(l, 1);
            Ok(false)
        } else {
            *(*l).top.sub(1) = v;
            Ok(true)
        }
    }
}

#[inline]
pub unsafe fn callmeta(l: *mut State, obj: i32, e: &str) -> VResult<bool> {
    unsafe {
        let obj = absindex(l, obj);
        if !getmetafield(l, obj, e)? {
            return Ok(false);
        }
        pushvalue(l, obj);
        call(l, 1, 1)?;
        Ok(true)
    }
}

pub unsafe fn tolstring_meta(l: *mut State, idx: i32) -> VResult<*mut LString> {
    unsafe {
        if callmeta(l, idx, "__tostring")? {
            return match tolstring(l, -1)? {
                Some(s) => Ok(s),
                None => Err(error_msg(l, "'__tostring' must return a string")),
            };
        }
        let o = *index2addr(l, idx);
        match o.tt {
            T_NIL => push(l, Value::string((*(*l).global).ttname[T_NIL as usize])),
            T_BOOLEAN => push(l, Value::string(crate::state::bool_str(l, o.b())?)),
            T_NUMBER => {
                let n = o.n();
                let u = n as usize;
                if u < 256 && u as f64 == n && !n.is_sign_negative() {
                    push(l, Value::string(crate::state::small_int_str(l, u)?));
                } else {
                    let mut whole = [0; 20];
                    if let Some(start) = num::whole2buf(n, &mut whole) {
                        pushlstring(l, &whole[start..])?;
                    } else {
                        let mut buf = std::mem::take(&mut (*(*l).global).numbuf);
                        buf.clear();
                        num::num2str(n, &mut buf);
                        let pushed = pushlstring(l, &buf);
                        (*(*l).global).numbuf = buf;
                        pushed?;
                    }
                }
            }
            T_VECTOR => {
                let v = o.vec();
                let mut buf = Vec::with_capacity(64);
                for (i, c) in v.iter().enumerate() {
                    if i != 0 {
                        buf.extend_from_slice(b", ");
                    }
                    num::num2str(*c as f64, &mut buf);
                }
                pushlstring(l, &buf)?;
            }
            T_STRING => push(l, o),
            T_INTEGER => pushstring(l, &num::int2str(o.l()))?,
            _ => {
                let ptr = topointer(l, idx);
                let enc = encodepointer(l, ptr as usize);
                let name = tm::objtypename(l, &o);
                pushstring(l, &format!("{name}: 0x{enc:016x}"))?;
            }
        }
        Ok((*(*l).top.sub(1)).ts())
    }
}

#[inline]
pub unsafe fn typename_at(l: *mut State, idx: i32) -> String {
    unsafe {
        match toobject(l, idx) {
            Some(o) => tm::objtypename(l, o),
            None => "no value".into(),
        }
    }
}

#[inline]
pub unsafe fn register(l: *mut State, funcs: &[(&'static str, CFunction)]) -> VResult<()> {
    unsafe {
        for &(name, f) in funcs {
            pushcfunction(l, f, name)?;
            setfield(l, -2, name)?;
        }
        Ok(())
    }
}

#[inline]
pub unsafe fn library(
    l: *mut State,
    name: &str,
    funcs: &[(&'static str, CFunction)],
) -> VResult<()> {
    unsafe {
        createtable(l, 0, funcs.len() as i32)?;
        register(l, funcs)?;
        pushvalue(l, -1);
        setfield(l, LUA_GLOBALSINDEX, name)?;
        Ok(())
    }
}
