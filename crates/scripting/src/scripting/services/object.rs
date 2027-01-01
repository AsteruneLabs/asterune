pub(crate) mod engine_ui;
mod members;
pub(crate) use members::probe_service_methods;
mod methods_components;
mod methods_core;
mod methods_gui;
mod methods_interaction;
mod methods_misc;
mod network;

use mlua::{Lua, UserDataMethods, Value};

use crate::instance::{ClassId, InstanceId};
use crate::scripting::context::Ctx;
use crate::scripting::input::add_user_input_methods;
use crate::scripting::instances::tree::instance_value;
use crate::scripting::services::history::add_history_service_methods;
use crate::scripting::services::json::service_instance_arg;
use crate::scripting::services::log::add_log_service_methods;
use crate::scripting::services::material::add_material_service_methods;
use crate::scripting::services::object::methods_components::add_service_methods_components;
use crate::scripting::services::object::methods_core::add_service_methods_core;
use crate::scripting::services::object::methods_gui::add_service_methods_gui;
use crate::scripting::services::object::methods_interaction::add_service_methods_interaction;
use crate::scripting::services::object::methods_misc::add_service_methods_misc;
use crate::scripting::services::object::network::add_network_service_methods;
use crate::scripting::services::place::add_place_service_methods;
use crate::scripting::services::reflection::add_reflection_service_methods;
use crate::scripting::services::replication::add_replication_service_methods;
use crate::scripting::services::testing::add_test_service_methods;

pub(crate) struct LuaServiceObject {
    pub(crate) ctx: Ctx,
    pub(crate) id: InstanceId,
    pub(crate) class: ClassId,
}

impl LuaServiceObject {
    pub(crate) fn class_name(&self) -> &'static str {
        self.class.name()
    }

    pub(crate) fn only(&self, class: ClassId, member: &str) -> mlua::Result<()> {
        self.only_one_of(&[class], member)
    }

    pub(crate) fn only_one_of(&self, classes: &[ClassId], member: &str) -> mlua::Result<()> {
        if classes.contains(&self.class) {
            Ok(())
        } else {
            Err(mlua::Error::runtime(format!(
                "{member} is only valid on {}",
                classes[0].name()
            )))
        }
    }
}

pub(crate) fn string_list_table(lua: &Lua, values: &[String]) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    for value in values {
        table.push(value.clone())?;
    }
    Ok(table)
}

pub(crate) fn instance_list_table(
    lua: &Lua,
    ctx: &Ctx,
    values: &[InstanceId],
) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    for id in values {
        table.push(instance_value(lua, ctx, *id)?)?;
    }
    Ok(table)
}

pub(crate) fn instance_part_id(ctx: &Ctx, value: Value, what: &str) -> mlua::Result<InstanceId> {
    let id = service_instance_arg(ctx, value, what)?;
    if ctx.world.borrow().object(id).is_some() {
        Ok(id)
    } else {
        Err(mlua::Error::runtime(format!("{what} expects an Object")))
    }
}

fn add_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    add_service_methods_core(methods);
    add_service_methods_components(methods);
    add_service_methods_gui(methods);
    crate::scripting::services::gui::add_gui_service_methods(methods);
    add_service_methods_interaction(methods);
    add_service_methods_misc(methods);
    add_network_service_methods(methods);
    add_replication_service_methods(methods);
    add_place_service_methods(methods);
    add_history_service_methods(methods);
    add_log_service_methods(methods);
    add_test_service_methods(methods);
    add_material_service_methods(methods);
    add_reflection_service_methods(methods);
    add_user_input_methods(methods);
    engine_ui::add_engine_ui_methods(methods);
    crate::scripting::input_actions::add_input_action_methods(methods);
}
