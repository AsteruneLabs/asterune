use std::io::Write;

use crate::VResult;
use crate::api::*;
use crate::ldo;
use crate::num;
use crate::state::{LUA_MULTRET, State};
use crate::value::*;

unsafe fn print(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut out = Vec::new();
        for i in 1..=n {
            let s = tolstring_meta(l, i)?;
            if i > 1 {
                out.push(b'\t');
            }
            out.extend_from_slice((*s).as_bytes());
            pop(l, 1);
        }
        out.push(b'\n');
        if let Some(hook) = &(*(*l).global).print {
            hook(&out);
        } else {
            let _ = std::io::stdout().write_all(&out);
        }
        Ok(0)
    }
}

unsafe fn tonumber(l: *mut State) -> VResult<i32> {
    unsafe {
        let base = optinteger(l, 2, 10)?;
        if base == 10 {
            if let Some(n) = tonumberx(l, 1) {
                pushnumber(l, n);
                return Ok(1);
            }
            checkany(l, 1)?;
        } else {
            let s1 = checklstring(l, 1)?.to_vec();
            if !(2..=36).contains(&base) {
                return Err(argerror(l, 2, "base out of range"));
            }
            let (n, used) = num::strtoul(&s1, base as u32);
            if used > 0 {
                let mut end = used;
                while end < s1.len()
                    && matches!(s1[end], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
                {
                    end += 1;
                }
                if end == s1.len() {
                    pushnumber(l, n as f64);
                    return Ok(1);
                }
            }
        }
        pushnil(l);
        Ok(1)
    }
}

unsafe fn error(l: *mut State) -> VResult<i32> {
    unsafe {
        let level = optinteger(l, 2, 1)?;
        settop(l, 1);
        if isstring(l, 1) && level > 0 {
            let w = where_(l, level);
            pushstring(l, &w)?;
            pushvalue(l, 1);
            concat(l, 2)?;
        }
        Err(crate::Status::Run)
    }
}

unsafe fn getmetatable_(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        if !getmetatable(l, 1) {
            pushnil(l);
            return Ok(1);
        }
        getmetafield(l, 1, "__metatable")?;
        Ok(1)
    }
}

unsafe fn setmetatable_(l: *mut State) -> VResult<i32> {
    unsafe {
        let t = type_(l, 2);
        checktype(l, 1, T_TABLE)?;
        if !(t == T_NIL as i32 || t == T_TABLE as i32) {
            return Err(typeerror(l, 2, "nil or table"));
        }
        if getmetafield(l, 1, "__metatable")? {
            return Err(error_msg(l, "cannot change a protected metatable"));
        }
        settop(l, 2);
        setmetatable(l, 1)?;
        Ok(1)
    }
}

unsafe fn getfunc(l: *mut State, opt: bool) -> VResult<()> {
    unsafe {
        if type_(l, 1) == T_FUNCTION as i32 {
            pushvalue(l, 1);
        } else {
            let level = if opt {
                optinteger(l, 1, 1)?
            } else {
                checkinteger(l, 1)?
            };
            if level < 0 {
                return Err(argerror(l, 1, "level must be non-negative"));
            }
            match crate::debug::getinfo(l, level, "f") {
                Some((_, cl)) => push(l, Value::closure(cl)),
                None => return Err(argerror(l, 1, "invalid level")),
            }
        }
        Ok(())
    }
}

unsafe fn getfenv_(l: *mut State) -> VResult<i32> {
    unsafe {
        getfunc(l, true)?;
        if iscfunction(l, -1) {
            pushvalue(l, LUA_GLOBALSINDEX);
        } else {
            getfenv(l, -1);
        }
        setsafeenv(l, -1, false);
        Ok(1)
    }
}

unsafe fn setfenv_(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 2, T_TABLE)?;
        getfunc(l, false)?;
        pushvalue(l, 2);
        setsafeenv(l, -1, false);
        if isnumber(l, 1) && crate::api::tonumber(l, 1) == 0.0 {
            pushthread(l);
            insert(l, -2);
            setfenv(l, -2);
            return Ok(0);
        } else if iscfunction(l, -2) || !setfenv(l, -2) {
            return Err(error_msg(
                l,
                "'setfenv' cannot change environment of given object",
            ));
        }
        Ok(1)
    }
}

