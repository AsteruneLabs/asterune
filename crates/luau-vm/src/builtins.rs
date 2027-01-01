use crate::VResult;
use crate::bytecode::*;
use crate::gc;
use crate::object::*;
use crate::state::{LUAI_MAXCSTACK, State};
use crate::table;
use crate::tm;
use crate::value::*;

pub type FastFn = unsafe fn(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32>;

#[inline(always)]
fn num2unsigned(n: f64) -> u32 {
    (n as i64) as u32
}

macro_rules! math1 {
    ($name:ident, $f:expr) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            _args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
                    let f: fn(f64) -> f64 = $f;
                    *res = Value::number(f((*arg0).n()));
                    return Ok(1);
                }
                Ok(-1)
            }
        }
    };
}

macro_rules! math2 {
    ($name:ident, $f:expr) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER
                {
                    let f: fn(f64, f64) -> f64 = $f;
                    *res = Value::number(f((*arg0).n(), (*args).n()));
                    return Ok(1);
                }
                Ok(-1)
            }
        }
    };
}

unsafe fn f_assert(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults == 0 && !(*arg0).is_false() {
            let _ = res;
            return Ok(0);
        }
        Ok(-1)
    }
}

math1!(f_abs, f64::abs);
math1!(f_acos, f64::acos);
math1!(f_asin, f64::asin);
math2!(f_atan2, f64::atan2);
math1!(f_atan, f64::atan);
math1!(f_ceil, f64::ceil);
math1!(f_cosh, f64::cosh);
math1!(f_cos, f64::cos);
math1!(f_deg, |x| x / (std::f64::consts::PI / 180.0));
math1!(f_exp, f64::exp);
math1!(f_floor, f64::floor);
math2!(f_fmod, |a, b| a % b);
math1!(f_log10, f64::log10);
math2!(f_pow, f64::powf);
math1!(f_rad, |x| x * (std::f64::consts::PI / 180.0));
math1!(f_sinh, f64::sinh);
math1!(f_sin, f64::sin);
math1!(f_sqrt, f64::sqrt);
math1!(f_tanh, f64::tanh);
math1!(f_tan, f64::tan);
math1!(f_round, f64::round);
math1!(f_sign, |v| if v > 0.0 {
    1.0
} else if v < 0.0 {
    -1.0
} else {
    0.0
});

