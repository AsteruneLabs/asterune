use std::alloc::Layout;
use std::ptr::null_mut;

use crate::object::*;
use crate::state::*;
use crate::table::dummynode;
use crate::tm::{TM_MODE, fasttm_g};
use crate::value::*;
use crate::{Status, VResult};

pub const BLACK_BIT: u8 = 1 << 2;
pub const FIXED_BIT: u8 = 1 << 3;
pub const SURVIVOR_BIT: u8 = 1 << 4;
pub const OLD_BIT: u8 = 1 << 5;
pub const TOUCHED_BIT: u8 = 1 << 6;

const MIN_NURSERY: usize = 1024 * 1024;
const MAX_NURSERY: usize = 128 * 1024 * 1024;
const MIN_MAJOR_GROWTH: usize = 32 * 1024 * 1024;
const LARGE_BLOCK: usize = 64 * 1024;

pub struct Pools {
    pub(crate) free: [*mut u8; POOL_CLASSES + 1],
    bump: [*mut u8; POOL_CLASSES + 1],
    bump_end: [*mut u8; POOL_CLASSES + 1],
    chunks: Vec<*mut u8>,
}

pub(crate) const POOL_GRANULE: usize = 16;
pub(crate) const POOL_LIMIT: usize = 640;
const POOL_CLASSES: usize = POOL_LIMIT / POOL_GRANULE;
const POOL_CHUNK: usize = 64 * 1024;

impl Pools {
    fn new() -> Pools {
        Pools {
            free: [null_mut(); POOL_CLASSES + 1],
            bump: [null_mut(); POOL_CLASSES + 1],
            bump_end: [null_mut(); POOL_CLASSES + 1],
            chunks: Vec::new(),
        }
    }

    #[inline(always)]
    fn class(size: usize) -> usize {
        size.div_ceil(POOL_GRANULE).max(1)
    }

    #[inline(always)]
    unsafe fn alloc(&mut self, class: usize) -> *mut u8 {
        unsafe {
            let p = self.free[class];
            if !p.is_null() {
                self.free[class] = *(p as *mut *mut u8);
                return p;
            }
            let size = class * POOL_GRANULE;
            if self.bump[class].is_null()
                || (self.bump_end[class] as usize - self.bump[class] as usize) < size
            {
                let chunk = std::alloc::alloc(Layout::from_size_align_unchecked(POOL_CHUNK, 16));
                if chunk.is_null() {
                    return null_mut();
                }
                self.chunks.push(chunk);
                self.bump[class] = chunk;
                self.bump_end[class] = chunk.add(POOL_CHUNK);
            }
            let p = self.bump[class];
            self.bump[class] = p.add(size);
            p
        }
    }

    #[inline(always)]
    unsafe fn free(&mut self, class: usize, p: *mut u8) {
        unsafe {
            *(p as *mut *mut u8) = self.free[class];
            self.free[class] = p;
        }
    }
}

impl Drop for Pools {
    fn drop(&mut self) {
        for &chunk in &self.chunks {
            unsafe {
                std::alloc::dealloc(chunk, Layout::from_size_align_unchecked(POOL_CHUNK, 16))
            };
        }
    }
}

pub struct Collector {
    pub pools: Pools,
    pub allgc: *mut GcHeader,
    pub young: *mut GcHeader,
    pub young_strings: Vec<*mut LString>,
    pub remembered: Vec<*mut GcHeader>,
    minor: bool,
    nursery: usize,
    rescanned: usize,
    saw_young: bool,
    pub major_threshold: usize,
    pub major_collections: u64,
    pub verify: bool,
    pub stress: bool,
    pub currentwhite: u8,
    pub totalbytes: usize,
    pub threshold: usize,
    pub goal: i32,
    pub stepmul: i32,
    pub stepsize: i32,
    pub limit: usize,
    pub block_limit: usize,
    pub stopped: bool,
    pub running: bool,
    pub limit_reached: bool,
    gray: Vec<*mut GcHeader>,
    weak: Vec<(*mut Table, bool, bool)>,
    pub threads: Vec<*mut State>,
    pub collections: u64,
    pub last_live: usize,
    pub step_credit: usize,
    pub idle: bool,
    pub frame_mark: usize,
}

impl Collector {
    pub fn nursery(&self) -> usize {
        self.nursery
    }

