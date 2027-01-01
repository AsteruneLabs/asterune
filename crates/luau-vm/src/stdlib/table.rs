use crate::VResult;
use crate::api::*;
use crate::debug;
use crate::gc;
use crate::ldo;
use crate::object::Table;
use crate::state::State;
use crate::string;
use crate::table;
use crate::tm::{TM_EQ, gettmbyobj};
use crate::value::*;
use crate::vm;

unsafe fn tab(l: *mut State, idx: i32) -> *mut Table {
    unsafe { (*index2addr(l, idx)).h() }
}

unsafe fn foreachi(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        checktype(l, 2, T_FUNCTION)?;
        let n = objlen(l, 1);
        for i in 1..=n {
            pushvalue(l, 2);
            pushinteger(l, i);
            rawgeti(l, 1, i);
            call(l, 2, 1)?;
            if type_(l, -1) != T_NIL as i32 {
                return Ok(1);
            }
            pop(l, 1);
        }
        Ok(0)
    }
}

unsafe fn foreach(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        checktype(l, 2, T_FUNCTION)?;
        pushnil(l);
        while next(l, 1)? {
            pushvalue(l, 2);
            pushvalue(l, -3);
            pushvalue(l, -3);
            call(l, 2, 1)?;
            if type_(l, -1) != T_NIL as i32 {
                return Ok(1);
            }
            pop(l, 2);
        }
        Ok(0)
    }
}

unsafe fn maxn(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let t = tab(l, 1);
        let mut max = 0.0;
        for i in 0..(*t).sizearray {
            if !(*(*t).array.add(i as usize)).is_nil() {
                max = (i + 1) as f64;
            }
        }
        for i in 0..(*t).sizenode() {
            let n = (*t).gnode(i);
            if !(*n).val.is_nil() && (*n).key.tt() == T_NUMBER {
                let v = f64::from_bits((*n).key.v);
                if v > max {
                    max = v;
                }
            }
        }
        pushnumber(l, max);
        Ok(1)
    }
}

unsafe fn getn(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        pushinteger(l, objlen(l, 1));
        Ok(1)
    }
}

unsafe fn shouldsparsemove(src: *mut Table, dst: *mut Table, n: i32) -> bool {
    unsafe {
        let srcelems = (*src).sizearray + (*src).sizenode();
        let dstelems = (*dst).sizearray + (*dst).sizenode();
        let maxelems = srcelems.max(dstelems);
        n > 32 && n / 2 > maxelems
    }
}

unsafe fn tovalidintkey(l: *mut State, idx: i32, f: i32, e: i32) -> Option<i32> {
    unsafe {
        if type_(l, idx) == T_NUMBER as i32 {
            let nkey = tonumber(l, idx);
            if nkey >= f as f64 && nkey <= e as f64 {
                let r = nkey as i32;
                if r as f64 == nkey {
                    return Some(r);
                }
            }
        }
        None
    }
}

