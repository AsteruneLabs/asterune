use mlua::{Lua, UserDataFields, Value};

use crate::enums::UI_COMPONENT_ENUMS;
use crate::gui::ColorStop;
use crate::instance::ClassId;
use crate::scripting::constraints::base::{
    constraint_class_matches, shared_constraint, shared_constraint_edit,
};
use crate::scripting::constraints::instances::{constraint_number, set_constraint_number};
use crate::scripting::gui_instances::gui_error;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::values::color::LuaColor;
use crate::scripting::values::identity::LuaEnumItem;

pub(super) fn add_gui_fields_ui<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    fields.add_field_method_get("Thickness", |_, this| {
        let constraints = &[
            ClassId::RodConstraint,
            ClassId::RopeConstraint,
            ClassId::SpringConstraint,
        ];
        if constraint_class_matches(&this.ctx, this.id, constraints) {
            let component =
                shared_constraint(&this.ctx, this.id).ok_or_else(|| gui_error("Thickness"))?;
            return Ok(constraint_number(&component, "Thickness").unwrap_or_default());
        }
        Err(gui_error("Thickness"))
    });
    fields.add_field_method_set("Thickness", |_, this, value: f32| {
        let constraints = &[
            ClassId::RodConstraint,
            ClassId::RopeConstraint,
            ClassId::SpringConstraint,
        ];
        if constraint_class_matches(&this.ctx, this.id, constraints) {
            return shared_constraint_edit(&this.ctx, this.id, "Thickness", |component| {
                set_constraint_number(component, "Thickness", value)
            });
        }
        Err(gui_error("Thickness"))
    });
}

pub(crate) fn stops_from_lua(value: &Value) -> mlua::Result<Vec<ColorStop>> {
    let Value::Table(list) = value else {
        return Err(mlua::Error::runtime(
            "Stops expects a list of Color values or stop tables",
        ));
    };
    let count = list.raw_len();
    let mut stops = Vec::with_capacity(count);
    for index in 1..=count {
        let entry: Value = list.raw_get(index)?;
        let even = if count > 1 {
            (index - 1) as f32 / (count - 1) as f32
        } else {
            0.0
        };
        stops.push(stop_from_lua(&entry, even)?);
    }
    stops.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok(stops)
}

fn stop_from_lua(value: &Value, even: f32) -> mlua::Result<ColorStop> {
    if let Some(color) = color_from_lua(value) {
        return Ok(ColorStop {
            at: even,
            color,
            opacity: 1.0,
        });
    }
    let Value::Table(table) = value else {
        return Err(mlua::Error::runtime(
            "each Stop must be a Color or a table of { At, Color, Opacity }",
        ));
    };
    let color = match table.raw_get::<Value>("Color")? {
        Value::Nil => table.raw_get::<Value>(2)?,
        named => named,
    };
    let color = color_from_lua(&color)
        .ok_or_else(|| mlua::Error::runtime("each Stop needs a Color, as `Color` or second"))?;
    let at = match table.raw_get::<Option<f32>>("At")? {
        Some(at) => at,
        None => table.raw_get::<Option<f32>>(1)?.unwrap_or(even),
    };
    let opacity = match table.raw_get::<Option<f32>>("Opacity")? {
        Some(opacity) => opacity,
        None => table.raw_get::<Option<f32>>(3)?.unwrap_or(1.0),
    };
    Ok(ColorStop {
        at: at.clamp(0.0, 1.0),
        color,
        opacity: opacity.clamp(0.0, 1.0),
    })
}

fn color_from_lua(value: &Value) -> Option<[f32; 3]> {
    let Value::UserData(data) = value else {
        return None;
    };
    let color = data.borrow::<LuaColor>().ok()?;
    Some(color.0)
}

pub(crate) fn stops_to_lua(lua: &Lua, stops: &[ColorStop]) -> mlua::Result<mlua::Table> {
    let list = lua.create_table()?;
    for stop in stops {
        let entry = lua.create_table()?;
        entry.set("At", stop.at)?;
        entry.set("Color", LuaColor(stop.color))?;
        entry.set("Opacity", stop.opacity)?;
        list.push(entry)?;
    }
    Ok(list)
}

pub(crate) fn install_ui_component_enums(
    lua: &Lua,
    enum_root: &mlua::Table,
    enum_tables: &mlua::Table,
    next_index: &mut i32,
) -> mlua::Result<()> {
    for (enum_name, items) in UI_COMPONENT_ENUMS {
        let table = lua.create_table()?;
        let listed: Vec<LuaEnumItem> = items
            .iter()
            .map(|(name, value)| LuaEnumItem {
                enum_type: enum_name,
                name,
                value: *value,
            })
            .collect();
        for item in &listed {
            table.set(item.name, item.clone())?;
        }
        let items_for_call = listed.clone();
        table.set(
            "GetEnumItems",
            lua.create_function(move |lua, ()| {
                let result = lua.create_table()?;
                for item in &items_for_call {
                    result.push(item.clone())?;
                }
                Ok(result)
            })?,
        )?;
        enum_root.set(*enum_name, table.clone())?;
        enum_tables.set(*next_index, table)?;
        *next_index += 1;
    }
    Ok(())
}