    pub fn new() -> Collector {
        Collector {
            pools: Pools::new(),
            allgc: null_mut(),
            young: null_mut(),
            young_strings: Vec::new(),
            remembered: Vec::new(),
            minor: false,
            nursery: MIN_NURSERY,
            rescanned: 0,
            saw_young: false,
            major_threshold: MIN_MAJOR_GROWTH,
            major_collections: 0,
            verify: std::env::var_os("LUAU_GC_VERIFY").is_some(),
            stress: std::env::var_os("LUAU_GC_STRESS").is_some(),
            currentwhite: 0,
            totalbytes: 0,
            threshold: usize::MAX,
            goal: 200,
            stepmul: 200,
            stepsize: 1024,
            limit: usize::MAX,
            block_limit: usize::MAX,
            limit_reached: false,
            stopped: false,
            running: false,
            gray: Vec::new(),
            weak: Vec::new(),
            threads: Vec::new(),
            collections: 0,
            last_live: 0,
            step_credit: 0,
            idle: false,
            frame_mark: 0,
        }
    }
}

impl Default for Collector {
    fn default() -> Self {
        Collector::new()
    }
}

#[inline(always)]
unsafe fn col(l: *mut State) -> &'static mut Collector {
    unsafe { &mut (*(*l).global).gc }
}

#[inline(always)]
fn layout(size: usize) -> Layout {
    unsafe { Layout::from_size_align_unchecked(size.max(1), 16) }
}

#[inline]
unsafe fn advise_large_pages(p: *mut u8, size: usize) {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    unsafe {
        const HUGE_PAGE: usize = 2 * 1024 * 1024;
        if size >= 2 * HUGE_PAGE {
            let start = (p as usize + HUGE_PAGE - 1) & !(HUGE_PAGE - 1);
            let end = (p as usize + size) & !(HUGE_PAGE - 1);
            if end > start {
                libc::madvise(start as *mut libc::c_void, end - start, libc::MADV_HUGEPAGE);
            }
        }
    }
    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    let _ = (p, size);
}

#[inline(always)]
fn accounted(size: usize) -> usize {
    if size <= POOL_LIMIT {
        Pools::class(size) * POOL_GRANULE
    } else {
        size
    }
}

impl Collector {
    #[inline]
    fn note_large(&mut self, size: usize) {
        if size >= LARGE_BLOCK && self.limit == usize::MAX {
            self.threshold = self.threshold.saturating_add(size - size / 8);
        }
    }
}

#[inline(always)]
pub unsafe fn alloc_raw(l: *mut State, size: usize) -> VResult<*mut u8> {
    unsafe {
        let c = col(l);
        let charged = accounted(size);
        if c.totalbytes + charged > c.limit || size > c.block_limit {
            return Err(Status::Mem);
        }
        let p = if size <= POOL_LIMIT {
            c.pools.alloc(Pools::class(size))
        } else {
            c.note_large(size);
            std::alloc::alloc(layout(size))
        };
        if p.is_null() {
            return Err(Status::Mem);
        }
        advise_large_pages(p, size);
        c.totalbytes += charged;
        Ok(p)
    }
}

#[inline(always)]
pub unsafe fn free_raw(l: *mut State, p: *mut u8, size: usize) {
    unsafe {
        if p.is_null() {
            return;
        }
        let c = col(l);
        if size <= POOL_LIMIT {
            c.pools.free(Pools::class(size), p);
        } else {
            std::alloc::dealloc(p, layout(size));
        }
        c.totalbytes -= accounted(size);
    }
}

pub unsafe fn realloc_raw(
    l: *mut State,
    p: *mut u8,
    oldsize: usize,
    newsize: usize,
) -> VResult<*mut u8> {
    unsafe {
        if p.is_null() {
            return alloc_raw(l, newsize);
        }
        if oldsize > POOL_LIMIT && newsize > POOL_LIMIT {
            let c = col(l);
            if (newsize > oldsize && c.totalbytes + (newsize - oldsize) > c.limit)
                || newsize > c.block_limit
            {
                return Err(Status::Mem);
            }
            let np = std::alloc::realloc(p, layout(oldsize), newsize.max(1));
            if np.is_null() {
                return Err(Status::Mem);
            }
            if newsize > oldsize {
                advise_large_pages(np, newsize);
            }
            c.totalbytes = c.totalbytes - oldsize + newsize;
            return Ok(np);
        }
        if accounted(oldsize) == accounted(newsize)
            && oldsize <= POOL_LIMIT
            && newsize <= POOL_LIMIT
        {
            return Ok(p);
        }
        let np = alloc_raw(l, newsize)?;
        std::ptr::copy_nonoverlapping(p, np, oldsize.min(newsize));
        free_raw(l, p, oldsize);
        Ok(np)
    }
}

pub unsafe fn alloc_values(l: *mut State, n: usize) -> VResult<*mut Value> {
    unsafe {
        let size = n * size_of::<Value>();
        if size < 128 * 1024 {
            let p = alloc_raw(l, size)?;
            std::ptr::write_bytes(p, 0, size);
            return Ok(p as *mut Value);
        }
        let c = col(l);
        if c.totalbytes + size > c.limit || size > c.block_limit {
            return Err(Status::Mem);
        }
        c.note_large(size);
        let p = std::alloc::alloc_zeroed(layout(size));
        if p.is_null() {
            return Err(Status::Mem);
        }
        advise_large_pages(p, size);
        c.totalbytes += size;
        Ok(p as *mut Value)
    }
}

