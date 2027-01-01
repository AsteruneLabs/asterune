use std::sync::Arc;

use mlua::{
    AnyUserData, IntoLua, Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value,
};

pub(crate) use super::handle::handle_value;
use super::values::{field_to_lua, lua_type_name};
use crate::instance::ecs::{
    ComponentDef, ComponentError, ComponentKey, DefinitionMessage, DefinitionStatus, EnumMembers,
    FieldDef, FieldType, FieldValue,
};
use crate::instance::{InstanceArena, InstanceId};
use crate::phase;
use crate::scripting::context::{Ctx, KeyedSignal};
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::instances::tree::{InstanceRef, instance_value};
use crate::scripting::instances::universal::{InstanceHandle, keyed_instance_hub};
use crate::scripting::objects::builtin;
use crate::scripting::parallel::gate::{Access, check_phase};
use crate::scripting::signals::{Hub, LuaSignal, VmFunction, new_hub};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum ComponentSignal {
    Added,
    Removed,
    Changed,
}

impl ComponentSignal {
    fn member(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Removed => "Removed",
            Self::Changed => "Changed",
        }
    }
}

pub(crate) fn error(error: ComponentError) -> mlua::Error {
    mlua::Error::runtime(error)
}

#[derive(Clone)]
pub(crate) struct LuaComponentDef {
    pub(crate) ctx: Arc<Ctx>,
    pub(crate) name: Arc<str>,
}

pub(crate) fn shared_ctx(lua: &Lua, ctx: &Ctx) -> Arc<Ctx> {
    struct SharedCtx(Arc<Ctx>);
    if let Some(shared) = lua.app_data_ref::<SharedCtx>() {
        return Arc::clone(&shared.0);
    }
    let shared = Arc::new(ctx.clone());
    lua.set_app_data(SharedCtx(Arc::clone(&shared)));
    shared
}

pub(crate) fn definition_value(lua: &Lua, ctx: &Ctx, name: &str) -> mlua::Result<Value> {
    const CACHE: &str = "asterune_component_definitions";
    let cache: Table = match lua.named_registry_value::<Value>(CACHE)? {
        Value::Table(cache) => cache,
        _ => {
            let cache = lua.create_table()?;
            lua.set_named_registry_value(CACHE, &cache)?;
            cache
        }
    };
    if let Value::UserData(found) = cache.get::<Value>(name)? {
        return Ok(Value::UserData(found));
    }
    let value = LuaComponentDef {
        ctx: shared_ctx(lua, ctx),
        name: Arc::from(name),
    }
    .into_lua(lua)?;
    cache.set(name, &value)?;
    Ok(value)
}

pub(crate) fn is_definition_value(value: &Value) -> bool {
    matches!(value, Value::UserData(data) if data.is::<LuaComponentDef>())
}

pub(crate) fn cross_state(to: &Lua, ctx: &Ctx, value: &Value) -> Option<Value> {
    let Value::UserData(data) = value else {
        return None;
    };
    let def = data.borrow::<LuaComponentDef>().ok()?;
    definition_value(to, ctx, &def.name).ok()
}

pub(crate) fn component_name(value: &Value, member: &str) -> mlua::Result<Arc<str>> {
    match value {
        Value::String(name) => Ok(Arc::from(name.to_str()?.as_ref())),
        Value::UserData(data) => match data.borrow::<LuaComponentDef>() {
            Ok(def) => Ok(Arc::clone(&def.name)),
            Err(_) => Err(not_a_component(member, value)),
        },
        _ => Err(not_a_component(member, value)),
    }
}

pub(crate) fn not_a_component(member: &str, value: &Value) -> mlua::Error {
    mlua::Error::runtime(format!(
        "{member} expects a component: a definition (require(game.Shared.Components.Vitality)) \
         or a component's name (\"Vitality\"), got a {}",
        lua_type_name(value)
    ))
}

