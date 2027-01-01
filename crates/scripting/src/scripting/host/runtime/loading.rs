use std::collections::{BTreeMap, HashSet};

use glam::Vec3;
use mlua::{IntoLua, Lua, Value};

use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::scripting::characters::player::LuaPlayer;
use crate::scripting::components::api;
use crate::scripting::context::Ctx;
use crate::scripting::debugger;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::packages::install_asterune_packages;
use crate::scripting::parallel::groups::{current_group, state_id};
use crate::scripting::signals::VmFunction;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::values::transform::LuaTransform;
use crate::shared_state::Shared;

const LATE_GLOBALS: &[&str] = &["script", "_G", "plugin", "StudioHost", "AstHost"];

pub(crate) fn late_globals(lua: &Lua) -> Vec<String> {
    let mut names: Vec<String> = LATE_GLOBALS.iter().map(|name| (*name).to_owned()).collect();
    if let Some(frozen) = frozen_globals(lua) {
        for (key, value) in frozen.pairs::<Value, Value>().flatten() {
            let fixed = match &value {
                Value::Table(table) => table.is_readonly(),
                Value::Function(_)
                | Value::String(_)
                | Value::Number(_)
                | Value::Integer(_)
                | Value::Boolean(_) => true,
                _ => false,
            };
            if !fixed && let Value::String(key) = key {
                names.push(key.to_string_lossy());
            }
        }
    }
    names.sort_unstable();
    names.dedup();
    names
}

fn frozen_globals(lua: &Lua) -> Option<mlua::Table> {
    lua.globals()
        .metatable()
        .and_then(|meta| meta.raw_get::<mlua::Table>("__index").ok())
}

pub(crate) fn reachable_globals(lua: &Lua) -> mlua::Result<Vec<(String, Value)>> {
    let mut found = BTreeMap::new();
    let mut table = Some(lua.globals());
    for _ in 0..8 {
        let Some(current) = table.take() else { break };
        for pair in current.pairs::<Value, Value>() {
            let (key, value) = pair?;
            if let Value::String(name) = key {
                found.entry(name.to_str()?.to_owned()).or_insert(value);
            }
        }
        table = current
            .metatable()
            .and_then(|meta| meta.raw_get::<mlua::Table>("__index").ok());
    }
    Ok(found.into_iter().collect())
}

pub(crate) fn compiler_options(debugger: bool, late: &[String]) -> String {
    format!("{}{late:?}", if debugger { "o1 d2 " } else { "o2 " })
}

pub(crate) fn script_compiler(late: Vec<String>) -> mlua::Compiler {
    mlua::Compiler::new()
        .set_optimization_level(2)
        .set_vector_lib("Vector3")
        .set_vector_ctor("new")
        .set_vector_type("Vector3")
        .set_mutable_globals(late)
}

