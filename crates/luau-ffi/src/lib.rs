#![allow(
    non_camel_case_types,
    non_snake_case,
    clippy::missing_safety_doc,
    clippy::not_unsafe_ptr_arg_deref
)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_double, c_float, c_int, c_uint, c_void};

use asterune_luau_vm::object::{Closure, UdataDtor};
use asterune_luau_vm::state::curr_func;
use asterune_luau_vm::value::*;
use asterune_luau_vm::{Status, VResult, api, debug, gc, ldo, load, stdlib, table, vm};

pub use asterune_luau_vm::debug::LuaDebug as lua_Debug;
pub use asterune_luau_vm::state::{Callbacks as lua_Callbacks, State as lua_State};

pub type lua_Number = c_double;
pub type lua_Integer = c_int;
pub type lua_Unsigned = c_uint;
pub type lua_CFunction = unsafe extern "C-unwind" fn(L: *mut lua_State) -> c_int;
pub type lua_Continuation = unsafe extern "C-unwind" fn(L: *mut lua_State, status: c_int) -> c_int;
pub type lua_Udestructor = unsafe extern "C-unwind" fn(*mut c_void);
pub type lua_Destructor = unsafe extern "C-unwind" fn(L: *mut lua_State, *mut c_void);
pub type lua_Hook = asterune_luau_vm::debug::DebugHook;
pub type lua_Coverage = unsafe extern "C-unwind" fn(
    context: *mut c_void,
    function: *const c_char,
    linedefined: c_int,
    depth: c_int,
    hits: *const c_int,
    size: usize,
);

pub const LUA_MULTRET: c_int = -1;
pub const LUAI_MAXCSTACK: c_int = 8000;
pub const LUA_REGISTRYINDEX: c_int = api::LUA_REGISTRYINDEX;
pub const LUA_ENVIRONINDEX: c_int = api::LUA_ENVIRONINDEX;
pub const LUA_GLOBALSINDEX: c_int = api::LUA_GLOBALSINDEX;

pub const LUA_OK: c_int = 0;
pub const LUA_YIELD: c_int = 1;
pub const LUA_ERRRUN: c_int = 2;
pub const LUA_ERRSYNTAX: c_int = 3;
pub const LUA_ERRMEM: c_int = 4;
pub const LUA_ERRERR: c_int = 5;
pub const LUA_BREAK: c_int = 6;

pub const LUA_TNONE: c_int = -1;
pub const LUA_TNIL: c_int = T_NIL as c_int;
pub const LUA_TBOOLEAN: c_int = T_BOOLEAN as c_int;
pub const LUA_TLIGHTUSERDATA: c_int = T_LIGHTUSERDATA as c_int;
pub const LUA_TNUMBER: c_int = T_NUMBER as c_int;
pub const LUA_TINTEGER: c_int = T_INTEGER as c_int;
pub const LUA_TVECTOR: c_int = T_VECTOR as c_int;
pub const LUA_TSTRING: c_int = T_STRING as c_int;
pub const LUA_TTABLE: c_int = T_TABLE as c_int;
pub const LUA_TFUNCTION: c_int = T_FUNCTION as c_int;
pub const LUA_TUSERDATA: c_int = T_USERDATA as c_int;
pub const LUA_TTHREAD: c_int = T_THREAD as c_int;
pub const LUA_TBUFFER: c_int = T_BUFFER as c_int;

pub const LUA_MINSTACK: c_int = 20;
pub const LUA_MAX_UPVALUES: c_int = 200;
pub const LUA_TRACEBACK_STACK: c_int = 11;
pub const SYS_MIN_ALIGN: usize = 16;

pub const LUA_NOREF: c_int = api::LUA_NOREF;
pub const LUA_REFNIL: c_int = api::LUA_REFNIL;

pub const LUA_GCSTOP: c_int = api::LUA_GCSTOP;
pub const LUA_GCRESTART: c_int = api::LUA_GCRESTART;
pub const LUA_GCCOLLECT: c_int = api::LUA_GCCOLLECT;
pub const LUA_GCCOUNT: c_int = api::LUA_GCCOUNT;
pub const LUA_GCCOUNTB: c_int = api::LUA_GCCOUNTB;
pub const LUA_GCISRUNNING: c_int = api::LUA_GCISRUNNING;
pub const LUA_GCSTEP: c_int = api::LUA_GCSTEP;
pub const LUA_GCSETGOAL: c_int = api::LUA_GCSETGOAL;
pub const LUA_GCSETSTEPMUL: c_int = 8;
pub const LUA_GCSETSTEPSIZE: c_int = 9;

pub const LUA_COLIBNAME: &str = "coroutine";
pub const LUA_TABLIBNAME: &str = "table";
pub const LUA_OSLIBNAME: &str = "os";
pub const LUA_STRLIBNAME: &str = "string";
pub const LUA_BITLIBNAME: &str = "bit32";
pub const LUA_BUFFERLIBNAME: &str = "buffer";
pub const LUA_UTF8LIBNAME: &str = "utf8";
pub const LUA_MATHLIBNAME: &str = "math";
pub const LUA_DBLIBNAME: &str = "debug";
pub const LUA_VECLIBNAME: &str = "vector";

#[inline(always)]
pub const fn lua_upvalueindex(i: c_int) -> c_int {
    LUA_GLOBALSINDEX - i
}

macro_rules! ok {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(status) => ldo::throw(status),
        }
    };
}

unsafe fn text<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        ""
    } else {
        unsafe { std::str::from_utf8_unchecked(CStr::from_ptr(p).to_bytes()) }
    }
}

#[inline]
pub unsafe fn lua_close(L: *mut lua_State) {
    unsafe { asterune_luau_vm::state::close(L) }
}
#[inline]
pub unsafe fn lua_newthread(L: *mut lua_State) -> *mut lua_State {
    unsafe { ok!(api::newthread(L)) }
}
#[inline]
pub unsafe fn lua_mainthread(L: *mut lua_State) -> *mut lua_State {
    unsafe { api::mainthread(L) }
}
#[inline]
pub unsafe fn lua_resetthread(L: *mut lua_State) {
    unsafe { asterune_luau_vm::state::resetthread(L) }
}