pub(crate) fn defined(
    arena: &InstanceArena,
    name: &str,
) -> Result<(ComponentKey, Arc<ComponentDef>), ComponentError> {
    let key = arena
        .component_key(name)
        .ok_or_else(|| ComponentError::Unknown {
            name: name.to_owned(),
        })?;
    let def =
        arena
            .components()
            .definition(key)
            .cloned()
            .ok_or_else(|| ComponentError::Undefined {
                component: name.to_owned(),
            })?;
    Ok((key, def))
}

pub(crate) fn instance_name(arena: &InstanceArena, id: InstanceId) -> String {
    arena
        .get_including_destroyed(id)
        .map(|node| node.name.clone())
        .unwrap_or_else(|| "a destroyed instance".to_owned())
}

pub(crate) fn field_index(def: &ComponentDef, field: &str) -> Result<usize, ComponentError> {
    def.field_index(field)
        .ok_or_else(|| ComponentError::UnknownField {
            component: def.name.clone(),
            field: field.to_owned(),
            fields: def
                .fields
                .iter()
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        })
}

pub(crate) fn field_writes(
    def: &ComponentDef,
    table: &Table,
) -> mlua::Result<Vec<(usize, FieldValue)>> {
    resolve_writes(def, pending_writes(&def.name, table)?)
}

pub(crate) struct PendingWrites(Vec<(mlua::String, Value, Option<InstanceRef>)>);

pub(crate) fn pending_writes(component: &str, table: &Table) -> mlua::Result<PendingWrites> {
    let mut pending = Vec::new();
    for pair in table.clone().pairs::<Value, Value>() {
        let (key, value) = pair?;
        let Value::String(key) = key else {
            return Err(mlua::Error::runtime(format!(
                "{component}'s fields are named: {{ Current = 50 }}, and one is keyed by a {}",
                lua_type_name(&key)
            )));
        };
        let resolved = super::values::resolve_instance(&value);
        pending.push((key, value, resolved));
    }
    Ok(PendingWrites(pending))
}

pub(crate) fn resolve_writes(
    def: &ComponentDef,
    pending: PendingWrites,
) -> mlua::Result<Vec<(usize, FieldValue)>> {
    let mut writes = Vec::with_capacity(pending.0.len());
    for (key, value, resolved) in pending.0 {
        let index = field_index(def, &key.to_str()?).map_err(error)?;
        let value =
            super::values::field_from_lua_resolved(&def.name, &def.fields[index], &value, resolved)
                .map_err(error)?;
        writes.push((index, value));
    }
    writes.sort_by_key(|(index, _)| *index);
    Ok(writes)
}

fn definition_hub(ctx: &Ctx, name: &Arc<str>, signal: ComponentSignal) -> mlua::Result<Hub> {
    {
        let mut world = ctx.world.borrow_mut();
        let arena = world.instances_mut();
        let key = arena.component_key(name).ok_or_else(|| {
            error(ComponentError::Unknown {
                name: name.to_string(),
            })
        })?;
        arena.observe_component(key);
    }
    Ok(ctx
        .component_signals
        .borrow_mut()
        .entry((Arc::clone(name), signal))
        .or_insert_with(new_hub)
        .clone())
}

