use crate::VResult;
use crate::object::Proto;
use crate::state::{Global, State};

pub const CONTINUE: u32 = 0;
pub const EXIT_FRAME: u32 = 1;
pub const EXIT_DONE: u32 = 2;
pub const EXIT_RETURN: u32 = 6;
pub const EXIT_ENTRY: u32 = 5;
pub const EXIT_STEP: u32 = 4;

pub const HOT: u32 = u32::MAX;

pub const SITE_VECTORS: u8 = 1;
pub const SITE_VECTOR_NUMBER: u8 = 2;
pub const SITE_NUMBER_VECTOR: u8 = 3;

pub type NotHeld = ();

pub struct NativeProto(());

pub struct Compiler {
    pub functions: usize,
    pub code_bytes: usize,
}

pub fn enabled() -> bool {
    false
}

pub fn supported() -> bool {
    false
}

pub fn tiering() -> bool {
    false
}

#[inline(always)]
pub fn threshold() -> u32 {
    HOT
}

/// # Safety
/// Nothing is asked of the pointers here or below: they are not read.
#[inline(always)]
pub unsafe fn ready(_l: *mut State, _p: *mut Proto) -> bool {
    false
}

#[inline(always)]
pub unsafe fn run(_l: *mut State) -> VResult<bool> {
    Ok(false)
}

pub unsafe fn idle(_l: *mut State) -> bool {
    true
}

pub unsafe fn free(_p: *mut Proto, _g: *mut Global) {}

pub unsafe fn invalidate_tree(_p: *mut Proto, _g: *mut Global) {}

#[inline(always)]
pub unsafe fn observing(_p: *const Proto) -> bool {
    false
}

#[inline(always)]
pub unsafe fn observing_calls(_p: *const Proto) -> bool {
    false
}

pub unsafe fn note_site(_p: *mut Proto, _pc: *const u32, _kind: u8) {}

pub unsafe fn note_callee(_p: *mut Proto, _call_pc: *const u32, _callee_uid: u64) {}
