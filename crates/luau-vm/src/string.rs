use std::ptr::null_mut;

use crate::gc::{self, BLACK_BIT, FIXED_BIT, OLD_BIT, SURVIVOR_BIT};
use crate::object::*;
use crate::state::State;
use crate::value::*;
use crate::{Status, VResult};

pub const MAXSSIZE: usize = 1 << 30;

pub struct StringTable {
    pub hash: Vec<*mut LString>,
    pub nuse: u32,
}

impl StringTable {
    pub fn new() -> StringTable {
        StringTable {
            hash: Vec::new(),
            nuse: 0,
        }
    }
}

impl Default for StringTable {
    fn default() -> Self {
        StringTable::new()
    }
}

#[inline]
pub fn hash(s: &[u8]) -> u32 {
    let mut a: u32 = 0;
    let mut b: u32 = 0;
    let mut h: u32 = s.len() as u32;
    let mut len = s.len();
    let mut p = s.as_ptr();
    // SAFETY: only reads within `s`
    unsafe {
        while len >= 32 {
            let block = |i: usize| (p.add(i) as *const u32).read_unaligned().to_le();
            a = a.wrapping_add(block(0));
            b = b.wrapping_add(block(4));
            h = h.wrapping_add(block(8));
            a ^= h;
            a = a.wrapping_sub(h.rotate_right(14));
            b ^= a;
            b = b.wrapping_sub(a.rotate_right(11));
            h ^= b;
            h = h.wrapping_sub(b.rotate_right(25));
            p = p.add(12);
            len -= 12;
        }
        while len > 0 {
            h ^= (h << 5)
                .wrapping_add(h >> 2)
                .wrapping_add(*p.add(len - 1) as u32);
            len -= 1;
        }
    }
    h
}

#[inline(always)]
pub unsafe fn same_bytes(a: *const u8, b: *const u8, len: usize) -> bool {
    unsafe {
        let word = |p: *const u8, i: usize| (p.add(i) as *const u64).read_unaligned();
        let half = |p: *const u8, i: usize| (p.add(i) as *const u32).read_unaligned();
        if len > 32 {
            std::slice::from_raw_parts(a, len) == std::slice::from_raw_parts(b, len)
        } else if len >= 8 {
            let mut i = 0;
            while i + 8 < len {
                if word(a, i) != word(b, i) {
                    return false;
                }
                i += 8;
            }
            word(a, len - 8) == word(b, len - 8)
        } else if len >= 4 {
            half(a, 0) == half(b, 0) && half(a, len - 4) == half(b, len - 4)
        } else if len > 0 {
            *a == *b && *a.add(len / 2) == *b.add(len / 2) && *a.add(len - 1) == *b.add(len - 1)
        } else {
            true
        }
    }
}

#[inline(always)]
pub unsafe fn copy_bytes(to: *mut u8, from: *const u8, len: usize) {
    unsafe {
        if len > 32 {
            std::ptr::copy_nonoverlapping(from, to, len);
        } else if len >= 16 {
            let head = (from as *const [u64; 2]).read_unaligned();
            let tail = (from.add(len - 16) as *const [u64; 2]).read_unaligned();
            (to as *mut [u64; 2]).write_unaligned(head);
            (to.add(len - 16) as *mut [u64; 2]).write_unaligned(tail);
        } else if len >= 8 {
            let head = (from as *const u64).read_unaligned();
            let tail = (from.add(len - 8) as *const u64).read_unaligned();
            (to as *mut u64).write_unaligned(head);
            (to.add(len - 8) as *mut u64).write_unaligned(tail);
        } else if len >= 4 {
            let head = (from as *const u32).read_unaligned();
            let tail = (from.add(len - 4) as *const u32).read_unaligned();
            (to as *mut u32).write_unaligned(head);
            (to.add(len - 4) as *mut u32).write_unaligned(tail);
        } else if len > 0 {
            *to = *from;
            *to.add(len / 2) = *from.add(len / 2);
            *to.add(len - 1) = *from.add(len - 1);
        }
    }
}

