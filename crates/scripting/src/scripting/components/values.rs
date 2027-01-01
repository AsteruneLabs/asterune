use glam::{Quat, Vec2, Vec3};
use mlua::{IntoLua, Lua, Value};

use crate::enums;
use crate::instance::InstanceId;
use crate::instance::ecs::{
    ComponentError, EnumMembers, FieldDef, FieldType, FieldValue, MAX_NESTING,
};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::{InstanceRef, instance_ref, instance_value};
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::dimensions::{LuaUDim, LuaUDim2, LuaVec2};
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::values::spatial::LuaVec3;
use crate::scripting::values::transform::LuaTransform;

pub(crate) fn lua_type_name(value: &Value) -> String {
    match value {
        Value::UserData(data) => data
            .metatable()
            .ok()
            .and_then(|meta| meta.get::<String>("__type").ok())
            .unwrap_or_else(|| {
                if data.is::<LuaEnumItem>() {
                    "EnumItem".to_owned()
                } else {
                    "userdata".to_owned()
                }
            }),
        Value::Integer(_) => "number".to_owned(),
        Value::Vector(_) => "Vector3".to_owned(),
        other => other.type_name().to_owned(),
    }
}

fn plain_field_value(value: &Value) -> Option<FieldValue> {
    Some(match value {
        Value::Boolean(value) => FieldValue::Bool(*value),
        Value::Integer(value) => FieldValue::Int(i64::from(*value)),
        Value::Number(value) => FieldValue::Float(*value),
        Value::String(value) => FieldValue::String(value.to_str().ok()?.to_owned()),
        Value::Vector(vector) => FieldValue::Vector3([vector.x(), vector.y(), vector.z()]),
        Value::UserData(data) => {
            if let Ok(item) = data.borrow::<LuaEnumItem>() {
                FieldValue::Enum(item.name.to_owned())
            } else if let Ok(vector) = data.borrow::<LuaVec2>() {
                FieldValue::Vector2(vector.0.to_array())
            } else if let Ok(color) = data.borrow::<LuaColor>() {
                FieldValue::Color(color.0)
            } else if let Ok(udim) = data.borrow::<LuaUDim2>() {
                FieldValue::UDim2 {
                    x: (udim.x.scale, udim.x.offset),
                    y: (udim.y.scale, udim.y.offset),
                }
            } else if let Ok(transform) = data.borrow::<LuaTransform>() {
                FieldValue::Transform {
                    position: transform.position.to_array(),
                    rotation: transform.rotation.to_array(),
                }
            } else {
                return None;
            }
        }
        _ => return None,
    })
}

pub(crate) fn field_from_lua(
    component: &str,
    field: &FieldDef,
    value: &Value,
) -> Result<FieldValue, ComponentError> {
    field_from_lua_resolved(component, field, value, None)
}

pub(crate) fn resolve_instance(value: &Value) -> Option<InstanceRef> {
    matches!(value, Value::UserData(_)).then(|| instance_ref(value))
}

pub(crate) fn field_from_lua_resolved(
    component: &str,
    field: &FieldDef,
    value: &Value,
    resolved: Option<InstanceRef>,
) -> Result<FieldValue, ComponentError> {
    let wrong = |got: String| ComponentError::WrongType {
        component: component.to_owned(),
        field: field.name.clone(),
        expected: field.ty.expected(),
        got,
    };
    if let (FieldType::Enum(EnumMembers::Engine(expected)), Value::UserData(data)) =
        (&field.ty, value)
        && let Ok(item) = data.borrow::<LuaEnumItem>()
        && item.enum_type != *expected
    {
        return Err(wrong(format!(
            "EnumItem (Enum.{}.{})",
            item.enum_type, item.name
        )));
    }
    if let FieldType::Ref { .. } = &field.ty {
        return match value {
            Value::Nil => Ok(FieldValue::Ref(None)),
            other => match resolved.unwrap_or_else(|| instance_ref(other)) {
                InstanceRef::Id(id) => Ok(FieldValue::Ref(Some(id))),
                InstanceRef::Missing(why) => Err(wrong(format!("Instance that is gone ({why})"))),
                InstanceRef::Other => Err(wrong(lua_type_name(other))),
            },
        };
    }
    if field.ty.is_composite() {
        let shaped = shaped_from_lua(&field.ty, value, 0).map_err(wrong)?;
        return field.coerce(component, shaped);
    }
    let Some(plain) = plain_field_value(value) else {
        return Err(wrong(lua_type_name(value)));
    };
    field.coerce(component, plain)
}