pub unsafe fn alloc_array<T>(l: *mut State, n: usize) -> VResult<*mut T> {
    unsafe { Ok(alloc_raw(l, n * size_of::<T>())? as *mut T) }
}

pub unsafe fn free_array<T>(l: *mut State, p: *mut T, n: usize) {
    unsafe { free_raw(l, p as *mut u8, n * size_of::<T>()) }
}

pub unsafe fn realloc_array<T>(
    l: *mut State,
    p: *mut T,
    oldn: usize,
    newn: usize,
) -> VResult<*mut T> {
    unsafe {
        Ok(realloc_raw(
            l,
            p as *mut u8,
            oldn * size_of::<T>(),
            newn * size_of::<T>(),
        )? as *mut T)
    }
}

#[inline]
pub unsafe fn new_object<T>(l: *mut State, size: usize, tt: u8) -> VResult<*mut T> {
    unsafe {
        let p = alloc_raw(l, size)? as *mut GcHeader;
        let c = col(l);
        (*p).tt = tt;
        (*p).marked = c.currentwhite;
        (*p).memcat = 0;
        (*p).next = c.young;
        c.young = p;
        Ok(p as *mut T)
    }
}

pub unsafe fn new_object_zeroed<T>(
    l: *mut State,
    header: usize,
    size: usize,
    tt: u8,
) -> VResult<*mut T> {
    unsafe {
        if size < 128 * 1024 {
            let p: *mut T = new_object(l, size, tt)?;
            std::ptr::write_bytes((p as *mut u8).add(header), 0, size - header);
            return Ok(p);
        }
        let c = col(l);
        if c.totalbytes + size > c.limit || size > c.block_limit {
            return Err(Status::Mem);
        }
        c.note_large(size);
        let p = std::alloc::alloc_zeroed(layout(size)) as *mut GcHeader;
        if p.is_null() {
            return Err(Status::Mem);
        }
        c.totalbytes += size;
        (*p).tt = tt;
        (*p).marked = c.currentwhite;
        (*p).memcat = 0;
        (*p).next = c.young;
        c.young = p;
        Ok(p as *mut T)
    }
}

pub unsafe fn free_object(l: *mut State, o: *mut GcHeader, size: usize) {
    unsafe { free_raw(l, o as *mut u8, size) }
}

pub unsafe fn fix(o: *mut GcHeader) {
    unsafe { (*o).marked |= FIXED_BIT }
}

#[inline(never)]
unsafe fn remember(l: *mut State, o: *mut GcHeader) {
    unsafe {
        (*o).marked |= TOUCHED_BIT;
        col(l).remembered.push(o);
    }
}

#[inline(always)]
unsafe fn barrier_object(l: *mut State, o: *mut GcHeader, v: *const Value) {
    unsafe {
        if (*o).marked & (OLD_BIT | TOUCHED_BIT) == OLD_BIT
            && (*v).tt >= T_STRING
            && (*(*v).gco()).marked & (OLD_BIT | FIXED_BIT) == 0
        {
            remember(l, o);
        }
    }
}

#[inline(always)]
pub unsafe fn barrier_t(l: *mut State, t: *mut Table, v: *const Value) {
    unsafe { barrier_object(l, t as *mut GcHeader, v) }
}
#[inline(always)]
pub unsafe fn barrier_fast(l: *mut State, t: *mut Table) {
    unsafe {
        let o = t as *mut GcHeader;
        if (*o).marked & (OLD_BIT | TOUCHED_BIT) == OLD_BIT {
            remember(l, o);
        }
    }
}
#[inline(always)]
pub unsafe fn barrier<T>(l: *mut State, o: *mut T, v: *const Value) {
    unsafe { barrier_object(l, o as *mut GcHeader, v) }
}
#[inline(always)]
pub unsafe fn barrier_ref<T, U>(l: *mut State, o: *mut T, v: *mut U) {
    unsafe {
        let o = o as *mut GcHeader;
        let v = v as *mut GcHeader;
        if !v.is_null()
            && (*o).marked & (OLD_BIT | TOUCHED_BIT) == OLD_BIT
            && (*v).marked & (OLD_BIT | FIXED_BIT) == 0
        {
            remember(l, o);
        }
    }
}
#[inline(always)]
pub unsafe fn thread_barrier(_l: *mut State) {}

#[inline(always)]
pub unsafe fn needs_gc(l: *mut State) -> bool {
    unsafe {
        let c = col(l);
        c.totalbytes >= c.threshold
    }
}