#[inline(always)]
pub unsafe fn lua_absindex(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::absindex(L, idx) }
}
#[inline(always)]
pub unsafe fn lua_gettop(L: *mut lua_State) -> c_int {
    unsafe { api::gettop(L) }
}
#[inline(always)]
pub unsafe fn lua_settop(L: *mut lua_State, idx: c_int) {
    unsafe { api::settop(L, idx) }
}
#[inline(always)]
pub unsafe fn lua_pushvalue(L: *mut lua_State, idx: c_int) {
    unsafe { api::pushvalue(L, idx) }
}
#[inline]
pub unsafe fn lua_remove(L: *mut lua_State, idx: c_int) {
    unsafe { api::remove(L, idx) }
}
#[inline]
pub unsafe fn lua_insert(L: *mut lua_State, idx: c_int) {
    unsafe { api::insert(L, idx) }
}
#[inline]
pub unsafe fn lua_replace(L: *mut lua_State, idx: c_int) {
    unsafe { api::replace(L, idx) }
}
#[inline(always)]
pub unsafe fn lua_checkstack(L: *mut lua_State, sz: c_int) -> c_int {
    unsafe { api::checkstack(L, sz) as c_int }
}
#[inline]
pub unsafe fn lua_growstack(L: *mut lua_State, sz: c_int) -> bool {
    unsafe { api::rawcheckstack(L, sz).is_ok() }
}
#[inline]
pub unsafe fn lua_rawcheckstack(L: *mut lua_State, sz: c_int) {
    unsafe { ok!(api::rawcheckstack(L, sz)) }
}
#[inline(always)]
pub unsafe fn lua_xmove(from: *mut lua_State, to: *mut lua_State, n: c_int) {
    unsafe { api::xmove(from, to, n) }
}
#[inline(always)]
pub unsafe fn lua_xpush(from: *mut lua_State, to: *mut lua_State, idx: c_int) {
    unsafe { api::xpush(from, to, idx) }
}
#[inline(always)]
pub unsafe fn lua_pop(L: *mut lua_State, n: c_int) {
    unsafe { api::pop(L, n) }
}
pub unsafe fn lua_rotate(L: *mut lua_State, mut idx: c_int, mut n: c_int) {
    unsafe {
        idx = lua_absindex(L, idx);
        if n > 0 {
            for _ in 0..n {
                lua_insert(L, idx);
            }
        } else if n < 0 {
            n = -n;
            for _ in 0..n {
                lua_pushvalue(L, idx);
                lua_remove(L, idx);
            }
        }
    }
}
#[inline]
pub unsafe fn lua_copy(L: *mut lua_State, fromidx: c_int, toidx: c_int) {
    unsafe {
        let abs_to = lua_absindex(L, toidx);
        lua_pushvalue(L, fromidx);
        lua_replace(L, abs_to);
    }
}

#[inline]
pub unsafe fn lua_isnumber(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::isnumber(L, idx) as c_int }
}
#[inline]
pub unsafe fn lua_isstring(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::isstring(L, idx) as c_int }
}
#[inline]
pub unsafe fn lua_iscfunction(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::iscfunction(L, idx) as c_int }
}
#[inline]
pub unsafe fn lua_isLfunction(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { (lua_type(L, idx) == LUA_TFUNCTION && !api::iscfunction(L, idx)) as c_int }
}
#[inline]
pub unsafe fn lua_isuserdata(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe {
        let t = lua_type(L, idx);
        (t == LUA_TUSERDATA || t == LUA_TLIGHTUSERDATA) as c_int
    }
}
#[inline(always)]
pub unsafe fn lua_type(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::type_(L, idx) }
}
pub unsafe fn lua_typename(_L: *mut lua_State, tp: c_int) -> *const c_char {
    let name: &'static CStr = match tp {
        LUA_TNIL => c"nil",
        LUA_TBOOLEAN => c"boolean",
        LUA_TLIGHTUSERDATA | LUA_TUSERDATA => c"userdata",
        LUA_TNUMBER => c"number",
        LUA_TINTEGER => c"integer",
        LUA_TVECTOR => c"vector",
        LUA_TSTRING => c"string",
        LUA_TTABLE => c"table",
        LUA_TFUNCTION => c"function",
        LUA_TTHREAD => c"thread",
        LUA_TBUFFER => c"buffer",
        _ => c"no value",
    };
    name.as_ptr()
}
#[inline]
pub unsafe fn lua_equal(L: *mut lua_State, idx1: c_int, idx2: c_int) -> c_int {
    unsafe { ok!(api::equal(L, idx1, idx2)) as c_int }
}
#[inline]
pub unsafe fn lua_rawequal(L: *mut lua_State, idx1: c_int, idx2: c_int) -> c_int {
    unsafe { api::rawequal(L, idx1, idx2) as c_int }
}
#[inline]
pub unsafe fn lua_lessthan(L: *mut lua_State, idx1: c_int, idx2: c_int) -> c_int {
    unsafe { ok!(api::lessthan(L, idx1, idx2)) as c_int }
}
#[inline(always)]
pub unsafe fn lua_tonumberx(L: *mut lua_State, idx: c_int, isnum: *mut c_int) -> lua_Number {
    unsafe {
        let r = api::tonumberx(L, idx);
        if !isnum.is_null() {
            *isnum = r.is_some() as c_int;
        }
        r.unwrap_or(0.0)
    }
}
#[inline(always)]
pub unsafe fn lua_tonumber(L: *mut lua_State, idx: c_int) -> lua_Number {
    unsafe { lua_tonumberx(L, idx, std::ptr::null_mut()) }
}
#[inline(always)]
pub unsafe fn lua_tointegerx(L: *mut lua_State, idx: c_int, isnum: *mut c_int) -> lua_Integer {
    unsafe {
        let r = api::tointegerx(L, idx);
        if !isnum.is_null() {
            *isnum = r.is_some() as c_int;
        }
        r.unwrap_or(0)
    }
}
#[inline(always)]
pub unsafe fn lua_tointeger(L: *mut lua_State, idx: c_int) -> lua_Integer {
    unsafe { lua_tointegerx(L, idx, std::ptr::null_mut()) }
}
#[inline]
pub unsafe fn lua_tounsignedx(L: *mut lua_State, idx: c_int, isnum: *mut c_int) -> lua_Unsigned {
    unsafe {
        let r = api::tounsignedx(L, idx);
        if !isnum.is_null() {
            *isnum = r.is_some() as c_int;
        }
        r.unwrap_or(0)
    }
}
#[inline(always)]
pub unsafe fn lua_tovector(L: *mut lua_State, idx: c_int) -> *const c_float {
    unsafe {
        let o = api::index2addr(L, idx);
        if (*o).tt == T_VECTOR {
            (*o).vector_ptr()
        } else {
            std::ptr::null()
        }
    }
}
#[inline(always)]
pub unsafe fn lua_toboolean(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::toboolean(L, idx) as c_int }
}
pub unsafe fn lua_tolstring(L: *mut lua_State, idx: c_int, len: *mut usize) -> *const c_char {
    unsafe {
        match ok!(api::tolstring(L, idx)) {
            Some(s) => {
                if !len.is_null() {
                    *len = (*s).len as usize;
                }
                (*s).data() as *const c_char
            }
            None => {
                if !len.is_null() {
                    *len = 0;
                }
                std::ptr::null()
            }
        }
    }
}
#[inline]
pub unsafe fn lua_tostring(L: *mut lua_State, idx: c_int) -> *const c_char {
    unsafe { lua_tolstring(L, idx, std::ptr::null_mut()) }
}
#[inline]
pub unsafe fn lua_objlen(L: *mut lua_State, idx: c_int) -> usize {
    unsafe { api::objlen(L, idx) as usize }
}
#[inline]
pub unsafe fn lua_rawlen(L: *mut lua_State, idx: c_int) -> usize {
    unsafe { api::objlen(L, idx) as usize }
}
pub unsafe fn lua_tocfunction(L: *mut lua_State, idx: c_int) -> Option<lua_CFunction> {
    unsafe {
        let o = api::index2addr(L, idx);
        if (*o).tt != T_FUNCTION {
            return None;
        }
        let cl = (*o).cl();
        if (*cl).is_c == 0 || (*(*cl).native()).host.is_null() {
            return None;
        }
        Some(std::mem::transmute::<*const (), lua_CFunction>(
            (*(*cl).native()).host,
        ))
    }
}
#[inline(always)]
pub unsafe fn lua_touserdata(L: *mut lua_State, idx: c_int) -> *mut c_void {
    unsafe { api::touserdata(L, idx) }
}
#[inline]
pub unsafe fn lua_userdatatag(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::userdatatag(L, idx) }
}
#[inline]
pub unsafe fn lua_tothread(L: *mut lua_State, idx: c_int) -> *mut lua_State {
    unsafe { api::tothread(L, idx) }
}
#[inline]
pub unsafe fn lua_tobuffer(L: *mut lua_State, idx: c_int, len: *mut usize) -> *mut c_void {
    unsafe {
        match api::tobuffer(L, idx) {
            Some((p, n)) => {
                if !len.is_null() {
                    *len = n;
                }
                p as *mut c_void
            }
            None => std::ptr::null_mut(),
        }
    }
}
#[inline]
pub unsafe fn lua_topointer(L: *mut lua_State, idx: c_int) -> *const c_void {
    unsafe { api::topointer(L, idx) }
}

