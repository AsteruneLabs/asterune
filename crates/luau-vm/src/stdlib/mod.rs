pub mod base;
pub mod bit32;
pub mod buffer;
pub mod coroutine;
pub mod debug;
pub mod integer;
pub mod math;
pub mod os;
pub mod string;
pub mod table;
pub mod utf8;
pub mod vector;

use crate::VResult;
use crate::api::*;
use crate::state::State;

pub unsafe fn openlibs(l: *mut State) -> VResult<()> {
    unsafe {
        base::open(l)?;
        coroutine::open(l)?;
        table::open(l)?;
        os::open(l)?;
        string::open(l)?;
        math::open(l)?;
        debug::open(l)?;
        utf8::open(l)?;
        bit32::open(l)?;
        buffer::open(l)?;
        vector::open(l)?;
        integer::open(l)?;
        settop(l, 0);
        Ok(())
    }
}

pub unsafe fn sandbox(l: *mut State) -> VResult<()> {
    unsafe {
        pushnil(l);
        while next(l, LUA_GLOBALSINDEX)? {
            if type_(l, -1) == crate::value::T_TABLE as i32 {
                setreadonly(l, -1, true)?;
            }
            pop(l, 1);
        }
        pushstring(l, "")?;
        if getmetatable(l, -1) {
            setreadonly(l, -1, true)?;
            pop(l, 2);
        } else {
            pop(l, 1);
        }
        pushvector(l, 0.0, 0.0, 0.0);
        if getmetatable(l, -1) {
            setreadonly(l, -1, true)?;
            pop(l, 2);
        } else {
            pop(l, 1);
        }
        setreadonly(l, LUA_GLOBALSINDEX, true)?;
        setsafeenv(l, LUA_GLOBALSINDEX, true);
        Ok(())
    }
}

pub unsafe fn sandboxthread(l: *mut State) -> VResult<()> {
    unsafe {
        newtable(l)?;
        newtable(l)?;
        pushvalue(l, LUA_GLOBALSINDEX);
        setfield(l, -2, "__index")?;
        setreadonly(l, -1, true)?;
        setmetatable(l, -2)?;
        replace(l, LUA_GLOBALSINDEX);
        setsafeenv(l, LUA_GLOBALSINDEX, true);
        Ok(())
    }
}
