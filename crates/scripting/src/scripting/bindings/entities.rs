pub(crate) mod systems;
pub(crate) mod values;

use std::sync::Arc;

use asterune_entities::glam::Vec3;
use asterune_entities::{ComponentId, Entity};
use mlua::{
    Function, IntoLua, Lua, MetaMethod, MultiValue, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};

use self::systems::{LuaSystemBuilder, QuerySpec, caller_script, each_chunk_now};
use self::values::{component_id, component_name, entity_value, expect_entity, pack_table};
use crate::entities::script::{ScriptValue, encode};
use crate::entities::{EngineSystem, Entities, MeshAsset, MeshPart};
use crate::instance::InstanceId;
use crate::scripting::components::values::lua_type_name;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{InstanceRef, instance_ref};
use crate::scripting::signals::{Hub, LuaSignal, new_hub};
use crate::system_phase::SystemPhase;
use crate::world::World;

const MAX_SPAWN: usize = 10_000_000;

const MAX_BAKE_PARTS: usize = 16;

pub(crate) fn install_entities_global(lua: &Lua, globals: &Table, ctx: &Ctx) -> mlua::Result<()> {
    globals.set("Entity", values::builtin_table(lua)?)?;
    let library = lua.create_table()?;
    let c = ctx.clone();
    library.set(
        "spawn",
        lua.create_function(move |lua, args: MultiValue| spawn(lua, &c, args))?,
    )?;
    let c = ctx.clone();
    library.set(
        "despawn",
        lua.create_function(move |_, entity: Value| {
            let entity = expect_entity(&entity, "Entities.despawn")?;
            structural(&c, |world, deferred| match deferred {
                Some(buffer) => {
                    buffer.despawn(entity);
                    Ok(true)
                }
                None => Ok(world.entities_mut().world_mut().despawn(entity)),
            })
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "alive",
        lua.create_function(move |_, entity: Value| {
            let entity = expect_entity(&entity, "Entities.alive")?;
            Ok(c.world.borrow().entities().world().contains(entity))
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "has",
        lua.create_function(move |_, (entity, component): (Value, Value)| {
            let entity = expect_entity(&entity, "Entities.has")?;
            with_entities(&c, |entities, arena| {
                let id = component_id(&component, entities, arena, "Entities.has")?;
                Ok(entities.world().has_id(entity, id))
            })
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "get",
        lua.create_function(move |lua, (entity, component): (Value, Value)| {
            let entity = expect_entity(&entity, "Entities.get")?;
            get(lua, &c, entity, &component)
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "set",
        lua.create_function(
            move |lua, (entity, component, values): (Value, Value, Table)| {
                let entity = expect_entity(&entity, "Entities.set")?;
                set(lua, &c, entity, &component, &values)
            },
        )?,
    )?;
    let c = ctx.clone();
    library.set(
        "add",
        lua.create_function(
            move |_, (entity, component, values): (Value, Value, Option<Table>)| {
                let entity = expect_entity(&entity, "Entities.add")?;
                add(&c, entity, &component, values.as_ref())
            },
        )?,
    )?;
    let c = ctx.clone();
    library.set(
        "remove",
        lua.create_function(move |_, (entity, component): (Value, Value)| {
            let entity = expect_entity(&entity, "Entities.remove")?;
            let id = with_entities(&c, |entities, arena| {
                component_id(&component, entities, arena, "Entities.remove")
            })?;
            structural(&c, |world, deferred| match deferred {
                Some(buffer) => {
                    buffer.remove_id(entity, id);
                    Ok(true)
                }
                None => Ok(world.entities_mut().world_mut().remove_id(entity, id)),
            })
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "count",
        lua.create_function(move |_, owner: Option<Value>| {
            let world = c.world.borrow();
            Ok(match owner {
                None | Some(Value::Nil) => world.entities().len(),
                Some(value) => match instance_ref(&value) {
                    InstanceRef::Id(id) => world.entities().count_for(id),
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "Entities.count takes an owner instance, or nothing for every \
                             entity, got a {}",
                            lua_type_name(&value)
                        )));
                    }
                },
            })
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "query",
        lua.create_function(move |_, args: MultiValue| {
            let mut spec = QuerySpec::default();
            for value in args {
                component_name(&value, "Entities.query")?;
                spec.components.push(value);
            }
            if spec.components.is_empty() {
                return Err(mlua::Error::runtime(
                    "Entities.query takes the components entities must have: \
                     Entities.query(Entity.Transform, Entity.Velocity)",
                ));
            }
            Ok(LuaEntityQuery {
                ctx: c.clone(),
                spec,
            })
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "system",
        lua.create_function(move |lua, (name, options): (Value, Option<Table>)| {
            let Value::String(name) = &name else {
                return Err(mlua::Error::runtime(format!(
                    "Entities.system takes the system's name first (\"Steer\"), got a {}",
                    lua_type_name(&name)
                )));
            };
            let mut builder = LuaSystemBuilder {
                name: name.to_str()?.to_string(),
                phase: SystemPhase::BeforeSimulation,
                owner: None,
                group: None,
                spec: QuerySpec::default(),
                ctx: c.clone(),
                done: false,
            };
            let mut phase_given = false;
            if let Some(options) = options {
                for pair in options.pairs::<String, Value>() {
                    let (key, value) = pair?;
                    match key.as_str() {
                        "phase" => {
                            phase_given = true;
                            let phase = match &value {
                                Value::String(s) => s.to_str()?.to_string(),
                                other => lua_type_name(other),
                            };
                            builder.phase = SystemPhase::from_option(&phase).ok_or_else(|| {
                                mlua::Error::runtime(format!(
                                    "phase is \"BeforeAnimation\", \"BeforeSimulation\" (the \
                                     default), \"Update\", \"Render\", \
                                     \"PhysicsStep\" or \"AfterPhysicsStep\", not \
                                     {phase:?}"
                                ))
                            })?;
                        }
                        "owner" => {
                            builder.owner = match instance_ref(&value) {
                                InstanceRef::Id(id) => Some(id),
                                _ => {
                                    return Err(mlua::Error::runtime(format!(
                                        "owner is an instance (the system goes when it does), \
                                         got a {}",
                                        lua_type_name(&value)
                                    )));
                                }
                            }
                        }
                        "parallel" => match value {
                            Value::Boolean(false) => {}
                            Value::Boolean(true) => {
                                builder.group = Some(
                                    crate::scripting::parallel::groups::require_parallel_group(
                                        lua,
                                        "Entities.system with parallel = true",
                                    )?,
                                );
                            }
                            other => {
                                return Err(mlua::Error::runtime(format!(
                                    "parallel is true or false, got a {}",
                                    lua_type_name(&other)
                                )));
                            }
                        },
                        other => {
                            return Err(mlua::Error::runtime(format!(
                                "Entities.system has no option {other:?}; its options are \
                                 phase, owner and parallel"
                            )));
                        }
                    }
                }
            }
            if builder.group.is_some() {
                if phase_given {
                    return Err(mlua::Error::runtime(
                        "a parallel system runs at the parallel barrier, after BeforeSimulation \
                         and before physics, so it takes no phase",
                    ));
                }
                builder.phase = SystemPhase::Parallel;
            }
            Ok(builder)
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "events",
        lua.create_function(move |lua, name: String| events(lua, &c, name))?,
    )?;
    let c = ctx.clone();
    library.set(
        "bake",
        lua.create_function(move |_, model: Value| bake(&c, &model))?,
    )?;
    let c = ctx.clone();
    library.set(
        "mesh",
        lua.create_function(
            move |lua, (shape, size, color): (Value, Value, Option<Value>)| {
                mesh(lua, &c, shape, &size, color.as_ref())
            },
        )?,
    )?;
    let c = ctx.clone();
    library.set(
        "template",
        lua.create_function(move |_, (model, options): (Value, Option<Table>)| {
            template(&c, &model, options.as_ref())
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "promote",
        lua.create_function(move |lua, entity: Value| {
            let entity = expect_entity(&entity, "Entities.promote")?;
            let model = c.world.borrow_mut().promote_entity(entity, true);
            match model {
                Some(model) => crate::scripting::instances::tree::instance_value(lua, &c, model),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "demote",
        lua.create_function(move |_, value: Value| {
            let entity = match values::entity_of(&value) {
                Some(entity) => Some(entity),
                None => match instance_ref(&value) {
                    InstanceRef::Id(id) => c.world.borrow().entities().promoted_entity(id),
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "Entities.demote takes a promoted entity or the instance it was \
                             promoted to, got a {}",
                            lua_type_name(&value)
                        )));
                    }
                },
            };
            Ok(entity.is_some_and(|entity| c.world.borrow_mut().demote_entity(entity)))
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "promoted",
        lua.create_function(move |lua, value: Value| {
            if let Some(entity) = values::entity_of(&value) {
                let model = c.world.borrow().entities().promoted_instance(entity);
                return match model {
                    Some(model) => {
                        crate::scripting::instances::tree::instance_value(lua, &c, model)
                    }
                    None => Ok(Value::Nil),
                };
            }
            match instance_ref(&value) {
                InstanceRef::Id(id) => Ok(c
                    .world
                    .borrow()
                    .entities()
                    .promoted_entity(id)
                    .map_or(Value::Nil, entity_value)),
                _ => Err(mlua::Error::runtime(format!(
                    "Entities.promoted takes an entity (answering the instance it is promoted \
                     to) or an instance (answering the entity it stands for), got a {}",
                    lua_type_name(&value)
                ))),
            }
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "override",
        lua.create_function(move |lua, (name, options): (Value, Option<Table>)| {
            let (system, holder) =
                override_target(lua, &name, options.as_ref(), "Entities.override")?;
            c.world
                .borrow_mut()
                .entities_mut()
                .override_engine_system(system, holder);
            Ok(())
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "restore",
        lua.create_function(move |lua, (name, options): (Value, Option<Table>)| {
            let (system, holder) =
                override_target(lua, &name, options.as_ref(), "Entities.restore")?;
            Ok(c.world
                .borrow_mut()
                .entities_mut()
                .restore_engine_system(system, holder))
        })?,
    )?;
    let c = ctx.clone();
    library.set(
        "overridden",
        lua.create_function(move |_, name: Value| {
            let system = engine_system(&name, "Entities.overridden")?;
            Ok(!c.world.borrow().entities().engine_system_enabled(system))
        })?,
    )?;
    library.set_readonly(true);
    globals.set("Entities", library)
}

fn engine_system(name: &Value, what: &str) -> mlua::Result<EngineSystem> {
    let names = || {
        EngineSystem::ALL
            .map(|s| format!("{:?}", s.name()))
            .join(", ")
    };
    let Value::String(text) = name else {
        return Err(mlua::Error::runtime(format!(
            "{what} takes an engine system's name ({}), got a {}",
            names(),
            lua_type_name(name)
        )));
    };
    let text = text.to_str()?;
    EngineSystem::from_name(&text).ok_or_else(|| {
        mlua::Error::runtime(format!(
            "{what}: there is no engine system {:?}; they are {}",
            &*text,
            names()
        ))
    })
}

fn override_target(
    lua: &Lua,
    name: &Value,
    options: Option<&Table>,
    what: &str,
) -> mlua::Result<(EngineSystem, InstanceId)> {
    if crate::phase::in_parallel() {
        return Err(mlua::Error::runtime(format!(
            "{what} changes the frame's schedule, so it is called outside the parallel phase"
        )));
    }
    let system = engine_system(name, what)?;
    if let Some(options) = options {
        for pair in options.pairs::<String, Value>() {
            let (key, _) = pair?;
            if key != "owner" {
                return Err(mlua::Error::runtime(format!(
                    "{what} has no option {key:?}; its one option is owner"
                )));
            }
        }
    }
    Ok((system, owner_of(lua, options, what)?))
}

fn template(ctx: &Ctx, model: &Value, options: Option<&Table>) -> mlua::Result<u32> {
    let InstanceRef::Id(model) = instance_ref(model) else {
        return Err(mlua::Error::runtime(format!(
            "Entities.template takes the Model entities are promoted to, got a {}",
            lua_type_name(model)
        )));
    };
    let mut template = crate::entities::PromotionTemplate {
        model,
        within: 0.0,
        beyond: 0.0,
        limit: 0,
    };
    let mut beyond = None;
    if let Some(options) = options {
        for pair in options.pairs::<String, Value>() {
            let (key, value) = pair?;
            let number = |value: &Value| -> mlua::Result<f32> {
                match value {
                    Value::Number(n) if n.is_finite() && *n >= 0.0 => Ok(*n as f32),
                    Value::Integer(n) if *n >= 0 => Ok(*n as f32),
                    other => Err(mlua::Error::runtime(format!(
                        "Entities.template's {key} is a number of at least 0, got {}",
                        match other {
                            Value::Number(n) => n.to_string(),
                            other => lua_type_name(other),
                        }
                    ))),
                }
            };
            match key.as_str() {
                "within" => template.within = number(&value)?,
                "beyond" => beyond = Some(number(&value)?),
                "limit" => template.limit = number(&value)?.min(u32::MAX as f32) as u32,
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "Entities.template has no option {other:?}; its options are within, \
                         beyond and limit"
                    )));
                }
            }
        }
    }
    template.beyond = beyond.unwrap_or(template.within * 1.25);
    if template.beyond < template.within {
        return Err(mlua::Error::runtime(format!(
            "Entities.template: beyond ({}) is where a promoted entity is demoted, so it is at \
             least within ({})",
            template.beyond, template.within
        )));
    }
    let mut world = ctx.world.borrow_mut();
    if !matches!(
        world.node(model).map(|n| n.class),
        Some(crate::instance::ClassId::Object)
    ) {
        return Err(mlua::Error::runtime(
            "Entities.template takes an Object (kept out of world, in storage)",
        ));
    }
    Ok(world.entities_mut().add_template(template))
}

fn with_entities<R>(
    ctx: &Ctx,
    f: impl FnOnce(&mut Entities, &crate::instance::InstanceArena) -> mlua::Result<R>,
) -> mlua::Result<R> {
    let mut world = ctx.world.borrow_mut();
    let (entities, instances) = world.entities_with_instances();
    f(entities, instances)
}

fn structural<R>(
    ctx: &Ctx,
    f: impl FnOnce(&mut World, Option<&mut asterune_entities::CommandBuffer>) -> mlua::Result<R>,
) -> mlua::Result<R> {
    if crate::phase::in_parallel() {
        return Err(mlua::Error::runtime(
            "entities are spawned, despawned, added to and taken from outside the parallel \
             phase: in a parallel system, despawn with chunk:despawn(i), and spawn from a \
             serial system or a script",
        ));
    }
    let mut world = ctx.world.borrow_mut();
    let mut scripts = ctx.entity_scripts.borrow_mut();
    if scripts.running > 0 {
        f(&mut world, Some(&mut scripts.deferred))
    } else {
        drop(scripts);
        f(&mut world, None)
    }
}

fn owner_of(lua: &Lua, options: Option<&Table>, what: &str) -> mlua::Result<InstanceId> {
    if let Some(options) = options {
        let value: Value = options.raw_get("owner")?;
        if !value.is_nil() {
            return match instance_ref(&value) {
                InstanceRef::Id(id) => Ok(id),
                _ => Err(mlua::Error::runtime(format!(
                    "{what}'s owner is an instance (its entities go when it does), got a {}",
                    lua_type_name(&value)
                ))),
            };
        }
    }
    caller_script(lua).ok_or_else(|| {
        mlua::Error::runtime(format!("{what} needs an owner here: {{ owner = script }}"))
    })
}

struct SpawnPart {
    id: ComponentId,
    bytes: Vec<u8>,
    each: Option<Function>,
}

fn put(
    parts: &mut Vec<SpawnPart>,
    entities: &mut Entities,
    id: ComponentId,
    values: Option<&Table>,
    each: Option<Function>,
) -> mlua::Result<()> {
    let mut bytes = entities.default_bytes(id).to_vec();
    if let Some(values) = values {
        let info = entities.world().registry().info(id).clone();
        pack_table(&info, values, &mut bytes)?;
    }
    match parts.iter_mut().find(|p| p.id == id) {
        Some(part) => {
            if values.is_some() {
                part.bytes = bytes;
            }
            if each.is_some() {
                part.each = each;
            }
        }
        None => parts.push(SpawnPart { id, bytes, each }),
    }
    Ok(())
}

fn add_recipe(parts: &mut Vec<SpawnPart>, recipe: &LuaRecipe) {
    for (id, bytes) in &recipe.components {
        match parts.iter_mut().find(|p| p.id == *id) {
            Some(part) => part.bytes.clone_from(bytes),
            None => parts.push(SpawnPart {
                id: *id,
                bytes: bytes.clone(),
                each: None,
            }),
        }
    }
}

fn spawn(lua: &Lua, ctx: &Ctx, args: MultiValue) -> mlua::Result<Value> {
    let mut args = args.into_iter();
    let first = args.next().unwrap_or(Value::Nil);
    let (count, init, options) = match first {
        Value::Integer(_) | Value::Number(_) => {
            let count = match first {
                Value::Integer(n) => n as f64,
                Value::Number(n) => n,
                _ => unreachable!(),
            };
            if !(0.0..=MAX_SPAWN as f64).contains(&count) || count.fract() != 0.0 {
                return Err(mlua::Error::runtime(format!(
                    "Entities.spawn makes 0 to {MAX_SPAWN} entities at once, not {count}"
                )));
            }
            (
                Some(count as usize),
                args.next().unwrap_or(Value::Nil),
                args.next(),
            )
        }
        other => (None, other, args.next()),
    };
    let options = match options {
        None | Some(Value::Nil) => None,
        Some(Value::Table(t)) => Some(t),
        Some(other) => {
            return Err(mlua::Error::runtime(format!(
                "Entities.spawn's options are a table ({{ owner = script }}), got a {}",
                lua_type_name(&other)
            )));
        }
    };
    let owner = owner_of(lua, options.as_ref(), "Entities.spawn")?;
    let server_mode = match options
        .as_ref()
        .map(|o| o.raw_get::<Value>("mode"))
        .transpose()?
    {
        None | Some(Value::Nil) => false,
        Some(Value::String(mode)) => {
            match crate::entities::net::NetMode::from_name(&mode.to_str()?) {
                Some(crate::entities::net::NetMode::Local) => false,
                Some(crate::entities::net::NetMode::Server) => {
                    if ctx.world.borrow().data_model.context()
                        == crate::datamodel::RuntimeContext::Client
                    {
                        return Err(mlua::Error::runtime(
                            "Entities.spawn: only the server makes Server entities; a client's are \
                         Local",
                        ));
                    }
                    true
                }
                Some(crate::entities::net::NetMode::Saved) => {
                    return Err(mlua::Error::runtime(
                        "Entities.spawn: Saved entities come from the place file (a Foliage's \
                     placements); a script's are Local or Server",
                    ));
                }
                None => {
                    return Err(mlua::Error::runtime(format!(
                        "Entities.spawn's mode is \"Local\" (the default) or \"Server\", not {:?}",
                        &*mode.to_str()?
                    )));
                }
            }
        }
        Some(other) => {
            return Err(mlua::Error::runtime(format!(
                "Entities.spawn's mode is \"Local\" or \"Server\", got a {}",
                lua_type_name(&other)
            )));
        }
    };
    let mut parts: Vec<SpawnPart> = Vec::new();
    with_entities(ctx, |entities, arena| {
        match &init {
            Value::UserData(data) if data.is::<LuaRecipe>() => {
                add_recipe(&mut parts, &*data.borrow::<LuaRecipe>()?);
            }
            Value::Table(table) => {
                for value in table.sequence_values::<Value>() {
                    match value? {
                        Value::UserData(data) if data.is::<LuaRecipe>() => {
                            add_recipe(&mut parts, &*data.borrow::<LuaRecipe>()?);
                        }
                        other => {
                            return Err(mlua::Error::runtime(format!(
                                "Entities.spawn's list part holds recipes (Entities.bake), \
                                 got a {}",
                                lua_type_name(&other)
                            )));
                        }
                    }
                }
                for pair in table.pairs::<Value, Value>() {
                    let (key, value) = pair?;
                    if matches!(key, Value::Integer(_) | Value::Number(_)) {
                        continue;
                    }
                    let id = component_id(&key, entities, arena, "Entities.spawn")?;
                    match value {
                        Value::Table(values) => put(&mut parts, entities, id, Some(&values), None)?,
                        Value::Boolean(true) => put(&mut parts, entities, id, None, None)?,
                        Value::Function(f) => put(&mut parts, entities, id, None, Some(f))?,
                        other => {
                            let name = entities.world().registry().info(id).name.clone();
                            return Err(mlua::Error::runtime(format!(
                                "Entities.spawn: {name}'s value is a table of its fields, a \
                                 function(i) that answers one, or true for its defaults; got \
                                 a {}",
                                lua_type_name(&other)
                            )));
                        }
                    }
                }
            }
            other => {
                return Err(mlua::Error::runtime(format!(
                    "Entities.spawn takes the components to give, \
                     {{ [Entity.Transform] = {{ position = ... }} }}, got a {}",
                    lua_type_name(other)
                )));
            }
        }
        Ok(())
    })?;
    let replicated = crate::entities::BuiltinIds::REPLICATED;
    if parts.iter().any(|p| p.id == replicated) {
        return Err(mlua::Error::runtime(
            "Entities.spawn: Replicated is the server's to give (mode = \"Server\")",
        ));
    }
    if parts.len() > 31 {
        return Err(mlua::Error::runtime("an entity has at most 32 components"));
    }
    {
        let world = ctx.world.borrow();
        let mut ids: Vec<ComponentId> = parts.iter().map(|p| p.id).collect();
        if server_mode {
            ids.push(replicated);
        }
        if !world.entities().world().fits(&ids) {
            return Err(mlua::Error::runtime(format!(
                "Entities.spawn: an entity holds at most {} fields over all its components, \
                 and these have more",
                asterune_entities::MAX_COLUMNS
            )));
        }
    }
    let n = count.unwrap_or(1);
    let mut each_bytes: Vec<Vec<u8>> = Vec::new();
    for part in &parts {
        let Some(each) = &part.each else {
            each_bytes.push(Vec::new());
            continue;
        };
        let info = ctx
            .world
            .borrow()
            .entities()
            .world()
            .registry()
            .info(part.id)
            .clone();
        let size = part.bytes.len();
        let mut bytes = Vec::with_capacity(size * n);
        for i in 0..n {
            bytes.extend_from_slice(&part.bytes);
            let values: Value = each.call(i + 1)?;
            match values {
                Value::Table(values) => {
                    pack_table(&info, &values, &mut bytes[i * size..(i + 1) * size])?;
                }
                Value::Nil => {}
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "Entities.spawn: {}'s function answers a table of its fields, got a {}",
                        info.name,
                        lua_type_name(&other)
                    )));
                }
            }
        }
        each_bytes.push(bytes);
    }
    let made = structural(ctx, |world, deferred| {
        let entities = world.entities_mut();
        let owner = entities.owner_for(owner);
        let mut row: Vec<(ComponentId, &[u8])> = Vec::with_capacity(parts.len() + 1);
        let mut last = Entity::NULL;
        let mut deferred = deferred;
        let ids: Vec<[u8; 4]> = if server_mode {
            (0..n)
                .map(|_| entities.publisher_mut().assign().to_le_bytes())
                .collect()
        } else {
            Vec::new()
        };
        for i in 0..n {
            row.clear();
            for (part, each) in parts.iter().zip(&each_bytes) {
                let size = part.bytes.len();
                row.push((
                    part.id,
                    if part.each.is_some() {
                        &each[i * size..(i + 1) * size]
                    } else {
                        &part.bytes
                    },
                ));
            }
            if server_mode {
                row.push((replicated, &ids[i]));
            }
            match deferred.as_deref_mut() {
                Some(buffer) => buffer.spawn_dynamic(owner, &row),
                None => last = entities.world_mut().spawn_dynamic(owner, &row),
            }
        }
        Ok(last)
    })?;
    Ok(match count {
        Some(n) => Value::Number(n as f64),
        None if made.is_null() => Value::Nil,
        None => entity_value(made),
    })
}

const INLINE_COMPONENT: usize = 256;

fn packed_buffer<'a>(
    size: usize,
    inline: &'a mut [u8; INLINE_COMPONENT],
    heap: &'a mut Vec<u8>,
) -> &'a mut [u8] {
    if size <= INLINE_COMPONENT {
        &mut inline[..size]
    } else {
        heap.resize(size, 0);
        &mut heap[..]
    }
}

fn read_component(
    world: &asterune_entities::EntityWorld,
    entity: Entity,
    id: asterune_entities::ComponentId,
    info: &asterune_entities::ComponentInfo,
    bytes: &mut [u8],
) {
    for (index, field) in info.fields.iter().enumerate() {
        let size = field.kind.size();
        world.read_field_raw(
            entity,
            id,
            index as u16,
            &mut bytes[field.offset..field.offset + size],
        );
    }
}

fn get(lua: &Lua, ctx: &Ctx, entity: Entity, component: &Value) -> mlua::Result<Value> {
    let mut inline = [0u8; INLINE_COMPONENT];
    let mut heap = Vec::new();
    let mut size = 0;
    let lookup = with_entities(ctx, |entities, arena| {
        let id = component_id(component, entities, arena, "Entities.get")?;
        let world = entities.world();
        if !world.has_id(entity, id) {
            return Ok(None);
        }
        let info = world.registry().info(id);
        size = info.size;
        read_component(
            world,
            entity,
            id,
            info,
            packed_buffer(size, &mut inline, &mut heap),
        );
        Ok(Some(values::cached_plan(lua, info)))
    })?;
    let Some(lookup) = lookup else {
        return Ok(Value::Nil);
    };
    let plan = values::plan_of(lua, lookup)?;
    let bytes = packed_buffer(size, &mut inline, &mut heap);
    Ok(Value::Table(values::unpack_plan(lua, &plan, bytes)?))
}

fn set(
    lua: &Lua,
    ctx: &Ctx,
    entity: Entity,
    component: &Value,
    values: &Table,
) -> mlua::Result<bool> {
    let mut inline = [0u8; INLINE_COMPONENT];
    let mut heap = Vec::new();
    let mut size = 0;
    let found = with_entities(ctx, |entities, arena| {
        let id = component_id(component, entities, arena, "Entities.set")?;
        let world = entities.world();
        if !world.has_id(entity, id) {
            return Ok(None);
        }
        let info = world.registry().info(id);
        size = info.size;
        read_component(
            world,
            entity,
            id,
            info,
            packed_buffer(size, &mut inline, &mut heap),
        );
        Ok(Some((id, values::cached_plan(lua, info))))
    })?;
    let Some((id, lookup)) = found else {
        return Ok(false);
    };
    let plan = values::plan_of(lua, lookup)?;
    let bytes = packed_buffer(size, &mut inline, &mut heap);
    let given = values::pack_plan(&plan, values, bytes)?;
    with_entities(ctx, |entities, _| {
        let world = entities.world_mut();
        if !world.has_id(entity, id) {
            return Ok(false);
        }
        for (index, field) in plan.info.fields.iter().enumerate() {
            if given & (1 << index) == 0 {
                continue;
            }
            let size = field.kind.size();
            world.write_field_raw(
                entity,
                id,
                index as u16,
                &bytes[field.offset..field.offset + size],
            );
        }
        Ok(true)
    })
}

fn add(ctx: &Ctx, entity: Entity, component: &Value, values: Option<&Table>) -> mlua::Result<bool> {
    let (id, bytes) = with_entities(ctx, |entities, arena| {
        let id = component_id(component, entities, arena, "Entities.add")?;
        if !entities.world().fits_with(entity, id) {
            let name = &entities.world().registry().info(id).name;
            return Err(mlua::Error::runtime(format!(
                "Entities.add: the entity can't take {name} too: an entity holds at most {} \
                 fields over all its components",
                asterune_entities::MAX_COLUMNS
            )));
        }
        let mut bytes = entities.default_bytes(id).to_vec();
        if let Some(values) = values {
            let info = entities.world().registry().info(id).clone();
            pack_table(&info, values, &mut bytes)?;
        }
        Ok((id, bytes))
    })?;
    structural(ctx, |world, deferred| match deferred {
        Some(buffer) => {
            buffer.insert_dynamic(entity, id, &bytes);
            Ok(true)
        }
        None => Ok(world
            .entities_mut()
            .world_mut()
            .insert_dynamic(entity, id, &bytes)),
    })
}

#[derive(Clone)]
pub(crate) struct LuaEntityQuery {
    ctx: Ctx,
    spec: QuerySpec,
}

impl UserData for LuaEntityQuery {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "EntityQuery");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        fn extend(
            this: &LuaEntityQuery,
            args: MultiValue,
            what: &str,
            pick: fn(&mut QuerySpec) -> &mut Vec<Value>,
        ) -> mlua::Result<LuaEntityQuery> {
            let mut next = this.clone();
            for value in args {
                component_name(&value, what)?;
                pick(&mut next.spec).push(value);
            }
            Ok(next)
        }
        methods.add_method("with", |_, this, args: MultiValue| {
            extend(this, args, ":with", |s| &mut s.with)
        });
        methods.add_method("without", |_, this, args: MultiValue| {
            extend(this, args, ":without", |s| &mut s.without)
        });
        methods.add_method("writes", |_, this, args: MultiValue| {
            extend(this, args, ":writes", |s| &mut s.writes)
        });
        methods.add_method("count", |_, this, ()| {
            let mut query = build(&this.ctx, &this.spec, &[])?;
            let world = this.ctx.world.borrow();
            Ok(query.count(world.entities().world()))
        });
        methods.add_method("eachChunk", |lua, this, run: Value| {
            let Value::Function(run) = run else {
                return Err(mlua::Error::runtime(format!(
                    ":eachChunk takes function(dt, chunk) ... end, got a {}",
                    lua_type_name(&run)
                )));
            };
            each_chunk_now(lua, &this.ctx, this.spec.clone(), run)
        });
        methods.add_method("set", |_, this, (component, values): (Value, Table)| {
            bulk_set(&this.ctx, &this.spec, &component, &values)
        });
        methods.add_method(
            "add",
            |_, this, (component, values): (Value, Option<Table>)| {
                let doomed = matching(&this.ctx, &this.spec, None)?;
                let mut count = 0;
                for entity in doomed {
                    if add(&this.ctx, entity, &component, values.as_ref())? {
                        count += 1;
                    }
                }
                Ok(count)
            },
        );
        methods.add_method("remove", |_, this, component: Value| {
            let id = with_entities(&this.ctx, |entities, arena| {
                component_id(&component, entities, arena, "query:remove")
            })?;
            let having = matching(&this.ctx, &this.spec, None)?;
            structural(&this.ctx, |world, deferred| {
                let mut count = 0;
                match deferred {
                    Some(buffer) => {
                        for entity in &having {
                            buffer.remove_id(*entity, id);
                            count += 1;
                        }
                    }
                    None => {
                        let world = world.entities_mut().world_mut();
                        for entity in &having {
                            if world.remove_id(*entity, id) {
                                count += 1;
                            }
                        }
                    }
                }
                Ok(count)
            })
        });
        methods.add_method("despawn", |_, this, ()| {
            let doomed = matching(&this.ctx, &this.spec, None)?;
            despawn_all(&this.ctx, &doomed)
        });
        methods.add_method(
            "despawnWhere",
            |_, this, (component, field, op, value): (Value, String, String, Value)| {
                let doomed = matching(
                    &this.ctx,
                    &this.spec,
                    Some((&component, &field, &op, &value)),
                )?;
                despawn_all(&this.ctx, &doomed)
            },
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "EntityQuery ({} components)",
                this.spec.components.len()
            ))
        });
    }
}

fn build(
    ctx: &Ctx,
    spec: &QuerySpec,
    writes: &[ComponentId],
) -> mlua::Result<asterune_entities::QueryState> {
    with_entities(ctx, |entities, arena| {
        let mut ids = Vec::new();
        for value in &spec.components {
            ids.push(component_id(value, entities, arena, "query")?);
        }
        let mut with = Vec::new();
        for value in &spec.with {
            with.push(component_id(value, entities, arena, ":with")?);
        }
        let mut without = Vec::new();
        for value in &spec.without {
            without.push(component_id(value, entities, arena, ":without")?);
        }
        if ids.iter().chain(&with).any(|c| without.contains(c)) {
            return Err(mlua::Error::runtime(
                "the query both needs and excludes a component",
            ));
        }
        let mut builder = entities.world_mut().query();
        for &id in &ids {
            builder = if writes.contains(&id) {
                builder.write_id(id)
            } else {
                builder.read_id(id)
            };
        }
        for &id in writes {
            if !ids.contains(&id) {
                builder = builder.write_id(id);
            }
        }
        for id in with {
            builder = builder.with_id(id);
        }
        for id in without {
            builder = builder.without_id(id);
        }
        Ok(builder.build())
    })
}

fn bulk_set(ctx: &Ctx, spec: &QuerySpec, component: &Value, values: &Table) -> mlua::Result<usize> {
    if ctx.entity_scripts.borrow().running > 0 {
        return Err(mlua::Error::runtime(
            "query:set changes many chunks at once; call it outside a system",
        ));
    }
    let (id, info) = with_entities(ctx, |entities, arena| {
        let id = component_id(component, entities, arena, "query:set")?;
        Ok((id, entities.world().registry().info(id).clone()))
    })?;
    let mut bytes = vec![0u8; info.size];
    pack_table(&info, values, &mut bytes)?;
    let mut fields = Vec::new();
    for pair in values.pairs::<String, Value>() {
        let (key, _) = pair?;
        fields.push(info.field_index(&key).expect("checked by pack_table") as u16);
    }
    let mut query = build(ctx, spec, &[id])?;
    let mut world = ctx.world.borrow_mut();
    let entities = world.entities_mut().world_mut();
    let mut rows = 0;
    query.for_each_chunk(entities, |view| {
        rows += view.len();
        for &index in &fields {
            let field = &info.fields[index as usize];
            let size = field.kind.size();
            // SAFETY: the query writes the component; `len` rows of `size`.
            if let Some((ptr, _)) = unsafe { view.column_raw(id, index, true) } {
                for row in 0..view.len() {
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            bytes[field.offset..].as_ptr(),
                            ptr.add(row * size),
                            size,
                        )
                    };
                }
            }
        }
    });
    Ok(rows)
}

fn matching(
    ctx: &Ctx,
    spec: &QuerySpec,
    filter: Option<(&Value, &str, &str, &Value)>,
) -> mlua::Result<Vec<Entity>> {
    let mut extra = Vec::new();
    let compare = match filter {
        None => None,
        Some((component, field, op, value)) => {
            let (id, info) = with_entities(ctx, |entities, arena| {
                let id = component_id(component, entities, arena, "query:despawnWhere")?;
                Ok((id, entities.world().registry().info(id).clone()))
            })?;
            let index = info.field_index(field).ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "{} has no field {field:?}; its fields are {}",
                    info.name,
                    values::field_names(&info)
                ))
            })?;
            let kind = info.fields[index].kind;
            if !matches!(
                kind,
                asterune_entities::FieldKind::F32
                    | asterune_entities::FieldKind::I32
                    | asterune_entities::FieldKind::U32
                    | asterune_entities::FieldKind::U16
                    | asterune_entities::FieldKind::U8
                    | asterune_entities::FieldKind::Bool
                    | asterune_entities::FieldKind::Enum
            ) {
                return Err(mlua::Error::runtime(format!(
                    "query:despawnWhere compares number, boolean and enum fields; {}.{field} is \
                     a {}",
                    info.name,
                    crate::entities::script::kind_expects(kind)
                )));
            }
            let target = values::script_value(&info.fields[index], value)
                .map_err(|e| mlua::Error::runtime(format!("{}.{e}", info.name)))?;
            let target = match target {
                ScriptValue::Number(n) => n,
                ScriptValue::Bool(b) => f64::from(u8::from(b)),
                ScriptValue::Enum(i) => f64::from(i),
                _ => 0.0,
            };
            let op: fn(f64, f64) -> bool = match op {
                "<" => |a, b| a < b,
                "<=" => |a, b| a <= b,
                ">" => |a, b| a > b,
                ">=" => |a, b| a >= b,
                "==" => |a, b| a == b,
                "~=" => |a, b| a != b,
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "query:despawnWhere compares with <, <=, >, >=, == or ~=, not {other:?}"
                    )));
                }
            };
            if !spec.components.contains(component) {
                extra.push(component.clone());
            }
            Some((id, index as u16, kind, op, target))
        }
    };
    let mut spec = spec.clone();
    spec.components.extend(extra);
    let mut query = build(ctx, &spec, &[])?;
    let world = ctx.world.borrow();
    let entities = world.entities().world();
    let mut out = Vec::new();
    query.for_each_chunk_ref(entities, |view| match compare {
        None => out.extend_from_slice(view.entities()),
        Some((id, field, kind, op, target)) => {
            // SAFETY: a read the query declares; `len` rows of the kind.
            let Some((ptr, _)) = (unsafe { view.column_raw(id, field, false) }) else {
                return;
            };
            for (row, entity) in view.entities().iter().enumerate() {
                let v = unsafe {
                    match kind {
                        asterune_entities::FieldKind::F32 => {
                            f64::from(ptr.add(row * 4).cast::<f32>().read_unaligned())
                        }
                        asterune_entities::FieldKind::I32 => {
                            f64::from(ptr.add(row * 4).cast::<i32>().read_unaligned())
                        }
                        asterune_entities::FieldKind::U32 | asterune_entities::FieldKind::Enum => {
                            f64::from(ptr.add(row * 4).cast::<u32>().read_unaligned())
                        }
                        asterune_entities::FieldKind::U16 => {
                            f64::from(ptr.add(row * 2).cast::<u16>().read_unaligned())
                        }
                        _ => f64::from(*ptr.add(row)),
                    }
                };
                if op(v, target) {
                    out.push(*entity);
                }
            }
        }
    });
    Ok(out)
}

