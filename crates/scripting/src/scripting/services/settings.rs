use mlua::{Lua, MetaMethod, UserData, UserDataMethods, Value};

use crate::project_settings::{self, SCHEMA, SettingKind, SettingSpec};
use crate::reflection::Variant;
use crate::scripting::context::Ctx;
use crate::scripting::instances::universal::variant_from_lua;

pub(crate) struct LuaSettingsCategory {
    pub(crate) ctx: Ctx,
    pub(crate) category: &'static str,
}

fn spec_in(category: &str, name: &str) -> mlua::Result<(usize, &'static SettingSpec)> {
    SCHEMA
        .iter()
        .enumerate()
        .find(|(_, spec)| spec.category == category && spec.name == name)
        .ok_or_else(|| {
            mlua::Error::runtime(format!("{name} is not a setting of Settings.{category}"))
        })
}

pub(crate) fn setting_to_lua(
    lua: &Lua,
    spec: &SettingSpec,
    value: &Variant,
) -> mlua::Result<Value> {
    Ok(match (spec.kind, value) {
        (SettingKind::Names, Variant::String(text)) => {
            let table = lua.create_table()?;
            for line in text.lines().filter(|line| !line.is_empty()) {
                table.push(line)?;
            }
            Value::Table(table)
        }
        (_, Variant::Float(value)) => Value::Number(*value),
        (_, Variant::Int(value)) => Value::Number(*value as f64),
        (_, Variant::Bool(value)) => Value::Boolean(*value),
        (_, Variant::String(value)) => Value::String(lua.create_string(value)?),
        (_, Variant::Vector3(value)) => {
            Value::Vector(mlua::Vector::new(value[0], value[1], value[2]))
        }
        _ => Value::Nil,
    })
}

pub(crate) fn setting_from_lua(spec: &SettingSpec, value: Value) -> mlua::Result<Variant> {
    if let (SettingKind::Names, Value::Table(table)) = (spec.kind, &value) {
        let names: Vec<String> = table
            .sequence_values::<String>()
            .collect::<mlua::Result<_>>()?;
        return Ok(Variant::String(names.join("\n")));
    }
    if let (SettingKind::Choice(_), Value::UserData(data)) = (spec.kind, &value)
        && let Ok(item) = data.borrow::<crate::scripting::values::identity::LuaEnumItem>()
    {
        return Ok(Variant::String(item.name.to_owned()));
    }
    variant_from_lua(spec.name, value)
}

impl UserData for LuaSettingsCategory {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Index, |lua, this, name: String| {
            let (index, spec) = spec_in(this.category, &name)?;
            let value = this
                .ctx
                .world
                .borrow()
                .project_settings()
                .value(index)
                .clone();
            setting_to_lua(lua, spec, &value)
        });
        methods.add_meta_method(
            MetaMethod::NewIndex,
            |_, this, (name, value): (String, Value)| {
                let (index, spec) = spec_in(this.category, &name)?;
                let value = setting_from_lua(spec, value)?;
                this.ctx
                    .world
                    .borrow_mut()
                    .set_project_setting(index, &value)
                    .map(|_| ())
                    .map_err(mlua::Error::runtime)
            },
        );
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("Settings.{}", this.category))
        });
    }
}

pub(crate) fn categories() -> Vec<&'static str> {
    project_settings::categories()
}