pub(super) fn load_script(
    lua: &Lua,
    ctx: &Ctx,
    source: &str,
    name: String,
    env: mlua::Table,
    script: Option<InstanceId>,
) -> mlua::Result<mlua::Function> {
    let owner = script.and_then(|id| {
        crate::scripting::packages::package_of_instance(&mut ctx.world.borrow_mut(), id)
    });
    let name = match owner {
        Some(package) => match name.split_once('.') {
            Some((class, rest)) => format!("{class}.{package}.{rest}"),
            None => format!("{package}.{name}"),
        },
        None => name,
    };
    let authored = script.is_some_and(|id| {
        ctx.world
            .borrow()
            .node(id)
            .is_some_and(|node| node.origin == crate::instance::InstanceOrigin::Authored)
    });
    crate::scripting::system::note_shipped(ctx, source, &name, authored);
    let debugger = debugger::for_lua(lua);
    let identity = debugger.as_ref().and_then(|_| {
        let world = ctx.world.borrow();
        script.and_then(|id| world.instances().unique_id(id))
    });
    let compiled = crate::scripting::compiled::is_compiled(source);
    if compiled && !ctx.world.borrow().shipped_scripts().runs_compiled(source) {
        return Err(mlua::Error::runtime(format!(
            "{name}: compiled code runs only from the exported game it shipped in"
        )));
    }
    let shipped = match crate::scripting::compiled::decode(source) {
        Some(Ok(bytecode)) => Some(std::sync::Arc::new(bytecode)),
        Some(Err(error)) => return Err(mlua::Error::runtime(format!("{name}: {error}"))),
        None => None,
    };
    let precompiled = if shipped.is_some() {
        shipped
    } else if debugger.is_some() {
        None
    } else {
        ctx.precompiled_scripts.borrow().get(source).cloned()
    };
    let bytecode = match precompiled {
        Some(bytecode) => bytecode,
        None => {
            let late = late_globals(lua);
            let cache = crate::scripting::bytecode_cache::folder(&compiler_options(
                debugger.is_some(),
                &late,
            ));
            let compiler = if debugger.is_some() {
                script_compiler(late)
                    .set_optimization_level(1)
                    .set_debug_level(2)
            } else {
                script_compiler(late)
            };
            match crate::scripting::bytecode_cache::compile(cache.as_deref(), source, |source| {
                compiler.compile(source)
            }) {
                Ok(bytecode) => std::sync::Arc::new(bytecode),
                Err(_) => {
                    return lua
                        .load(source)
                        .set_name(name)
                        .set_environment(env)
                        .into_function();
                }
            }
        }
    };
    let binding = match frozen_globals(lua) {
        Some(frozen) => {
            let binding = frozen.shallow_copy()?;
            for (key, _) in lua.globals().pairs::<Value, Value>().flatten() {
                binding.raw_set(key, Value::Nil)?;
            }
            binding
        }
        None => lua.create_table()?,
    };
    for (key, value) in env.pairs::<Value, Value>().flatten() {
        binding.raw_set(key, value)?;
    }
    binding.set_safeenv(true);
    env.set_safeenv(true);
    let chunk_name = name.clone();
    let native = debugger.is_none();
    let defer = native && ctx.deferred_native.borrow().is_some();
    let native = native && !defer;
    let name = std::ffi::CString::new(name)
        .map_err(|error| mlua::Error::runtime(format!("invalid name: {error}")))?;
    // SAFETY: luau_load reads the borrowed bytecode synchronously. The frame
    // starts with binding and env and returns just the function or raises.
    let function = unsafe {
        lua.exec_raw::<mlua::Function>((binding, env), |state| {
            use mlua::ffi;
            let thread = ffi::lua_newthread(state);
            ffi::lua_pushvalue(state, 1);
            ffi::lua_xmove(state, thread, 1);
            ffi::lua_replace(thread, ffi::LUA_GLOBALSINDEX);
            ffi::lua_pushvalue(state, 2);
            ffi::lua_xmove(state, thread, 1);
            let status = ffi::luau_load(
                thread,
                name.as_ptr(),
                bytecode.as_ptr().cast(),
                bytecode.len(),
                1,
            );
            if status == 0 && native && ffi::luau_codegen_supported() != 0 {
                ffi::luau_codegen_compile(thread, -1);
            }
            ffi::lua_xmove(thread, state, 1);
            if status != 0 {
                ffi::lua_error(state);
            }
            if let (Some(debugger), Some(identity)) = (&debugger, identity) {
                debugger::register_chunk(debugger, state, -1, 2, identity, &chunk_name);
            }
            ffi::lua_replace(state, 1);
            ffi::lua_settop(state, 1);
        })
    }?;
    if defer && let Some(waiting) = ctx.deferred_native.borrow_mut().as_mut() {
        waiting.push_back(VmFunction::new(lua, function.clone()));
    }
    Ok(function)
}

pub(super) fn script_environment(
    lua: &Lua,
    ctx: &Ctx,
    script_id: Option<InstanceId>,
) -> mlua::Result<mlua::Table> {
    let env = lua.create_table()?;
    let globals = lua.globals();
    let metatable = lua.create_table()?;
    metatable.set("__index", globals)?;
    env.try_set_metatable(Some(metatable))?;
    let id = script_id.unwrap_or_else(|| ctx.free_script_instance());
    env.set("script", instance_value(lua, ctx, id)?)?;
    if let Some(from) = script_id {
        let require_ctx = ctx.clone();
        env.set(
            "require",
            lua.create_function(move |lua, value: Value| {
                require_value(lua, &require_ctx, Some(from), value)
            })?,
        )?;
    }
    if let Some(group) = ctx.owning_group(id) {
        env.set("_G", ctx.group_globals(lua, group)?)?;
    }
    Ok(env)
}