fn despawn_all(ctx: &Ctx, doomed: &[Entity]) -> mlua::Result<usize> {
    structural(ctx, |world, deferred| {
        match deferred {
            Some(buffer) => {
                for entity in doomed {
                    buffer.despawn(*entity);
                }
            }
            None => {
                let world = world.entities_mut().world_mut();
                for entity in doomed {
                    world.despawn(*entity);
                }
            }
        }
        Ok(doomed.len())
    })
}

#[derive(Clone)]
pub(crate) struct LuaEventStream {
    name: Arc<str>,
    hub: Hub,
    ctx: Ctx,
}

impl UserData for LuaEventStream {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "EntityEvents");
        fields.add_field_method_get("Name", |_, this| Ok(this.name.to_string()));
        fields.add_field_method_get("Event", |_, this| {
            Ok(LuaSignal {
                hub: this.hub.clone(),
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("read", |lua, this, ()| {
            let list = lua.create_table()?;
            if &*this.name == "ProjectileHit" {
                let hits = this
                    .ctx
                    .world
                    .borrow()
                    .entities()
                    .projectile_hits()
                    .to_vec();
                for hit in &hits {
                    list.raw_push(hit_table(lua, &this.ctx, hit)?)?;
                }
            }
            let weak = lua.weak();
            let scripts = this.ctx.entity_scripts.borrow();
            if let Some(sent) = scripts.frame_events.get(&*this.name) {
                for (value, vm) in sent {
                    if *vm == weak {
                        list.raw_push(value.clone())?;
                    }
                }
            }
            Ok(list)
        });
        methods.add_method("send", |lua, this, value: Value| {
            if crate::phase::in_parallel() {
                return Err(mlua::Error::runtime(
                    "send entity events from a system outside the parallel phase",
                ));
            }
            let mut scripts = this.ctx.entity_scripts.borrow_mut();
            scripts
                .frame_events
                .entry(this.name.to_string())
                .or_default()
                .push((value.clone(), lua.weak()));
            let listened = {
                let hub = this.hub.borrow();
                !(hub.listeners.is_empty() && hub.parallel.is_empty() && hub.waiters.is_empty())
            };
            if listened {
                scripts.pending.push((this.hub.clone(), value, lua.weak()));
            }
            Ok(())
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("EntityEvents ({})", this.name))
        });
    }
}

fn events(lua: &Lua, ctx: &Ctx, name: String) -> mlua::Result<Value> {
    let hub = {
        let mut scripts = ctx.entity_scripts.borrow_mut();
        scripts
            .streams
            .entry(name.clone())
            .or_insert_with(new_hub)
            .clone()
    };
    LuaEventStream {
        name: Arc::from(name.as_str()),
        hub,
        ctx: ctx.clone(),
    }
    .into_lua(lua)
}

pub(crate) struct LuaRecipe {
    pub(crate) components: Vec<(ComponentId, Vec<u8>)>,
    size: Vec3,
    mesh: u32,
}

impl UserData for LuaRecipe {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "EntityRecipe");
        fields.add_field_method_get("Size", |_, this| {
            Ok(Value::Vector(mlua::Vector::new(
                this.size.x,
                this.size.y,
                this.size.z,
            )))
        });
        fields.add_field_method_get("Mesh", |_, this| Ok(this.mesh));
    }
}

