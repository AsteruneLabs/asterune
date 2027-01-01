use std::ptr::{addr_of, null_mut};

use crate::VResult;
use crate::gc;
use crate::object::*;
use crate::state::State;
use crate::tm::TM_N;
use crate::value::*;

const MAXBITS: i32 = 26;
const MAXSIZE: i32 = 1 << MAXBITS;

static mut DUMMYNODE: LuaNode = LuaNode {
    val: Value::NIL,
    key: TKey {
        v: 0,
        extra: 0,
        tt_next: 0,
    },
};

#[inline(always)]
pub fn dummynode() -> *mut LuaNode {
    addr_of!(DUMMYNODE) as *mut LuaNode
}

static NILOBJECT: Value = Value::NIL;

#[inline(always)]
pub fn nilobject() -> *const Value {
    &NILOBJECT
}

pub const fn metacache_size() -> usize {
    TM_N
}

#[inline(always)]
fn ceillog2(x: u32) -> i32 {
    if x <= 1 {
        0
    } else {
        32 - (x - 1).leading_zeros() as i32
    }
}

#[inline(always)]
unsafe fn hashpow2(t: *const Table, n: u32) -> *mut LuaNode {
    unsafe { (*t).node.add((n & (((*t).sizenode() - 1) as u32)) as usize) }
}

#[inline(always)]
pub unsafe fn hashstr(t: *const Table, s: *const LString) -> *mut LuaNode {
    unsafe { hashpow2(t, (*s).hash) }
}

#[inline(always)]
unsafe fn hashboolean(t: *const Table, b: u32) -> *mut LuaNode {
    unsafe { hashpow2(t, b) }
}

#[inline(always)]
unsafe fn hashpointer(t: *const Table, p: u64) -> *mut LuaNode {
    unsafe {
        let mut h = p as u32;
        h ^= h >> 16;
        h = h.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        h = h.wrapping_mul(0xc2b2_ae35);
        h ^= h >> 16;
        hashpow2(t, h)
    }
}

#[inline(always)]
fn murmur64b(mut h1: u32, mut h2: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    h1 ^= h2 >> 18;
    h1 = h1.wrapping_mul(M);
    h2 ^= h1 >> 22;
    h2 = h2.wrapping_mul(M);
    h1 ^= h2 >> 17;
    h1 = h1.wrapping_mul(M);
    h2 ^= h1 >> 19;
    h2 = h2.wrapping_mul(M);
    h2
}

#[inline(always)]
unsafe fn hashnum(t: *const Table, n: f64) -> *mut LuaNode {
    unsafe {
        let bits = n.to_bits();
        hashpow2(t, murmur64b(bits as u32, (bits >> 32) as u32 & 0x7fff_ffff))
    }
}

#[inline(always)]
unsafe fn hashint(t: *const Table, n: i64) -> *mut LuaNode {
    unsafe { hashpow2(t, murmur64b(n as u32, (n as u64 >> 32) as u32)) }
}

#[inline(always)]
unsafe fn hashvec(t: *const Table, v: &Value) -> *mut LuaNode {
    unsafe {
        let mut i = [v.v as u32, (v.v >> 32) as u32, v.extra];
        for x in &mut i {
            if *x == 0x8000_0000 {
                *x = 0;
            }
            *x ^= *x >> 17;
        }
        let h = i[0].wrapping_mul(73_856_093)
            ^ i[1].wrapping_mul(19_349_663)
            ^ i[2].wrapping_mul(83_492_791);
        hashpow2(t, h)
    }
}

unsafe fn mainposition(t: *const Table, key: &Value) -> *mut LuaNode {
    unsafe {
        match key.tt {
            T_NUMBER => hashnum(t, key.n()),
            T_INTEGER => hashint(t, key.l()),
            T_VECTOR => hashvec(t, key),
            T_STRING => hashstr(t, key.ts()),
            T_BOOLEAN => hashboolean(t, key.v as u32),
            T_LIGHTUSERDATA => hashpointer(t, key.v),
            _ => hashpointer(t, key.v),
        }
    }
}

#[inline(always)]
unsafe fn raw_equal_key(k: &TKey, v: &Value) -> bool {
    let kv = k.value();
    kv.raw_equal(v)
}

#[inline(always)]
fn num2int(d: f64) -> i32 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2 is the baseline
    unsafe {
        use std::arch::x86_64::{_mm_cvttsd_si32, _mm_set_sd};
        _mm_cvttsd_si32(_mm_set_sd(d))
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        d as i32
    }
}

#[inline(always)]
fn arrayindex(key: f64) -> i32 {
    let i = num2int(key);
    if i as f64 == key { i } else { -1 }
}

