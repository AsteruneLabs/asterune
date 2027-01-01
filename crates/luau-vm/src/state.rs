use std::ffi::c_void;
use std::ptr::null_mut;

use crate::gc;
use crate::object::*;
use crate::string::StringTable;
use crate::tm::{TM_N, TMS};
use crate::value::*;
use crate::{Status, VResult};

pub const LUA_MINSTACK: i32 = 20;
pub const BASIC_STACK_SIZE: i32 = 2 * LUA_MINSTACK;
pub const BASIC_CI_SIZE: i32 = 8;
pub const EXTRA_STACK: i32 = 5;
pub const LUAI_MAXCSTACK: i32 = 8000;
pub const LUAI_MAXCALLS: i32 = 20000;
pub const LUAI_MAXCCALLS: u16 = 200;
pub const MAX_STACK_SIZE: i32 = (1024 / 16) * 1024 * 1024;
pub const LUA_IDSIZE: usize = 256;
pub const LUA_MULTRET: i32 = -1;

pub const LUA_OK: u8 = 0;
pub const LUA_YIELD: u8 = 1;
pub const LUA_ERRRUN: u8 = 2;
pub const LUA_ERRSYNTAX: u8 = 3;
pub const LUA_ERRMEM: u8 = 4;
pub const LUA_ERRERR: u8 = 5;
pub const LUA_BREAK: u8 = 6;
pub const SCHEDULED_REENTRY: u8 = 7;

pub const LUA_MEMERRMSG: &str = "not enough memory";
pub const LUA_ERRERRMSG: &str = "error in error handling";

pub struct Callbacks {
    pub userdata: *mut c_void,
    /// Runs at safepoints (calls, returns, loop back edges). It raises errors
    /// with `ldo::throw`, or yields with `ldo::yield_`.
    pub interrupt: Option<unsafe extern "C-unwind" fn(l: *mut State, gc: i32)>,
    pub userthread: Option<unsafe extern "C-unwind" fn(parent: *mut State, l: *mut State)>,
    pub useratom: Option<unsafe fn(l: *mut State, s: &[u8]) -> i16>,
    pub debugbreak: Option<crate::debug::DebugHook>,
    pub debugstep: Option<crate::debug::DebugHook>,
    pub debuginterrupt: Option<crate::debug::DebugHook>,
    pub debugprotectederror: Option<unsafe extern "C-unwind" fn(l: *mut State)>,
}

impl Default for Callbacks {
    fn default() -> Self {
        Callbacks {
            userdata: null_mut(),
            interrupt: None,
            userthread: None,
            useratom: None,
            debugbreak: None,
            debugstep: None,
            debuginterrupt: None,
            debugprotectederror: None,
        }
    }
}

pub struct Global {
    pub strt: StringTable,
    pub gc: gc::Collector,
    pub mainthread: *mut State,
    pub registry: Value,
    pub registryfree: i32,
    pub mt: [*mut Table; T_COUNT],
    pub ttname: [*mut LString; T_COUNT],
    pub tmname: [*mut LString; TM_N],
    pub memerrmsg: *mut LString,
    pub errerrmsg: *mut LString,
    pub cb: Callbacks,
    pub interrupt_countdown: i32,
    pub interrupt_stride: i32,
    pub numbuf: Vec<u8>,
    pub formatbuf: Vec<u8>,
    pub native: Option<Box<crate::native::Compiler>>,
    pub udatagc: [Option<UdataDtor>; UTAG_LIMIT],
    pub udatamt: [*mut Table; UTAG_LIMIT],
    pub lightuserdataname: [*mut LString; LUTAG_LIMIT],
    pub rngstate: u64,
    pub ptrenckey: [u64; 4],
    pub host: *mut c_void,
    pub print: Option<Box<dyn Fn(&[u8])>>,
    pub pseudotemp: Value,
    pub host_classes: Vec<Box<HostClass>>,
    pub str_true: *mut LString,
    pub str_false: *mut LString,
    pub small_ints: [*mut LString; 256],
    pub live_protos: std::collections::HashMap<u64, *mut Proto>,
}

