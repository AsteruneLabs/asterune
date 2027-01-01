use mlua::Value;

use crate::enums;
use crate::instance::object::{ObjectComponent, Shape};
use crate::scripting::context::Ctx;
use crate::scripting::values::identity::LuaEnumItem;
use crate::world::CharacterStateType;

pub(crate) struct LuaObject {
    pub(crate) ctx: Ctx,
    pub(crate) id: u64,
}

impl LuaObject {
    pub(crate) fn read_object<T>(&self, f: impl FnOnce(&ObjectComponent) -> T) -> mlua::Result<T> {
        let world = self.ctx.world.borrow();
        let object = world
            .object(self.id)
            .ok_or_else(|| mlua::Error::runtime("Object is destroyed"))?;
        Ok(f(object))
    }
}

pub(crate) fn material_from_value(value: Value) -> mlua::Result<u8> {
    let found = match &value {
        Value::UserData(ud) => {
            let item = ud.borrow::<LuaEnumItem>()?;
            if item.enum_type != "Material" {
                return Err(mlua::Error::runtime(format!(
                    "expected Enum.Material, got Enum.{}",
                    item.enum_type
                )));
            }
            enums::MATERIALS.iter().position(|(_, v)| *v == item.value)
        }
        Value::String(name) => {
            let name = name.to_str()?.to_owned();
            enums::MATERIALS.iter().position(|(n, _)| *n == name)
        }
        Value::Integer(n) => enums::MATERIALS.iter().position(|(_, v)| *v == *n as u32),
        Value::Number(n) => enums::MATERIALS.iter().position(|(_, v)| *v == *n as u32),
        _ => None,
    };
    found
        .map(|index| index as u8)
        .ok_or_else(|| mlua::Error::runtime("invalid value for Material"))
}

pub(crate) fn shape_from_value(value: Value) -> mlua::Result<Shape> {
    let found = match &value {
        Value::UserData(ud) => {
            let item = ud.borrow::<LuaEnumItem>()?;
            if item.enum_type != "Shape" {
                return Err(mlua::Error::runtime(format!(
                    "expected Enum.Shape, got Enum.{}",
                    item.enum_type
                )));
            }
            Shape::from_name(item.name)
        }
        Value::String(name) => Shape::from_name(&name.to_str()?),
        Value::Integer(value) => Some(Shape::from_wire_id(*value as u8)),
        Value::Number(value) => Some(Shape::from_wire_id(*value as u8)),
        _ => None,
    };
    found.ok_or_else(|| mlua::Error::runtime("invalid value for Shape"))
}

pub(crate) fn character_state_from_value(value: Value) -> mlua::Result<CharacterStateType> {
    let numeric = match value {
        Value::UserData(value) => {
            let item = value.borrow::<LuaEnumItem>()?;
            if item.enum_type != "CharacterStateType" {
                return Err(mlua::Error::runtime(format!(
                    "expected Enum.CharacterStateType, got Enum.{}",
                    item.enum_type
                )));
            }
            item.value as u8
        }
        Value::Integer(value) => value as u8,
        Value::Number(value) => value as u8,
        _ => {
            return Err(mlua::Error::runtime("expected Enum.CharacterStateType"));
        }
    };
    CharacterStateType::from_u8(numeric)
        .ok_or_else(|| mlua::Error::runtime("invalid CharacterStateType"))
}

pub(crate) fn character_state_enum_item(state: CharacterStateType) -> LuaEnumItem {
    let (name, value) = enums::CHARACTER_STATE_TYPES
        .iter()
        .find(|(_, value)| *value == u32::from(state.value()))
        .copied()
        .unwrap_or(("None", 18));
    LuaEnumItem {
        enum_type: "CharacterStateType",
        name,
        value,
    }
}

pub(super) fn object_is_a(wanted: &str) -> bool {
    matches!(wanted, "Object" | "Instance")
}

const _: () = {
    const fn assert_sync<T: Sync>() {}
    let _ = assert_sync::<LuaObject>;
};
