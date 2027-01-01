use std::sync::Arc;

use mlua::{
    AnyUserData, Lua, MetaMethod, ObjectLike, Table, UserData, UserDataFields, UserDataMethods,
    Value,
};

use super::builtin::{LuaBuiltinDef, add_builtin, builtin_value, check_fields};
use crate::instance::object::ComponentKind;
use crate::instance::object::Recipe;
use crate::instance::{ClassId, InstanceId};
use crate::scripting::components::api::{LuaComponentDef, defined, pending_writes, resolve_writes};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{InstanceRef, instance_ref, instance_value, parent_id};

#[derive(Clone)]
pub(crate) enum SpecTarget {
    Builtin(ComponentKind),
    User(Arc<str>),
}

impl SpecTarget {
    fn name(&self) -> &str {
        match self {
            Self::Builtin(kind) => kind.name(),
            Self::User(name) => name,
        }
    }
}

pub(crate) struct LuaComponentSpec {
    target: SpecTarget,
    descriptor: AnyUserData,
    values: Table,
}

impl UserData for LuaComponentSpec {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "ComponentSpec");
        fields.add_field_method_get("Component", |_, this| Ok(this.descriptor.clone()));
        fields.add_field_method_get("Values", |lua, this| shallow_copy(lua, &this.values));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{} {{…}}", this.target.name()))
        });
    }
}

fn runtime(message: impl Into<String>) -> mlua::Error {
    mlua::Error::runtime(message.into())
}

fn shallow_copy(lua: &Lua, table: &Table) -> mlua::Result<Table> {
    let copy = lua.create_table()?;
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        copy.raw_set(key, value)?;
    }
    Ok(copy)
}

pub(crate) fn builtin_spec(
    lua: &Lua,
    descriptor: AnyUserData,
    kind: ComponentKind,
    values: Option<Table>,
) -> mlua::Result<LuaComponentSpec> {
    let values = match values {
        Some(values) => {
            check_fields(kind, &values)?;
            shallow_copy(lua, &values)?
        }
        None => lua.create_table()?,
    };
    Ok(LuaComponentSpec {
        target: SpecTarget::Builtin(kind),
        descriptor,
        values,
    })
}

pub(crate) fn user_spec(
    lua: &Lua,
    ctx: &Ctx,
    descriptor: AnyUserData,
    name: Arc<str>,
    values: Option<Table>,
) -> mlua::Result<LuaComponentSpec> {
    let values = match values {
        Some(values) => {
            let pending = pending_writes(&name, &values)?;
            let def = defined(ctx.world.borrow().instances(), &name)
                .ok()
                .map(|(_, def)| def);
            if let Some(def) = def {
                resolve_writes(&def, pending)?;
            }
            shallow_copy(lua, &values)?
        }
        None => lua.create_table()?,
    };
    Ok(LuaComponentSpec {
        target: SpecTarget::User(name),
        descriptor,
        values,
    })
}

pub(crate) enum Base {
    Class(ClassId),
    Recipe(Recipe),
}

const RECIPE_SETTINGS: &[&str] = &["Physics", "Size", "Color", "Material", "Transparency"];

enum Item {
    Component {
        target: SpecTarget,
        descriptor: AnyUserData,
        values: Option<Table>,
    },
    Child(InstanceId),
}

fn error_text(error: &mlua::Error) -> String {
    match error {
        mlua::Error::RuntimeError(message) => message.clone(),
        mlua::Error::CallbackError { cause, .. } => error_text(cause),
        other => other.to_string(),
    }
}

fn type_name(value: &Value) -> String {
    match value {
        Value::UserData(data) => data
            .metatable()
            .and_then(|meta| meta.get::<String>("__type"))
            .unwrap_or_else(|_| "userdata".to_owned()),
        Value::Integer(_) | Value::Number(_) => "number".to_owned(),
        other => other.type_name().to_owned(),
    }
}

pub(crate) fn construct(
    lua: &Lua,
    ctx: &Ctx,
    what: &str,
    base: Base,
    table: Table,
) -> mlua::Result<Value> {
    construct_inner(lua, ctx, base, table)
        .map_err(|error| runtime(format!("{what}: {}", error_text(&error))))
}