#[repr(C)]
pub struct State {
    pub gch: GcHeader,
    pub status: u8,
    pub isactive: bool,
    pub singlestep: bool,
    pub top: *mut Value,
    pub base: *mut Value,
    pub global: *mut Global,
    pub ci: *mut CallInfo,
    pub stack_last: *mut Value,
    pub stack: *mut Value,
    pub end_ci: *mut CallInfo,
    pub base_ci: *mut CallInfo,
    pub stacksize: i32,
    pub size_ci: i32,
    pub n_ccalls: u16,
    pub base_ccalls: u16,
    pub cachedslot: i32,
    pub native_ci_limit: *mut CallInfo,
    pub native_nest: isize,
    pub gt: *mut Table,
    pub finalizers: *mut Table,
    pub openupval: *mut UpVal,
    pub namecall: *mut LString,
    pub userdata: *mut c_void,
}

#[inline(always)]
pub unsafe fn savestack(l: *mut State, p: *mut Value) -> isize {
    unsafe { (p as isize) - ((*l).stack as isize) }
}
#[inline(always)]
pub unsafe fn restorestack(l: *mut State, n: isize) -> *mut Value {
    unsafe { ((*l).stack as isize + n) as *mut Value }
}
#[inline(always)]
pub unsafe fn saveci(l: *mut State, ci: *mut CallInfo) -> isize {
    unsafe { (ci as isize) - ((*l).base_ci as isize) }
}
#[inline(always)]
pub unsafe fn restoreci(l: *mut State, n: isize) -> *mut CallInfo {
    unsafe { ((*l).base_ci as isize + n) as *mut CallInfo }
}

#[inline(always)]
pub unsafe fn curr_func(l: *mut State) -> *mut Closure {
    unsafe { (*(*(*l).ci).func).cl() }
}

#[inline(always)]
pub unsafe fn is_lua(ci: *const CallInfo) -> bool {
    unsafe { (*(*ci).func).tt == T_FUNCTION && (*(*(*ci).func).cl()).is_c == 0 }
}

pub unsafe fn stack_init(l1: *mut State, l: *mut State) -> VResult<()> {
    unsafe {
        let ci = gc::alloc_array::<CallInfo>(l, BASIC_CI_SIZE as usize)?;
        (*l1).base_ci = ci;
        for i in 0..BASIC_CI_SIZE as usize {
            *ci.add(i) = CallInfo::EMPTY;
        }
        (*l1).ci = ci;
        (*l1).size_ci = BASIC_CI_SIZE;
        (*l1).end_ci = ci.add(BASIC_CI_SIZE as usize - 1);

        let stack = gc::alloc_array::<Value>(l, (BASIC_STACK_SIZE + EXTRA_STACK) as usize)?;
        (*l1).stack = stack;
        (*l1).stacksize = BASIC_STACK_SIZE + EXTRA_STACK;
        for i in 0..(*l1).stacksize as usize {
            *stack.add(i) = Value::NIL;
        }
        (*l1).top = stack;
        (*l1).stack_last = stack.add((BASIC_STACK_SIZE) as usize);
        (*ci).func = (*l1).top;
        *(*l1).top = Value::NIL;
        (*l1).top = (*l1).top.add(1);
        (*ci).base = (*l1).top;
        (*l1).base = (*ci).base;
        (*ci).top = (*l1).top.add(LUA_MINSTACK as usize);
        Ok(())
    }
}

pub unsafe fn stack_free(l: *mut State, l1: *mut State) {
    unsafe {
        gc::free_array(l, (*l1).base_ci, (*l1).size_ci as usize);
        gc::free_array(l, (*l1).stack, (*l1).stacksize as usize);
    }
}

unsafe fn correctstack(l: *mut State, oldstack: *mut Value) {
    unsafe {
        let newstack = (*l).stack;
        let fix = |p: *mut Value| -> *mut Value { newstack.offset(p.offset_from(oldstack)) };
        (*l).top = fix((*l).top);
        let mut up = (*l).openupval;
        while !up.is_null() {
            (*up).v = fix((*up).v);
            up = (*up).threadnext;
        }
        let mut ci = (*l).base_ci;
        while ci <= (*l).ci {
            (*ci).top = fix((*ci).top);
            (*ci).base = fix((*ci).base);
            (*ci).func = fix((*ci).func);
            ci = ci.add(1);
        }
        (*l).base = fix((*l).base);
    }
}