#[inline]
pub unsafe fn lua_isfunction(L: *mut lua_State, n: c_int) -> c_int {
    unsafe { (lua_type(L, n) == LUA_TFUNCTION) as c_int }
}
#[inline]
pub unsafe fn lua_istable(L: *mut lua_State, n: c_int) -> c_int {
    unsafe { (lua_type(L, n) == LUA_TTABLE) as c_int }
}
#[inline]
pub unsafe fn lua_isnil(L: *mut lua_State, n: c_int) -> c_int {
    unsafe { (lua_type(L, n) == LUA_TNIL) as c_int }
}
#[inline]
pub unsafe fn lua_isboolean(L: *mut lua_State, n: c_int) -> c_int {
    unsafe { (lua_type(L, n) == LUA_TBOOLEAN) as c_int }
}
#[inline]
pub unsafe fn lua_isnone(L: *mut lua_State, n: c_int) -> c_int {
    unsafe { (lua_type(L, n) == LUA_TNONE) as c_int }
}
#[inline]
pub unsafe fn lua_isnoneornil(L: *mut lua_State, n: c_int) -> c_int {
    unsafe { (lua_type(L, n) <= LUA_TNIL) as c_int }
}

#[inline(always)]
pub unsafe fn lua_pushnil(L: *mut lua_State) {
    unsafe { api::pushnil(L) }
}
#[inline(always)]
pub unsafe fn lua_pushnumber(L: *mut lua_State, n: lua_Number) {
    unsafe { api::pushnumber(L, n) }
}
#[inline(always)]
pub unsafe fn lua_pushinteger(L: *mut lua_State, n: lua_Integer) {
    unsafe { api::pushinteger(L, n) }
}
#[inline]
pub unsafe fn lua_pushunsigned(L: *mut lua_State, n: lua_Unsigned) {
    unsafe { api::pushunsigned(L, n) }
}
#[inline(always)]
pub unsafe fn lua_pushvector(L: *mut lua_State, x: c_float, y: c_float, z: c_float) {
    unsafe { api::pushvector(L, x, y, z) }
}
#[inline]
pub unsafe fn lua_pushlstring_(L: *mut lua_State, s: *const c_char, l: usize) {
    unsafe {
        let bytes = if l == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(s as *const u8, l)
        };
        ok!(api::pushlstring(L, bytes))
    }
}
#[inline]
pub unsafe fn lua_pushlstring(L: *mut lua_State, s: *const c_char, l: usize) -> *const c_char {
    unsafe {
        lua_pushlstring_(L, s, l);
        lua_tostring(L, -1)
    }
}
#[inline]
pub unsafe fn lua_pushstring(L: *mut lua_State, s: *const c_char) -> *const c_char {
    unsafe {
        if s.is_null() {
            lua_pushnil(L);
            std::ptr::null()
        } else {
            lua_pushlstring(L, s, CStr::from_ptr(s).count_bytes())
        }
    }
}
#[inline]
pub unsafe fn lua_pushliteral(L: *mut lua_State, s: &'static str) {
    unsafe { ok!(api::pushstring(L, s)) }
}

unsafe fn host_call(l: *mut lua_State) -> VResult<i32> {
    unsafe {
        let f = std::mem::transmute::<*const (), lua_CFunction>((*(*curr_func(l)).native()).host);
        ldo::catch(|| f(l))
    }
}

unsafe fn host_cont(l: *mut lua_State, status: i32) -> VResult<i32> {
    unsafe {
        let f = std::mem::transmute::<*const (), lua_Continuation>(
            (*(*curr_func(l)).native()).host_cont,
        );
        ldo::catch(|| f(l, status))
    }
}