#[inline(always)]
pub unsafe fn check_gc(l: *mut State) {
    unsafe {
        if needs_gc(l) {
            step(l, true);
        }
    }
}

pub unsafe fn step(l: *mut State, _assist: bool) -> bool {
    unsafe {
        let c = col(l);
        if c.stopped || c.running {
            c.threshold = c.totalbytes.saturating_mul(2).max(c.threshold);
            return false;
        }
        let near_limit = c.limit != usize::MAX && c.totalbytes >= c.limit / 4 * 3;
        if c.totalbytes >= c.major_threshold || near_limit {
            full_gc(l);
        } else {
            minor_gc(l);
        }
        true
    }
}

pub unsafe fn frame_boundary(l: *mut State) -> bool {
    unsafe {
        let c = col(l);
        if c.stopped || c.running {
            return false;
        }
        let (major_at, young_at) = if c.idle {
            (
                c.last_live + c.major_threshold.saturating_sub(c.last_live) / 2,
                c.nursery / 4,
            )
        } else {
            (c.major_threshold / 10 * 9, c.nursery / 2)
        };
        let heavy = !c.idle && c.totalbytes.saturating_sub(c.frame_mark) >= c.nursery / 4;
        let (major_at, young_at) = if heavy {
            (c.major_threshold / 50 * 49, c.nursery / 10 * 9)
        } else {
            (major_at, young_at)
        };
        let major_soon = c.totalbytes >= major_at;
        let young = c.totalbytes.saturating_sub(c.last_live);
        let collected = if major_soon {
            full_gc(l);
            true
        } else if young >= young_at {
            minor_gc(l);
            true
        } else {
            false
        };
        let c = col(l);
        c.frame_mark = c.totalbytes;
        collected
    }
}

fn tune_nursery(c: &mut Collector, survived: usize) {
    let cost = survived + c.rescanned;
    let most = (c.totalbytes / 2).clamp(MIN_NURSERY, MAX_NURSERY);
    if cost * 2 > c.nursery {
        c.nursery *= 2;
    } else if cost * 8 < c.nursery {
        c.nursery /= 2;
    }
    c.nursery = c.nursery.clamp(MIN_NURSERY, most);
    c.rescanned = 0;
}

unsafe fn set_threshold(l: *mut State) {
    unsafe {
        let c = col(l);
        let mut threshold = c.totalbytes + c.nursery;
        if c.limit != usize::MAX {
            threshold = threshold.min(c.totalbytes + c.limit.saturating_sub(c.totalbytes) / 2);
        }
        if c.stress {
            threshold = 0;
        }
        c.threshold = threshold;
    }
}

pub unsafe fn minor_gc(l: *mut State) {
    unsafe {
        let c = col(l);
        if c.running {
            return;
        }
        c.running = true;
        c.minor = true;
        mark_roots(l);
        traverse_thread(l, (*(*l).global).mainthread);
        for i in 0..col(l).threads.len() {
            let th = col(l).threads[i];
            if (*th).gch.marked & OLD_BIT != 0 {
                traverse_thread(l, th);
            }
        }
        visit_remembered(l);
        propagate_all(l);
        clear_weak(l);
        close_dead_threads(l);
        sweep_young(l);
        crate::string::sweep_young(l);
        let c = col(l);
        c.minor = false;
        c.collections += 1;
        let survived = c.totalbytes.saturating_sub(c.last_live);
        tune_nursery(c, survived);
        c.last_live = c.totalbytes;
        c.running = false;
        set_threshold(l);
        if col(l).verify {
            verify_heap(l);
        }
    }
}

pub unsafe fn full_gc(l: *mut State) {
    unsafe {
        let c = col(l);
        if c.running {
            return;
        }
        c.running = true;
        c.minor = false;
        mark_roots(l);
        propagate_all(l);
        clear_weak(l);
        close_dead_threads(l);
        sweep_all(l);
        crate::string::sweep(l);
        let c = col(l);
        c.remembered.clear();
        c.collections += 1;
        c.major_collections += 1;
        c.last_live = c.totalbytes;
        let goal = (c.totalbytes / 100).saturating_mul(c.goal.max(100) as usize);
        c.major_threshold = goal.max(c.totalbytes + MIN_MAJOR_GROWTH);
        c.running = false;
        set_threshold(l);
        if col(l).verify {
            verify_heap(l);
        }
    }
}

unsafe fn visit_remembered(l: *mut State) {
    unsafe {
        let remembered = std::mem::take(&mut col(l).remembered);
        for &o in &remembered {
            let c = col(l);
            c.saw_young = false;
            let weak_before = c.weak.len();
            traverse(l, o);
            let c = col(l);
            if c.weak.len() != weak_before {
                (*o).marked &= !TOUCHED_BIT;
            } else if c.saw_young {
                c.remembered.push(o);
            } else {
                (*o).marked &= !TOUCHED_BIT;
            }
        }
    }
}