pub(crate) fn require_value(
    lua: &Lua,
    ctx: &Ctx,
    from: Option<InstanceId>,
    value: Value,
) -> mlua::Result<Value> {
    use crate::scripting::instances::tree::LuaTreeInstance;
    use crate::scripting::objects::object::LuaObject;
    let id = match value {
        Value::String(specifier) => {
            let specifier = specifier.to_str()?.to_string();
            if let Some(name) = specifier.strip_prefix("@native/") {
                return crate::scripting::native_modules::require_native(lua, ctx, name);
            }
            resolve_specifier(ctx, from, &specifier)?
        }
        Value::UserData(data) => {
            if let Ok(instance) = data.borrow::<LuaTreeInstance>() {
                instance.id
            } else if let Ok(part) = data.borrow::<LuaObject>() {
                part.id
            } else {
                return Err(mlua::Error::runtime("require expects a ModuleScript"));
            }
        }
        _ => {
            return Err(mlua::Error::runtime(
                "require expects a ModuleScript or a path, like require(\"./Sibling\")",
            ));
        }
    };
    require_module(lua, ctx, id)
}

fn module_key(lua: &Lua, id: InstanceId) -> (Option<InstanceId>, InstanceId) {
    (current_group(lua), id)
}

pub(crate) fn require_module(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    let key = module_key(lua, id);
    let state = state_id(lua);
    if let Some(value) = ctx
        .module_cache
        .borrow()
        .get(&key)
        .filter(|(built_in, _)| *built_in == state)
        .map(|(_, value)| value.clone())
    {
        return Ok(value);
    }
    let (source, name, origin) = {
        let world = ctx.world.borrow();
        let node = world
            .node(id)
            .ok_or_else(|| mlua::Error::runtime("ModuleScript is destroyed"))?;
        if node.class == ClassId::ComponentDefinition {
            drop(world);
            return api::require_definition(lua, ctx, id);
        }
        if node.class == ClassId::System {
            return Err(mlua::Error::runtime(format!(
                "{} is a System, and a System cannot be required: the engine runs it. Put code \
                 two Systems share in a ModuleScript, and require that",
                node.name
            )));
        }
        if node.class != ClassId::ModuleScript {
            return Err(mlua::Error::runtime("require expects a ModuleScript"));
        }
        let InstanceComponent::Script(script) = &node.component else {
            return Err(mlua::Error::runtime("ModuleScript has no Source"));
        };
        (script.source.clone(), node.name.clone(), node.origin)
    };
    let identity = ctx.identity().required_module(origin).ok_or_else(|| {
        mlua::Error::runtime(format!(
            "{name} was not supplied by the host and cannot be required by a host script; \
             a host package requires only its own modules"
        ))
    })?;
    if !ctx.running_modules.borrow_mut().insert(key) {
        return Err(mlua::Error::runtime("cyclic ModuleScript require"));
    }
    struct Running<'a> {
        modules: &'a Shared<HashSet<(Option<InstanceId>, InstanceId)>>,
        key: (Option<InstanceId>, InstanceId),
    }
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            self.modules.borrow_mut().remove(&self.key);
        }
    }
    let _running = Running {
        modules: &ctx.running_modules,
        key,
    };
    let function = load_script(
        lua,
        ctx,
        &source,
        format!("ModuleScript.{name}"),
        script_environment(lua, ctx, Some(id))?,
        Some(id),
    )?;
    let value = ctx.with_identity(Some(identity), || function.call::<Value>(()))?;
    let value = if value.is_nil() {
        Value::Boolean(true)
    } else {
        value
    };
    ctx.module_cache
        .borrow_mut()
        .insert(key, (state, value.clone()));
    Ok(value)
}

const HOME_ALIASES: &[(&str, ClassId)] = &[
    ("@shared/", ClassId::Shared),
    ("@server/", ClassId::Server),
    ("@client/", ClassId::Client),
];

fn resolve_home_path(ctx: &Ctx, specifier: &str) -> Option<mlua::Result<InstanceId>> {
    let (home, path) = HOME_ALIASES
        .iter()
        .find_map(|(alias, home)| Some((*home, specifier.strip_prefix(alias)?)))?;
    let world = ctx.world.borrow();
    let instances = world.instances();
    if home == ClassId::Server
        && world.data_model.context() == crate::datamodel::RuntimeContext::Client
    {
        return Some(Err(mlua::Error::runtime(format!(
            "require(\"{specifier}\"): Server never reaches a client; put code both sides use in Shared"
        ))));
    }
    let Some(mut cursor) = world.data_model.get_service(home) else {
        return Some(Err(mlua::Error::runtime(format!(
            "require(\"{specifier}\"): this place has no {}",
            home.name()
        ))));
    };
    for name in path.split('/').filter(|name| !name.is_empty()) {
        let Some(child) = instances.find_first_child(cursor, name, false) else {
            return Some(Err(mlua::Error::runtime(format!(
                "require(\"{specifier}\"): {} has no {name}",
                instances.full_name(cursor).unwrap_or_default()
            ))));
        };
        cursor = child;
    }
    Some(Ok(cursor))
}