unsafe fn f_log(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            let x = (*arg0).n();
            if nparams == 1 {
                *res = Value::number(x.ln());
                return Ok(1);
            } else if (*args).tt == T_NUMBER {
                let base = (*args).n();
                let r = if base == 2.0 {
                    x.log2()
                } else if base == 10.0 {
                    x.log10()
                } else {
                    x.ln() / base.ln()
                };
                *res = Value::number(r);
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_ldexp(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER {
            *res = Value::number((*arg0).n() * 2f64.powi((*args).n() as i32));
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_max(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER {
            let mut r = if (*args).n() > (*arg0).n() {
                (*args).n()
            } else {
                (*arg0).n()
            };
            for i in 3..=nparams as usize {
                let a = args.add(i - 2);
                if (*a).tt != T_NUMBER {
                    return Ok(-1);
                }
                if (*a).n() > r {
                    r = (*a).n();
                }
            }
            *res = Value::number(r);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_min(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER {
            let mut r = if (*args).n() < (*arg0).n() {
                (*args).n()
            } else {
                (*arg0).n()
            };
            for i in 3..=nparams as usize {
                let a = args.add(i - 2);
                if (*a).tt != T_NUMBER {
                    return Ok(-1);
                }
                if (*a).n() < r {
                    r = (*a).n();
                }
            }
            *res = Value::number(r);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_clamp(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3
            && nresults <= 1
            && (*arg0).tt == T_NUMBER
            && (*args).tt == T_NUMBER
            && (*args.add(1)).tt == T_NUMBER
        {
            let (v, min, max) = ((*arg0).n(), (*args).n(), (*args.add(1)).n());
            if min <= max {
                let r = if v < min { min } else { v };
                *res = Value::number(if r > max { max } else { r });
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_lerp(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3
            && nresults <= 1
            && (*arg0).tt == T_NUMBER
            && (*args).tt == T_NUMBER
            && (*args.add(1)).tt == T_NUMBER
        {
            let (a, b, t) = ((*arg0).n(), (*args).n(), (*args.add(1)).n());
            *res = Value::number(if t == 1.0 { b } else { a + (b - a) * t });
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_isnan_real(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _a: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::boolean((*arg0).n().is_nan());
            return Ok(1);
        }
        Ok(-1)
    }
}
unsafe fn f_isinf(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _a: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::boolean((*arg0).n().is_infinite());
            return Ok(1);
        }
        Ok(-1)
    }
}
unsafe fn f_isfinite(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _a: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::boolean((*arg0).n().is_finite());
            return Ok(1);
        }
        Ok(-1)
    }
}

macro_rules! bit32_fold {
    ($name:ident, $init:expr, $op:tt) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
                    let mut r: u32 = num2unsigned((*arg0).n());
                    for i in 0..(nparams - 1) as usize {
                        let a = args.add(i);
                        if (*a).tt != T_NUMBER {
                            return Ok(-1);
                        }
                        r = r $op num2unsigned((*a).n());
                    }
                    let _ = $init;
                    *res = Value::number(r as f64);
                    return Ok(1);
                }
                Ok(-1)
            }
        }
    };
}

bit32_fold!(f_band, 0xffff_ffffu32, &);
bit32_fold!(f_bor, 0u32, |);
bit32_fold!(f_bxor, 0u32, ^);

unsafe fn f_btest(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        let n = f_band(l, res, arg0, nresults, args, nparams)?;
        if n == 1 {
            *res = Value::boolean((*res).n() != 0.0);
        }
        Ok(n)
    }
}

unsafe fn f_bnot(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::number((!num2unsigned((*arg0).n())) as f64);
            return Ok(1);
        }
        Ok(-1)
    }
}

macro_rules! bit32_shift {
    ($name:ident, $f:expr) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER
                {
                    let u = num2unsigned((*arg0).n());
                    let s = (*args).n() as i32;
                    if (s as u32) < 32 {
                        let f: fn(u32, u32) -> u32 = $f;
                        *res = Value::number(f(u, s as u32) as f64);
                        return Ok(1);
                    }
                }
                Ok(-1)
            }
        }
    };
}

bit32_shift!(f_lshift, |u, s| u << s);
bit32_shift!(f_rshift, |u, s| u >> s);
bit32_shift!(f_arshift, |u, s| ((u as i32) >> s) as u32);
bit32_shift!(f_lrotate, |u, s| u.rotate_left(s));
bit32_shift!(f_rrotate, |u, s| u.rotate_right(s));

unsafe fn f_extract(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER {
            let n = num2unsigned((*arg0).n());
            let f = (*args).n() as i32;
            if nparams == 2 {
                if (f as u32) < 32 {
                    *res = Value::number(((n >> f) & 1) as f64);
                    return Ok(1);
                }
            } else if (*args.add(1)).tt == T_NUMBER {
                let w = (*args.add(1)).n() as i32;
                if f >= 0 && w > 0 && f + w <= 32 {
                    let m = !(0xffff_fffeu32 << (w - 1));
                    *res = Value::number(((n >> f) & m) as f64);
                    return Ok(1);
                }
            }
        }
        Ok(-1)
    }
}