#[inline(always)]
unsafe fn is_old(o: *mut GcHeader) -> bool {
    unsafe { (*o).marked & (OLD_BIT | FIXED_BIT) != 0 }
}

#[inline(always)]
unsafe fn is_alive(l: *mut State, o: *mut GcHeader) -> bool {
    unsafe {
        let m = (*o).marked;
        m & (BLACK_BIT | FIXED_BIT) != 0 || (col(l).minor && m & OLD_BIT != 0)
    }
}

#[inline(always)]
unsafe fn is_black(o: *mut GcHeader) -> bool {
    unsafe { (*o).marked & BLACK_BIT != 0 }
}

#[inline(always)]
pub unsafe fn mark_value(l: *mut State, v: *const Value) {
    unsafe {
        if (*v).tt >= T_STRING && (*v).tt <= T_UPVAL {
            mark_object(l, (*v).gco());
        }
    }
}

#[inline]
pub unsafe fn mark_object(l: *mut State, o: *mut GcHeader) {
    unsafe {
        if o.is_null() {
            return;
        }
        let c = col(l);
        if c.minor {
            if is_old(o) {
                return;
            }
            c.saw_young = true;
        }
        if is_black(o) {
            return;
        }
        (*o).marked |= BLACK_BIT;
        if (*o).tt as Tag != T_STRING && (*o).tt as Tag != T_BUFFER {
            c.gray.push(o);
        }
    }
}

unsafe fn mark_roots(l: *mut State) {
    unsafe {
        let g = (*l).global;
        mark_object(l, (*g).mainthread as *mut GcHeader);
        mark_value(l, &(*g).registry);
        for class in (*g).host_classes.iter() {
            mark_object(l, class.getters as *mut GcHeader);
            mark_object(l, class.setters as *mut GcHeader);
            mark_object(l, class.methods as *mut GcHeader);
        }
        for &mt in &(*g).mt {
            mark_object(l, mt as *mut GcHeader);
        }
        for &mt in &(*g).udatamt {
            mark_object(l, mt as *mut GcHeader);
        }
        for &s in &(*g).lightuserdataname {
            mark_object(l, s as *mut GcHeader);
        }
    }
}

unsafe fn propagate_all(l: *mut State) {
    unsafe {
        while let Some(o) = col(l).gray.pop() {
            traverse(l, o);
        }
    }
}

unsafe fn traverse(l: *mut State, o: *mut GcHeader) {
    unsafe {
        match (*o).tt as Tag {
            T_TABLE => traverse_table(l, o as *mut Table),
            T_FUNCTION => {
                let cl = o as *mut Closure;
                mark_object(l, (*cl).env as *mut GcHeader);
                if (*cl).is_c == 0 {
                    mark_object(l, (*cl).p as *mut GcHeader);
                }
                for i in 0..(*cl).nupvalues as usize {
                    mark_value(l, (*cl).upval(i));
                }
            }
            T_THREAD => traverse_thread(l, o as *mut State),
            T_PROTO => {
                let p = o as *mut Proto;
                mark_object(l, (*p).source as *mut GcHeader);
                mark_object(l, (*p).debugname as *mut GcHeader);
                for k in &(*p).k {
                    mark_value(l, k);
                }
                for &child in &(*p).p {
                    mark_object(l, child as *mut GcHeader);
                }
                for lv in &(*p).locvars {
                    mark_object(l, lv.varname as *mut GcHeader);
                }
                for &u in &(*p).upvalues {
                    mark_object(l, u as *mut GcHeader);
                }
            }
            T_UPVAL => {
                let uv = o as *mut UpVal;
                mark_value(l, (*uv).v);
            }
            T_USERDATA => {
                mark_object(l, (*(o as *mut Udata)).metatable as *mut GcHeader);
            }
            _ => {}
        }
    }
}

