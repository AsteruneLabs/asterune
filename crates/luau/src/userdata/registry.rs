#![allow(clippy::await_holding_refcell_ref, clippy::await_holding_lock)]

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::os::raw::c_void;
use std::string::String as StdString;

use crate::error::{Error, Result};
use crate::state::{Lua, LuaGuard, RawLua};
use crate::traits::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti};
use crate::types::{Callback, MaybeSend};
#[cfg(not(any(debug_assertions, target_family = "wasm")))]
use crate::userdata::{borrow_userdata_scoped, borrow_userdata_scoped_mut};
use crate::userdata::{
    AnyUserData, MetaMethod, TypeIdHints, UserData, UserDataFields, UserDataMethods,
    UserDataStorage,
};
use crate::util::short_type_name;
use crate::value::Value;

pub struct StackLookup<'a> {
    rawlua: &'a RawLua,
    pushed: bool,
}

impl<'a> StackLookup<'a> {
    #[inline]
    pub fn try_push_userdata<V: 'static>(
        &mut self,
        table: &crate::Table,
        key: i64,
        matches: impl FnOnce(&V) -> bool,
    ) -> bool {
        unsafe {
            let state = self.rawlua.state();
            let tv = asterune_luau_vm::api::index2addr(self.rawlua.ref_thread(), table.0.index);
            if (*tv).tt != asterune_luau_vm::value::T_TABLE {
                return false;
            }
            let h = (*tv).h();
            let k = asterune_luau_vm::value::Value::number(key as f64);
            let res = asterune_luau_vm::table::get(h, &k);
            if (*res).tt != asterune_luau_vm::value::T_USERDATA {
                return false;
            }
            let u = (*res).u();
            let class = (*u).class;
            if class.is_null() || (*class).type_id != Some(TypeId::of::<V>()) {
                return false;
            }
            let storage = &*((*u).data() as *const UserDataStorage<V>);
            let Some(_borrow) = storage.borrow_shared() else {
                return false;
            };
            if !matches(&*storage.as_ptr()) {
                return false;
            }
            asterune_luau_vm::api::push(state, *res);
            self.pushed = true;
            true
        }
    }

    #[inline]
    pub fn push_nil(&mut self) {
        unsafe {
            asterune_luau_vm::api::push(self.rawlua.state(), asterune_luau_vm::value::Value::NIL);
            self.pushed = true;
        }
    }
}

#[derive(Clone, Copy)]
enum UserDataType {
    Shared(TypeIdHints),
}

pub struct UserDataRegistry<T> {
    lua: LuaGuard,
    raw: RawUserDataRegistry,
    r#type: UserDataType,
    _phantom: PhantomData<T>,
}

pub(crate) struct Accessor {
    pub(crate) f: asterune_luau_vm::object::HostAccessorFn,
    pub(crate) data: *const c_void,
    pub(crate) owner: Box<dyn Any>,
}

unsafe impl Send for Accessor {}

impl Accessor {
    fn new<D: 'static>(data: D, f: asterune_luau_vm::object::HostAccessorFn) -> Accessor {
        let owner = Box::new(data);
        let data = &*owner as *const D as *const c_void;
        Accessor { f, data, owner }
    }
}

