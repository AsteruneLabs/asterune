mod fields_core;
pub(crate) use fields_core::corners_from_lua;
mod fields_scene;
mod fields_text;
pub(super) mod fields_ui;
pub(crate) mod fields_video;

use mlua::{Lua, UserDataFields, Value};

use crate::instance::InstanceId;
use crate::scripting::context::Ctx;
use crate::scripting::gui_instances::fields_core::add_gui_fields_core;
use crate::scripting::gui_instances::fields_scene::add_gui_fields_scene;
use crate::scripting::gui_instances::fields_text::add_gui_fields_text;
use crate::scripting::gui_instances::fields_ui::add_gui_fields_ui;
use crate::scripting::gui_instances::fields_video::add_gui_fields_video;
use crate::scripting::instances::tree::{LuaTreeInstance, property_or_child};

fn gui_edit_error(error: crate::world::GuiEditError) -> mlua::Error {
    use crate::world::GuiEditError;
    match error {
        GuiEditError::NotGui => mlua::Error::runtime("Instance is destroyed"),
        GuiEditError::NotAMember(property) => gui_error(property),
        GuiEditError::NotFinite(property) => {
            mlua::Error::runtime(format!("{property} expects a number"))
        }
    }
}

fn gui_error(property: &str) -> mlua::Error {
    mlua::Error::runtime(format!("{property} is not valid on this Instance"))
}

fn gui_value_or_child<T: mlua::IntoLua>(
    lua: &Lua,
    ctx: &Ctx,
    id: InstanceId,
    name: &str,
    value: Option<T>,
) -> mlua::Result<Value> {
    match value {
        Some(value) => value.into_lua(lua),
        None => property_or_child(lua, ctx, id, name),
    }
}

pub(super) fn add_gui_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    add_gui_fields_core(fields);
    add_gui_fields_text(fields);
    add_gui_fields_ui(fields);
    add_gui_fields_scene(fields);
    add_gui_fields_video(fields);
}
