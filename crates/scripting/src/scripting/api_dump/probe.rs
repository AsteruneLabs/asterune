use std::marker::PhantomData;

use mlua::{AnyUserData, FromLua, FromLuaMulti, IntoLua, IntoLuaMulti, Lua, MaybeSend};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProbedKind {
    Method,
    Function,
    Meta,
    FieldGet,
    FieldSet,
    StaticField,
    MetaField,
}

#[derive(Clone, Debug)]
pub struct ProbedMember {
    pub name: String,
    pub kind: ProbedKind,
    pub argument_type: Option<&'static str>,
    pub return_type: Option<&'static str>,
}

pub struct MemberProbe<T> {
    pub members: Vec<ProbedMember>,
    marker: PhantomData<fn() -> T>,
}

impl<T> Default for MemberProbe<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> MemberProbe<T> {
    pub fn new() -> Self {
        Self {
            members: Vec::new(),
            marker: PhantomData,
        }
    }

    fn record(
        &mut self,
        name: impl ToString,
        kind: ProbedKind,
        argument_type: Option<&'static str>,
        return_type: Option<&'static str>,
    ) {
        self.members.push(ProbedMember {
            name: name.to_string(),
            kind,
            argument_type,
            return_type,
        });
    }
}

pub fn probe<T: mlua::UserData>() -> Vec<ProbedMember> {
    probe_with::<T>(T::add_fields, T::add_methods)
}

pub fn probe_with<T>(
    fields: impl FnOnce(&mut MemberProbe<T>),
    methods: impl FnOnce(&mut MemberProbe<T>),
) -> Vec<ProbedMember> {
    let mut probe = MemberProbe::<T>::new();
    fields(&mut probe);
    methods(&mut probe);
    probe.members
}

impl<T> mlua::UserDataMethods<T> for MemberProbe<T> {
    fn add_method<M, A, R>(&mut self, name: impl ToString, _method: M)
    where
        M: Fn(&Lua, &T, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Method,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_method_mut<M, A, R>(&mut self, name: impl ToString, _method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Method,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_function<F, A, R>(&mut self, name: impl ToString, _function: F)
    where
        F: Fn(&Lua, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Function,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_function_mut<F, A, R>(&mut self, name: impl ToString, _function: F)
    where
        F: FnMut(&Lua, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Function,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_meta_method<M, A, R>(&mut self, name: impl ToString, _method: M)
    where
        M: Fn(&Lua, &T, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Meta,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_meta_method_mut<M, A, R>(&mut self, name: impl ToString, _method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Meta,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_meta_function<F, A, R>(&mut self, name: impl ToString, _function: F)
    where
        F: Fn(&Lua, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Meta,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_meta_function_mut<F, A, R>(&mut self, name: impl ToString, _function: F)
    where
        F: FnMut(&Lua, A) -> mlua::Result<R> + MaybeSend + 'static,
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        self.record(
            name,
            ProbedKind::Meta,
            Some(std::any::type_name::<A>()),
            Some(std::any::type_name::<R>()),
        );
    }
}

impl<T> mlua::UserDataFields<T> for MemberProbe<T> {
    fn add_field<V>(&mut self, name: impl ToString, _value: V)
    where
        V: IntoLua + 'static,
    {
        self.record(
            name,
            ProbedKind::StaticField,
            None,
            Some(std::any::type_name::<V>()),
        );
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, _method: M)
    where
        M: Fn(&Lua, &T) -> mlua::Result<R> + MaybeSend + 'static,
        R: IntoLua,
    {
        self.record(
            name,
            ProbedKind::FieldGet,
            None,
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, _method: M)
    where
        M: FnMut(&Lua, &mut T, A) -> mlua::Result<()> + MaybeSend + 'static,
        A: FromLua,
    {
        self.record(
            name,
            ProbedKind::FieldSet,
            Some(std::any::type_name::<A>()),
            None,
        );
    }

    fn add_field_function_get<F, R>(&mut self, name: impl ToString, _function: F)
    where
        F: Fn(&Lua, AnyUserData) -> mlua::Result<R> + MaybeSend + 'static,
        R: IntoLua,
    {
        self.record(
            name,
            ProbedKind::FieldGet,
            None,
            Some(std::any::type_name::<R>()),
        );
    }

    fn add_field_function_set<F, A>(&mut self, name: impl ToString, _function: F)
    where
        F: FnMut(&Lua, AnyUserData, A) -> mlua::Result<()> + MaybeSend + 'static,
        A: FromLua,
    {
        self.record(
            name,
            ProbedKind::FieldSet,
            Some(std::any::type_name::<A>()),
            None,
        );
    }

    fn add_meta_field<V>(&mut self, name: impl ToString, _value: V)
    where
        V: IntoLua + 'static,
    {
        self.record(
            name,
            ProbedKind::MetaField,
            None,
            Some(std::any::type_name::<V>()),
        );
    }

    fn add_meta_field_with<F, R>(&mut self, name: impl ToString, _f: F)
    where
        F: FnOnce(&Lua) -> mlua::Result<R> + 'static,
        R: IntoLua,
    {
        self.record(
            name,
            ProbedKind::MetaField,
            None,
            Some(std::any::type_name::<R>()),
        );
    }
}