fn walk_path(
    ctx: &Ctx,
    start: InstanceId,
    path: &str,
    specifier: &str,
) -> mlua::Result<InstanceId> {
    let world = ctx.world.borrow();
    let instances = world.instances();
    let mut cursor = start;
    for name in path
        .split('/')
        .filter(|name| !name.is_empty() && *name != ".")
    {
        if name == ".." {
            cursor = instances
                .get(cursor)
                .and_then(|node| node.parent)
                .ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "require(\"{specifier}\") goes up past the top of the tree"
                    ))
                })?;
            continue;
        }
        cursor = instances
            .find_first_child(cursor, name, false)
            .ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "require(\"{specifier}\"): {} has no {name}",
                    instances.full_name(cursor).unwrap_or_default()
                ))
            })?;
    }
    Ok(cursor)
}

pub(crate) fn resolve_specifier(
    ctx: &Ctx,
    from: Option<InstanceId>,
    specifier: &str,
) -> mlua::Result<InstanceId> {
    let relative = if let Some(rest) = specifier.strip_prefix("@self/") {
        Some((false, rest))
    } else if specifier.starts_with("./") || specifier.starts_with("../") {
        Some((true, specifier))
    } else {
        None
    };
    if let Some((beside, path)) = relative {
        let Some(from) = from else {
            return Err(mlua::Error::runtime(format!(
                "require(\"{specifier}\") is relative, and only a script's own code has a place to start from"
            )));
        };
        let start = if beside {
            ctx.world
                .borrow()
                .instances()
                .get(from)
                .and_then(|node| node.parent)
                .ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "require(\"{specifier}\"): this script is in nothing"
                    ))
                })?
        } else {
            from
        };
        return walk_path(ctx, start, path, specifier);
    }
    if let Some(found) = resolve_home_path(ctx, specifier) {
        return found;
    }
    let aliased = ctx.world.borrow().require_alias(specifier);
    if let Some((root, rest)) = aliased {
        return walk_path(ctx, root, rest, specifier);
    }
    if let Some(found) = resolve_package_path(ctx, specifier) {
        return found;
    }
    resolve_builtin_package(ctx, specifier)
}

fn resolve_package_path(ctx: &Ctx, specifier: &str) -> Option<mlua::Result<InstanceId>> {
    let rest = specifier.strip_prefix('@')?;
    let mut parts = rest.splitn(3, '/');
    let scope = parts.next()?;
    let name = parts.next()?;
    let path = parts.next().unwrap_or("init");
    let scope = format!("@{scope}");
    let homes: Vec<InstanceId> = {
        let world = ctx.world.borrow();
        let instances = world.instances();
        [ClassId::Shared, ClassId::Server, ClassId::Client]
            .into_iter()
            .filter_map(|class| world.data_model.get_service(class))
            .filter_map(|root| {
                instances.find_first_child(root, crate::game::PACKAGES_FOLDER, false)
            })
            .filter_map(|folder| instances.find_first_child(folder, &scope, false))
            .filter_map(|folder| instances.find_first_child(folder, name, false))
            .collect()
    };
    if homes.is_empty() {
        return None;
    }
    let mut last = None;
    for home in homes {
        match walk_path(ctx, home, path, specifier) {
            Ok(found) => return Some(Ok(found)),
            Err(error) => last = Some(error),
        }
    }
    last.map(Err)
}

