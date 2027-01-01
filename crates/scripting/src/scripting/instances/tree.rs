use asterune_game_protocol::constants::MAX_REMOTE_BUFFER_BYTES;
use asterune_game_protocol::replication::MAX_REMOTE_ARGUMENTS;
use mlua::{Lua, MultiValue, Value, Variadic};

use crate::instance::object::ComponentKind;
use crate::instance::{
    ColorSequenceComponent, ColorSequenceKeypointComponent, InstanceComponent, InstanceId,
    NumberRangeComponent, NumberSequenceComponent, NumberSequenceKeypointComponent,
};
use crate::profiler::sampler::Entered;
use crate::scripting::bindings::navigation::LuaPathfindingLink;
use crate::scripting::bindings::shader_effect::LuaShaderEffect;
use crate::scripting::bindings::shader_source::{
    LuaGuiShader, LuaParticleOperator, LuaSurfaceShader,
};
use crate::scripting::characters::controller::LuaMovement;
use crate::scripting::characters::player::LuaPlayer;
use crate::scripting::components::{api, handle};
use crate::scripting::context::Ctx;
use crate::scripting::instances::universal::InstanceHandle;
use crate::scripting::objects::object::LuaObject;
use crate::scripting::parallel::shared_lua::{from_shared, to_shared};
use crate::scripting::services::game::LuaGame;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::services::sound::LuaAudio;
use crate::scripting::services::world::LuaWorld;
use crate::scripting::signals::{Hub, VmFunction, new_hub};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::sequences::{
    LuaColorSequence, LuaColorSequenceKeypoint, LuaNumberRange, LuaNumberSequence,
    LuaNumberSequenceKeypoint,
};
use crate::scripting::values::transform::LuaTransform;
use crate::world::World;

#[derive(Clone)]
pub(crate) struct LuaTreeInstance {
    pub(crate) ctx: Ctx,
    pub(crate) id: InstanceId,
    pub(crate) class: Option<crate::instance::ClassId>,
}

pub(crate) fn instance_hub(ctx: &Ctx, id: InstanceId, name: &'static str) -> Hub {
    if let Some(hub) = ctx.instance_events.borrow().get(&(id, name)) {
        return hub.clone();
    }
    ctx.note_scripted(id);
    ctx.instance_events
        .borrow_mut()
        .entry((id, name))
        .or_insert_with(new_hub)
        .clone()
}
pub(crate) fn fire_zero_arg_instance_signal(ctx: &Ctx, id: InstanceId, name: &'static str) {
    let Some(hub) = ctx.instance_events.borrow().get(&(id, name)).cloned() else {
        return;
    };
    ctx.queue_parallel_listeners(&hub, &[]);
    let callbacks = hub
        .borrow()
        .listeners
        .iter()
        .map(|(_, callback)| callback.clone())
        .collect::<Vec<_>>();
    for callback in callbacks {
        let _timed = Entered::new();
        let _ = callback.call::<()>(());
    }
}

pub(crate) struct InstanceValues {
    pub(crate) cache: mlua::Table,
    pub(crate) builtins: mlua::Table,
    pub(crate) services: mlua::Table,
    pub(crate) world_root: Value,
}

pub(crate) fn instance_value(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    let cache = {
        let Some(values) = lua.app_data_ref::<InstanceValues>() else {
            return instance_value_by_registry(lua, ctx, id);
        };
        let service = values.services.raw_get::<Value>(id)?;
        if !service.is_nil() {
            return Ok(service);
        }
        let expected = {
            let world = ctx.world.borrow();
            if id == world.world_root_id() {
                return Ok(values.world_root.clone());
            }
            kind_in(&world, id)
        };
        if let Value::UserData(data) = values.cache.raw_get::<Value>(id)?
            && holds(&data, expected)
        {
            return Ok(Value::UserData(data));
        }
        values.cache.clone()
    };
    let value = build_instance_value(lua, ctx, id)?;
    if let Value::UserData(data) = &value {
        cache.raw_set(id, value.clone())?;
        let _ = data.set_user_value(id);
    }
    Ok(value)
}

fn holds(data: &mlua::AnyUserData, kind: InstanceKind) -> bool {
    match kind {
        InstanceKind::Object => data.is::<LuaObject>(),
        InstanceKind::ShaderEffect => data.is::<LuaShaderEffect>(),
        InstanceKind::SurfaceShader => data.is::<LuaSurfaceShader>(),
        InstanceKind::ParticleOperator => data.is::<LuaParticleOperator>(),
        InstanceKind::GuiShader => data.is::<LuaGuiShader>(),
        InstanceKind::PathfindingLink => data.is::<LuaPathfindingLink>(),
        InstanceKind::Player => data.is::<LuaPlayer>(),
        InstanceKind::Tree => data.is::<LuaTreeInstance>(),
    }
}