#[inline(always)]
pub fn append(out: &mut Vec<u8>, s: &[u8]) {
    out.reserve(s.len());
    // SAFETY: reserved above
    unsafe {
        copy_bytes(out.as_mut_ptr().add(out.len()), s.as_ptr(), s.len());
        out.set_len(out.len() + s.len());
    }
}

#[inline(always)]
fn size_of_string(len: usize) -> usize {
    size_of::<LString>() + len + 1
}

pub unsafe fn resize(l: *mut State, newsize: usize) -> VResult<()> {
    unsafe {
        let tb = &mut (*(*l).global).strt;
        let mut newhash = vec![null_mut::<LString>(); newsize];
        for &head in &tb.hash {
            let mut p = head;
            while !p.is_null() {
                let next = (*p).next;
                let h1 = ((*p).hash as usize) & (newsize - 1);
                (*p).next = newhash[h1];
                newhash[h1] = p;
                p = next;
            }
        }
        tb.hash = newhash;
        Ok(())
    }
}

unsafe fn newlstr(l: *mut State, s: &[u8], h: u32) -> VResult<*mut LString> {
    unsafe {
        if s.len() > MAXSSIZE {
            return Err(crate::debug::runerror(l, "string length overflow"));
        }
        let ts = gc::alloc_raw(l, size_of_string(s.len()))? as *mut LString;
        init_header(l, ts, s.len(), h);
        copy_bytes((*ts).data_mut(), s.as_ptr(), s.len());
        *(*ts).data_mut().add(s.len()) = 0;
        link(l, ts)?;
        Ok(ts)
    }
}

unsafe fn init_header(l: *mut State, ts: *mut LString, len: usize, h: u32) {
    unsafe {
        (*ts).gch.tt = T_STRING as u8;
        (*ts).gch.marked = (*(*l).global).gc.currentwhite;
        (*ts).gch.memcat = 0;
        (*ts).gch.next = null_mut();
        (*ts).atom = ATOM_UNDEF;
        (*ts).hash = h;
        (*ts).len = len as u32;
        (*ts).next = null_mut();
    }
}

unsafe fn link(l: *mut State, ts: *mut LString) -> VResult<()> {
    unsafe {
        let tb = &mut (*(*l).global).strt;
        let h1 = ((*ts).hash as usize) & (tb.hash.len() - 1);
        (*ts).next = tb.hash[h1];
        tb.hash[h1] = ts;
        tb.nuse += 1;
        (*(*l).global).gc.young_strings.push(ts);
        if tb.nuse as usize > tb.hash.len() && tb.hash.len() <= (i32::MAX as usize) / 2 {
            resize(l, tb.hash.len() * 2)?;
        }
        if let Some(cb) = (*(*l).global).cb.useratom {
            (*ts).atom = cb(l, (*ts).as_bytes());
        }
        Ok(())
    }
}

#[inline]
pub unsafe fn new_lstr(l: *mut State, s: &[u8]) -> VResult<*mut LString> {
    unsafe {
        let h = hash(s);
        let tb = &(*(*l).global).strt;
        let mut el = *tb.hash.get_unchecked((h as usize) & (tb.hash.len() - 1));
        while !el.is_null() {
            if (*el).hash == h
                && (*el).len as usize == s.len()
                && same_bytes((*el).data(), s.as_ptr(), s.len())
            {
                if (*el).gch.marked & BLACK_BIT == 0 && (*(*l).global).gc.running {
                    (*el).gch.marked |= BLACK_BIT;
                }
                return Ok(el);
            }
            el = (*el).next;
        }
        newlstr(l, s, h)
    }
}

#[inline]
pub unsafe fn new_str(l: *mut State, s: &str) -> VResult<*mut LString> {
    unsafe { new_lstr(l, s.as_bytes()) }
}