pub unsafe fn lua_pushcclosurek(
    L: *mut lua_State,
    f: lua_CFunction,
    debugname: *const c_char,
    nup: c_int,
    cont: Option<lua_Continuation>,
) {
    unsafe {
        let name: &'static str = std::mem::transmute::<&str, &'static str>(text(debugname));
        ok!(api::pushcclosurek(
            L,
            host_call,
            name,
            nup,
            if cont.is_some() {
                Some(host_cont)
            } else {
                None
            }
        ));
        let cl: *mut Closure = (*(*L).top.sub(1)).cl();
        (*(*cl).native()).host = f as *const ();
        if let Some(cont) = cont {
            (*(*cl).native()).host_cont = cont as *const ();
        }
    }
}
#[inline]
pub unsafe fn lua_pushcfunction(L: *mut lua_State, f: lua_CFunction) {
    unsafe { lua_pushcclosurek(L, f, std::ptr::null(), 0, None) }
}
#[inline]
pub unsafe fn lua_pushcfunctiond(L: *mut lua_State, f: lua_CFunction, debugname: *const c_char) {
    unsafe { lua_pushcclosurek(L, f, debugname, 0, None) }
}
#[inline]
pub unsafe fn lua_pushcclosure(L: *mut lua_State, f: lua_CFunction, nup: c_int) {
    unsafe { lua_pushcclosurek(L, f, std::ptr::null(), nup, None) }
}
#[inline]
pub unsafe fn lua_pushcclosured(
    L: *mut lua_State,
    f: lua_CFunction,
    debugname: *const c_char,
    nup: c_int,
) {
    unsafe { lua_pushcclosurek(L, f, debugname, nup, None) }
}
#[inline(always)]
pub unsafe fn lua_pushboolean(L: *mut lua_State, b: c_int) {
    unsafe { api::pushboolean(L, b != 0) }
}
#[inline]
pub unsafe fn lua_pushthread(L: *mut lua_State) -> c_int {
    unsafe { api::pushthread(L) as c_int }
}
#[inline(always)]
pub unsafe fn lua_pushlightuserdata(L: *mut lua_State, p: *mut c_void) {
    unsafe { api::pushlightuserdata(L, p, 0) }
}
#[inline]
pub unsafe fn lua_newuserdatatagged(L: *mut lua_State, sz: usize, tag: c_int) -> *mut c_void {
    unsafe { ok!(api::newuserdatatagged(L, sz, tag as u8)) }
}
#[inline]
pub unsafe fn lua_newuserdata(L: *mut lua_State, sz: usize) -> *mut c_void {
    unsafe { lua_newuserdatatagged(L, sz, 0) }
}
pub unsafe fn lua_newuserdatadtor(
    L: *mut lua_State,
    sz: usize,
    dtor: lua_Udestructor,
) -> *mut c_void {
    unsafe {
        let total =
            sz.next_multiple_of(align_of::<lua_Udestructor>()) + size_of::<lua_Udestructor>();
        unsafe fn run(_l: *mut lua_State, data: *mut c_void) {
            unsafe {
                let len = (*(data as *mut u8)
                    .sub(size_of::<asterune_luau_vm::object::Udata>())
                    .cast::<asterune_luau_vm::object::Udata>())
                .len as usize;
                let slot = (data as *mut u8).add(len - size_of::<lua_Udestructor>())
                    as *mut lua_Udestructor;
                (*slot)(data);
            }
        }
        let p = ok!(api::newuserdatadtor(L, total, run as UdataDtor));
        *((p as *mut u8).add(total - size_of::<lua_Udestructor>()) as *mut lua_Udestructor) = dtor;
        p
    }
}
#[inline]
pub unsafe fn lua_newuserdata_t<T>(L: *mut lua_State) -> *mut T {
    unsafe extern "C-unwind" fn destructor<T>(ud: *mut c_void) {
        unsafe { std::ptr::drop_in_place(ud as *mut T) }
    }
    unsafe { lua_newuserdatadtor(L, size_of::<T>(), destructor::<T>) as *mut T }
}
#[inline]
pub unsafe fn lua_setuserdatatag(L: *mut lua_State, idx: c_int, tag: c_int) {
    unsafe {
        let u = (*api::index2addr(L, idx)).u();
        (*u).tag = tag as u8;
        (*u).dtor = None;
    }
}
#[inline]
pub unsafe fn lua_newbuffer(L: *mut lua_State, sz: usize) -> *mut c_void {
    unsafe { ok!(api::newbuffer(L, sz)) as *mut c_void }
}

#[inline]
pub unsafe fn lua_gettable(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { ok!(api::gettable(L, idx)) }
}
#[inline]
pub unsafe fn lua_getfield(L: *mut lua_State, idx: c_int, k: *const c_char) -> c_int {
    unsafe { ok!(api::getfield(L, idx, text(k))) }
}
#[inline]
pub unsafe fn lua_rawgetfield(L: *mut lua_State, idx: c_int, k: *const c_char) -> c_int {
    unsafe { ok!(api::rawgetfield(L, idx, text(k))) }
}
#[inline]
pub unsafe fn lua_rawget(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::rawget(L, idx) }
}
#[inline]
pub unsafe fn lua_rawgeti(L: *mut lua_State, idx: c_int, n: lua_Integer) -> c_int {
    unsafe { api::rawgeti(L, idx, n) }
}
#[inline]
pub unsafe fn lua_createtable(L: *mut lua_State, narr: c_int, nrec: c_int) {
    unsafe { ok!(api::createtable(L, narr, nrec)) }
}
#[inline]
pub unsafe fn lua_clonetable(L: *mut lua_State, idx: c_int) {
    unsafe { ok!(api::clonetable(L, idx)) }
}
#[inline]
pub unsafe fn lua_newtable(L: *mut lua_State) {
    unsafe { lua_createtable(L, 0, 0) }
}
#[inline]
pub unsafe fn lua_setreadonly(L: *mut lua_State, idx: c_int, enabled: c_int) {
    unsafe { ok!(api::setreadonly(L, idx, enabled != 0)) }
}
#[inline]
pub unsafe fn lua_getreadonly(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::getreadonly(L, idx) as c_int }
}
#[inline]
pub unsafe fn lua_setsafeenv(L: *mut lua_State, idx: c_int, enabled: c_int) {
    unsafe { api::setsafeenv(L, idx, enabled != 0) }
}
#[inline]
pub unsafe fn lua_getmetatable(L: *mut lua_State, objindex: c_int) -> c_int {
    unsafe { api::getmetatable(L, objindex) as c_int }
}
#[inline]
pub unsafe fn lua_getmetatablepointer(L: *mut lua_State, objindex: c_int) -> *const c_void {
    unsafe {
        let o = api::index2addr(L, objindex);
        let mt = match (*o).tt {
            T_TABLE => (*(*o).h()).metatable,
            T_USERDATA => (*(*o).u()).metatable,
            _ => std::ptr::null_mut(),
        };
        mt as *const c_void
    }
}
#[inline]
pub unsafe fn lua_getfenv(L: *mut lua_State, idx: c_int) {
    unsafe { api::getfenv(L, idx) }
}
#[inline]
pub unsafe fn lua_settable(L: *mut lua_State, idx: c_int) {
    unsafe { ok!(api::settable(L, idx)) }
}
#[inline]
pub unsafe fn lua_setfield(L: *mut lua_State, idx: c_int, k: *const c_char) {
    unsafe { ok!(api::setfield(L, idx, text(k))) }
}
#[inline]
pub unsafe fn lua_rawset(L: *mut lua_State, idx: c_int) {
    unsafe { ok!(api::rawset(L, idx)) }
}
#[inline]
pub unsafe fn lua_rawseti(L: *mut lua_State, idx: c_int, n: lua_Integer) {
    unsafe { ok!(api::rawseti(L, idx, n)) }
}
#[inline]
pub unsafe fn lua_setmetatable(L: *mut lua_State, objindex: c_int) -> c_int {
    unsafe {
        ok!(api::setmetatable(L, objindex));
        1
    }
}
#[inline]
pub unsafe fn lua_setfenv(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { api::setfenv(L, idx) as c_int }
}
#[inline]
pub unsafe fn lua_geti(L: *mut lua_State, mut idx: c_int, n: lua_Integer) -> c_int {
    unsafe {
        idx = lua_absindex(L, idx);
        lua_pushinteger(L, n);
        lua_gettable(L, idx)
    }
}
#[inline]
pub unsafe fn lua_seti(L: *mut lua_State, mut idx: c_int, n: lua_Integer) {
    unsafe {
        idx = lua_absindex(L, idx);
        lua_pushinteger(L, n);
        lua_insert(L, -2);
        lua_settable(L, idx);
    }
}
#[inline]
pub unsafe fn lua_rawgetp(L: *mut lua_State, idx: c_int, p: *const c_void) -> c_int {
    unsafe {
        let abs = lua_absindex(L, idx);
        lua_pushlightuserdata(L, p as *mut c_void);
        lua_rawget(L, abs)
    }
}
#[inline]
pub unsafe fn lua_rawsetp(L: *mut lua_State, idx: c_int, p: *const c_void) {
    unsafe {
        let abs = lua_absindex(L, idx);
        lua_pushlightuserdata(L, p as *mut c_void);
        lua_insert(L, -2);
        lua_rawset(L, abs);
    }
}
#[inline]
pub unsafe fn lua_next(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { ok!(api::next(L, idx)) as c_int }
}
#[inline]
pub unsafe fn lua_rawiter(L: *mut lua_State, idx: c_int, iter: c_int) -> c_int {
    unsafe { api::rawiter(L, idx, iter) }
}
#[inline]
pub unsafe fn lua_concat(L: *mut lua_State, n: c_int) {
    unsafe { ok!(api::concat(L, n)) }
}
#[inline]
pub unsafe fn lua_cleartable(L: *mut lua_State, idx: c_int) {
    unsafe {
        let t = (*api::index2addr(L, idx)).h();
        if (*t).readonly & 1 != 0 {
            ldo::throw(debug::readonlyerror(L));
        }
        table::clear(t)
    }
}
#[inline]
pub unsafe fn lua_clonefunction(L: *mut lua_State, idx: c_int) {
    unsafe { ok!(api::clonefunction(L, idx)) }
}

