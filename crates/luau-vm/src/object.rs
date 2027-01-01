use std::ffi::c_void;

use crate::state::State;
use crate::value::*;

#[repr(C)]
pub struct GcHeader {
    pub next: *mut GcHeader,
    pub tt: u8,
    pub marked: u8,
    pub memcat: u8,
}

#[repr(C)]
pub struct LString {
    pub gch: GcHeader,
    pub atom: i16,
    pub hash: u32,
    pub len: u32,
    pub next: *mut LString,
}

pub const ATOM_UNDEF: i16 = -32768;

impl LString {
    #[inline(always)]
    pub fn data(&self) -> *const u8 {
        unsafe { (self as *const LString).add(1) as *const u8 }
    }
    #[inline(always)]
    pub fn data_mut(&mut self) -> *mut u8 {
        unsafe { (self as *mut LString).add(1) as *mut u8 }
    }
    #[inline(always)]
    pub fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.data(), self.len as usize) }
    }
    pub fn as_str_lossy(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes())
    }
    #[inline(always)]
    pub fn byte0(&self) -> u8 {
        unsafe { *self.data() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TKey {
    pub v: u64,
    pub extra: u32,
    pub tt_next: i32,
}

impl TKey {
    #[inline(always)]
    pub fn tt(&self) -> Tag {
        (self.tt_next & 0xf) as Tag
    }
    #[inline(always)]
    pub fn next(&self) -> i32 {
        self.tt_next >> 4
    }
    #[inline(always)]
    pub fn set_next(&mut self, next: i32) {
        self.tt_next = (self.tt_next & 0xf) | (next << 4);
    }
    #[inline(always)]
    pub fn set_tt(&mut self, tt: Tag) {
        self.tt_next = (self.tt_next & !0xf) | (tt as i32 & 0xf);
    }
    #[inline(always)]
    pub fn value(&self) -> Value {
        Value {
            v: self.v,
            extra: self.extra,
            tt: self.tt(),
        }
    }
    #[inline(always)]
    pub fn set_value(&mut self, value: &Value) {
        self.v = value.v;
        self.extra = value.extra;
        self.set_tt(value.tt);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LuaNode {
    pub val: Value,
    pub key: TKey,
}

#[repr(C)]
pub struct Table {
    pub gch: GcHeader,
    pub tmcache: u8,
    pub readonly: u8,
    pub safeenv: u8,
    pub lsizenode: u8,
    pub nodemask8: u8,
    pub inline_class: u8,
    pub has_mm_key: u8,
    pub sizearray: i32,
    pub lastfree: i32,
    pub metatable: *mut Table,
    pub array: *mut Value,
    pub node: *mut LuaNode,
}

const _: () = assert!(size_of::<Table>() <= Table::INLINE_OFFSET);

impl Table {
    pub const INLINE_OFFSET: usize = 64;
    pub const INLINE_EXTERNAL_BIT: u8 = 0x80;
    pub const INLINE_CLASS_MASK: u8 = 0x7f;

    #[inline(always)]
    pub fn inline_ptr(&self) -> *mut u8 {
        unsafe { (self as *const Table as *mut u8).add(Self::INLINE_OFFSET) }
    }
    #[inline(always)]
    pub fn has_inline_array(&self) -> bool {
        self.inline_class != 0 && self.array as *mut u8 == self.inline_ptr()
    }
    #[inline(always)]
    pub fn has_inline_node(&self) -> bool {
        self.inline_class != 0 && self.node as *mut u8 == self.inline_ptr()
    }
    #[inline(always)]
    pub fn aboundary(&self) -> i32 {
        self.lastfree
    }
    #[inline(always)]
    pub fn sizenode(&self) -> i32 {
        1 << self.lsizenode
    }
    #[inline(always)]
    pub unsafe fn gnode(&self, i: i32) -> *mut LuaNode {
        unsafe { self.node.add(i as usize) }
    }
}

pub type Instruction = u32;

#[derive(Clone, Copy)]

pub struct LocVar {
    pub varname: *mut LString,
    pub startpc: i32,
    pub endpc: i32,
    pub reg: u8,
}

#[repr(C)]
pub struct Proto {
    pub gch: GcHeader,
    pub numparams: u8,
    pub is_vararg: u8,
    pub maxstacksize: u8,
    pub flags: u8,
    pub nups: u8,
    pub linegaplog2: u8,
    pub native: *mut crate::native::NativeProto,
    pub code: Vec<Instruction>,
    pub debuginsn: Vec<u8>,
    pub k: Vec<Value>,
    pub p: Vec<*mut Proto>,
    pub lineinfo: Vec<u8>,
    pub abslineinfo: Vec<i32>,
    pub locvars: Vec<LocVar>,
    pub upvalues: Vec<*mut LString>,
    pub source: *mut LString,
    pub debugname: *mut LString,
    pub typeinfo: Vec<u8>,
    pub linedefined: i32,
    pub bytecodeid: i32,
    pub uid: u64,
    pub execcount: u32,
    pub native_failed: bool,
    pub native_sites: Vec<u8>,
    pub native_callees: Vec<u64>,
    pub native_not_held: Vec<crate::native::NotHeld>,
    pub native_by_ref: Vec<bool>,
    pub native_job: u64,
    pub native_stale: bool,
    pub native_entry_dirty: bool,
    pub native_compiles: u8,
}

/// A native function. Returns the number of results it left on the stack,
/// or -1 after `yield`/`break` set the thread status.
pub type CFunction = unsafe fn(l: *mut State) -> crate::VResult<i32>;
pub type Continuation = unsafe fn(l: *mut State, status: i32) -> crate::VResult<i32>;

#[repr(C, align(8))]
pub struct Closure {
    pub gch: GcHeader,
    pub is_c: u8,
    pub nupvalues: u8,
    pub stacksize: u8,
    pub preload: u8,
    pub env: *mut Table,
    pub p: *mut Proto,
}

pub struct NativeClosure {
    pub f: Option<CFunction>,
    pub cont: Option<Continuation>,
    pub debugname: &'static str,
    pub host: *const (),
    pub host_cont: *const (),
}

impl Closure {
    #[inline(always)]
    pub fn upvals(&self) -> *mut Value {
        unsafe { (self as *const Closure).add(1) as *mut Value }
    }
    #[inline(always)]
    pub unsafe fn upval(&self, i: usize) -> *mut Value {
        unsafe { self.upvals().add(i) }
    }
    #[inline(always)]
    pub unsafe fn native(&self) -> *mut NativeClosure {
        unsafe { self.upvals().add(self.nupvalues as usize) as *mut NativeClosure }
    }
    #[inline(always)]
    pub fn size(nupvalues: usize, native: bool) -> usize {
        size_of::<Closure>()
            + nupvalues * size_of::<Value>()
            + if native {
                size_of::<NativeClosure>()
            } else {
                0
            }
    }
}

#[repr(C)]
pub struct UpVal {
    pub gch: GcHeader,
    pub v: *mut Value,
    pub value: Value,
    pub threadnext: *mut UpVal,
    pub open: bool,
}

pub type UdataDtor = unsafe fn(l: *mut State, data: *mut c_void);

pub type HostAccessorFn =
    unsafe fn(data: *const std::ffi::c_void, l: *mut State, u: *mut Udata) -> crate::VResult<()>;

pub struct HostAccessor {
    pub f: HostAccessorFn,
    pub data: *const std::ffi::c_void,
}

pub const HOST_ACCESSOR_TAG: u32 = LUTAG_LIMIT as u32 - 1;

pub struct HostClass {
    pub getters: *mut Table,
    pub setters: *mut Table,
    pub methods: *mut Table,
    pub type_id: Option<std::any::TypeId>,
}

#[repr(C, align(16))]
pub struct Udata {
    pub gch: GcHeader,
    pub tag: u8,
    pub len: u32,
    pub metatable: *mut Table,
    pub dtor: Option<UdataDtor>,
    pub class: *const HostClass,
}

impl Udata {
    #[inline(always)]
    pub fn data(&self) -> *mut u8 {
        unsafe { (self as *const Udata).add(1) as *mut u8 }
    }
}

pub const UTAG_LIMIT: usize = 128;
pub const LUTAG_LIMIT: usize = 128;

#[repr(C)]
pub struct Buffer {
    pub gch: GcHeader,
    pub len: u32,
    _align: [u64; 0],
}

impl Buffer {
    #[inline(always)]
    pub fn data(&self) -> *mut u8 {
        unsafe { (self as *const Buffer).add(1) as *mut u8 }
    }
}

pub const CALLINFO_RETURN: u32 = 1 << 0;
pub const CALLINFO_HANDLE: u32 = 1 << 1;
pub const CALLINFO_NATIVE: u32 = 1 << 2;
pub const CALLINFO_OPYIELD: u32 = 1 << 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CallInfo {
    pub base: *mut Value,
    pub func: *mut Value,

    pub top: *mut Value,
    pub savedpc: *const Instruction,
    pub p: *mut Proto,
    pub nresults: i32,
    pub flags: u32,
    pub errfunc: i32,
}

impl CallInfo {
    pub const EMPTY: CallInfo = CallInfo {
        base: std::ptr::null_mut(),
        func: std::ptr::null_mut(),
        top: std::ptr::null_mut(),
        savedpc: std::ptr::null(),
        p: std::ptr::null_mut(),
        nresults: 0,
        flags: 0,
        errfunc: 0,
    };
}
