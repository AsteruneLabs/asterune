use crate::VResult;
use crate::builtins;
use crate::bytecode::*;
use crate::debug;
use crate::func;
use crate::gc;
use crate::ldo;
use crate::native;
use crate::num;
use crate::object::*;
use crate::state::*;
use crate::string;
use crate::table;
use crate::tm::*;
use crate::value::*;

const MAXTAGLOOP: i32 = 100;

#[inline]
pub unsafe fn tonumber(obj: *const Value) -> Option<f64> {
    unsafe {
        match (*obj).tt {
            T_NUMBER => Some((*obj).n()),
            T_STRING => num::str2d((*(*obj).ts()).as_bytes()),
            _ => None,
        }
    }
}

pub unsafe fn tostring_inplace(l: *mut State, obj: *mut Value) -> VResult<bool> {
    unsafe {
        if (*obj).tt != T_NUMBER {
            return Ok((*obj).tt == T_STRING);
        }
        let n = (*obj).n();
        let u = n as usize;
        if u < 256 && u as f64 == n && !n.is_sign_negative() {
            *obj = Value::string(small_int_str(l, u)?);
            return Ok(true);
        }
        let mut whole = [0; 20];
        let text = if let Some(start) = num::whole2buf(n, &mut whole) {
            string::new_lstr(l, &whole[start..])
        } else {
            let mut buf = std::mem::take(&mut (*(*l).global).numbuf);
            buf.clear();
            num::num2str(n, &mut buf);
            let text = string::new_lstr(l, &buf);
            (*(*l).global).numbuf = buf;
            text
        };
        *obj = Value::string(text?);
        Ok(true)
    }
}

#[inline(always)]
fn nummod(a: f64, b: f64) -> f64 {
    a - (a / b).floor() * b
}

#[inline(always)]
fn numidiv(a: f64, b: f64) -> f64 {
    (a / b).floor()
}

#[inline(always)]
unsafe fn call_tm_luau(
    l: *mut State,
    top: *mut Value,
    ccl: *mut Closure,
    nresults: i32,
) -> VResult<()> {
    unsafe {
        (*l).n_ccalls += 1;
        if (*l).n_ccalls >= LUAI_MAXCCALLS {
            check_cstack(l)?;
        }
        let funcoffset = savestack(l, top);
        let p = (*ccl).p;
        (*p).execcount = (*p).execcount.wrapping_add(1);
        let ci = incr_ci(l)?;
        (*ci).func = top;
        (*ci).p = p;
        (*ci).base = top.add(1);
        (*ci).top = (*l).top.add((*ccl).stacksize as usize);
        (*ci).savedpc = (*p).code.as_mut_ptr();
        (*ci).flags = CALLINFO_RETURN;
        (*ci).nresults = nresults;
        (*ci).errfunc = 0;
        (*l).base = (*ci).base;
        checkstack_for_new_ci(l, (*ccl).stacksize as i32)?;
        let ci = (*l).ci;
        let mut argi = (*l).top;
        let argend = (*l).base.add((*p).numparams as usize);
        while argi < argend {
            *argi = Value::NIL;
            argi = argi.add(1);
        }
        (*l).top = if (*p).is_vararg != 0 { argi } else { (*ci).top };
        execute(l)?;
        (*l).top = restorestack(l, funcoffset).add(nresults as usize);
        (*l).n_ccalls -= 1;
        Ok(())
    }
}

#[inline(always)]
pub unsafe fn call_tm_res(
    l: *mut State,
    res: *mut Value,
    f: *const Value,
    p1: *const Value,
    p2: *const Value,
) -> VResult<*mut Value> {
    unsafe {
        let result = savestack(l, res);
        let top = (*l).top;
        copy_value(top, f);
        copy_value(top.add(1), p1);
        copy_value(top.add(2), p2);
        if (*l).isactive && is_lua((*l).ci) && (*top).is_function() && (*(*top).cl()).is_c == 0 {
            (*l).top = (*l).top.add(3);
            call_tm_luau(l, top, (*top).cl(), 1)?;
        } else {
            checkstack(l, 3)?;
            let func = (*l).top;
            (*l).top = (*l).top.add(3);
            ldo::call(l, func, 1)?;
        }
        let res = restorestack(l, result);
        (*l).top = (*l).top.sub(1);
        copy_value(res, (*l).top);
        Ok(res)
    }
}

#[inline(always)]
unsafe fn call_tm(
    l: *mut State,
    f: *const Value,
    p1: *const Value,
    p2: *const Value,
    p3: *const Value,
) -> VResult<()> {
    unsafe {
        let top = (*l).top;
        copy_value(top, f);
        copy_value(top.add(1), p1);
        copy_value(top.add(2), p2);
        copy_value(top.add(3), p3);
        if (*l).isactive && is_lua((*l).ci) && (*top).is_function() && (*(*top).cl()).is_c == 0 {
            (*l).top = (*l).top.add(4);
            call_tm_luau(l, top, (*top).cl(), 0)
        } else {
            checkstack(l, 4)?;
            let func = (*l).top;
            (*l).top = (*l).top.add(4);
            ldo::call(l, func, 0)
        }
    }
}

pub unsafe fn gettable(
    l: *mut State,
    t: *const Value,
    key: *const Value,
    val: *mut Value,
) -> VResult<()> {
    unsafe { gettable_impl::<false, false>(l, t, key, 0, val) }
}

pub unsafe fn gettable_num(
    l: *mut State,
    t: *const Value,
    key: i32,
    val: *mut Value,
) -> VResult<()> {
    unsafe { gettable_impl::<true, false>(l, t, &Value::number(key as f64), key, val) }
}

#[inline(always)]
unsafe fn gettable_impl<const INTEGER: bool, const STRING: bool>(
    l: *mut State,
    t: *const Value,
    key: *const Value,
    integer: i32,
    val: *mut Value,
) -> VResult<()> {
    unsafe {
        let mut t = t;
        for _ in 0..MAXTAGLOOP {
            let tm;
            if (*t).tt == T_TABLE {
                let h = (*t).h();
                let res = if INTEGER {
                    table::getnum(h, integer)
                } else if STRING {
                    table::getstr(h, (*key).ts())
                } else {
                    table::get(h, &*key)
                };
                if res != table::nilobject() {
                    (*l).cachedslot = table::gval2slot(h, res);
                }
                if !(*res).is_nil() {
                    copy_value(val, res);
                    return Ok(());
                }
                tm = fasttm(l, (*h).metatable, TM_INDEX);
                if tm.is_null() {
                    *val = Value::NIL;
                    return Ok(());
                }
            } else {
                tm = gettmbyobj(l, t, TM_INDEX);
                if (*tm).is_nil() {
                    return Err(debug::indexerror(l, t, key));
                }
            }
            if (*tm).is_function() {
                let (object, key) = (*t, *key);
                call_tm_res(l, val, tm, &object, &key)?;
                return Ok(());
            }
            t = tm;
        }
        Err(debug::runerror(
            l,
            "'__index' chain too long; possible loop",
        ))
    }
}

#[inline]
pub unsafe fn gettable_str(
    l: *mut State,
    t: *const Value,
    key: *const Value,
    val: *mut Value,
) -> VResult<()> {
    unsafe { gettable_impl::<false, true>(l, t, key, 0, val) }
}

#[inline]
pub unsafe fn settable_str(
    l: *mut State,
    t: *const Value,
    key: *const Value,
    val: *const Value,
) -> VResult<()> {
    unsafe { settable_impl::<false, true>(l, t, key, 0, val) }
}

pub unsafe fn settable(
    l: *mut State,
    t: *const Value,
    key: *const Value,
    val: *const Value,
) -> VResult<()> {
    unsafe { settable_impl::<false, false>(l, t, key, 0, val) }
}

pub unsafe fn settable_num(
    l: *mut State,
    t: *const Value,
    key: i32,
    val: *const Value,
) -> VResult<()> {
    unsafe { settable_impl::<true, false>(l, t, &Value::number(key as f64), key, val) }
}

#[inline(always)]
unsafe fn settable_impl<const INTEGER: bool, const STRING: bool>(
    l: *mut State,
    t: *const Value,
    key: *const Value,
    integer: i32,
    val: *const Value,
) -> VResult<()> {
    unsafe {
        let mut t = t;
        for _ in 0..MAXTAGLOOP {
            let tm;
            if (*t).tt == T_TABLE {
                let h = (*t).h();
                let oldval = if INTEGER {
                    table::getnum(h, integer)
                } else if STRING {
                    table::getstr(h, (*key).ts())
                } else {
                    table::get(h, &*key)
                };
                let present = !(*oldval).is_nil();
                let m = if !present {
                    fasttm(l, (*h).metatable, TM_NEWINDEX)
                } else {
                    std::ptr::null()
                };
                if m.is_null() {
                    if (*h).readonly != 0 {
                        return Err(debug::readonlyerror(l));
                    }
                    let newval = if present {
                        oldval as *mut Value
                    } else {
                        table::setslot(l, h, oldval, &*key)?
                    };
                    (*l).cachedslot = table::gval2slot(h, newval);
                    copy_value(newval, val);
                    gc::barrier_t(l, h, val);
                    return Ok(());
                }
                tm = m;
            } else {
                tm = gettmbyobj(l, t, TM_NEWINDEX);
                if (*tm).is_nil() {
                    return Err(debug::indexerror(l, t, key));
                }
            }
            if (*tm).is_function() {
                let (object, key, value) = (*t, *key, *val);
                return call_tm(l, tm, &object, &key, &value);
            }
            t = tm;
        }
        Err(debug::runerror(
            l,
            "'__newindex' chain too long; possible loop",
        ))
    }
}

unsafe fn call_bin_tm(
    l: *mut State,
    p1: *const Value,
    p2: *const Value,
    res: *mut Value,
    event: TMS,
) -> VResult<bool> {
    unsafe {
        let mut tm = gettmbyobj(l, p1, event);
        if (*tm).is_nil() {
            tm = gettmbyobj(l, p2, event);
        }
        if (*tm).is_nil() {
            return Ok(false);
        }
        call_tm_res(l, res, tm, p1, p2)?;
        Ok(true)
    }
}

unsafe fn get_comp_tm(l: *mut State, mt1: *mut Table, mt2: *mut Table, event: TMS) -> *const Value {
    unsafe {
        let tm1 = fasttm(l, mt1, event);
        if tm1.is_null() {
            return std::ptr::null();
        }
        if mt1 == mt2 {
            return tm1;
        }
        let tm2 = fasttm(l, mt2, event);
        if tm2.is_null() {
            return std::ptr::null();
        }
        if (*tm1).raw_equal(&*tm2) {
            tm1
        } else {
            std::ptr::null()
        }
    }
}