fn component_bytes(
    entities: &mut Entities,
    id: ComponentId,
    fields: &[(&str, ScriptValue)],
) -> Vec<u8> {
    let mut bytes = entities.default_bytes(id).to_vec();
    let info = entities.world().registry().info(id).clone();
    for (name, value) in fields {
        if let Some(index) = info.field_index(name) {
            let field = &info.fields[index];
            let size = field.kind.size();
            let _ = encode(
                field.kind,
                *value,
                &mut bytes[field.offset..field.offset + size],
            );
        }
    }
    bytes
}

fn bake(ctx: &Ctx, model: &Value) -> mlua::Result<LuaRecipe> {
    let InstanceRef::Id(model) = instance_ref(model) else {
        return Err(mlua::Error::runtime(format!(
            "Entities.bake takes an Object to copy, got a {}",
            lua_type_name(model)
        )));
    };
    with_entities(ctx, |entities, arena| {
        let (pivot, turn): (Vec3, glam::Quat) = arena
            .world_pose(model)
            .ok_or_else(|| mlua::Error::runtime("Entities.bake takes an Object"))?
            .into();
        let inverse = turn.inverse();
        let mut ids = vec![model];
        ids.extend(arena.descendants(model));
        let mut parts = Vec::new();
        let (mut low, mut high) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for id in ids {
            let (Some(object), Some(pose)) = (arena.object(id), arena.world_pose(id)) else {
                continue;
            };
            let Some(size) = object.geometry.as_ref().map(|geometry| geometry.size) else {
                continue;
            };
            if object
                .renderable
                .as_ref()
                .is_none_or(|look| look.transparency >= 1.0)
            {
                continue;
            }
            if parts.len() == MAX_BAKE_PARTS {
                return Err(mlua::Error::runtime(format!(
                    "Entities.bake draws at most {MAX_BAKE_PARTS} shapes of an Object; this one has \
                     more. Join small ones, or bake pieces separately"
                )));
            }
            let offset = inverse * (pose.position - pivot);
            let rotation = inverse * pose.rotation;
            let half = (rotation * (size * 0.5)).abs();
            low = low.min(offset - half);
            high = high.max(offset + half);
            if let Some(mesh) = MeshPart::of_object(object, offset, rotation) {
                parts.push(mesh);
            }
        }
        if parts.is_empty() {
            return Err(mlua::Error::runtime(
                "Entities.bake: the Object draws nothing (no visible Geometry)",
            ));
        }
        let size = high - low;
        let mesh = entities.meshes_mut().intern(MeshAsset::parts(parts));
        let ids = entities.ids();
        let mesh_bytes = component_bytes(
            entities,
            ids.mesh,
            &[("Asset", ScriptValue::Number(f64::from(mesh)))],
        );
        let collider = component_bytes(
            entities,
            ids.collider,
            &[
                ("Shape", ScriptValue::Enum(2)),
                ("Size", ScriptValue::Vec3(size.to_array())),
            ],
        );
        Ok(LuaRecipe {
            components: vec![(ids.mesh, mesh_bytes), (ids.collider, collider)],
            size,
            mesh,
        })
    })
}

