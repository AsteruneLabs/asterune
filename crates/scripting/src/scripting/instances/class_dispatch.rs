use std::any::{Any, TypeId, type_name};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use mlua::{FromLua, IntoLua, Lua, UserDataFields, UserDataMethods, UserDataRegistry, Value};

use crate::scripting::access::not_a_member;
use crate::scripting::api_dump::probe::{MemberProbe, ProbedKind, ProbedMember};
use crate::scripting::instances::tree::{LuaTreeInstance, property_or_child};

thread_local! {
    static CLASS: Cell<Option<&'static str>> = const { Cell::new(None) };
}

pub(crate) fn for_class(class: &'static str, register: impl FnOnce()) {
    let outer = CLASS.replace(Some(class));
    register();
    CLASS.set(outer);
}

pub(crate) fn scopes(registrar: impl Registrar) -> Vec<(String, &'static str)> {
    record(&registrar)
        .into_iter()
        .filter(|entry| entry.key().is_some())
        .filter_map(|entry| Some((entry.name, entry.scope?)))
        .collect()
}

pub(crate) fn read_only_scopes(registrar: impl Registrar) -> Vec<(String, &'static str)> {
    let entries = record(&registrar);
    let set: BTreeSet<(&str, &'static str)> = entries
        .iter()
        .filter(|entry| matches!(entry.body, Body::Set(_)))
        .filter_map(|entry| Some((entry.name.as_str(), entry.scope?)))
        .collect();
    entries
        .iter()
        .filter(|entry| matches!(entry.body, Body::Get(_)))
        .filter_map(|entry| Some((entry.name.as_str(), entry.scope?)))
        .filter(|scoped| !set.contains(scoped))
        .map(|(name, scope)| (name.to_owned(), scope))
        .collect()
}

pub(crate) trait Registrar {
    fn register(&self, fields: &mut Recorder);
}

fn record(registrar: &impl Registrar) -> Vec<Entry> {
    let mut recorder = Recorder(Vec::new());
    registrar.register(&mut recorder);
    recorder.0
}

type Registry = UserDataRegistry<LuaTreeInstance>;

pub(crate) fn install(registry: &mut Registry, registrar: impl Registrar) -> BTreeSet<String> {
    let entries = record(&registrar);
    let getters_named: BTreeSet<String> = entries
        .iter()
        .filter(|entry| matches!(entry.body, Body::Get(_)))
        .map(|entry| entry.name.clone())
        .collect();
    let mut names: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for entry in &entries {
        if let Some(key) = entry.key() {
            let count = names.entry(key).or_default();
            count.0 += 1;
            count.1 += usize::from(entry.scope.is_some());
        }
    }
    let dispatched: BTreeSet<String> = names
        .into_iter()
        .filter(|(_, (entries, scoped))| *scoped > 0 && *entries > 1)
        .map(|(name, _)| name)
        .collect();
    let mut getters: BTreeMap<String, Vec<(Option<&'static str>, Typed<Getter>)>> = BTreeMap::new();
    let mut setters: BTreeMap<String, Vec<(Option<&'static str>, Typed<Setter>)>> = BTreeMap::new();
    for entry in entries {
        let dispatch = entry.key().is_some_and(|key| dispatched.contains(&key));
        match entry.body {
            Body::Get(typed) if dispatch => {
                let typed = typed.boxed();
                getters
                    .entry(entry.name)
                    .or_default()
                    .push((entry.scope, typed));
            }
            Body::Set(typed) if dispatch => {
                let typed = typed.boxed();
                setters
                    .entry(entry.name)
                    .or_default()
                    .push((entry.scope, typed));
            }
            Body::Get(typed) => (typed.install)(registry, entry.name, typed.closure),
            Body::Set(typed) => (typed.install)(registry, entry.name, typed.closure),
            Body::Other { install, .. } => install(registry),
        }
    }
    for (name, entries) in getters {
        install_entries(registry, name, entries, install_getters_erased);
    }
    for (name, entries) in setters {
        install_entries(registry, name, entries, install_setters_erased);
    }
    getters_named
}

pub(crate) fn probe(probe: &mut MemberProbe<LuaTreeInstance>, registrar: impl Registrar) {
    for entry in record(&registrar) {
        let (kind, argument_type, return_type) = match &entry.body {
            Body::Get(typed) => (ProbedKind::FieldGet, None, Some(typed.type_name)),
            Body::Set(typed) => (ProbedKind::FieldSet, Some(typed.type_name), None),
            Body::Other {
                kind,
                argument_type,
                return_type,
                ..
            } => (*kind, *argument_type, *return_type),
        };
        probe.members.push(ProbedMember {
            name: entry.name,
            kind,
            argument_type,
            return_type,
        });
    }
}

fn install_entries<Erased>(
    registry: &mut Registry,
    name: String,
    entries: Vec<(Option<&'static str>, Typed<Erased>)>,
    erased: fn(&mut Registry, String, Vec<(Option<&'static str>, Erased)>),
) {
    let first = entries[0].1.type_id;
    if entries.iter().all(|(_, typed)| typed.type_id == first) {
        let install = entries[0].1.install_typed;
        let entries = entries
            .into_iter()
            .map(|(scope, typed)| (scope, typed.closure))
            .collect();
        install(registry, name, entries);
    } else {
        let entries = entries
            .into_iter()
            .map(|(scope, typed)| (scope, (typed.erase)(typed.closure)))
            .collect();
        erased(registry, name, entries);
    }
}

type TypedGetter<R> = Box<dyn Fn(&Lua, &LuaTreeInstance) -> mlua::Result<R> + Send>;
type TypedSetter<A> = Box<dyn FnMut(&Lua, &mut LuaTreeInstance, A) -> mlua::Result<()> + Send>;

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
fn install_getter<M, R>(registry: &mut Registry, name: String, closure: Box<dyn Any>)
where
    M: Fn(&Lua, &LuaTreeInstance) -> mlua::Result<R> + mlua::MaybeSend + 'static,
    R: IntoLua + 'static,
{
    let closure = closure.downcast::<M>().expect("a getter of its type");
    registry.add_field_method_get(name, *closure);
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
fn install_setter<M, A>(registry: &mut Registry, name: String, closure: Box<dyn Any>)
where
    M: FnMut(&Lua, &mut LuaTreeInstance, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
    A: FromLua + 'static,
{
    let closure = closure.downcast::<M>().expect("a setter of its type");
    registry.add_field_method_set(name, *closure);
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
fn box_getter<M, R>(closure: Box<dyn Any>) -> Box<dyn Any>
where
    M: Fn(&Lua, &LuaTreeInstance) -> mlua::Result<R> + mlua::MaybeSend + 'static,
    R: IntoLua + 'static,
{
    let closure = closure.downcast::<M>().expect("a getter of its type");
    let typed: TypedGetter<R> = closure;
    Box::new(typed)
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
fn box_setter<M, A>(closure: Box<dyn Any>) -> Box<dyn Any>
where
    M: FnMut(&Lua, &mut LuaTreeInstance, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
    A: FromLua + 'static,
{
    let closure = closure.downcast::<M>().expect("a setter of its type");
    let typed: TypedSetter<A> = closure;
    Box::new(typed)
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
fn install_typed_getter<R: IntoLua + 'static>(
    registry: &mut Registry,
    name: String,
    closure: Box<dyn Any>,
) {
    let closure = *closure
        .downcast::<TypedGetter<R>>()
        .expect("a getter of its type");
    registry.add_field_method_get(name, closure);
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
fn install_typed_setter<A: FromLua + 'static>(
    registry: &mut Registry,
    name: String,
    closure: Box<dyn Any>,
) {
    let closure = *closure
        .downcast::<TypedSetter<A>>()
        .expect("a setter of its type");
    registry.add_field_method_set(name, closure);
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
fn identity_box(closure: Box<dyn Any>) -> Box<dyn Any> {
    closure
}

fn install_getters_typed<R: IntoLua + 'static>(
    registry: &mut Registry,
    name: String,
    entries: Vec<(Option<&'static str>, Box<dyn Any>)>,
) {
    let choice = choices(entries.iter().map(|(scope, _)| *scope));
    let closures: Vec<TypedGetter<R>> = entries
        .into_iter()
        .map(|(_, closure)| {
            *closure
                .downcast::<TypedGetter<R>>()
                .expect("entries of one type")
        })
        .collect();
    let key = name.clone();
    registry.add_field_method_get(name, move |lua, this| match chosen(&choice, this.class) {
        Some(index) => closures[index](lua, this).map(mlua::Either::Left),
        None => property_or_child(lua, &this.ctx, this.id, &key).map(mlua::Either::Right),
    });
}

fn install_setters_typed<A: FromLua + 'static>(
    registry: &mut Registry,
    name: String,
    entries: Vec<(Option<&'static str>, Box<dyn Any>)>,
) {
    let choice = choices(entries.iter().map(|(scope, _)| *scope));
    let mut closures: Vec<TypedSetter<A>> = entries
        .into_iter()
        .map(|(_, closure)| {
            *closure
                .downcast::<TypedSetter<A>>()
                .expect("entries of one type")
        })
        .collect();
    let key = name.clone();
    registry.add_field_method_set(name, move |lua, this, value: A| {
        match chosen(&choice, this.class) {
            Some(index) => closures[index](lua, this, value),
            None => Err(not_a_member(&key, class_name(this.class))),
        }
    });
}

fn install_getters_erased(
    registry: &mut Registry,
    name: String,
    entries: Vec<(Option<&'static str>, Getter)>,
) {
    let key = name.clone();
    let choice = choices(entries.iter().map(|(scope, _)| *scope));
    registry.add_field_method_get(name, move |lua, this| match chosen(&choice, this.class) {
        Some(index) => (entries[index].1)(lua, this),
        None => property_or_child(lua, &this.ctx, this.id, &key),
    });
}

fn install_setters_erased(
    registry: &mut Registry,
    name: String,
    mut entries: Vec<(Option<&'static str>, Setter)>,
) {
    let key = name.clone();
    let choice = choices(entries.iter().map(|(scope, _)| *scope));
    registry.add_field_method_set(name, move |lua, this, value: Value| {
        match chosen(&choice, this.class) {
            Some(index) => (entries[index].1)(lua, this, value),
            None => Err(not_a_member(&key, class_name(this.class))),
        }
    });
}

fn erase_getter<R: IntoLua + 'static>(closure: Box<dyn Any>) -> Getter {
    let closure = match closure.downcast::<Getter>() {
        Ok(getter) => return *getter,
        Err(closure) => closure,
    };
    let typed = *closure
        .downcast::<TypedGetter<R>>()
        .expect("a getter of its type");
    Box::new(move |lua, this| typed(lua, this)?.into_lua(lua))
}

fn erase_setter<A: FromLua + 'static>(closure: Box<dyn Any>) -> Setter {
    let closure = match closure.downcast::<Setter>() {
        Ok(setter) => return *setter,
        Err(closure) => closure,
    };
    let mut typed = *closure
        .downcast::<TypedSetter<A>>()
        .expect("a setter of its type");
    Box::new(move |lua, this, value| {
        let value = A::from_lua(value, lua)?;
        typed(lua, this, value)
    })
}

fn class_name(class: Option<crate::instance::ClassId>) -> &'static str {
    class.map_or("Instance", |class| class.name())
}

const NONE: u8 = u8::MAX;

fn choices(scopes: impl Iterator<Item = Option<&'static str>> + Clone) -> Vec<u8> {
    let scopes: Vec<Option<&'static str>> = scopes.collect();
    assert!(
        scopes.len() < usize::from(NONE),
        "too many entries for one name"
    );
    let general = scopes.iter().rposition(Option::is_none);
    let size = crate::instance::ClassId::ALL
        .iter()
        .map(|class| *class as usize + 1)
        .max()
        .unwrap_or(0);
    let mut table = vec![general.map_or(NONE, |index| index as u8); size];
    for class in crate::instance::ClassId::ALL {
        table[*class as usize] = scopes
            .iter()
            .rposition(|scope| scope.is_some_and(|scope| class.is_a(scope)))
            .or(general)
            .map_or(NONE, |index| index as u8);
    }
    table
}

#[inline]
fn chosen(choice: &[u8], class: Option<crate::instance::ClassId>) -> Option<usize> {
    let index = *choice.get(class? as usize)?;
    (index != NONE).then_some(usize::from(index))
}

type Getter = Box<dyn Fn(&Lua, &LuaTreeInstance) -> mlua::Result<Value> + Send>;
type Setter = Box<dyn FnMut(&Lua, &mut LuaTreeInstance, Value) -> mlua::Result<()> + Send>;

pub(crate) struct Recorder(Vec<Entry>);

struct Entry {
    name: String,
    scope: Option<&'static str>,
    body: Body,
}

impl Entry {
    fn key(&self) -> Option<String> {
        match self.body {
            Body::Get(_) => Some(format!("get:{}", self.name)),
            Body::Set(_) => Some(format!("set:{}", self.name)),
            Body::Other { .. } => None,
        }
    }
}

enum Body {
    Get(Typed<Getter>),
    Set(Typed<Setter>),
    Other {
        kind: ProbedKind,
        argument_type: Option<&'static str>,
        return_type: Option<&'static str>,
        install: Box<dyn FnOnce(&mut Registry)>,
    },
}

struct Typed<Erased> {
    type_id: TypeId,
    type_name: &'static str,
    closure: Box<dyn Any>,
    install: fn(&mut Registry, String, Box<dyn Any>),
    boxed: fn(Box<dyn Any>) -> Box<dyn Any>,
    install_typed: fn(&mut Registry, String, Vec<(Option<&'static str>, Box<dyn Any>)>),
    erase: fn(Box<dyn Any>) -> Erased,
}

impl<Erased> Typed<Erased> {
    fn boxed(self) -> Self {
        Self {
            closure: (self.boxed)(self.closure),
            ..self
        }
    }
}

impl Recorder {
    #[inline(never)]
    fn push_getter<R: IntoLua + 'static>(
        &mut self,
        name: String,
        closure: Box<dyn Any>,
        install: fn(&mut Registry, String, Box<dyn Any>),
        boxed: fn(Box<dyn Any>) -> Box<dyn Any>,
    ) {
        let body = Body::Get(Typed {
            type_id: TypeId::of::<R>(),
            type_name: type_name::<R>(),
            closure,
            install,
            boxed,
            install_typed: install_getters_typed::<R>,
            erase: erase_getter::<R>,
        });
        self.push(name, body);
    }

    #[inline(never)]
    fn push_setter<A: FromLua + 'static>(
        &mut self,
        name: String,
        closure: Box<dyn Any>,
        install: fn(&mut Registry, String, Box<dyn Any>),
        boxed: fn(Box<dyn Any>) -> Box<dyn Any>,
    ) {
        let body = Body::Set(Typed {
            type_id: TypeId::of::<A>(),
            type_name: type_name::<A>(),
            closure,
            install,
            boxed,
            install_typed: install_setters_typed::<A>,
            erase: erase_setter::<A>,
        });
        self.push(name, body);
    }

    fn push(&mut self, name: String, body: Body) {
        self.0.push(Entry {
            name,
            scope: CLASS.get(),
            body,
        });
    }

    fn other(
        &mut self,
        name: String,
        kind: ProbedKind,
        argument_type: Option<&'static str>,
        return_type: Option<&'static str>,
        install: Box<dyn FnOnce(&mut Registry)>,
    ) {
        self.push(
            name,
            Body::Other {
                kind,
                argument_type,
                return_type,
                install,
            },
        );
    }
}

impl UserDataFields<LuaTreeInstance> for Recorder {
    fn add_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        let name = name.to_string();
        let key = name.clone();
        let install = Box::new(move |registry: &mut Registry| registry.add_field(key, value));
        self.other(
            name,
            ProbedKind::StaticField,
            None,
            Some(type_name::<V>()),
            install,
        );
    }

    fn add_field_method_get<M, R>(&mut self, name: impl ToString, method: M)
    where
        M: Fn(&Lua, &LuaTreeInstance) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            let typed: TypedGetter<R> = Box::new(method);
            self.push_getter::<R>(
                name.to_string(),
                Box::new(typed),
                install_typed_getter::<R>,
                identity_box,
            );
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.push_getter::<R>(
                name.to_string(),
                Box::new(method),
                install_getter::<M, R>,
                box_getter::<M, R>,
            );
        }
    }

    fn add_field_method_set<M, A>(&mut self, name: impl ToString, method: M)
    where
        M: FnMut(&Lua, &mut LuaTreeInstance, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            let typed: TypedSetter<A> = Box::new(method);
            self.push_setter::<A>(
                name.to_string(),
                Box::new(typed),
                install_typed_setter::<A>,
                identity_box,
            );
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.push_setter::<A>(
                name.to_string(),
                Box::new(method),
                install_setter::<M, A>,
                box_setter::<M, A>,
            );
        }
    }

    fn add_field_function_get<M, R>(&mut self, name: impl ToString, function: M)
    where
        M: Fn(&Lua, mlua::AnyUserData) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        R: IntoLua + 'static,
    {
        let name = name.to_string();
        let key = name.clone();
        let install =
            Box::new(move |registry: &mut Registry| registry.add_field_function_get(key, function));
        self.other(
            name,
            ProbedKind::FieldGet,
            None,
            Some(type_name::<R>()),
            install,
        );
    }

    fn add_field_function_set<M, A>(&mut self, name: impl ToString, function: M)
    where
        M: FnMut(&Lua, mlua::AnyUserData, A) -> mlua::Result<()> + mlua::MaybeSend + 'static,
        A: FromLua + 'static,
    {
        let name = name.to_string();
        let key = name.clone();
        let install =
            Box::new(move |registry: &mut Registry| registry.add_field_function_set(key, function));
        self.other(
            name,
            ProbedKind::FieldSet,
            Some(type_name::<A>()),
            None,
            install,
        );
    }

    fn add_meta_field<V: IntoLua + 'static>(&mut self, name: impl ToString, value: V) {
        let name = name.to_string();
        let key = name.clone();
        let install = Box::new(move |registry: &mut Registry| registry.add_meta_field(key, value));
        self.other(
            name,
            ProbedKind::MetaField,
            None,
            Some(type_name::<V>()),
            install,
        );
    }

    fn add_meta_field_with<M, R>(&mut self, name: impl ToString, f: M)
    where
        M: FnOnce(&Lua) -> mlua::Result<R> + 'static,
        R: IntoLua,
    {
        let name = name.to_string();
        let key = name.clone();
        let install = Box::new(move |registry: &mut Registry| registry.add_meta_field_with(key, f));
        self.other(
            name,
            ProbedKind::MetaField,
            None,
            Some(type_name::<R>()),
            install,
        );
    }
}

pub(crate) trait Classed: mlua::UserData + 'static {
    fn dispatch_class(&self) -> Option<crate::instance::ClassId>;

    fn child_or_missing(&self, lua: &Lua, name: &str) -> mlua::Result<Value>;
}

impl Classed for LuaTreeInstance {
    fn dispatch_class(&self) -> Option<crate::instance::ClassId> {
        self.class
    }

    fn child_or_missing(&self, lua: &Lua, name: &str) -> mlua::Result<Value> {
        property_or_child(lua, &self.ctx, self.id, name)
    }
}

pub(crate) trait MethodRegistrar<T: Classed> {
    fn register(&self, methods: &mut MethodRecorder<T>);
}

type ErasedMethod<T> =
    Box<dyn Fn(&Lua, &T, mlua::MultiValue) -> mlua::Result<mlua::MultiValue> + Send>;

#[cfg(any(debug_assertions, target_family = "wasm"))]
type NamedMethod<T> =
    Box<dyn Fn(&Lua, &T, mlua::MultiValue, Option<&str>) -> mlua::Result<mlua::MultiValue> + Send>;

pub(crate) struct MethodRecorder<T>(Vec<MethodEntry<T>>);

struct MethodEntry<T> {
    name: String,
    scope: Option<&'static str>,
    body: MethodBody<T>,
}

enum MethodBody<T> {
    Method {
        argument_type: &'static str,
        return_type: &'static str,
        closure: Box<dyn Any + Send>,
        install: fn(&mut UserDataRegistry<T>, String, Box<dyn Any + Send>),
        erase: fn(Box<dyn Any + Send>) -> ErasedMethod<T>,
    },
    Other {
        kind: ProbedKind,
        argument_type: Option<&'static str>,
        return_type: Option<&'static str>,
        install: Box<dyn FnOnce(&mut UserDataRegistry<T>)>,
    },
}

fn record_methods<T: Classed>(registrar: &impl MethodRegistrar<T>) -> Vec<MethodEntry<T>> {
    let mut recorder = MethodRecorder(Vec::new());
    registrar.register(&mut recorder);
    recorder.0
}

pub(crate) fn method_scopes<T: Classed>(
    registrar: impl MethodRegistrar<T>,
) -> Vec<(String, &'static str)> {
    record_methods(&registrar)
        .into_iter()
        .filter(|entry| matches!(entry.body, MethodBody::Method { .. }))
        .filter_map(|entry| Some((entry.name, entry.scope?)))
        .collect()
}

pub(crate) fn probe_methods<T: Classed>(
    probe: &mut MemberProbe<T>,
    registrar: impl MethodRegistrar<T>,
) {
    for entry in record_methods(&registrar) {
        let (kind, argument_type, return_type) = match &entry.body {
            MethodBody::Method {
                argument_type,
                return_type,
                ..
            } => (ProbedKind::Method, Some(*argument_type), Some(*return_type)),
            MethodBody::Other {
                kind,
                argument_type,
                return_type,
                ..
            } => (*kind, *argument_type, *return_type),
        };
        probe.members.push(ProbedMember {
            name: entry.name,
            kind,
            argument_type,
            return_type,
        });
    }
}

pub(crate) fn install_methods<T: Classed>(
    registry: &mut UserDataRegistry<T>,
    registrar: impl MethodRegistrar<T>,
    fields: &BTreeSet<String>,
) {
    let mut grouped: BTreeMap<String, Vec<(Option<&'static str>, Recorded<T>)>> = BTreeMap::new();
    for entry in record_methods(&registrar) {
        match entry.body {
            MethodBody::Method {
                closure,
                install,
                erase,
                ..
            } => grouped.entry(entry.name).or_default().push((
                entry.scope,
                Recorded {
                    closure,
                    install,
                    erase,
                },
            )),
            MethodBody::Other { install, .. } => install(registry),
        }
    }
    for (name, mut entries) in grouped {
        let dispatched = entries.len() > 1 && entries.iter().any(|(scope, _)| scope.is_some());
        let owners = super::ownership::owners(&name);
        let guarded = !fields.contains(&name) && (dispatched || owners.is_some());
        let choice = choices(entries.iter().map(|(scope, _)| *scope));
        let method: ErasedMethod<T> = if dispatched {
            let key = name.clone();
            let choice = choice.clone();
            let entries: Vec<ErasedMethod<T>> = entries
                .into_iter()
                .map(|(_, recorded)| (recorded.erase)(recorded.closure))
                .collect();
            Box::new(
                move |lua, this, args| match chosen(&choice, this.dispatch_class()) {
                    Some(index) => entries[index](lua, this, args),
                    None => Err(not_a_member(&key, class_name(this.dispatch_class()))),
                },
            )
        } else {
            let (_, last) = entries.pop().expect("a recorded method");
            if !guarded {
                (last.install)(registry, name, last.closure);
                continue;
            }
            (last.erase)(last.closure)
        };
        if !guarded {
            registry.add_method(name, move |lua, this, args: mlua::MultiValue| {
                method(lua, this, args)
            });
            continue;
        }
        let slot = std::sync::Mutex::new(MethodSlot::Unmade(method));
        let key = name.clone();
        registry.add_field_method_get(name, move |lua, this| {
            let class = this.dispatch_class();
            if !super::ownership::owns(&owners, class)
                || (dispatched && chosen(&choice, class).is_none())
            {
                return this.child_or_missing(lua, &key);
            }
            method_value(lua, &slot, &key)
        });
    }
}

struct Recorded<T> {
    closure: Box<dyn Any + Send>,
    install: fn(&mut UserDataRegistry<T>, String, Box<dyn Any + Send>),
    erase: fn(Box<dyn Any + Send>) -> ErasedMethod<T>,
}

enum MethodSlot<T> {
    Unmade(ErasedMethod<T>),
    Made(mlua::RegistryKey),
    Making,
}

fn method_value<T: mlua::UserData + 'static>(
    lua: &Lua,
    slot: &std::sync::Mutex<MethodSlot<T>>,
    name: &str,
) -> mlua::Result<Value> {
    let mut slot = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let MethodSlot::Made(key) = &*slot {
        return lua.registry_value(key);
    }
    let MethodSlot::Unmade(method) = std::mem::replace(&mut *slot, MethodSlot::Making) else {
        return Err(mlua::Error::runtime(format!("{name} could not be made")));
    };
    let misuse = format!("Expected ':' not '.' calling member function {name}");
    let function = lua.create_function(move |lua, mut args: mlua::MultiValue| {
        let this = args.pop_front().unwrap_or(Value::Nil);
        let this = mlua::UserDataRef::<T>::from_lua(this, lua)
            .map_err(|_| mlua::Error::runtime(misuse.clone()))?;
        method(lua, &this, args)
    })?;
    let function = match name {
        "ImportHeightmap" => crate::scripting::asset_preload::once_made(lua, name, function)?,
        _ => function,
    };
    *slot = MethodSlot::Made(lua.create_registry_value(&function)?);
    Ok(Value::Function(function))
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
fn install_recorded_method<T, F, A, R>(
    registry: &mut UserDataRegistry<T>,
    name: String,
    closure: Box<dyn Any + Send>,
) where
    F: Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
    A: mlua::FromLuaMulti,
    R: mlua::IntoLuaMulti,
{
    let method = *closure.downcast::<F>().expect("a method of its type");
    registry.add_method(name, method);
}

#[cfg(not(any(debug_assertions, target_family = "wasm")))]
fn erase_recorded_method<T, F, A, R>(closure: Box<dyn Any + Send>) -> ErasedMethod<T>
where
    T: 'static,
    F: Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
    A: mlua::FromLuaMulti,
    R: mlua::IntoLuaMulti,
{
    let method = *closure.downcast::<F>().expect("a method of its type");
    Box::new(move |lua, this, args| {
        let args = A::from_lua_multi(args, lua)?;
        method(lua, this, args)?.into_lua_multi(lua)
    })
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
fn install_erased_method<T: 'static>(
    registry: &mut UserDataRegistry<T>,
    name: String,
    closure: Box<dyn Any + Send>,
) {
    let method = *closure
        .downcast::<NamedMethod<T>>()
        .expect("an erased method");
    let function = UserDataRegistry::<T>::function_name(&name);
    registry.add_method(name, move |lua, this, args: mlua::MultiValue| {
        method(lua, this, args, Some(&function))
    });
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
fn unnamed_method<T: 'static>(closure: Box<dyn Any + Send>) -> ErasedMethod<T> {
    let method = *closure
        .downcast::<NamedMethod<T>>()
        .expect("an erased method");
    Box::new(move |lua, this, args| method(lua, this, args, None))
}

#[cfg(any(debug_assertions, target_family = "wasm"))]
fn method_arguments<A: mlua::FromLuaMulti>(
    args: mlua::MultiValue,
    function: Option<&str>,
    lua: &Lua,
) -> mlua::Result<A> {
    match function {
        Some(function) => A::from_lua_args(args, 2, Some(function), lua),
        None => A::from_lua_multi(args, lua),
    }
}

impl<T: 'static> MethodRecorder<T> {
    fn push(&mut self, name: String, body: MethodBody<T>) {
        self.0.push(MethodEntry {
            name,
            scope: CLASS.get(),
            body,
        });
    }

    fn other(
        &mut self,
        name: String,
        kind: ProbedKind,
        argument_type: Option<&'static str>,
        return_type: Option<&'static str>,
        install: Box<dyn FnOnce(&mut UserDataRegistry<T>)>,
    ) {
        self.push(
            name,
            MethodBody::Other {
                kind,
                argument_type,
                return_type,
                install,
            },
        );
    }
}

impl<T: 'static> UserDataMethods<T> for MethodRecorder<T> {
    fn add_method<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        {
            let erased: NamedMethod<T> = Box::new(move |lua, this, args, function| {
                let args = method_arguments::<A>(args, function, lua)?;
                method(lua, this, args)?.into_lua_multi(lua)
            });
            self.push(
                name.to_string(),
                MethodBody::Method {
                    argument_type: type_name::<A>(),
                    return_type: type_name::<R>(),
                    closure: Box::new(erased),
                    install: install_erased_method::<T>,
                    erase: unnamed_method::<T>,
                },
            );
        }
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        {
            self.push(
                name.to_string(),
                MethodBody::Method {
                    argument_type: type_name::<A>(),
                    return_type: type_name::<R>(),
                    closure: Box::new(method),
                    install: install_recorded_method::<T, F, A, R>,
                    erase: erase_recorded_method::<T, F, A, R>,
                },
            );
        }
    }

    fn add_method_mut<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: FnMut(&Lua, &mut T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        #[cfg(any(debug_assertions, target_family = "wasm"))]
        let install: Box<dyn FnOnce(&mut UserDataRegistry<T>)> = {
            let mut method = method;
            let function = UserDataRegistry::<T>::function_name(&name);
            let mut erased: Box<
                dyn FnMut(&Lua, &mut T, mlua::MultiValue) -> mlua::Result<mlua::MultiValue> + Send,
            > = Box::new(move |lua, this, args| {
                let args = method_arguments::<A>(args, Some(&function), lua)?;
                method(lua, this, args)?.into_lua_multi(lua)
            });
            Box::new(move |registry| {
                registry.add_method_mut(key, move |lua, this, args: mlua::MultiValue| {
                    erased(lua, this, args)
                })
            })
        };
        #[cfg(not(any(debug_assertions, target_family = "wasm")))]
        let install: Box<dyn FnOnce(&mut UserDataRegistry<T>)> =
            Box::new(move |registry| registry.add_method_mut(key, method));
        self.other(
            name,
            ProbedKind::Method,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            install,
        );
    }

    fn add_function<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.other(
            name,
            ProbedKind::Function,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            Box::new(move |registry| registry.add_function(key, function)),
        );
    }

    fn add_function_mut<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.other(
            name,
            ProbedKind::Function,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            Box::new(move |registry| registry.add_function_mut(key, function)),
        );
    }

    fn add_meta_method<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.other(
            name,
            ProbedKind::Meta,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            Box::new(move |registry| registry.add_meta_method(key, method)),
        );
    }

    fn add_meta_method_mut<F, A, R>(&mut self, name: impl ToString, method: F)
    where
        F: FnMut(&Lua, &mut T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.other(
            name,
            ProbedKind::Meta,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            Box::new(move |registry| registry.add_meta_method_mut(key, method)),
        );
    }

    fn add_meta_function<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: Fn(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.other(
            name,
            ProbedKind::Meta,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            Box::new(move |registry| registry.add_meta_function(key, function)),
        );
    }

    fn add_meta_function_mut<F, A, R>(&mut self, name: impl ToString, function: F)
    where
        F: FnMut(&Lua, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
        A: mlua::FromLuaMulti,
        R: mlua::IntoLuaMulti,
    {
        let name = name.to_string();
        let key = name.clone();
        self.other(
            name,
            ProbedKind::Meta,
            Some(type_name::<A>()),
            Some(type_name::<R>()),
            Box::new(move |registry| registry.add_meta_function_mut(key, function)),
        );
    }
}

#[cfg(test)]
mod choice_tests {
    use super::{choices, chosen};
    use crate::instance::ClassId;

    #[test]
    fn classes_resolve_scoped_entries() {
        for class in ClassId::ALL {
            let table = choices([None, Some(class.name())].into_iter());
            assert_eq!(chosen(&table, Some(*class)), Some(1), "{}", class.name());
        }
        let table = choices([None, Some("BloomEffect")].into_iter());
        assert_eq!(chosen(&table, Some(ClassId::Object)), Some(0));
    }
}