unsafe fn call_order_tm(
    l: *mut State,
    p1: *const Value,
    p2: *const Value,
    event: TMS,
    error: bool,
) -> VResult<i32> {
    unsafe {
        let tm1 = gettmbyobj(l, p1, event);
        if (*tm1).is_nil() {
            if error {
                return Err(debug::ordererror(l, p1, p2, event));
            }
            return Ok(-1);
        }
        let tm2 = gettmbyobj(l, p2, event);
        if !(*tm1).raw_equal(&*tm2) {
            if error {
                return Err(debug::ordererror(l, p1, p2, event));
            }
            return Ok(-1);
        }
        call_tm_res(l, (*l).top, tm1, p1, p2)?;
        Ok(!(*(*l).top).is_false() as i32)
    }
}

#[inline]
pub unsafe fn strcmp(ls: *const LString, rs: *const LString) -> std::cmp::Ordering {
    unsafe {
        if ls == rs {
            return std::cmp::Ordering::Equal;
        }
        let (a, b) = ((*ls).data(), (*rs).data());
        let (la, lb) = ((*ls).len as usize, (*rs).len as usize);
        let n = la.min(lb);
        let mut i = 0;
        while i + 8 <= n {
            let x = (a.add(i) as *const u64).read_unaligned();
            let y = (b.add(i) as *const u64).read_unaligned();
            if x != y {
                return u64::from_be(x).cmp(&u64::from_be(y));
            }
            i += 8;
        }
        while i < n {
            let (x, y) = (*a.add(i), *b.add(i));
            if x != y {
                return x.cmp(&y);
            }
            i += 1;
        }
        la.cmp(&lb)
    }
}

pub unsafe fn lessthan(l: *mut State, lv: *const Value, rv: *const Value) -> VResult<bool> {
    unsafe {
        if (*lv).tt != (*rv).tt {
            return Err(debug::ordererror(l, lv, rv, TM_LT));
        }
        match (*lv).tt {
            T_NUMBER => Ok((*lv).n() < (*rv).n()),
            T_STRING => Ok(strcmp((*lv).ts(), (*rv).ts()).is_lt()),
            _ => Ok(call_order_tm(l, lv, rv, TM_LT, true)? != 0),
        }
    }
}

pub unsafe fn lessequal(l: *mut State, lv: *const Value, rv: *const Value) -> VResult<bool> {
    unsafe {
        if (*lv).tt != (*rv).tt {
            return Err(debug::ordererror(l, lv, rv, TM_LE));
        }
        match (*lv).tt {
            T_NUMBER => Ok((*lv).n() <= (*rv).n()),
            T_STRING => Ok(strcmp((*lv).ts(), (*rv).ts()).is_le()),
            _ => {
                let res = call_order_tm(l, lv, rv, TM_LE, false)?;
                if res != -1 {
                    return Ok(res != 0);
                }
                let res = call_order_tm(l, rv, lv, TM_LT, false)?;
                if res == -1 {
                    return Err(debug::ordererror(l, lv, rv, TM_LE));
                }
                Ok(res == 0)
            }
        }
    }
}

pub unsafe fn equalval(l: *mut State, t1: *const Value, t2: *const Value) -> VResult<bool> {
    unsafe {
        let tm = match (*t1).tt {
            T_NIL => return Ok(true),
            T_NUMBER => return Ok((*t1).n() == (*t2).n()),
            T_INTEGER => return Ok((*t1).l() == (*t2).l()),
            T_VECTOR | T_BOOLEAN | T_LIGHTUSERDATA => return Ok((*t1).raw_equal(&*t2)),
            T_USERDATA => {
                let tm = get_comp_tm(l, (*(*t1).u()).metatable, (*(*t2).u()).metatable, TM_EQ);
                if tm.is_null() {
                    return Ok((*t1).v == (*t2).v);
                }
                tm
            }
            T_TABLE => {
                let tm = get_comp_tm(l, (*(*t1).h()).metatable, (*(*t2).h()).metatable, TM_EQ);
                if tm.is_null() {
                    return Ok((*t1).v == (*t2).v);
                }
                tm
            }
            _ => return Ok((*t1).v == (*t2).v),
        };
        call_tm_res(l, (*l).top, tm, t1, t2)?;
        Ok(!(*(*l).top).is_false())
    }
}

#[inline]
pub unsafe fn equalobj(l: *mut State, t1: *const Value, t2: *const Value) -> VResult<bool> {
    unsafe {
        if (*t1).tt != (*t2).tt {
            return Ok(false);
        }
        equalval(l, t1, t2)
    }
}

pub unsafe fn concat(l: *mut State, total: i32, last: i32) -> VResult<()> {
    unsafe {
        let mut total = total;
        let mut last = last;
        if total == 2 {
            let top = (*l).base.add(last as usize + 1);
            let a = top.sub(2);
            let b = top.sub(1);
            let ta = (*a).tt;
            let tb = (*b).tt;
            if (ta == T_STRING || ta == T_NUMBER) && (tb == T_STRING || tb == T_NUMBER) {
                let mut buf_a = [0u8; 20];
                let mut buf_b = [0u8; 20];
                let sa = if ta == T_STRING {
                    Some((*(*a).ts()).as_bytes())
                } else {
                    num::whole2buf((*a).n(), &mut buf_a).map(|s| &buf_a[s..])
                };
                let sb = if tb == T_STRING {
                    Some((*(*b).ts()).as_bytes())
                } else {
                    num::whole2buf((*b).n(), &mut buf_b).map(|s| &buf_b[s..])
                };
                if let (Some(sa), Some(sb)) = (sa, sb) {
                    if sb.is_empty() && ta == T_STRING {
                        return Ok(());
                    }
                    if sa.is_empty() && tb == T_STRING {
                        *a = *b;
                        return Ok(());
                    }
                    let tl = sa.len() + sb.len();
                    if tl <= 128 {
                        let mut short = [0u8; 128];
                        string::copy_bytes(short.as_mut_ptr(), sa.as_ptr(), sa.len());
                        string::copy_bytes(short.as_mut_ptr().add(sa.len()), sb.as_ptr(), sb.len());
                        *a = Value::string(string::new_lstr(l, &short[..tl])?);
                        return Ok(());
                    }
                    if sa.len() > string::MAXSSIZE - sb.len() {
                        return Err(debug::runerror(l, "string length overflow"));
                    }
                    let ts = string::buf_start(l, tl)?;
                    let data = (*ts).data_mut();
                    string::copy_bytes(data, sa.as_ptr(), sa.len());
                    string::copy_bytes(data.add(sa.len()), sb.as_ptr(), sb.len());
                    *a = Value::string(string::buf_finish(l, ts)?);
                    return Ok(());
                }
            }
        }
        loop {
            let top = (*l).base.add(last as usize + 1);
            let mut n = 2;
            let a = top.sub(2);
            let b = top.sub(1);
            if !((*a).tt == T_STRING || (*a).tt == T_NUMBER) || !tostring_inplace(l, b)? {
                if !call_bin_tm(l, a, b, a, TM_CONCAT)? {
                    return Err(debug::concaterror(l, a, b));
                }
            } else if (*(*b).ts()).len == 0 {
                tostring_inplace(l, a)?;
            } else {
                let mut tl = (*(*b).ts()).len as usize;
                n = 1;
                while n < total && tostring_inplace(l, top.sub(n as usize + 1))? {
                    let len = (*(*top.sub(n as usize + 1)).ts()).len as usize;
                    if len > string::MAXSSIZE - tl {
                        return Err(debug::runerror(l, "string length overflow"));
                    }
                    tl += len;
                    n += 1;
                }
                let mut short = [0u8; 64];
                let ts = if tl <= short.len() {
                    std::ptr::null_mut()
                } else {
                    string::buf_start(l, tl)?
                };
                let data = if ts.is_null() {
                    short.as_mut_ptr()
                } else {
                    (*ts).data_mut()
                };
                let mut off = 0;
                for i in (1..=n).rev() {
                    let s = (*top.sub(i as usize)).ts();
                    let len = (*s).len as usize;
                    string::copy_bytes(data.add(off), (*s).data(), len);
                    off += len;
                }
                *top.sub(n as usize) = Value::string(if ts.is_null() {
                    string::new_lstr(l, &short[..tl])?
                } else {
                    string::buf_finish(l, ts)?
                });
            }
            total -= n - 1;
            last -= n - 1;
            if total <= 1 {
                break;
            }
        }
        Ok(())
    }
}

pub unsafe fn doarith(
    l: *mut State,
    ra: *mut Value,
    rb: *const Value,
    rc: *const Value,
    op: TMS,
) -> VResult<()> {
    unsafe {
        let vb = (*rb).tt == T_VECTOR;
        let vc = (*rc).tt == T_VECTOR;
        if vb && vc {
            let (b, c) = ((*rb).vec(), (*rc).vec());
            let r = match op {
                TM_ADD => Some([b[0] + c[0], b[1] + c[1], b[2] + c[2]]),
                TM_SUB => Some([b[0] - c[0], b[1] - c[1], b[2] - c[2]]),
                TM_MUL => Some([b[0] * c[0], b[1] * c[1], b[2] * c[2]]),
                TM_DIV => Some([b[0] / c[0], b[1] / c[1], b[2] / c[2]]),
                TM_IDIV => Some([
                    numidiv(b[0] as f64, c[0] as f64) as f32,
                    numidiv(b[1] as f64, c[1] as f64) as f32,
                    numidiv(b[2] as f64, c[2] as f64) as f32,
                ]),
                TM_UNM => Some([-b[0], -b[1], -b[2]]),
                _ => None,
            };
            if let Some(r) = r {
                *ra = Value::vector(r[0], r[1], r[2]);
                return Ok(());
            }
        } else if vb {
            if let Some(nc) = tonumber(rc) {
                let b = (*rb).vec();
                let nc = nc as f32;
                let r = match op {
                    TM_MUL => Some([b[0] * nc, b[1] * nc, b[2] * nc]),
                    TM_DIV => Some([b[0] / nc, b[1] / nc, b[2] / nc]),
                    TM_IDIV => Some([
                        numidiv(b[0] as f64, nc as f64) as f32,
                        numidiv(b[1] as f64, nc as f64) as f32,
                        numidiv(b[2] as f64, nc as f64) as f32,
                    ]),
                    _ => None,
                };
                if let Some(r) = r {
                    *ra = Value::vector(r[0], r[1], r[2]);
                    return Ok(());
                }
            }
        } else if vc && let Some(nb) = tonumber(rb) {
            let c = (*rc).vec();
            let nb = nb as f32;
            let r = match op {
                TM_MUL => Some([nb * c[0], nb * c[1], nb * c[2]]),
                TM_DIV => Some([nb / c[0], nb / c[1], nb / c[2]]),
                TM_IDIV => Some([
                    numidiv(nb as f64, c[0] as f64) as f32,
                    numidiv(nb as f64, c[1] as f64) as f32,
                    numidiv(nb as f64, c[2] as f64) as f32,
                ]),
                _ => None,
            };
            if let Some(r) = r {
                *ra = Value::vector(r[0], r[1], r[2]);
                return Ok(());
            }
        }
        if let (Some(nb), Some(nc)) = (tonumber(rb), tonumber(rc)) {
            let r = match op {
                TM_ADD => nb + nc,
                TM_SUB => nb - nc,
                TM_MUL => nb * nc,
                TM_DIV => nb / nc,
                TM_IDIV => numidiv(nb, nc),
                TM_MOD => nummod(nb, nc),
                TM_POW => nb.powf(nc),
                TM_UNM => -nb,
                _ => unreachable!(),
            };
            *ra = Value::number(r);
            return Ok(());
        }
        if !call_bin_tm(l, rb, rc, ra, op)? {
            return Err(debug::aritherror(l, rb, rc, op));
        }
        Ok(())
    }
}

