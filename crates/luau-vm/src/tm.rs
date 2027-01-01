use std::ptr::null;

use crate::VResult;
use crate::gc;
use crate::object::*;
use crate::state::{Global, State};
use crate::table;
use crate::value::*;

pub type TMS = u8;

pub const TM_INDEX: TMS = 0;
pub const TM_NEWINDEX: TMS = 1;
pub const TM_MODE: TMS = 2;
pub const TM_NAMECALL: TMS = 3;
pub const TM_CALL: TMS = 4;
pub const TM_ITER: TMS = 5;
pub const TM_LEN: TMS = 6;
pub const TM_EQ: TMS = 7;
pub const TM_ADD: TMS = 8;
pub const TM_SUB: TMS = 9;
pub const TM_MUL: TMS = 10;
pub const TM_DIV: TMS = 11;
pub const TM_IDIV: TMS = 12;
pub const TM_MOD: TMS = 13;
pub const TM_POW: TMS = 14;
pub const TM_UNM: TMS = 15;
pub const TM_LT: TMS = 16;
pub const TM_LE: TMS = 17;
pub const TM_CONCAT: TMS = 18;
pub const TM_TYPE: TMS = 19;
pub const TM_METATABLE: TMS = 20;
pub const TM_N: usize = 21;

pub const EVENT_NAMES: [&str; TM_N] = [
    "__index",
    "__newindex",
    "__mode",
    "__namecall",
    "__call",
    "__iter",
    "__len",
    "__eq",
    "__add",
    "__sub",
    "__mul",
    "__div",
    "__idiv",
    "__mod",
    "__pow",
    "__unm",
    "__lt",
    "__le",
    "__concat",
    "__type",
    "__metatable",
];

pub unsafe fn init(l: *mut State) -> VResult<()> {
    unsafe {
        let g = (*l).global;
        for (i, name) in TYPE_NAMES.iter().enumerate() {
            let s = crate::string::new_str(l, name)?;
            gc::fix(s as *mut GcHeader);
            (*g).ttname[i] = s;
        }
        for (i, name) in EVENT_NAMES.iter().enumerate() {
            let s = crate::string::new_str(l, name)?;
            gc::fix(s as *mut GcHeader);
            (*g).tmname[i] = s;
        }
        Ok(())
    }
}

#[inline]
pub unsafe fn gettm(events: *mut Table, event: TMS, ename: *mut LString) -> *const Value {
    unsafe {
        let tm = table::getstr(events, ename);
        if (*tm).is_nil() {
            (*events).tmcache |= 1u8 << event;
            null()
        } else {
            tm
        }
    }
}

#[inline(always)]
pub unsafe fn getmetacache(t: *const Table, event: TMS) -> *const Value {
    unsafe { (*t).array.sub(1 + event as usize) }
}

#[inline(always)]
pub unsafe fn fasttm_g(g: *mut Global, et: *mut Table, event: TMS) -> *const Value {
    unsafe {
        if et.is_null() || (*et).tmcache & (1u8 << event) != 0 {
            return null();
        }
        if (*et).readonly & 2 != 0 {
            return getmetacache(et, event);
        }
        gettm(et, event, (*g).tmname[event as usize])
    }
}

#[inline(always)]
pub unsafe fn fasttm(l: *mut State, et: *mut Table, event: TMS) -> *const Value {
    unsafe { fasttm_g((*l).global, et, event) }
}

#[inline(always)]
pub unsafe fn fastnotm(et: *mut Table, event: TMS) -> bool {
    unsafe { et.is_null() || (*et).tmcache & (1u8 << event) != 0 }
}

#[inline]
pub unsafe fn getmetatable(l: *mut State, o: *const Value) -> *mut Table {
    unsafe {
        match (*o).tt {
            T_TABLE => (*(*o).h()).metatable,
            T_USERDATA => (*(*o).u()).metatable,
            tt => (*(*l).global).mt[tt as usize],
        }
    }
}

/// `luaT_gettmbyobj`: the metamethod for `event` of any value (never null).
pub unsafe fn gettmbyobj(l: *mut State, o: *const Value, event: TMS) -> *const Value {
    unsafe {
        let mt = getmetatable(l, o);
        if mt.is_null() {
            return table::nilobject();
        }
        if (*mt).readonly & 2 != 0 {
            return getmetacache(mt, event);
        }
        table::getstr(mt, (*(*l).global).tmname[event as usize])
    }
}

pub unsafe fn objtypenamestr(l: *mut State, o: *const Value) -> *mut LString {
    unsafe {
        let g = (*l).global;
        if (*o).tt == T_USERDATA
            && (*(*o).u()).tag != UTAG_PROXY
            && !(*(*o).u()).metatable.is_null()
        {
            let t = table::getstr((*(*o).u()).metatable, (*g).tmname[TM_TYPE as usize]);
            if (*t).tt == T_STRING {
                return (*t).ts();
            }
            return (*g).ttname[(*o).tt as usize];
        }
        if (*o).tt == T_LIGHTUSERDATA {
            let tag = (*o).light_tag();
            if (tag as usize) < LUTAG_LIMIT {
                let name = (*g).lightuserdataname[tag as usize];
                if !name.is_null() {
                    return name;
                }
            }
        }
        let mt = (*g).mt[(*o).tt as usize];
        if !mt.is_null() {
            let t = table::getstr(mt, (*g).tmname[TM_TYPE as usize]);
            if (*t).tt == T_STRING {
                return (*t).ts();
            }
        }
        (*g).ttname[(*o).tt as usize]
    }
}

pub unsafe fn objtypename(l: *mut State, o: *const Value) -> String {
    unsafe { (*objtypenamestr(l, o)).as_str_lossy().into_owned() }
}

pub const UTAG_PROXY: u8 = (UTAG_LIMIT + 1) as u8;
