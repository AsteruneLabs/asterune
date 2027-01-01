use std::any::Any;
use std::os::raw::c_void;

use crate::types::{Callback, CallbackUpvalue};

pub(crate) trait TypeKey: Any {
    fn type_key() -> *const c_void;
}

static STRING_TYPE_KEY: u8 = 0;

impl TypeKey for String {
    #[inline(always)]
    fn type_key() -> *const c_void {
        &STRING_TYPE_KEY as *const u8 as *const c_void
    }
}

static CALLBACK_TYPE_KEY: u8 = 0;

impl TypeKey for Callback {
    #[inline(always)]
    fn type_key() -> *const c_void {
        &CALLBACK_TYPE_KEY as *const u8 as *const c_void
    }
}

static CALLBACK_UPVALUE_TYPE_KEY: u8 = 0;

impl TypeKey for CallbackUpvalue {
    #[inline(always)]
    fn type_key() -> *const c_void {
        &CALLBACK_UPVALUE_TYPE_KEY as *const u8 as *const c_void
    }
}