#[inline]
pub unsafe fn luau_load(
    L: *mut lua_State,
    chunkname: *const c_char,
    data: *const c_char,
    size: usize,
    env: c_int,
) -> c_int {
    unsafe {
        let name = text(chunkname);
        let bytes = std::slice::from_raw_parts(data as *const u8, size);
        load::load(L, name, bytes, env)
    }
}
#[inline]
pub unsafe fn lua_call(L: *mut lua_State, nargs: c_int, nresults: c_int) {
    unsafe { ok!(api::call(L, nargs, nresults)) }
}
#[inline]
pub unsafe fn lua_pcall(L: *mut lua_State, nargs: c_int, nresults: c_int, errfunc: c_int) -> c_int {
    unsafe { api::pcall(L, nargs, nresults, errfunc) as c_int }
}
#[inline]
pub unsafe fn lua_callyieldable(L: *mut lua_State, nargs: c_int, nresults: c_int) -> c_int {
    unsafe { ok!(api::callyieldable(L, nargs, nresults)) }
}
#[inline]
pub unsafe fn lua_pcallyieldable(
    L: *mut lua_State,
    nargs: c_int,
    nresults: c_int,
    errfunc: c_int,
) -> c_int {
    unsafe { ok!(ldo::pcallyieldable(L, nargs, nresults, errfunc)) }
}
#[inline]
pub unsafe fn lua_yield(L: *mut lua_State, nresults: c_int) -> c_int {
    unsafe { ok!(ldo::yield_(L, nresults)) }
}
#[inline]
pub unsafe fn lua_break(L: *mut lua_State) -> c_int {
    unsafe { ok!(ldo::break_(L)) }
}
#[inline]
pub unsafe fn lua_resume_(L: *mut lua_State, from: *mut lua_State, narg: c_int) -> c_int {
    unsafe { ldo::resume(L, from, narg) as c_int }
}
pub unsafe fn lua_resume(
    L: *mut lua_State,
    from: *mut lua_State,
    narg: c_int,
    nres: *mut c_int,
) -> c_int {
    unsafe {
        let ret = lua_resume_(L, from, narg);
        if (ret == LUA_OK || ret == LUA_YIELD) && !nres.is_null() {
            *nres = lua_gettop(L);
        }
        ret
    }
}
#[inline]
pub unsafe fn lua_resumeerror(L: *mut lua_State, from: *mut lua_State) -> c_int {
    unsafe { ldo::resumeerror(L, from) as c_int }
}
#[inline]
pub unsafe fn lua_status(L: *mut lua_State) -> c_int {
    unsafe { api::status(L) as c_int }
}
#[inline]
pub unsafe fn lua_isyieldable(L: *mut lua_State) -> c_int {
    unsafe { api::isyieldable(L) as c_int }
}
#[inline]
pub unsafe fn lua_gc(L: *mut lua_State, what: c_int, data: c_int) -> c_int {
    unsafe { api::gc(L, what, data) }
}
#[inline]
pub unsafe fn lua_error(L: *mut lua_State) -> ! {
    let _ = L;
    ldo::throw(Status::Run)
}
#[inline]
pub unsafe fn lua_ref(L: *mut lua_State, idx: c_int) -> c_int {
    unsafe { ok!(api::ref_(L, idx)) }
}
#[inline]
pub unsafe fn lua_unref(L: *mut lua_State, r: c_int) {
    unsafe { api::unref(L, r) }
}
#[inline]
pub unsafe fn lua_getref(L: *mut lua_State, r: c_int) -> c_int {
    unsafe { api::getref(L, r) }
}
#[inline]
pub unsafe fn luaL_ref(L: *mut lua_State, t: c_int) -> c_int {
    unsafe {
        debug_assert_eq!(t, LUA_REGISTRYINDEX);
        let _ = t;
        let r = lua_ref(L, -1);
        lua_pop(L, 1);
        r
    }
}
#[inline]
pub unsafe fn luaL_unref(L: *mut lua_State, t: c_int, r: c_int) {
    unsafe {
        debug_assert_eq!(t, LUA_REGISTRYINDEX);
        let _ = t;
        lua_unref(L, r)
    }
}

fn c_name(name: &'static str) -> *const c_char {
    thread_local! {
        static NAMES: RefCell<HashMap<*const u8, CString>> = RefCell::new(HashMap::new());
    }
    NAMES.with(|n| {
        n.borrow_mut()
            .entry(name.as_ptr())
            .or_insert_with(|| CString::new(name).unwrap_or_default())
            .as_ptr()
    })
}