fn shaped_from_lua(ty: &FieldType, value: &Value, depth: usize) -> Result<FieldValue, String> {
    if depth > MAX_NESTING + 1 {
        return Err("table nested too deep".to_owned());
    }
    let table = |value: &Value| match value {
        Value::Table(table) => Ok(table.clone()),
        other => Err(lua_type_name(other)),
    };
    Ok(match ty {
        FieldType::Optional(inner) => match value {
            Value::Nil => FieldValue::Nil,
            other => shaped_from_lua(inner, other, depth + 1)?,
        },
        FieldType::Enum(EnumMembers::Engine(expected)) => {
            if let Value::UserData(data) = value
                && let Ok(item) = data.borrow::<LuaEnumItem>()
                && item.enum_type != *expected
            {
                return Err(format!("EnumItem (Enum.{}.{})", item.enum_type, item.name));
            }
            plain_field_value(value).ok_or_else(|| lua_type_name(value))?
        }
        FieldType::Buffer { .. } => match value {
            Value::Buffer(buffer) => FieldValue::Buffer(buffer.to_vec()),
            other => return Err(lua_type_name(other)),
        },
        FieldType::List { item, .. } => {
            let table = table(value)?;
            let length = table.raw_len();
            let mut items = Vec::with_capacity(length);
            for index in 1..=length {
                let entry: Value = table.raw_get(index).map_err(|error| error.to_string())?;
                items.push(shaped_from_lua(item, &entry, depth + 1)?);
            }
            for pair in table.pairs::<Value, Value>() {
                let (key, _) = pair.map_err(|error| error.to_string())?;
                if !matches!(key, Value::Integer(at) if at >= 1 && at as usize <= length) {
                    return Err("table with keys a list does not have".to_owned());
                }
            }
            FieldValue::List(items)
        }
        FieldType::Map { value: item, .. } => {
            let mut entries = Vec::new();
            for pair in table(value)?.pairs::<Value, Value>() {
                let (key, entry) = pair.map_err(|error| error.to_string())?;
                let key = plain_field_value(&key)
                    .ok_or_else(|| format!("table keyed by a {}", lua_type_name(&key)))?;
                entries.push((key, shaped_from_lua(item, &entry, depth + 1)?));
            }
            FieldValue::Map(entries)
        }
        FieldType::Struct(fields) => {
            let mut given = Vec::new();
            for pair in table(value)?.pairs::<Value, Value>() {
                let (key, entry) = pair.map_err(|error| error.to_string())?;
                let Value::String(name) = &key else {
                    return Err(format!("table keyed by a {}", lua_type_name(&key)));
                };
                let name = name.to_str().map_err(|error| error.to_string())?.to_owned();
                let shaped = match fields.iter().find(|field| field.name == name) {
                    Some(field) => shaped_from_lua(&field.ty, &entry, depth + 1)?,
                    None => plain_field_value(&entry).unwrap_or(FieldValue::Nil),
                };
                given.push((name, shaped));
            }
            FieldValue::Struct(given)
        }
        _ => match value {
            Value::Nil => FieldValue::Nil,
            other => plain_field_value(other).ok_or_else(|| lua_type_name(other))?,
        },
    })
}

pub(crate) fn ref_to_lua(lua: &Lua, ctx: &Ctx, target: Option<InstanceId>) -> mlua::Result<Value> {
    let Some(id) = target else {
        return Ok(Value::Nil);
    };
    let present = ctx.world.with_read(|world| world.node(id).is_some());
    if present {
        instance_value(lua, ctx, id)
    } else {
        Ok(Value::Nil)
    }
}

pub(crate) fn field_to_lua(
    lua: &Lua,
    ctx: &Ctx,
    ty: &FieldType,
    value: &FieldValue,
) -> mlua::Result<Value> {
    let mut ty = ty;
    while let FieldType::Optional(inner) = ty {
        ty = inner;
    }
    Ok(match value {
        FieldValue::Ref(target) => ref_to_lua(lua, ctx, *target)?,
        FieldValue::Bool(value) => Value::Boolean(*value),
        FieldValue::Int(value) => match i32::try_from(*value) {
            Ok(value) => Value::Integer(value),
            Err(_) => Value::Number(*value as f64),
        },
        FieldValue::Float(value) => Value::Number(*value),
        FieldValue::String(value) => Value::String(lua.create_string(value)?),
        FieldValue::Enum(name) => match ty {
            FieldType::Enum(EnumMembers::Engine(enum_type)) => {
                match enums::enum_items(enum_type)
                    .and_then(|items| items.iter().find(|(item, _)| *item == name))
                {
                    Some((item, number)) => LuaEnumItem {
                        enum_type,
                        name: item,
                        value: *number,
                    }
                    .into_lua(lua)?,
                    None => Value::String(lua.create_string(name)?),
                }
            }
            _ => Value::String(lua.create_string(name)?),
        },
        FieldValue::Vector2(value) => LuaVec2(Vec2::from_array(*value)).into_lua(lua)?,
        FieldValue::Vector3(value) => LuaVec3(Vec3::from_array(*value)).into_lua(lua)?,
        FieldValue::Color(value) => LuaColor(*value).into_lua(lua)?,
        FieldValue::UDim2 { x, y } => LuaUDim2 {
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
        FieldValue::Transform { position, rotation } => LuaTransform {
            position: Vec3::from_array(*position),
            rotation: Quat::from_array(*rotation),
            ..LuaTransform::IDENTITY
        }
        .into_lua(lua)?,
        FieldValue::Nil => Value::Nil,
        FieldValue::Buffer(bytes) => Value::Buffer(lua.create_buffer(bytes)?),
        FieldValue::List(items) => {
            let item = match ty {
                FieldType::List { item, .. } => item.as_ref(),
                other => other,
            };
            let table = lua.create_table_with_capacity(items.len(), 0)?;
            for value in items {
                table.raw_push(field_to_lua(lua, ctx, item, value)?)?;
            }
            Value::Table(table)
        }
        FieldValue::Map(entries) => {
            let (key_ty, value_ty) = match ty {
                FieldType::Map { key, value, .. } => (key.as_ref(), value.as_ref()),
                other => (other, other),
            };
            let table = lua.create_table_with_capacity(0, entries.len())?;
            for (key, value) in entries {
                table.raw_set(
                    field_to_lua(lua, ctx, key_ty, key)?,
                    field_to_lua(lua, ctx, value_ty, value)?,
                )?;
            }
            Value::Table(table)
        }
        FieldValue::Struct(fields) => {
            let table = lua.create_table_with_capacity(0, fields.len())?;
            for (name, value) in fields {
                let field_ty = match ty {
                    FieldType::Struct(declared) => declared
                        .iter()
                        .find(|field| field.name == *name)
                        .map_or(ty, |field| &field.ty),
                    other => other,
                };
                table.raw_set(name.as_str(), field_to_lua(lua, ctx, field_ty, value)?)?;
            }
            Value::Table(table)
        }
    })
}