unsafe fn moveelements(
    l: *mut State,
    srct: i32,
    dstt: i32,
    f: i32,
    e: i32,
    t: i32,
    sparsemove: bool,
) -> VResult<()> {
    unsafe {
        let src = tab(l, srct);
        let dst = tab(l, dstt);
        if (*dst).readonly != 0 {
            return Err(debug::readonlyerror(l));
        }
        let n = e - f + 1;
        if (f as u32).wrapping_sub(1) < (*src).sizearray as u32
            && (t as u32).wrapping_sub(1) < (*dst).sizearray as u32
            && (f as u32).wrapping_sub(1).wrapping_add(n as u32) <= (*src).sizearray as u32
            && (t as u32).wrapping_sub(1).wrapping_add(n as u32) <= (*dst).sizearray as u32
        {
            let from = (*src).array.add(f as usize - 1);
            let to = (*dst).array.add(t as usize - 1);
            #[cfg(target_arch = "x86_64")]
            if n >= 65536 && (dst != src || t > e || t + n <= f) && to as usize & 15 == 0 {
                stream_values(from, to, n as usize);
            } else {
                std::ptr::copy(from, to, n as usize);
            }
            #[cfg(not(target_arch = "x86_64"))]
            std::ptr::copy(from, to, n as usize);
            gc::barrier_fast(l, dst);
        } else if sparsemove {
            let srcta = absindex(l, srct);
            let dstta = absindex(l, dstt);
            let te = t + (n - 1);
            newtable(l)?;
            let mut iter = 0;
            loop {
                iter = rawiter(l, srcta, iter);
                if iter == -1 {
                    break;
                }
                if let Some(ikey) = tovalidintkey(l, -2, f, e) {
                    rawseti(l, -3, ikey)?;
                } else {
                    pop(l, 1);
                }
                pop(l, 1);
            }
            let mut iter = 0;
            loop {
                iter = rawiter(l, dstta, iter);
                if iter == -1 {
                    break;
                }
                if let Some(ikey) = tovalidintkey(l, -2, t, te) {
                    pushnil(l);
                    rawseti(l, dstta, ikey)?;
                }
                pop(l, 2);
            }
            let mut iter = 0;
            loop {
                iter = rawiter(l, -1, iter);
                if iter == -1 {
                    break;
                }
                let ikey = tonumber(l, -2) as i32;
                rawseti(l, dstta, ikey - f + t)?;
                pop(l, 1);
            }
            pop(l, 1);
        } else if t > e || t <= f || dst != src {
            for i in 0..n {
                rawgeti(l, srct, f + i);
                rawseti(l, dstt, t + i)?;
            }
        } else {
            for i in (0..n).rev() {
                rawgeti(l, srct, f + i);
                rawseti(l, dstt, t + i)?;
            }
        }
        Ok(())
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn stream_values(from: *const Value, to: *mut Value, n: usize) {
    use std::arch::x86_64::{__m128i, _mm_loadu_si128, _mm_sfence, _mm_stream_si128};
    unsafe {
        let mut i = 0;
        while i + 4 <= n {
            let a = _mm_loadu_si128(from.add(i).cast::<__m128i>());
            let b = _mm_loadu_si128(from.add(i + 1).cast::<__m128i>());
            let c = _mm_loadu_si128(from.add(i + 2).cast::<__m128i>());
            let d = _mm_loadu_si128(from.add(i + 3).cast::<__m128i>());
            _mm_stream_si128(to.add(i).cast::<__m128i>(), a);
            _mm_stream_si128(to.add(i + 1).cast::<__m128i>(), b);
            _mm_stream_si128(to.add(i + 2).cast::<__m128i>(), c);
            _mm_stream_si128(to.add(i + 3).cast::<__m128i>(), d);
            i += 4;
        }
        std::ptr::copy_nonoverlapping(from.add(i), to.add(i), n - i);
        _mm_sfence();
    }
}

unsafe fn tinsert(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let n = objlen(l, 1);
        let pos = match gettop(l) {
            2 => n + 1,
            3 => {
                let pos = checkinteger(l, 2)?;
                if 1 <= pos && pos <= n {
                    moveelements(l, 1, 1, pos, n, pos + 1, false)?;
                }
                pos
            }
            _ => return Err(error_msg(l, "wrong number of arguments to 'insert'")),
        };
        rawseti(l, 1, pos)?;
        Ok(0)
    }
}

unsafe fn tremove(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let n = objlen(l, 1);
        let pos = optinteger(l, 2, n)?;
        if !(1 <= pos && pos <= n) {
            return Ok(0);
        }
        rawgeti(l, 1, pos);
        moveelements(l, 1, 1, pos + 1, n, pos, false)?;
        pushnil(l);
        rawseti(l, 1, n)?;
        Ok(1)
    }
}

unsafe fn tmove(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let f = checkinteger(l, 2)?;
        let e = checkinteger(l, 3)?;
        let t = checkinteger(l, 4)?;
        let tt = if type_(l, 5) > 0 { 5 } else { 1 };
        checktype(l, tt, T_TABLE)?;
        if e >= f {
            if !(f > 0 || e < i32::MAX.wrapping_add(f)) {
                return Err(argerror(l, 3, "too many elements to move"));
            }
            let n = e - f + 1;
            if t > i32::MAX - n + 1 {
                return Err(argerror(l, 4, "destination wrap around"));
            }
            let dst = tab(l, tt);
            if (*dst).readonly != 0 {
                return Err(debug::readonlyerror(l));
            }
            let sparsemove = shouldsparsemove(tab(l, 1), dst, n);
            if t > 0 && (t - 1) <= (*dst).sizearray && (t - 1 + n) > (*dst).sizearray {
                table::resizearray(l, dst, t - 1 + n)?;
            }
            moveelements(l, 1, tt, f, e, t, sparsemove)?;
        }
        pushvalue(l, tt);
        Ok(1)
    }
}

