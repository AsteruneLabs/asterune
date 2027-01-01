use mlua::{FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, UserDataFields, UserDataMethods};

use crate::api;
use crate::api::MemberKind;
use crate::phase;
use crate::scripting::instances::universal::InstanceHandle;

pub(crate) struct PhaseGate<'a, R>(&'a mut R);

impl<'a, R> PhaseGate<'a, R> {
    pub(crate) fn new(inner: &'a mut R) -> Self {
        Self(inner)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Access {
    Read,
    Write,
    Call,
}

impl Access {
    const fn verb(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "written",
            Self::Call => "called",
        }
    }

    const fn kind(self) -> MemberKind {
        match self {
            Self::Read | Self::Write => MemberKind::Property,
            Self::Call => MemberKind::Method,
        }
    }
}

fn gate_class<T: InstanceHandle>(this: &T) -> &'static str {
    let Ok(id) = this.handle_id() else {
        return "Instance";
    };
    this.handle_ctx()
        .world
        .borrow()
        .node(id)
        .map(|node| node.class.name())
        .unwrap_or("Instance")
}

pub(crate) fn check_phase(class: &str, name: &str, access: Access) -> mlua::Result<()> {
    if !phase::in_parallel() {
        return Ok(());
    }
    let safety = api::thread_safety(class, name, access.kind());
    let allowed = match access {
        Access::Write => safety.writable_in_parallel(),
        Access::Read | Access::Call => safety.readable_in_parallel(),
    };
    if allowed {
        return Ok(());
    }
    Err(mlua::Error::runtime(format!(
        "{class}.{name} cannot be {} in the parallel phase: {}. Call task.synchronize() first, \
         or use task.defer or ExecutionGroup:Message.",
        access.verb(),
        safety.refusal()
    )))
}

#[inline(always)]
fn check_instance_phase<T: InstanceHandle>(
    this: &T,
    name: &str,
    access: Access,
) -> mlua::Result<()> {
    if !phase::in_parallel() {
        return Ok(());
    }
    check_instance_phase_parallel(this, name, access)
}

#[inline(never)]
fn check_instance_phase_parallel<T: InstanceHandle>(
    this: &T,
    name: &str,
    access: Access,
) -> mlua::Result<()> {
    check_phase(gate_class(this), name, access)
}

impl<T: InstanceHandle, F: UserDataFields<T>> UserDataFields<T> for PhaseGate<'_, F> {
    fn add_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.0.add_field(name, value);
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &T) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        #[cfg(debug_assertions)]
        {
            add_gated_field_get(self.0, name.to_string(), Box::new(method));
        }
        #[cfg(not(debug_assertions))]
        {
            let name = name.to_string();
            let key = name.clone();
            self.0.add_field_method_get(name, move |lua, this| {
                check_instance_phase(this, &key, Access::Read)?;
                this.handle_attached(&key)?;
                method(lua, this)
            });
        }
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        #[cfg(debug_assertions)]
        {
            add_gated_field_set(self.0, name.to_string(), Box::new(method));
        }
        #[cfg(not(debug_assertions))]
        {
            let name = name.to_string();
            let key = name.clone();
            let mut method = method;
            self.0.add_field_method_set(name, move |lua, this, value| {
                check_instance_phase(this, &key, Access::Write)?;
                this.handle_attached(&key)?;
                method(lua, this, value)
            });
        }
    }

    fn add_field_function_get<M, R>(&mut self, name: impl ToString, function: M)
    where
        M: Fn(&Lua, mlua::AnyUserData) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        self.0.add_field_function_get(name, function);
    }

    fn add_field_function_set<M, A>(&mut self, name: impl ToString, function: M)
    where
        M: FnMut(&Lua, mlua::AnyUserData, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        self.0.add_field_function_set(name, function);
    }

    fn add_meta_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        self.0.add_meta_field(name, value);
    }

    fn add_meta_field_with<M, R>(&mut self, name: impl ToString, f: M)
    where
        M: FnOnce(&Lua) -> mlua::Result<R> + 'static,
        R: IntoLua,
    {
        self.0.add_meta_field_with(name, f);
    }
}

impl<T: InstanceHandle, M: UserDataMethods<T>> UserDataMethods<T> for PhaseGate<'_, M> {
    fn add_method<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.0.add_method(name, move |lua, this, args| {
            check_instance_phase(this, &key, Access::Call)?;
            this.handle_attached(&key)?;
            method(lua, this, args)
        });
    }

    fn add_method_fast_lookup<U, F, G>(&mut self, name: impl ToString, fast: F, fallback: G)
    where
        U: 'static,
        F: Fn(&Lua, &T, &U, &mut mlua::StackLookup<'_>) -> mlua::Result<bool>
            + mlua::MaybeSend
            + 'static,
        G: Fn(&Lua, &T, mlua::Value) -> mlua::Result<mlua::Value> + mlua::MaybeSend + 'static,
    {
        let name = name.to_string();
        let key_fast = name.clone();
        let key_fallback = name.clone();
        self.0.add_method_fast_lookup(
            name,
            move |lua, this, arg, lookup| {
                check_instance_phase(this, &key_fast, Access::Call)?;
                this.handle_attached(&key_fast)?;
                fast(lua, this, arg, lookup)
            },
            move |lua, this, arg| {
                check_instance_phase(this, &key_fallback, Access::Call)?;
                this.handle_attached(&key_fallback)?;
                fallback(lua, this, arg)
            },
        );
    }

    fn add_method_mut<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: FnMut(&Lua, &mut T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        let mut method = method;
        self.0.add_method_mut(name, move |lua, this, args| {
            check_instance_phase(this, &key, Access::Call)?;
            this.handle_attached(&key)?;
            method(lua, this, args)
        });
    }

    fn add_function<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.0.add_function(name, function);
    }

    fn add_function_mut<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.0.add_function_mut(name, function);
    }

    fn add_meta_method<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.0.add_meta_method(name, method);
    }

    fn add_meta_method_mut<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: FnMut(&Lua, &mut T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.0.add_meta_method_mut(name, method);
    }

    fn add_meta_function<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.0.add_meta_function(name, function);
    }

    fn add_meta_function_mut<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.0.add_meta_function_mut(name, function);
    }
}

#[cfg(debug_assertions)]
fn add_gated_field_get<T: InstanceHandle, F: UserDataFields<T>, R: IntoLua + 'static>(
    inner: &mut F,
    name: String,
    method: Box<dyn Fn(&Lua, &T) -> mlua::Result<R> + Send + 'static>,
) {
    let key = name.clone();
    inner.add_field_method_get(name, move |lua, this| {
        check_instance_phase(this, &key, Access::Read)?;
        this.handle_attached(&key)?;
        method(lua, this)
    });
}

#[cfg(debug_assertions)]
fn add_gated_field_set<T: InstanceHandle, F: UserDataFields<T>, A: FromLua + 'static>(
    inner: &mut F,
    name: String,
    mut method: Box<dyn FnMut(&Lua, &mut T, A) -> mlua::Result<()> + Send + 'static>,
) {
    let key = name.clone();
    inner.add_field_method_set(name, move |lua, this, value| {
        check_instance_phase(this, &key, Access::Write)?;
        this.handle_attached(&key)?;
        method(lua, this, value)
    });
}