impl UserData for LuaComponentDef {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Component");
        fields.add_field_method_get("Name", |_, this| Ok(this.name.to_string()));
        fields.add_field_method_get("Version", |_, this| {
            let world = this.ctx.world.borrow();
            Ok(defined(world.instances(), &this.name)
                .map_err(error)?
                .1
                .version())
        });
        for signal in [
            ComponentSignal::Added,
            ComponentSignal::Removed,
            ComponentSignal::Changed,
        ] {
            fields.add_field_method_get(signal.member(), move |_, this| {
                check_phase("Component", signal.member(), Access::Read)?;
                Ok(LuaSignal {
                    hub: definition_hub(&this.ctx, &this.name, signal)?,
                })
            });
        }
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_function(
            MetaMethod::Call,
            |lua, (this, values): (mlua::AnyUserData, Option<Table>)| {
                let (ctx, name) = {
                    let def = this.borrow::<Self>()?;
                    (Arc::clone(&def.ctx), Arc::clone(&def.name))
                };
                crate::scripting::objects::spec::user_spec(lua, &ctx, this, name, values)
            },
        );
        methods.add_method("GetFields", |lua, this, ()| {
            let def = {
                let world = this.ctx.world.borrow();
                defined(world.instances(), &this.name).map_err(error)?.1
            };
            let list = lua.create_table()?;
            for field in &def.fields {
                list.push(field_info(lua, &this.ctx, field)?)?;
            }
            Ok(list)
        });
        methods.add_method(
            "SetMigration",
            |lua, this, migrate: Option<mlua::Function>| {
                check_phase("Component", "SetMigration", Access::Write)?;
                match migrate {
                    Some(migrate) => {
                        this.ctx
                            .component_migrations
                            .borrow_mut()
                            .insert(Arc::clone(&this.name), VmFunction::new(lua, migrate));
                        run_migrations(&this.ctx);
                    }
                    None => {
                        this.ctx
                            .component_migrations
                            .borrow_mut()
                            .remove(&this.name);
                    }
                }
                Ok(())
            },
        );
        methods.add_method("GetInstances", |lua, this, ()| {
            let ids = {
                let world = this.ctx.world.borrow();
                let arena = world.instances();
                match arena.component_key(&this.name) {
                    Some(key) => arena.component_instances(key),
                    None => Vec::new(),
                }
            };
            let list = lua.create_table_with_capacity(ids.len(), 0)?;
            for id in ids {
                list.push(instance_value(lua, &this.ctx, id)?)?;
            }
            Ok(list)
        });
        methods.add_meta_function(MetaMethod::Eq, |_, (a, b): (AnyUserData, AnyUserData)| {
            if a.to_pointer() == b.to_pointer() {
                return Ok(true);
            }
            let (Ok(a), Ok(b)) = (a.borrow::<LuaComponentDef>(), b.borrow::<LuaComponentDef>())
            else {
                return Ok(false);
            };
            Ok(a.name == b.name)
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(this.name.to_string())
        });
    }
}

fn field_info(lua: &Lua, ctx: &Ctx, field: &FieldDef) -> mlua::Result<Table> {
    let info = type_info(lua, &field.ty)?;
    info.set("Name", field.name.as_str())?;
    info.set(
        "Default",
        field_to_lua(lua, ctx, &field.ty, &field.default)?,
    )?;
    info.set("Doc", field.doc.as_str())?;
    Ok(info)
}

fn type_info(lua: &Lua, ty: &FieldType) -> mlua::Result<Table> {
    let info = lua.create_table()?;
    info.set("Type", ty.name())?;
    match ty {
        FieldType::Number { min, max, step } => {
            info.set("Min", *min)?;
            info.set("Max", *max)?;
            info.set("Step", *step)?;
        }
        FieldType::Integer { min, max } => {
            info.set("Min", min.map(|v| v as f64))?;
            info.set("Max", max.map(|v| v as f64))?;
        }
        FieldType::String { max_length } => info.set("MaxLength", *max_length)?,
        FieldType::Enum(members) => {
            let list = lua.create_table()?;
            for name in members.names() {
                list.push(name)?;
            }
            info.set("Members", list)?;
            if let EnumMembers::Engine(name) = members {
                info.set("Enum", *name)?;
            }
        }
        FieldType::Ref { class, on_destroy } => {
            info.set("Class", class.as_deref())?;
            info.set("OnDestroy", on_destroy.name())?;
        }
        FieldType::List { item, max_items } => {
            info.set("Item", type_info(lua, item)?)?;
            info.set("MaxItems", *max_items)?;
        }
        FieldType::Map {
            key,
            value,
            max_items,
        } => {
            info.set("Key", type_info(lua, key)?)?;
            info.set("Value", type_info(lua, value)?)?;
            info.set("MaxItems", *max_items)?;
        }
        FieldType::Struct(fields) => {
            let list = lua.create_table()?;
            for field in fields.iter() {
                let entry = type_info(lua, &field.ty)?;
                entry.set("Name", field.name.as_str())?;
                list.push(entry)?;
            }
            info.set("Fields", list)?;
        }
        FieldType::Optional(inner) => info.set("Inner", type_info(lua, inner)?)?,
        FieldType::Buffer { max_bytes } => info.set("MaxBytes", *max_bytes)?,
        _ => {}
    }
    Ok(info)
}

