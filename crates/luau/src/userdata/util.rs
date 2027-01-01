use std::any::TypeId;
use std::os::raw::c_int;

use super::UserDataStorage;
use crate::error::{Error, Result};
use crate::util::{get_userdata, rawget_field, rawset_field, take_userdata};

#[derive(Clone, Copy)]
pub(crate) struct TypeIdHints {
    t: TypeId,
}

impl TypeIdHints {
    pub(crate) fn new<T: 'static>() -> Self {
        Self {
            t: TypeId::of::<T>(),
        }
    }

    #[inline(always)]
    pub(crate) fn type_id(&self) -> TypeId {
        self.t
    }
}

pub(crate) unsafe fn borrow_userdata_scoped<T, R>(
    state: *mut ffi::lua_State,
    idx: c_int,
    type_id: Option<TypeId>,
    type_hints: TypeIdHints,
    f: impl FnOnce(&T) -> R,
) -> Result<R> {
    match type_id {
        Some(type_id) if type_id == type_hints.t => {
            let ud = get_userdata::<UserDataStorage<T>>(state, idx);
            (*ud).try_borrow_scoped(|ud| f(ud))
        }

        _ => Err(Error::UserDataTypeMismatch),
    }
}

pub(crate) unsafe fn borrow_userdata_scoped_mut<T, R>(
    state: *mut ffi::lua_State,
    idx: c_int,
    type_id: Option<TypeId>,
    type_hints: TypeIdHints,
    f: impl FnOnce(&mut T) -> R,
) -> Result<R> {
    match type_id {
        Some(type_id) if type_id == type_hints.t => {
            let ud = get_userdata::<UserDataStorage<T>>(state, idx);
            (*ud).try_borrow_scoped_mut(|ud| f(ud))
        }

        _ => Err(Error::UserDataTypeMismatch),
    }
}

pub(crate) unsafe fn init_userdata_metatable(
    state: *mut ffi::lua_State,
    metatable: c_int,
    field_getters: c_int,
    field_setters: c_int,
    methods: c_int,
    has_plain_members: bool,
) -> Result<()> {
    use asterune_luau_vm::api;

    ffi::lua_pushvalue(state, field_getters);
    ffi::lua_pushvalue(state, methods);
    rawget_field(state, metatable, "__index")?;
    if ffi::lua_isnil(state, -1) != 0 && has_plain_members {
        ffi::lua_pop(state, 1);
        ffi::lua_pushboolean(state, 0);
    }
    if let Err(status) = api::pushcclosurek(state, host_index, "", 3, None) {
        return Err(crate::util::pop_error(state, status as c_int));
    }
    rawset_field(state, metatable, "__index")?;

    ffi::lua_pushvalue(state, field_setters);
    rawget_field(state, metatable, "__newindex")?;
    if let Err(status) = api::pushcclosurek(state, host_newindex, "", 2, None) {
        return Err(crate::util::pop_error(state, status as c_int));
    }
    rawset_field(state, metatable, "__newindex")?;

    ffi::lua_pushboolean(state, 0);
    rawset_field(state, metatable, "__metatable")?;

    Ok(())
}

unsafe fn host_index(l: *mut ffi::lua_State) -> asterune_luau_vm::VResult<c_int> {
    use asterune_luau_vm::object::{HostAccessor, HOST_ACCESSOR_TAG};
    use asterune_luau_vm::value::*;
    use asterune_luau_vm::{api, debug, state::curr_func, table, vm};

    let cl = curr_func(l);
    api::settop(l, 2);
    let self_ = api::index2addr(l, 1);
    let key = *api::index2addr(l, 2);
    let v = table::get((*(*cl).upval(0)).h(), &key);
    if (*v).tt == T_LIGHTUSERDATA && (*v).light_tag() == HOST_ACCESSOR_TAG {
        if (*self_).tt != T_USERDATA || (*(*self_).u()).class.is_null() {
            return Err(api::error_msg(
                l,
                "attempt to read a member of an incompatible object",
            ));
        }
        let accessor = (*v).p() as *const HostAccessor;
        ((*accessor).f)((*accessor).data, l, (*self_).u())?;
        return Ok(1);
    }
    if !(*v).is_nil() {
        api::push(l, *v);
        return Ok(1);
    }
    let m = table::get((*(*cl).upval(1)).h(), &key);
    if !(*m).is_nil() {
        api::push(l, *m);
        return Ok(1);
    }
    let fallback = *(*cl).upval(2);
    match fallback.tt {
        T_FUNCTION => {
            api::push(l, fallback);
            api::insert(l, 1);
            api::call(l, 2, 1)?;
            Ok(1)
        }
        T_NIL => {
            let name = api::tolstring_meta(l, 2)?;
            let name = (*name).as_str_lossy().into_owned();
            Err(debug::runerror(
                l,
                &format!("attempt to get an unknown field '{name}'"),
            ))
        }
        T_BOOLEAN => {
            api::pushnil(l);
            Ok(1)
        }
        _ => {
            api::pushnil(l);
            let res = api::index2addr(l, -1);
            vm::gettable(l, &fallback, &key, res)?;
            Ok(1)
        }
    }
}

unsafe fn host_newindex(l: *mut ffi::lua_State) -> asterune_luau_vm::VResult<c_int> {
    use asterune_luau_vm::object::{HostAccessor, HOST_ACCESSOR_TAG};
    use asterune_luau_vm::value::*;
    use asterune_luau_vm::{api, debug, state::curr_func, table, vm};

    let cl = curr_func(l);
    api::settop(l, 3);
    let self_ = api::index2addr(l, 1);
    let key = *api::index2addr(l, 2);
    let v = table::get((*(*cl).upval(0)).h(), &key);
    if (*v).tt == T_LIGHTUSERDATA && (*v).light_tag() == HOST_ACCESSOR_TAG {
        if (*self_).tt != T_USERDATA || (*(*self_).u()).class.is_null() {
            return Err(api::error_msg(
                l,
                "attempt to write a member of an incompatible object",
            ));
        }
        let accessor = (*v).p() as *const HostAccessor;
        ((*accessor).f)((*accessor).data, l, (*self_).u())?;
        return Ok(0);
    }
    let fallback = *(*cl).upval(1);
    match fallback.tt {
        T_FUNCTION => {
            api::push(l, fallback);
            api::insert(l, 1);
            api::call(l, 3, 0)?;
            Ok(0)
        }
        T_NIL => {
            let name = api::tolstring_meta(l, 2)?;
            let name = (*name).as_str_lossy().into_owned();
            Err(debug::runerror(
                l,
                &format!("attempt to set an unknown field '{name}'"),
            ))
        }
        _ => {
            let value = api::index2addr(l, 3);
            vm::settable(l, &fallback, &key, value)?;
            Ok(0)
        }
    }
}

// This method can be called by user or Lua GC to destroy the userdata.
// It checks if the userdata is safe to destroy and sets the "destroyed" metatable
// to prevent further GC collection.
pub(super) unsafe extern "C-unwind" fn destroy_userdata_storage<T>(
    state: *mut ffi::lua_State,
) -> c_int {
    let ud = get_userdata::<UserDataStorage<T>>(state, -1);
    if (*ud).is_safe_to_destroy() {
        take_userdata::<UserDataStorage<T>>(state);
        ffi::lua_pushboolean(state, 1);
    } else {
        ffi::lua_pushboolean(state, 0);
    }
    1
}