unsafe fn traverse_table(l: *mut State, h: *mut Table) {
    unsafe {
        if col(l).minor && (*h).gch.marked & OLD_BIT != 0 {
            col(l).rescanned +=
                ((*h).sizearray as usize + (*h).sizenode() as usize * 2) * size_of::<Value>();
        }
        mark_object(l, (*h).metatable as *mut GcHeader);
        let (mut weakkey, mut weakvalue) = (false, false);
        let g = (*l).global;
        if !(*h).metatable.is_null() {
            let mode = fasttm_g(g, (*h).metatable, TM_MODE);
            if !mode.is_null() && (*mode).tt == T_STRING {
                let s = (*(*mode).ts()).as_bytes();
                weakkey = s.contains(&b'k');
                weakvalue = s.contains(&b'v');
            }
        }
        if weakkey || weakvalue {
            col(l).weak.push((h, weakkey, weakvalue));
        }
        if !weakvalue {
            for i in 0..(*h).sizearray as usize {
                mark_value(l, (*h).array.add(i));
            }
        } else {
            for i in 0..(*h).sizearray as usize {
                let v = (*h).array.add(i);
                if (*v).tt == T_STRING {
                    mark_value(l, v);
                }
            }
        }
        if (*h).node != dummynode() {
            for i in 0..(*h).sizenode() {
                let n = (*h).gnode(i);
                if (*n).val.tt == T_NIL {
                    if (*n).key.tt() >= T_STRING && (*n).key.tt() != T_DEADKEY {
                        (*n).key.set_tt(T_DEADKEY);
                    }
                    continue;
                }
                let key = (*n).key.value();
                if !weakkey || key.tt == T_STRING {
                    mark_value(l, &key);
                }
                if !weakvalue || (*n).val.tt == T_STRING {
                    mark_value(l, &(*n).val);
                }
            }
        }
    }
}

unsafe fn traverse_thread(l: *mut State, th: *mut State) {
    unsafe {
        mark_object(l, (*th).gt as *mut GcHeader);
        mark_object(l, (*th).finalizers as *mut GcHeader);
        mark_object(l, (*th).namecall as *mut GcHeader);
        if (*th).stack.is_null() {
            return;
        }
        if col(l).minor {
            col(l).rescanned += (*th).stacksize as usize * size_of::<Value>();
        }
        let mut o = (*th).stack;
        while o < (*th).top {
            mark_value(l, o);
            o = o.add(1);
        }
        let end = (*th).stack.add((*th).stacksize as usize);
        if o < end {
            std::ptr::write_bytes(o, 0, end.offset_from(o) as usize);
        }
        let mut uv = (*th).openupval;
        while !uv.is_null() {
            mark_object(l, uv as *mut GcHeader);
            uv = (*uv).threadnext;
        }
    }
}

#[inline]
unsafe fn is_cleared(l: *mut State, v: &Value) -> bool {
    unsafe {
        if v.tt <= T_STRING {
            return false;
        }
        !is_alive(l, v.gco())
    }
}

unsafe fn clear_weak(l: *mut State) {
    unsafe {
        let minor = col(l).minor;
        let weak = std::mem::take(&mut col(l).weak);
        let is_young = |v: &Value| v.tt >= T_STRING && v.tt != T_DEADKEY && !is_old(v.gco());
        for &(h, weakkey, weakvalue) in &weak {
            let track_young = minor
                && (*(h as *mut GcHeader)).marked & OLD_BIT != 0
                && (*(h as *mut GcHeader)).marked & TOUCHED_BIT == 0;
            let mut has_young = false;
            if weakvalue {
                for i in 0..(*h).sizearray as usize {
                    let v = (*h).array.add(i);
                    if is_cleared(l, &*v) {
                        *v = Value::NIL;
                    } else if track_young && !has_young && is_young(&*v) {
                        has_young = true;
                    }
                }
            } else if track_young {
                for i in 0..(*h).sizearray as usize {
                    if is_young(&*(*h).array.add(i)) {
                        has_young = true;
                        break;
                    }
                }
            }
            if (*h).node != dummynode() {
                for i in 0..(*h).sizenode() {
                    let n = (*h).gnode(i);
                    if (*n).val.tt == T_NIL {
                        continue;
                    }
                    let key = (*n).key.value();
                    if (weakkey && is_cleared(l, &key)) || (weakvalue && is_cleared(l, &(*n).val)) {
                        (*n).val = Value::NIL;
                        if key.tt >= T_STRING {
                            (*n).key.set_tt(T_DEADKEY);
                        }
                    } else if track_young && !has_young && (is_young(&(*n).val) || is_young(&key)) {
                        has_young = true;
                    }
                }
            }
            if has_young {
                remember(l, h as *mut GcHeader);
            }
        }
        for &(h, _, _) in &weak {
            if (*h).readonly & 2 != 0 {
                crate::table::rebuild_metacache(l, h);
            }
        }
        col(l).weak = weak;
        col(l).weak.clear();
    }
}