fn mesh(
    lua: &Lua,
    ctx: &Ctx,
    shape: Value,
    size: &Value,
    color: Option<&Value>,
) -> mlua::Result<u32> {
    let shape = crate::scripting::bindings::foliage::part_shape(lua, shape).map_err(|_| {
        mlua::Error::runtime("Entities.mesh takes a shape first (Enum.Shape.Block)")
    })?;
    let size = crate::scripting::values::spatial::vec3_of(size).ok_or_else(|| {
        mlua::Error::runtime(format!(
            "Entities.mesh takes the size in metres second (a Vector3), got a {}",
            lua_type_name(size)
        ))
    })?;
    let color = match color {
        None | Some(Value::Nil) => [0.64, 0.64, 0.64],
        Some(Value::UserData(data)) if data.is::<crate::scripting::values::color::LuaColor>() => {
            data.borrow::<crate::scripting::values::color::LuaColor>()?
                .0
        }
        Some(other) => {
            return Err(mlua::Error::runtime(format!(
                "Entities.mesh's colour is a Color, got a {}",
                lua_type_name(other)
            )));
        }
    };
    let mut world = ctx.world.borrow_mut();
    Ok(world
        .entities_mut()
        .meshes_mut()
        .intern(MeshAsset::shape(shape, size, color)))
}

