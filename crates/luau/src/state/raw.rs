use std::any::TypeId;
use std::cell::{Cell, UnsafeCell};
use std::ffi::{CStr, CString};
use std::mem;
use std::os::raw::{c_char, c_int, c_void};
use std::panic::resume_unwind;
use std::ptr::{self, NonNull};
use std::result::Result as StdResult;
use std::sync::Arc;

use crate::chunk::ChunkMode;
use crate::error::{Error, Result};
use crate::function::Function;
use crate::memory::MemoryState;
use crate::state::util::{ref_stack_pop, run_host_boxed};
use crate::state::RegisteredType;
use crate::stdlib::StdLib;
use crate::string::String;
use crate::table::Table;
use crate::thread::Thread;
use crate::traits::IntoLua;
use crate::types::{
    AppDataRef, AppDataRefMut, Callback, CallbackUpvalue, DestructedUserdata, Integer,
    LightUserData, MaybeSend, ReentrantMutex, RegistryKey, ValueRef, XRc,
};
use crate::userdata::{
    init_userdata_metatable, Accessor, AnyUserData, MetaMethod, RawUserDataRegistry, UserData,
    UserDataRegistry, UserDataStorage,
};
use crate::util::{
    assert_stack, check_stack, get_destructed_userdata_metatable, get_internal_userdata,
    get_main_state, get_metatable_ptr, init_error_registry, init_internal_metatable, pop_error,
    push_internal_userdata, push_string, push_table, rawset_field, safe_pcall, safe_xpcall,
    short_type_name, StackGuard, WrappedFailure,
};
use crate::value::{Nil, Value};
use asterune_luau_vm::object::HostClass;

use super::extra::ExtraData;
use super::{Lua, LuaOptions};

#[doc(hidden)]
pub struct RawLua {
    pub(super) state: Cell<*mut ffi::lua_State>,
    pub(super) main_state: Option<NonNull<ffi::lua_State>>,
    pub(super) extra: XRc<UnsafeCell<ExtraData>>,
}

impl Drop for RawLua {
    fn drop(&mut self) {
        unsafe {
            if !(*self.extra.get()).owned {
                return;
            }

            ffi::lua_close(self.main_state());
        }
    }
}

unsafe impl Send for RawLua {}

impl RawLua {
    #[inline(always)]
    pub(crate) fn lua(&self) -> &Lua {
        unsafe { (*self.extra.get()).lua() }
    }

    #[inline(always)]
    pub(crate) fn self_ptr(&self) -> *const ReentrantMutex<RawLua> {
        unsafe { XRc::as_ptr(&(*self.extra.get()).lua().raw) }
    }

    #[inline(always)]
    pub fn state(&self) -> *mut ffi::lua_State {
        self.state.get()
    }

    #[inline(always)]
    pub(crate) fn main_state(&self) -> *mut ffi::lua_State {
        self.main_state
            .map(|state| state.as_ptr())
            .unwrap_or_else(|| self.state())
    }

    #[inline(always)]
    pub(crate) fn ref_thread(&self) -> *mut ffi::lua_State {
        unsafe { (*self.extra.get()).ref_thread }
    }

    pub(super) unsafe fn new(libs: StdLib, options: LuaOptions) -> XRc<ReentrantMutex<Self>> {
        let state = asterune_luau_vm::state::newstate().expect("Failed to create a Lua VM");

        ffi::luaL_requiref(state, cstr!("_G"), ffi::luaopen_base, 1);
        ffi::lua_pop(state, 1);

        let rawlua = Self::init_from_ptr(state, true);
        let extra = rawlua.lock().extra.get();

        mlua_expect!(
            load_std_libs(state, libs),
            "Error during loading standard libraries"
        );
        (*extra).libs |= libs;

        if !options.catch_rust_panics {
            mlua_expect!(
                (|| -> Result<()> {
                    let _sg = StackGuard::new(state);

                    ffi::lua_pushvalue(state, ffi::LUA_GLOBALSINDEX);

                    ffi::lua_pushcfunction(state, safe_pcall);
                    rawset_field(state, -2, "pcall")?;

                    ffi::lua_pushcfunction(state, safe_xpcall);
                    rawset_field(state, -2, "xpcall")?;

                    Ok(())
                })(),
                "Error during applying option `catch_rust_panics`"
            )
        }

        rawlua
    }