pub unsafe fn new(l: *mut State, narray: i32, nhash: i32) -> VResult<*mut Table> {
    unsafe {
        if narray == 0 && nhash > 0 {
            let lsize = ceillog2(nhash as u32);
            if lsize <= MAXBITS {
                let size = 1usize << lsize;
                let total = Table::INLINE_OFFSET + size * size_of::<LuaNode>();
                if total <= gc::POOL_LIMIT {
                    let t: *mut Table = gc::new_object(l, total, T_TABLE as u8)?;
                    let node = (*t).inline_ptr() as *mut LuaNode;
                    std::ptr::write_bytes(node, 0, size);
                    (*t).metatable = null_mut();
                    (*t).tmcache = !0;
                    (*t).array = null_mut();
                    (*t).sizearray = 0;
                    (*t).lastfree = size as i32;
                    (*t).lsizenode = lsize as u8;
                    (*t).readonly = 0;
                    (*t).safeenv = 0;
                    (*t).nodemask8 = ((1i32 << lsize) - 1) as u8;
                    (*t).inline_class = (total / gc::POOL_GRANULE) as u8;
                    (*t).has_mm_key = 0;
                    (*t).node = node;
                    return Ok(t);
                }
            }
        } else if nhash == 0 && narray > 0 {
            let total = Table::INLINE_OFFSET + narray as usize * size_of::<Value>();
            if total <= gc::POOL_LIMIT {
                let t: *mut Table = gc::new_object(l, total, T_TABLE as u8)?;
                let array = (*t).inline_ptr() as *mut Value;
                std::ptr::write_bytes(array, 0, narray as usize);
                (*t).metatable = null_mut();
                (*t).tmcache = !0;
                (*t).array = array;
                (*t).sizearray = narray;
                (*t).lastfree = 0;
                (*t).lsizenode = 0;
                (*t).readonly = 0;
                (*t).safeenv = 0;
                (*t).nodemask8 = 0;
                (*t).inline_class = (total / gc::POOL_GRANULE) as u8;
                (*t).has_mm_key = 0;
                (*t).node = dummynode();
                return Ok(t);
            }
        }
        let t: *mut Table = gc::new_object(l, size_of::<Table>(), T_TABLE as u8)?;
        (*t).metatable = null_mut();
        (*t).tmcache = !0;
        (*t).array = null_mut();
        (*t).sizearray = 0;
        (*t).lastfree = 0;
        (*t).lsizenode = 0;
        (*t).readonly = 0;
        (*t).safeenv = 0;
        (*t).nodemask8 = 0;
        (*t).inline_class = 0;
        (*t).has_mm_key = 0;
        (*t).node = dummynode();
        if narray > 0 {
            setarrayvector(l, t, narray)?;
        }
        if nhash > 0 {
            setnodevector(l, t, nhash)?;
        }
        Ok(t)
    }
}

pub unsafe fn free(l: *mut State, t: *mut Table) {
    unsafe {
        let inline_ptr = (*t).inline_ptr();
        if (*t).node != dummynode()
            && ((*t).inline_class == 0 || (*t).node as *mut u8 != inline_ptr)
        {
            gc::free_array(l, (*t).node, (*t).sizenode() as usize);
        }
        if !(*t).array.is_null() && ((*t).inline_class == 0 || (*t).array as *mut u8 != inline_ptr)
        {
            if (*t).readonly & 2 != 0 {
                gc::free_array(l, (*t).array.sub(TM_N), (*t).sizearray as usize + TM_N);
            } else {
                gc::free_array(l, (*t).array, (*t).sizearray as usize);
            }
        }
        let base_class = (*t).inline_class & Table::INLINE_CLASS_MASK;
        let obj_size = if base_class != 0 {
            base_class as usize * gc::POOL_GRANULE
        } else {
            size_of::<Table>()
        };
        gc::free_object(l, t as *mut GcHeader, obj_size);
    }
}

unsafe fn setarrayvector(l: *mut State, t: *mut Table, size: i32) -> VResult<()> {
    unsafe {
        if size > MAXSIZE {
            return Err(crate::debug::runerror(l, "table overflow"));
        }
        if (*t).sizearray == 0 {
            (*t).array = gc::alloc_values(l, size as usize)?;
        } else if (*t).has_inline_array() {
            let newarray = gc::alloc_values(l, size as usize)?;
            std::ptr::copy_nonoverlapping((*t).array, newarray, (*t).sizearray as usize);
            (*t).array = newarray;
        } else {
            (*t).array = gc::realloc_array(l, (*t).array, (*t).sizearray as usize, size as usize)?;
            std::ptr::write_bytes(
                (*t).array.add((*t).sizearray as usize),
                0,
                (size - (*t).sizearray) as usize,
            );
        }
        if (*t).inline_class != 0 && size > 0 {
            (*t).inline_class |= Table::INLINE_EXTERNAL_BIT;
        }
        (*t).sizearray = size;
        Ok(())
    }
}

unsafe fn setnodevector(l: *mut State, t: *mut Table, size: i32) -> VResult<()> {
    unsafe {
        let lsize;
        let mut size = size;
        if size == 0 {
            (*t).node = dummynode();
            lsize = 0;
        } else {
            lsize = ceillog2(size as u32);
            if lsize > MAXBITS {
                return Err(crate::debug::runerror(l, "table overflow"));
            }
            size = 1 << lsize;
            (*t).node = gc::alloc_array::<LuaNode>(l, size as usize)?;
            std::ptr::write_bytes((*t).node, 0, size as usize);
            if (*t).inline_class != 0 {
                (*t).inline_class |= Table::INLINE_EXTERNAL_BIT;
            }
        }
        (*t).lsizenode = lsize as u8;
        (*t).nodemask8 = ((1i32 << lsize) - 1) as u8;
        (*t).lastfree = size;
        Ok(())
    }
}

