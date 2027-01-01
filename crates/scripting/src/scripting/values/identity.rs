use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::PhysicalProperties;
use crate::scripting::host::setup;

#[derive(Clone, Copy)]
pub(crate) struct LuaPhysicalProperties(pub(crate) PhysicalProperties);

impl mlua::FromLua for LuaPhysicalProperties {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(ud) => Ok(*ud.borrow::<LuaPhysicalProperties>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "PhysicalProperties".to_owned(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaPhysicalProperties {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "PhysicalProperties");
        fields.add_field_method_get("Density", |_, this| Ok(this.0.density));
        fields.add_field_method_get("Friction", |_, this| Ok(this.0.friction));
        fields.add_field_method_get("Elasticity", |_, this| Ok(this.0.elasticity));
        fields.add_field_method_get("FrictionWeight", |_, this| Ok(this.0.friction_weight));
        fields.add_field_method_get("ElasticityWeight", |_, this| Ok(this.0.elasticity_weight));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: LuaPhysicalProperties| {
            Ok(this.0 == other.0)
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("PhysicalProperties"));
    }
}

pub(crate) fn enum_property_value(
    value: Value,
    enum_type: &'static str,
    items: &[(&'static str, u32)],
    member: &str,
) -> mlua::Result<u32> {
    let candidate = match &value {
        Value::String(name) => {
            let name = name.to_str()?;
            items
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(&name))
                .map(|(_, value)| *value)
        }
        Value::Integer(number) => {
            let number = *number as u32;
            items
                .iter()
                .any(|(_, value)| *value == number)
                .then_some(number)
        }
        Value::Number(number) => {
            let number = *number as u32;
            items
                .iter()
                .any(|(_, value)| *value == number)
                .then_some(number)
        }
        Value::UserData(data) => match data.borrow::<LuaEnumItem>() {
            Ok(item) if item.enum_type == enum_type => items
                .iter()
                .any(|(_, value)| *value == item.value)
                .then_some(item.value),
            _ => None,
        },
        _ => None,
    };
    candidate.ok_or_else(|| mlua::Error::runtime(format!("{member} expects Enum.{enum_type}")))
}

#[derive(Clone)]
pub(crate) struct LuaEnumItem {
    pub(crate) enum_type: &'static str,
    pub(crate) name: &'static str,
    pub(crate) value: u32,
}

impl mlua::FromLua for LuaEnumItem {
    fn from_lua(value: Value, _lua: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<LuaEnumItem>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "EnumItem".to_owned(),
                message: None,
            }),
        }
    }
}

#[derive(Default)]
struct EnumItems(std::collections::HashMap<(&'static str, &'static str, u32), mlua::AnyUserData>);

impl mlua::IntoLua for LuaEnumItem {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        let key = (self.enum_type, self.name, self.value);
        if let Some(items) = lua.app_data_ref::<EnumItems>() {
            if let Some(item) = items.0.get(&key) {
                return Ok(Value::UserData(item.clone()));
            }
        } else {
            lua.register_userdata_type::<LuaEnumItem>(|registry| {
                enum_item_fields(registry);
                enum_item_methods(registry);
            })?;
            lua.set_app_data(EnumItems::default());
        }
        let item = lua.create_any_userdata(self)?;
        if let Some(mut items) = lua.app_data_mut::<EnumItems>() {
            items.0.insert(key, item.clone());
        }
        Ok(Value::UserData(item))
    }
}

pub(crate) fn enum_item_fields<F: UserDataFields<LuaEnumItem>>(fields: &mut F) {
    fields.add_meta_field("__type", "EnumItem");
    fields.add_field_method_get("Name", |_, this| Ok(this.name));
    fields.add_field_method_get("Value", |_, this| Ok(this.value));
    fields.add_field_method_get("EnumType", |lua, this| {
        match setup::enum_type_table(lua, this.enum_type)? {
            Some(table) => Ok(Value::Table(table)),
            None => mlua::IntoLua::into_lua(this.enum_type, lua),
        }
    });
}

pub(crate) fn enum_item_methods<M: UserDataMethods<LuaEnumItem>>(methods: &mut M) {
    methods.add_method("IsA", |_, this, enum_name: String| {
        Ok(this.enum_type == enum_name)
    });
    methods.add_meta_method(MetaMethod::Eq, |_, this, other: LuaEnumItem| {
        Ok(this.enum_type == other.enum_type && this.value == other.value)
    });
    methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
        Ok(format!("Enum.{}.{}", this.enum_type, this.name))
    });
}