unsafe fn close_dead_threads(l: *mut State) {
    unsafe {
        let minor = col(l).minor;
        let mut pending = Vec::new();
        let threads = &mut col(l).threads;
        for &th in threads.iter() {
            if !is_alive(l, th as *mut GcHeader) {
                let mut uv = (*th).openupval;
                while !uv.is_null() {
                    let next = (*uv).threadnext;
                    (*uv).value = *(*uv).v;
                    (*uv).v = &mut (*uv).value;
                    (*uv).open = false;
                    (*uv).threadnext = null_mut();
                    if (*uv).gch.marked & (OLD_BIT | TOUCHED_BIT) == OLD_BIT {
                        pending.push(uv as *mut GcHeader);
                    }
                    uv = next;
                }
                (*th).openupval = null_mut();
            }
        }
        threads.retain(|&th| {
            let m = (*th).gch.marked;
            m & (BLACK_BIT | FIXED_BIT) != 0 || (minor && m & OLD_BIT != 0)
        });
        for o in pending {
            remember(l, o);
        }
    }
}

unsafe fn sweep_young(l: *mut State) {
    unsafe {
        const TBL_CLASS: usize = size_of::<Table>().div_ceil(POOL_GRANULE);
        const UV_CLASS: usize = size_of::<UpVal>().div_ceil(POOL_GRANULE);
        let c = col(l);
        let mut freed_bytes = 0usize;
        let mut p: *mut *mut GcHeader = &mut c.young;
        while !(*p).is_null() {
            let o = *p;
            prefetch((*o).next);
            let m = (*o).marked;
            if m & (BLACK_BIT | FIXED_BIT) == 0 {
                *p = (*o).next;
                match (*o).tt as Tag {
                    T_TABLE => {
                        let h = o as *mut Table;
                        let ic = (*h).inline_class;
                        if ic != 0 && ic < Table::INLINE_EXTERNAL_BIT {
                            let class = ic as usize;
                            c.pools.free(class, o as *mut u8);
                            freed_bytes += class * POOL_GRANULE;
                        } else if ic == 0
                            && (*h).node == dummynode()
                            && (*h).array.is_null()
                            && (*h).readonly & 2 == 0
                        {
                            c.pools.free(TBL_CLASS, o as *mut u8);
                            freed_bytes += TBL_CLASS * POOL_GRANULE;
                        } else {
                            c.totalbytes -= freed_bytes;
                            freed_bytes = 0;
                            crate::table::free(l, h);
                        }
                    }
                    T_FUNCTION => {
                        let cl = o as *mut Closure;
                        let size = Closure::size((*cl).nupvalues as usize, (*cl).is_c != 0);
                        if size <= POOL_LIMIT {
                            let class = Pools::class(size);
                            c.pools.free(class, o as *mut u8);
                            freed_bytes += class * POOL_GRANULE;
                        } else {
                            c.totalbytes -= freed_bytes;
                            freed_bytes = 0;
                            free_object(l, o, size);
                        }
                    }
                    T_UPVAL => {
                        c.pools.free(UV_CLASS, o as *mut u8);
                        freed_bytes += UV_CLASS * POOL_GRANULE;
                    }
                    _ => {
                        c.totalbytes -= freed_bytes;
                        freed_bytes = 0;
                        free_gco(l, o);
                    }
                }
            } else if m & (SURVIVOR_BIT | FIXED_BIT) != 0 {
                *p = (*o).next;
                (*o).next = c.allgc;
                c.allgc = o;
                (*o).marked = (m & !(BLACK_BIT | SURVIVOR_BIT)) | OLD_BIT | TOUCHED_BIT;
                c.remembered.push(o);
            } else {
                (*o).marked = (m & !BLACK_BIT) | SURVIVOR_BIT;
                p = &mut (*o).next;
            }
        }
        c.totalbytes -= freed_bytes;
        let main = (*(*l).global).mainthread;
        (*main).gch.marked &= !BLACK_BIT;
    }
}

#[inline(always)]
fn prefetch(o: *mut GcHeader) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: a prefetch is a hint; it never faults, whatever the address.
    unsafe {
        std::arch::x86_64::_mm_prefetch(o as *const i8, std::arch::x86_64::_MM_HINT_T0);
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = o;
}

unsafe fn sweep_all(l: *mut State) {
    unsafe {
        let mut p: *mut *mut GcHeader = &mut col(l).allgc;
        while !(*p).is_null() {
            let o = *p;
            if (*o).marked & (BLACK_BIT | FIXED_BIT) != 0 {
                (*o).marked = ((*o).marked & !(BLACK_BIT | TOUCHED_BIT | SURVIVOR_BIT)) | OLD_BIT;
                p = &mut (*o).next;
            } else {
                *p = (*o).next;
                free_gco(l, o);
            }
        }
        let mut o = std::mem::replace(&mut col(l).young, null_mut());
        while !o.is_null() {
            let next = (*o).next;
            if (*o).marked & (BLACK_BIT | FIXED_BIT) != 0 {
                (*o).marked = ((*o).marked & !(BLACK_BIT | TOUCHED_BIT | SURVIVOR_BIT)) | OLD_BIT;
                let c = col(l);
                (*o).next = c.allgc;
                c.allgc = o;
            } else {
                free_gco(l, o);
            }
            o = next;
        }
        let main = (*(*l).global).mainthread;
        (*main).gch.marked &= !BLACK_BIT;
    }
}