pub unsafe fn lua_getinfo(
    L: *mut lua_State,
    level: c_int,
    what: *const c_char,
    ar: *mut lua_Debug,
) -> c_int {
    unsafe {
        let mut cl: *mut Closure = std::ptr::null_mut();
        let mut ci: *const asterune_luau_vm::object::CallInfo = std::ptr::null();
        if level < 0 {
            if (-level as isize) > (*L).top.offset_from((*L).base) {
                return 0;
            }
            let func = (*L).top.offset(level as isize);
            if (*func).tt != T_FUNCTION {
                return 0;
            }
            cl = (*func).cl();
        } else if level < debug::stackdepth(L) {
            let c = (*L).ci.sub(level as usize);
            ci = c;
            cl = (*(*c).func).cl();
        }
        if cl.is_null() {
            return 0;
        }
        let what = text(what);
        let info = debug::getinfo_closure(cl, ci, what);
        for c in what.chars() {
            match c {
                's' => {
                    (*ar).what = if (*cl).is_c != 0 {
                        c"C".as_ptr()
                    } else {
                        c"Lua".as_ptr()
                    };
                    if (*cl).is_c != 0 {
                        (*ar).source = c"=[C]".as_ptr();
                    } else {
                        let p = if !ci.is_null() && !(*ci).p.is_null() {
                            (*ci).p
                        } else {
                            (*cl).p
                        };
                        (*ar).source = if (*p).source.is_null() {
                            c"=?".as_ptr()
                        } else {
                            (*(*p).source).data() as *const c_char
                        };
                    }
                    let bytes = info.short_src.as_bytes();
                    let n = bytes.len().min((*ar).ssbuf.len() - 1);
                    for (i, &b) in bytes[..n].iter().enumerate() {
                        (*ar).ssbuf[i] = b as c_char;
                    }
                    (*ar).ssbuf[n] = 0;
                    (*ar).short_src = (*ar).ssbuf.as_ptr();
                    (*ar).linedefined = info.linedefined;
                }
                'l' => (*ar).currentline = info.currentline,
                'u' => (*ar).nupvals = info.nupvals,
                'a' => {
                    (*ar).nparams = info.nparams;
                    (*ar).isvararg = info.isvararg as c_char;
                }
                'n' => {
                    (*ar).name = if (*cl).is_c != 0 {
                        let debugname: &'static str = (*(*cl).native()).debugname;
                        if debugname.is_empty() {
                            std::ptr::null()
                        } else {
                            c_name(debugname)
                        }
                    } else if (*(*cl).p).debugname.is_null() {
                        std::ptr::null()
                    } else {
                        (*(*(*cl).p).debugname).data() as *const c_char
                    };
                }
                _ => {}
            }
        }
        if what.contains('f') {
            *(*L).top = Value::closure(cl);
            (*L).top = (*L).top.add(1);
        }
        1
    }
}
#[inline]
pub unsafe fn lua_stackdepth(L: *mut lua_State) -> c_int {
    unsafe { debug::stackdepth(L) }
}
#[inline]
pub unsafe fn lua_getargument(L: *mut lua_State, level: c_int, n: c_int) -> c_int {
    unsafe { debug::getargument(L, level, n) as c_int }
}
#[inline]
pub unsafe fn lua_getlocal(L: *mut lua_State, level: c_int, n: c_int) -> *const c_char {
    unsafe {
        debug::getlocal(L, level, n).map_or(std::ptr::null(), |s| (*s).data() as *const c_char)
    }
}
#[inline]
pub unsafe fn lua_setlocal(L: *mut lua_State, level: c_int, n: c_int) -> *const c_char {
    unsafe {
        debug::setlocal(L, level, n).map_or(std::ptr::null(), |s| (*s).data() as *const c_char)
    }
}
pub unsafe fn lua_getupvalue(L: *mut lua_State, funcindex: c_int, n: c_int) -> *const c_char {
    unsafe {
        let f = api::index2addr(L, funcindex);
        if (*f).tt != T_FUNCTION {
            return std::ptr::null();
        }
        match debug::upvalue_slot((*f).cl(), n) {
            Some((slot, name)) => {
                *(*L).top = *slot;
                (*L).top = (*L).top.add(1);
                if name.is_null() {
                    c"".as_ptr()
                } else {
                    (*name).data() as *const c_char
                }
            }
            None => std::ptr::null(),
        }
    }
}
pub unsafe fn lua_setupvalue(L: *mut lua_State, funcindex: c_int, n: c_int) -> *const c_char {
    unsafe {
        let f = api::index2addr(L, funcindex);
        if (*f).tt != T_FUNCTION {
            return std::ptr::null();
        }
        match debug::upvalue_slot((*f).cl(), n) {
            Some((slot, name)) => {
                (*L).top = (*L).top.sub(1);
                *slot = *(*L).top;
                gc::barrier(L, (*f).cl(), (*L).top);
                if name.is_null() {
                    c"".as_ptr()
                } else {
                    (*name).data() as *const c_char
                }
            }
            None => std::ptr::null(),
        }
    }
}
#[inline]
pub unsafe fn lua_singlestep(L: *mut lua_State, enabled: c_int) {
    unsafe { (*L).singlestep = enabled != 0 }
}
#[inline]
pub unsafe fn lua_breakpoint(
    L: *mut lua_State,
    funcindex: c_int,
    line: c_int,
    enabled: c_int,
) -> c_int {
    unsafe { debug::breakpoint(L, (*api::index2addr(L, funcindex)).cl(), line, enabled != 0) }
}
pub unsafe fn lua_getcoverage(
    L: *mut lua_State,
    funcindex: c_int,
    context: *mut c_void,
    callback: lua_Coverage,
) {
    unsafe {
        debug::getcoverage(
            (*api::index2addr(L, funcindex)).cl(),
            &mut |name, linedefined, depth, hits| {
                let name = name.map_or(std::ptr::null(), |s| s.data() as *const c_char);
                callback(context, name, linedefined, depth, hits.as_ptr(), hits.len());
            },
        );
    }
}
#[inline]
pub unsafe fn lua_debugtrace(L: *mut lua_State) -> *const c_char {
    thread_local! {
        static TRACE: RefCell<CString> = RefCell::new(CString::default());
    }
    unsafe {
        let trace = CString::new(debug::debugtrace(L)).unwrap_or_default();
        TRACE.with(|t| {
            *t.borrow_mut() = trace;
            t.borrow().as_ptr()
        })
    }
}
#[inline]
pub unsafe fn lua_callbacks(L: *mut lua_State) -> *mut lua_Callbacks {
    unsafe {
        if (*(*L).global).cb.interrupt.is_none() {
            (*(*L).global).interrupt_countdown = 0;
        }
        &mut (*(*L).global).cb
    }
}
#[inline]
pub unsafe fn lua_callbacks_userdata(L: *mut lua_State) -> *mut c_void {
    unsafe { (*(*L).global).cb.userdata }
}
#[inline]
pub unsafe fn lua_gcsetidle(L: *mut lua_State, idle: bool) {
    unsafe { (*(*L).global).gc.idle = idle }
}
#[inline]
pub unsafe fn lua_gcframe(L: *mut lua_State) -> c_int {
    unsafe { asterune_luau_vm::gc::frame_boundary(L) as c_int }
}
#[inline]
pub unsafe fn lua_getinterruptstride(L: *mut lua_State) -> c_int {
    unsafe { (*(*L).global).interrupt_stride }
}
#[inline]
pub unsafe fn lua_setinterruptstride(L: *mut lua_State, stride: c_int) {
    unsafe {
        (*(*L).global).interrupt_stride = stride.max(1);
        (*(*L).global).interrupt_countdown = 0;
    }
}