unsafe fn addfield(l: *mut State, b: &mut Vec<u8>, i: i32, t: *mut Table) -> VResult<()> {
    unsafe {
        if (i as u32).wrapping_sub(1) < (*t).sizearray as u32 {
            let value = &*(*t).array.add(i as usize - 1);
            if value.tt == T_STRING {
                crate::string::append(b, (*value.ts()).as_bytes());
                return Ok(());
            }
            if value.tt == T_NUMBER {
                crate::num::num2str(value.n(), b);
                return Ok(());
            }
        }
        let tt = rawgeti(l, 1, i);
        if tt != T_STRING as i32 && tt != T_NUMBER as i32 {
            let tn = typename_at(l, -1);
            return Err(error_msg(
                l,
                &format!("invalid value ({tn}) at index {i} in table for 'concat'"),
            ));
        }
        let s = tolstring(l, -1)?.unwrap();
        b.extend_from_slice((*s).as_bytes());
        pop(l, 1);
        Ok(())
    }
}

unsafe fn tconcat(l: *mut State) -> VResult<i32> {
    unsafe {
        let sep = optlstring(l, 2, b"")?;
        checktype(l, 1, T_TABLE)?;
        let mut i = optinteger(l, 3, 1)?;
        let last = if type_(l, 4) <= 0 {
            objlen(l, 1)
        } else {
            checkinteger(l, 4)?
        };
        let t = tab(l, 1);
        let mut b = std::mem::take(&mut (*(*l).global).formatbuf);
        b.clear();
        while i < last {
            addfield(l, &mut b, i, t)?;
            crate::string::append(&mut b, sep);
            i += 1;
        }
        if i == last {
            addfield(l, &mut b, i, t)?;
        }
        let pushed = pushlstring(l, &b);
        (*(*l).global).formatbuf = b;
        pushed?;
        Ok(1)
    }
}

unsafe fn tpack(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        createtable(l, n, 1)?;
        let t = (*(*l).top.sub(1)).h();
        for i in 0..n as usize {
            *(*t).array.add(i) = *(*l).base.add(i);
        }
        let key = string::new_str(l, "n")?;
        *table::setstr(l, t, key)? = Value::number(n as f64);
        Ok(1)
    }
}

unsafe fn tunpack(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let t = tab(l, 1);
        let mut i = optinteger(l, 2, 1)?;
        let e = if type_(l, 3) <= 0 {
            objlen(l, 1)
        } else {
            checkinteger(l, 3)?
        };
        if i > e {
            return Ok(0);
        }
        let mut n = (e as u32).wrapping_sub(i as u32);
        if n >= i32::MAX as u32 || !checkstack(l, (n + 1) as i32) {
            return Err(error_msg(l, "too many results to unpack"));
        }
        n += 1;
        if i == 1 && n as i32 <= (*t).sizearray {
            for k in 0..n as usize {
                *(*l).top.add(k) = *(*t).array.add(k);
            }
            (*l).top = (*l).top.add(n as usize);
        } else {
            while i < e {
                rawgeti(l, 1, i);
                i += 1;
            }
            rawgeti(l, 1, e);
        }
        Ok(n as i32)
    }
}

trait Pred: Copy {
    unsafe fn less(self, l: *mut State, a: *const Value, b: *const Value) -> VResult<bool>;
}

#[derive(Clone, Copy)]
struct ByFunction;

impl Pred for ByFunction {
    #[inline(always)]
    unsafe fn less(self, l: *mut State, a: *const Value, b: *const Value) -> VResult<bool> {
        unsafe {
            let top = (*l).top;
            *top = *(*l).base.add(1);
            *top.add(1) = *a;
            *top.add(2) = *b;
            (*l).top = top.add(3);
            ldo::call(l, (*l).top.sub(3), 1)?;
            (*l).top = (*l).top.sub(1);
            Ok(!(*(*l).top).is_false())
        }
    }
}