pub unsafe fn reallocstack(l: *mut State, newsize: i32, fornewci: bool) -> VResult<()> {
    unsafe {
        if newsize > MAX_STACK_SIZE {
            if fornewci {
                let cip = (*l).ci.sub(1);
                (*l).ci = cip;
                (*l).base = (*cip).base;
                (*l).top = (*cip).top;
            }
            return Err(Status::Mem);
        }
        let oldstack = (*l).stack;
        let realsize = newsize + EXTRA_STACK;
        let newstack = gc::realloc_array(l, oldstack, (*l).stacksize as usize, realsize as usize)?;
        for i in (*l).stacksize..realsize {
            *newstack.add(i as usize) = Value::NIL;
        }
        (*l).stack = newstack;
        (*l).stacksize = realsize;
        (*l).stack_last = newstack.add(newsize as usize);
        correctstack(l, oldstack);
        Ok(())
    }
}

pub unsafe fn realloc_ci(l: *mut State, newsize: i32) -> VResult<()> {
    unsafe {
        let oldci = (*l).base_ci;
        let newci = gc::realloc_array(l, oldci, (*l).size_ci as usize, newsize as usize)?;
        for i in (*l).size_ci..newsize {
            *newci.add(i as usize) = CallInfo::EMPTY;
        }
        (*l).ci = newci.offset((*l).ci.offset_from(oldci));
        (*l).base_ci = newci;
        (*l).size_ci = newsize;
        (*l).end_ci = newci.add(newsize as usize - 1);
        if !(*l).native_ci_limit.is_null() {
            let nested = (*l).native_ci_limit.offset_from(oldci);
            (*l).native_ci_limit = newci.offset(nested).min((*l).end_ci);
        }
        Ok(())
    }
}

#[inline]
fn grown_stack_size(l: &State, n: i32) -> i32 {
    if n <= l.stacksize {
        2 * l.stacksize
    } else {
        l.stacksize + n
    }
}

#[inline(always)]
pub unsafe fn checkstack(l: *mut State, n: i32) -> VResult<()> {
    unsafe {
        if ((*l).stack_last as isize - (*l).top as isize)
            <= (n as isize) * size_of::<Value>() as isize
        {
            growstack(l, n)?;
        }
        Ok(())
    }
}

#[cold]
#[inline(never)]
pub unsafe fn growstack(l: *mut State, n: i32) -> VResult<()> {
    unsafe { reallocstack(l, grown_stack_size(&*l, n), false) }
}

#[inline(always)]
pub unsafe fn checkstack_for_new_ci(l: *mut State, n: i32) -> VResult<()> {
    unsafe {
        if ((*l).stack_last as isize - (*l).top as isize)
            <= (n as isize) * size_of::<Value>() as isize
        {
            reallocstack(l, grown_stack_size(&*l, n), true)?;
        }
        Ok(())
    }
}

#[inline(always)]
pub unsafe fn incr_ci(l: *mut State) -> VResult<*mut CallInfo> {
    unsafe {
        if (*l).ci == (*l).end_ci {
            return grow_ci(l);
        }
        (*l).ci = (*l).ci.add(1);
        Ok((*l).ci)
    }
}

#[cold]
#[inline(never)]
pub unsafe fn grow_ci(l: *mut State) -> VResult<*mut CallInfo> {
    unsafe {
        let hardlimit = LUAI_MAXCALLS + (LUAI_MAXCALLS >> 3);
        if (*l).size_ci >= hardlimit {
            return Err(Status::ErrErr);
        }
        let request = (*l).size_ci * 2;
        let newsize = if (*l).size_ci >= LUAI_MAXCALLS {
            hardlimit
        } else if request < LUAI_MAXCALLS {
            request
        } else {
            LUAI_MAXCALLS
        };
        realloc_ci(l, newsize)?;
        if (*l).size_ci > LUAI_MAXCALLS {
            return Err(crate::debug::runerror(l, "stack overflow"));
        }
        (*l).ci = (*l).ci.add(1);
        Ok((*l).ci)
    }
}

pub unsafe fn check_cstack(l: *mut State) -> VResult<()> {
    unsafe {
        let hardlimit = LUAI_MAXCCALLS + (LUAI_MAXCCALLS >> 3);
        if (*l).n_ccalls == LUAI_MAXCCALLS {
            Err(crate::debug::runerror(l, "C stack overflow"))
        } else if (*l).n_ccalls >= hardlimit {
            Err(Status::ErrErr)
        } else {
            Ok(())
        }
    }
}