unsafe fn f_countlz(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::number(num2unsigned((*arg0).n()).leading_zeros() as f64);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_countrz(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::number(num2unsigned((*arg0).n()).trailing_zeros() as f64);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_byteswap(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            *res = Value::number(num2unsigned((*arg0).n()).swap_bytes() as f64);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_type(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 {
            *res = Value::string((*(*l).global).ttname[(*arg0).tt as usize]);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_typeof(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 {
            *res = Value::string(tm::objtypenamestr(l, arg0));
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_len(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_STRING {
            *res = Value::number((*(*arg0).ts()).len as f64);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_byte(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && (*arg0).tt == T_STRING && (*args).tt == T_NUMBER {
            let ts = (*arg0).ts();
            let i = (*args).n() as i32;
            let j = if nparams >= 3 {
                if (*args.add(1)).tt == T_NUMBER {
                    (*args.add(1)).n() as i32
                } else {
                    0
                }
            } else {
                i
            };
            if i >= 1 && j >= i && j <= (*ts).len as i32 {
                let c = j - i + 1;
                if c == (if nresults < 0 { 1 } else { nresults }) {
                    let s = (*ts).as_bytes();
                    for k in 0..c {
                        *res.add(k as usize) = Value::number(s[(i + k - 1) as usize] as f64);
                    }
                    return Ok(c);
                }
            }
        }
        Ok(-1)
    }
}

unsafe fn f_rawequal(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 {
            *res = Value::boolean((*arg0).raw_equal(&*args));
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_rawget(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_TABLE {
            copy_value(res, table::get((*arg0).h(), &*args));
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_rawlen(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 {
            if (*arg0).tt == T_TABLE {
                *res = Value::number(table::getn((*arg0).h()) as f64);
                return Ok(1);
            } else if (*arg0).tt == T_STRING {
                *res = Value::number((*(*arg0).ts()).len as f64);
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_getmetatable(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 {
            let mt = tm::getmetatable(l, arg0);
            if mt.is_null() {
                *res = Value::NIL;
                return Ok(1);
            }
            let protected = table::getstr(mt, (*(*l).global).tmname[tm::TM_METATABLE as usize]);
            *res = if (*protected).is_nil() {
                Value::table(mt)
            } else {
                *protected
            };
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_tonumber(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams == 1 && nresults <= 1 {
            *res = match (*arg0).tt {
                T_NUMBER => *arg0,
                T_STRING => match crate::num::str2d((*(*arg0).ts()).as_bytes()) {
                    Some(n) => Value::number(n),
                    None => Value::NIL,
                },
                _ => Value::NIL,
            };
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_tostring(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 1 {
            match (*arg0).tt {
                T_NIL => *res = Value::string((*(*l).global).ttname[T_NIL as usize]),
                T_BOOLEAN => {
                    let b = (*arg0).b();
                    let g = (*l).global;
                    let cached = if b { (*g).str_true } else { (*g).str_false };
                    if !cached.is_null() {
                        *res = Value::string(cached);
                    } else {
                        if gc::needs_gc(l) {
                            return Ok(-1);
                        }
                        *res = Value::string(crate::state::bool_str(l, b)?);
                    }
                }
                T_NUMBER => {
                    let n = (*arg0).n();
                    let u = n as usize;
                    if u < 256 && u as f64 == n && !n.is_sign_negative() {
                        let cached = (*(*l).global).small_ints[u];
                        if !cached.is_null() {
                            *res = Value::string(cached);
                            return Ok(1);
                        }
                        if gc::needs_gc(l) {
                            return Ok(-1);
                        }
                        *res = Value::string(crate::state::small_int_str(l, u)?);
                        return Ok(1);
                    }
                    if gc::needs_gc(l) {
                        return Ok(-1);
                    }
                    let mut whole = [0; 20];
                    let text = if let Some(start) = crate::num::whole2buf(n, &mut whole) {
                        crate::string::new_lstr(l, &whole[start..])
                    } else {
                        let mut buf = std::mem::take(&mut (*(*l).global).numbuf);
                        buf.clear();
                        crate::num::num2str(n, &mut buf);
                        let text = crate::string::new_lstr(l, &buf);
                        (*(*l).global).numbuf = buf;
                        text
                    };
                    *res = Value::string(text?);
                }
                T_INTEGER => {
                    if gc::needs_gc(l) {
                        return Ok(-1);
                    }
                    let text = (*arg0).l().to_string();
                    *res = Value::string(crate::string::new_lstr(l, text.as_bytes())?);
                }
                T_STRING => copy_value(res, arg0),
                _ => return Ok(-1),
            }
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_tinsert(
    l: *mut State,
    _res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams == 2 && nresults <= 0 && (*arg0).tt == T_TABLE {
            let t = (*arg0).h();
            if (*t).readonly & 1 != 0 {
                return Ok(-1);
            }
            let pos = table::getn(t) + 1;
            let slot = table::setnum(l, t, pos)?;
            copy_value(slot, args);
            gc::barrier_t(l, t, args);
            table::note_appended(t, pos);
            return Ok(0);
        }
        Ok(-1)
    }
}

unsafe fn f_tunpack(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults < 0 && (*arg0).tt == T_TABLE {
            let t = (*arg0).h();
            let mut n = -1;
            if nparams == 1 {
                n = table::getn(t);
            } else if nparams == 3
                && (*args).tt == T_NUMBER
                && (*args.add(1)).tt == T_NUMBER
                && (*args).n() == 1.0
            {
                n = (*args.add(1)).n() as i32;
            }
            if n >= 0
                && n <= (*t).sizearray
                && (*l).stack_last.offset_from(res) >= n as isize
                && n + nparams <= LUAI_MAXCSTACK
            {
                std::ptr::copy_nonoverlapping((*t).array, res, n as usize);
                crate::state::expandstacklimit(l, res.add(n as usize));
                return Ok(n);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_select(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams == 1 && nresults == 1 {
            let ci = (*l).ci;
            let n = (*l).base.offset_from((*ci).func) as i32 - (*(*ci).p).numparams as i32 - 1;
            if (*arg0).tt == T_NUMBER {
                let i = (*arg0).n() as i32;
                if ((i - 1) as u32) < n as u32 {
                    copy_value(res, (*l).base.sub(n as usize).add((i - 1) as usize));
                    return Ok(1);
                }
            } else if (*arg0).tt == T_STRING && (*(*arg0).ts()).as_bytes().first() == Some(&b'#') {
                *res = Value::number(n as f64);
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_setmetatable(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_TABLE && (*args).tt == T_TABLE {
            let t = (*arg0).h();
            if (*t).readonly & 1 != 0 || !(*t).metatable.is_null() {
                return Ok(-1);
            }
            let mt = (*args).h();
            (*t).metatable = mt;
            gc::barrier_ref(l, t, mt);
            *res = Value::table(t);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_rawset(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3 && nresults <= 1 && (*arg0).tt == T_TABLE {
            let key = &*args;
            if key.is_nil()
                || (key.tt == T_NUMBER && key.n().is_nan())
                || (key.tt == T_VECTOR && key.vec().iter().any(|c| c.is_nan()))
            {
                return Ok(-1);
            }
            let t = (*arg0).h();
            if (*t).readonly & 1 != 0 {
                return Ok(-1);
            }
            copy_value(res, arg0);
            let slot = table::set(l, t, key)?;
            copy_value(slot, args.add(1));
            gc::barrier_t(l, t, args.add(1));
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_sub(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3
            && nresults <= 1
            && (*arg0).tt == T_STRING
            && (*args).tt == T_NUMBER
            && (*args.add(1)).tt == T_NUMBER
        {
            if gc::needs_gc(l) {
                return Ok(-1);
            }
            let s = (*(*arg0).ts()).as_bytes();
            let i = (*args).n() as i32;
            let j = (*args.add(1)).n() as i32;
            if i >= 1 && j >= i && ((j - 1) as u32) < s.len() as u32 {
                *res = Value::string(crate::string::new_lstr(
                    l,
                    &s[(i - 1) as usize..j as usize],
                )?);
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

#[inline(always)]
unsafe fn f_char(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        let mut buffer = [0u8; 8];
        if (nparams as usize) < buffer.len() && nresults <= 1 {
            if gc::needs_gc(l) {
                return Ok(-1);
            }
            if nparams >= 1 {
                if (*arg0).tt != T_NUMBER {
                    return Ok(-1);
                }
                let ch = (*arg0).n() as i32;
                if ch as u8 as i32 != ch {
                    return Ok(-1);
                }
                buffer[0] = ch as u8;
            }
            for i in 2..=nparams {
                let a = args.add(i as usize - 2);
                if (*a).tt != T_NUMBER {
                    return Ok(-1);
                }
                let ch = (*a).n() as i32;
                if ch as u8 as i32 != ch {
                    return Ok(-1);
                }
                buffer[i as usize - 1] = ch as u8;
            }
            *res = Value::string(crate::string::new_lstr(
                l,
                &buffer[..nparams.max(0) as usize],
            )?);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_tclear(
    l: *mut State,
    _res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        let _ = l;
        if nparams == 1 && nresults <= 0 && (*arg0).tt == T_TABLE {
            let t = (*arg0).h();
            if (*t).readonly & 1 != 0 {
                return Ok(-1);
            }
            table::clear(t);
            return Ok(0);
        }
        Ok(-1)
    }
}

unsafe fn f_tcreate(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams == 1 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            if gc::needs_gc(l) {
                return Ok(-1);
            }
            let size = (*arg0).n() as i32;
            if size < 0 {
                return Ok(-1);
            }
            *res = Value::table(table::new(l, size, 0)?);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_frexp(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 2 && (*arg0).tt == T_NUMBER {
            let (f, e) = crate::stdlib::math::frexp((*arg0).n());
            *res = Value::number(f);
            *res.add(1) = Value::number(e as f64);
            return Ok(2);
        }
        Ok(-1)
    }
}

unsafe fn f_modf(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    _args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 1 && nresults <= 2 && (*arg0).tt == T_NUMBER {
            let (ip, fp) = crate::stdlib::math::split((*arg0).n());
            *res = Value::number(ip);
            *res.add(1) = Value::number(fp);
            return Ok(2);
        }
        Ok(-1)
    }
}

unsafe fn f_extractk(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER {
            let n = num2unsigned((*arg0).n());
            let fw = (*args).n() as i32;
            let f = fw & 31;
            let w1 = fw >> 5;
            let m = !(0xfffffffeu32.wrapping_shl(w1 as u32));
            *res = Value::number(((n >> f) & m) as f64);
            return Ok(1);
        }
        Ok(-1)
    }
}

unsafe fn f_replace(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3
            && nresults <= 1
            && (*arg0).tt == T_NUMBER
            && (*args).tt == T_NUMBER
            && (*args.add(1)).tt == T_NUMBER
        {
            let n = num2unsigned((*arg0).n());
            let v = num2unsigned((*args).n());
            let f = (*args.add(1)).n() as i32;
            let mut w = 1;
            if nparams >= 4 {
                if (*args.add(2)).tt != T_NUMBER {
                    return Ok(-1);
                }
                w = (*args.add(2)).n() as i32;
            }
            if f >= 0 && w > 0 && f + w <= 32 {
                let m = !(0xfffffffeu32.wrapping_shl((w - 1) as u32));
                *res = Value::number(((n & !(m << f)) | ((v & m) << f)) as f64);
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_vclamp(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3
            && nresults <= 1
            && (*arg0).tt == T_VECTOR
            && (*args).tt == T_VECTOR
            && (*args.add(1)).tt == T_VECTOR
        {
            let v = (*arg0).vec();
            let min = (*args).vec();
            let max = (*args.add(1)).vec();
            if min[0] <= max[0] && min[1] <= max[1] && min[2] <= max[2] {
                let c = |x: f32, a: f32, b: f32| {
                    let x = if x < a { a } else { x };
                    if x > b { b } else { x }
                };
                *res = Value::vector(
                    c(v[0], min[0], max[0]),
                    c(v[1], min[1], max[1]),
                    c(v[2], min[2], max[2]),
                );
                return Ok(1);
            }
        }
        Ok(-1)
    }
}

unsafe fn f_vector(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_NUMBER && (*args).tt == T_NUMBER {
            let z = if nparams >= 3 {
                if (*args.add(1)).tt != T_NUMBER {
                    return Ok(-1);
                }
                (*args.add(1)).n()
            } else {
                0.0
            };
            *res = Value::vector((*arg0).n() as f32, (*args).n() as f32, z as f32);
            return Ok(1);
        }
        Ok(-1)
    }
}

macro_rules! vec1 {
    ($name:ident, $f:expr) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            _args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 1 && nresults <= 1 && (*arg0).tt == T_VECTOR {
                    let f: fn([f32; 3]) -> Value = $f;
                    *res = f((*arg0).vec());
                    return Ok(1);
                }
                Ok(-1)
            }
        }
    };
}

macro_rules! vec2 {
    ($name:ident, $f:expr) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_VECTOR && (*args).tt == T_VECTOR
                {
                    let f: fn([f32; 3], [f32; 3]) -> Value = $f;
                    *res = f((*arg0).vec(), (*args).vec());
                    return Ok(1);
                }
                Ok(-1)
            }
        }
    };
}

fn vsign(x: f32) -> f32 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

vec1!(f_vmagnitude, |v| Value::number(
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() as f64
));
vec1!(f_vnormalize, |v| {
    let sum = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let inv = 1.0 / sum.sqrt();
    Value::vector(v[0] * inv, v[1] * inv, v[2] * inv)
});
vec2!(f_vcross, |a, b| Value::vector(
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0]
));
vec2!(f_vdot, |a, b| Value::number(
    (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) as f64
));
vec1!(f_vfloor, |v| Value::vector(
    v[0].floor(),
    v[1].floor(),
    v[2].floor()
));
vec1!(f_vceil, |v| Value::vector(
    v[0].ceil(),
    v[1].ceil(),
    v[2].ceil()
));
vec1!(f_vabs, |v| Value::vector(
    v[0].abs(),
    v[1].abs(),
    v[2].abs()
));
vec1!(f_vsign, |v| Value::vector(
    vsign(v[0]),
    vsign(v[1]),
    vsign(v[2])
));

unsafe fn f_vminmax(
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
    max: bool,
) -> i32 {
    unsafe {
        if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_VECTOR && (*args).tt == T_VECTOR {
            let pick = |a: f32, b: f32| {
                if max {
                    if b > a { b } else { a }
                } else if b < a {
                    b
                } else {
                    a
                }
            };
            let mut r = (*arg0).vec();
            for i in 0..(nparams - 1) as usize {
                let a = args.add(i);
                if (*a).tt != T_VECTOR {
                    return -1;
                }
                let b = (*a).vec();
                r = [pick(r[0], b[0]), pick(r[1], b[1]), pick(r[2], b[2])];
            }
            *res = Value::vector(r[0], r[1], r[2]);
            return 1;
        }
        -1
    }
}

unsafe fn f_vmin(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe { Ok(f_vminmax(res, arg0, nresults, args, nparams, false)) }
}
unsafe fn f_vmax(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe { Ok(f_vminmax(res, arg0, nresults, args, nparams, true)) }
}

unsafe fn f_vlerp(
    _l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> VResult<i32> {
    unsafe {
        if nparams >= 3
            && nresults <= 1
            && (*arg0).tt == T_VECTOR
            && (*args).tt == T_VECTOR
            && (*args.add(1)).tt == T_NUMBER
        {
            let (a, b) = ((*arg0).vec(), (*args).vec());
            let t = (*args.add(1)).n() as f32;
            let lerp = |a: f32, b: f32| if t == 1.0 { b } else { a + (b - a) * t };
            *res = Value::vector(lerp(a[0], b[0]), lerp(a[1], b[1]), lerp(a[2], b[2]));
            return Ok(1);
        }
        Ok(-1)
    }
}

macro_rules! buf_read {
    ($name:ident, $t:ty, $conv:expr) => {
        unsafe fn $name(
            _l: *mut State,
            res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 2 && nresults <= 1 && (*arg0).tt == T_BUFFER && (*args).tt == T_NUMBER
                {
                    let b = (*arg0).buf();
                    let off = (*args).n() as i32;
                    if off as f64 == (*args).n()
                        && off >= 0
                        && (off as usize) + size_of::<$t>() <= (*b).len as usize
                    {
                        let v =
                            std::ptr::read_unaligned((*b).data().add(off as usize) as *const $t);
                        let conv: fn($t) -> f64 = $conv;
                        *res = Value::number(conv(v));
                        return Ok(1);
                    }
                }
                Ok(-1)
            }
        }
    };
}

macro_rules! buf_write {
    ($name:ident, $t:ty, $conv:expr) => {
        unsafe fn $name(
            _l: *mut State,
            _res: *mut Value,
            arg0: *mut Value,
            nresults: i32,
            args: *mut Value,
            nparams: i32,
        ) -> VResult<i32> {
            unsafe {
                if nparams >= 3
                    && nresults <= 0
                    && (*arg0).tt == T_BUFFER
                    && (*args).tt == T_NUMBER
                    && (*args.add(1)).tt == T_NUMBER
                {
                    let b = (*arg0).buf();
                    let off = (*args).n() as i32;
                    if off as f64 == (*args).n()
                        && off >= 0
                        && (off as usize) + size_of::<$t>() <= (*b).len as usize
                    {
                        let conv: fn(f64) -> $t = $conv;
                        std::ptr::write_unaligned(
                            (*b).data().add(off as usize) as *mut $t,
                            conv((*args.add(1)).n()),
                        );
                        return Ok(0);
                    }
                }
                Ok(-1)
            }
        }
    };
}

buf_read!(f_readi8, i8, |v| v as f64);
buf_read!(f_readu8, u8, |v| v as f64);
buf_read!(f_readi16, i16, |v| v as f64);
buf_read!(f_readu16, u16, |v| v as f64);
buf_read!(f_readi32, i32, |v| v as f64);
buf_read!(f_readu32, u32, |v| v as f64);
buf_read!(f_readf32, f32, |v| v as f64);
buf_read!(f_readf64, f64, |v| v);
buf_write!(f_writeu8, u8, |v| num2unsigned(v) as u8);
buf_write!(f_writeu16, u16, |v| num2unsigned(v) as u16);
buf_write!(f_writeu32, u32, num2unsigned);
buf_write!(f_writef32, f32, |v| v as f32);
buf_write!(f_writef64, f64, |v| v);

pub type DirectFn = unsafe extern "C" fn(
    l: *mut State,
    res: *mut Value,
    arg0: *mut Value,
    nresults: i32,
    args: *mut Value,
    nparams: i32,
) -> i32;

pub const DIRECT_ERROR: i32 = i32::MIN;

macro_rules! fastcall_tables {
    ($($id:ident => $f:ident,)*) => {
        pub static FASTCALLS: [Option<FastFn>; 256] = {
            let mut t: [Option<FastFn>; 256] = [None; 256];
            $(t[$id as usize] = Some($f);)*
            t
        };
        pub static DIRECT: [Option<DirectFn>; 256] = {
            let mut t: [Option<DirectFn>; 256] = [None; 256];
            $({
                unsafe extern "C" fn direct(
                    l: *mut State,
                    res: *mut Value,
                    arg0: *mut Value,
                    nresults: i32,
                    args: *mut Value,
                    nparams: i32,
                ) -> i32 {
                    match unsafe { $f(l, res, arg0, nresults, args, nparams) } {
                        Ok(n) => n,
                        Err(status) => DIRECT_ERROR | status as i32,
                    }
                }
                t[$id as usize] = Some(direct);
            })*
            t
        };
    };
}

fastcall_tables! {
    LBF_ASSERT => f_assert,
    LBF_MATH_ABS => f_abs,
    LBF_MATH_ACOS => f_acos,
    LBF_MATH_ASIN => f_asin,
    LBF_MATH_ATAN2 => f_atan2,
    LBF_MATH_ATAN => f_atan,
    LBF_MATH_CEIL => f_ceil,
    LBF_MATH_COSH => f_cosh,
    LBF_MATH_COS => f_cos,
    LBF_MATH_DEG => f_deg,
    LBF_MATH_EXP => f_exp,
    LBF_MATH_FLOOR => f_floor,
    LBF_MATH_FMOD => f_fmod,
    LBF_MATH_LDEXP => f_ldexp,
    LBF_MATH_LOG10 => f_log10,
    LBF_MATH_LOG => f_log,
    LBF_MATH_MAX => f_max,
    LBF_MATH_MIN => f_min,
    LBF_MATH_POW => f_pow,
    LBF_MATH_RAD => f_rad,
    LBF_MATH_SINH => f_sinh,
    LBF_MATH_SIN => f_sin,
    LBF_MATH_SQRT => f_sqrt,
    LBF_MATH_TANH => f_tanh,
    LBF_MATH_TAN => f_tan,
    LBF_BIT32_ARSHIFT => f_arshift,
    LBF_BIT32_BAND => f_band,
    LBF_BIT32_BNOT => f_bnot,
    LBF_BIT32_BOR => f_bor,
    LBF_BIT32_BXOR => f_bxor,
    LBF_BIT32_BTEST => f_btest,
    LBF_BIT32_EXTRACT => f_extract,
    LBF_BIT32_LROTATE => f_lrotate,
    LBF_BIT32_LSHIFT => f_lshift,
    LBF_BIT32_RROTATE => f_rrotate,
    LBF_BIT32_RSHIFT => f_rshift,
    LBF_TYPE => f_type,
    LBF_STRING_BYTE => f_byte,
    LBF_STRING_LEN => f_len,
    LBF_TYPEOF => f_typeof,
    LBF_MATH_CLAMP => f_clamp,
    LBF_MATH_SIGN => f_sign,
    LBF_MATH_ROUND => f_round,
    LBF_RAWGET => f_rawget,
    LBF_RAWEQUAL => f_rawequal,
    LBF_VECTOR => f_vector,
    LBF_BIT32_COUNTLZ => f_countlz,
    LBF_BIT32_COUNTRZ => f_countrz,
    LBF_RAWLEN => f_rawlen,
    LBF_GETMETATABLE => f_getmetatable,
    LBF_TONUMBER => f_tonumber,
    LBF_TOSTRING => f_tostring,
    LBF_BIT32_BYTESWAP => f_byteswap,
    LBF_BUFFER_READI8 => f_readi8,
    LBF_BUFFER_READU8 => f_readu8,
    LBF_BUFFER_WRITEU8 => f_writeu8,
    LBF_BUFFER_READI16 => f_readi16,
    LBF_BUFFER_READU16 => f_readu16,
    LBF_BUFFER_WRITEU16 => f_writeu16,
    LBF_BUFFER_READI32 => f_readi32,
    LBF_BUFFER_READU32 => f_readu32,
    LBF_BUFFER_WRITEU32 => f_writeu32,
    LBF_BUFFER_READF32 => f_readf32,
    LBF_BUFFER_WRITEF32 => f_writef32,
    LBF_BUFFER_READF64 => f_readf64,
    LBF_BUFFER_WRITEF64 => f_writef64,
    LBF_VECTOR_MAGNITUDE => f_vmagnitude,
    LBF_VECTOR_NORMALIZE => f_vnormalize,
    LBF_VECTOR_CROSS => f_vcross,
    LBF_VECTOR_DOT => f_vdot,
    LBF_VECTOR_FLOOR => f_vfloor,
    LBF_VECTOR_CEIL => f_vceil,
    LBF_VECTOR_ABS => f_vabs,
    LBF_VECTOR_SIGN => f_vsign,
    LBF_VECTOR_MIN => f_vmin,
    LBF_VECTOR_MAX => f_vmax,
    LBF_MATH_LERP => f_lerp,
    LBF_VECTOR_LERP => f_vlerp,
    LBF_MATH_ISNAN => f_isnan_real,
    LBF_MATH_ISINF => f_isinf,
    LBF_MATH_ISFINITE => f_isfinite,
    LBF_TABLE_INSERT => f_tinsert,
    LBF_TABLE_UNPACK => f_tunpack,
    LBF_TABLE_CLEAR => f_tclear,
    LBF_TABLE_CREATE => f_tcreate,
    LBF_SELECT_VARARG => f_select,
    LBF_SETMETATABLE => f_setmetatable,
    LBF_RAWSET => f_rawset,
    LBF_STRING_SUB => f_sub,
    LBF_STRING_CHAR => f_char,
    LBF_MATH_FREXP => f_frexp,
    LBF_MATH_MODF => f_modf,
    LBF_BIT32_EXTRACTK => f_extractk,
    LBF_BIT32_REPLACE => f_replace,
    LBF_VECTOR_CLAMP => f_vclamp,
}

pub fn _unused(_: *mut Udata) {}