pub unsafe fn dolen(l: *mut State, ra: *mut Value, rb: *const Value) -> VResult<()> {
    unsafe {
        let tm = match (*rb).tt {
            T_TABLE => {
                let h = (*rb).h();
                let tm = fasttm(l, (*h).metatable, TM_LEN);
                if tm.is_null() {
                    *ra = Value::number(table::getn(h) as f64);
                    return Ok(());
                }
                tm
            }
            T_STRING => {
                *ra = Value::number((*(*rb).ts()).len as f64);
                return Ok(());
            }
            _ => gettmbyobj(l, rb, TM_LEN),
        };
        if (*tm).is_nil() {
            return Err(debug::typeerror(l, rb, "get length of"));
        }
        let res = call_tm_res(l, ra, tm, rb, table::nilobject())?;
        if !(*res).is_number() {
            return Err(debug::runerror(l, "'__len' must return a number"));
        }
        Ok(())
    }
}

unsafe fn prepare_forn(
    l: *mut State,
    plimit: *mut Value,
    pstep: *mut Value,
    pinit: *mut Value,
) -> VResult<()> {
    unsafe {
        for (p, what) in [(pinit, "initial value"), (plimit, "limit"), (pstep, "step")] {
            if !(*p).is_number() {
                match tonumber(p) {
                    Some(n) => *p = Value::number(n),
                    None => return Err(debug::forerror(l, p, what)),
                }
            }
        }
        Ok(())
    }
}

pub unsafe fn tryfunctm(l: *mut State, func: *mut Value) -> VResult<()> {
    unsafe {
        let tm = gettmbyobj(l, func, TM_CALL);
        if !(*tm).is_function() {
            return Err(debug::typeerror(l, func, "call"));
        }
        let mut p = (*l).top;
        while p > func {
            *p = *p.sub(1);
            p = p.sub(1);
        }
        (*l).top = (*l).top.add(1);
        *func = *tm;
        Ok(())
    }
}

pub unsafe fn getimport(
    l: *mut State,
    env: *mut Table,
    k: *const Value,
    res: *mut Value,
    id: u32,
    propagatenil: bool,
) -> VResult<()> {
    unsafe {
        let count = id >> 30;
        let id0 = ((id >> 20) & 1023) as usize;
        let id1 = ((id >> 10) & 1023) as usize;
        let id2 = (id & 1023) as usize;
        let resp = savestack(l, res);
        let g = Value::table(env);
        gettable(l, &g, k.add(id0), res)?;
        if count < 2 {
            return Ok(());
        }
        let res = restorestack(l, resp);
        if !propagatenil || !(*res).is_nil() {
            gettable(l, res, k.add(id1), res)?;
        }
        if count < 3 {
            return Ok(());
        }
        let res = restorestack(l, resp);
        if !propagatenil || !(*res).is_nil() {
            gettable(l, res, k.add(id2), res)?;
        }
        Ok(())
    }
}