pub unsafe fn restore_stack_limit(l: *mut State) {
    unsafe {
        if (*l).size_ci > LUAI_MAXCALLS {
            let inuse = (*l).ci.offset_from((*l).base_ci) as i32;
            if inuse + 1 < LUAI_MAXCALLS {
                let _ = realloc_ci(l, LUAI_MAXCALLS);
            }
        }
    }
}

pub unsafe fn expandstacklimit(l: *mut State, p: *mut Value) {
    unsafe {
        if (*(*l).ci).top < p {
            (*(*l).ci).top = p;
        }
    }
}

unsafe fn preinit_state(l: *mut State, g: *mut Global) {
    unsafe {
        (*l).global = g;
        (*l).stack = null_mut();
        (*l).stacksize = 0;
        (*l).gt = null_mut();
        (*l).finalizers = null_mut();
        (*l).openupval = null_mut();
        (*l).size_ci = 0;
        (*l).n_ccalls = 0;
        (*l).base_ccalls = 0;
        (*l).base_ci = null_mut();
        (*l).ci = null_mut();

        (*l).end_ci = null_mut();
        (*l).status = LUA_OK;
        (*l).isactive = false;
        (*l).singlestep = false;
        (*l).cachedslot = 0;
        (*l).native_ci_limit = null_mut();
        (*l).native_nest = 0;
        (*l).namecall = null_mut();
        (*l).userdata = null_mut();
        (*l).top = null_mut();
        (*l).base = null_mut();
        (*l).stack_last = null_mut();
    }
}