#[derive(Clone, Copy)]
struct Ascending;

impl Pred for Ascending {
    #[inline(always)]
    unsafe fn less(self, l: *mut State, a: *const Value, b: *const Value) -> VResult<bool> {
        unsafe {
            if (*a).tt == T_NUMBER && (*b).tt == T_NUMBER {
                return Ok((*a).n() < (*b).n());
            }
            let (va, vb) = (*a, *b);
            vm::lessthan(l, &va, &vb)
        }
    }
}

unsafe fn sort_swap(t: *mut Table, i: i32, j: i32) {
    unsafe {
        let arr = (*t).array;
        std::ptr::swap(arr.add(i as usize), arr.add(j as usize));
    }
}

#[inline(always)]
unsafe fn sort_less<P: Pred>(
    l: *mut State,
    t: *mut Table,
    i: i32,
    j: i32,
    pred: P,
) -> VResult<bool> {
    unsafe {
        let n = (*t).sizearray;
        let arr = (*t).array;
        let res = pred.less(l, arr.add(i as usize), arr.add(j as usize))?;
        if (*t).sizearray != n {
            return Err(error_msg(l, "table modified during sorting"));
        }
        Ok(res)
    }
}

unsafe fn sort_siftheap<P: Pred>(
    l: *mut State,
    t: *mut Table,
    lo: i32,
    u: i32,
    pred: P,
    mut root: i32,
) -> VResult<()> {
    unsafe {
        let count = u - lo + 1;
        while root * 2 + 2 < count {
            let left = root * 2 + 1;
            let right = root * 2 + 2;
            let mut next = root;
            if sort_less(l, t, lo + next, lo + left, pred)? {
                next = left;
            }
            if sort_less(l, t, lo + next, lo + right, pred)? {
                next = right;
            }
            if next == root {
                break;
            }
            sort_swap(t, lo + root, lo + next);
            root = next;
        }
        let lastleft = root * 2 + 1;
        if lastleft == count - 1 && sort_less(l, t, lo + root, lo + lastleft, pred)? {
            sort_swap(t, lo + root, lo + lastleft);
        }
        Ok(())
    }
}

unsafe fn sort_heap<P: Pred>(
    l: *mut State,
    t: *mut Table,
    lo: i32,
    u: i32,
    pred: P,
) -> VResult<()> {
    unsafe {
        let count = u - lo + 1;
        for i in (0..count / 2).rev() {
            sort_siftheap(l, t, lo, u, pred, i)?;
        }
        for i in (1..count).rev() {
            sort_swap(t, lo, lo + i);
            sort_siftheap(l, t, lo, lo + i - 1, pred, 0)?;
        }
        Ok(())
    }
}

unsafe fn sort_rec<P: Pred>(
    l: *mut State,
    t: *mut Table,
    mut lo: i32,
    mut u: i32,
    mut limit: i32,
    pred: P,
) -> VResult<()> {
    unsafe {
        while lo < u {
            if limit == 0 {
                return sort_heap(l, t, lo, u, pred);
            }
            if sort_less(l, t, u, lo, pred)? {
                sort_swap(t, u, lo);
            }
            if u - lo == 1 {
                break;
            }
            let m = lo + ((u - lo) >> 1);
            if sort_less(l, t, m, lo, pred)? {
                sort_swap(t, m, lo);
            } else if sort_less(l, t, u, m, pred)? {
                sort_swap(t, m, u);
            }
            if u - lo == 2 {
                break;
            }
            let p = u - 1;
            sort_swap(t, m, u - 1);
            let mut i = lo;
            let mut j = u - 1;
            loop {
                loop {
                    i += 1;
                    if !sort_less(l, t, i, p, pred)? {
                        break;
                    }
                    if i >= u {
                        return Err(error_msg(l, "invalid order function for sorting"));
                    }
                }
                loop {
                    j -= 1;
                    if !sort_less(l, t, p, j, pred)? {
                        break;
                    }
                    if j <= lo {
                        return Err(error_msg(l, "invalid order function for sorting"));
                    }
                }
                if j < i {
                    break;
                }
                sort_swap(t, i, j);
            }
            sort_swap(t, p, i);
            limit = (limit >> 1) + (limit >> 2);
            if i - lo < u - i {
                sort_rec(l, t, lo, i - 1, limit, pred)?;
                lo = i + 1;
            } else {
                sort_rec(l, t, i + 1, u, limit, pred)?;
                u = i - 1;
            }
        }
        Ok(())
    }
}