/// Both new parts are allocated before the table changes, so running out of
/// memory leaves it as it was.
unsafe fn resize(l: *mut State, t: *mut Table, nasize: i32, nhsize: i32) -> VResult<()> {
    unsafe {
        if nasize > MAXSIZE || nhsize > MAXSIZE {
            return Err(crate::debug::runerror(l, "table overflow"));
        }
        let mut lsizenode = 0;
        let mut nhsize = nhsize;
        if nhsize != 0 {
            lsizenode = ceillog2(nhsize as u32);
            if lsizenode > MAXBITS {
                return Err(crate::debug::runerror(l, "table overflow"));
            }
            nhsize = 1 << lsizenode;
        }

        let oldasize = (*t).sizearray;
        let oldhsize = 1i32 << (*t).lsizenode;
        let oldarray = (*t).array;
        let oldnode = (*t).node;
        let old_inline_array = (*t).has_inline_array();
        let old_inline_node = (*t).has_inline_node();

        if nhsize == 0 && oldnode == dummynode() && nasize >= oldasize {
            if nasize != oldasize {
                setarrayvector(l, t, nasize)?;
            }
            (*t).lastfree = 0;
            return Ok(());
        }

        if nasize > oldasize && nhsize == oldhsize && oldnode != dummynode() {
            let unchanged = (0..oldhsize).all(|i| {
                let n = &*oldnode.add(i as usize);
                n.key.next() == 0
                    && n.key.tt() != T_NUMBER
                    && (!n.val.is_nil() || n.key.tt() == T_NIL)
            });
            if unchanged {
                setarrayvector(l, t, nasize)?;
                (*t).lastfree = nhsize;
                return Ok(());
            }
        }

        let mut newarray = oldarray;
        if nasize != oldasize {
            newarray = if nasize == 0 {
                std::ptr::null_mut()
            } else {
                gc::alloc_values(l, nasize as usize)?
            };
            let kept = nasize.min(oldasize) as usize;
            if kept != 0 {
                std::ptr::copy_nonoverlapping(oldarray, newarray, kept);
            }
        }

        let mut newnode = dummynode();
        if nhsize != 0 {
            newnode = match gc::alloc_array::<LuaNode>(l, nhsize as usize) {
                Ok(node) => node,
                Err(e) => {
                    if newarray != oldarray {
                        gc::free_array(l, newarray, nasize as usize);
                    }
                    return Err(e);
                }
            };
            std::ptr::write_bytes(newnode, 0, nhsize as usize);
        }

        (*t).array = newarray;
        (*t).sizearray = nasize;
        (*t).node = newnode;
        (*t).lsizenode = lsizenode as u8;
        (*t).nodemask8 = ((1i32 << lsizenode) - 1) as u8;
        (*t).lastfree = nhsize;
        if (*t).inline_class != 0
            && (newnode != dummynode()
                || (!newarray.is_null() && newarray as *mut u8 != (*t).inline_ptr()))
        {
            (*t).inline_class |= Table::INLINE_EXTERNAL_BIT;
        }

        for i in nasize..oldasize {
            let v = *oldarray.add(i as usize);
            if !v.is_nil() {
                let ok = Value::number((i + 1) as f64);
                *reinsertkey(l, t, &ok, false) = v;
            }
        }
        for i in (0..oldhsize).rev() {
            let old = oldnode.add(i as usize);
            if !(*old).val.is_nil() {
                let ok = (*old).key.value();
                *reinsertkey(l, t, &ok, true) = (*old).val;
            }
        }

        if nasize != oldasize && !old_inline_array {
            gc::free_array(l, oldarray, oldasize as usize);
        }
        if oldnode != dummynode() && !old_inline_node {
            gc::free_array(l, oldnode, oldhsize as usize);
        }
        Ok(())
    }
}

unsafe fn adjustasize(t: *mut Table, size: i32, extraintkey: i32) -> i32 {
    unsafe {
        let tbound = (*t).node != dummynode() || size < (*t).sizearray;
        let mut size = size;
        while size + 1 == extraintkey || (tbound && !(*getnum(t, size + 1)).is_nil()) {
            size += 1;
        }
        size
    }
}

pub unsafe fn resizearray(l: *mut State, t: *mut Table, nasize: i32) -> VResult<()> {
    unsafe {
        if nasize > MAXSIZE {
            return Err(crate::debug::runerror(l, "table overflow"));
        }
        let nsize = if (*t).node == dummynode() {
            0
        } else {
            (*t).sizenode()
        };
        let asize = adjustasize(t, nasize, -1);
        resize(l, t, asize, nsize)
    }
}

pub unsafe fn resizehash(l: *mut State, t: *mut Table, nhsize: i32) -> VResult<()> {
    unsafe { resize(l, t, (*t).sizearray, nhsize) }
}

fn computesizes(nums: &[i32], narray: &mut i32) -> i32 {
    let mut a = 0;
    let mut na = 0;
    let mut n = 0;
    let mut i = 0;
    let mut twotoi: i32 = 1;
    while twotoi / 2 < *narray {
        if nums[i] > 0 {
            a += nums[i];
            if a > twotoi / 2 {
                n = twotoi;
                na = a;
            }
        }
        if a == *narray {
            break;
        }
        i += 1;
        twotoi = twotoi.wrapping_mul(2);
    }
    *narray = n;
    na
}

fn countint(key: f64, nums: &mut [i32]) -> i32 {
    let k = arrayindex(key);
    if 0 < k && k <= MAXSIZE {
        nums[ceillog2(k as u32) as usize] += 1;
        1
    } else {
        0
    }
}

unsafe fn numusearray(t: *const Table, nums: &mut [i32]) -> i32 {
    unsafe {
        let mut ause = 0;
        let mut i = 1;
        let mut ttlg = 1;
        for lg in 0..=MAXBITS {
            let mut lc = 0;
            let mut lim = ttlg;
            if lim > (*t).sizearray {
                lim = (*t).sizearray;
                if i > lim {
                    break;
                }
            }
            while i <= lim {
                if !(*(*t).array.add(i as usize - 1)).is_nil() {
                    lc += 1;
                }
                i += 1;
            }
            nums[lg as usize] += lc;
            ause += lc;
            ttlg *= 2;
        }
        ause
    }
}