/// Test mode: every old object outside the remembered set must reference only old objects.
unsafe fn verify_heap(l: *mut State) {
    unsafe fn check(owner: *mut GcHeader, v: &Value) {
        unsafe {
            if v.tt >= T_STRING && v.tt <= T_UPVAL && v.tt != T_DEADKEY {
                check_object(owner, v.gco());
            }
        }
    }
    unsafe fn check_object(owner: *mut GcHeader, o: *mut GcHeader) {
        unsafe {
            if !o.is_null() && !is_old(o) {
                panic!(
                    "gc: old object of type {} references a young object of type {} and isn't remembered",
                    (*owner).tt,
                    (*o).tt
                );
            }
        }
    }
    unsafe {
        let mut o = col(l).allgc;
        while !o.is_null() {
            if (*o).marked & TOUCHED_BIT == 0 {
                match (*o).tt as Tag {
                    T_TABLE => {
                        let h = o as *mut Table;
                        check_object(o, (*h).metatable as *mut GcHeader);
                        for i in 0..(*h).sizearray as usize {
                            check(o, &*(*h).array.add(i));
                        }
                        if (*h).node != dummynode() {
                            for i in 0..(*h).sizenode() {
                                let n = (*h).gnode(i);
                                if (*n).val.tt != T_NIL {
                                    check(o, &(*n).key.value());
                                    check(o, &(*n).val);
                                }
                            }
                        }
                    }
                    T_FUNCTION => {
                        let cl = o as *mut Closure;
                        check_object(o, (*cl).env as *mut GcHeader);
                        for i in 0..(*cl).nupvalues as usize {
                            check(o, &*(*cl).upval(i));
                        }
                    }
                    T_UPVAL => {
                        let uv = o as *mut UpVal;
                        if !(*uv).open {
                            check(o, &*(*uv).v);
                        }
                    }
                    T_USERDATA => check_object(o, (*(o as *mut Udata)).metatable as *mut GcHeader),
                    _ => {}
                }
            }
            o = (*o).next;
        }
    }
}

pub unsafe fn free_gco(l: *mut State, o: *mut GcHeader) {
    unsafe {
        match (*o).tt as Tag {
            T_TABLE => crate::table::free(l, o as *mut Table),
            T_FUNCTION => {
                let cl = o as *mut Closure;
                free_object(
                    l,
                    o,
                    Closure::size((*cl).nupvalues as usize, (*cl).is_c != 0),
                );
            }
            T_PROTO => {
                let p = o as *mut Proto;
                (*(*l).global).live_protos.remove(&(*p).uid);
                crate::native::free(p, (*l).global);
                std::ptr::drop_in_place(p);
                free_object(l, o, size_of::<Proto>());
            }
            T_UPVAL => free_object(l, o, size_of::<UpVal>()),
            T_USERDATA => {
                let u = o as *mut Udata;
                if let Some(dtor) = (*u).dtor {
                    dtor(l, (*u).data() as *mut _);
                } else if let Some(Some(dtor)) = (*(*l).global).udatagc.get((*u).tag as usize) {
                    dtor(l, (*u).data() as *mut _);
                }
                free_object(l, o, size_of::<Udata>() + (*u).len as usize);
            }
            T_BUFFER => {
                let b = o as *mut Buffer;
                free_object(l, o, size_of::<Buffer>() + (*b).len as usize);
            }
            T_THREAD => freethread(l, o as *mut State),
            T_STRING => crate::string::free_string(l, o as *mut LString),
            _ => {}
        }
    }
}

pub unsafe fn free_all(l: *mut State) {
    unsafe {
        let threads = std::mem::take(&mut col(l).threads);
        for &th in &threads {
            crate::func::close_upvals(th, (*th).stack);
        }
        for mut o in [
            std::mem::replace(&mut col(l).young, null_mut()),
            std::mem::replace(&mut col(l).allgc, null_mut()),
        ] {
            while !o.is_null() {
                let next = (*o).next;
                if (*o).tt as Tag == T_THREAD {
                    let th = o as *mut State;
                    (*th).openupval = null_mut();
                }
                free_gco(l, o);
                o = next;
            }
        }
    }
}

pub unsafe fn register_thread(l: *mut State, th: *mut State) {
    unsafe { col(l).threads.push(th) }
}

pub unsafe fn unregister_thread(l: *mut State, th: *mut State) {
    unsafe {
        let threads = &mut col(l).threads;
        if let Some(i) = threads.iter().position(|&t| t == th) {
            threads.swap_remove(i);
        }
    }
}

pub fn _unused(_: Status) {}
