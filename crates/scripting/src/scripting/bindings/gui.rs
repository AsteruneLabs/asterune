use mlua::UserDataMethods;

use crate::scripting::instances::tree::LuaTreeInstance;

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    crate::scripting::instances::class_dispatch::for_class("SceneFrame", || {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::{SceneFrameMut, SceneFrameRef};
        crate::world_api::scene_frame_view!(
            astra_view_method,
            methods,
            SceneFrameRef<'_>,
            SceneFrameMut<'_>
        );
        crate::world_api::scene_frame_drawing!(
            astra_view_method,
            methods,
            SceneFrameRef<'_>,
            SceneFrameMut<'_>
        );
    });
    {
        use crate::scripting::view_members::astra_view_method;
        use crate::world_api::GuiMut;
        crate::scripting::instances::class_dispatch::for_class("TextBox", || {
            crate::world_api::text_box_editing!(
                astra_view_method,
                methods,
                crate::world_api::TextBoxRef<'_>,
                GuiMut<'_>
            );
        });
    }
}