    pub(super) unsafe fn init_from_ptr(
        state: *mut ffi::lua_State,
        owned: bool,
    ) -> XRc<ReentrantMutex<Self>> {
        assert!(!state.is_null(), "Lua state is NULL");
        if let Some(lua) = Self::try_from_ptr(state) {
            return lua;
        }

        let main_state = get_main_state(state).unwrap_or(state);
        let main_state_top = ffi::lua_gettop(main_state);

        mlua_expect!(
            (|state| {
                init_error_registry(state)?;

                init_internal_metatable::<XRc<UnsafeCell<ExtraData>>>(state, None)?;
                init_internal_metatable::<Callback>(state, None)?;
                init_internal_metatable::<CallbackUpvalue>(state, None)?;

                Ok::<_, Error>(())
            })(main_state),
            "Error during Lua initialization",
        );

        let extra = ExtraData::init(main_state, owned);

        get_destructed_userdata_metatable(main_state);
        let destructed_mt_ptr = ffi::lua_topointer(main_state, -1);
        let destructed_ud_typeid = TypeId::of::<DestructedUserdata>();
        (*extra.get())
            .registered_userdata_mt
            .insert(destructed_mt_ptr, Some(destructed_ud_typeid));
        ffi::lua_pop(main_state, 1);

        mlua_debug_assert!(
            ffi::lua_gettop(main_state) == main_state_top,
            "stack leak during creation"
        );
        assert_stack(main_state, ffi::LUA_MINSTACK);

        #[allow(clippy::arc_with_non_send_sync)]
        let rawlua = XRc::new(ReentrantMutex::new(RawLua {
            state: Cell::new(state),
            main_state: get_main_state(state).and_then(NonNull::new),
            extra: XRc::clone(&extra),
        }));
        (*extra.get()).set_lua(&rawlua);

        rawlua
    }

    unsafe fn try_from_ptr(state: *mut ffi::lua_State) -> Option<XRc<ReentrantMutex<Self>>> {
        match ExtraData::get(state) {
            extra if extra.is_null() => None,
            extra => Some(XRc::clone(&(*extra).lua().raw)),
        }
    }

    #[inline(always)]
    pub(super) fn mark_safe(&self) {
        unsafe { (*self.extra.get()).safe = true };
    }

    pub(super) unsafe fn load_std_libs(&self, libs: StdLib) -> Result<()> {
        let res = load_std_libs(self.main_state(), libs);

        unsafe { (*self.extra.get()).libs |= libs };

        res
    }