unsafe fn rawequal_(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        checkany(l, 2)?;
        pushboolean(l, rawequal(l, 1, 2));
        Ok(1)
    }
}

unsafe fn rawget_(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        checkany(l, 2)?;
        settop(l, 2);
        rawget(l, 1);
        Ok(1)
    }
}

unsafe fn rawset_(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        checkany(l, 2)?;
        checkany(l, 3)?;
        settop(l, 3);
        rawset(l, 1)?;
        Ok(1)
    }
}

unsafe fn rawlen_(l: *mut State) -> VResult<i32> {
    unsafe {
        let tt = type_(l, 1);
        if tt != T_TABLE as i32 && tt != T_STRING as i32 {
            return Err(argerror(l, 1, "table or string expected"));
        }
        pushinteger(l, objlen(l, 1));
        Ok(1)
    }
}

unsafe fn gcinfo(l: *mut State) -> VResult<i32> {
    unsafe {
        pushinteger(l, gc(l, LUA_GCCOUNT, 0));
        Ok(1)
    }
}

unsafe fn type_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        push(
            l,
            Value::string((*(*l).global).ttname[type_(l, 1) as usize]),
        );
        Ok(1)
    }
}

unsafe fn typeof_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        push(
            l,
            Value::string(crate::tm::objtypenamestr(l, index2addr(l, 1))),
        );
        Ok(1)
    }
}

pub unsafe fn next_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        settop(l, 2);
        if next(l, 1)? {
            Ok(2)
        } else {
            pushnil(l);
            Ok(1)
        }
    }
}

unsafe fn pairs(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        pushvalue(l, upvalueindex(1));
        pushvalue(l, 1);
        pushnil(l);
        Ok(3)
    }
}

pub unsafe fn inext(l: *mut State) -> VResult<i32> {
    unsafe {
        let i = checkinteger(l, 2)? + 1;
        checktype(l, 1, T_TABLE)?;
        pushinteger(l, i);
        rawgeti(l, 1, i);
        Ok(if type_(l, -1) == T_NIL as i32 { 0 } else { 2 })
    }
}

unsafe fn ipairs(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        pushvalue(l, upvalueindex(1));
        pushvalue(l, 1);
        pushinteger(l, 0);
        Ok(3)
    }
}

unsafe fn assert_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        if !toboolean(l, 1) {
            let msg = optlstring(l, 2, b"assertion failed!")?.to_vec();
            return Err(error_msg(l, &String::from_utf8_lossy(&msg)));
        }
        Ok(gettop(l))
    }
}

unsafe fn select(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        if type_(l, 1) == T_STRING as i32 && (*(*index2addr(l, 1)).ts()).byte0() == b'#' {
            pushinteger(l, n - 1);
            return Ok(1);
        }
        let mut i = checkinteger(l, 1)?;
        if i < 0 {
            i += n;
        } else if i > n {
            i = n;
        }
        if i < 1 {
            return Err(argerror(l, 1, "index out of range"));
        }
        Ok(n - i)
    }
}

unsafe fn pcally(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        ldo::pcallyieldable(l, gettop(l) - 1, LUA_MULTRET, 0)
    }
}

unsafe fn pcallcont(l: *mut State, status: i32) -> VResult<i32> {
    unsafe {
        crate::state::checkstack(l, 1)?;
        if status == 0 {
            let base = (*l).base;
            let top = (*l).top;
            let mut q = top;
            while q > base {
                *q = *q.sub(1);
                q = q.sub(1);
            }
            *base = Value::TRUE;
            (*l).top = top.add(1);
            Ok((*l).top.offset_from(base) as i32)
        } else {
            let top = (*l).top;
            *top = *top.sub(1);
            *top.sub(1) = Value::FALSE;
            (*l).top = top.add(1);
            Ok(2)
        }
    }
}

unsafe fn xpcally(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 2, T_FUNCTION)?;
        pushvalue(l, 1);
        pushvalue(l, 2);
        replace(l, 1);
        replace(l, 2);
        ldo::pcallyieldable(l, gettop(l) - 2, LUA_MULTRET, 1)
    }
}

