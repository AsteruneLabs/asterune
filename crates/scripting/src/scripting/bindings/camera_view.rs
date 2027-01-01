use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::view_members::{astra_view, astra_view_method};
use crate::world_api::{CameraMut, CameraRef, ProjectionMatrix};

pub(crate) fn add_camera_projection_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("Camera", || {
        crate::world_api::camera_placement!(astra_view, fields, CameraRef<'_>, CameraMut<'_>);
        crate::world_api::camera_projection!(astra_view, fields, CameraRef<'_>, CameraMut<'_>);
        crate::world_api::camera_projection_queries!(
            astra_view,
            fields,
            CameraRef<'_>,
            CameraMut<'_>
        );
    });
}

pub(crate) fn add_camera_projection_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    for_class("Camera", || {
        crate::world_api::camera_projection!(
            astra_view_method,
            methods,
            CameraRef<'_>,
            CameraMut<'_>
        );
        crate::world_api::camera_projection_queries!(
            astra_view_method,
            methods,
            CameraRef<'_>,
            CameraMut<'_>
        );
    });
}