fn construct_inner(lua: &Lua, ctx: &Ctx, base: Base, table: Table) -> mlua::Result<Value> {
    let length = table.raw_len();
    let mut properties: Vec<(String, Value)> = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        let (key, value) = pair?;
        match key {
            Value::String(name) => properties.push((name.to_str()?.to_owned(), value)),
            Value::Integer(index) if index >= 1 && (index as usize) <= length => {}
            other => {
                return Err(runtime(format!(
                    "its keys are property names and its list holds components and children; \
                     one key is a {}",
                    type_name(&other)
                )));
            }
        }
    }
    let mut items = Vec::with_capacity(length);
    for index in 1..=length {
        items.push(item(ctx, index, table.raw_get(index)?)?);
    }
    let mut seen: Vec<String> = Vec::new();
    for entry in &items {
        if let Item::Component { target, .. } = entry {
            let name = target.name().to_owned();
            if seen.contains(&name) {
                return Err(runtime(format!(
                    "it is given two {name} components; a thing has one of each"
                )));
            }
            seen.push(name);
        }
    }
    if matches!(base, Base::Recipe(_)) {
        let registry = crate::reflection::ReflectionRegistry::standard();
        for (key, _) in &properties {
            if registry.member("Object", key).is_none()
                && !RECIPE_SETTINGS.contains(&key.as_str())
                && let Some(meant) = crate::api::did_you_mean(key, RECIPE_SETTINGS.iter().copied())
            {
                return Err(runtime(format!(
                    "{key} is not a valid member of Object; did you mean {meant}?"
                )));
            }
        }
    }
    let mut take = |name: &str| -> Option<Value> {
        let index = properties.iter().position(|(key, _)| key == name)?;
        Some(properties.remove(index).1)
    };
    let parent = match take("Parent") {
        Some(value) => parent_id(ctx, &value)?,
        None => None,
    };
    let (class, recipe) = match base {
        Base::Class(class) => (class, None),
        Base::Recipe(recipe) => {
            let settings: Vec<(&'static str, Value)> = RECIPE_SETTINGS
                .iter()
                .filter_map(|name| take(name).map(|value| (*name, value)))
                .collect();
            (ClassId::Object, Some((recipe, settings)))
        }
    };
    properties.sort_by(|(a, _), (b, _)| {
        let rank = |name: &str| match name {
            "Transform" | "LocalTransform" => 0,
            _ => 1,
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });

    let children: Vec<InstanceId> = items
        .iter()
        .filter_map(|entry| match entry {
            Item::Child(id) => Some(*id),
            Item::Component { .. } => None,
        })
        .collect();
    check_moves(ctx, class, &children, parent)?;

    let (id, checkpoint) = {
        let mut world = ctx.world.borrow_mut();
        let checkpoint = world.instances().checkpoint();
        let id = match &recipe {
            Some((recipe, _)) => {
                world
                    .instances_mut()
                    .allocate(ClassId::Object, recipe.key(), recipe.component())
            }
            None => world
                .create_instance(class)
                .ok_or_else(|| runtime(format!("'{}' cannot be made", class.name())))?,
        };
        (id, checkpoint)
    };
    let mut moved: Vec<(InstanceId, Option<InstanceId>)> = Vec::new();
    let built = (|| -> mlua::Result<Value> {
        let handle = instance_value(lua, ctx, id)?;
        let Value::UserData(data) = &handle else {
            return Err(runtime("it has no handle"));
        };
        if let Some((recipe, settings)) = recipe {
            apply_recipe_settings(lua, ctx, id, recipe, settings)?;
        }
        for entry in items {
            if let Item::Component {
                target,
                descriptor,
                values,
            } = entry
            {
                put_component(lua, ctx, id, data, target, descriptor, values)?;
            }
        }
        let (local, properties): (Vec<_>, Vec<_>) =
            properties.into_iter().partition(|(name, _)| {
                parent.is_some() && matches!(name.as_str(), "LocalTransform" | "LocalPosition")
            });
        for (name, value) in properties {
            data.set(name, value)?;
        }
        for child in children {
            let mut world = ctx.world.borrow_mut();
            let old = world.node(child).and_then(|node| node.parent);
            world
                .try_set_instance_parent(child, Some(id))
                .map_err(|refusal| {
                    runtime(format!("cannot put a child in it: {}", refusal.reason()))
                })?;
            moved.push((child, old));
        }
        if let Some(parent) = parent {
            ctx.world
                .borrow_mut()
                .try_set_instance_parent(id, Some(parent))
                .map_err(|refusal| runtime(format!("cannot set Parent: {}", refusal.reason())))?;
        }
        for (name, value) in local {
            data.set(name, value)?;
        }
        Ok(handle)
    })();
    built.inspect_err(|_| {
        let mut world = ctx.world.borrow_mut();
        for (child, old) in moved.into_iter().rev() {
            let _ = world.try_set_instance_parent(child, old);
        }
        world.instances_mut().roll_back(checkpoint);
    })
}

fn apply_recipe_settings(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    recipe: Recipe,
    settings: Vec<(&'static str, Value)>,
) -> mlua::Result<()> {
    let component = |kind: ComponentKind| -> mlua::Result<Option<AnyUserData>> {
        Ok(match builtin_value(lua, ctx, id, kind)? {
            Value::UserData(handle) => Some(handle),
            _ => None,
        })
    };
    for (name, value) in settings {
        match name {
            "Physics" => {
                let mode = match &value {
                    Value::String(mode) => mode.to_str()?.to_string(),
                    other => {
                        return Err(runtime(format!(
                            "Physics is \"Static\", \"Dynamic\" or \"Kinematic\", not a {}",
                            type_name(other)
                        )));
                    }
                };
                let has_body = ctx
                    .world
                    .borrow()
                    .instances()
                    .has_builtin(id, ComponentKind::RigidBody);
                match mode.as_str() {
                    "Static" => {
                        if has_body {
                            super::builtin::remove_builtin(ctx, id, ComponentKind::RigidBody)?;
                        }
                    }
                    "Dynamic" | "Kinematic" => {
                        if !has_body {
                            super::builtin::add_builtin(
                                lua,
                                ctx,
                                id,
                                ComponentKind::RigidBody,
                                None,
                            )?;
                        }
                        if let Some(body) = component(ComponentKind::RigidBody)? {
                            body.set("Mode", mode.as_str())?;
                        }
                    }
                    other => {
                        let hint =
                            crate::api::did_you_mean(other, ["Static", "Dynamic", "Kinematic"])
                                .map(|near| format!("; did you mean {near}?"))
                                .unwrap_or_default();
                        return Err(runtime(format!(
                            "Physics is \"Static\", \"Dynamic\" or \"Kinematic\", not {other:?}{hint}"
                        )));
                    }
                }
            }
            "Size" => {
                let sized = match component(ComponentKind::Geometry)? {
                    Some(geometry) => Some(geometry),
                    None => component(ComponentKind::Collider)?.filter(|collider| {
                        collider
                            .get::<String>("Source")
                            .is_ok_and(|source| source == "Primitive")
                    }),
                };
                let Some(sized) = sized else {
                    return Err(runtime(format!(
                        "what the {} recipe makes has nothing to size",
                        recipe.key()
                    )));
                };
                sized.set("Size", value)?;
            }
            field => {
                let Some(look) = component(ComponentKind::Renderable)? else {
                    return Err(runtime(format!(
                        "what the {} recipe makes is not drawn, so it has no {field}",
                        recipe.key()
                    )));
                };
                look.set(field, value)?;
            }
        }
    }
    Ok(())
}

fn item(_ctx: &Ctx, index: usize, value: Value) -> mlua::Result<Item> {
    if let Value::UserData(data) = &value {
        if let Ok(spec) = data.borrow::<LuaComponentSpec>() {
            return Ok(Item::Component {
                target: spec.target.clone(),
                descriptor: spec.descriptor.clone(),
                values: Some(spec.values.clone()),
            });
        }
        if let Ok(def) = data.borrow::<LuaBuiltinDef>() {
            return Ok(Item::Component {
                target: SpecTarget::Builtin(def.kind),
                descriptor: data.clone(),
                values: None,
            });
        }
        if let Ok(def) = data.borrow::<LuaComponentDef>() {
            return Ok(Item::Component {
                target: SpecTarget::User(Arc::clone(&def.name)),
                descriptor: data.clone(),
                values: None,
            });
        }
    }
    if let Value::UserData(data) = &value
        && crate::scripting::instances::tree::component_handle(data)
    {
        return Err(runtime(format!(
            "item {index} is a component handle, not an instance; give the Object itself \
             (handle.Object) or the component's descriptor"
        )));
    }
    match instance_ref(&value) {
        InstanceRef::Id(id) => Ok(Item::Child(id)),
        InstanceRef::Missing(why) => Err(runtime(format!("item {index}: {why}"))),
        InstanceRef::Other => Err(runtime(format!(
            "item {index} is a {}; the list takes components (Corner {{ … }}) and instances",
            type_name(&value)
        ))),
    }
}

fn check_moves(
    ctx: &Ctx,
    class: ClassId,
    children: &[InstanceId],
    parent: Option<InstanceId>,
) -> mlua::Result<()> {
    use crate::api::Containment;
    let allowed = |verdict: &Containment| verdict.is_allowed();
    let world = ctx.world.borrow();
    for &child in children {
        let Some(node) = world.node(child) else {
            return Err(runtime("a child is destroyed"));
        };
        if node.parent_locked {
            return Err(runtime(format!(
                "cannot put {} in it: its parent is locked",
                node.name
            )));
        }
        let verdict = crate::api::must_parent(node.class.name(), class.name());
        if !allowed(&verdict) {
            return Err(runtime(format!(
                "cannot put {} in it: {}",
                node.name,
                verdict.reason()
            )));
        }
        if children.iter().filter(|&&other| other == child).count() > 1 {
            return Err(runtime(format!("{} is in its list twice", node.name)));
        }
    }
    if let Some(parent) = parent {
        let Some(node) = world.node(parent) else {
            return Err(runtime("cannot set Parent: the new parent is destroyed"));
        };
        let verdict = crate::api::must_parent(class.name(), node.class.name());
        if !allowed(&verdict) {
            return Err(runtime(format!("cannot set Parent: {}", verdict.reason())));
        }
        if children
            .iter()
            .any(|&child| child == parent || world.instances().is_descendant_of(parent, child))
        {
            return Err(runtime(
                "cannot set Parent: its parent is inside one of its children",
            ));
        }
    }
    Ok(())
}

fn put_component(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    handle: &AnyUserData,
    target: SpecTarget,
    descriptor: AnyUserData,
    values: Option<Table>,
) -> mlua::Result<()> {
    match target {
        SpecTarget::Builtin(kind) => {
            if !ctx.world.borrow().instances().has_builtin(id, kind) {
                add_builtin(lua, ctx, id, kind, values)?;
                return Ok(());
            }
            let Some(values) = values else {
                return Ok(());
            };
            let Value::UserData(component) = builtin_value(lua, ctx, id, kind)? else {
                return Ok(());
            };
            let source: Value = values.get("Source")?;
            let sized =
                !values.get::<Value>("Shape")?.is_nil() || !values.get::<Value>("Size")?.is_nil();
            if kind == ComponentKind::Collider {
                if !source.is_nil() {
                    component.set("Source", source)?;
                } else if sized {
                    component.set("Source", "Primitive")?;
                }
            }
            for pair in values.pairs::<String, Value>() {
                let (key, value) = pair?;
                if kind == ComponentKind::Collider && key == "Source" {
                    continue;
                }
                component.set(key, value)?;
            }
            Ok(())
        }
        SpecTarget::User(_) => {
            if handle.call_method::<bool>("HasComponent", descriptor.clone())? {
                if let Some(values) = values {
                    let component: AnyUserData = handle.call_method("GetComponent", descriptor)?;
                    component.call_method::<()>("Set", values)?;
                }
            } else {
                handle.call_method::<Value>("AddComponent", (descriptor, values))?;
            }
            Ok(())
        }
    }
}
