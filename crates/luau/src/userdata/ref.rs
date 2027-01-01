use std::any::TypeId;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::os::raw::c_int;

use crate::error::{Error, Result};
use crate::state::{Lua, RawLua};
use crate::traits::FromLua;
use crate::types::ValueRef;
use crate::userdata::AnyUserData;
use crate::util::{get_userdata, short_type_name};
use crate::value::Value;

use super::cell::UserDataStorage;

pub struct UserDataRef<T: 'static> {
    storage: *const UserDataStorage<T>,
    _keep: ValueRef,
}

// SAFETY: a state is used by one thread at a time.
unsafe impl<T> Send for UserDataRef<T> {}
unsafe impl<T> Sync for UserDataRef<T> {}

impl<T> Deref for UserDataRef<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        unsafe { &*(*self.storage).as_ptr() }
    }
}

impl<T> Drop for UserDataRef<T> {
    #[inline]
    fn drop(&mut self) {
        unsafe { (*self.storage).unlock_shared() };
    }
}

impl<T: fmt::Debug> fmt::Debug for UserDataRef<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: fmt::Display> fmt::Display for UserDataRef<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: 'static> FromLua for UserDataRef<T> {
    fn from_lua(value: Value, _: &Lua) -> Result<Self> {
        try_value_to_userdata::<T>(value)?.borrow()
    }

    #[inline]
    unsafe fn from_stack(idx: c_int, lua: &RawLua) -> Result<Self> {
        Self::borrow_from_stack(lua, lua.state(), idx)
    }
}

impl<T: 'static> UserDataRef<T> {
    pub(crate) unsafe fn borrow_from_stack(
        lua: &RawLua,
        state: *mut ffi::lua_State,
        idx: c_int,
    ) -> Result<Self> {
        match lua.get_userdata_type_id::<T>(state, idx)? {
            Some(type_id) if type_id == TypeId::of::<T>() => {
                let storage = get_userdata::<UserDataStorage<T>>(state, idx);
                if !(*storage).try_lock_shared() {
                    return Err(Error::UserDataBorrowError);
                }
                ffi::lua_xpush(state, lua.ref_thread(), idx);
                Ok(UserDataRef {
                    storage,
                    _keep: lua.pop_ref_thread(),
                })
            }
            _ => Err(Error::UserDataTypeMismatch),
        }
    }
}

pub struct UserDataRefMut<T: 'static> {
    storage: *const UserDataStorage<T>,
    _keep: ValueRef,
}

// SAFETY: a state is used by one thread at a time.
unsafe impl<T> Send for UserDataRefMut<T> {}
unsafe impl<T> Sync for UserDataRefMut<T> {}

impl<T> Deref for UserDataRefMut<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &Self::Target {
        unsafe { &*(*self.storage).as_ptr() }
    }
}

impl<T> DerefMut for UserDataRefMut<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { &mut *(*self.storage).as_ptr() }
    }
}

impl<T> Drop for UserDataRefMut<T> {
    #[inline]
    fn drop(&mut self) {
        unsafe { (*self.storage).unlock_exclusive() };
    }
}

impl<T: fmt::Debug> fmt::Debug for UserDataRefMut<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: fmt::Display> fmt::Display for UserDataRefMut<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: 'static> FromLua for UserDataRefMut<T> {
    fn from_lua(value: Value, _: &Lua) -> Result<Self> {
        try_value_to_userdata::<T>(value)?.borrow_mut()
    }

    unsafe fn from_stack(idx: c_int, lua: &RawLua) -> Result<Self> {
        Self::borrow_from_stack(lua, lua.state(), idx)
    }
}

impl<T: 'static> UserDataRefMut<T> {
    pub(crate) unsafe fn borrow_from_stack(
        lua: &RawLua,
        state: *mut ffi::lua_State,
        idx: c_int,
    ) -> Result<Self> {
        match lua.get_userdata_type_id::<T>(state, idx)? {
            Some(type_id) if type_id == TypeId::of::<T>() => {
                let storage = get_userdata::<UserDataStorage<T>>(state, idx);
                if !(*storage).try_lock_exclusive() {
                    return Err(Error::UserDataBorrowMutError);
                }
                ffi::lua_xpush(state, lua.ref_thread(), idx);
                Ok(UserDataRefMut {
                    storage,
                    _keep: lua.pop_ref_thread(),
                })
            }
            _ => Err(Error::UserDataTypeMismatch),
        }
    }
}

#[inline]
fn try_value_to_userdata<T>(value: Value) -> Result<AnyUserData> {
    match value {
        Value::UserData(ud) => Ok(ud),
        _ => Err(Error::FromLuaConversionError {
            from: value.type_name(),
            to: "userdata".to_string(),
            message: Some(format!(
                "expected userdata of type {}",
                short_type_name::<T>()
            )),
        }),
    }
}