pub unsafe fn finishop(l: *mut State) {
    unsafe {
        let ci = (*l).ci;
        (*ci).flags &= !CALLINFO_OPYIELD;
        let base = (*l).base;
        let mut pc = (*ci).savedpc;
        let insn = *pc.sub(1);
        if insn_op(insn) == LOP_FORGLOOP {
            let ra = base.add(insn_a(insn) as usize);
            *ra.add(2) = *ra.add(3);
            pc = pc.offset(if (*ra.add(3)).is_nil() {
                1
            } else {
                insn_d(insn) as isize
            });
        }
        (*ci).savedpc = pc;
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub unsafe fn execute(l: *mut State) -> VResult<()> {
    unsafe {
        if (*l).singlestep {
            execute_impl::<true, false>(l)?;
            return Ok(());
        }
        let p = (*(*l).ci).p;
        if (!(*p).native.is_null() || (*p).execcount >= native::threshold() && native::ready(l, p))
            && native::run(l)?
        {
            return Ok(());
        }
        execute_impl::<false, false>(l)?;
        Ok(())
    }
}

pub unsafe fn step(l: *mut State) -> VResult<bool> {
    unsafe {
        #[cfg(feature = "bench")]
        crate::bench_backend::STEPS[insn_op(*(*(*l).ci).savedpc) as usize]
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        execute_impl::<false, true>(l)
    }
}

pub unsafe fn interrupt_at(l: *mut State, pc: u32) -> VResult<bool> {
    unsafe { interrupt(l, (*(*(*l).ci).p).code.as_ptr().add(pc as usize)) }
}

#[inline(always)]
pub unsafe fn native_call(l: *mut State, pc: u32) -> VResult<u32> {
    unsafe {
        use native::{EXIT_DONE, EXIT_FRAME};
        let caller = (*(*l).ci).p;
        let at = (*caller).code.as_ptr().add(pc as usize);
        let insn = *at;
        let mut ra = (*l).base.add(insn_a(insn) as usize);
        let nparams = insn_b(insn) as i32 - 1;
        let nresults = insn_c(insn) as i32 - 1;
        let mut argtop = if nparams == LUA_MULTRET {
            (*l).top
        } else {
            ra.add(1 + nparams as usize)
        };
        (*(*l).ci).savedpc = at.add(1);
        if !(*ra).is_function() {
            let off = savestack(l, ra);
            let topoff = savestack(l, argtop);
            (*l).top = argtop;
            tryfunctm(l, ra)?;
            ra = restorestack(l, off);
            argtop = restorestack(l, topoff).add(1);
        }
        let ccl = (*ra).cl();
        let ci = incr_ci(l)?;
        (*ci).func = ra;
        (*ci).p = if (*ccl).is_c != 0 {
            std::ptr::null_mut()
        } else {
            (*ccl).p
        };
        (*ci).base = ra.add(1);
        (*ci).top = argtop.add((*ccl).stacksize as usize);
        (*ci).savedpc = std::ptr::null();
        (*ci).flags = 0;
        (*ci).nresults = nresults;
        (*ci).errfunc = 0;
        (*l).base = (*ci).base;
        (*l).top = argtop;
        checkstack_for_new_ci(l, (*ccl).stacksize as i32)?;
        let ci = (*l).ci;
        if (*ccl).is_c == 0 {
            let p = (*ccl).p;
            (*p).execcount = (*p).execcount.wrapping_add(1);
            let mut argi = (*l).top;
            let argend = (*l).base.add((*p).numparams as usize);
            while argi < argend {
                *argi = Value::NIL;
                argi = argi.add(1);
            }
            (*l).top = if (*p).is_vararg != 0 { argi } else { (*ci).top };
            (*ci).savedpc = (*p).code.as_ptr();
            if (*p).native.is_null() && (*p).execcount >= native::threshold() {
                native::ready(l, p);
            }
            return Ok(EXIT_FRAME);
        }
        let f = (*(*ccl).native()).f.unwrap_unchecked();
        let n = f(l)?;
        if n < 0 {
            return Ok(EXIT_DONE);
        }
        finish_native_call(l, n, nresults);
        Ok(if (*caller).native.is_null() {
            EXIT_FRAME
        } else {
            native::CONTINUE
        })
    }
}

#[inline(always)]
unsafe fn finish_native_call(l: *mut State, n: i32, nresults: i32) {
    unsafe {
        let ci = (*l).ci;
        let cip = ci.sub(1);
        let mut res = (*ci).func;
        let mut vali = (*l).top.sub(n as usize);
        let valend = (*l).top;
        let mut i = nresults;
        while i != 0 && vali < valend {
            copy_value(res, vali);
            res = res.add(1);
            vali = vali.add(1);
            i -= 1;
        }
        while i > 0 {
            *res = Value::NIL;
            res = res.add(1);
            i -= 1;
        }
        (*l).ci = cip;
        (*l).base = (*cip).base;
        (*l).top = if nresults == LUA_MULTRET {
            res
        } else {
            (*cip).top
        };
    }
}

pub unsafe fn native_return(l: *mut State, pc: u32) -> VResult<u32> {
    unsafe {
        use native::{EXIT_DONE, EXIT_RETURN};
        let at = (*(*(*l).ci).p).code.as_ptr().add(pc as usize);
        let insn = *at;
        let ra = (*l).base.add(insn_a(insn) as usize);
        let b = insn_b(insn) as i32 - 1;
        let ci = (*l).ci;
        let cip = ci.sub(1);
        let mut res = (*ci).func;
        let mut vali = ra;
        let valend = if b == LUA_MULTRET {
            (*l).top
        } else {
            ra.add(b as usize)
        };
        let nresults = (*ci).nresults;
        let mut i = nresults;
        while i != 0 && vali < valend {
            copy_value(res, vali);
            res = res.add(1);
            vali = vali.add(1);
            i -= 1;
        }
        while i > 0 {
            *res = Value::NIL;
            res = res.add(1);
            i -= 1;
        }
        (*l).ci = cip;
        (*l).base = (*cip).base;
        (*l).top = if nresults == LUA_MULTRET {
            res
        } else {
            (*cip).top
        };
        Ok(if (*ci).flags & CALLINFO_RETURN != 0 {
            EXIT_DONE
        } else {
            EXIT_RETURN
        })
    }
}

macro_rules! dispatch_err {
    ($e:expr) => {
        return Err($e)
    };
}

#[inline(always)]
pub unsafe fn safepoint_due(l: *mut State) -> bool {
    unsafe {
        let g = (*l).global;
        (*g).interrupt_countdown -= 1;
        (*g).interrupt_countdown < 0
    }
}

#[inline(never)]
unsafe fn interrupt(l: *mut State, pc: *const u32) -> VResult<bool> {
    unsafe {
        let g = (*l).global;
        let Some(f) = (*g).cb.interrupt else {
            (*g).interrupt_countdown = i32::MAX;
            return Ok(false);
        };
        (*g).interrupt_countdown = (*g).interrupt_stride - 1;
        (*(*l).ci).savedpc = pc.add(1);
        ldo::catch(|| f(l, -1))?;
        if (*l).status != 0 {
            (*(*l).ci).savedpc = (*(*l).ci).savedpc.sub(1);
            return Ok(true);
        }
        Ok(false)
    }
}

#[inline(always)]
unsafe fn table_getstr_cached(h: *mut Table, key: *mut LString, code: *mut u32) -> *const Value {
    unsafe {
        let slot = (insn_c(*code) & (*h).nodemask8 as u32) as usize;
        let n = (*h).node.add(slot);
        let key_v = Value::string(key).v;
        if (*n).key.tt() == T_STRING && (*n).key.v == key_v && !(*n).val.is_nil() {
            return &raw const (*n).val;
        }
        let res = table::getstr(h, key);
        if res != table::nilobject() {
            let s = table::gval2slot(h, res) as u8 as u32;
            *code = (s << 24) | (0x00ff_ffff & *code);
        }
        res
    }
}

#[inline]
pub unsafe fn host_get(
    l: *mut State,
    u: *mut Udata,
    key: *mut LString,
    ra: isize,
    code: *mut u32,
) -> VResult<bool> {
    unsafe {
        let class = (*u).class;
        let v = table_getstr_cached((*class).getters, key, code);
        if (*v).tt == T_LIGHTUSERDATA && (*v).light_tag() == HOST_ACCESSOR_TAG {
            let accessor = (*v).p() as *const HostAccessor;
            if (*l).stack_last.offset_from((*l).top) <= LUA_MINSTACK as isize {
                growstack(l, LUA_MINSTACK)?;
            }
            ((*accessor).f)((*accessor).data, l, u)?;
            let ci = (*l).ci;
            copy_value(restorestack(l, ra), (*l).top.sub(1));
            (*ci).top = (*l).base.add((*(*ci).p).maxstacksize as usize);
            (*l).top = (*ci).top;
            return Ok(true);
        }
        if !(*v).is_nil() {
            *restorestack(l, ra) = *v;
            return Ok(true);
        }
        let m = table::getstr((*class).methods, key);
        if !(*m).is_nil() {
            *restorestack(l, ra) = *m;
            return Ok(true);
        }
        Ok(false)
    }
}

#[inline]
pub unsafe fn host_set(
    l: *mut State,
    u: *mut Udata,
    key: *mut LString,
    value: *const Value,
    code: *mut u32,
) -> VResult<bool> {
    unsafe {
        let v = table_getstr_cached((*(*u).class).setters, key, code);
        if (*v).tt == T_LIGHTUSERDATA && (*v).light_tag() == HOST_ACCESSOR_TAG {
            let accessor = (*v).p() as *const HostAccessor;
            let value = *value;
            if (*l).stack_last.offset_from((*l).top) <= LUA_MINSTACK as isize {
                growstack(l, LUA_MINSTACK)?;
            }
            *(*l).top = value;
            (*l).top = (*l).top.add(1);
            ((*accessor).f)((*accessor).data, l, u)?;
            let ci = (*l).ci;
            (*ci).top = (*l).base.add((*(*ci).p).maxstacksize as usize);
            (*l).top = (*ci).top;
            return Ok(true);
        }
        Ok(false)
    }
}

#[allow(unused_assignments)]
unsafe fn execute_impl<const SINGLE_STEP: bool, const ONE: bool>(l: *mut State) -> VResult<bool> {
    unsafe {
        let mut cl: *mut Closure;
        let mut base: *mut Value;
        let mut k: *const Value;
        let mut pc: *const u32;

        macro_rules! reload {
            () => {{
                pc = (*(*l).ci).savedpc;
                cl = curr_func(l);
                base = (*l).base;
                k = (*(*cl).p).k.as_ptr();
            }};
        }
        reload!();

        macro_rules! enter_native {
            () => {{
                (*(*l).ci).savedpc = pc;
                if native::run(l)? {
                    return Ok(true);
                }
                reload!();
            }};
        }
        macro_rules! back_edge {
            () => {
                if !SINGLE_STEP && !ONE {
                    let p = (*(*cl).p).execcount.wrapping_add(1);
                    (*(*cl).p).execcount = p;
                    if p >= native::HOT {
                        std::hint::cold_path();
                        if native::ready(l, (*cl).p) {
                            enter_native!();
                        }
                    }
                }
            };
        }

        macro_rules! reg {
            ($i:expr) => {
                base.add($i as usize)
            };
        }
        macro_rules! kv {
            ($i:expr) => {
                k.add($i as usize)
            };
        }
        macro_rules! uv {
            ($i:expr) => {
                (*cl).upval($i as usize)
            };
        }
        macro_rules! protect {
            ($e:expr) => {{
                (*(*l).ci).savedpc = pc;
                let r = $e;
                base = (*l).base;
                r
            }};
        }
        macro_rules! protect_pc {
            () => {
                (*(*l).ci).savedpc = pc;
            };
        }
        macro_rules! vm_interrupt {
            () => {
                if safepoint_due(l) {
                    std::hint::cold_path();
                    if interrupt(l, pc)? {
                        return Ok(true);
                    }
                    base = (*l).base;
                }
            };
        }
        macro_rules! check_gc {
            () => {
                if gc::needs_gc(l) {
                    std::hint::cold_path();
                    (*(*l).ci).savedpc = pc;
                    gc::step(l, true);
                    base = (*l).base;
                }
            };
        }
        macro_rules! patch_c {
            ($p:expr, $slot:expr) => {{
                let p = $p as *mut u32;
                *p = (($slot as u8 as u32) << 24) | (0x00ff_ffff & *p);
            }};
        }

        macro_rules! vfast {
            (vadd, $rb:expr, $rc:expr) => {
                vec_binop((*cl).p, pc, $rb, $rc, |a, b| a + b, false)
            };
            (vsub, $rb:expr, $rc:expr) => {
                vec_binop((*cl).p, pc, $rb, $rc, |a, b| a - b, false)
            };
            (vmul, $rb:expr, $rc:expr) => {
                vec_binop((*cl).p, pc, $rb, $rc, |a, b| a * b, true)
            };
            (vdiv, $rb:expr, $rc:expr) => {
                vec_binop((*cl).p, pc, $rb, $rc, |a, b| a / b, true)
            };
            (vmulk, $rb:expr, $rc:expr) => {
                vec_scale((*cl).p, pc, $rb, $rc, |a, b| a * b)
            };
            (vdivk, $rb:expr, $rc:expr) => {
                vec_scale((*cl).p, pc, $rb, $rc, |a, b| a / b)
            };
            (none, $rb:expr, $rc:expr) => {
                None
            };
        }
        macro_rules! arith {
            ($f:expr, $v:ident, $tm:expr) => {{
                let insn = *pc;
                pc = pc.add(1);
                let ra = reg!(insn_a(insn));
                let rb = reg!(insn_b(insn));
                let rc = reg!(insn_c(insn));
                if (*rb).tt == T_NUMBER && (*rc).tt == T_NUMBER {
                    let f: fn(f64, f64) -> f64 = $f;
                    *ra = Value::number(f((*rb).n(), (*rc).n()));
                } else if let Some(v) = vfast!($v, rb, rc) {
                    *ra = v;
                } else {
                    std::hint::cold_path();
                    protect!(doarith(l, ra, rb, rc, $tm))?;
                }
            }};
        }
        macro_rules! arithk {
            ($f:expr, $v:ident, $tm:expr) => {{
                let insn = *pc;
                pc = pc.add(1);
                let ra = reg!(insn_a(insn));
                let rb = reg!(insn_b(insn));
                let kc = kv!(insn_c(insn));
                if (*rb).tt == T_NUMBER {
                    let f: fn(f64, f64) -> f64 = $f;
                    *ra = Value::number(f((*rb).n(), (*kc).n()));
                } else if let Some(v) = vfast!($v, rb, kc) {
                    *ra = v;
                } else {
                    std::hint::cold_path();
                    protect!(doarith(l, ra, rb, kc, $tm))?;
                }
            }};
        }

        loop {
            if SINGLE_STEP && let Some(hook) = (*(*l).global).cb.debugstep {
                let op = insn_op(*pc);
                if op != LOP_PREPVARARGS && op != LOP_BREAK {
                    (*(*l).ci).savedpc = pc;
                    crate::debug::call_hook(l, hook, std::ptr::null_mut());
                    base = (*l).base;
                    if (*l).status != 0 {
                        return Ok(true);
                    }
                }
            }
            let mut op = insn_op(*pc);
            'dispatch: loop {
                match op {
                    LOP_NOP => {
                        pc = pc.add(1);
                    }
                    LOP_BREAK => {
                        let p = (*(*l).ci).p;
                        let orig = (*p).debuginsn[pc.offset_from((*p).code.as_mut_ptr()) as usize];
                        if let Some(hook) = (*(*l).global).cb.debugbreak {
                            (*(*l).ci).savedpc = pc;
                            crate::debug::call_hook(l, hook, std::ptr::null_mut());
                            base = (*l).base;
                            if (*l).status != 0 {
                                return Ok(true);
                            }
                        }
                        op = orig;
                        continue 'dispatch;
                    }
                    LOP_LOADNIL => {
                        let insn = *pc;
                        pc = pc.add(1);
                        *reg!(insn_a(insn)) = Value::NIL;
                    }
                    LOP_LOADB => {
                        let insn = *pc;
                        pc = pc.add(1);
                        *reg!(insn_a(insn)) = Value::boolean(insn_b(insn) != 0);
                        pc = pc.add(insn_c(insn) as usize);
                    }
                    LOP_LOADN => {
                        let insn = *pc;
                        pc = pc.add(1);
                        *reg!(insn_a(insn)) = Value::number(insn_d(insn) as f64);
                    }
                    LOP_LOADK => {
                        let insn = *pc;
                        pc = pc.add(1);
                        *reg!(insn_a(insn)) = *kv!(insn_d(insn));
                    }
                    LOP_MOVE => {
                        let insn = *pc;
                        pc = pc.add(1);
                        *reg!(insn_a(insn)) = *reg!(insn_b(insn));
                    }
                    LOP_GETGLOBAL => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let ra = reg!(insn_a(insn));
                        let kv = kv!(aux);
                        let h = (*cl).env;
                        let slot = (insn_c(insn) & (*h).nodemask8 as u32) as usize;
                        let n = (*h).node.add(slot);
                        if (*n).key.tt() == T_STRING && (*n).key.v == (*kv).v && !(*n).val.is_nil()
                        {
                            *ra = (*n).val;
                        } else {
                            let g = Value::table(h);
                            (*l).cachedslot = slot as i32;
                            protect!(gettable(l, &g, kv, ra))?;
                            patch_c!(pc.sub(2), (*l).cachedslot);
                        }
                    }
                    LOP_SETGLOBAL => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let ra = reg!(insn_a(insn));
                        let kv = kv!(aux);
                        let h = (*cl).env;
                        let slot = (insn_c(insn) & (*h).nodemask8 as u32) as usize;
                        let n = (*h).node.add(slot);
                        if (*n).key.tt() == T_STRING
                            && (*n).key.v == (*kv).v
                            && !(*n).val.is_nil()
                            && (*h).readonly == 0
                        {
                            (*n).val = *ra;
                            gc::barrier_t(l, h, ra);
                        } else {
                            let g = Value::table(h);
                            (*l).cachedslot = slot as i32;
                            protect!(settable(l, &g, kv, ra))?;
                            patch_c!(pc.sub(2), (*l).cachedslot);
                        }
                    }
                    LOP_GETUPVAL => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ur = uv!(insn_b(insn));
                        let v = if (*ur).tt == T_UPVAL {
                            (*(*ur).uv()).v
                        } else {
                            ur
                        };
                        *reg!(insn_a(insn)) = *v;
                    }
                    LOP_SETUPVAL => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let ur = uv!(insn_b(insn));
                        let uvp = (*ur).uv();
                        *(*uvp).v = *ra;
                        gc::barrier(l, uvp, ra);
                    }
                    LOP_CLOSEUPVALS => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        if !(*l).openupval.is_null() && (*(*l).openupval).v >= ra {
                            func::close_upvals(l, ra);
                        }
                    }
                    LOP_GETIMPORT => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let kv = kv!(insn_d(insn));
                        if !(*kv).is_nil() && (*(*cl).env).safeenv != 0 {
                            *ra = *kv;
                            pc = pc.add(1);
                        } else {
                            let aux = *pc;
                            pc = pc.add(1);
                            protect!(getimport(l, (*cl).env, k, ra, aux, false))?;
                        }
                    }
                    LOP_GETTABLEKS | LOP_GETUDATAKS => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let kv = kv!(if op == LOP_GETUDATAKS {
                            aux & 0xffff
                        } else {
                            aux
                        });
                        if (*rb).tt == T_TABLE {
                            let h = (*rb).h();
                            let slot = (insn_c(insn) & (*h).nodemask8 as u32) as usize;
                            let n = (*h).node.add(slot);
                            if (*n).key.tt() == T_STRING
                                && (*n).key.v == (*kv).v
                                && !(*n).val.is_nil()
                            {
                                *ra = (*n).val;
                            } else if (*h).metatable.is_null() {
                                let res = table::getstr(h, (*kv).ts());
                                if res != table::nilobject() {
                                    patch_c!(pc.sub(2), table::gval2slot(h, res));
                                }
                                *ra = *res;
                            } else {
                                (*l).cachedslot = slot as i32;
                                protect!(gettable(l, rb, kv, ra))?;
                                patch_c!(pc.sub(2), (*l).cachedslot);
                            }
                        } else if (*rb).tt == T_VECTOR {
                            let s = (*kv).ts();
                            let ic = ((*s).byte0() | b' ').wrapping_sub(b'x');
                            if ic < 3 && (*s).len == 1 {
                                *ra = Value::number((*rb).vec()[ic as usize] as f64);
                                if op == LOP_GETTABLEKS && native::observing((*cl).p) {
                                    native::note_site((*cl).p, pc.sub(2), native::SITE_VECTORS);
                                }
                            } else {
                                protect!(gettable(l, rb, kv, ra))?;
                            }
                        } else if (*rb).tt == T_USERDATA && !(*(*rb).u()).class.is_null() {
                            protect_pc!();
                            let done = host_get(
                                l,
                                (*rb).u(),
                                (*kv).ts(),
                                savestack(l, ra),
                                pc.sub(2) as *mut u32,
                            )?;
                            base = (*l).base;
                            if !done {
                                let (rb, ra) = (reg!(insn_b(insn)), reg!(insn_a(insn)));
                                protect!(gettable(l, rb, kv, ra))?;
                            }
                        } else {
                            protect!(gettable(l, rb, kv, ra))?;
                        }
                    }
                    LOP_SETTABLEKS | LOP_SETUDATAKS => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let kv = kv!(if op == LOP_SETUDATAKS {
                            aux & 0xffff
                        } else {
                            aux
                        });
                        if (*rb).tt == T_TABLE {
                            let h = (*rb).h();
                            let slot = (insn_c(insn) & (*h).nodemask8 as u32) as usize;
                            let n = (*h).node.add(slot);
                            if (*n).key.tt() == T_STRING
                                && (*n).key.v == (*kv).v
                                && !(*n).val.is_nil()
                                && (*h).readonly == 0
                            {
                                (*n).val = *ra;
                                gc::barrier_t(l, h, ra);
                            } else if fastnotm((*h).metatable, TM_NEWINDEX) && (*h).readonly == 0 {
                                protect_pc!();
                                let res = table::setstr(l, h, (*kv).ts())?;
                                patch_c!(pc.sub(2), table::gval2slot(h, res));
                                *res = *ra;
                                gc::barrier_t(l, h, ra);
                            } else {
                                (*l).cachedslot = slot as i32;
                                protect!(settable(l, rb, kv, ra))?;
                                patch_c!(pc.sub(2), (*l).cachedslot);
                            }
                        } else if (*rb).tt == T_USERDATA && !(*(*rb).u()).class.is_null() {
                            protect_pc!();
                            let done =
                                host_set(l, (*rb).u(), (*kv).ts(), ra, pc.sub(2) as *mut u32)?;
                            base = (*l).base;
                            if !done {
                                let (rb, ra) = (reg!(insn_b(insn)), reg!(insn_a(insn)));
                                protect!(settable(l, rb, kv, ra))?;
                            }
                        } else {
                            protect!(settable(l, rb, kv, ra))?;
                        }
                    }
                    LOP_GETTABLE => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let rc = reg!(insn_c(insn));
                        if (*rb).tt == T_TABLE && (*rc).tt == T_NUMBER {
                            let h = (*rb).h();
                            let indexd = (*rc).n();
                            let index = indexd as i32;
                            if (index as u32).wrapping_sub(1) < (*h).sizearray as u32
                                && (*h).metatable.is_null()
                                && index as f64 == indexd
                            {
                                *ra = *(*h).array.add(index as usize - 1);
                                break 'dispatch;
                            }
                        }
                        protect!(gettable(l, rb, rc, ra))?;
                    }
                    LOP_SETTABLE => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let rc = reg!(insn_c(insn));
                        if (*rb).tt == T_TABLE && (*rc).tt == T_NUMBER {
                            let h = (*rb).h();
                            let indexd = (*rc).n();
                            let index = indexd as i32;
                            if (index as u32).wrapping_sub(1) < (*h).sizearray as u32
                                && (*h).metatable.is_null()
                                && (*h).readonly == 0
                                && index as f64 == indexd
                            {
                                *(*h).array.add(index as usize - 1) = *ra;
                                gc::barrier_t(l, h, ra);
                                break 'dispatch;
                            }
                        }
                        protect!(settable(l, rb, rc, ra))?;
                    }
                    LOP_GETTABLEN => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let c = insn_c(insn);
                        if (*rb).tt == T_TABLE {
                            let h = (*rb).h();
                            if c < (*h).sizearray as u32 && (*h).metatable.is_null() {
                                *ra = *(*h).array.add(c as usize);
                                break 'dispatch;
                            }
                        }
                        let n = Value::number((c + 1) as f64);
                        protect!(gettable(l, rb, &n, ra))?;
                    }
                    LOP_SETTABLEN => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let c = insn_c(insn);
                        if (*rb).tt == T_TABLE {
                            let h = (*rb).h();
                            if c < (*h).sizearray as u32
                                && (*h).metatable.is_null()
                                && (*h).readonly == 0
                            {
                                *(*h).array.add(c as usize) = *ra;
                                gc::barrier_t(l, h, ra);
                                break 'dispatch;
                            }
                        }
                        let n = Value::number((c + 1) as f64);
                        protect!(settable(l, rb, &n, ra))?;
                    }
                    LOP_NEWCLOSURE => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let pv = (*(*(*l).ci).p).p[insn_d(insn) as usize];
                        protect_pc!();
                        let ncl = func::new_lclosure(l, (*pv).nups as usize, (*cl).env, pv)?;
                        *reg!(insn_a(insn)) = Value::closure(ncl);
                        for ui in 0..(*pv).nups as usize {
                            let uinsn = *pc;
                            pc = pc.add(1);
                            match insn_a(uinsn) {
                                LCT_VAL => *(*ncl).upval(ui) = *reg!(insn_b(uinsn)),
                                LCT_REF => {
                                    let uvo = func::find_upval(l, reg!(insn_b(uinsn)))?;
                                    *(*ncl).upval(ui) = Value::upval(uvo);
                                }
                                _ => *(*ncl).upval(ui) = *uv!(insn_b(uinsn)),
                            }
                        }
                        protect!(gc::check_gc(l));
                    }
                    LOP_NAMECALL | LOP_NAMECALLUDATA => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let mut ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        let kv = kv!(if op == LOP_NAMECALLUDATA {
                            aux & 0xffff
                        } else {
                            aux
                        });
                        if (*rb).tt == T_TABLE {
                            let h = (*rb).h();
                            let n = (*h)
                                .node
                                .add(((*(*kv).ts()).hash & ((*h).sizenode() - 1) as u32) as usize);
                            let mut mt: *const Value = std::ptr::null();
                            if (*n).key.tt() == T_STRING
                                && (*n).key.v == (*kv).v
                                && !(*n).val.is_nil()
                            {
                                let f = (*n).val;
                                *ra.add(1) = *rb;
                                *ra = f;
                            } else if (*n).key.next() == 0
                                && {
                                    mt = fasttm(l, (*h).metatable, TM_INDEX);
                                    !mt.is_null()
                                }
                                && (*mt).tt == T_TABLE
                                && {
                                    let mh = (*mt).h();
                                    let mtn = (*mh)
                                        .node
                                        .add((insn_c(insn) & (*mh).nodemask8 as u32) as usize);
                                    if (*mtn).key.tt() == T_STRING
                                        && (*mtn).key.v == (*kv).v
                                        && !(*mtn).val.is_nil()
                                    {
                                        let f = (*mtn).val;
                                        *ra.add(1) = *rb;
                                        *ra = f;
                                        true
                                    } else {
                                        false
                                    }
                                }
                            {
                            } else {
                                let self_ = *rb;
                                *ra.add(1) = self_;
                                (*l).cachedslot = insn_c(insn) as i32;
                                protect!(gettable(l, &self_, kv, ra))?;
                                patch_c!(pc.sub(2), (*l).cachedslot);
                                ra = reg!(insn_a(insn));
                                if (*ra).is_nil() {
                                    dispatch_err!(debug::methoderror(l, ra.add(1), (*kv).ts()));
                                }
                            }
                        } else {
                            let mt = if (*rb).tt == T_USERDATA {
                                (*(*rb).u()).metatable
                            } else {
                                (*(*l).global).mt[(*rb).tt as usize]
                            };
                            let fnc = fasttm(l, mt, TM_NAMECALL);
                            let host_method =
                                if (*rb).tt == T_USERDATA && !(*(*rb).u()).class.is_null() {
                                    table::getstr((*(*(*rb).u()).class).methods, (*kv).ts())
                                } else {
                                    std::ptr::null()
                                };
                            if !fnc.is_null() {
                                let f = *fnc;
                                *ra.add(1) = *rb;
                                *ra = f;
                                (*l).namecall = (*kv).ts();
                            } else if !host_method.is_null() && !(*host_method).is_nil() {
                                let f = *host_method;
                                *ra.add(1) = *rb;
                                *ra = f;
                            } else {
                                let tmi = fasttm(l, mt, TM_INDEX);
                                let mut done = false;
                                if !tmi.is_null() && (*tmi).tt == T_TABLE {
                                    let h = (*tmi).h();
                                    let slot = (insn_c(insn) & (*h).nodemask8 as u32) as usize;
                                    let n = (*h).node.add(slot);
                                    if (*n).key.tt() == T_STRING
                                        && (*n).key.v == (*kv).v
                                        && !(*n).val.is_nil()
                                    {
                                        let f = (*n).val;
                                        *ra.add(1) = *rb;
                                        *ra = f;
                                        done = true;
                                    } else {
                                        (*l).cachedslot = slot as i32;
                                    }
                                }
                                if !done {
                                    let self_ = *rb;
                                    *ra.add(1) = self_;
                                    protect!(gettable(l, &self_, kv, ra))?;
                                    if !tmi.is_null() && (*tmi).tt == T_TABLE {
                                        patch_c!(pc.sub(2), (*l).cachedslot);
                                    }
                                    ra = reg!(insn_a(insn));
                                    if (*ra).is_nil() {
                                        dispatch_err!(debug::methoderror(l, ra.add(1), (*kv).ts()));
                                    }
                                }
                            }
                        }
                    }
                    LOP_CALL | LOP_CALLFB => {
                        vm_interrupt!();
                        let insn = *pc;
                        pc = pc.add(if op == LOP_CALLFB { 2 } else { 1 });
                        let mut ra = reg!(insn_a(insn));
                        let nparams = insn_b(insn) as i32 - 1;
                        let nresults = insn_c(insn) as i32 - 1;
                        let mut argtop = if nparams == LUA_MULTRET {
                            (*l).top
                        } else {
                            ra.add(1 + nparams as usize)
                        };
                        if !(*ra).is_function() {
                            protect_pc!();
                            let off = savestack(l, ra);
                            let topoff = savestack(l, argtop);
                            (*l).top = argtop;
                            tryfunctm(l, ra)?;
                            ra = restorestack(l, off);
                            argtop = restorestack(l, topoff).add(1);
                        }
                        let ccl = (*ra).cl();
                        (*(*l).ci).savedpc = pc;
                        let ci = incr_ci(l)?;
                        (*ci).func = ra;
                        (*ci).p = if (*ccl).is_c != 0 {
                            std::ptr::null_mut()
                        } else {
                            (*ccl).p
                        };
                        (*ci).base = ra.add(1);
                        (*ci).top = argtop.add((*ccl).stacksize as usize);
                        (*ci).savedpc = std::ptr::null();
                        (*ci).flags = 0;
                        (*ci).nresults = nresults;
                        (*ci).errfunc = 0;
                        (*l).base = (*ci).base;
                        (*l).top = argtop;
                        checkstack_for_new_ci(l, (*ccl).stacksize as i32)?;
                        let ci = (*l).ci;
                        if (*ccl).is_c == 0 {
                            let p = (*ccl).p;
                            if op == LOP_CALL && native::observing_calls((*cl).p) {
                                native::note_callee((*cl).p, pc.sub(1), (*p).uid);
                            }
                            (*p).execcount = (*p).execcount.wrapping_add(1);
                            let mut argi = (*l).top;
                            let argend = (*l).base.add((*p).numparams as usize);
                            while argi < argend {
                                *argi = Value::NIL;
                                argi = argi.add(1);
                            }
                            (*l).top = if (*p).is_vararg != 0 { argi } else { (*ci).top };
                            pc = (*p).code.as_mut_ptr();
                            cl = ccl;
                            base = (*l).base;
                            k = (*p).k.as_ptr();
                            if !SINGLE_STEP
                                && !ONE
                                && (!(*p).native.is_null()
                                    || (*p).execcount >= native::threshold() && native::ready(l, p))
                            {
                                enter_native!();
                            }
                        } else {
                            let f = (*(*ccl).native()).f.unwrap_unchecked();
                            let n = f(l)?;
                            if n < 0 {
                                return Ok(true);
                            }
                            finish_native_call(l, n, nresults);
                            base = (*l).base;
                        }
                    }
                    LOP_RETURN => {
                        vm_interrupt!();
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = base.add(insn_a(insn) as usize);
                        let b = insn_b(insn) as i32 - 1;
                        let ci = (*l).ci;
                        let cip = ci.sub(1);
                        let mut res = (*ci).func;
                        let mut vali = ra;
                        let valend = if b == LUA_MULTRET {
                            (*l).top
                        } else {
                            ra.add(b as usize)
                        };
                        let nresults = (*ci).nresults;
                        let mut i = nresults;
                        while i != 0 && vali < valend {
                            *res = *vali;
                            res = res.add(1);
                            vali = vali.add(1);
                            i -= 1;
                        }
                        while i > 0 {
                            *res = Value::NIL;
                            res = res.add(1);
                            i -= 1;
                        }
                        (*l).ci = cip;
                        (*l).base = (*cip).base;
                        (*l).top = if nresults == LUA_MULTRET {
                            res
                        } else {
                            (*cip).top
                        };
                        if (*ci).flags & CALLINFO_RETURN != 0 {
                            return Ok(true);
                        }
                        pc = (*cip).savedpc;
                        cl = (*(*cip).func).cl();
                        base = (*l).base;
                        k = (*(*cip).p).k.as_ptr();
                        if !SINGLE_STEP && !ONE && !(*(*cip).p).native.is_null() {
                            enter_native!();
                        }
                    }
                    LOP_JUMP => {
                        let insn = *pc;
                        pc = pc.offset(1 + insn_d(insn) as isize);
                    }
                    LOP_JUMPIF => {
                        let insn = *pc;
                        pc = pc.add(1);
                        if !(*reg!(insn_a(insn))).is_false() {
                            pc = pc.offset(insn_d(insn) as isize);
                        }
                    }
                    LOP_JUMPIFNOT => {
                        let insn = *pc;
                        pc = pc.add(1);
                        if (*reg!(insn_a(insn))).is_false() {
                            pc = pc.offset(insn_d(insn) as isize);
                        }
                    }
                    LOP_JUMPIFEQ | LOP_JUMPIFNOTEQ => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let aux = *pc;
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(aux);
                        let want = op == LOP_JUMPIFEQ;
                        let eq = if (*ra).tt != (*rb).tt {
                            false
                        } else {
                            match (*ra).tt {
                                T_NIL => true,
                                T_BOOLEAN => (*ra).b() == (*rb).b(),
                                T_NUMBER => (*ra).n() == (*rb).n(),
                                T_TABLE | T_USERDATA => protect!(equalval(l, ra, rb))?,
                                _ => (*ra).raw_equal(&*rb),
                            }
                        };
                        pc = pc.offset(if eq == want { insn_d(insn) as isize } else { 1 });
                    }
                    LOP_JUMPIFLE | LOP_JUMPIFNOTLE | LOP_JUMPIFLT | LOP_JUMPIFNOTLT => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let aux = *pc;
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(aux);
                        let le = op == LOP_JUMPIFLE || op == LOP_JUMPIFNOTLE;
                        let want = op == LOP_JUMPIFLE || op == LOP_JUMPIFLT;
                        let res = if (*ra).tt == T_NUMBER && (*rb).tt == T_NUMBER {
                            if le {
                                (*ra).n() <= (*rb).n()
                            } else {
                                (*ra).n() < (*rb).n()
                            }
                        } else if (*ra).tt == T_STRING && (*rb).tt == T_STRING {
                            let o = strcmp((*ra).ts(), (*rb).ts());
                            if le { o.is_le() } else { o.is_lt() }
                        } else if le {
                            protect!(lessequal(l, ra, rb))?
                        } else {
                            protect!(lessthan(l, ra, rb))?
                        };
                        pc = pc.offset(if res == want {
                            insn_d(insn) as isize
                        } else {
                            1
                        });
                    }
                    LOP_ADD => arith!(|b, c| b + c, vadd, TM_ADD),
                    LOP_SUB => arith!(|b, c| b - c, vsub, TM_SUB),
                    LOP_MUL => arith!(|b, c| b * c, vmul, TM_MUL),
                    LOP_DIV => arith!(|b, c| b / c, vdiv, TM_DIV),
                    LOP_MOD => arith!(nummod, none, TM_MOD),
                    LOP_POW => arith!(f64::powf, none, TM_POW),
                    LOP_IDIV => arith!(numidiv, none, TM_IDIV),
                    LOP_ADDK => arithk!(|b, c| b + c, none, TM_ADD),
                    LOP_SUBK => arithk!(|b, c| b - c, none, TM_SUB),
                    LOP_MULK => arithk!(|b, c| b * c, vmulk, TM_MUL),
                    LOP_DIVK => arithk!(|b, c| b / c, vdivk, TM_DIV),
                    LOP_MODK => arithk!(nummod, none, TM_MOD),
                    LOP_POWK => arithk!(powk, none, TM_POW),
                    LOP_IDIVK => arithk!(numidiv, none, TM_IDIV),
                    LOP_SUBRK | LOP_DIVRK => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let kb = kv!(insn_b(insn));
                        let rc = reg!(insn_c(insn));
                        if (*rc).tt == T_NUMBER {
                            let (b, c) = ((*kb).n(), (*rc).n());
                            *ra = Value::number(if op == LOP_SUBRK { b - c } else { b / c });
                        } else if (*rc).tt == T_VECTOR && op == LOP_DIVRK {
                            let b = (*kb).n() as f32;
                            let c = (*rc).vec();
                            *ra = Value::vector(b / c[0], b / c[1], b / c[2]);
                            if native::observing((*cl).p) {
                                native::note_site((*cl).p, pc.sub(1), native::SITE_NUMBER_VECTOR);
                            }
                        } else {
                            protect!(doarith(
                                l,
                                ra,
                                kb,
                                rc,
                                if op == LOP_SUBRK { TM_SUB } else { TM_DIV }
                            ))?;
                        }
                    }
                    LOP_AND => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let rb = reg!(insn_b(insn));
                        let rc = reg!(insn_c(insn));
                        *reg!(insn_a(insn)) = if (*rb).is_false() { *rb } else { *rc };
                    }
                    LOP_OR => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let rb = reg!(insn_b(insn));
                        let rc = reg!(insn_c(insn));
                        *reg!(insn_a(insn)) = if (*rb).is_false() { *rc } else { *rb };
                    }
                    LOP_ANDK => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let rb = reg!(insn_b(insn));
                        let kc = kv!(insn_c(insn));
                        *reg!(insn_a(insn)) = if (*rb).is_false() { *rb } else { *kc };
                    }
                    LOP_ORK => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let rb = reg!(insn_b(insn));
                        let kc = kv!(insn_c(insn));
                        *reg!(insn_a(insn)) = if (*rb).is_false() { *kc } else { *rb };
                    }
                    LOP_CONCAT => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let b = insn_b(insn) as i32;
                        let c = insn_c(insn) as i32;
                        protect!(concat(l, c - b + 1, c))?;
                        *reg!(insn_a(insn)) = *base.add(b as usize);
                        protect!(gc::check_gc(l));
                    }
                    LOP_NOT => {
                        let insn = *pc;
                        pc = pc.add(1);
                        *reg!(insn_a(insn)) = Value::boolean((*reg!(insn_b(insn))).is_false());
                    }
                    LOP_MINUS => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        if (*rb).tt == T_NUMBER {
                            *ra = Value::number(-(*rb).n());
                        } else if (*rb).tt == T_VECTOR {
                            let v = (*rb).vec();
                            *ra = Value::vector(-v[0], -v[1], -v[2]);
                            if native::observing((*cl).p) {
                                native::note_site((*cl).p, pc.sub(1), native::SITE_VECTORS);
                            }
                        } else {
                            protect!(doarith(l, ra, rb, rb, TM_UNM))?;
                        }
                    }
                    LOP_LENGTH => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let rb = reg!(insn_b(insn));
                        if (*rb).tt == T_TABLE && fastnotm((*(*rb).h()).metatable, TM_LEN) {
                            *ra = Value::number(table::getn((*rb).h()) as f64);
                        } else if (*rb).tt == T_STRING {
                            *ra = Value::number((*(*rb).ts()).len as f64);
                        } else {
                            protect!(dolen(l, ra, rb))?;
                        }
                    }
                    LOP_NEWTABLE => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let b = insn_b(insn);
                        protect_pc!();
                        let t = table::new(l, aux as i32, if b == 0 { 0 } else { 1 << (b - 1) })?;
                        *reg!(insn_a(insn)) = Value::table(t);
                        protect!(gc::check_gc(l));
                    }
                    LOP_DUPTABLE => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let kvt = kv!(insn_d(insn));
                        protect_pc!();
                        let t = table::clone(l, (*kvt).h())?;
                        *reg!(insn_a(insn)) = Value::table(t);
                        protect!(gc::check_gc(l));
                    }
                    LOP_SETLIST => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let ra = reg!(insn_a(insn));
                        let rb = base.add(insn_b(insn) as usize);
                        let mut c = insn_c(insn) as i32 - 1;
                        if c == LUA_MULTRET {
                            c = (*l).top.offset_from(rb) as i32;
                            (*l).top = (*(*l).ci).top;
                        }
                        let h = (*ra).h();
                        let last = aux as i32 + c - 1;
                        if last > (*h).sizearray {
                            protect_pc!();
                            table::resizearray(l, h, last)?;
                        }
                        let array = (*h).array;
                        for i in 0..c as usize {
                            *array.add(aux as usize + i - 1) = *rb.add(i);
                        }
                        gc::barrier_fast(l, h);
                    }
                    LOP_FORNPREP => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        if !(*ra).is_number()
                            || !(*ra.add(1)).is_number()
                            || !(*ra.add(2)).is_number()
                        {
                            protect_pc!();
                            prepare_forn(l, ra, ra.add(1), ra.add(2))?;
                        }
                        let limit = (*ra).n();
                        let step = (*ra.add(1)).n();
                        let idx = (*ra.add(2)).n();
                        let run = if step > 0.0 {
                            idx <= limit
                        } else {
                            limit <= idx
                        };
                        if !run {
                            pc = pc.offset(insn_d(insn) as isize);
                        }
                    }
                    LOP_FORNLOOP => {
                        vm_interrupt!();
                        check_gc!();
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let limit = (*ra).n();
                        let step = (*ra.add(1)).n();
                        let idx = (*ra.add(2)).n() + step;
                        (*ra.add(2)).set_n(idx);
                        let more = if step > 0.0 {
                            idx <= limit
                        } else {
                            limit <= idx
                        };
                        if more {
                            pc = pc.offset(insn_d(insn) as isize);
                            back_edge!();
                        } else {
                            std::hint::cold_path();
                        }
                    }
                    LOP_FORGPREP => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let mut ra = reg!(insn_a(insn));
                        if !(*ra).is_function() {
                            let mt = if (*ra).tt == T_TABLE {
                                (*(*ra).h()).metatable
                            } else if (*ra).tt == T_USERDATA {
                                (*(*ra).u()).metatable
                            } else {
                                std::ptr::null_mut()
                            };
                            let fnc = fasttm(l, mt, TM_ITER);
                            if !fnc.is_null() {
                                *ra.add(1) = *ra;
                                *ra = *fnc;
                                (*l).top = ra.add(2);
                                protect!(ldo::call(l, ra, 3))?;
                                (*l).top = (*(*l).ci).top;
                                ra = reg!(insn_a(insn));
                                if (*ra).is_nil() {
                                    protect_pc!();
                                    dispatch_err!(debug::typeerror(l, ra, "call"));
                                }
                            } else if !fasttm(l, mt, TM_CALL).is_null() {
                            } else if (*ra).tt == T_TABLE {
                                *ra.add(1) = *ra;
                                *ra.add(2) = Value::light(std::ptr::null_mut(), LU_TAG_ITERATOR);
                                *ra = Value::NIL;
                            } else {
                                protect_pc!();
                                dispatch_err!(debug::typeerror(l, ra, "iterate over"));
                            }
                        }
                        pc = pc.offset(insn_d(insn) as isize);
                    }
                    LOP_FORGLOOP => {
                        vm_interrupt!();
                        check_gc!();
                        let insn = *pc;
                        pc = pc.add(1);
                        let mut ra = reg!(insn_a(insn));
                        let aux = *pc;
                        if (*ra).is_nil() && (*ra.add(1)).tt == T_TABLE {
                            let h = (*ra.add(1)).h();
                            let mut index = (*ra.add(2)).v as u32;
                            let sizearray = (*h).sizearray as u32;
                            if (aux as i32) > 2 {
                                for i in 2..aux as usize {
                                    *ra.add(3 + i) = Value::NIL;
                                }
                            }
                            if (aux as i32) < 0
                                && (index >= sizearray
                                    || (*(*h).array.add(index as usize)).is_nil())
                            {
                                pc = pc.add(1);
                                break 'dispatch;
                            }
                            while index < sizearray {
                                let e = (*h).array.add(index as usize);
                                if !(*e).is_nil() {
                                    *ra.add(2) = Value::light(
                                        (index + 1) as usize as *mut _,
                                        LU_TAG_ITERATOR,
                                    );
                                    *ra.add(3) = Value::number((index + 1) as f64);
                                    *ra.add(4) = *e;
                                    pc = pc.offset(insn_d(insn) as isize);
                                    back_edge!();
                                    break 'dispatch;
                                }
                                index += 1;
                            }
                            let sizenode = (*h).sizenode() as u32;
                            while index.wrapping_sub(sizearray) < sizenode {
                                let n = (*h).node.add((index - sizearray) as usize);
                                if !(*n).val.is_nil() {
                                    *ra.add(2) = Value::light(
                                        (index + 1) as usize as *mut _,
                                        LU_TAG_ITERATOR,
                                    );
                                    *ra.add(3) = (*n).key.value();
                                    *ra.add(4) = (*n).val;
                                    pc = pc.offset(insn_d(insn) as isize);
                                    back_edge!();
                                    break 'dispatch;
                                }
                                index += 1;
                            }
                            std::hint::cold_path();
                            pc = pc.add(1);
                        } else {
                            *ra.add(5) = *ra.add(2);
                            *ra.add(4) = *ra.add(1);
                            *ra.add(3) = *ra;
                            (*l).top = ra.add(6);
                            let yielded =
                                protect!(ldo::performcally(l, ra.add(3), (aux & 0xff) as i32))?;
                            if yielded {
                                return Ok(true);
                            }
                            (*l).top = (*(*l).ci).top;
                            ra = reg!(insn_a(insn));
                            *ra.add(2) = *ra.add(3);
                            pc = pc.offset(if (*ra.add(3)).is_nil() {
                                1
                            } else {
                                insn_d(insn) as isize
                            });
                        }
                    }
                    LOP_FORGPREP_INEXT | LOP_FORGPREP_NEXT => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let fast = (*(*cl).env).safeenv != 0
                            && (*ra.add(1)).tt == T_TABLE
                            && if op == LOP_FORGPREP_INEXT {
                                (*ra.add(2)).tt == T_NUMBER && (*ra.add(2)).n() == 0.0
                            } else {
                                (*ra.add(2)).is_nil()
                            };
                        if fast {
                            *ra = Value::NIL;
                            *ra.add(2) = Value::light(std::ptr::null_mut(), LU_TAG_ITERATOR);
                        } else if !(*ra).is_function() {
                            protect_pc!();
                            dispatch_err!(debug::typeerror(l, ra, "iterate over"));
                        }
                        pc = pc.offset(insn_d(insn) as isize);
                    }
                    LOP_GETVARARGS => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let b = insn_b(insn) as i32 - 1;
                        let n = base.offset_from((*(*l).ci).func) as i32
                            - (*(*(*l).ci).p).numparams as i32
                            - 1;
                        if b == LUA_MULTRET {
                            protect!(checkstack(l, n))?;
                            let ra = reg!(insn_a(insn));
                            for j in 0..n as usize {
                                *ra.add(j) = *base.sub(n as usize).add(j);
                            }
                            (*l).top = ra.add(n as usize);
                        } else {
                            let ra = reg!(insn_a(insn));
                            let mut j = 0;
                            while j < b && j < n {
                                *ra.add(j as usize) = *base.sub(n as usize).add(j as usize);
                                j += 1;
                            }
                            for j in n.max(0)..b {
                                *ra.add(j as usize) = Value::NIL;
                            }
                        }
                    }
                    LOP_DUPCLOSURE => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let ra = reg!(insn_a(insn));
                        let kcl = (*kv!(insn_d(insn))).cl();
                        protect_pc!();
                        let mut ncl = if (*kcl).env == (*cl).env {
                            kcl
                        } else {
                            func::new_lclosure(l, (*kcl).nupvalues as usize, (*cl).env, (*kcl).p)?
                        };
                        *ra = Value::closure(ncl);
                        let mut ui: isize = 0;
                        while ui < (*kcl).nupvalues as isize {
                            let uinsn = *pc.offset(ui);
                            let uvv = if insn_a(uinsn) == LCT_VAL {
                                reg!(insn_b(uinsn))
                            } else {
                                uv!(insn_b(uinsn))
                            };
                            if ncl == kcl && (*(*ncl).upval(ui as usize)).raw_equal(&*uvv) {
                                ui += 1;
                                continue;
                            }
                            if ncl == kcl && (*kcl).preload == 0 {
                                ncl = func::new_lclosure(
                                    l,
                                    (*kcl).nupvalues as usize,
                                    (*cl).env,
                                    (*kcl).p,
                                )?;
                                *ra = Value::closure(ncl);
                                ui = 0;
                                continue;
                            }
                            *(*ncl).upval(ui as usize) = *uvv;
                            gc::barrier(l, ncl, uvv);
                            ui += 1;
                        }
                        (*ncl).preload = 0;
                        if kcl != ncl {
                            protect!(gc::check_gc(l));
                        }
                        pc = pc.add((*kcl).nupvalues as usize);
                    }
                    LOP_PREPVARARGS => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let numparams = insn_a(insn) as usize;
                        protect!(checkstack(l, (*cl).stacksize as i32 + numparams as i32))?;
                        let fixed = base;
                        base = (*l).top;
                        for i in 0..numparams {
                            *base.add(i) = *fixed.add(i);
                            *fixed.add(i) = Value::NIL;
                        }
                        (*(*l).ci).base = base;
                        (*(*l).ci).top = base.add((*cl).stacksize as usize);
                        (*l).base = base;
                        (*l).top = (*(*l).ci).top;
                    }
                    LOP_JUMPBACK => {
                        vm_interrupt!();
                        check_gc!();
                        let insn = *pc;
                        pc = pc.offset(1 + insn_d(insn) as isize);
                        back_edge!();
                    }
                    LOP_LOADKX => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        *reg!(insn_a(insn)) = *kv!(aux);
                    }
                    LOP_JUMPX => {
                        vm_interrupt!();
                        check_gc!();
                        let insn = *pc;
                        pc = pc.offset(1 + insn_e(insn) as isize);
                    }
                    LOP_FASTCALL => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let bfid = insn_a(insn) as usize;
                        let skip = insn_c(insn) as usize;
                        let call = *pc.add(skip);
                        let ra = reg!(insn_a(call));
                        let mut nparams = insn_b(call) as i32 - 1;
                        let nresults = insn_c(call) as i32 - 1;
                        if nparams == LUA_MULTRET {
                            nparams = (*l).top.offset_from(ra) as i32 - 1;
                        }
                        if (*(*cl).env).safeenv != 0
                            && let Some(f) = builtins::FASTCALLS[bfid]
                        {
                            protect_pc!();
                            let n = f(l, ra, ra.add(1), nresults, ra.add(2), nparams)?;
                            if n >= 0 {
                                (*l).top = if nresults == LUA_MULTRET {
                                    ra.add(n as usize)
                                } else {
                                    (*(*l).ci).top
                                };
                                pc = pc.add(skip + 1);
                            }
                        }
                    }
                    LOP_FASTCALL1 | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 => {
                        let insn = *pc;
                        let has_aux = op != LOP_FASTCALL1;
                        pc = pc.add(if has_aux { 2 } else { 1 });
                        let bfid = insn_a(insn) as usize;
                        let skip = insn_c(insn) as usize - has_aux as usize;
                        let call = *pc.add(skip);
                        let ra = reg!(insn_a(call));
                        let nresults = insn_c(call) as i32 - 1;
                        if (*(*cl).env).safeenv != 0
                            && let Some(f) = builtins::FASTCALLS[bfid]
                        {
                            protect_pc!();
                            let arg1 = reg!(insn_b(insn));
                            let (args, nparams) = match op {
                                LOP_FASTCALL1 => (std::ptr::null_mut(), 1),
                                LOP_FASTCALL2 => (reg!(*pc.sub(1)), 2),
                                LOP_FASTCALL2K => (kv!(*pc.sub(1)) as *mut Value, 2),
                                _ => {
                                    let aux = *pc.sub(1);
                                    let top = (*l).top;
                                    *top = *reg!(aux & 0xff);
                                    *top.add(1) = *reg!((aux >> 8) & 0xff);
                                    (top, 3)
                                }
                            };
                            let n = f(l, ra, arg1, nresults, args, nparams)?;
                            if n >= 0 {
                                if nresults == LUA_MULTRET {
                                    (*l).top = ra.add(n as usize);
                                }
                                pc = pc.add(skip + 1);
                            }
                        }
                    }
                    LOP_COVERAGE => {
                        let insn = *pc;
                        let hits = insn_e(insn);
                        let hits = if hits < (1 << 23) - 1 { hits + 1 } else { hits };
                        let p = pc as *mut u32;
                        *p = ((hits as u32) << 8) | (*p & 0xff);
                        pc = pc.add(1);
                    }
                    LOP_JUMPXEQKNIL => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let aux = *pc;
                        let ra = reg!(insn_a(insn));
                        let hit = (*ra).is_nil() != (aux >> 31 != 0);
                        pc = pc.offset(if hit { insn_d(insn) as isize } else { 1 });
                    }
                    LOP_JUMPXEQKB => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let aux = *pc;
                        let ra = reg!(insn_a(insn));
                        let eq = (*ra).tt == T_BOOLEAN && (*ra).b() == (aux & 1 != 0);
                        pc = pc.offset(if eq != (aux >> 31 != 0) {
                            insn_d(insn) as isize
                        } else {
                            1
                        });
                    }
                    LOP_JUMPXEQKN => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let aux = *pc;
                        let ra = reg!(insn_a(insn));
                        let kv = kv!(aux & 0xff_ffff);
                        let eq = (*ra).tt == T_NUMBER && (*ra).n() == (*kv).n();
                        pc = pc.offset(if eq != (aux >> 31 != 0) {
                            insn_d(insn) as isize
                        } else {
                            1
                        });
                    }
                    LOP_JUMPXEQKS => {
                        let insn = *pc;
                        pc = pc.add(1);
                        let aux = *pc;
                        let ra = reg!(insn_a(insn));
                        let kv = kv!(aux & 0xff_ffff);
                        let eq = (*ra).tt == T_STRING && (*ra).v == (*kv).v;
                        pc = pc.offset(if eq != (aux >> 31 != 0) {
                            insn_d(insn) as isize
                        } else {
                            1
                        });
                    }
                    LOP_FASTPCALL => {
                        pc = pc.add(1);
                    }
                    LOP_CMPPROTO => {
                        let insn = *pc;
                        let aux = *pc.add(1);
                        pc = pc.add(2);
                        let ra = reg!(insn_a(insn));
                        let matches = (*ra).is_function()
                            && (*(*ra).cl()).is_c == 0
                            && (*(*(*ra).cl()).p).bytecodeid as u32 == aux;
                        if !matches {
                            pc = pc.offset(insn_d(insn) as isize);
                        }
                    }
                    LOP_NATIVECALL | LOP_CAPTURE => {
                        protect_pc!();
                        dispatch_err!(debug::runerror(
                            l,
                            "invalid bytecode: unexpected pseudo-instruction"
                        ));
                    }
                    _ => {
                        protect_pc!();
                        dispatch_err!(debug::runerror(l, &format!("unsupported opcode {op}")));
                    }
                }
                break 'dispatch;
            }
            if ONE {
                (*(*l).ci).savedpc = pc;
                return Ok(false);
            }
        }
    }
}

