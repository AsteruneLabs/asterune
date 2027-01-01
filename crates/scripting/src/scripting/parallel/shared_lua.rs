use glam::{Quat, Vec2, Vec3};
use mlua::{Function, IntoLua, Lua, MetaMethod, UserData, UserDataMethods, Value};

use crate::scripting::components::handle;
use crate::scripting::context::Ctx;
use crate::scripting::parallel::shared_table::{SharedKey, SharedTable, SharedValue};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::values::transform::LuaTransform;

const MAX_CONVERSION_DEPTH: usize = 32;

const KEY_MIN: f64 = -9_223_372_036_854_775_808.0;
const KEY_LIMIT: f64 = 9_223_372_036_854_775_808.0;

fn shared_key(value: &Value) -> mlua::Result<SharedKey> {
    match value {
        Value::Integer(index) => Ok(SharedKey::Int(i64::from(*index))),
        Value::Number(number)
            if number.fract() == 0.0
                && number.is_finite()
                && (KEY_MIN..KEY_LIMIT).contains(number) =>
        {
            Ok(SharedKey::Int(*number as i64))
        }
        Value::Number(number) if number.fract() == 0.0 && number.is_finite() => {
            Err(mlua::Error::runtime(format!(
                "a SharedTable key must be a string or a whole number a 64-bit integer can \
                 hold, and {number:e} is past that: every key past it would be the same key"
            )))
        }
        Value::Number(_) => Err(mlua::Error::runtime(
            "a SharedTable key must be a string or a whole number: a fractional key is a \
             different key on every machine that rounds differently",
        )),
        Value::String(text) => Ok(SharedKey::Text(text.to_str()?.to_owned())),
        other => Err(mlua::Error::runtime(format!(
            "a SharedTable key must be a string or a whole number, got {}",
            other.type_name()
        ))),
    }
}

fn shared_key_value(lua: &Lua, key: &SharedKey) -> mlua::Result<Value> {
    match key {
        SharedKey::Int(index) => Ok(match i32::try_from(*index) {
            Ok(index) => Value::Integer(index),
            Err(_) => Value::Number(*index as f64),
        }),
        SharedKey::Text(text) => lua.create_string(text).map(Value::String),
    }
}

pub(crate) fn to_shared(value: &Value, depth: usize) -> mlua::Result<Option<SharedValue>> {
    if depth > MAX_CONVERSION_DEPTH {
        return Err(mlua::Error::runtime(
            "a SharedTable cannot hold a table that nests more than 32 deep, or one that \
             contains itself",
        ));
    }
    Ok(Some(match value {
        Value::Nil => return Ok(None),
        Value::Boolean(flag) => SharedValue::Bool(*flag),
        Value::Integer(number) => SharedValue::Number(f64::from(*number)),
        Value::Number(number) => SharedValue::Number(*number),
        Value::String(text) => SharedValue::Text(text.to_str()?.to_owned()),
        Value::Table(_) if handle::looks_like_handle(value) => {
            return Err(mlua::Error::runtime(
                "a SharedTable cannot hold a component handle: it names a row of the place, not \
                 a value. Store the Instance and call GetComponent where it is needed",
            ));
        }
        Value::Table(table) => {
            let shared = SharedTable::new();
            for pair in table.clone().pairs::<Value, Value>() {
                let (key, entry) = pair?;
                let key = shared_key(&key)?;
                if let Some(entry) = to_shared(&entry, depth + 1)? {
                    shared.set(key, Some(entry))?;
                }
            }
            SharedValue::Table(shared)
        }
        Value::Vector(vector) => SharedValue::Vector3([vector.x(), vector.y(), vector.z()]),
        Value::Buffer(buffer) => SharedValue::Buffer(buffer.to_vec()),
        Value::UserData(data) => {
            if let Ok(shared) = data.borrow::<SharedTable>() {
                SharedValue::Table(shared.clone())
            } else if let Ok(vector) = data.borrow::<LuaVec2>() {
                SharedValue::Vector2(vector.0.to_array())
            } else if let Ok(color) = data.borrow::<LuaColor>() {
                SharedValue::Color(color.0)
            } else if let Ok(frame) = data.borrow::<LuaTransform>() {
                SharedValue::Transform {
                    position: frame.position.to_array(),
                    rotation: frame.rotation.to_array(),
                }
            } else if let Ok(dimension) = data.borrow::<LuaUDim>() {
                SharedValue::UDim {
                    scale: dimension.scale,
                    offset: dimension.offset,
                }
            } else if let Ok(dimension) = data.borrow::<LuaUDim2>() {
                SharedValue::UDim2 {
                    x: (dimension.x.scale, dimension.x.offset),
                    y: (dimension.y.scale, dimension.y.offset),
                }
            } else {
                return Err(mlua::Error::runtime(unshareable(
                    "that value",
                    "an Instance or a value type the engine has not made shareable",
                )));
            }
        }
        Value::Function(_) => {
            return Err(mlua::Error::runtime(unshareable(
                "a function",
                "a function closes over a VM, and two groups are two of them",
            )));
        }
        Value::Thread(_) => {
            return Err(mlua::Error::runtime(unshareable(
                "a coroutine",
                "a coroutine belongs to the thread running it",
            )));
        }
        other => {
            return Err(mlua::Error::runtime(unshareable(
                other.type_name(),
                "the engine has no way to copy it across a group boundary",
            )));
        }
    }))
}