pub(crate) fn queue_engine_events(lua: &Lua, ctx: &Ctx) {
    queue_promotion_events(lua, ctx);
    let Some(hub) = listened(ctx, "ProjectileHit") else {
        return;
    };
    let hits = ctx.world.borrow().entities().projectile_hits().to_vec();
    let mut events = Vec::with_capacity(hits.len());
    for hit in &hits {
        if let Ok(event) = hit_table(lua, ctx, hit) {
            events.push((hub.clone(), Value::Table(event), lua.weak()));
        }
    }
    ctx.entity_scripts.borrow_mut().pending.extend(events);
}

fn listened(ctx: &Ctx, name: &str) -> Option<Hub> {
    let hub = ctx.entity_scripts.borrow().streams.get(name)?.clone();
    let quiet = {
        let h = hub.borrow();
        h.listeners.is_empty() && h.parallel.is_empty() && h.waiters.is_empty()
    };
    (!quiet).then_some(hub)
}

fn queue_promotion_events(lua: &Lua, ctx: &Ctx) {
    let (promoted, demoted) = (listened(ctx, "Promoted"), listened(ctx, "Demoted"));
    if promoted.is_none() && demoted.is_none() {
        return;
    }
    let swaps = ctx.world.borrow().entities().promotion_events().to_vec();
    let mut events = Vec::new();
    for swap in swaps {
        let Some(hub) = (if swap.promoted { &promoted } else { &demoted }) else {
            continue;
        };
        let Ok(table) = lua.create_table_with_capacity(0, 2) else {
            continue;
        };
        let _ = table.raw_set("Entity", entity_value(swap.entity));
        if let Ok(instance) =
            crate::scripting::instances::tree::instance_value(lua, ctx, swap.instance)
        {
            let _ = table.raw_set("Instance", instance);
        }
        events.push((hub.clone(), Value::Table(table), lua.weak()));
    }
    ctx.entity_scripts.borrow_mut().pending.extend(events);
}

fn hit_table(lua: &Lua, ctx: &Ctx, hit: &crate::entities::ProjectileHit) -> mlua::Result<Table> {
    let table = lua.create_table_with_capacity(0, 4)?;
    table.raw_set("Entity", entity_value(hit.entity))?;
    table.raw_set(
        "Instance",
        crate::scripting::instances::tree::instance_value(lua, ctx, hit.instance)?,
    )?;
    table.raw_set(
        "Position",
        Value::Vector(mlua::Vector::new(
            hit.position.x,
            hit.position.y,
            hit.position.z,
        )),
    )?;
    table.raw_set(
        "Normal",
        Value::Vector(mlua::Vector::new(hit.normal.x, hit.normal.y, hit.normal.z)),
    )?;
    Ok(table)
}

pub(crate) fn take_pending_events(ctx: &Ctx) -> Vec<(Hub, Value, mlua::WeakLua)> {
    std::mem::take(&mut ctx.entity_scripts.borrow_mut().pending)
}
