use crate::VResult;
use crate::api::*;
use crate::num;
use crate::state::State;
use crate::value::*;

unsafe fn checki64(l: *mut State, narg: i32) -> VResult<i64> {
    unsafe {
        let o = index2addr(l, narg);
        if (*o).tt != T_INTEGER || toobject(l, narg).is_none() {
            return Err(typeerror(l, narg, "integer"));
        }
        Ok((*o).l())
    }
}

unsafe fn opti64(l: *mut State, narg: i32, def: i64) -> VResult<i64> {
    unsafe {
        if type_(l, narg) <= 0 {
            Ok(def)
        } else {
            checki64(l, narg)
        }
    }
}

unsafe fn ret(l: *mut State, v: i64) -> VResult<i32> {
    unsafe {
        pushinteger64(l, v);
        Ok(1)
    }
}

unsafe fn retb(l: *mut State, v: bool) -> VResult<i32> {
    unsafe {
        pushboolean(l, v);
        Ok(1)
    }
}

unsafe fn create(l: *mut State) -> VResult<i32> {
    unsafe {
        let x = checknumber(l, 1)?;
        if (-9223372036854775808.0..9223372036854775808.0).contains(&x) {
            let v = x as i64;
            if v as f64 == x {
                return ret(l, v);
            }
        }
        pushnil(l);
        Ok(1)
    }
}

unsafe fn fromstring(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?.to_vec();
        let base = optinteger(l, 2, 10)?;
        if !(2..=36).contains(&base) {
            return Err(argerror(l, 2, "base out of range"));
        }
        let trailing_ok = |s: &[u8], end: usize| {
            s[end..]
                .iter()
                .all(|&c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        };
        let parsed = if base == 10 {
            let text = std::str::from_utf8(&s).unwrap_or("");
            let trimmed = text.trim_start();
            let skip = text.len() - trimmed.len();
            let bytes = trimmed.as_bytes();
            let mut i = 0;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            let digits_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i == digits_start {
                None
            } else if i < bytes.len() && (bytes[i] == b'x' || bytes[i] == b'X') {
                let (v, used) = num::strtoul(&s, 16);
                if trailing_ok(&s, used) {
                    Some(v as i64)
                } else {
                    None
                }
            } else {
                let v = trimmed[..i].parse::<i64>().unwrap_or(if bytes[0] == b'-' {
                    i64::MIN
                } else {
                    i64::MAX
                });
                if trailing_ok(&s, skip + i) {
                    Some(v)
                } else {
                    None
                }
            }
        } else {
            let (v, used) = num::strtoul(&s, base as u32);
            if used == 0 || !trailing_ok(&s, used) {
                None
            } else {
                Some(v as i64)
            }
        };
        match parsed {
            Some(v) => ret(l, v),
            None => {
                pushnil(l);
                Ok(1)
            }
        }
    }
}

unsafe fn tonumber(l: *mut State) -> VResult<i32> {
    unsafe {
        let x = checki64(l, 1)?;
        pushnumber(l, x as f64);
        Ok(1)
    }
}

unsafe fn neg(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.wrapping_neg()) }
}
unsafe fn add(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.wrapping_add(checki64(l, 2)?)) }
}
unsafe fn sub(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.wrapping_sub(checki64(l, 2)?)) }
}
unsafe fn mul(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.wrapping_mul(checki64(l, 2)?)) }
}

unsafe fn divargs(l: *mut State) -> VResult<(i64, i64)> {
    unsafe {
        let a = checki64(l, 1)?;
        let b = checki64(l, 2)?;
        if b == 0 {
            return Err(error_msg(l, "division by zero"));
        }
        Ok((a, b))
    }
}

unsafe fn div(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = divargs(l)?;
        if a == i64::MIN && b == -1 {
            return Err(error_msg(l, "integer overflow"));
        }
        ret(l, a / b)
    }
}

unsafe fn idiv(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = divargs(l)?;
        if a == i64::MIN && b == -1 {
            return Err(error_msg(l, "integer overflow"));
        }
        let mut r = a / b;
        if (a ^ b) < 0 && a % b != 0 {
            r -= 1;
        }
        ret(l, r)
    }
}

unsafe fn rem(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = divargs(l)?;
        ret(l, if a == i64::MIN && b == -1 { 0 } else { a % b })
    }
}

unsafe fn modulo(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = divargs(l)?;
        let mut r = 0;
        if a != i64::MIN || b != -1 {
            r = a % b;
            if r != 0 && ((a < 0) != (b < 0)) {
                r += b;
            }
        }
        ret(l, r)
    }
}

unsafe fn udiv(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = divargs(l)?;
        ret(l, ((a as u64) / (b as u64)) as i64)
    }
}

unsafe fn urem(l: *mut State) -> VResult<i32> {
    unsafe {
        let (a, b) = divargs(l)?;
        ret(l, ((a as u64) % (b as u64)) as i64)
    }
}

unsafe fn fold(l: *mut State, init: i64, f: fn(i64, i64) -> i64, seeded: bool) -> VResult<i64> {
    unsafe {
        let n = gettop(l);
        let (mut r, start) = if seeded {
            (checki64(l, 1)?, 2)
        } else {
            (init, 1)
        };
        for i in start..=n {
            r = f(r, checki64(l, i)?);
        }
        Ok(r)
    }
}