    #[inline]
    pub(crate) fn try_set_app_data<T: MaybeSend + 'static>(
        &self,
        data: T,
    ) -> StdResult<Option<T>, T> {
        let extra = unsafe { &*self.extra.get() };
        extra.app_data.try_insert(data)
    }

    #[track_caller]
    #[inline]
    pub(crate) fn app_data_ref_unguarded<T: 'static>(&self) -> Option<AppDataRef<'_, T>> {
        let extra = unsafe { &*self.extra.get() };
        extra.app_data.borrow(None)
    }

    #[track_caller]
    #[inline]
    pub(crate) fn app_data_mut_unguarded<T: 'static>(&self) -> Option<AppDataRefMut<'_, T>> {
        let extra = unsafe { &*self.extra.get() };
        extra.app_data.borrow_mut(None)
    }

    #[inline]
    pub(crate) fn owns_registry_value(&self, key: &RegistryKey) -> bool {
        let registry_unref_list = unsafe { &(*self.extra.get()).registry_unref_list };
        Arc::ptr_eq(&key.unref_list, registry_unref_list)
    }

    pub(crate) fn load_chunk(
        &self,
        name: Option<&CStr>,
        env: Option<&Table>,
        mode: ChunkMode,
        source: &[u8],
    ) -> Result<Function> {
        let state = self.state();
        unsafe {
            let _sg = StackGuard::new(state);
            check_stack(state, 3)?;

            let name = name.map(CStr::as_ptr).unwrap_or(ptr::null());
            let mode = match mode {
                ChunkMode::Binary => cstr!("b"),
                ChunkMode::Text => cstr!("t"),
            };
            let status = if self.unlikely_memory_error() {
                self.load_chunk_inner(state, name, env, mode, source)
            } else {
                protect_lua!(state, 0, 1, |state| {
                    self.load_chunk_inner(state, name, env, mode, source)
                })?
            };
            match status {
                ffi::LUA_OK => Ok(Function(self.pop_ref())),
                err => Err(pop_error(state, err)),
            }
        }
    }

    pub(crate) unsafe fn load_chunk_inner(
        &self,
        state: *mut ffi::lua_State,
        name: *const c_char,
        env: Option<&Table>,
        mode: *const c_char,
        source: &[u8],
    ) -> c_int {
        ffi::luaL_loadbufferenv(
            state,
            source.as_ptr() as *const c_char,
            source.len(),
            name,
            mode,
            match env {
                Some(env) => {
                    self.push_ref(&env.0);
                    -1
                }
                _ => 0,
            },
        )
    }

    pub(crate) unsafe fn create_string(&self, s: impl AsRef<[u8]>) -> Result<String> {
        let state = self.state();
        if self.unlikely_memory_error() {
            push_string(state, s.as_ref(), false)?;
            return Ok(String(self.pop_ref()));
        }

        let _sg = StackGuard::new(state);
        check_stack(state, 3)?;
        push_string(state, s.as_ref(), true)?;
        Ok(String(self.pop_ref()))
    }

    pub(crate) unsafe fn create_table_with_capacity(
        &self,
        narr: usize,
        nrec: usize,
    ) -> Result<Table> {
        let state = self.state();
        if self.unlikely_memory_error() {
            push_table(state, narr, nrec, false)?;
            return Ok(Table(self.pop_ref()));
        }

        let _sg = StackGuard::new(state);
        check_stack(state, 3)?;
        push_table(state, narr, nrec, true)?;
        Ok(Table(self.pop_ref()))
    }

    pub(crate) unsafe fn create_sequence_from<T, I>(&self, iter: I) -> Result<Table>
    where
        T: IntoLua,
        I: IntoIterator<Item = T>,
    {
        let state = self.state();
        let _sg = StackGuard::new(state);
        check_stack(state, 5)?;

        let iter = iter.into_iter();
        let lower_bound = iter.size_hint().0;
        let protect = !self.unlikely_memory_error();
        push_table(state, lower_bound, 0, protect)?;
        for (i, v) in iter.enumerate() {
            self.push(v)?;
            if protect {
                protect_lua!(state, 2, 1, |state| {
                    ffi::lua_rawseti(state, -2, (i + 1) as Integer);
                })?;
            } else {
                ffi::lua_rawseti(state, -2, (i + 1) as Integer);
            }
        }

        Ok(Table(self.pop_ref()))
    }

    pub(crate) unsafe fn create_thread(&self, func: &Function) -> Result<Thread> {
        let state = self.state();
        let _sg = StackGuard::new(state);
        check_stack(state, 3)?;

        let thread_state = if self.unlikely_memory_error() {
            ffi::lua_newthread(state)
        } else {
            protect_lua!(state, 0, 1, |state| ffi::lua_newthread(state))?
        };
        let thread = Thread(self.pop_ref(), thread_state);
        ffi::lua_xpush(self.ref_thread(), thread_state, func.0.index);
        Ok(thread)
    }

    #[inline(always)]
    pub(crate) unsafe fn push(&self, value: impl IntoLua) -> Result<()> {
        value.push_into_stack(self)
    }

    pub(crate) unsafe fn push_value(&self, value: &Value) -> Result<()> {
        let state = self.state();
        match value {
            Value::Nil => ffi::lua_pushnil(state),
            Value::Boolean(b) => ffi::lua_pushboolean(state, *b as c_int),
            Value::LightUserData(ud) => ffi::lua_pushlightuserdata(state, ud.0),
            Value::Integer(i) => ffi::lua_pushinteger(state, *i),
            Value::Number(n) => ffi::lua_pushnumber(state, *n),
            Value::Vector(v) => {
                ffi::lua_pushvector(state, v.x(), v.y(), v.z());
            }
            Value::String(s) => self.push_ref(&s.0),
            Value::Table(t) => self.push_ref(&t.0),
            Value::Function(f) => self.push_ref(&f.0),
            Value::Thread(t) => self.push_ref(&t.0),
            Value::UserData(ud) => self.push_ref(&ud.0),
            Value::Buffer(buf) => self.push_ref(&buf.0),
            Value::Error(err) => {
                let protect = !self.unlikely_memory_error();
                push_internal_userdata(state, WrappedFailure::Error(*err.clone()), protect)?;
            }
            Value::Other(vref) => self.push_ref(vref),
        }
        Ok(())
    }

    pub(crate) unsafe fn pop_value(&self) -> Value {
        let value = self.stack_value(-1, None);
        ffi::lua_pop(self.state(), 1);
        value
    }

    pub(crate) unsafe fn stack_value(&self, idx: c_int, type_hint: Option<c_int>) -> Value {
        let state = self.state();
        match type_hint.unwrap_or_else(|| ffi::lua_type(state, idx)) {
            ffi::LUA_TNIL => Nil,

            ffi::LUA_TBOOLEAN => Value::Boolean(ffi::lua_toboolean(state, idx) != 0),

            ffi::LUA_TLIGHTUSERDATA => {
                Value::LightUserData(LightUserData(ffi::lua_touserdata(state, idx)))
            }

            ffi::LUA_TNUMBER => {
                use crate::types::Number;

                let n = ffi::lua_tonumber(state, idx);
                match num_traits::cast(n) {
                    Some(i) if (n - (i as Number)).abs() < Number::EPSILON => Value::Integer(i),
                    _ => Value::Number(n),
                }
            }

            ffi::LUA_TVECTOR => {
                let v = ffi::lua_tovector(state, idx);
                mlua_debug_assert!(!v.is_null(), "vector is null");
                Value::Vector(crate::Vector::new(*v, *v.add(1), *v.add(2)))
            }

            ffi::LUA_TSTRING => Value::String(String(self.keep_stack_value(idx))),

            ffi::LUA_TTABLE => Value::Table(Table(self.keep_stack_value(idx))),

            ffi::LUA_TFUNCTION => Value::Function(Function(self.keep_stack_value(idx))),

            ffi::LUA_TUSERDATA => {
                let failure_mt_ptr = (*self.extra.get()).wrapped_failure_mt_ptr;
                match get_internal_userdata::<WrappedFailure>(state, idx, failure_mt_ptr).as_mut() {
                    Some(WrappedFailure::Error(err)) => Value::Error(Box::new(err.clone())),
                    Some(WrappedFailure::Panic(panic)) => {
                        if let Some(panic) = panic.take() {
                            resume_unwind(panic);
                        }
                        Value::Nil
                    }
                    _ => Value::UserData(AnyUserData(self.keep_stack_value(idx))),
                }
            }

            ffi::LUA_TTHREAD => {
                ffi::lua_xpush(state, self.ref_thread(), idx);
                let thread_state = ffi::lua_tothread(self.ref_thread(), -1);
                Value::Thread(Thread(self.pop_ref_thread(), thread_state))
            }

            ffi::LUA_TBUFFER => Value::Buffer(crate::Buffer(self.keep_stack_value(idx))),

            _ => Value::Other(self.keep_stack_value(idx)),
        }
    }

    #[inline]
    pub(crate) fn push_ref(&self, vref: &ValueRef) {
        assert!(
            self.self_ptr() == vref.lua.ptr(),
            "Lua instance passed Value created from a different main Lua state"
        );
        unsafe {
            let state = self.state();
            *(*state).top = *self.ref_slot(vref.index);
            (*state).top = (*state).top.add(1);
        }
    }

    #[inline(always)]
    unsafe fn ref_slot(&self, index: c_int) -> *mut asterune_luau_vm::value::Value {
        (*self.ref_thread()).base.add(index as usize - 1)
    }

    #[inline]
    unsafe fn keep_value(&self, value: asterune_luau_vm::value::Value) -> ValueRef {
        let extra = self.extra.get();
        if let Some(free) = (*extra).ref_free.pop() {
            *self.ref_slot(free) = value;
            return ValueRef::new(self, free);
        }
        asterune_luau_vm::api::push(self.ref_thread(), value);
        ValueRef::new(self, ref_stack_pop(extra))
    }

    #[inline]
    pub(crate) unsafe fn keep_stack_value(&self, idx: c_int) -> ValueRef {
        self.keep_value(*asterune_luau_vm::api::index2addr(self.state(), idx))
    }

    #[inline]
    pub(crate) unsafe fn pop_ref(&self) -> ValueRef {
        let state = self.state();
        (*state).top = (*state).top.sub(1);
        self.keep_value(*(*state).top)
    }

    #[inline]
    pub(crate) unsafe fn pop_ref_thread(&self) -> ValueRef {
        let index = ref_stack_pop(self.extra.get());
        ValueRef::new(self, index)
    }

    #[inline]
    pub(crate) unsafe fn clone_ref(&self, vref: &ValueRef) -> ValueRef {
        self.keep_value(*self.ref_slot(vref.index))
    }

    #[inline]
    pub(crate) unsafe fn drop_ref(&self, vref: &ValueRef) {
        mlua_debug_assert!(
            ffi::lua_gettop(self.ref_thread()) >= vref.index,
            "GC finalizer is not allowed in ref_thread"
        );
        *self.ref_slot(vref.index) = asterune_luau_vm::value::Value::NIL;
        (*self.extra.get()).ref_free.push(vref.index);
    }

    #[inline]
    pub(crate) unsafe fn push_error_traceback(&self) {
        let state = self.state();
        ffi::lua_xpush(self.ref_thread(), state, ExtraData::ERROR_TRACEBACK_IDX);
    }

    #[inline]
    pub(crate) unsafe fn unlikely_memory_error(&self) -> bool {
        match MemoryState::get(self.state()) {
            mem_state if !mem_state.is_null() => (*mem_state).memory_limit() == 0,
            _ => (*self.extra.get()).skip_memory_check,
        }
    }

    pub(crate) unsafe fn make_userdata<T>(&self, data: UserDataStorage<T>) -> Result<AnyUserData>
    where
        T: UserData + 'static,
    {
        self.push_userdata::<T>(data)?;
        Ok(AnyUserData(self.pop_ref()))
    }

    #[inline]
    pub(crate) unsafe fn push_userdata<T>(&self, data: UserDataStorage<T>) -> Result<()>
    where
        T: UserData + 'static,
    {
        let entry = match (*self.extra.get())
            .registered_userdata_t
            .get(&TypeId::of::<T>())
        {
            Some(entry) => *entry,
            None => {
                let mut registry = UserDataRegistry::new(self.lua());
                T::register(&mut registry);
                self.create_userdata_metatable(registry.into_raw())?
            }
        };
        self.push_userdata_with(data, entry)
    }

    pub(crate) unsafe fn make_any_userdata<T>(
        &self,
        data: UserDataStorage<T>,
    ) -> Result<AnyUserData>
    where
        T: 'static,
    {
        let entry = match (*self.extra.get())
            .registered_userdata_t
            .get(&TypeId::of::<T>())
        {
            Some(entry) => *entry,
            None => {
                let registry = match (*self.extra.get())
                    .pending_userdata_reg
                    .remove(&TypeId::of::<T>())
                {
                    Some(registry) => registry,
                    None => UserDataRegistry::<T>::new(self.lua()).into_raw(),
                };
                self.create_userdata_metatable(registry)?
            }
        };
        self.push_userdata_with(data, entry)?;
        Ok(AnyUserData(self.pop_ref()))
    }

    #[inline]
    unsafe fn push_userdata_with<T>(
        &self,
        data: UserDataStorage<T>,
        entry: RegisteredType,
    ) -> Result<()> {
        const {
            assert!(
                mem::align_of::<UserDataStorage<T>>() <= 16,
                "userdata values are at most 16-byte aligned"
            );
        }
        unsafe fn collect<T>(_l: *mut ffi::lua_State, data: *mut c_void) {
            ptr::drop_in_place(data as *mut UserDataStorage<T>);
        }
        let state = self.state();
        check_stack(state, 3)?;
        let size = mem::size_of::<UserDataStorage<T>>();
        let p = match asterune_luau_vm::api::newuserdatadtor(state, size, collect::<T>) {
            Ok(p) => p,
            Err(status) => return Err(pop_error(state, status as c_int)),
        };
        ptr::write(p as *mut UserDataStorage<T>, data);
        let u = (*(*state).top.sub(1)).u();
        (*u).metatable = entry.metatable;
        (*u).class = entry.class;
        Ok(())
    }

    pub(crate) unsafe fn create_userdata_metatable(
        &self,
        registry: RawUserDataRegistry,
    ) -> Result<RegisteredType> {
        let state = self.state();
        let _sg = StackGuard::new(state);
        let type_id = registry.type_id;

        let class = self.push_userdata_metatable(registry)?;

        let mt_ptr = ffi::lua_topointer(state, -1);
        let metatable = (*(*state).top.sub(1)).h();
        let id = protect_lua!(state, 1, 0, |state| {
            ffi::luaL_ref(state, ffi::LUA_REGISTRYINDEX)
        })?;
        let entry = RegisteredType {
            id,
            metatable,
            class,
        };

        if let Some(type_id) = type_id {
            (*self.extra.get())
                .registered_userdata_t
                .insert(type_id, entry);
        }
        self.register_userdata_metatable(mt_ptr, type_id);

        Ok(entry)
    }

    pub(crate) unsafe fn push_userdata_metatable(
        &self,
        registry: RawUserDataRegistry,
    ) -> Result<*const HostClass> {
        let state = self.state();
        let mut stack_guard = StackGuard::new(state);
        check_stack(state, 16)?;
        let extra = self.extra.get();

        let metatable_nrec = registry.meta_methods.len() + registry.meta_fields.len();
        push_table(state, 0, metatable_nrec, true)?;
        for (k, m) in registry.meta_methods {
            self.push(self.create_callback(m)?)?;
            rawset_field(state, -2, MetaMethod::validate(&k)?)?;
        }
        let mut has_name = false;
        for (k, v) in registry.meta_fields {
            has_name = has_name || k == MetaMethod::Type;
            v?.push_into_stack(self)?;
            rawset_field(state, -2, MetaMethod::validate(&k)?)?;
        }
        if !has_name {
            let type_name = registry.type_name;
            push_string(state, type_name.as_bytes(), !self.unlikely_memory_error())?;
            rawset_field(state, -2, MetaMethod::Type.name())?;
        }
        let metatable_index = ffi::lua_absindex(state, -1);

        let has_plain_members = !registry.fields.is_empty() || !registry.methods.is_empty();

        push_table(
            state,
            0,
            registry.field_getters.len() + registry.fields.len(),
            true,
        )?;
        let getters = (*(*state).top.sub(1)).h();
        let getters_index = ffi::lua_absindex(state, -1);
        for (k, accessor) in registry.field_getters {
            self.push_accessor(accessor);
            rawset_field(state, getters_index, &k)?;
        }
        for (k, v) in registry.fields {
            v?.push_into_stack(self)?;
            rawset_field(state, getters_index, &k)?;
        }

        push_table(state, 0, registry.field_setters.len(), true)?;
        let setters = (*(*state).top.sub(1)).h();
        let setters_index = ffi::lua_absindex(state, -1);
        for (k, accessor) in registry.field_setters {
            self.push_accessor(accessor);
            rawset_field(state, setters_index, &k)?;
        }

        push_table(state, 0, registry.methods.len(), true)?;
        let methods = (*(*state).top.sub(1)).h();
        let methods_index = ffi::lua_absindex(state, -1);
        for (k, m) in registry.methods {
            self.push(self.create_callback(m)?)?;
            rawset_field(state, methods_index, &k)?;
        }

        let class = asterune_luau_vm::api::newhostclass(
            state,
            HostClass {
                getters,
                setters,
                methods,
                type_id: registry.type_id,
            },
        );
        let _ = extra;

        ffi::lua_pushcfunction(state, registry.destructor);
        rawset_field(state, metatable_index, "__gc")?;

        init_userdata_metatable(
            state,
            metatable_index,
            getters_index,
            setters_index,
            methods_index,
            has_plain_members,
        )?;

        ffi::lua_settop(state, metatable_index);
        stack_guard.keep(1);

        Ok(class)
    }

    unsafe fn push_accessor(&self, accessor: Accessor) {
        let extra = self.extra.get();
        let handle = Box::new(asterune_luau_vm::object::HostAccessor {
            f: accessor.f,
            data: accessor.data,
        });
        let p = &*handle as *const asterune_luau_vm::object::HostAccessor as *mut c_void;
        (*extra).host_accessors.push((handle, accessor.owner));
        asterune_luau_vm::api::pushlightuserdata(
            self.state(),
            p,
            asterune_luau_vm::object::HOST_ACCESSOR_TAG,
        );
    }

    #[inline(always)]
    pub(crate) unsafe fn register_userdata_metatable(
        &self,
        mt_ptr: *const c_void,
        type_id: Option<TypeId>,
    ) {
        (*self.extra.get())
            .registered_userdata_mt
            .insert(mt_ptr, type_id);
    }

    #[inline(always)]
    pub(crate) fn get_userdata_ref_type_id(&self, vref: &ValueRef) -> Result<Option<TypeId>> {
        unsafe { self.get_userdata_type_id_inner(self.ref_thread(), vref.index) }
    }

    pub(crate) unsafe fn get_userdata_type_id<T>(
        &self,
        state: *mut ffi::lua_State,
        idx: c_int,
    ) -> Result<Option<TypeId>> {
        match self.get_userdata_type_id_inner(state, idx) {
            Ok(type_id) => Ok(type_id),
            Err(Error::UserDataTypeMismatch) if ffi::lua_type(state, idx) != ffi::LUA_TUSERDATA => {
                let idx_type_name = CStr::from_ptr(ffi::luaL_typename(state, idx));
                let idx_type_name = idx_type_name.to_str().unwrap();
                let message = format!("expected userdata of type '{}'", short_type_name::<T>());
                Err(Error::from_lua_conversion(
                    idx_type_name,
                    "userdata",
                    message,
                ))
            }
            Err(err) => Err(err),
        }
    }

    #[inline(always)]
    unsafe fn get_userdata_type_id_inner(
        &self,
        state: *mut ffi::lua_State,
        idx: c_int,
    ) -> Result<Option<TypeId>> {
        let val = asterune_luau_vm::api::index2addr(state, idx);
        if (*val).tt == asterune_luau_vm::value::T_USERDATA {
            let class = (*(*val).u()).class;
            if !class.is_null() {
                return Ok((*class).type_id);
            }
        }
        let mt_ptr = get_metatable_ptr(state, idx);
        if mt_ptr.is_null() {
            return Err(Error::UserDataTypeMismatch);
        }

        let (last_mt, last_type_id) = (*self.extra.get()).last_checked_userdata_mt;
        if last_mt == mt_ptr {
            return Ok(last_type_id);
        }

        match (*self.extra.get()).registered_userdata_mt.get(&mt_ptr) {
            Some(&type_id) if type_id == Some(TypeId::of::<DestructedUserdata>()) => {
                Err(Error::UserDataDestructed)
            }
            Some(&type_id) => {
                (*self.extra.get()).last_checked_userdata_mt = (mt_ptr, type_id);
                Ok(type_id)
            }
            None => Err(Error::UserDataTypeMismatch),
        }
    }

    pub(crate) unsafe fn push_userdata_ref(&self, vref: &ValueRef) -> Result<Option<TypeId>> {
        let type_id = self.get_userdata_type_id_inner(self.ref_thread(), vref.index)?;
        self.push_ref(vref);
        Ok(type_id)
    }

    pub(crate) fn create_callback(&self, func: Callback) -> Result<Function> {
        unsafe fn call_callback(state: *mut ffi::lua_State) -> asterune_luau_vm::VResult<c_int> {
            let cl = asterune_luau_vm::state::curr_func(state);
            let upvalue = (*(*(*cl).upval(0)).u()).data() as *mut CallbackUpvalue;
            let nargs = ffi::lua_gettop(state);
            run_host_boxed(state, |rawlua| match (*upvalue).data {
                Some(ref func) => func(rawlua, nargs).into_result(),
                None => Err(Box::new(Error::CallbackDestructed)),
            })
        }

        let state = self.state();
        unsafe {
            let _sg = StackGuard::new(state);
            check_stack(state, 4)?;

            let func = Some(func);
            let extra = XRc::clone(&self.extra);
            let protect = !self.unlikely_memory_error();
            push_internal_userdata(state, CallbackUpvalue { data: func, extra }, protect)?;
            if let Err(status) =
                asterune_luau_vm::api::pushcclosurek(state, call_callback, "", 1, None)
            {
                return Err(pop_error(state, status as c_int));
            }

            Ok(Function(self.pop_ref()))
        }
    }
}

