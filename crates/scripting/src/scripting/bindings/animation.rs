use mlua::{UserDataFields, UserDataMethods};

use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::view_members::{astra_view, astra_view_method};
use crate::world_api::{
    KeyframeMut, KeyframeRef, KeyframeSequenceMut, KeyframeSequenceRef, PoseMut, PoseRef,
};

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    crate::scripting::instances::class_dispatch::for_class("Animation", || {
        use crate::world_api::{AnimationAssetMut, AnimationAssetRef};
        crate::world_api::animation_asset!(
            astra_view,
            fields,
            AnimationAssetRef<'_>,
            AnimationAssetMut<'_>
        );
    });
    crate::scripting::instances::class_dispatch::for_class("KeyframeSequence", || {
        crate::world_api::keyframe_sequence_clip!(
            astra_view,
            fields,
            KeyframeSequenceRef<'_>,
            KeyframeSequenceMut<'_>
        );
    });
    crate::scripting::instances::class_dispatch::for_class("Keyframe", || {
        crate::world_api::keyframe_poses!(astra_view, fields, KeyframeRef<'_>, KeyframeMut<'_>);
    });
    crate::scripting::instances::class_dispatch::for_class("Pose", || {
        crate::world_api::pose_key!(astra_view, fields, PoseRef<'_>, PoseMut<'_>);
    });
}

pub(crate) fn add_methods<M: UserDataMethods<LuaTreeInstance>>(methods: &mut M) {
    crate::scripting::instances::class_dispatch::for_class("KeyframeSequence", || {
        crate::world_api::keyframe_sequence_clip!(
            astra_view_method,
            methods,
            KeyframeSequenceRef<'_>,
            KeyframeSequenceMut<'_>
        );
        crate::world_api::keyframe_sequence_queries!(
            astra_view_method,
            methods,
            KeyframeSequenceRef<'_>,
            KeyframeSequenceMut<'_>
        );
    });
    crate::scripting::instances::class_dispatch::for_class("Keyframe", || {
        crate::world_api::keyframe_poses!(
            astra_view_method,
            methods,
            KeyframeRef<'_>,
            KeyframeMut<'_>
        );
        crate::world_api::keyframe_queries!(
            astra_view_method,
            methods,
            KeyframeRef<'_>,
            KeyframeMut<'_>
        );
    });
    crate::scripting::instances::class_dispatch::for_class("Pose", || {
        crate::world_api::pose_key!(astra_view_method, methods, PoseRef<'_>, PoseMut<'_>);
        crate::world_api::pose_queries!(astra_view_method, methods, PoseRef<'_>, PoseMut<'_>);
    });
}