unsafe fn numusehash(t: *const Table, nums: &mut [i32], pnasize: &mut i32) -> i32 {
    unsafe {
        let mut totaluse = 0;
        let mut ause = 0;
        let mut i = (*t).sizenode();
        while i > 0 {
            i -= 1;
            let n = (*t).node.add(i as usize);
            if !(*n).val.is_nil() {
                if (*n).key.tt() == T_NUMBER {
                    ause += countint(f64::from_bits((*n).key.v), nums);
                }
                totaluse += 1;
            }
        }
        *pnasize += ause;
        totaluse
    }
}

unsafe fn hashslotsused(t: *const Table) -> i32 {
    unsafe {
        let mut used = 0;
        for i in 0..(*t).sizenode() {
            used += (!(*(*t).node.add(i as usize)).val.is_nil()) as i32;
        }
        used
    }
}

unsafe fn rehash(l: *mut State, t: *mut Table, is_int_key: bool, newintkey: i32) -> VResult<()> {
    unsafe {
        if !is_int_key {
            let nh = hashslotsused(t) + 1;
            return resize(l, t, (*t).sizearray, nh);
        }
        let mut nums = [0i32; MAXBITS as usize + 1];
        let mut nasize = 0;
        let mut totaluse = 0;
        if (*t).sizearray != 0 {
            nasize = numusearray(t, &mut nums);
            totaluse = nasize;
        }
        if (*t).node != dummynode() {
            totaluse += numusehash(t, &mut nums, &mut nasize);
        }
        if 0 < newintkey && newintkey <= MAXSIZE {
            nums[ceillog2(newintkey as u32) as usize] += 1;
            nasize += 1;
        }
        totaluse += 1;
        let na = computesizes(&nums, &mut nasize);
        let mut nh = totaluse - na;
        let nadjusted = adjustasize(t, nasize, newintkey);
        let aextra = nadjusted - nasize;
        if aextra != 0 {
            nh -= aextra;
            nasize = nadjusted + aextra;
            nasize = adjustasize(t, nasize, newintkey);
        }
        resize(l, t, nasize, nh)
    }
}

unsafe fn getfreepos(t: *mut Table) -> *mut LuaNode {
    unsafe {
        while (*t).lastfree > 0 {
            (*t).lastfree -= 1;
            let n = (*t).node.add((*t).lastfree as usize);
            if (*n).key.tt() == T_NIL {
                return n;
            }
        }
        null_mut()
    }
}

unsafe fn newcollidingkey(t: *mut Table, mp: *mut LuaNode, n: *mut LuaNode) -> *mut LuaNode {
    unsafe {
        let mk = (*mp).key.value();
        let mut othern = mainposition(t, &mk);
        if othern != mp {
            while othern.offset((*othern).key.next() as isize) != mp {
                othern = othern.offset((*othern).key.next() as isize);
            }
            (*othern).key.set_next(n.offset_from(othern) as i32);
            *n = *mp;
            if (*mp).key.next() != 0 {
                let nn = (*n).key.next() + mp.offset_from(n) as i32;
                (*n).key.set_next(nn);
                (*mp).key.set_next(0);
            }
            (*mp).val = Value::NIL;
            mp
        } else {
            if (*mp).key.next() != 0 {
                let target = mp.offset((*mp).key.next() as isize);
                (*n).key.set_next(target.offset_from(n) as i32);
            }
            (*mp).key.set_next(n.offset_from(mp) as i32);
            n
        }
    }
}

#[inline(always)]
unsafe fn setnodekey(n: *mut LuaNode, key: &Value) {
    unsafe { (*n).key.set_value(key) }
}

#[inline(never)]
unsafe fn newkeytagged(
    l: *mut State,
    t: *mut Table,
    key: &Value,
    is_int_key: bool,
    newintkey: i32,
) -> VResult<*mut Value> {
    unsafe {
        if is_int_key && newintkey == (*t).sizearray + 1 {
            rehash(l, t, true, newintkey)?;
            if (newintkey as u32).wrapping_sub(1) < (*t).sizearray as u32 {
                return Ok((*t).array.add(newintkey as usize - 1));
            }
            return newkeytagged(l, t, key, is_int_key, newintkey);
        }
        let mut mp = mainposition(t, key);
        if !(*mp).val.is_nil() || mp == dummynode() {
            let n = getfreepos(t);
            if n.is_null() {
                rehash(l, t, is_int_key, newintkey)?;
                if is_int_key && (newintkey as u32).wrapping_sub(1) < (*t).sizearray as u32 {
                    return Ok((*t).array.add(newintkey as usize - 1));
                }
                return newkeytagged(l, t, key, is_int_key, newintkey);
            }
            mp = newcollidingkey(t, mp, n);
        }
        setnodekey(mp, key);
        note_metamethod_key(t, key);
        gc::barrier_t(l, t, key);
        Ok(&mut (*mp).val)
    }
}

#[inline(always)]
unsafe fn note_metamethod_key(t: *mut Table, key: &Value) {
    unsafe {
        if key.tt == T_STRING && (*key.ts()).as_bytes().starts_with(b"__") {
            (*t).has_mm_key = 1;
        }
    }
}

unsafe fn reinsertkey(
    l: *mut State,
    t: *mut Table,
    key: &Value,
    checkarraypart: bool,
) -> *mut Value {
    unsafe {
        if checkarraypart && key.tt == T_NUMBER {
            let n = key.n();
            let k = num2int(n);
            if k as f64 == n && (k as u32).wrapping_sub(1) < (*t).sizearray as u32 {
                return (*t).array.add(k as usize - 1);
            }
        }
        let mut mp = mainposition(t, key);
        if !(*mp).val.is_nil() || mp == dummynode() {
            mp = newcollidingkey(t, mp, getfreepos(t));
        }
        setnodekey(mp, key);
        note_metamethod_key(t, key);
        gc::barrier_t(l, t, key);
        &mut (*mp).val
    }
}

