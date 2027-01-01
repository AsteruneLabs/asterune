use mlua::{FromLua, Lua, UserDataFields, UserDataMethods, Value};

use crate::enums::SHAPES;
use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::values::identity::LuaEnumItem;
use crate::scripting::view_members::{astra_view, astra_view_method};
use crate::world_api::{FoliageMut, FoliageRef};

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("Foliage", || {
        crate::world_api::foliage_streaming!(astra_view, fields, FoliageRef<'_>, FoliageMut<'_>);
        crate::world_api::foliage_counts!(astra_view, fields, FoliageRef<'_>, FoliageMut<'_>);
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    crate::world_api::foliage_streaming!(
        astra_view_method,
        methods,
        FoliageRef<'_>,
        FoliageMut<'_>
    );
}

pub(crate) fn part_shape(lua: &Lua, value: Value) -> mlua::Result<crate::world_api::Shape> {
    shape(lua, value).map(crate::world_api::Shape::from_wire_id)
}

fn shape(lua: &Lua, value: Value) -> mlua::Result<u8> {
    let found = match &value {
        Value::String(text) => {
            let text = text.to_str()?.to_owned();
            SHAPES.iter().find(|(n, _)| *n == text).map(|(_, v)| *v)
        }
        Value::Integer(_) | Value::Number(_) => Some(f64::from_lua(value.clone(), lua)? as u32),
        _ => {
            let item = LuaEnumItem::from_lua(value, lua)?;
            (item.enum_type == "Shape").then_some(item.value)
        }
    };
    found
        .filter(|v| SHAPES.iter().any(|(_, known)| known == v))
        .map(|v| v as u8)
        .ok_or_else(|| mlua::Error::runtime("expected Enum.Shape"))
}