fn resolve_builtin_package(ctx: &Ctx, specifier: &str) -> mlua::Result<InstanceId> {
    let known = crate::scripting::packages::IMPLICIT.iter().any(|package| {
        specifier
            .strip_prefix(package.name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    if !known {
        return Err(mlua::Error::runtime(format!(
            "unknown built-in package '{specifier}'"
        )));
    }
    install_asterune_packages(&mut ctx.world.borrow_mut());
    let aliased = ctx.world.borrow().require_alias(specifier);
    match aliased {
        Some((root, rest)) => walk_path(ctx, root, rest, specifier),
        None => Err(mlua::Error::runtime(format!(
            "built-in package '{specifier}' is unavailable: this world has no Shared"
        ))),
    }
}

pub(crate) fn protocol_value_to_lua(
    lua: &Lua,
    ctx: &Ctx,
    value: &asterune_game_protocol::RemoteValue,
) -> mlua::Result<Value> {
    use asterune_game_protocol::RemoteValue;
    match value {
        RemoteValue::Nil => Ok(Value::Nil),
        RemoteValue::Bool(value) => Ok(Value::Boolean(*value)),
        RemoteValue::Number(value) => Ok(Value::Number(*value)),
        RemoteValue::String(value) => value
            .value
            .as_ref()
            .ok_or_else(|| mlua::Error::runtime("unresolved shared string"))
            .and_then(|value| Ok(Value::String(lua.create_string(value)?))),
        RemoteValue::Vector3(value) => {
            mlua::IntoLua::into_lua(LuaVec3(Vec3::from_array(value.0)), lua)
        }
        RemoteValue::Instance(id) => instance_value(lua, ctx, *id),
        RemoteValue::Array(values) => {
            let table = lua.create_table()?;
            for value in values {
                table.push(protocol_value_to_lua(lua, ctx, value)?)?;
            }
            Ok(Value::Table(table))
        }
        RemoteValue::Map(entries) => {
            let table = lua.create_table()?;
            for (key, value) in entries {
                table.set(
                    protocol_value_to_lua(lua, ctx, key)?,
                    protocol_value_to_lua(lua, ctx, value)?,
                )?;
            }
            Ok(Value::Table(table))
        }
        RemoteValue::Vector2(value) => Ok(Value::UserData(
            lua.create_userdata(LuaVec2(glam::Vec2::from_array(*value)))?,
        )),
        RemoteValue::Transform(value) => {
            Ok(Value::UserData(lua.create_userdata(LuaTransform {
                position: Vec3::new(value[0], value[1], value[2]),
                rotation: glam::Quat::from_xyzw(value[3], value[4], value[5], value[6]),
                ..LuaTransform::IDENTITY
            })?))
        }
        RemoteValue::Color(value) => Ok(Value::UserData(lua.create_userdata(LuaColor(*value))?)),
        RemoteValue::Buffer(bytes) => Ok(Value::Buffer(lua.create_buffer(bytes)?)),
        RemoteValue::UDim(scale, offset) => Ok(Value::UserData(lua.create_userdata(LuaUDim {
            scale: *scale,
            offset: *offset,
        })?)),
        RemoteValue::UDim2 {
            x_scale,
            x_offset,
            y_scale,
            y_offset,
        } => Ok(Value::UserData(lua.create_userdata(LuaUDim2 {
            x: LuaUDim {
                scale: *x_scale,
                offset: *x_offset,
            },
            y: LuaUDim {
                scale: *y_scale,
                offset: *y_offset,
            },
        })?)),
        RemoteValue::EnumItem { enum_type, value } => {
            match lua_enum_item_by_name_and_value(lua, enum_type, *value)? {
                Some(item) => Ok(item),
                None => Ok(Value::Number(f64::from(*value))),
            }
        }
    }
}

pub(crate) fn lua_player_value(lua: &Lua, ctx: &Ctx, player_id: i64) -> mlua::Result<Value> {
    let instance = ctx.world.borrow().data_model.player_instance(player_id);
    match instance {
        Some(id) => instance_value(lua, ctx, id),
        None => remote_lua_player(ctx, player_id).into_lua(lua),
    }
}

pub(super) fn remote_lua_player(ctx: &Ctx, player_id: i64) -> LuaPlayer {
    let username = {
        let world = ctx.world.borrow();
        world
            .data_model
            .player_instance(player_id)
            .and_then(|id| world.node(id).map(|node| node.name.clone()))
            .unwrap_or_else(|| format!("Player{player_id}"))
    };
    LuaPlayer {
        ctx: ctx.clone(),
        player_id,
        username,
    }
}

fn lua_enum_item_by_name_and_value(
    lua: &Lua,
    enum_type: &str,
    value: u32,
) -> mlua::Result<Option<Value>> {
    let Ok(root) = lua.globals().get::<mlua::Table>("Enum") else {
        return Ok(None);
    };
    let Ok(table) = root.get::<mlua::Table>(enum_type) else {
        return Ok(None);
    };
    for pair in table.pairs::<Value, Value>() {
        let (_, item) = pair?;
        if let Value::UserData(data) = &item
            && let Ok(item) = data.borrow::<LuaEnumItem>()
            && item.value == value
        {
            return Ok(Some(Value::UserData(data.clone())));
        }
    }
    Ok(None)
}