#[inline(always)]
pub unsafe fn getnum(t: *const Table, key: i32) -> *const Value {
    unsafe {
        if (key as u32).wrapping_sub(1) < (*t).sizearray as u32 {
            return (*t).array.add(key as usize - 1);
        }
        if (*t).node != dummynode() {
            let nk = key as f64;
            let mut n = hashnum(t, nk);
            loop {
                if (*n).key.tt() == T_NUMBER && f64::from_bits((*n).key.v) == nk {
                    return &(*n).val;
                }
                if (*n).key.next() == 0 {
                    break;
                }
                n = n.offset((*n).key.next() as isize);
            }
        }
        nilobject()
    }
}

#[inline]
pub unsafe fn getstr(t: *const Table, key: *const LString) -> *const Value {
    unsafe {
        let mut n = hashstr(t, key);
        loop {
            if (*n).key.tt() == T_STRING && (*n).key.v == key as u64 {
                return &(*n).val;
            }
            if (*n).key.next() == 0 {
                break;
            }
            n = n.offset((*n).key.next() as isize);
        }
        nilobject()
    }
}

pub unsafe fn getp(t: *const Table, key: *mut std::ffi::c_void, tag: u32) -> *const Value {
    unsafe {
        let mut n = hashpointer(t, key as u64);
        loop {
            let k = &(*n).key;
            if k.tt() == T_LIGHTUSERDATA && k.v == key as u64 && k.extra == tag {
                return &(*n).val;
            }
            if k.next() == 0 {
                break;
            }
            n = n.offset(k.next() as isize);
        }
        nilobject()
    }
}

unsafe fn chainsearch(t: *const Table, key: &Value) -> *const Value {
    unsafe {
        let mut n = mainposition(t, key);
        loop {
            if (*n).key.tt() == key.tt && raw_equal_key(&(*n).key, key) {
                return &(*n).val;
            }
            if (*n).key.next() == 0 {
                break;
            }
            n = n.offset((*n).key.next() as isize);
        }
        nilobject()
    }
}

#[inline]
pub unsafe fn get(t: *const Table, key: &Value) -> *const Value {
    unsafe {
        if key.tt == T_NUMBER {
            let n = key.n();
            let k = num2int(n);
            if k as f64 == n {
                return getnum(t, k);
            }
        } else if key.tt == T_STRING {
            return getstr(t, key.ts());
        }
        get_other(t, key)
    }
}

unsafe fn get_other(t: *const Table, key: &Value) -> *const Value {
    unsafe {
        match key.tt {
            T_NIL => nilobject(),
            T_LIGHTUSERDATA => getp(t, key.p(), key.extra),
            T_TABLE | T_FUNCTION | T_USERDATA | T_THREAD | T_BUFFER => {
                let mut n = hashpointer(t, key.v);
                loop {
                    let k = &(*n).key;
                    if k.v == key.v && k.tt() == key.tt {
                        return &(*n).val;
                    }
                    if k.next() == 0 {
                        return nilobject();
                    }
                    n = n.offset(k.next() as isize);
                }
            }
            T_NUMBER => {
                let wanted = key.n();
                let mut n = hashnum(t, wanted);
                loop {
                    let k = &(*n).key;
                    if k.tt() == T_NUMBER && f64::from_bits(k.v) == wanted {
                        return &(*n).val;
                    }
                    if k.next() == 0 {
                        return nilobject();
                    }
                    n = n.offset(k.next() as isize);
                }
            }
            T_VECTOR => {
                let mut n = hashvec(t, key);
                loop {
                    if (*n).key.tt() == T_VECTOR && raw_equal_key(&(*n).key, key) {
                        return &(*n).val;
                    }
                    if (*n).key.next() == 0 {
                        return nilobject();
                    }
                    n = n.offset((*n).key.next() as isize);
                }
            }
            _ => chainsearch(t, key),
        }
    }
}

pub unsafe fn set(l: *mut State, t: *mut Table, key: &Value) -> VResult<*mut Value> {
    unsafe {
        let p = get(t, key);
        (*t).tmcache = 0;
        if p != nilobject() {
            Ok(p as *mut Value)
        } else {
            newkey(l, t, key)
        }
    }
}

#[inline]
pub unsafe fn setslot(
    l: *mut State,
    t: *mut Table,
    slot: *const Value,
    key: &Value,
) -> VResult<*mut Value> {
    unsafe {
        (*t).tmcache = 0;
        if slot == nilobject() {
            newkey(l, t, key)
        } else {
            Ok(slot as *mut Value)
        }
    }
}

pub unsafe fn newkey(l: *mut State, t: *mut Table, key: &Value) -> VResult<*mut Value> {
    unsafe {
        match key.tt {
            T_NIL => Err(crate::debug::runerror(l, "table index is nil")),
            T_NUMBER => {
                let n = key.n();
                if n.is_nan() {
                    return Err(crate::debug::runerror(l, "table index is NaN"));
                }
                let k = num2int(n);
                if k as f64 == n {
                    newkeytagged(l, t, key, true, k)
                } else {
                    newkeytagged(l, t, key, false, -1)
                }
            }
            T_VECTOR => {
                let v = key.vec();
                if v[0].is_nan() || v[1].is_nan() || v[2].is_nan() {
                    return Err(crate::debug::runerror(l, "table index contains NaN"));
                }
                newkeytagged(l, t, key, false, -1)
            }
            _ => newkeytagged(l, t, key, false, -1),
        }
    }
}