unsafe fn xpcallcont(l: *mut State, status: i32) -> VResult<i32> {
    unsafe {
        if status == 0 {
            let base = (*l).base;
            *base = Value::TRUE;
            Ok((*l).top.offset_from(base) as i32)
        } else {
            crate::state::checkstack(l, 1)?;
            let top = (*l).top;
            *top = *top.sub(1);
            *top.sub(1) = Value::FALSE;
            (*l).top = top.add(1);
            Ok(2)
        }
    }
}

unsafe fn tostring_fn(l: *mut State) -> VResult<i32> {
    unsafe {
        checkany(l, 1)?;
        tolstring_meta(l, 1)?;
        Ok(1)
    }
}

unsafe fn collectgarbage(l: *mut State) -> VResult<i32> {
    unsafe {
        let opts = [
            "stop",
            "restart",
            "collect",
            "count",
            "isrunning",
            "step",
            "setgoal",
            "setstepmul",
            "setstepsize",
        ];
        let nums = [
            LUA_GCSTOP,
            LUA_GCRESTART,
            LUA_GCCOLLECT,
            LUA_GCCOUNT,
            LUA_GCISRUNNING,
            LUA_GCSTEP,
            LUA_GCSETGOAL,
            LUA_GCSETSTEPMUL,
            LUA_GCSETSTEPSIZE,
        ];
        let o = checkoption(l, 1, Some("collect"), &opts)?;
        let ex = optinteger(l, 2, 0)?;
        let res = gc(l, nums[o], ex);
        match nums[o] {
            LUA_GCSTEP | LUA_GCISRUNNING => pushboolean(l, res != 0),
            LUA_GCCOUNT => {
                let b = gc(l, LUA_GCCOUNTB, 0);
                pushnumber(l, res as f64 + b as f64 / 1024.0);
            }
            _ => pushnumber(l, res as f64),
        }
        Ok(1)
    }
}

unsafe fn newproxy(l: *mut State) -> VResult<i32> {
    unsafe {
        let t = type_(l, 1);
        if !(t == T_NONE || t == T_NIL as i32 || t == T_BOOLEAN as i32) {
            return Err(typeerror(l, 1, "nil or boolean"));
        }
        let needsmt = toboolean(l, 1);
        newuserdatatagged(l, 0, crate::tm::UTAG_PROXY)?;
        if needsmt {
            newtable(l)?;
            setmetatable(l, -2)?;
        }
        Ok(1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        pushvalue(l, LUA_GLOBALSINDEX);
        setfield(l, LUA_GLOBALSINDEX, "_G")?;
        pushvalue(l, LUA_GLOBALSINDEX);
        register(
            l,
            &[
                ("assert", assert_fn),
                ("collectgarbage", collectgarbage),
                ("error", error),
                ("gcinfo", gcinfo),
                ("getfenv", getfenv_),
                ("getmetatable", getmetatable_),
                ("next", next_fn),
                ("newproxy", newproxy),
                ("print", print),
                ("rawequal", rawequal_),
                ("rawget", rawget_),
                ("rawset", rawset_),
                ("rawlen", rawlen_),
                ("select", select),
                ("setfenv", setfenv_),
                ("setmetatable", setmetatable_),
                ("tonumber", tonumber),
                ("tostring", tostring_fn),
                ("type", type_fn),
                ("typeof", typeof_fn),
            ],
        )?;
        pushstring(l, "Luau")?;
        setfield(l, LUA_GLOBALSINDEX, "_VERSION")?;
        pushcfunction(l, inext, "")?;
        pushcclosurek(l, ipairs, "ipairs", 1, None)?;
        setfield(l, -2, "ipairs")?;
        pushcfunction(l, next_fn, "")?;
        pushcclosurek(l, pairs, "pairs", 1, None)?;
        setfield(l, -2, "pairs")?;
        pushcclosurek(l, pcally, "pcall", 0, Some(pcallcont))?;
        setfield(l, -2, "pcall")?;
        pushcclosurek(l, xpcally, "xpcall", 0, Some(xpcallcont))?;
        setfield(l, -2, "xpcall")?;
        pop(l, 1);
        Ok(())
    }
}