#[inline]
pub unsafe fn luaL_checkstack(L: *mut lua_State, sz: c_int, msg: *const c_char) {
    unsafe { ok!(api::checkstack_msg(L, sz, text(msg))) }
}
#[inline]
pub unsafe fn luaL_getmetafield(L: *mut lua_State, obj: c_int, e: *const c_char) -> c_int {
    unsafe {
        if ok!(api::getmetafield(L, obj, text(e))) {
            lua_type(L, -1)
        } else {
            LUA_TNIL
        }
    }
}
#[inline]
pub unsafe fn luaL_callmeta(L: *mut lua_State, obj: c_int, e: *const c_char) -> c_int {
    unsafe { ok!(api::callmeta(L, obj, text(e))) as c_int }
}
pub unsafe fn luaL_len(L: *mut lua_State, idx: c_int) -> lua_Integer {
    unsafe {
        let abs = lua_absindex(L, idx);
        if lua_type(L, abs) == LUA_TSTRING
            || lua_type(L, abs) == LUA_TTABLE && !has_len_meta(L, abs)
        {
            return lua_rawlen(L, abs) as lua_Integer;
        }
        lua_pushnil(L);
        let slot = (*L).top.sub(1);
        ok!(vm::dolen(L, slot, api::index2addr(L, abs)));
        let n = lua_tointeger(L, -1);
        lua_pop(L, 1);
        n
    }
}
unsafe fn has_len_meta(L: *mut lua_State, idx: c_int) -> bool {
    unsafe {
        if luaL_getmetafield(L, idx, c"__len".as_ptr()) != LUA_TNIL {
            lua_pop(L, 1);
            return true;
        }
        false
    }
}
unsafe fn findfield(L: *mut lua_State, objidx: c_int, level: c_int) -> bool {
    unsafe {
        if level == 0 || lua_istable(L, -1) == 0 {
            return false;
        }
        lua_pushnil(L);
        while lua_next(L, -2) != 0 {
            if lua_type(L, -2) == LUA_TSTRING {
                if lua_rawequal(L, objidx, -1) != 0 {
                    lua_pop(L, 1);
                    return true;
                } else if findfield(L, objidx, level - 1) {
                    lua_remove(L, -2);
                    lua_pushliteral(L, ".");
                    lua_insert(L, -2);
                    lua_concat(L, 3);
                    return true;
                }
            }
            lua_pop(L, 1);
        }
        false
    }
}

unsafe fn pushglobalfuncname(L: *mut lua_State, level: c_int, ar: *mut lua_Debug) -> bool {
    unsafe {
        let top = lua_gettop(L);
        lua_getinfo(L, level, c"f".as_ptr(), ar);
        lua_pushvalue(L, LUA_GLOBALSINDEX);
        if findfield(L, top + 1, 2) {
            lua_copy(L, -1, top + 1);
            lua_settop(L, top + 1);
            return true;
        }
        lua_settop(L, top);
        false
    }
}

unsafe fn pushfuncname(L: *mut lua_State, L1: *mut lua_State, level: c_int, ar: *mut lua_Debug) {
    unsafe {
        if L == L1 && pushglobalfuncname(L, level, ar) {
            let name = lua_tostring(L, -1);
            let msg = format!("function '{}'", text(name));
            lua_pop(L, 1);
            lua_pushliteral_owned(L, &msg);
        } else if !(*ar).name.is_null() {
            lua_pushliteral_owned(L, &format!("function '{}'", text((*ar).name)));
        } else if *(*ar).what == b'm' as c_char {
            lua_pushliteral(L, "main chunk");
        } else if *(*ar).what == b'C' as c_char {
            lua_pushliteral(L, "?");
        } else {
            lua_pushliteral_owned(
                L,
                &format!("function <{}:{}>", text((*ar).short_src), (*ar).linedefined),
            );
        }
    }
}

pub unsafe fn luaL_traceback(
    L: *mut lua_State,
    L1: *mut lua_State,
    msg: *const c_char,
    mut level: c_int,
) {
    unsafe {
        const LEVELS1: c_int = 12;
        const LEVELS2: c_int = 10;
        let mut ar: lua_Debug = std::mem::zeroed();
        let top = lua_gettop(L);
        let numlevels = lua_stackdepth(L);
        let mark = if numlevels > LEVELS1 + LEVELS2 {
            LEVELS1
        } else {
            0
        };
        if !msg.is_null() {
            lua_pushliteral_owned(
                L,
                &format!(
                    "{}\n",
                    String::from_utf8_lossy(CStr::from_ptr(msg).to_bytes())
                ),
            );
        }
        lua_pushliteral(L, "stack traceback:");
        while lua_getinfo(L1, level, c"".as_ptr(), &mut ar) != 0 {
            if level + 1 == mark {
                lua_pushliteral(L, "\n\t...");
                level = numlevels - LEVELS2;
            } else {
                lua_getinfo(L1, level, c"sln".as_ptr(), &mut ar);
                lua_pushliteral_owned(L, &format!("\n\t{}:", text(ar.short_src)));
                if ar.currentline > 0 {
                    lua_pushliteral_owned(L, &format!("{}:", ar.currentline));
                }
                lua_pushliteral(L, " in ");
                pushfuncname(L, L1, level, &mut ar);
                lua_concat(L, lua_gettop(L) - top);
            }
            level += 1;
        }
        lua_concat(L, lua_gettop(L) - top);
    }
}
#[inline]
pub unsafe fn luaL_tolstring(L: *mut lua_State, idx: c_int, len: *mut usize) -> *const c_char {
    unsafe {
        let s = ok!(api::tolstring_meta(L, idx));
        if !len.is_null() {
            *len = (*s).len as usize;
        }
        (*s).data() as *const c_char
    }
}
#[inline]
pub unsafe fn luaL_typename(L: *mut lua_State, idx: c_int) -> *const c_char {
    unsafe { lua_typename(L, lua_type(L, idx)) }
}
#[inline]
pub unsafe fn luaL_error(L: *mut lua_State, msg: &str) -> ! {
    unsafe { ldo::throw(api::error_msg(L, msg)) }
}
#[inline]
pub unsafe fn luaL_optinteger(L: *mut lua_State, narg: c_int, def: lua_Integer) -> lua_Integer {
    unsafe { ok!(api::optinteger(L, narg, def)) }
}
#[inline]
pub unsafe fn luaL_checknumber(L: *mut lua_State, narg: c_int) -> lua_Number {
    unsafe { ok!(api::checknumber(L, narg)) }
}
#[inline]
pub unsafe fn luaL_checkinteger(L: *mut lua_State, narg: c_int) -> lua_Integer {
    unsafe { ok!(api::checkinteger(L, narg)) }
}
#[inline]
pub unsafe fn luaL_optstring(L: *mut lua_State, narg: c_int, def: *const c_char) -> *const c_char {
    unsafe {
        if lua_type(L, narg) <= LUA_TNIL {
            return def;
        }
        let s = ok!(api::checkstring_obj(L, narg));
        (*s).data() as *const c_char
    }
}
#[inline]
pub unsafe fn luaL_sandbox(L: *mut lua_State, enabled: c_int) {
    unsafe {
        if enabled != 0 {
            ok!(stdlib::sandbox(L));
        } else {
            lua_pushvalue(L, LUA_GLOBALSINDEX);
            lua_setreadonly(L, -1, 0);
            lua_pop(L, 1);
        }
    }
}
#[inline]
pub unsafe fn luaL_sandboxthread(L: *mut lua_State) {
    unsafe { ok!(stdlib::sandboxthread(L)) }
}
pub unsafe fn luaL_getsubtable(L: *mut lua_State, idx: c_int, fname: *const c_char) -> c_int {
    unsafe {
        let abs = lua_absindex(L, idx);
        lua_pushstring(L, fname);
        if lua_gettable(L, abs) == LUA_TTABLE {
            return 1;
        }
        lua_pop(L, 1);
        lua_newtable(L);
        lua_pushstring(L, fname);
        lua_pushvalue(L, -2);
        lua_settable(L, abs);
        0
    }
}