fn instance_value_by_registry(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    if let Some(cached) = cached_instance_value(lua, ctx, id)? {
        return Ok(cached);
    }
    let value = build_instance_value(lua, ctx, id)?;
    if let Value::UserData(data) = &value {
        if let Ok(cache) = lua.named_registry_value::<mlua::Table>("asterune_instance_values") {
            cache.set(id, value.clone())?;
        }
        let _ = data.set_user_value(id);
    }
    Ok(value)
}

fn recorded_instance_id(value: &Value) -> Option<InstanceId> {
    let Value::UserData(data) = value else {
        return None;
    };
    data.user_value::<Option<InstanceId>>().ok().flatten()
}

pub(crate) fn known_instance_value(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    if let Ok(cache) = lua.named_registry_value::<mlua::Table>("asterune_instance_values")
        && let known @ Value::UserData(_) = cache.get::<Value>(id)?
    {
        return Ok(known);
    }
    instance_value(lua, ctx, id)
}

pub(crate) fn cached_instance_value(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
) -> mlua::Result<Option<Value>> {
    let Ok(cache) = lua.named_registry_value::<mlua::Table>("asterune_instance_values") else {
        return Ok(None);
    };
    let cached = cache.get::<Value>(id)?;
    let Value::UserData(data) = &cached else {
        return Ok(None);
    };
    let cached_kind = if data.is::<LuaObject>() {
        InstanceKind::Object
    } else if data.is::<LuaPlayer>() {
        InstanceKind::Player
    } else if data.is::<LuaTreeInstance>() {
        InstanceKind::Tree
    } else {
        return Ok(None);
    };
    if cached_kind != instance_kind(ctx, id) {
        return Ok(None);
    }
    Ok(Some(cached.clone()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InstanceKind {
    Object,
    PathfindingLink,
    ShaderEffect,
    SurfaceShader,
    ParticleOperator,
    GuiShader,
    Player,
    Tree,
}

fn instance_kind(ctx: &Ctx, id: InstanceId) -> InstanceKind {
    kind_in(&ctx.world.borrow(), id)
}

fn kind_in(world: &World, id: InstanceId) -> InstanceKind {
    let Some(node) = world.node(id) else {
        return InstanceKind::Tree;
    };
    match &node.component {
        InstanceComponent::Object(_) => InstanceKind::Object,
        InstanceComponent::Pathfinding(_) => InstanceKind::PathfindingLink,
        InstanceComponent::ShaderEffect(_) => InstanceKind::ShaderEffect,
        InstanceComponent::ShaderSource(_)
            if node.class == crate::instance::ClassId::ParticleOperator =>
        {
            InstanceKind::ParticleOperator
        }
        InstanceComponent::ShaderSource(_) if node.class == crate::instance::ClassId::GuiShader => {
            InstanceKind::GuiShader
        }
        InstanceComponent::ShaderSource(_) => InstanceKind::SurfaceShader,
        _ if node.class == crate::instance::ClassId::Player
            && world
                .data_model
                .player_records()
                .iter()
                .any(|(player_id, _)| world.data_model.player_instance(*player_id) == Some(id)) =>
        {
            InstanceKind::Player
        }
        _ => InstanceKind::Tree,
    }
}

fn build_instance_value(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    if let Ok(services) = lua.named_registry_value::<mlua::Table>("asterune_service_instances")
        && let Ok(service) = services.get::<Value>(id)
        && !matches!(service, Value::Nil)
    {
        return Ok(service);
    }
    let world = ctx.world.borrow();
    if id == world.world_root_id() {
        return lua.named_registry_value("asterune_world");
    }
    let class = world.node(id).map(|node| node.class);
    let is_part = world
        .node(id)
        .is_some_and(|node| matches!(node.component, InstanceComponent::Object(_)));
    let player = world
        .node(id)
        .filter(|node| node.class == crate::instance::ClassId::Player)
        .and_then(|node| {
            world
                .data_model
                .player_records()
                .into_iter()
                .find(|(player_id, _)| world.data_model.player_instance(*player_id) == Some(id))
                .map(|(player_id, _)| (player_id, node.name.clone()))
        });
    drop(world);
    if class == Some(crate::instance::ClassId::ShaderEffect) {
        Ok(Value::UserData(lua.create_userdata(LuaShaderEffect {
            ctx: ctx.clone(),
            id,
        })?))
    } else if class == Some(crate::instance::ClassId::SurfaceShader) {
        Ok(Value::UserData(lua.create_userdata(LuaSurfaceShader {
            ctx: ctx.clone(),
            id,
        })?))
    } else if class == Some(crate::instance::ClassId::ParticleOperator) {
        Ok(Value::UserData(lua.create_userdata(
            LuaParticleOperator {
                ctx: ctx.clone(),
                id,
            },
        )?))
    } else if class == Some(crate::instance::ClassId::GuiShader) {
        Ok(Value::UserData(lua.create_userdata(LuaGuiShader {
            ctx: ctx.clone(),
            id,
        })?))
    } else if class == Some(crate::instance::ClassId::PathfindingLink) {
        Ok(Value::UserData(lua.create_userdata(
            LuaPathfindingLink {
                ctx: ctx.clone(),
                id,
            },
        )?))
    } else if is_part {
        Ok(Value::UserData(lua.create_userdata(LuaObject {
            ctx: ctx.clone(),
            id,
        })?))
    } else if let Some((player_id, username)) = player {
        Ok(Value::UserData(lua.create_userdata(LuaPlayer {
            ctx: ctx.clone(),
            player_id,
            username,
        })?))
    } else {
        Ok(Value::UserData(lua.create_userdata(LuaTreeInstance {
            ctx: ctx.clone(),
            id,
            class,
        })?))
    }
}

pub(crate) fn property_or_child(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    name: &str,
) -> mlua::Result<Value> {
    let world = ctx.world.borrow();
    let child = world.instances().find_first_child(id, name, false);
    let class = world
        .node(id)
        .map(|node| node.class.name())
        .unwrap_or("Instance");
    drop(world);
    match child {
        Some(child) => instance_value(lua, ctx, child),
        None => Err(crate::scripting::access::not_a_member(name, class)),
    }
}

pub(crate) enum InstanceRef {
    Id(InstanceId),
    Missing(String),
    Other,
}

pub(crate) fn instance_ref(value: &Value) -> InstanceRef {
    let Value::UserData(data) = value else {
        return InstanceRef::Other;
    };
    if let Ok(instance) = data.borrow::<LuaTreeInstance>() {
        return InstanceRef::Id(instance.id);
    }
    if let Ok(part) = data.borrow::<LuaObject>() {
        return InstanceRef::Id(part.id);
    }
    if let Ok(player) = data.borrow::<LuaPlayer>() {
        return match player.instance_id() {
            Some(id) => InstanceRef::Id(id),
            None => InstanceRef::Missing("Player has left".into()),
        };
    }
    if let Ok(service) = data.borrow::<LuaServiceObject>() {
        return InstanceRef::Id(service.id);
    }
    if let Ok(world_root) = data.borrow::<LuaWorld>() {
        return InstanceRef::Id(world_root.ctx.world.borrow().world_root_id());
    }
    if let Ok(sound) = data.borrow::<LuaAudio>() {
        return match sound.handle_id() {
            Ok(id) => InstanceRef::Id(id),
            Err(_) => InstanceRef::Missing("Audio does not exist in this context".into()),
        };
    }
    if let Some(id) = recorded_instance_id(value) {
        return InstanceRef::Id(id);
    }
    if let Ok(game) = data.borrow::<LuaGame>() {
        return InstanceRef::Id(game.ctx.world.borrow().data_model.root);
    }
    InstanceRef::Other
}

pub(crate) fn parent_id(_ctx: &Ctx, value: &Value) -> mlua::Result<Option<InstanceId>> {
    if matches!(value, Value::Nil) {
        return Ok(None);
    }
    match instance_ref(value) {
        InstanceRef::Id(id) => Ok(Some(id)),
        InstanceRef::Missing(why) => Err(mlua::Error::runtime(why)),
        InstanceRef::Other => Err(mlua::Error::runtime("Parent must be an Instance or nil")),
    }
}
pub(crate) fn tree_instance_reference(value: Value) -> mlua::Result<Option<InstanceId>> {
    if matches!(value, Value::Nil) {
        return Ok(None);
    }
    match instance_ref(&value) {
        InstanceRef::Id(id) => Ok(Some(id)),
        InstanceRef::Missing(_) => Ok(None),
        InstanceRef::Other => Err(mlua::Error::runtime("expected Instance or nil")),
    }
}
pub(crate) fn is_player_value(ctx: &Ctx, value: &Value) -> mlua::Result<bool> {
    match value {
        Value::UserData(data) => {
            if data.borrow::<LuaPlayer>().is_ok() {
                return Ok(true);
            }
            if let Ok(instance) = data.borrow::<LuaTreeInstance>() {
                return Ok(ctx
                    .world
                    .borrow()
                    .node(instance.id)
                    .is_some_and(|node| node.class == crate::instance::ClassId::Player));
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}
pub(crate) fn number_range_item(value: NumberRangeComponent) -> LuaNumberRange {
    LuaNumberRange {
        min: value.min,
        max: value.max,
    }
}
pub(crate) fn number_sequence_item(value: &[NumberSequenceKeypointComponent]) -> LuaNumberSequence {
    LuaNumberSequence {
        keypoints: value
            .iter()
            .map(|key| LuaNumberSequenceKeypoint {
                time: key.time,
                value: key.value,
                envelope: key.envelope,
            })
            .collect(),
    }
}
pub(crate) fn color_sequence_item(value: &[ColorSequenceKeypointComponent]) -> LuaColorSequence {
    LuaColorSequence {
        keypoints: value
            .iter()
            .map(|key| LuaColorSequenceKeypoint {
                time: key.time,
                value: key.value,
                envelope: key.envelope,
            })
            .collect(),
    }
}
pub(crate) fn number_range_component(value: LuaNumberRange) -> NumberRangeComponent {
    NumberRangeComponent::new(value.min, value.max)
}
pub(crate) fn number_sequence_component(value: LuaNumberSequence) -> NumberSequenceComponent {
    value
        .keypoints
        .into_iter()
        .map(|key| NumberSequenceKeypointComponent {
            time: key.time,
            value: key.value,
            envelope: key.envelope,
        })
        .collect()
}
pub(crate) fn color_sequence_component(value: LuaColorSequence) -> ColorSequenceComponent {
    value
        .keypoints
        .into_iter()
        .map(|key| ColorSequenceKeypointComponent {
            time: key.time,
            value: key.value,
            envelope: key.envelope,
        })
        .collect()
}
pub(crate) fn enum_item(
    enum_type: &'static str,
    items: &[(&'static str, u32)],
    value: u32,
) -> LuaEnumItem {
    let (name, value) = items
        .iter()
        .find(|(_, candidate)| *candidate == value)
        .copied()
        .unwrap_or(items[0]);
    LuaEnumItem {
        enum_type,
        name,
        value,
    }
}
pub(crate) fn enum_value(
    value: LuaEnumItem,
    enum_type: &'static str,
    max: u32,
) -> mlua::Result<u8> {
    if value.enum_type == enum_type && value.value <= max {
        Ok(value.value as u8)
    } else {
        Err(mlua::Error::runtime(format!("expected Enum.{enum_type}")))
    }
}

pub(crate) fn remote_value(
    value: Value,
    depth: usize,
) -> mlua::Result<asterune_game_protocol::RemoteValue> {
    use asterune_game_protocol::{RemoteValue, SharedString, Vec3 as NetVec3};
    if depth > 8 {
        return Err(mlua::Error::runtime("remote argument nesting exceeds 8"));
    }
    Ok(match value {
        Value::Nil => RemoteValue::Nil,
        Value::Boolean(value) => RemoteValue::Bool(value),
        Value::Integer(value) => RemoteValue::Number(value as f64),
        Value::Number(value) if value.is_finite() => RemoteValue::Number(value),
        Value::Number(_) => {
            return Err(mlua::Error::runtime("remote numbers must be finite"));
        }
        Value::String(value) => {
            let value = value.to_str()?.to_owned();
            let id = value.bytes().fold(0x811c_9dc5u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
            });
            RemoteValue::String(SharedString {
                id,
                value: Some(value),
            })
        }
        Value::Table(table) => {
            let mut array = Vec::new();
            for value in table.sequence_values::<Value>() {
                array.push(remote_value(value?, depth + 1)?);
            }
            let sequence_len = array.len();
            let mut entries = Vec::new();
            for pair in table.pairs::<Value, Value>() {
                let (key, value) = pair?;
                if let Value::Integer(index) = key
                    && index >= 1
                    && index as usize <= sequence_len
                {
                    continue;
                }
                entries.push((
                    remote_value(key, depth + 1)?,
                    remote_value(value, depth + 1)?,
                ));
            }
            if entries.is_empty() {
                RemoteValue::Array(array)
            } else {
                entries.extend(
                    array
                        .into_iter()
                        .enumerate()
                        .map(|(index, value)| (RemoteValue::Number(index as f64 + 1.0), value)),
                );
                entries.sort_by_key(|a| remote_key_order(&a.0));
                RemoteValue::Map(entries)
            }
        }
        Value::Vector(vector) => {
            RemoteValue::Vector3(NetVec3([vector.x(), vector.y(), vector.z()]))
        }
        Value::Buffer(buffer) => {
            let bytes = buffer.to_vec();
            if bytes.len() > MAX_REMOTE_BUFFER_BYTES {
                return Err(mlua::Error::runtime(format!(
                    "a remote buffer may hold at most {} bytes, this one holds {}",
                    MAX_REMOTE_BUFFER_BYTES,
                    bytes.len()
                )));
            }
            RemoteValue::Buffer(bytes)
        }
        Value::UserData(data) => {
            if let Ok(value) = data.borrow::<LuaTreeInstance>() {
                RemoteValue::Instance(value.id)
            } else if let Ok(value) = data.borrow::<LuaObject>() {
                RemoteValue::Instance(value.id)
            } else if let Ok(value) = data.borrow::<LuaPlayer>() {
                match value
                    .ctx
                    .world
                    .borrow()
                    .data_model
                    .player_instance(value.player_id)
                {
                    Some(id) => RemoteValue::Instance(id),
                    None => RemoteValue::Nil,
                }
            } else if let Ok(value) = data.borrow::<LuaVec2>() {
                RemoteValue::Vector2(value.0.to_array())
            } else if let Ok(value) = data.borrow::<LuaTransform>() {
                let position = value.position.to_array();
                let rotation = value.rotation.to_array();
                RemoteValue::Transform([
                    position[0],
                    position[1],
                    position[2],
                    rotation[0],
                    rotation[1],
                    rotation[2],
                    rotation[3],
                ])
            } else if let Ok(value) = data.borrow::<LuaColor>() {
                RemoteValue::Color(value.0)
            } else if let Ok(value) = data.borrow::<LuaUDim>() {
                RemoteValue::UDim(value.scale, value.offset)
            } else if let Ok(value) = data.borrow::<LuaUDim2>() {
                RemoteValue::UDim2 {
                    x_scale: value.x.scale,
                    x_offset: value.x.offset,
                    y_scale: value.y.scale,
                    y_offset: value.y.offset,
                }
            } else if let Ok(value) = data.borrow::<LuaEnumItem>() {
                RemoteValue::EnumItem {
                    enum_type: value.enum_type.to_owned(),
                    value: value.value,
                }
            } else {
                return Err(mlua::Error::runtime("unsupported remote argument type"));
            }
        }
        _ => {
            return Err(mlua::Error::runtime("unsupported remote argument type"));
        }
    })
}

fn remote_key_order(key: &asterune_game_protocol::RemoteValue) -> (u8, String) {
    use asterune_game_protocol::RemoteValue;
    match key {
        RemoteValue::Number(value) => (0, format!("{value:+030.10}")),
        RemoteValue::String(value) => (1, value.value.clone().unwrap_or_default()),
        RemoteValue::Bool(value) => (2, value.to_string()),
        other => (3, format!("{other:?}")),
    }
}

pub(crate) fn remote_arguments(
    values: Variadic<Value>,
) -> mlua::Result<Vec<asterune_game_protocol::RemoteValue>> {
    if values.len() > MAX_REMOTE_ARGUMENTS {
        return Err(mlua::Error::runtime("too many remote arguments"));
    }
    values
        .into_iter()
        .map(|value| remote_value(value, 0))
        .collect()
}

pub(crate) fn checked_remote_arguments(
    ctx: &Ctx,
    remote: InstanceId,
    arguments: mlua::Variadic<Value>,
) -> mlua::Result<Vec<asterune_game_protocol::RemoteValue>> {
    let arguments = remote_arguments(arguments)?;
    ctx.check_remote_arguments(remote, &arguments)
        .map_err(|why| {
            mlua::Error::runtime(format!(
                "the remote's arguments do not fit its types: {why}"
            ))
        })?;
    Ok(arguments)
}

pub(crate) fn fire_hub(from: &Lua, ctx: &Ctx, hub: &Hub, args: &[Value]) {
    let single = {
        let hub = hub.borrow();
        match hub.listeners.as_slice() {
            [] => None,
            [(_, callback)] => Some(Ok(callback.clone())),
            many => Some(Err(many
                .iter()
                .map(|(_, callback)| callback.clone())
                .collect::<Vec<_>>())),
        }
    };
    match single {
        None => {}
        Some(Ok(callback)) => call_listener(from, ctx, &callback, args),
        Some(Err(callbacks)) => {
            for callback in callbacks {
                call_listener(from, ctx, &callback, args);
            }
        }
    }
    if !hub.borrow().waiters.is_empty() {
        ctx.wake_waiters(from, hub, args);
    }
}

fn call_listener(from: &Lua, ctx: &Ctx, callback: &VmFunction, args: &[Value]) {
    let Some(vm) = callback.vm() else {
        return;
    };
    if vm.same_state(from) {
        let _timed = Entered::new();
        let _ = callback.call::<()>(mlua::ValuesRef(args));
        return;
    }
    let Some(args) = args_for(from, &vm, ctx, args) else {
        ctx.report_uncrossable_argument();
        return;
    };
    let _timed = Entered::new();
    let _ = callback.call::<()>(MultiValue::from_vec(args));
}

pub(crate) fn args_for(from: &Lua, to: &Lua, ctx: &Ctx, args: &[Value]) -> Option<Vec<Value>> {
    if to.same_state(from) {
        return Some(args.to_vec());
    }
    let mut crossed = Vec::with_capacity(args.len());
    for argument in args {
        match argument {
            Value::Nil | Value::Boolean(_) | Value::Integer(_) | Value::Number(_) => {
                crossed.push(argument.clone());
            }
            Value::UserData(_) if api::is_definition_value(argument) => {
                crossed.push(api::cross_state(to, ctx, argument)?);
            }
            Value::Table(_) if handle::is_handle(from, argument) => {
                let (id, name) = handle::handle_parts(from, ctx, argument)?;
                crossed.push(handle::handle_value(to, ctx, id, &name).ok()?);
            }
            Value::UserData(data) if component_handle(data) => {
                crossed.push(cross_component_handle(to, data).ok()?);
            }
            _ => match instance_ref(argument) {
                InstanceRef::Id(id) => crossed.push(instance_value(to, ctx, id).ok()?),
                InstanceRef::Missing(_) => crossed.push(Value::Nil),
                InstanceRef::Other => {
                    let shared = to_shared(argument, 0).ok().flatten()?;
                    crossed.push(from_shared(to, &shared).ok()?);
                }
            },
        }
    }
    Some(crossed)
}

pub(crate) fn component_handle(data: &mlua::AnyUserData) -> bool {
    data.is::<crate::scripting::objects::builtin::LuaBuiltinHandle>() || data.is::<LuaMovement>()
}

fn cross_component_handle(to: &Lua, data: &mlua::AnyUserData) -> mlua::Result<Value> {
    use crate::scripting::objects::builtin::LuaBuiltinHandle;
    if let Ok(handle) = data.borrow::<LuaBuiltinHandle>() {
        return to
            .create_userdata(LuaBuiltinHandle {
                ctx: handle.ctx.clone(),
                id: handle.id,
                kind: handle.kind,
                stamp: handle.stamp,
            })
            .map(Value::UserData);
    }
    if let Ok(handle) = data.borrow::<LuaMovement>() {
        return to
            .create_userdata(LuaMovement {
                ctx: handle.ctx.clone(),
                id: handle.id,
                stamp: handle.stamp,
            })
            .map(Value::UserData);
    }
    Err(mlua::Error::runtime("not a component handle"))
}

pub(crate) fn fire_hub_in(ctx: &Ctx, hub: &Hub, args: &[Value]) {
    let Some(lua) = ctx.prompt_lua() else { return };
    ctx.queue_parallel_listeners(hub, args);
    fire_hub(&lua, ctx, hub, args);
}

pub(crate) fn controller_value(lua: &Lua, ctx: &Ctx, id: InstanceId) -> mlua::Result<Value> {
    let Some(stamp) = ctx
        .world
        .borrow()
        .instances()
        .builtin_stamp(id, ComponentKind::Movement)
    else {
        return Ok(Value::Nil);
    };
    Ok(Value::UserData(lua.create_userdata(LuaMovement {
        ctx: ctx.clone(),
        id,
        stamp,
    })?))
}