fn unshareable(what: &str, why: &str) -> String {
    format!(
        "SharedTable cannot hold {what}: {why}. Store plain data (e.g. Vector3, number, or string) instead."
    )
}

pub(crate) fn from_shared(lua: &Lua, value: &SharedValue) -> mlua::Result<Value> {
    Ok(match value {
        SharedValue::Bool(flag) => Value::Boolean(*flag),
        SharedValue::Number(number) => Value::Number(*number),
        SharedValue::Text(text) => Value::String(lua.create_string(text)?),
        SharedValue::Vector2(array) => LuaVec2(Vec2::from_array(*array)).into_lua(lua)?,
        SharedValue::Vector3(array) => LuaVec3(Vec3::from_array(*array)).into_lua(lua)?,
        SharedValue::Color(array) => LuaColor(*array).into_lua(lua)?,
        SharedValue::Transform { position, rotation } => LuaTransform {
            position: Vec3::from_array(*position),
            rotation: Quat::from_array(*rotation),
            ..LuaTransform::IDENTITY
        }
        .into_lua(lua)?,
        SharedValue::UDim { scale, offset } => LuaUDim {
            scale: *scale,
            offset: *offset,
        }
        .into_lua(lua)?,
        SharedValue::UDim2 { x, y } => LuaUDim2 {
            x: LuaUDim {
                scale: x.0,
                offset: x.1,
            },
            y: LuaUDim {
                scale: y.0,
                offset: y.1,
            },
        }
        .into_lua(lua)?,
        SharedValue::Table(table) => table.clone().into_lua(lua)?,
        SharedValue::Buffer(bytes) => Value::Buffer(lua.create_buffer(bytes)?),
    })
}

impl UserData for SharedTable {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: Value| {
            let key = shared_key(&key)?;
            match this.get(&key) {
                Some(value) => from_shared(lua, &value),
                None => Ok(Value::Nil),
            }
        });
        methods.add_meta_function(
            MetaMethod::NewIndex,
            |_, (this, key, value): (mlua::AnyUserData, Value, Value)| {
                let key = shared_key(&key)?;
                let table = this.borrow::<SharedTable>()?.clone();
                let value = to_shared(&value, 0)?;
                table.set(key, value)
            },
        );
        methods.add_meta_method(MetaMethod::Len, |_, this, ()| Ok(this.len()));
        methods.add_meta_function(
            MetaMethod::Eq,
            |_, (this, other): (mlua::AnyUserData, Value)| {
                let Value::UserData(other) = other else {
                    return Ok(false);
                };
                let Ok(left) = this.borrow::<SharedTable>().map(|table| table.clone()) else {
                    return Ok(false);
                };
                let Ok(right) = other.borrow::<SharedTable>().map(|table| table.clone()) else {
                    return Ok(false);
                };
                Ok(left.same(&right))
            },
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "SharedTable({} {})",
                this.len(),
                if this.is_frozen() {
                    "frozen"
                } else {
                    "entries"
                }
            ))
        });
        methods.add_meta_method(MetaMethod::Iter, |lua, this, ()| {
            let snapshot = lua.create_table()?;
            for (key, value) in this.entries() {
                snapshot.set(shared_key_value(lua, &key)?, from_shared(lua, &value)?)?;
            }
            let next: Function = lua.globals().get("next")?;
            Ok((next, snapshot))
        });
    }
}