#[inline(always)]
unsafe fn host_call(
    l: *mut ffi::lua_State,
    f: impl FnOnce(&RawLua) -> Result<()>,
) -> asterune_luau_vm::VResult<()> {
    crate::state::run_host(l, f)
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
struct ErasedFieldMethod<Call> {
    name: String,
    owner: Box<dyn Any + Send>,
    call: Call,
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
struct ErasedFieldMethodMut<Call> {
    name: String,
    owner: RefCell<Box<dyn Any + Send>>,
    call: Call,
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
unsafe fn method_get_erased<T, R>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    R: IntoLua,
{
    let field = &*(data as *const ErasedFieldMethod<
        unsafe fn(*const c_void, &Lua, *const c_void) -> Result<R>,
    >);
    let storage = &*((*u).data() as *const UserDataStorage<T>);
    let Some(_borrow) = storage.borrow_shared() else {
        return host_call(l, |_| {
            Err(Error::bad_self_argument(
                &field.name,
                Error::UserDataBorrowError,
            ))
        });
    };
    host_call(l, |rawlua| {
        let ptr = (&*field.owner as *const dyn Any).cast::<c_void>();
        match (field.call)(ptr, rawlua.lua(), storage.as_ptr().cast::<c_void>()) {
            Ok(value) => value.push_into_stack(rawlua),
            Err(err) => Err(err),
        }
    })
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
unsafe fn method_set_erased<T, A>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    A: FromLua,
{
    let field = &*(data as *const ErasedFieldMethodMut<
        unsafe fn(*mut c_void, &Lua, *mut c_void, A) -> Result<()>,
    >);
    host_call(l, |rawlua| {
        let mut owner = field
            .owner
            .try_borrow_mut()
            .map_err(|_| Error::RecursiveMutCallback)?;
        let value = A::from_stack_arg(-1, 2, Some(&field.name), rawlua);
        let storage = &*((*u).data() as *const UserDataStorage<T>);
        let Some(_borrow) = storage.borrow_exclusive() else {
            return Err(Error::bad_self_argument(
                &field.name,
                Error::UserDataBorrowMutError,
            ));
        };
        let ptr = (&mut **owner as *mut dyn Any).cast::<c_void>();
        (field.call)(ptr, rawlua.lua(), storage.as_ptr().cast::<c_void>(), value?)
    })
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
unsafe fn function_get_erased<R>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    R: IntoLua,
{
    let field = &*(data as *const ErasedFieldMethod<
        unsafe fn(*const c_void, &Lua, AnyUserData) -> Result<R>,
    >);
    host_call(l, |rawlua| {
        let ptr = (&*field.owner as *const dyn Any).cast::<c_void>();
        (field.call)(ptr, rawlua.lua(), self_userdata(rawlua, u))?.push_into_stack(rawlua)
    })
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
unsafe fn function_set_erased<A>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    A: FromLua,
{
    let field = &*(data as *const ErasedFieldMethodMut<
        unsafe fn(*mut c_void, &Lua, AnyUserData, A) -> Result<()>,
    >);
    host_call(l, |rawlua| {
        let mut owner = field
            .owner
            .try_borrow_mut()
            .map_err(|_| Error::RecursiveMutCallback)?;
        let value = A::from_stack_arg(-1, 2, Some(&field.name), rawlua)?;
        let ptr = (&mut **owner as *mut dyn Any).cast::<c_void>();
        (field.call)(ptr, rawlua.lua(), self_userdata(rawlua, u), value)
    })
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
struct FieldMethod<M> {
    name: String,
    method: M,
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
unsafe fn method_get<T, M, R>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    M: Fn(&Lua, &T) -> Result<R> + 'static,
    R: IntoLua,
{
    let field = &*(data as *const FieldMethod<M>);
    let storage = &*((*u).data() as *const UserDataStorage<T>);
    let Some(_borrow) = storage.borrow_shared() else {
        return host_call(l, |_| {
            Err(Error::bad_self_argument(
                &field.name,
                Error::UserDataBorrowError,
            ))
        });
    };
    host_call(l, |rawlua| {
        match (field.method)(rawlua.lua(), &*storage.as_ptr()) {
            Ok(value) => value.push_into_stack(rawlua),
            Err(err) => Err(err),
        }
    })
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
unsafe fn method_set<T, M, A>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    M: FnMut(&Lua, &mut T, A) -> Result<()> + 'static,
    A: FromLua,
{
    let field = &*(data as *const FieldMethod<RefCell<M>>);
    host_call(l, |rawlua| {
        let mut method = field
            .method
            .try_borrow_mut()
            .map_err(|_| Error::RecursiveMutCallback)?;
        let value = A::from_stack_arg(-1, 2, Some(&field.name), rawlua);
        let storage = &*((*u).data() as *const UserDataStorage<T>);
        let Some(_borrow) = storage.borrow_exclusive() else {
            return Err(Error::bad_self_argument(
                &field.name,
                Error::UserDataBorrowMutError,
            ));
        };
        method(rawlua.lua(), &mut *storage.as_ptr(), value?)
    })
}

unsafe fn self_userdata(rawlua: &RawLua, u: *mut asterune_luau_vm::object::Udata) -> AnyUserData {
    let l = rawlua.state();
    *(*l).top = asterune_luau_vm::value::Value::userdata(u);
    (*l).top = (*l).top.add(1);
    AnyUserData(rawlua.pop_ref())
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
unsafe fn function_get<F, R>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    F: Fn(&Lua, AnyUserData) -> Result<R> + 'static,
    R: IntoLua,
{
    let field = &*(data as *const FieldMethod<F>);
    host_call(l, |rawlua| {
        (field.method)(rawlua.lua(), self_userdata(rawlua, u))?.push_into_stack(rawlua)
    })
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
unsafe fn function_set<F, A>(
    data: *const c_void,
    l: *mut ffi::lua_State,
    u: *mut asterune_luau_vm::object::Udata,
) -> asterune_luau_vm::VResult<()>
where
    F: FnMut(&Lua, AnyUserData, A) -> Result<()> + 'static,
    A: FromLua,
{
    let field = &*(data as *const FieldMethod<RefCell<F>>);
    host_call(l, |rawlua| {
        let mut function = field
            .method
            .try_borrow_mut()
            .map_err(|_| Error::RecursiveMutCallback)?;
        let value = A::from_stack_arg(-1, 2, Some(&field.name), rawlua)?;
        function(rawlua.lua(), self_userdata(rawlua, u), value)
    })
}

#[inline(always)]
unsafe fn fast_self<T>(
    _rawlua: &RawLua,
    state: *mut ffi::lua_State,
    index: std::os::raw::c_int,
    type_id: Option<TypeId>,
) -> Option<*const UserDataStorage<T>> {
    use asterune_luau_vm::value::T_USERDATA;
    let value = asterune_luau_vm::api::index2addr(state, index);
    if (*value).tt != T_USERDATA {
        return None;
    }
    let u = (*value).u();
    let class = (*u).class;
    if type_id.is_none() || class.is_null() || (*class).type_id != type_id {
        return None;
    }
    Some((*u).data() as *const UserDataStorage<T>)
}

pub(crate) struct RawUserDataRegistry {
    pub(crate) fields: Vec<(String, Result<Value>)>,
    pub(crate) field_getters: Vec<(String, Accessor)>,
    pub(crate) field_setters: Vec<(String, Accessor)>,
    pub(crate) meta_fields: Vec<(String, Result<Value>)>,

    pub(crate) methods: Vec<(String, Callback)>,
    pub(crate) meta_methods: Vec<(String, Callback)>,

    pub(crate) destructor: ffi::lua_CFunction,
    pub(crate) type_id: Option<TypeId>,
    pub(crate) type_name: StdString,
}

impl UserDataType {
    #[inline]
    pub(crate) fn type_id(&self) -> Option<TypeId> {
        match self {
            UserDataType::Shared(hints) => Some(hints.type_id()),
        }
    }
}

unsafe impl Send for UserDataType {}

impl<T: 'static> UserDataRegistry<T> {
    #[inline(always)]
    pub(crate) fn new(lua: &Lua) -> Self {
        Self::with_type(lua, UserDataType::Shared(TypeIdHints::new::<T>()))
    }
}

impl<T> UserDataRegistry<T> {
    #[inline(always)]
    fn with_type(lua: &Lua, r#type: UserDataType) -> Self {
        let raw = RawUserDataRegistry {
            fields: Vec::new(),
            field_getters: Vec::new(),
            field_setters: Vec::new(),
            meta_fields: Vec::new(),
            methods: Vec::new(),
            meta_methods: Vec::new(),
            destructor: super::util::destroy_userdata_storage::<T>,
            type_id: r#type.type_id(),
            type_name: short_type_name::<T>(),
        };

        UserDataRegistry {
            lua: lua.lock_arc(),
            raw,
            r#type,
            _phantom: PhantomData,
        }
    }

    #[doc(hidden)]
    pub fn function_name(name: &str) -> StdString {
        get_function_name::<T>(name)
    }

    #[cfg(any(debug_assertions, target_family = "wasm"))]
    #[inline(never)]
    unsafe fn method_storage(
        lua: &RawLua,
        index: std::os::raw::c_int,
        target: UserDataType,
    ) -> Result<*const UserDataStorage<T>> {
        let state = lua.state();
        if let Some(storage) = fast_self::<T>(lua, state, index, target.type_id()) {
            return Ok(storage);
        }
        let UserDataType::Shared(hints) = target;
        if lua.get_userdata_type_id::<T>(state, index)? != Some(hints.type_id()) {
            return Err(Error::UserDataTypeMismatch);
        }
        Ok(crate::util::get_userdata::<UserDataStorage<T>>(
            state, index,
        ))
    }

    fn box_method<M, A, R>(&self, name: &str, method: M) -> Callback
    where
        M: Fn(&Lua, &T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<M, T, A, R>(
                ptr: *const c_void,
                lua: &Lua,
                this: &T,
                args: A,
            ) -> Result<R>
            where
                M: Fn(&Lua, &T, A) -> Result<R>,
            {
                (&*(ptr as *const M))(lua, this, args)
            }
            let owner: Box<dyn Any + Send> = Box::new(method);
            let fn_ptr = unsafe {
                std::mem::transmute::<unsafe fn(*const c_void, &Lua, &T, A) -> Result<R>, unsafe fn()>(
                    call::<M, T, A, R>,
                )
            };
            self.box_method_erased::<A, R>(name, owner, fn_ptr)
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.box_method_impl(name, method)
        }
    }

    #[cfg(any(debug_assertions, target_family = "wasm"))]
    fn box_method_erased<A, R>(
        &self,
        name: &str,
        owner: Box<dyn Any + Send>,
        fn_ptr: unsafe fn(),
    ) -> Callback
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        macro_rules! try_self_arg {
            ($res:expr) => {
                $res.map_err(|err| Error::bad_self_argument(&name, err))?
            };
        }

        let target_type = self.r#type;
        crate::types::callback(move |rawlua, nargs| unsafe {
            if nargs == 0 {
                let err = Error::from_lua_conversion("missing argument", "userdata", None);
                try_self_arg!(Err(err));
            }
            let state = rawlua.state();
            let self_index = ffi::lua_absindex(state, -nargs);
            let args = A::from_stack_args(nargs - 1, 2, Some(&name), rawlua);
            let call: unsafe fn(*const c_void, &Lua, &T, A) -> Result<R> =
                std::mem::transmute(fn_ptr);
            let ptr = (&*owner as *const dyn Any).cast::<c_void>();

            let storage = try_self_arg!(Self::method_storage(rawlua, self_index, target_type));
            try_self_arg!((*storage).try_borrow_scoped(|ud| {
                call(ptr, rawlua.lua(), ud, args?)?.push_into_stack_multi(rawlua)
            }))
        })
    }

    #[cfg(not(any(debug_assertions, target_family = "wasm")))]
    fn box_method_impl<M, A, R>(&self, name: &str, method: M) -> Callback
    where
        M: Fn(&Lua, &T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        macro_rules! try_self_arg {
            ($res:expr) => {
                $res.map_err(|err| Error::bad_self_argument(&name, err))?
            };
        }

        let target_type = self.r#type;
        let fast_type = target_type.type_id();
        crate::types::callback(move |rawlua, nargs| unsafe {
            if nargs == 0 {
                let err = Error::from_lua_conversion("missing argument", "userdata", None);
                try_self_arg!(Err(err));
            }
            let state = rawlua.state();
            let self_index = ffi::lua_absindex(state, -nargs);
            let args = A::from_stack_args(nargs - 1, 2, Some(&name), rawlua);

            if let Some(storage) = fast_self::<T>(rawlua, state, self_index, fast_type) {
                let Some(_borrow) = (*storage).borrow_shared() else {
                    return Err(Error::bad_self_argument(&name, Error::UserDataBorrowError));
                };
                return method(rawlua.lua(), &*(*storage).as_ptr(), args?)?
                    .push_into_stack_multi(rawlua);
            }
            match target_type {
                #[rustfmt::skip]
                UserDataType::Shared(type_hints) => {
                    let type_id = try_self_arg!(rawlua.get_userdata_type_id::<T>(state, self_index));
                    try_self_arg!(borrow_userdata_scoped(state, self_index, type_id, type_hints, |ud| {
                        method(rawlua.lua(), ud, args?)?.push_into_stack_multi(rawlua)
                    }))
                }
            }
        })
    }

    fn box_method_mut<M, A, R>(&self, name: &str, method: M) -> Callback
    where
        M: FnMut(&Lua, &mut T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<M, T, A, R>(
                ptr: *mut c_void,
                lua: &Lua,
                this: &mut T,
                args: A,
            ) -> Result<R>
            where
                M: FnMut(&Lua, &mut T, A) -> Result<R>,
            {
                (&mut *(ptr as *mut M))(lua, this, args)
            }
            let owner: Box<dyn Any + Send> = Box::new(method);
            let fn_ptr = unsafe {
                std::mem::transmute::<
                    unsafe fn(*mut c_void, &Lua, &mut T, A) -> Result<R>,
                    unsafe fn(),
                >(call::<M, T, A, R>)
            };
            self.box_method_mut_erased::<A, R>(name, owner, fn_ptr)
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.box_method_mut_impl(name, method)
        }
    }

    #[cfg(any(debug_assertions, target_family = "wasm"))]
    fn box_method_mut_erased<A, R>(
        &self,
        name: &str,
        owner: Box<dyn Any + Send>,
        fn_ptr: unsafe fn(),
    ) -> Callback
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        macro_rules! try_self_arg {
            ($res:expr) => {
                $res.map_err(|err| Error::bad_self_argument(&name, err))?
            };
        }

        let owner = RefCell::new(owner);
        let target_type = self.r#type;
        crate::types::callback(move |rawlua, nargs| unsafe {
            let mut owner = owner
                .try_borrow_mut()
                .map_err(|_| Error::RecursiveMutCallback)?;
            if nargs == 0 {
                let err = Error::from_lua_conversion("missing argument", "userdata", None);
                try_self_arg!(Err(err));
            }
            let state = rawlua.state();
            let self_index = ffi::lua_absindex(state, -nargs);
            let args = A::from_stack_args(nargs - 1, 2, Some(&name), rawlua);
            let call: unsafe fn(*mut c_void, &Lua, &mut T, A) -> Result<R> =
                std::mem::transmute(fn_ptr);
            let ptr = (&mut **owner as *mut dyn Any).cast::<c_void>();

            let storage = try_self_arg!(Self::method_storage(rawlua, self_index, target_type));
            try_self_arg!((*storage).try_borrow_scoped_mut(|ud| {
                call(ptr, rawlua.lua(), ud, args?)?.push_into_stack_multi(rawlua)
            }))
        })
    }

    #[cfg(not(any(debug_assertions, target_family = "wasm")))]
    fn box_method_mut_impl<M, A, R>(&self, name: &str, method: M) -> Callback
    where
        M: FnMut(&Lua, &mut T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        macro_rules! try_self_arg {
            ($res:expr) => {
                $res.map_err(|err| Error::bad_self_argument(&name, err))?
            };
        }

        let method = RefCell::new(method);
        let target_type = self.r#type;
        crate::types::callback(move |rawlua, nargs| unsafe {
            let mut method = method
                .try_borrow_mut()
                .map_err(|_| Error::RecursiveMutCallback)?;
            if nargs == 0 {
                let err = Error::from_lua_conversion("missing argument", "userdata", None);
                try_self_arg!(Err(err));
            }
            let state = rawlua.state();
            let self_index = ffi::lua_absindex(state, -nargs);
            let args = A::from_stack_args(nargs - 1, 2, Some(&name), rawlua);

            if let Some(storage) = fast_self::<T>(rawlua, state, self_index, target_type.type_id())
            {
                let Some(_borrow) = (*storage).borrow_exclusive() else {
                    return Err(Error::bad_self_argument(
                        &name,
                        Error::UserDataBorrowMutError,
                    ));
                };
                return method(rawlua.lua(), &mut *(*storage).as_ptr(), args?)?
                    .push_into_stack_multi(rawlua);
            }
            match target_type {
                #[rustfmt::skip]
                UserDataType::Shared(type_hints) => {
                    let type_id = try_self_arg!(rawlua.get_userdata_type_id::<T>(state, self_index));
                    try_self_arg!(borrow_userdata_scoped_mut(state, self_index, type_id, type_hints, |ud| {
                        method(rawlua.lua(), ud, args?)?.push_into_stack_multi(rawlua)
                    }))
                }
            }
        })
    }

    fn box_function<F, A, R>(&self, name: &str, function: F) -> Callback
    where
        F: Fn(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<F, A, R>(ptr: *const c_void, lua: &Lua, args: A) -> Result<R>
            where
                F: Fn(&Lua, A) -> Result<R>,
            {
                (&*(ptr as *const F))(lua, args)
            }
            let owner: Box<dyn Any + Send> = Box::new(function);
            let fn_ptr = unsafe {
                std::mem::transmute::<unsafe fn(*const c_void, &Lua, A) -> Result<R>, unsafe fn()>(
                    call::<F, A, R>,
                )
            };
            self.box_function_erased::<A, R>(name, owner, fn_ptr)
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.box_function_impl(name, function)
        }
    }

    #[cfg(any(debug_assertions, target_family = "wasm"))]
    fn box_function_erased<A, R>(
        &self,
        name: &str,
        owner: Box<dyn Any + Send>,
        fn_ptr: unsafe fn(),
    ) -> Callback
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        crate::types::callback(move |lua, nargs| unsafe {
            let args = A::from_stack_args(nargs, 1, Some(&name), lua)?;
            let call: unsafe fn(*const c_void, &Lua, A) -> Result<R> = std::mem::transmute(fn_ptr);
            let ptr = (&*owner as *const dyn Any).cast::<c_void>();
            call(ptr, lua.lua(), args)?.push_into_stack_multi(lua)
        })
    }

    #[cfg(not(any(debug_assertions, target_family = "wasm")))]
    fn box_function_impl<F, A, R>(&self, name: &str, function: F) -> Callback
    where
        F: Fn(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        crate::types::callback(move |lua, nargs| unsafe {
            let args = A::from_stack_args(nargs, 1, Some(&name), lua)?;
            function(lua.lua(), args)?.push_into_stack_multi(lua)
        })
    }

    fn box_function_mut<F, A, R>(&self, name: &str, function: F) -> Callback
    where
        F: FnMut(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<F, A, R>(ptr: *mut c_void, lua: &Lua, args: A) -> Result<R>
            where
                F: FnMut(&Lua, A) -> Result<R>,
            {
                (&mut *(ptr as *mut F))(lua, args)
            }
            let owner: Box<dyn Any + Send> = Box::new(function);
            let fn_ptr = unsafe {
                std::mem::transmute::<unsafe fn(*mut c_void, &Lua, A) -> Result<R>, unsafe fn()>(
                    call::<F, A, R>,
                )
            };
            self.box_function_mut_erased::<A, R>(name, owner, fn_ptr)
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.box_function_mut_impl(name, function)
        }
    }

    #[cfg(any(debug_assertions, target_family = "wasm"))]
    fn box_function_mut_erased<A, R>(
        &self,
        name: &str,
        owner: Box<dyn Any + Send>,
        fn_ptr: unsafe fn(),
    ) -> Callback
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        let owner = RefCell::new(owner);
        crate::types::callback(move |lua, nargs| unsafe {
            let mut owner = owner
                .try_borrow_mut()
                .map_err(|_| Error::RecursiveMutCallback)?;
            let args = A::from_stack_args(nargs, 1, Some(&name), lua)?;
            let call: unsafe fn(*mut c_void, &Lua, A) -> Result<R> = std::mem::transmute(fn_ptr);
            let ptr = (&mut **owner as *mut dyn Any).cast::<c_void>();
            call(ptr, lua.lua(), args)?.push_into_stack_multi(lua)
        })
    }

    #[cfg(not(any(debug_assertions, target_family = "wasm")))]
    fn box_function_mut_impl<F, A, R>(&self, name: &str, function: F) -> Callback
    where
        F: FnMut(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = get_function_name::<T>(name);
        let function = RefCell::new(function);
        crate::types::callback(move |lua, nargs| unsafe {
            let function = &mut *function
                .try_borrow_mut()
                .map_err(|_| Error::RecursiveMutCallback)?;
            let args = A::from_stack_args(nargs, 1, Some(&name), lua)?;
            function(lua.lua(), args)?.push_into_stack_multi(lua)
        })
    }

    pub(crate) fn check_meta_field(lua: &Lua, name: &str, value: impl IntoLua) -> Result<Value> {
        let value = value.into_lua(lua)?;
        if name == MetaMethod::Index || name == MetaMethod::NewIndex {
            match value {
                Value::Nil | Value::Table(_) | Value::Function(_) => {}
                _ => {
                    return Err(Error::MetaMethodTypeError {
                        method: name.to_string(),
                        type_name: value.type_name(),
                        message: Some("expected nil, table or function".to_string()),
                    })
                }
            }
        }
        value.into_lua(lua)
    }

    #[inline(always)]
    pub(crate) fn into_raw(self) -> RawUserDataRegistry {
        self.raw
    }
}

fn get_function_name<T>(name: &str) -> StdString {
    format!("{}.{name}", short_type_name::<T>())
}

impl<T> UserDataFields<T> for UserDataRegistry<T> {
    fn add_field<V>(&mut self, name: impl ToString, value: V)
    where
        V: IntoLua + 'static,
    {
        let name = name.to_string();
        self.raw.fields.push((name, value.into_lua(self.lua.lua())));
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &T) -> Result<R> + MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        let name = name.to_string();
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<M, T, R>(ptr: *const c_void, lua: &Lua, this: *const c_void) -> Result<R>
            where
                M: Fn(&Lua, &T) -> Result<R>,
            {
                (&*(ptr as *const M))(lua, &*(this as *const T))
            }
            let field = ErasedFieldMethod {
                name: get_function_name::<T>(&name),
                owner: Box::new(method),
                call: call::<M, T, R> as unsafe fn(*const c_void, &Lua, *const c_void) -> Result<R>,
            };
            self.raw
                .field_getters
                .push((name, Accessor::new(field, method_get_erased::<T, R>)));
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            let field = FieldMethod {
                name: get_function_name::<T>(&name),
                method,
            };
            self.raw
                .field_getters
                .push((name, Accessor::new(field, method_get::<T, M, R>)));
        }
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> Result<()> + MaybeSend + 'static,
        A: FromLua + 'static,
    {
        let name = name.to_string();
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<M, T, A>(
                ptr: *mut c_void,
                lua: &Lua,
                this: *mut c_void,
                value: A,
            ) -> Result<()>
            where
                M: FnMut(&Lua, &mut T, A) -> Result<()>,
            {
                (&mut *(ptr as *mut M))(lua, &mut *(this as *mut T), value)
            }
            let field = ErasedFieldMethodMut {
                name: get_function_name::<T>(&name),
                owner: RefCell::new(Box::new(method)),
                call: call::<M, T, A> as unsafe fn(*mut c_void, &Lua, *mut c_void, A) -> Result<()>,
            };
            self.raw
                .field_setters
                .push((name, Accessor::new(field, method_set_erased::<T, A>)));
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            let field = FieldMethod {
                name: get_function_name::<T>(&name),
                method: RefCell::new(method),
            };
            self.raw
                .field_setters
                .push((name, Accessor::new(field, method_set::<T, M, A>)));
        }
    }

    fn add_field_function_get<F, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, AnyUserData) -> Result<R> + MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        let name = name.to_string();
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<F, R>(ptr: *const c_void, lua: &Lua, ud: AnyUserData) -> Result<R>
            where
                F: Fn(&Lua, AnyUserData) -> Result<R>,
            {
                (&*(ptr as *const F))(lua, ud)
            }
            let field = ErasedFieldMethod {
                name: get_function_name::<T>(&name),
                owner: Box::new(function),
                call: call::<F, R> as unsafe fn(*const c_void, &Lua, AnyUserData) -> Result<R>,
            };
            self.raw
                .field_getters
                .push((name, Accessor::new(field, function_get_erased::<R>)));
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            let field = FieldMethod {
                name: get_function_name::<T>(&name),
                method: function,
            };
            self.raw
                .field_getters
                .push((name, Accessor::new(field, function_get::<F, R>)));
        }
    }

    fn add_field_function_set<F, A>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, AnyUserData, A) -> Result<()> + MaybeSend + 'static,
        A: FromLua + 'static,
    {
        let name = name.to_string();
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            unsafe fn call<F, A>(
                ptr: *mut c_void,
                lua: &Lua,
                ud: AnyUserData,
                value: A,
            ) -> Result<()>
            where
                F: FnMut(&Lua, AnyUserData, A) -> Result<()>,
            {
                (&mut *(ptr as *mut F))(lua, ud, value)
            }
            let field = ErasedFieldMethodMut {
                name: get_function_name::<T>(&name),
                owner: RefCell::new(Box::new(function)),
                call: call::<F, A> as unsafe fn(*mut c_void, &Lua, AnyUserData, A) -> Result<()>,
            };
            self.raw
                .field_setters
                .push((name, Accessor::new(field, function_set_erased::<A>)));
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            let field = FieldMethod {
                name: get_function_name::<T>(&name),
                method: RefCell::new(function),
            };
            self.raw
                .field_setters
                .push((name, Accessor::new(field, function_set::<F, A>)));
        }
    }

    fn add_meta_field<V>(&mut self, name: impl ToString, value: V)
    where
        V: IntoLua + 'static,
    {
        let lua = self.lua.lua();
        let name = name.to_string();
        let field = Self::check_meta_field(lua, &name, value).and_then(|v| v.into_lua(lua));
        self.raw.meta_fields.push((name, field));
    }

    fn add_meta_field_with<F, R>(&mut self, name: impl ToString, f: F)
    where
        F: FnOnce(&Lua) -> Result<R> + 'static,
        R: IntoLua,
    {
        let lua = self.lua.lua();
        let name = name.to_string();
        let field = f(lua)
            .and_then(|v| Self::check_meta_field(lua, &name, v).and_then(|v| v.into_lua(lua)));
        self.raw.meta_fields.push((name, field));
    }
}

