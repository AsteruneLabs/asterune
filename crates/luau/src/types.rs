use std::cell::UnsafeCell;
use std::os::raw::{c_int, c_void};
use std::rc::Rc;

use crate::error::{Error, Result};
use crate::state::{ExtraData, Lua, RawLua};

pub(crate) use sync::{ReentrantMutex, ReentrantMutexGuard, XRc, XWeak};

pub use app_data::{AppData, AppDataRef, AppDataRefMut};
pub use either::Either;
pub use registry_key::RegistryKey;
pub(crate) use value_ref::ValueRef;

pub type Integer = ffi::lua_Integer;
pub type Number = ffi::lua_Number;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct LightUserData(pub *mut c_void);

unsafe impl Send for LightUserData {}
unsafe impl Sync for LightUserData {}

pub(crate) type Callback = Box<dyn Fn(&RawLua, c_int) -> CallbackRet + Send + 'static>;

#[inline(always)]
pub(crate) fn callback(f: impl Fn(&RawLua, c_int) -> Result<c_int> + Send + 'static) -> Callback {
    Box::new(move |lua, nargs| match f(lua, nargs) {
        Ok(nresults) => CallbackRet::ok(nresults),
        Err(error) => CallbackRet::err(error),
    })
}

#[repr(transparent)]
pub(crate) struct CallbackRet(usize);

impl CallbackRet {
    #[inline(always)]
    pub(crate) fn ok(nresults: c_int) -> Self {
        CallbackRet((nresults as u32 as usize) << 1)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn err(error: Error) -> Self {
        const { assert!(std::mem::align_of::<Error>() >= 2) };
        CallbackRet(Box::into_raw(Box::new(error)) as usize | 1)
    }

    #[inline(always)]
    pub(crate) fn into_result(self) -> std::result::Result<c_int, Box<Error>> {
        let word = self.0;
        std::mem::forget(self);
        if word & 1 == 0 {
            Ok((word >> 1) as u32 as c_int)
        } else {
            // SAFETY: made by `err` from a box, and taken back once.
            Err(unsafe { Box::from_raw((word & !1) as *mut Error) })
        }
    }
}

impl Drop for CallbackRet {
    fn drop(&mut self) {
        drop(CallbackRet(self.0).into_result());
    }
}

#[cold]
#[inline(never)]
pub(crate) fn boxed_error(error: Error) -> Box<Error> {
    Box::new(error)
}

pub(crate) struct Upvalue<T> {
    pub(crate) data: T,
    #[allow(dead_code)]
    pub(crate) extra: XRc<UnsafeCell<ExtraData>>,
}

pub(crate) type CallbackUpvalue = Upvalue<Option<Callback>>;

pub enum VmState {
    Continue,
    Yield,
}

pub(crate) type InterruptCallback = Rc<dyn Fn(&Lua) -> Result<VmState> + Send>;

pub trait MaybeSend: Send {}
impl<T: Send> MaybeSend for T {}

pub(crate) struct DestructedUserdata;

pub(crate) trait LuaType {
    const TYPE_ID: c_int;
}

impl LuaType for bool {
    const TYPE_ID: c_int = ffi::LUA_TBOOLEAN;
}

impl LuaType for Number {
    const TYPE_ID: c_int = ffi::LUA_TNUMBER;
}

impl LuaType for LightUserData {
    const TYPE_ID: c_int = ffi::LUA_TLIGHTUSERDATA;
}

mod app_data;
mod registry_key;
mod sync;
mod value_ref;