pub unsafe fn newstate() -> VResult<*mut State> {
    unsafe {
        let g = Box::into_raw(Box::new(Global {
            strt: StringTable::new(),
            gc: gc::Collector::new(),
            mainthread: null_mut(),
            registry: Value::NIL,
            registryfree: 0,
            mt: [null_mut(); T_COUNT],
            ttname: [null_mut(); T_COUNT],
            tmname: [null_mut(); TM_N],
            memerrmsg: null_mut(),
            errerrmsg: null_mut(),
            cb: Callbacks::default(),
            interrupt_countdown: 0,
            interrupt_stride: 1,
            numbuf: Vec::new(),
            formatbuf: Vec::new(),
            native: None,
            udatagc: [None; UTAG_LIMIT],
            udatamt: [null_mut(); UTAG_LIMIT],
            lightuserdataname: [null_mut(); LUTAG_LIMIT],
            rngstate: 0,
            ptrenckey: [0; 4],
            host: null_mut(),
            print: None,
            pseudotemp: Value::NIL,
            host_classes: Vec::new(),
            str_true: null_mut(),
            str_false: null_mut(),
            small_ints: [null_mut(); 256],
            live_protos: std::collections::HashMap::new(),
        }));
        let layout = std::alloc::Layout::new::<State>();
        let l = std::alloc::alloc_zeroed(layout) as *mut State;
        if l.is_null() {
            drop(Box::from_raw(g));
            return Err(Status::Mem);
        }
        preinit_state(l, g);
        (*l).gch.tt = T_THREAD as u8;
        (*l).gch.marked = gc::FIXED_BIT | (*g).gc.currentwhite;
        (*g).mainthread = l;
        (*g).gc.totalbytes = size_of::<State>() + size_of::<Global>();
        let seed = {
            let t = asterune_platform::time::SystemTime::now()
                .duration_since(asterune_platform::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            t ^ (l as u64)
        };
        (*g).ptrenckey = [
            seed | 1,
            seed.rotate_left(17) | 1,
            seed.rotate_left(29),
            seed.rotate_left(43),
        ];
        stack_init(l, l)?;
        let gt = crate::table::new(l, 0, 2)?;
        (*l).gt = gt;
        let reg = crate::table::new(l, 0, 2)?;
        (*g).registry = Value::table(reg);
        crate::string::resize(l, 64)?;
        crate::tm::init(l)?;
        (*g).memerrmsg = crate::string::new_str(l, LUA_MEMERRMSG)?;
        gc::fix((*g).memerrmsg as *mut GcHeader);
        (*g).errerrmsg = crate::string::new_str(l, LUA_ERRERRMSG)?;
        gc::fix((*g).errerrmsg as *mut GcHeader);
        (*g).gc.threshold = 4 * (*g).gc.totalbytes;
        Ok(l)
    }
}

pub unsafe fn close(l: *mut State) {
    unsafe {
        let l = (*(*l).global).mainthread;
        let g = (*l).global;
        crate::func::close_upvals(l, (*l).stack);
        gc::free_all(l);
        crate::string::free_table(l);
        stack_free(l, l);
        std::alloc::dealloc(l as *mut u8, std::alloc::Layout::new::<State>());
        drop(Box::from_raw(g));
    }
}

pub unsafe fn newthread(l: *mut State) -> VResult<*mut State> {
    unsafe {
        let l1: *mut State = gc::new_object(l, size_of::<State>(), T_THREAD as u8)?;
        let g = (*l).global;
        let gch = (*l1).gch.next;
        let marked = (*l1).gch.marked;
        preinit_state(l1, g);
        (*l1).gch.next = gch;
        (*l1).gch.marked = marked;
        (*l1).gch.tt = T_THREAD as u8;
        (*l1).gt = (*l).gt;
        gc::register_thread(l, l1);
        stack_init(l1, l)?;
        if let Some(cb) = (*g).cb.userthread {
            cb(l, l1);
        }
        Ok(l1)
    }
}

pub unsafe fn freethread(l: *mut State, l1: *mut State) {
    unsafe {
        let g = (*l).global;
        if let Some(cb) = (*g).cb.userthread {
            cb(null_mut(), l1);
        }
        crate::func::close_upvals(l1, (*l1).stack);
        if !(*l1).stack.is_null() {
            stack_free(l, l1);
        }
        gc::free_object(l, l1 as *mut GcHeader, size_of::<State>());
    }
}

pub unsafe fn resetthread(l: *mut State) {
    unsafe {
        crate::func::close_upvals(l, (*l).stack);
        let ci = (*l).base_ci;
        (*ci).func = (*l).stack;
        (*ci).base = (*ci).func.add(1);
        (*ci).top = (*ci).base.add(LUA_MINSTACK as usize);
        *(*ci).func = Value::NIL;
        (*l).ci = ci;
        if (*l).size_ci != BASIC_CI_SIZE {
            let _ = realloc_ci(l, BASIC_CI_SIZE);
        }
        (*l).status = LUA_OK;
        (*l).finalizers = null_mut();
        (*l).base = (*(*l).ci).base;
        (*l).top = (*l).base;
        (*l).n_ccalls = 0;
        (*l).base_ccalls = 0;
        let mut p = (*l).stack;
        while p < (*l).stack.add((*l).stacksize as usize) {
            *p = Value::NIL;
            p = p.add(1);
        }
    }
}

pub unsafe fn tm_name(l: *mut State, e: TMS) -> *mut LString {
    unsafe { (*(*l).global).tmname[e as usize] }
}

#[inline(always)]
pub unsafe fn bool_str(l: *mut State, b: bool) -> VResult<*mut LString> {
    unsafe {
        let g = (*l).global;
        let slot = if b {
            &mut (*g).str_true
        } else {
            &mut (*g).str_false
        };
        if !(*slot).is_null() {
            return Ok(*slot);
        }
        let s = crate::string::new_lstr(l, if b { b"true" } else { b"false" })?;
        gc::fix(s as *mut GcHeader);
        *slot = s;
        Ok(s)
    }
}

#[inline(always)]
pub unsafe fn small_int_str(l: *mut State, n: usize) -> VResult<*mut LString> {
    unsafe {
        let g = (*l).global;
        let cached = (*g).small_ints[n];
        if !cached.is_null() {
            return Ok(cached);
        }
        let mut buf = [0u8; 4];
        let mut x = n;
        let mut at = buf.len();
        loop {
            at -= 1;
            buf[at] = b'0' + (x % 10) as u8;
            x /= 10;
            if x == 0 {
                break;
            }
        }
        let s = crate::string::new_lstr(l, &buf[at..])?;
        gc::fix(s as *mut GcHeader);
        (*g).small_ints[n] = s;
        Ok(s)
    }
}