pub unsafe fn setnum(l: *mut State, t: *mut Table, key: i32) -> VResult<*mut Value> {
    unsafe {
        if (key as u32).wrapping_sub(1) < (*t).sizearray as u32 {
            return Ok((*t).array.add(key as usize - 1));
        }
        let p = getnum(t, key);
        if p != nilobject() {
            return Ok(p as *mut Value);
        }
        let k = Value::number(key as f64);
        newkeytagged(l, t, &k, true, key)
    }
}

pub unsafe fn setstr(l: *mut State, t: *mut Table, key: *mut LString) -> VResult<*mut Value> {
    unsafe {
        let p = getstr(t, key);
        (*t).tmcache = 0;
        if p != nilobject() {
            return Ok(p as *mut Value);
        }
        let k = Value::string(key);
        newkeytagged(l, t, &k, false, -1)
    }
}

#[inline(always)]
pub unsafe fn gval2slot(t: *const Table, v: *const Value) -> i32 {
    unsafe { (v as *const LuaNode).offset_from((*t).node) as i32 }
}

unsafe fn findindex(l: *mut State, t: *mut Table, key: &Value) -> VResult<i32> {
    unsafe {
        if key.is_nil() {
            return Ok(-1);
        }
        let i = if key.tt == T_NUMBER {
            arrayindex(key.n())
        } else {
            -1
        };
        if 0 < i && i <= (*t).sizearray {
            return Ok(i - 1);
        }
        let mut n = mainposition(t, key);
        loop {
            let k = &(*n).key;
            if raw_equal_key(k, key)
                || (k.tt() == T_DEADKEY && key.is_collectable() && k.v == key.v)
            {
                let i = n.offset_from((*t).node) as i32;
                return Ok(i + (*t).sizearray);
            }
            if k.next() == 0 {
                break;
            }
            n = n.offset(k.next() as isize);
        }
        Err(crate::debug::runerror(l, "invalid key to 'next'"))
    }
}

pub unsafe fn next(l: *mut State, t: *mut Table, key: *mut Value) -> VResult<bool> {
    unsafe {
        let mut i = findindex(l, t, &*key)? + 1;
        while i < (*t).sizearray {
            let v = (*t).array.add(i as usize);
            if !(*v).is_nil() {
                *key = Value::number((i + 1) as f64);
                *key.add(1) = *v;
                return Ok(true);
            }
            i += 1;
        }
        i -= (*t).sizearray;
        while i < (*t).sizenode() {
            let n = (*t).node.add(i as usize);
            if !(*n).val.is_nil() {
                *key = (*n).key.value();
                *key.add(1) = (*n).val;
                return Ok(true);
            }
            i += 1;
        }
        Ok(false)
    }
}

#[inline(always)]
unsafe fn maybesetaboundary(t: *mut Table, boundary: i32) {
    unsafe {
        if (*t).lastfree <= 0 {
            (*t).lastfree = -boundary;
        }
    }
}

#[inline(always)]
unsafe fn getaboundary(t: *const Table) -> i32 {
    unsafe {
        if (*t).lastfree < 0 {
            -(*t).lastfree
        } else {
            (*t).sizearray
        }
    }
}

unsafe fn updateaboundary(t: *mut Table, boundary: i32) -> i32 {
    unsafe {
        let a = (*t).array;
        if boundary < (*t).sizearray && (*a.add(boundary as usize - 1)).is_nil() {
            if boundary >= 2 && !(*a.add(boundary as usize - 2)).is_nil() {
                maybesetaboundary(t, boundary - 1);
                return boundary - 1;
            }
        } else if boundary + 1 < (*t).sizearray
            && !(*a.add(boundary as usize)).is_nil()
            && (*a.add(boundary as usize + 1)).is_nil()
        {
            maybesetaboundary(t, boundary + 1);
            return boundary + 1;
        }
        0
    }
}

#[inline(always)]
pub unsafe fn note_appended(t: *mut Table, pos: i32) {
    unsafe {
        if (*t).lastfree == -(pos - 1)
            && pos < (*t).sizearray
            && (*(*t).array.add(pos as usize)).is_nil()
        {
            (*t).lastfree = -pos;
        }
    }
}

pub unsafe fn getn(t: *mut Table) -> i32 {
    unsafe {
        let boundary = getaboundary(t);
        let a = (*t).array;
        if boundary > 0 {
            if !(*a.add((*t).sizearray as usize - 1)).is_nil() && (*t).node == dummynode() {
                return (*t).sizearray;
            }
            if boundary < (*t).sizearray
                && !(*a.add(boundary as usize - 1)).is_nil()
                && (*a.add(boundary as usize)).is_nil()
            {
                return boundary;
            }
            let found = updateaboundary(t, boundary);
            if found > 0 {
                return found;
            }
        }
        let j = (*t).sizearray;
        if j > 0 && (*a.add(j as usize - 1)).is_nil() {
            let mut base = 0usize;
            let mut rest = j as usize;
            loop {
                let half = rest >> 1;
                if half == 0 {
                    break;
                }
                if !(*a.add(base + half)).is_nil() {
                    base += half;
                }
                rest -= half;
            }
            let boundary = (!(*a.add(base)).is_nil()) as i32 + base as i32;
            maybesetaboundary(t, boundary);
            boundary
        } else {
            j
        }
    }
}

