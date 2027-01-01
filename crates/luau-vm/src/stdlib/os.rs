use crate::VResult;
use crate::api::*;
use crate::state::State;
use crate::value::*;

pub fn clock() -> f64 {
    use asterune_platform::time::Instant;
    use std::sync::OnceLock;
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    start.elapsed().as_secs_f64()
}

#[cfg(target_family = "wasm")]
mod time_c {
    use crate::cstd;
    pub use crate::cstd::tm;

    #[allow(non_camel_case_types)]
    pub type time_t = i64;

    pub unsafe fn timegm(tm: *mut tm) -> time_t {
        cstd::timegm(unsafe { &*tm })
    }

    pub unsafe fn gmtime_r(time: *const time_t, out: *mut tm) -> *mut tm {
        match cstd::gmtime(unsafe { *time }) {
            Some(tm) => unsafe {
                *out = tm;
                out
            },
            None => std::ptr::null_mut(),
        }
    }

    pub unsafe fn localtime_r(time: *const time_t, out: *mut tm) -> *mut tm {
        let time = unsafe { *time };
        let date = js_sys::Date::new(&(time as f64 * 1000.0).into());
        let east = (date.get_timezone_offset() * -60.0) as i64;
        unsafe { gmtime_r(&time.saturating_add(east), out) }
    }
}

#[cfg(unix)]
mod time_c {
    pub use libc::{gmtime_r, localtime_r, strftime, time_t, timegm, tm};
}

#[cfg(windows)]
mod time_c {
    pub use libc::{time_t, tm};
    use std::ffi::{c_char, c_int};

    unsafe extern "C" {
        fn _mkgmtime64(tm: *mut libc::tm) -> libc::time_t;
        fn _gmtime64_s(out: *mut libc::tm, time: *const libc::time_t) -> c_int;
        fn _localtime64_s(out: *mut libc::tm, time: *const libc::time_t) -> c_int;
        pub fn strftime(
            out: *mut c_char,
            max: usize,
            format: *const c_char,
            tm: *const libc::tm,
        ) -> usize;
    }

    pub unsafe fn timegm(tm: *mut libc::tm) -> libc::time_t {
        unsafe { _mkgmtime64(tm) }
    }

    pub unsafe fn gmtime_r(time: *const libc::time_t, out: *mut libc::tm) -> *mut libc::tm {
        unsafe {
            if _gmtime64_s(out, time) == 0 {
                out
            } else {
                std::ptr::null_mut()
            }
        }
    }

    pub unsafe fn localtime_r(time: *const libc::time_t, out: *mut libc::tm) -> *mut libc::tm {
        unsafe {
            if _localtime64_s(out, time) == 0 {
                out
            } else {
                std::ptr::null_mut()
            }
        }
    }
}

fn now() -> time_c::time_t {
    use asterune_platform::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as time_c::time_t)
}

#[cfg(not(target_family = "wasm"))]
fn conversion(letter: u8, tm: &time_c::tm, out: &mut Vec<u8>) {
    let form = [b'%', letter, 0];
    let mut buf = [0u8; 200];
    // SAFETY: `form` ends in a NUL, and `strftime` writes within `buf`.
    let length = unsafe {
        time_c::strftime(
            buf.as_mut_ptr() as *mut _,
            buf.len(),
            form.as_ptr() as *const _,
            tm,
        )
    };
    out.extend_from_slice(&buf[..length]);
}

#[cfg(target_family = "wasm")]
fn conversion(letter: u8, tm: &time_c::tm, out: &mut Vec<u8>) {
    out.extend_from_slice(crate::cstd::strftime(letter, tm, "GMT").as_bytes());
}

unsafe fn os_clock(l: *mut State) -> VResult<i32> {
    unsafe {
        pushnumber(l, clock());
        Ok(1)
    }
}

unsafe fn getfield(l: *mut State, key: &str, d: i32) -> VResult<i32> {
    unsafe {
        getfield_(l, key)?;
        let res = if isnumber(l, -1) {
            tonumber(l, -1) as i32
        } else {
            if d < 0 {
                return Err(error_msg(
                    l,
                    &format!("field '{key}' missing in date table"),
                ));
            }
            d
        };
        pop(l, 1);
        Ok(res)
    }
}