fn shared_table_argument(value: &Value, function: &str) -> mlua::Result<SharedTable> {
    if let Value::UserData(data) = value
        && let Ok(table) = data.borrow::<SharedTable>()
    {
        return Ok(table.clone());
    }
    Err(mlua::Error::runtime(format!(
        "SharedTable.{function} expects a SharedTable, got {}",
        value.type_name()
    )))
}

pub(super) fn install_shared_table(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    let shared = lua.create_table()?;

    shared.set(
        "new",
        lua.create_function(|_, initial: Option<Value>| match initial {
            None | Some(Value::Nil) => Ok(SharedTable::new()),
            Some(Value::Table(table)) => match to_shared(&Value::Table(table), 0)? {
                Some(SharedValue::Table(shared)) => Ok(shared),
                _ => Ok(SharedTable::new()),
            },
            Some(other) => Err(mlua::Error::runtime(format!(
                "SharedTable.new expects a table or nothing, got {}",
                other.type_name()
            ))),
        })?,
    )?;

    shared.set(
        "clone",
        lua.create_function(|_, (table, deep): (Value, Option<bool>)| {
            shared_table_argument(&table, "clone")?.copy(deep.unwrap_or(false), false)
        })?,
    )?;

    shared.set(
        "cloneAndFreeze",
        lua.create_function(|_, (table, deep): (Value, Option<bool>)| {
            shared_table_argument(&table, "cloneAndFreeze")?.copy(deep.unwrap_or(false), true)
        })?,
    )?;

    shared.set(
        "isFrozen",
        lua.create_function(|_, table: Value| {
            Ok(shared_table_argument(&table, "isFrozen")?.is_frozen())
        })?,
    )?;

    shared.set(
        "size",
        lua.create_function(|_, table: Value| Ok(shared_table_argument(&table, "size")?.len()))?,
    )?;

    shared.set(
        "clear",
        lua.create_function(|_, table: Value| shared_table_argument(&table, "clear")?.clear())?,
    )?;

    shared.set(
        "increment",
        lua.create_function(|_, (table, key, delta): (Value, Value, f64)| {
            let table = shared_table_argument(&table, "increment")?;
            table.increment(shared_key(&key)?, delta)
        })?,
    )?;

    shared.set(
        "update",
        lua.create_function(|lua, (table, key, transform): (Value, Value, Function)| {
            let table = shared_table_argument(&table, "update")?;
            let key = shared_key(&key)?;
            let updated = table.update(key, |current| {
                let argument = match &current {
                    Some(value) => from_shared(lua, value)?,
                    None => Value::Nil,
                };
                let next: Value = transform.call(argument)?;
                to_shared(&next, 0)
            })?;
            match &updated {
                Some(value) => from_shared(lua, value),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    shared.set(
        "toTable",
        lua.create_function(|lua, table: Value| {
            let table = shared_table_argument(&table, "toTable")?;
            let plain = lua.create_table()?;
            for (key, value) in table.entries() {
                plain.set(shared_key_value(lua, &key)?, from_shared(lua, &value)?)?;
            }
            Ok(plain)
        })?,
    )?;

    let registry_ctx = ctx.clone();
    shared.set(
        "registry",
        lua.create_function(move |_, name: String| {
            if name.is_empty() {
                return Err(mlua::Error::runtime(
                    "SharedTable.registry expects a non-empty name",
                ));
            }
            Ok(registry_ctx
                .parallel
                .registry
                .borrow_mut()
                .entry(name)
                .or_insert_with(SharedTable::new)
                .clone())
        })?,
    )?;

    globals.set("SharedTable", shared)?;
    Ok(())
}