pub unsafe fn clone(l: *mut State, tt: *mut Table) -> VResult<*mut Table> {
    unsafe {
        if (*tt).sizearray == 0 && (*tt).node != dummynode() {
            let size = 1usize << (*tt).lsizenode;
            let total = Table::INLINE_OFFSET + size * size_of::<LuaNode>();
            if total <= gc::POOL_LIMIT {
                let t: *mut Table = gc::new_object(l, total, T_TABLE as u8)?;
                let node = (*t).inline_ptr() as *mut LuaNode;
                (*t).metatable = (*tt).metatable;
                (*t).tmcache = (*tt).tmcache;
                (*t).array = null_mut();
                (*t).sizearray = 0;
                (*t).lsizenode = (*tt).lsizenode;
                (*t).nodemask8 = (*tt).nodemask8;
                (*t).readonly = 0;
                (*t).safeenv = 0;
                (*t).inline_class = (total / gc::POOL_GRANULE) as u8;
                (*t).has_mm_key = (*tt).has_mm_key;
                (*t).node = node;
                (*t).lastfree = (*tt).lastfree;
                std::ptr::copy_nonoverlapping((*tt).node, node, size);
                return Ok(t);
            }
        } else if (*tt).node == dummynode() && (*tt).sizearray > 0 {
            let size = (*tt).sizearray as usize;
            let total = Table::INLINE_OFFSET + size * size_of::<Value>();
            if total <= gc::POOL_LIMIT {
                let t: *mut Table = gc::new_object(l, total, T_TABLE as u8)?;
                let array = (*t).inline_ptr() as *mut Value;
                (*t).metatable = (*tt).metatable;
                (*t).tmcache = (*tt).tmcache;
                (*t).array = array;
                (*t).sizearray = (*tt).sizearray;
                (*t).lsizenode = 0;
                (*t).nodemask8 = 0;
                (*t).readonly = 0;
                (*t).safeenv = 0;
                (*t).inline_class = (total / gc::POOL_GRANULE) as u8;
                (*t).has_mm_key = 0;
                (*t).node = dummynode();
                (*t).lastfree = 0;
                maybesetaboundary(t, getaboundary(tt));
                std::ptr::copy_nonoverlapping((*tt).array, array, size);
                return Ok(t);
            }
        }
        let t: *mut Table = gc::new_object(l, size_of::<Table>(), T_TABLE as u8)?;
        (*t).metatable = (*tt).metatable;
        (*t).tmcache = (*tt).tmcache;
        (*t).array = null_mut();
        (*t).sizearray = 0;

        (*t).lsizenode = 0;
        (*t).nodemask8 = 0;
        (*t).readonly = 0;
        (*t).safeenv = 0;
        (*t).inline_class = 0;
        (*t).has_mm_key = (*tt).has_mm_key;
        (*t).node = dummynode();
        (*t).lastfree = 0;
        if (*tt).sizearray != 0 {
            (*t).array = gc::alloc_array::<Value>(l, (*tt).sizearray as usize)?;
            maybesetaboundary(t, getaboundary(tt));
            (*t).sizearray = (*tt).sizearray;
            std::ptr::copy_nonoverlapping((*tt).array, (*t).array, (*t).sizearray as usize);
        }
        if (*tt).node != dummynode() {
            let size = 1usize << (*tt).lsizenode;
            (*t).node = gc::alloc_array::<LuaNode>(l, size)?;
            (*t).lsizenode = (*tt).lsizenode;
            (*t).nodemask8 = (*tt).nodemask8;
            std::ptr::copy_nonoverlapping((*tt).node, (*t).node, size);
            (*t).lastfree = (*tt).lastfree;
        }
        Ok(t)
    }
}

pub unsafe fn clear(t: *mut Table) {
    unsafe {
        (*t).has_mm_key = 0;
        for i in 0..(*t).sizearray as usize {
            *(*t).array.add(i) = Value::NIL;
        }
        maybesetaboundary(t, 0);
        if (*t).node != dummynode() {
            let size = (*t).sizenode();
            (*t).lastfree = size;
            for i in 0..size as usize {
                let n = (*t).node.add(i);
                (*n).key = TKey {
                    v: 0,
                    extra: 0,
                    tt_next: 0,
                };
                (*n).val = Value::NIL;
            }
        }
        (*t).tmcache = !0;
    }
}

pub unsafe fn rebuild_metacache(l: *mut State, t: *mut Table) {
    unsafe {
        let g = (*l).global;
        let cache = (*t).array.sub(metacache_size());
        let mut tmcache: u8 = 0;
        for i in 0..TM_N {
            let val = *getstr(t, (*g).tmname[i]);
            *cache.add(TM_N - (i + 1)) = val;
            if i <= crate::tm::TM_EQ as usize && val.is_nil() {
                tmcache |= 1u8 << i;
            }
        }
        (*t).tmcache = tmcache;
    }
}

unsafe fn may_hold_metamethods(t: *const Table) -> bool {
    unsafe {
        let size = (*t).sizenode() as usize;
        if size > TM_N {
            return true;
        }
        for i in 0..size {
            let n = (*t).node.add(i);
            if (*n).key.tt() != T_STRING || (*n).val.is_nil() {
                continue;
            }
            let key = (*n).key.v as *const LString;
            if (*key).len >= 2 {
                let data = (*key).data();
                if *data == b'_' && *data.add(1) == b'_' {
                    return true;
                }
            }
        }
        false
    }
}