pub unsafe fn buf_start(l: *mut State, len: usize) -> VResult<*mut LString> {
    unsafe {
        if len > MAXSSIZE {
            return Err(crate::debug::runerror(l, "string length overflow"));
        }
        let ts = gc::alloc_raw(l, size_of_string(len))? as *mut LString;
        init_header(l, ts, len, 0);
        *(*ts).data_mut().add(len) = 0;
        Ok(ts)
    }
}

pub unsafe fn buf_finish(l: *mut State, ts: *mut LString) -> VResult<*mut LString> {
    unsafe {
        let h = hash((*ts).as_bytes());
        let tb = &(*(*l).global).strt;
        let mut el = tb.hash[(h as usize) & (tb.hash.len() - 1)];
        while !el.is_null() {
            if (*el).hash == h
                && (*el).len == (*ts).len
                && same_bytes((*el).data(), (*ts).data(), (*ts).len as usize)
            {
                gc::free_raw(l, ts as *mut u8, size_of_string((*ts).len as usize));
                return Ok(el);
            }
            el = (*el).next;
        }
        (*ts).hash = h;
        link(l, ts)?;
        Ok(ts)
    }
}

pub unsafe fn free_string(l: *mut State, ts: *mut LString) {
    unsafe { gc::free_raw(l, ts as *mut u8, size_of_string((*ts).len as usize)) }
}

pub unsafe fn sweep(l: *mut State) {
    unsafe {
        let g = (*l).global;
        let n = (*g).strt.hash.len();
        for i in 0..n {
            let mut p: *mut *mut LString = &mut (*g).strt.hash[i];
            while !(*p).is_null() {
                let s = *p;
                if (*s).gch.marked & (BLACK_BIT | FIXED_BIT) != 0 {
                    (*s).gch.marked = ((*s).gch.marked & !(BLACK_BIT | SURVIVOR_BIT)) | OLD_BIT;
                    p = &mut (*s).next;
                } else {
                    *p = (*s).next;
                    (*g).strt.nuse -= 1;
                    free_string(l, s);
                }
            }
        }
        (*g).gc.young_strings.clear();
        let tb = &(*g).strt;
        if (tb.nuse as usize) < tb.hash.len() / 4 && tb.hash.len() > 64 {
            let _ = resize(l, tb.hash.len() / 2);
        }
    }
}

pub unsafe fn sweep_young(l: *mut State) {
    unsafe {
        let g = (*l).global;
        let mut young = std::mem::take(&mut (*g).gc.young_strings);
        young.retain(|&s| {
            let m = (*s).gch.marked;
            if m & (BLACK_BIT | FIXED_BIT) == 0 {
                let tb = &mut (*g).strt;
                let h1 = ((*s).hash as usize) & (tb.hash.len() - 1);
                let mut p: *mut *mut LString = &mut tb.hash[h1];
                while *p != s {
                    p = &mut (**p).next;
                }
                *p = (*s).next;
                tb.nuse -= 1;
                free_string(l, s);
                false
            } else if m & (SURVIVOR_BIT | FIXED_BIT) != 0 {
                (*s).gch.marked = (m & !(BLACK_BIT | SURVIVOR_BIT)) | OLD_BIT;
                false
            } else {
                (*s).gch.marked = (m & !BLACK_BIT) | SURVIVOR_BIT;
                true
            }
        });
        (*g).gc.young_strings = young;
    }
}

pub unsafe fn free_table(l: *mut State) {
    unsafe {
        let g = (*l).global;
        let hash = std::mem::take(&mut (*g).strt.hash);
        for head in hash {
            let mut p = head;
            while !p.is_null() {
                let next = (*p).next;
                free_string(l, p);
                p = next;
            }
        }
        (*g).strt.nuse = 0;
    }
}

pub fn _status(_: Status) {}
