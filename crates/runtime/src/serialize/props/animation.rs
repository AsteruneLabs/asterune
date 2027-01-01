use super::value::{
    get_bool, get_content, get_f32, get_i32, get_ref, get_string, get_transform, get_u32,
    get_vector3,
};
use super::{PropMap, PropVal};
use crate::instance::{ClassId, RigControlComponent};
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Animation => Component::Animation(crate::instance::AnimationComponent {
            animation_id: get_content(p, "AnimationId").unwrap_or_default(),
            clip: get_ref(p, "Clip"),
        }),
        KeyframeSequence => {
            Component::KeyframeSequence(crate::instance::KeyframeSequenceComponent {
                looped: get_bool(p, "Loop").unwrap_or(true),
                priority: crate::enums::animation_priority_or_action(
                    get_u32(p, "Priority").unwrap_or(2),
                ),
            })
        }
        Keyframe => Component::Keyframe(crate::instance::KeyframeComponent {
            time: get_f32(p, "Time").unwrap_or(0.0).max(0.0),
        }),
        KeyframeMarker => Component::KeyframeMarker(crate::instance::KeyframeMarkerComponent {
            value: get_string(p, "Value").unwrap_or_default(),
        }),
        AnimationGraph => Component::AnimationGraph(crate::instance::AnimationGraphComponent {
            graph: std::sync::Arc::new(
                get_string(p, "GraphData")
                    .and_then(|text| match crate::animation::GraphDef::from_json(&text) {
                        Ok(graph) => Some(graph),
                        Err(error) => {
                            tracing::warn!(
                                "an AnimationGraph's GraphData does not read, so the graph is empty: {error}"
                            );
                            None
                        }
                    })
                    .unwrap_or_default(),
            ),
        }),
        RetargetProfile => Component::RetargetProfile(crate::instance::RetargetProfileComponent {
            profile: std::sync::Arc::new(
                get_string(p, "ProfileData")
                    .and_then(|text| crate::animation::RetargetProfileDef::from_json(&text).ok())
                    .unwrap_or_default(),
            ),
        }),
        IKControl | LookAtControl | FootPlacementControl | SpringControl => {
            let kind = crate::instance::RigControlKind::of_class(class).unwrap_or_default();
            let fresh = crate::instance::RigControlComponent::new(kind);
            let vector = |key: &str, fallback: glam::Vec3| {
                get_vector3(p, key).map_or(fallback, glam::Vec3::from)
            };
            Component::RigControl(
                crate::instance::RigControlComponent {
                    kind,
                    enabled: get_bool(p, "Enabled").unwrap_or(true),
                    weight: get_f32(p, "Weight").unwrap_or(1.0),
                    priority: get_i32(p, "Priority").unwrap_or(0),
                    smooth_time: get_f32(p, "SmoothTime").unwrap_or(0.0),
                    chain_root: get_ref(p, "ChainRoot"),
                    end_effector: get_ref(p, "EndEffector"),
                    end_effector_offset: vector("EndEffectorOffset", glam::Vec3::ZERO),
                    chain_length: get_i32(p, "ChainLength")
                        .map_or(fresh.chain_length, |value| value.max(1) as u32),
                    target: get_ref(p, "Target"),
                    target_position: vector("TargetPosition", glam::Vec3::ZERO),
                    pole: get_ref(p, "Pole"),
                    align_rotation: get_bool(p, "AlignRotation").unwrap_or(false),
                    solver: get_u32(p, "Solver").unwrap_or(0).min(3) as u8,
                    axis: vector("Axis", fresh.axis),
                    max_yaw: get_f32(p, "MaxYaw").unwrap_or(fresh.max_yaw),
                    max_pitch: get_f32(p, "MaxPitch").unwrap_or(fresh.max_pitch),
                    left_foot: get_ref(p, "LeftFoot"),
                    right_foot: get_ref(p, "RightFoot"),
                    step_height: get_f32(p, "StepHeight").unwrap_or(fresh.step_height),
                    align_to_ground: get_bool(p, "AlignToGround").unwrap_or(true),
                    adjust_pelvis: get_bool(p, "AdjustPelvis").unwrap_or(true),
                    stiffness: get_f32(p, "Stiffness").unwrap_or(fresh.stiffness),
                    damping: get_f32(p, "Damping").unwrap_or(fresh.damping),
                    gravity: vector("Gravity", fresh.gravity),
                }
                .sanitized(),
            )
        }
        Pose => {
            let (position, rotation) =
                get_transform(p, "Transform").unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
            Component::Pose(crate::instance::PoseComponent {
                position: position.into(),
                rotation: glam::Quat::from_array(rotation),
                scale: get_vector3(p, "Scale")
                    .map(glam::Vec3::from_array)
                    .filter(|scale| scale.is_finite())
                    .unwrap_or(glam::Vec3::ONE),
                weight: get_f32(p, "Weight").unwrap_or(1.0),
                mask_weight: get_f32(p, "MaskWeight").unwrap_or(0.0),
                easing_style: get_u32(p, "EasingStyle")
                    .unwrap_or(0)
                    .min(u32::from(crate::animation::MAX_POSE_EASING_STYLE))
                    as u8,
                easing_direction: get_u32(p, "EasingDirection")
                    .unwrap_or(0)
                    .min(u32::from(crate::animation::MAX_POSE_EASING_DIRECTION))
                    as u8,
            })
        }
        _ => unreachable!("class routed to the animation property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Animation(v) => {
            p.insert("AnimationId", PropVal::Content(v.animation_id.clone()));
            p.insert("Clip", PropVal::Ref(v.clip));
        }
        Component::KeyframeSequence(v) => {
            p.insert("Loop", PropVal::Bool(v.looped));
            p.insert("Priority", PropVal::Token(v.priority));
        }
        Component::Keyframe(v) => {
            p.insert("Time", PropVal::Float(v.time));
        }
        Component::KeyframeMarker(v) => {
            p.insert("Value", PropVal::String(v.value.clone()));
        }
        Component::AnimationGraph(v) => {
            p.insert("GraphData", PropVal::String(v.graph.to_json()));
        }
        Component::RetargetProfile(v) => {
            p.insert("ProfileData", PropVal::String(v.profile.to_json()));
        }
        Component::RigControl(v) => rig_control_props(&record.class, v, p),
        Component::Pose(v) => {
            p.insert(
                "Transform",
                PropVal::Transform {
                    position: v.position.to_array(),
                    rotation: v.rotation.to_array(),
                },
            );
            p.insert("Scale", PropVal::Vector3(v.scale.to_array()));
            p.insert("Weight", PropVal::Float(v.weight));
            p.insert("MaskWeight", PropVal::Float(v.mask_weight));
            p.insert("EasingStyle", PropVal::Token(u32::from(v.easing_style)));
            p.insert(
                "EasingDirection",
                PropVal::Token(u32::from(v.easing_direction)),
            );
        }
        _ => unreachable!("component routed to the animation property codec"),
    }
}