#[inline]
pub unsafe fn lua_setglobal(L: *mut lua_State, var: *const c_char) {
    unsafe { lua_setfield(L, LUA_GLOBALSINDEX, var) }
}
#[inline]
pub unsafe fn lua_getglobal(L: *mut lua_State, var: *const c_char) -> c_int {
    unsafe { lua_getfield(L, LUA_GLOBALSINDEX, var) }
}

const USERVALUES: &CStr = c"__luau_uservalues";

#[inline]
pub unsafe fn lua_getuservalue(L: *mut lua_State, mut idx: c_int) -> c_int {
    unsafe {
        luaL_checkstack(L, 2, c"not enough stack slots available".as_ptr());
        idx = lua_absindex(L, idx);
        if lua_rawgetfield(L, LUA_REGISTRYINDEX, USERVALUES.as_ptr()) != LUA_TTABLE {
            return LUA_TNIL;
        }
        lua_pushvalue(L, idx);
        lua_rawget(L, -2);
        lua_remove(L, -2);
        lua_type(L, -1)
    }
}
pub unsafe fn lua_setuservalue(L: *mut lua_State, mut idx: c_int) {
    unsafe {
        luaL_checkstack(L, 4, c"not enough stack slots available".as_ptr());
        idx = lua_absindex(L, idx);
        if lua_rawgetfield(L, LUA_REGISTRYINDEX, USERVALUES.as_ptr()) != LUA_TTABLE {
            lua_pop(L, 1);
            lua_createtable(L, 0, 2);
            lua_createtable(L, 0, 1);
            lua_pushliteral(L, "k");
            lua_setfield(L, -2, c"__mode".as_ptr());
            lua_setmetatable(L, -2);
            lua_pushvalue(L, -1);
            ok!(api::rawsetfield(
                L,
                LUA_REGISTRYINDEX,
                text(USERVALUES.as_ptr())
            ));
        }
        lua_pushvalue(L, idx);
        lua_pushvalue(L, -3);
        lua_rawset(L, -3);
        lua_pop(L, 2);
    }
}

pub unsafe fn luaL_loadbufferenv(
    L: *mut lua_State,
    data: *const c_char,
    size: usize,
    name: *const c_char,
    mode: *const c_char,
    env: c_int,
) -> c_int {
    unsafe {
        let bytes: &[u8] = if size == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(data as *const u8, size)
        };
        let is_text = size == 0 || bytes[0] >= b'\t';
        if !mode.is_null() {
            let modes = CStr::from_ptr(mode).to_bytes();
            if !is_text && !modes.contains(&b'b') {
                lua_pushliteral_owned(
                    L,
                    &format!("attempt to load a binary chunk (mode is '{}')", text(mode)),
                );
                return LUA_ERRSYNTAX;
            } else if is_text && !modes.contains(&b't') {
                lua_pushliteral_owned(
                    L,
                    &format!("attempt to load a text chunk (mode is '{}')", text(mode)),
                );
                return LUA_ERRSYNTAX;
            }
        }
        let status = if is_text {
            let bytecode = asterune_luau_vm::compiler::compile(bytes, &Default::default());
            load::load(L, text(name), &bytecode, env)
        } else {
            load::load(L, text(name), bytes, env)
        };
        if status != 0 { LUA_ERRSYNTAX } else { LUA_OK }
    }
}
unsafe fn lua_pushliteral_owned(L: *mut lua_State, s: &str) {
    unsafe { ok!(api::pushlstring(L, s.as_bytes())) }
}
#[inline]
pub unsafe fn luaL_loadbuffer(
    L: *mut lua_State,
    data: *const c_char,
    size: usize,
    name: *const c_char,
) -> c_int {
    unsafe { luaL_loadbufferenv(L, data, size, name, std::ptr::null(), 0) }
}

macro_rules! luaopen {
    ($($name:ident => $module:ident,)*) => {
        $(
            pub unsafe extern "C-unwind" fn $name(L: *mut lua_State) -> c_int {
                unsafe {
                    ok!(stdlib::$module::open(L));
                    lua_settop(L, 0);
                    if stringify!($module) == "base" {
                        lua_pushvalue(L, LUA_GLOBALSINDEX);
                    } else {
                        ok!(api::getfield(L, LUA_GLOBALSINDEX, stringify!($module)));
                    }
                    1
                }
            }
        )*
    };
}
luaopen! {
    luaopen_base => base,
    luaopen_coroutine => coroutine,
    luaopen_table => table,
    luaopen_os => os,
    luaopen_string => string,
    luaopen_math => math,
    luaopen_debug => debug,
    luaopen_utf8 => utf8,
    luaopen_bit32 => bit32,
    luaopen_buffer => buffer,
    luaopen_vector => vector,
    luaopen_integer => integer,
}

pub unsafe fn luaL_requiref(
    L: *mut lua_State,
    modname: *const c_char,
    openf: lua_CFunction,
    glb: c_int,
) {
    unsafe {
        luaL_checkstack(L, 3, c"not enough stack slots available".as_ptr());
        luaL_getsubtable(L, LUA_REGISTRYINDEX, c"_LOADED".as_ptr());
        if lua_getfield(L, -1, modname) == LUA_TNIL {
            lua_pop(L, 1);
            lua_pushcfunction(L, openf);
            lua_pushstring(L, modname);
            lua_call(L, 1, 1);
            lua_pushvalue(L, -1);
            lua_setfield(L, -3, modname);
        }
        if glb != 0 {
            lua_pushvalue(L, -1);
            lua_setglobal(L, modname);
        } else {
            lua_pushnil(L);
            lua_setglobal(L, modname);
        }
        lua_replace(L, -2);
    }
}

#[inline]
pub unsafe fn luau_codegen_supported() -> c_int {
    0
}
#[inline]
pub unsafe fn luau_codegen_compile(_L: *mut lua_State, _idx: c_int) {}
