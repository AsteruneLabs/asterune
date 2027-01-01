use crate::instance::ClassId;
use crate::reflection::registry::descriptors::{MemberDescriptor, declared};

pub(super) fn add_members_characters(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Animation {
        members.extend(crate::world_api::animation_asset_reflection(id));
    }
    if id == KeyframeSequence {
        let clip = crate::world_api::keyframe_sequence_clip_reflection(id);
        let queries = crate::world_api::keyframe_sequence_queries_reflection(id);
        members.extend([
            declared(&clip, "Loop"),
            declared(&clip, "Priority"),
            declared(&queries, "GetKeyframes"),
            declared(&clip, "AddKeyframe"),
            declared(&clip, "RemoveKeyframe"),
        ]);
    }
    if id == Keyframe {
        let poses = crate::world_api::keyframe_poses_reflection(id);
        let queries = crate::world_api::keyframe_queries_reflection(id);
        members.extend([
            declared(&poses, "Time"),
            declared(&queries, "GetPoses"),
            declared(&poses, "AddPose"),
            declared(&poses, "RemovePose"),
        ]);
    }
    if id == Pose {
        let key = crate::world_api::pose_key_reflection(id);
        let queries = crate::world_api::pose_queries_reflection(id);
        members.extend([
            declared(&key, "Transform"),
            declared(&key, "Weight"),
            declared(&key, "MaskWeight"),
            declared(&key, "Scale"),
            declared(&key, "EasingStyle"),
            declared(&key, "EasingDirection"),
            declared(&queries, "GetSubPoses"),
            declared(&key, "AddSubPose"),
            declared(&key, "RemoveSubPose"),
        ]);
    }
    if id == PathfindingLink {
        members.extend(crate::world_api::pathfinding_link_ends_reflection(id));
    }
    if id == KeyframeMarker {
        members.extend(crate::world_api::keyframe_marker_value_reflection(id));
    }
    if id == AnimationGraph {
        members.extend(crate::world_api::animation_graph_data_reflection(id));
    }
    if id == RetargetProfile {
        members.extend(crate::world_api::retarget_profile_data_reflection(id));
    }
    if matches!(
        id,
        IKControl | LookAtControl | FootPlacementControl | SpringControl
    ) {
        members.extend(crate::world_api::rig_control_base_reflection(id));
        if id != FootPlacementControl {
            members.extend(crate::world_api::rig_control_chain_reflection(id));
        }
        if matches!(id, IKControl | LookAtControl) {
            members.extend(crate::world_api::rig_control_target_reflection(id));
        }
        if id == IKControl {
            members.extend(crate::world_api::ik_control_reach_reflection(id));
        }
        if id == LookAtControl {
            members.extend(crate::world_api::look_at_control_aim_reflection(id));
        }
        if id == FootPlacementControl {
            members.extend(crate::world_api::foot_placement_control_feet_reflection(id));
        }
        if id == SpringControl {
            members.extend(crate::world_api::spring_control_spring_reflection(id));
        }
    }
}