pub(crate) fn present(
    arena: &InstanceArena,
    name: &str,
    id: InstanceId,
) -> Result<(ComponentKey, Arc<ComponentDef>), ComponentError> {
    let (key, def) = defined(arena, name)?;
    if !arena.has_component(id, key) {
        return Err(ComponentError::NotPresent {
            component: name.to_owned(),
            instance: instance_name(arena, id),
        });
    }
    Ok((key, def))
}

pub(crate) mod documented {
    use mlua::{Table, UserData, UserDataFields, UserDataMethods};

    use crate::instance::InstanceId;

    #[allow(dead_code)]
    pub(crate) struct LuaComponentHandle(pub(crate) InstanceId);

    impl UserData for LuaComponentHandle {
        fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
            fields.add_meta_field("__type", "ComponentHandle");
            fields.add_field_method_get("Instance", |_, _| -> mlua::Result<mlua::Value> {
                unreachable!("documentation only")
            });
        }

        fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
            methods.add_method("Get", |_, _, ()| -> mlua::Result<Table> {
                unreachable!("documentation only")
            });
            methods.add_method("Set", |_, _, values: Table| -> mlua::Result<()> {
                let _ = values;
                unreachable!("documentation only")
            });
        }
    }
}

pub(crate) fn add_component_methods<T: InstanceHandle, M: UserDataMethods<T>>(methods: &mut M) {
    methods.add_method(
        "AddComponent",
        |lua, this, (def, init): (Value, Option<Table>)| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            if let Some(kind) = builtin::builtin_kind(&def) {
                return builtin::add_builtin(lua, ctx, id, kind, init);
            }
            let name = component_name(&def, "AddComponent")?;
            {
                let pending = match &init {
                    Some(init) => Some(pending_writes(&name, init)?),
                    None => None,
                };
                let mut world = ctx.world.borrow_mut();
                let arena = world.instances_mut();
                let (key, def) = defined(arena, &name).map_err(error)?;
                let writes = match pending {
                    Some(pending) => resolve_writes(&def, pending)?,
                    None => Vec::new(),
                };
                let named: Vec<(&str, FieldValue)> = writes
                    .into_iter()
                    .map(|(index, value)| (def.fields[index].name.as_str(), value))
                    .collect();
                arena.add_component(id, key, &named).map_err(error)?;
            }
            handle_value(lua, ctx, id, &name)
        },
    );
    methods.add_method_fast_lookup::<builtin::LuaBuiltinDef, _, _>(
        "GetComponent",
        |lua, this, def, lookup| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let kind = def.kind;
            if kind == crate::instance::object::ComponentKind::Movement {
                return Ok(false);
            }
            let Some(stamp) = ctx.world.borrow().instances().builtin_stamp(id, kind) else {
                lookup.push_nil();
                return Ok(true);
            };
            let Some(key) = builtin::builtin_cache_key(id, kind) else {
                return Ok(false);
            };
            let Some(values) =
                lua.app_data_ref::<crate::scripting::instances::tree::InstanceValues>()
            else {
                return Ok(false);
            };
            Ok(lookup.try_push_userdata::<builtin::LuaBuiltinHandle>(
                &values.builtins,
                key,
                |handle| handle.id == id && handle.kind == kind && handle.stamp == stamp,
            ))
        },
        |lua, this, def: Value| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            if let Some(kind) = builtin::builtin_kind(&def) {
                return builtin::builtin_value(lua, ctx, id, kind);
            }
            let name = component_name(&def, "GetComponent")?;
            let present = {
                let world = ctx.world.borrow();
                let arena = world.instances();
                arena
                    .component_key(&name)
                    .is_some_and(|key| arena.has_component(id, key))
            };
            if present {
                handle_value(lua, ctx, id, &name)
            } else {
                Ok(Value::Nil)
            }
        },
    );
    methods.add_method("HasComponent", |_, this, def: Value| {
        let ctx = this.handle_ctx();
        let id = this.handle_id()?;
        if let Some(kind) = builtin::builtin_kind(&def) {
            return Ok(ctx.world.borrow().instances().has_builtin(id, kind));
        }
        let name = component_name(&def, "HasComponent")?;
        let world = ctx.world.borrow();
        let arena = world.instances();
        Ok(arena
            .component_key(&name)
            .is_some_and(|key| arena.has_component(id, key)))
    });
    methods.add_method(
        "FindFirstChildWithComponent",
        |lua, this, (def, recursive): (Value, Option<bool>)| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let found = {
                let world = ctx.world.borrow();
                let arena = world.instances();
                let has: Box<dyn Fn(InstanceId) -> bool> = match builtin::builtin_kind(&def) {
                    Some(kind) => Box::new(move |child| arena.has_builtin(child, kind)),
                    None => {
                        let name = component_name(&def, "FindFirstChildWithComponent")?;
                        match arena.component_key(&name) {
                            Some(key) => Box::new(move |child| arena.has_component(child, key)),
                            None => Box::new(|_| false),
                        }
                    }
                };
                if recursive.unwrap_or(false) {
                    arena.descendants(id).into_iter().find(|&child| has(child))
                } else {
                    arena
                        .child_ids(id)
                        .iter()
                        .copied()
                        .find(|&child| has(child))
                }
            };
            match found {
                Some(child) => crate::scripting::instances::tree::instance_value(lua, ctx, child),
                None => Ok(Value::Nil),
            }
        },
    );
    methods.add_method("RemoveComponent", |_, this, def: Value| {
        let ctx = this.handle_ctx();
        let id = this.handle_id()?;
        if let Some(kind) = builtin::builtin_kind(&def) {
            return builtin::remove_builtin(ctx, id, kind);
        }
        let name = component_name(&def, "RemoveComponent")?;
        let mut world = ctx.world.borrow_mut();
        let arena = world.instances_mut();
        match arena.component_key(&name) {
            Some(key) => arena.remove_component(id, key).map_err(error),
            None => Ok(false),
        }
    });
    methods.add_method("GetComponents", |lua, this, ()| {
        let ctx = this.handle_ctx();
        let id = this.handle_id()?;
        let names: Vec<String> = {
            let world = ctx.world.borrow();
            let arena = world.instances();
            arena
                .component_keys_of(id)
                .into_iter()
                .map(|key| arena.components().name(key).to_owned())
                .collect()
        };
        let builtins = ctx.world.borrow().instances().builtin_kinds(id);
        let list = lua.create_table_with_capacity(builtins.len() + names.len(), 0)?;
        for kind in builtins {
            list.push(builtin::LuaBuiltinDef { kind })?;
        }
        for name in names {
            list.push(definition_value(lua, ctx, &name)?)?;
        }
        Ok(list)
    });
    methods.add_method(
        "GetReferencing",
        |lua, this, (def, field): (Value, Option<String>)| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let name = component_name(&def, "GetReferencing")?;
            let holders = {
                let world = ctx.world.borrow();
                let arena = world.instances();
                let (key, def) = defined(arena, &name).map_err(error)?;
                let field = match &field {
                    Some(field) => {
                        let index = field_index(&def, field).map_err(error)?;
                        if !matches!(def.fields[index].ty, FieldType::Ref { .. }) {
                            return Err(mlua::Error::runtime(format!(
                                "{name}.{field} is a {} field, and GetReferencing follows \
                                 reference fields (Component.ref)",
                                def.fields[index].ty.name()
                            )));
                        }
                        Some(index)
                    }
                    None => {
                        if def.ref_fields().next().is_none() {
                            return Err(mlua::Error::runtime(format!(
                                "{name} has no reference fields, so nothing can reference an \
                                 instance through it. GetReferencing follows fields declared \
                                 with Component.ref"
                            )));
                        }
                        None
                    }
                };
                arena.referencing(id, key, field)
            };
            let list = lua.create_table_with_capacity(holders.len(), 0)?;
            for holder in holders {
                list.push(instance_value(lua, ctx, holder)?)?;
            }
            Ok(list)
        },
    );
    methods.add_method(
        "GetComponentChangedSignal",
        |_, this, (def, field): (Value, Option<String>)| {
            let ctx = this.handle_ctx();
            let id = this.handle_id()?;
            let name = component_name(&def, "GetComponentChangedSignal")?;
            {
                let mut world = ctx.world.borrow_mut();
                let arena = world.instances_mut();
                let (key, def) = defined(arena, &name).map_err(error)?;
                if let Some(field) = &field {
                    field_index(&def, field).map_err(error)?;
                }
                arena.observe_component(key);
            }
            let key = match field {
                Some(field) => format!("{name}.{field}"),
                None => name.to_string(),
            };
            Ok(LuaSignal {
                hub: keyed_instance_hub(ctx, id, KeyedSignal::Component, key),
            })
        },
    );
}