unsafe fn tsort(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let t = tab(l, 1);
        let n = table::getn(t);
        if (*t).readonly != 0 {
            return Err(debug::readonlyerror(l));
        }
        let by_function = type_(l, 2) > 0;
        if by_function {
            checktype(l, 2, T_FUNCTION)?;
        }
        settop(l, 2);
        if n > 0 {
            if by_function {
                sort_rec(l, t, 0, n - 1, n, ByFunction)?;
            } else {
                sort_rec(l, t, 0, n - 1, n, Ascending)?;
            }
        }
        Ok(0)
    }
}

unsafe fn tcreate(l: *mut State) -> VResult<i32> {
    unsafe {
        let size = checkinteger(l, 1)?;
        if size < 0 {
            return Err(argerror(l, 1, "size out of range"));
        }
        if type_(l, 2) > 0 {
            createtable(l, size, 0)?;
            let t = (*(*l).top.sub(1)).h();
            let v = *(*l).base.add(1);
            for i in 0..size as usize {
                *(*t).array.add(i) = v;
            }
        } else {
            createtable(l, size, 0)?;
        }
        Ok(1)
    }
}

pub(crate) unsafe fn tfind(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        checkany(l, 2)?;
        let init = optinteger(l, 3, 1)?;
        if init < 1 {
            return Err(argerror(l, 3, "index out of range"));
        }
        let t = tab(l, 1);
        let needle = (*l).base.add(1);
        if !(*needle).is_collectable() || (*gettmbyobj(l, needle, TM_EQ)).is_nil() {
            let r = table::rawfind(t, init, &*needle);
            if r != 0 {
                pushinteger(l, r);
            } else {
                pushnil(l);
            }
            return Ok(1);
        }
        let mut i = init;
        loop {
            let e = table::getnum(t, i);
            if (*e).is_nil() {
                break;
            }
            let ev = *e;
            if vm::equalobj(l, (*l).base.add(1), &ev)? {
                pushinteger(l, i);
                return Ok(1);
            }
            i += 1;
        }
        pushnil(l);
        Ok(1)
    }
}

unsafe fn tclear(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        let t = tab(l, 1);
        if (*t).readonly != 0 {
            return Err(debug::readonlyerror(l));
        }
        table::clear(t);
        Ok(0)
    }
}

pub(crate) unsafe fn tfreeze(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        if getreadonly(l, 1) {
            return Err(argerror(l, 1, "table is already frozen"));
        }
        if getmetafield(l, 1, "__metatable")? {
            return Err(argerror(l, 1, "table has a protected metatable"));
        }
        setreadonly(l, 1, true)?;
        pushvalue(l, 1);
        Ok(1)
    }
}

pub(crate) unsafe fn tisfrozen(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        pushboolean(l, getreadonly(l, 1));
        Ok(1)
    }
}

unsafe fn tclone(l: *mut State) -> VResult<i32> {
    unsafe {
        checktype(l, 1, T_TABLE)?;
        if getmetafield(l, 1, "__metatable")? {
            return Err(argerror(l, 1, "table has a protected metatable"));
        }
        let t = table::clone(l, tab(l, 1))?;
        push(l, Value::table(t));
        Ok(1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "table",
            &[
                ("concat", tconcat),
                ("foreach", foreach),
                ("foreachi", foreachi),
                ("getn", getn),
                ("maxn", maxn),
                ("insert", tinsert),
                ("remove", tremove),
                ("sort", tsort),
                ("pack", tpack),
                ("unpack", tunpack),
                ("move", tmove),
                ("create", tcreate),
                ("find", tfind),
                ("clear", tclear),
                ("freeze", tfreeze),
                ("isfrozen", tisfrozen),
                ("clone", tclone),
            ],
        )?;
        pushcfunction(l, tunpack, "unpack")?;
        setfield(l, LUA_GLOBALSINDEX, "unpack")?;
        pop(l, 1);
        Ok(())
    }
}