pub unsafe fn setreadonly(l: *mut State, t: *mut Table, readonly: bool) -> VResult<()> {
    unsafe {
        if ((*t).readonly != 0) == readonly {
            return Ok(());
        }
        if readonly {
            (*t).readonly = 1;
            if (*t).node == dummynode() {
                return Ok(());
            }
            if (*t).has_mm_key == 0 || !may_hold_metamethods(t) {
                let mut tmcache: u8 = 0;
                for i in 0..=crate::tm::TM_EQ as usize {
                    tmcache |= 1u8 << i;
                }
                (*t).tmcache = tmcache;
                return Ok(());
            }
            let g = (*l).global;
            let mut metamethods = [Value::NIL; TM_N];
            let mut found = false;
            let mut tmcache: u8 = 0;
            for i in 0..TM_N {
                let val = *getstr(t, (*g).tmname[i]);
                metamethods[TM_N - (i + 1)] = val;
                let has = !val.is_nil();
                found |= has;
                if i <= crate::tm::TM_EQ as usize && !has {
                    tmcache |= 1u8 << i;
                }
            }
            (*t).tmcache = tmcache;
            if found {
                let size = (*t).sizearray as usize;
                let old_inline_array = (*t).has_inline_array();
                if let Ok(newarray) = gc::alloc_array::<Value>(l, size + TM_N) {
                    let oldarray = (*t).array;
                    if size != 0 {
                        std::ptr::copy_nonoverlapping(oldarray, newarray.add(TM_N), size);
                    }
                    std::ptr::copy_nonoverlapping(metamethods.as_ptr(), newarray, TM_N);
                    (*t).array = newarray.add(TM_N);
                    (*t).readonly |= 2;
                    if (*t).inline_class != 0 {
                        (*t).inline_class |= Table::INLINE_EXTERNAL_BIT;
                    }
                    if !old_inline_array {
                        gc::free_array(l, oldarray, size);
                    }
                }
            }
        } else {
            if (*t).readonly & 2 != 0 {
                let oldarray = (*t).array;
                let size = (*t).sizearray as usize;
                let mut newarray = null_mut();
                if size != 0 {
                    newarray = gc::alloc_array::<Value>(l, size)?;
                    std::ptr::copy_nonoverlapping(oldarray, newarray, size);
                }
                (*t).array = newarray;
                gc::free_array(l, oldarray.sub(TM_N), size + TM_N);
            }
            (*t).readonly = 0;
        }
        Ok(())
    }
}

pub unsafe fn rawfind(t: *mut Table, startpos: i32, value: &Value) -> i32 {
    unsafe {
        if value.is_nil() || startpos < 1 {
            return 0;
        }
        let len = (*t).sizearray;
        if startpos <= len {
            let arr = (*t).array;
            let start = (startpos - 1) as usize;
            let end = len as usize;
            match value.tt {
                T_NUMBER => {
                    let target = value.n();
                    if target.is_nan() {
                        return 0;
                    }
                    for i in start..end {
                        let e = &*arr.add(i);
                        if e.tt == T_NUMBER {
                            if e.n() == target {
                                return i as i32 + 1;
                            }
                        } else if e.tt == T_NIL {
                            return 0;
                        }
                    }
                }
                T_STRING | T_TABLE | T_FUNCTION | T_USERDATA | T_THREAD | T_BUFFER | T_INTEGER => {
                    let target_tt = value.tt;
                    let target_v = value.v;
                    for i in start..end {
                        let e = &*arr.add(i);
                        if e.tt == target_tt {
                            if e.v == target_v {
                                return i as i32 + 1;
                            }
                        } else if e.tt == T_NIL {
                            return 0;
                        }
                    }
                }
                T_BOOLEAN => {
                    let target_b = value.b();
                    for i in start..end {
                        let e = &*arr.add(i);
                        if e.tt == T_BOOLEAN {
                            if e.b() == target_b {
                                return i as i32 + 1;
                            }
                        } else if e.tt == T_NIL {
                            return 0;
                        }
                    }
                }
                T_VECTOR => {
                    let target = value.vec();
                    if target[0].is_nan() || target[1].is_nan() || target[2].is_nan() {
                        return 0;
                    }
                    for i in start..end {
                        let e = &*arr.add(i);
                        if e.tt == T_VECTOR {
                            let v = e.vec();
                            if v[0] == target[0] && v[1] == target[1] && v[2] == target[2] {
                                return i as i32 + 1;
                            }
                        } else if e.tt == T_NIL {
                            return 0;
                        }
                    }
                }
                T_LIGHTUSERDATA => {
                    let target_v = value.v;
                    let target_extra = value.extra;
                    for i in start..end {
                        let e = &*arr.add(i);
                        if e.tt == T_LIGHTUSERDATA {
                            if e.v == target_v && e.extra == target_extra {
                                return i as i32 + 1;
                            }
                        } else if e.tt == T_NIL {
                            return 0;
                        }
                    }
                }
                _ => {
                    for i in start..end {
                        let e = &*arr.add(i);
                        if e.is_nil() {
                            return 0;
                        }
                        if e.raw_equal(value) {
                            return i as i32 + 1;
                        }
                    }
                }
            }
            if (*t).node == dummynode() {
                return 0;
            }
            let mut i = len + 1;
            loop {
                let v = getnum(t, i);
                if (*v).is_nil() {
                    return 0;
                }
                if (*v).raw_equal(value) {
                    return i;
                }
                i += 1;
            }
        }
        if (*t).node == dummynode() {
            return 0;
        }
        let mut i = startpos;
        loop {
            let v = getnum(t, i);
            if (*v).is_nil() {
                return 0;
            }
            if (*v).raw_equal(value) {
                return i;
            }
            i += 1;
        }
    }
}