pub(crate) fn require_definition(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    let (name, status) = {
        let mut world = ctx.world.borrow_mut();
        let arena = world.instances_mut();
        if !phase::in_parallel() {
            let messages = arena.sync_component_definitions();
            drop(world);
            ctx.report_definition_messages(&messages);
            world = ctx.world.borrow_mut();
        }
        let arena = world.instances();
        let name = arena
            .get(id)
            .map(|node| node.name.clone())
            .ok_or_else(|| mlua::Error::runtime("ComponentDefinition is destroyed"))?;
        (name, arena.definition_status(id).cloned())
    };
    match status {
        Some(DefinitionStatus::Defined) => definition_value(lua, ctx, &name),
        Some(DefinitionStatus::Error(text)) => Err(mlua::Error::runtime(format!(
            "the ComponentDefinition {name} cannot be required, because it defines nothing: {text}"
        ))),
        None => Err(mlua::Error::runtime(format!(
            "the ComponentDefinition {name} has not been read yet: require it after the \
             task.synchronize() that follows its creation"
        ))),
    }
}

pub(crate) fn install_component_global(lua: &Lua, globals: &Table) -> mlua::Result<()> {
    let component = lua.create_table()?;
    for member in [
        "define",
        "number",
        "integer",
        "boolean",
        "string",
        "enum",
        "vector2",
        "vector3",
        "color",
        "udim2",
        "transform",
        "ref",
        "list",
        "map",
        "struct",
        "optional",
        "buffer",
    ] {
        component.set(
            member,
            lua.create_function(move |_, _: mlua::MultiValue| -> mlua::Result<()> {
                Err(mlua::Error::runtime(format!(
                    "Component.{member} belongs in a ComponentDefinition's source, which the \
                     engine reads on its own. In a script, require the definition instead: local \
                     Vitality = require(game.Shared.Components.Vitality)"
                )))
            })?,
        )?;
    }
    component.set_readonly(true);
    globals.set("Component", component)
}