#[inline(always)]
fn powk(b: f64, c: f64) -> f64 {
    if c == 2.0 {
        b * b
    } else if c == 0.5 {
        b.sqrt()
    } else if c == 3.0 {
        b * b * b
    } else {
        b.powf(c)
    }
}

#[inline(always)]
unsafe fn vec_binop(
    p: *mut Proto,
    next_pc: *const u32,
    rb: *const Value,
    rc: *const Value,
    f: fn(f32, f32) -> f32,
    scalar: bool,
) -> Option<Value> {
    unsafe {
        let (tb, tc) = ((*rb).tt, (*rc).tt);
        let (val, kind) = if tb == T_VECTOR && tc == T_VECTOR {
            let (b, c) = ((*rb).vec(), (*rc).vec());
            (
                Value::vector(f(b[0], c[0]), f(b[1], c[1]), f(b[2], c[2])),
                native::SITE_VECTORS,
            )
        } else if scalar && tb == T_VECTOR && tc == T_NUMBER {
            let b = (*rb).vec();
            let c = (*rc).n() as f32;
            (
                Value::vector(f(b[0], c), f(b[1], c), f(b[2], c)),
                native::SITE_VECTOR_NUMBER,
            )
        } else if scalar && tb == T_NUMBER && tc == T_VECTOR {
            let b = (*rb).n() as f32;
            let c = (*rc).vec();
            (
                Value::vector(f(b, c[0]), f(b, c[1]), f(b, c[2])),
                native::SITE_NUMBER_VECTOR,
            )
        } else {
            return None;
        };
        if native::observing(p) {
            native::note_site(p, next_pc.sub(1), kind);
        }
        Some(val)
    }
}

#[inline(always)]
unsafe fn vec_scale(
    p: *mut Proto,
    next_pc: *const u32,
    rb: *const Value,
    kc: *const Value,
    f: fn(f32, f32) -> f32,
) -> Option<Value> {
    unsafe {
        if (*rb).tt == T_VECTOR {
            let b = (*rb).vec();
            let c = (*kc).n() as f32;
            if native::observing(p) {
                native::note_site(p, next_pc.sub(1), native::SITE_VECTOR_NUMBER);
            }
            Some(Value::vector(f(b[0], c), f(b[1], c), f(b[2], c)))
        } else {
            None
        }
    }
}