fn rig_control_props(class: &str, v: &RigControlComponent, p: &mut PropMap) {
    p.insert("Enabled", PropVal::Bool(v.enabled));
    p.insert("Weight", PropVal::Float(v.weight));
    p.insert("Priority", PropVal::Int(v.priority));
    p.insert("SmoothTime", PropVal::Float(v.smooth_time));
    let chain = |p: &mut PropMap| {
        p.insert("ChainRoot", PropVal::Ref(v.chain_root));
        p.insert("EndEffector", PropVal::Ref(v.end_effector));
        p.insert("ChainLength", PropVal::Int(v.chain_length as i32));
    };
    match class {
        "IKControl" => {
            chain(p);
            p.insert(
                "EndEffectorOffset",
                PropVal::Vector3(v.end_effector_offset.to_array()),
            );
            p.insert("Target", PropVal::Ref(v.target));
            p.insert(
                "TargetPosition",
                PropVal::Vector3(v.target_position.to_array()),
            );
            p.insert("Pole", PropVal::Ref(v.pole));
            p.insert("AlignRotation", PropVal::Bool(v.align_rotation));
            p.insert("Solver", PropVal::Token(u32::from(v.solver)));
        }
        "LookAtControl" => {
            chain(p);
            p.insert("Target", PropVal::Ref(v.target));
            p.insert(
                "TargetPosition",
                PropVal::Vector3(v.target_position.to_array()),
            );
            p.insert("Axis", PropVal::Vector3(v.axis.to_array()));
            p.insert("MaxYaw", PropVal::Float(v.max_yaw));
            p.insert("MaxPitch", PropVal::Float(v.max_pitch));
        }
        "FootPlacementControl" => {
            p.insert("LeftFoot", PropVal::Ref(v.left_foot));
            p.insert("RightFoot", PropVal::Ref(v.right_foot));
            p.insert("StepHeight", PropVal::Float(v.step_height));
            p.insert("AlignToGround", PropVal::Bool(v.align_to_ground));
            p.insert("AdjustPelvis", PropVal::Bool(v.adjust_pelvis));
        }
        _ => {
            chain(p);
            p.insert("Stiffness", PropVal::Float(v.stiffness));
            p.insert("Damping", PropVal::Float(v.damping));
            p.insert("Gravity", PropVal::Vector3(v.gravity.to_array()));
        }
    }
}