impl<T> UserDataMethods<T> for UserDataRegistry<T> {
    fn add_method<M, A, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_method(&name, method);
        self.raw.methods.push((name, callback));
    }

    fn add_method_fast_lookup<U, F, M>(&mut self, name: impl ToString, fast: F, fallback: M)
    where
        U: 'static,
        F: Fn(&Lua, &T, &U, &mut StackLookup<'_>) -> Result<bool> + MaybeSend + 'static,
        M: Fn(&Lua, &T, Value) -> Result<Value> + MaybeSend + 'static,
    {
        let name_str = name.to_string();
        let full_name = get_function_name::<T>(&name_str);
        let target_type = self.r#type;
        let fast_self_type = target_type.type_id();
        let arg_type = Some(TypeId::of::<U>());
        let callback = crate::types::callback(move |rawlua, nargs| unsafe {
            if nargs == 0 {
                let err = Error::from_lua_conversion("missing argument", "userdata", None);
                return Err(Error::bad_self_argument(&full_name, err));
            }
            let state = rawlua.state();
            let self_index = ffi::lua_absindex(state, -nargs);
            let self_storage =
                if let Some(storage) = fast_self::<T>(rawlua, state, self_index, fast_self_type) {
                    storage
                } else {
                    let UserDataType::Shared(hints) = target_type;
                    let type_id = rawlua
                        .get_userdata_type_id::<T>(state, self_index)
                        .map_err(|err| Error::bad_self_argument(&full_name, err))?;
                    if type_id != Some(hints.type_id()) {
                        return Err(Error::bad_self_argument(
                            &full_name,
                            Error::UserDataTypeMismatch,
                        ));
                    }
                    crate::util::get_userdata::<UserDataStorage<T>>(state, self_index)
                };
            let Some(_self_borrow) = (*self_storage).borrow_shared() else {
                return Err(Error::bad_self_argument(
                    &full_name,
                    Error::UserDataBorrowError,
                ));
            };
            let this = &*(*self_storage).as_ptr();
            if nargs >= 2 {
                let arg_val = asterune_luau_vm::api::index2addr(state, self_index + 1);
                if (*arg_val).tt == asterune_luau_vm::value::T_USERDATA {
                    let arg_u = (*arg_val).u();
                    let arg_class = (*arg_u).class;
                    if !arg_class.is_null() && (*arg_class).type_id == arg_type {
                        let arg_storage = &*((*arg_u).data() as *const UserDataStorage<U>);
                        if let Some(_arg_borrow) = arg_storage.borrow_shared() {
                            let mut lookup = StackLookup {
                                rawlua,
                                pushed: false,
                            };
                            if fast(rawlua.lua(), this, &*arg_storage.as_ptr(), &mut lookup)?
                                && lookup.pushed
                            {
                                return Ok(1);
                            }
                        }
                    }
                }
            }
            let arg = Value::from_stack_args(nargs - 1, 2, Some(&full_name), rawlua)?;
            fallback(rawlua.lua(), this, arg)?.push_into_stack_multi(rawlua)
        });
        self.raw.methods.push((name_str, callback));
    }

    fn add_method_mut<M, A, R>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_method_mut(&name, method);
        self.raw.methods.push((name, callback));
    }

    fn add_function<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_function(&name, function);
        self.raw.methods.push((name, callback));
    }

    fn add_function_mut<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_function_mut(&name, function);
        self.raw.methods.push((name, callback));
    }

    fn add_meta_method<M, A, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_method(&name, method);
        self.raw.meta_methods.push((name, callback));
    }

    fn add_meta_method_mut<M, A, R>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_method_mut(&name, method);
        self.raw.meta_methods.push((name, callback));
    }

    fn add_meta_function<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_function(&name, function);
        self.raw.meta_methods.push((name, callback));
    }

    fn add_meta_function_mut<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, A) -> Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let callback = self.box_function_mut(&name, function);
        self.raw.meta_methods.push((name, callback));
    }
}

macro_rules! lua_userdata_impl {
    ($type:ty) => {
        impl<T: UserData + 'static> UserData for $type {
            fn register(registry: &mut UserDataRegistry<Self>) {
                let mut orig_registry = UserDataRegistry::new(registry.lua.lua());
                T::register(&mut orig_registry);

                (registry.raw.fields).extend(orig_registry.raw.fields);
                (registry.raw.field_getters).extend(orig_registry.raw.field_getters);
                (registry.raw.field_setters).extend(orig_registry.raw.field_setters);
                (registry.raw.meta_fields).extend(orig_registry.raw.meta_fields);
                (registry.raw.methods).extend(orig_registry.raw.methods);
                (registry.raw.meta_methods).extend(orig_registry.raw.meta_methods);
            }
        }
    };
}

pub(crate) struct UserDataProxy<T>(pub(crate) PhantomData<T>);

lua_userdata_impl!(UserDataProxy<T>);