impl ScriptHost {
    pub fn report_definition_messages(&self, messages: &[DefinitionMessage]) {
        self.ctx.report_definition_messages(messages);
    }
}

impl Ctx {
    pub(crate) fn report_definition_messages(&self, messages: &[DefinitionMessage]) {
        use crate::scripting::ScriptLogLevel;
        for message in messages {
            let level = if message.error {
                ScriptLogLevel::Error
            } else {
                ScriptLogLevel::Warning
            };
            self.record_log(level, message.text.clone());
        }
    }

    pub(crate) fn sync_component_definitions(&self) {
        if phase::in_parallel() {
            return;
        }
        let messages = self
            .world
            .borrow_mut()
            .instances_mut()
            .sync_component_definitions();
        self.report_definition_messages(&messages);
    }
}

pub(crate) enum ComponentEvent {
    Added,
    Removed,
    Changed(u8),
}

pub(crate) fn component_event_hubs(
    ctx: &Ctx,
    target: InstanceId,
    key: ComponentKey,
    event: &ComponentEvent,
) -> Option<(Arc<str>, Option<String>, Vec<(Hub, bool)>)> {
    let (name, field) = {
        let world = ctx.world.borrow();
        let store = world.instances().components();
        if key.index() >= store.key_count() {
            return None;
        }
        let name: Arc<str> = Arc::from(store.name(key));
        let field = match event {
            ComponentEvent::Changed(index) => store
                .definition(key)
                .and_then(|def| def.fields.get(usize::from(*index)))
                .map(|field| field.name.clone()),
            _ => None,
        };
        (name, field)
    };
    let signal = match event {
        ComponentEvent::Added => ComponentSignal::Added,
        ComponentEvent::Removed => ComponentSignal::Removed,
        ComponentEvent::Changed(_) => ComponentSignal::Changed,
    };
    let mut hubs = Vec::new();
    if let Some(hub) = ctx
        .component_signals
        .borrow()
        .get(&(Arc::clone(&name), signal))
        .cloned()
    {
        hubs.push((hub, true));
    }
    if let (ComponentEvent::Changed(_), Some(field)) = (event, &field) {
        let keyed = ctx.keyed_instance_events.borrow();
        if let Some(keyed) = keyed.get(&(target, KeyedSignal::Component)) {
            for key in [format!("{name}.{field}"), name.to_string()] {
                if let Some(hub) = keyed.get(key.as_str()) {
                    hubs.push((hub.clone(), false));
                }
            }
        }
    }
    hubs.retain(|(hub, _)| {
        let hub = hub.borrow();
        !hub.listeners.is_empty() || !hub.waiters.is_empty() || !hub.parallel.is_empty()
    });
    (!hubs.is_empty()).then_some((name, field, hubs))
}