unsafe fn getfield_(l: *mut State, key: &str) -> VResult<()> {
    unsafe {
        crate::api::getfield(l, -1, key)?;
        Ok(())
    }
}

unsafe fn os_time(l: *mut State) -> VResult<i32> {
    unsafe {
        if type_(l, 1) <= 0 {
            pushnumber(l, now() as f64);
            return Ok(1);
        }
        checktype(l, 1, T_TABLE)?;
        settop(l, 1);
        let mut ts: time_c::tm = std::mem::zeroed();
        ts.tm_sec = getfield(l, "sec", 0)?;
        ts.tm_min = getfield(l, "min", 0)?;
        ts.tm_hour = getfield(l, "hour", 12)?;
        ts.tm_mday = getfield(l, "day", -1)?;
        ts.tm_mon = getfield(l, "month", -1)? - 1;
        ts.tm_year = getfield(l, "year", -1)? - 1900;
        let t = time_c::timegm(&mut ts);
        if t == -1 {
            pushnil(l);
        } else {
            pushnumber(l, t as f64);
        }
        Ok(1)
    }
}

unsafe fn setfield(l: *mut State, key: &str, value: i32) -> VResult<()> {
    unsafe {
        pushinteger(l, value);
        crate::api::setfield(l, -2, key)
    }
}

unsafe fn setboolfield(l: *mut State, key: &str, value: i32) -> VResult<()> {
    unsafe {
        if value < 0 {
            return Ok(());
        }
        pushboolean(l, value != 0);
        crate::api::setfield(l, -2, key)
    }
}

unsafe fn os_date(l: *mut State) -> VResult<i32> {
    unsafe {
        let mut s = optlstring(l, 1, b"%c")?.to_vec();
        let t: time_c::time_t = if type_(l, 2) <= 0 {
            now()
        } else {
            checknumber(l, 2)? as time_c::time_t
        };
        let mut stm: time_c::tm = std::mem::zeroed();
        let ok = if s.first() == Some(&b'!') {
            s.remove(0);
            !time_c::gmtime_r(&t, &mut stm).is_null()
        } else {
            t >= 0 && !time_c::localtime_r(&t, &mut stm).is_null()
        };
        if !ok {
            pushnil(l);
            return Ok(1);
        }
        if s.starts_with(b"*t") {
            createtable(l, 0, 9)?;
            setfield(l, "sec", stm.tm_sec)?;
            setfield(l, "min", stm.tm_min)?;
            setfield(l, "hour", stm.tm_hour)?;
            setfield(l, "day", stm.tm_mday)?;
            setfield(l, "month", stm.tm_mon + 1)?;
            setfield(l, "year", stm.tm_year + 1900)?;
            setfield(l, "wday", stm.tm_wday + 1)?;
            setfield(l, "yday", stm.tm_yday + 1)?;
            setboolfield(l, "isdst", stm.tm_isdst)?;
            return Ok(1);
        }
        const OPTIONS: &[u8] = b"aAbBcdHIjmMpSUwWxXyYzZ%";
        let mut out = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if s[i] != b'%' {
                out.push(s[i]);
                i += 1;
                continue;
            }
            i += 1;
            let c = s.get(i).copied().unwrap_or(0);
            if !OPTIONS.contains(&c) {
                return Err(argerror(
                    l,
                    1,
                    &format!("invalid conversion specifier '%{}'", c as char),
                ));
            }
            conversion(c, &stm, &mut out);
            i += 1;
        }
        pushlstring(l, &out)?;
        Ok(1)
    }
}

unsafe fn os_difftime(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checknumber(l, 1)?;
        let b = optnumber(l, 2, 0.0)?;
        pushnumber(l, a - b);
        Ok(1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "os",
            &[
                ("clock", os_clock),
                ("date", os_date),
                ("difftime", os_difftime),
                ("time", os_time),
            ],
        )?;
        pop(l, 1);
        Ok(())
    }
}