unsafe fn load_std_libs(state: *mut ffi::lua_State, libs: StdLib) -> Result<()> {
    #[inline(always)]
    pub unsafe fn requiref(
        state: *mut ffi::lua_State,
        modname: &str,
        openf: ffi::lua_CFunction,
        glb: c_int,
    ) -> Result<()> {
        let modname = mlua_expect!(CString::new(modname), "modname contains nil byte");
        protect_lua!(state, 0, 1, |state| {
            ffi::luaL_requiref(state, modname.as_ptr() as *const c_char, openf, glb)
        })
    }

    {
        if libs.contains(StdLib::COROUTINE) {
            requiref(state, ffi::LUA_COLIBNAME, ffi::luaopen_coroutine, 1)?;
            ffi::lua_pop(state, 1);
        }
    }

    if libs.contains(StdLib::TABLE) {
        requiref(state, ffi::LUA_TABLIBNAME, ffi::luaopen_table, 1)?;
        ffi::lua_pop(state, 1);
    }

    if libs.contains(StdLib::OS) {
        requiref(state, ffi::LUA_OSLIBNAME, ffi::luaopen_os, 1)?;
        ffi::lua_pop(state, 1);
    }

    if libs.contains(StdLib::STRING) {
        requiref(state, ffi::LUA_STRLIBNAME, ffi::luaopen_string, 1)?;
        ffi::lua_pop(state, 1);
    }

    {
        if libs.contains(StdLib::UTF8) {
            requiref(state, ffi::LUA_UTF8LIBNAME, ffi::luaopen_utf8, 1)?;
            ffi::lua_pop(state, 1);
        }
    }

    {
        if libs.contains(StdLib::BIT) {
            requiref(state, ffi::LUA_BITLIBNAME, ffi::luaopen_bit32, 1)?;
            ffi::lua_pop(state, 1);
        }
    }

    if libs.contains(StdLib::BUFFER) {
        requiref(state, ffi::LUA_BUFFERLIBNAME, ffi::luaopen_buffer, 1)?;
        ffi::lua_pop(state, 1);
    }

    if libs.contains(StdLib::VECTOR) {
        requiref(state, ffi::LUA_VECLIBNAME, ffi::luaopen_vector, 1)?;
        ffi::lua_pop(state, 1);
    }

    if libs.contains(StdLib::MATH) {
        requiref(state, ffi::LUA_MATHLIBNAME, ffi::luaopen_math, 1)?;
        ffi::lua_pop(state, 1);
    }

    if libs.contains(StdLib::DEBUG) {
        requiref(state, ffi::LUA_DBLIBNAME, ffi::luaopen_debug, 1)?;
        ffi::lua_pop(state, 1);
    }

    Ok(())
}
