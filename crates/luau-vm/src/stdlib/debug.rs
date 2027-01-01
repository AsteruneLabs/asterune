use crate::VResult;
use crate::api::*;
use crate::debug;
use crate::state::State;
use crate::value::*;

unsafe fn getthread(l: *mut State) -> (*mut State, i32) {
    unsafe {
        if type_(l, 1) == T_THREAD as i32 {
            (tothread(l, 1), 1)
        } else {
            (l, 0)
        }
    }
}

unsafe fn db_info(l: *mut State) -> VResult<i32> {
    unsafe {
        let (l1, arg) = getthread(l);
        enum Target {
            Level(i32),
            Func(*mut crate::object::Closure),
        }
        let target = if isnumber(l, arg + 1) {
            let level = tonumber(l, arg + 1) as i32;
            if level < 0 {
                return Err(argerror(l, arg + 1, "level can't be negative"));
            }
            Target::Level(level)
        } else if arg == 0 && type_(l, 1) == T_FUNCTION as i32 {
            Target::Func((*index2addr(l, 1)).cl())
        } else {
            return Err(argerror(l, arg + 1, "function or level expected"));
        };
        let options = {
            let o = checklstring(l, arg + 2)?;
            String::from_utf8_lossy(o).into_owned()
        };
        let mut seen = [false; 26];
        for c in options.bytes() {
            if c.is_ascii_lowercase() {
                if seen[(c - b'a') as usize] {
                    return Err(argerror(l, arg + 2, "duplicate option"));
                }
                seen[(c - b'a') as usize] = true;
            }
            if !b"slnfa".contains(&c) {
                return Err(argerror(l, arg + 2, "invalid option"));
            }
        }
        let (ar, cl) = match target {
            Target::Level(level) => match debug::getinfo(l1, level, &options) {
                Some(r) => r,
                None => return Ok(0),
            },
            Target::Func(cl) => (debug::getinfo_closure(cl, std::ptr::null(), &options), cl),
        };
        let mut results = 0;
        for c in options.bytes() {
            match c {
                b's' => pushstring(l, &ar.short_src)?,
                b'l' => pushinteger(l, ar.currentline),
                b'n' => pushstring(l, ar.name.as_deref().unwrap_or(""))?,
                b'f' => push(l, Value::closure(cl)),
                b'a' => {
                    pushinteger(l, ar.nparams as i32);
                    pushboolean(l, ar.isvararg);
                    results += 1;
                }
                _ => {}
            }
            results += 1;
        }
        Ok(results)
    }
}

unsafe fn db_traceback(l: *mut State) -> VResult<i32> {
    unsafe {
        let (l1, arg) = getthread(l);
        let msg = if type_(l, arg + 1) <= 0 {
            None
        } else {
            Some(String::from_utf8_lossy(checklstring(l, arg + 1)?).into_owned())
        };
        let level = optinteger(l, arg + 2, if l == l1 { 1 } else { 0 })?;
        if level < 0 {
            return Err(argerror(l, arg + 2, "level can't be negative"));
        }
        let tb = debug::traceback(l1, msg.as_deref(), level);
        pushstring(l, &tb)?;
        Ok(1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "debug",
            &[("info", db_info), ("traceback", db_traceback)],
        )?;
        pop(l, 1);
        Ok(())
    }
}
