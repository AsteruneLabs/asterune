use mlua::UserDataFields;

use crate::scripting::instances::tree::LuaTreeInstance;

pub(super) fn add_gui_fields_video<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    crate::scripting::instances::class_dispatch::for_class("VideoFrame", || {
        use crate::scripting::view_members::astra_view;
        use crate::world_api::{VideoFrameMut, VideoFrameRef};
        crate::world_api::video_frame_playback!(
            astra_view,
            fields,
            VideoFrameRef<'_>,
            VideoFrameMut<'_>
        );
        crate::world_api::video_frame_picture!(
            astra_view,
            fields,
            VideoFrameRef<'_>,
            VideoFrameMut<'_>
        );
        crate::world_api::video_frame_state!(
            astra_view,
            fields,
            VideoFrameRef<'_>,
            VideoFrameMut<'_>
        );
    });
}