unsafe fn min(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, fold(l, 0, |a, b| a.min(b), true)?) }
}
unsafe fn max(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, fold(l, 0, |a, b| a.max(b), true)?) }
}
unsafe fn band(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, fold(l, -1, |a, b| a & b, false)?) }
}
unsafe fn bor(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, fold(l, 0, |a, b| a | b, false)?) }
}
unsafe fn bxor(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, fold(l, 0, |a, b| a ^ b, false)?) }
}
unsafe fn btest(l: *mut State) -> VResult<i32> {
    unsafe { retb(l, fold(l, -1, |a, b| a & b, false)? != 0) }
}
unsafe fn bnot(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, !checki64(l, 1)?) }
}

macro_rules! cmp {
    ($name:ident, $f:expr) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let a = checki64(l, 1)?;
                let b = checki64(l, 2)?;
                let f: fn(i64, i64) -> bool = $f;
                retb(l, f(a, b))
            }
        }
    };
}

cmp!(lt, |a, b| a < b);
cmp!(le, |a, b| a <= b);
cmp!(gt, |a, b| a > b);
cmp!(ge, |a, b| a >= b);
cmp!(ult, |a, b| (a as u64) < (b as u64));
cmp!(ule, |a, b| (a as u64) <= (b as u64));
cmp!(ugt, |a, b| (a as u64) > (b as u64));
cmp!(uge, |a, b| (a as u64) >= (b as u64));

unsafe fn lshift(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)? as u64;
        let i = checki64(l, 2)?;
        ret(
            l,
            if (-63..=63).contains(&i) {
                (if i < 0 { n >> (-i) } else { n << i }) as i64
            } else {
                0
            },
        )
    }
}

unsafe fn rshift(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)? as u64;
        let i = checki64(l, 2)?;
        ret(
            l,
            if (-63..=63).contains(&i) {
                (if i < 0 { n << (-i) } else { n >> i }) as i64
            } else {
                0
            },
        )
    }
}

unsafe fn arshift(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)?;
        let i = checki64(l, 2)?;
        ret(
            l,
            if (-63..=63).contains(&i) {
                if i < 0 {
                    ((n as u64) << (-i)) as i64
                } else {
                    n >> i
                }
            } else if i < -63 {
                0
            } else if n < 0 {
                -1
            } else {
                0
            },
        )
    }
}

unsafe fn lrotate(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)? as u64;
        let s = ((checki64(l, 2)? as u64) % 64) as u32;
        ret(l, n.rotate_left(s) as i64)
    }
}

unsafe fn rrotate(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)? as u64;
        let s = ((checki64(l, 2)? as u64) % 64) as u32;
        ret(l, n.rotate_right(s) as i64)
    }
}

fn mask64(w: i64) -> u64 {
    u64::MAX >> (64 - w)
}

unsafe fn extract(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)?;
        let f = checki64(l, 2)?;
        let w = opti64(l, 3, 1)?;
        if f < 0 {
            return Err(argerror(l, 2, "field cannot be negative"));
        }
        if w <= 0 {
            return Err(argerror(l, 3, "width must be positive"));
        }
        if w > 64 - f {
            return Err(error_msg(l, "trying to access non-existent bits"));
        }
        ret(l, (((n as u64) >> f) & mask64(w)) as i64)
    }
}

unsafe fn replace(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = checki64(l, 1)?;
        let r = checki64(l, 2)?;
        let f = checki64(l, 3)?;
        let w = opti64(l, 4, 1)?;
        if f < 0 {
            return Err(argerror(l, 3, "field cannot be negative"));
        }
        if w <= 0 {
            return Err(argerror(l, 4, "width must be positive"));
        }
        if w > 64 - f {
            return Err(error_msg(l, "trying to access non-existent bits"));
        }
        let base = mask64(w);
        let repl = ((r as u64) & base) << f;
        let mask = u64::MAX ^ (base << f);
        ret(l, (((n as u64) & mask) | repl) as i64)
    }
}

unsafe fn clamp(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checki64(l, 1)?;
        let mi = checki64(l, 2)?;
        let mx = checki64(l, 3)?;
        if mi > mx {
            return Err(argerror(l, 3, "max must be greater than or equal to min"));
        }
        ret(l, a.clamp(mi, mx))
    }
}

unsafe fn countrz(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.trailing_zeros() as i64) }
}
unsafe fn countlz(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.leading_zeros() as i64) }
}
unsafe fn bswap(l: *mut State) -> VResult<i32> {
    unsafe { ret(l, checki64(l, 1)?.swap_bytes()) }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "integer",
            &[
                ("create", create),
                ("tonumber", tonumber),
                ("neg", neg),
                ("add", add),
                ("sub", sub),
                ("mul", mul),
                ("div", div),
                ("min", min),
                ("max", max),
                ("rem", rem),
                ("idiv", idiv),
                ("udiv", udiv),
                ("urem", urem),
                ("mod", modulo),
                ("clamp", clamp),
                ("band", band),
                ("bor", bor),
                ("bnot", bnot),
                ("bxor", bxor),
                ("lt", lt),
                ("le", le),
                ("ult", ult),
                ("ule", ule),
                ("gt", gt),
                ("ge", ge),
                ("ugt", ugt),
                ("uge", uge),
                ("lshift", lshift),
                ("rshift", rshift),
                ("arshift", arshift),
                ("lrotate", lrotate),
                ("rrotate", rrotate),
                ("extract", extract),
                ("replace", replace),
                ("btest", btest),
                ("countrz", countrz),
                ("countlz", countlz),
                ("bswap", bswap),
                ("fromstring", fromstring),
            ],
        )?;
        pushinteger64(l, i64::MAX);
        setfield(l, -2, "maxsigned")?;
        pushinteger64(l, i64::MIN);
        setfield(l, -2, "minsigned")?;
        pop(l, 1);
        Ok(())
    }
}
