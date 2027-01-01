use mlua::UserDataFields;

use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::view_members::astra_view;
use crate::world_api::{
    FootPlacementControlMut, FootPlacementControlRef, IkControlMut, IkControlRef, LookAtControlMut,
    LookAtControlRef, RigControlMut, RigControlRef, SpringControlMut, SpringControlRef,
};

pub(crate) fn add_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("RigControl", || {
        crate::world_api::rig_control_base!(
            astra_view,
            fields,
            RigControlRef<'_>,
            RigControlMut<'_>
        );
    });
    for_class("IKControl", || {
        crate::world_api::rig_control_chain!(
            astra_view,
            fields,
            RigControlRef<'_>,
            RigControlMut<'_>
        );
        crate::world_api::rig_control_target!(
            astra_view,
            fields,
            RigControlRef<'_>,
            RigControlMut<'_>
        );
        crate::world_api::ik_control_reach!(astra_view, fields, IkControlRef<'_>, IkControlMut<'_>);
    });
    for_class("LookAtControl", || {
        crate::world_api::rig_control_chain!(
            astra_view,
            fields,
            RigControlRef<'_>,
            RigControlMut<'_>
        );
        crate::world_api::rig_control_target!(
            astra_view,
            fields,
            RigControlRef<'_>,
            RigControlMut<'_>
        );
        crate::world_api::look_at_control_aim!(
            astra_view,
            fields,
            LookAtControlRef<'_>,
            LookAtControlMut<'_>
        );
    });
    for_class("SpringControl", || {
        crate::world_api::rig_control_chain!(
            astra_view,
            fields,
            RigControlRef<'_>,
            RigControlMut<'_>
        );
        crate::world_api::spring_control_spring!(
            astra_view,
            fields,
            SpringControlRef<'_>,
            SpringControlMut<'_>
        );
    });
    {
        use crate::world_api::{
            AnimationGraphMut, AnimationGraphRef, KeyframeMarkerMut, KeyframeMarkerRef,
            RetargetProfileMut, RetargetProfileRef,
        };
        for_class("KeyframeMarker", || {
            crate::world_api::keyframe_marker_value!(
                astra_view,
                fields,
                KeyframeMarkerRef<'_>,
                KeyframeMarkerMut<'_>
            );
        });
        for_class("AnimationGraph", || {
            crate::world_api::animation_graph_data!(
                astra_view,
                fields,
                AnimationGraphRef<'_>,
                AnimationGraphMut<'_>
            );
        });
        for_class("RetargetProfile", || {
            crate::world_api::retarget_profile_data!(
                astra_view,
                fields,
                RetargetProfileRef<'_>,
                RetargetProfileMut<'_>
            );
        });
    }
    for_class("FootPlacementControl", || {
        crate::world_api::foot_placement_control_feet!(
            astra_view,
            fields,
            FootPlacementControlRef<'_>,
            FootPlacementControlMut<'_>
        );
    });
}