pub(crate) fn definition_signal_args(
    lua: &Lua,
    ctx: &Ctx,
    target: InstanceId,
    name: &Arc<str>,
    field: Option<&str>,
    event: &ComponentEvent,
) -> mlua::Result<Vec<Value>> {
    let instance = instance_value(lua, ctx, target)?;
    Ok(match event {
        ComponentEvent::Added => vec![instance, handle_value(lua, ctx, target, name)?],
        ComponentEvent::Removed => vec![instance],
        ComponentEvent::Changed(_) => vec![
            instance,
            Value::String(lua.create_string(field.unwrap_or_default())?),
        ],
    })
}

pub(crate) fn run_migrations(ctx: &Ctx) {
    let migrations: Vec<(Arc<str>, VmFunction)> = ctx
        .component_migrations
        .borrow()
        .iter()
        .map(|(name, migrate)| (Arc::clone(name), migrate.clone()))
        .collect();
    for (name, migrate) in migrations {
        let Some(lua) = migrate.vm() else { continue };
        let pending = {
            let mut world = ctx.world.borrow_mut();
            let arena = world.instances_mut();
            match arena.component_key(&name) {
                Some(key) if arena.components().pending_migrations(key) > 0 => {
                    arena.take_component_migrations(key)
                }
                _ => continue,
            }
        };
        for row in pending {
            let result = (|| -> mlua::Result<()> {
                let saved = lua.create_table()?;
                for (field, value) in &row.saved {
                    let any = FieldType::String {
                        max_length: usize::MAX,
                    };
                    saved.set(field.as_str(), field_to_lua(&lua, ctx, &any, value)?)?;
                }
                let instance = instance_value(&lua, ctx, row.id)?;
                let runner: mlua::Function = match lua
                    .named_registry_value("asterune_component_migrate")
                {
                    Ok(runner) => runner,
                    Err(_) => {
                        let runner = lua
                            .load(
                                r#"local migrate, saved, from, instance, name = ...
                                local fields = migrate(saved, from, instance)
                                if type(fields) == "table" then
                                    local handle = instance:GetComponent(name)
                                    if handle then handle:Set(fields) end
                                end"#,
                            )
                            .set_name("=component_migration")
                            .into_function()?;
                        lua.set_named_registry_value("asterune_component_migrate", runner.clone())?;
                        runner
                    }
                };
                runner.call::<()>((
                    migrate.function.clone(),
                    saved,
                    row.from,
                    instance,
                    name.as_ref(),
                ))
            })();
            if let Err(why) = result {
                ctx.record_log(
                    crate::scripting::ScriptLogLevel::Error,
                    format!("{name}'s migration from version {} failed: {why}", row.from),
                );
            }
        }
    }
}
