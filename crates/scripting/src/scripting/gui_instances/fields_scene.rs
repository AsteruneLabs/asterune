use mlua::UserDataFields;

use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::view_members::astra_view;
use crate::world_api::{SceneFrameMut, SceneFrameRef};

pub(super) fn add_gui_fields_scene<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("SceneFrame", || {
        crate::world_api::scene_frame_view!(
            astra_view,
            fields,
            SceneFrameRef<'_>,
            SceneFrameMut<'_>
        );
    });
}
