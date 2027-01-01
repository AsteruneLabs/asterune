use super::value::{get_bool, get_f32, get_ref, get_string, get_transform};
use super::{PropMap, PropVal};
use crate::instance::ClassId;
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Motor6D => {
            let kind = crate::instance::JointKind::Motor6D;
            let (c0_position, c0_rotation) =
                get_transform(p, "C0").unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
            let (c1_position, c1_rotation) =
                get_transform(p, "C1").unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
            let (transform_position, transform_rotation) =
                get_transform(p, "Transform").unwrap_or(([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
            Component::Joint {
                kind,
                object0: get_ref(p, "Object0"),
                object1: get_ref(p, "Object1"),
                c0_position,
                c0_rotation,
                c1_position,
                c1_rotation,
                desired_angle: get_f32(p, "DesiredAngle").unwrap_or(0.0),
                max_velocity: get_f32(p, "MaxVelocity").unwrap_or(0.0).max(0.0),
                transform_position,
                transform_rotation,
                enabled: true,
            }
        }
        PathfindingLink => Component::Pathfinding(crate::instance::PathfindingComponent {
            label: get_string(p, "Label").unwrap_or_default(),
            attachment0: get_ref(p, "Attachment0"),
            attachment1: get_ref(p, "Attachment1"),
            bidirectional: get_bool(p, "IsBidirectional").unwrap_or(true),
        }),
        _ => unreachable!("class routed to the physics property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::Joint {
            object0,
            object1,
            c0_position,
            c0_rotation,
            c1_position,
            c1_rotation,
            desired_angle,
            max_velocity,
            transform_position,
            transform_rotation,
            ..
        } => {
            p.insert("Object0", PropVal::Ref(*object0));
            p.insert("Object1", PropVal::Ref(*object1));
            p.insert(
                "C0",
                PropVal::Transform {
                    position: *c0_position,
                    rotation: *c0_rotation,
                },
            );
            p.insert(
                "C1",
                PropVal::Transform {
                    position: *c1_position,
                    rotation: *c1_rotation,
                },
            );
            p.insert("DesiredAngle", PropVal::Float(*desired_angle));
            p.insert("MaxVelocity", PropVal::Float(*max_velocity));
            p.insert(
                "Transform",
                PropVal::Transform {
                    position: *transform_position,
                    rotation: *transform_rotation,
                },
            );
        }
        Component::Pathfinding(v) => {
            p.insert("Label", PropVal::String(v.label.clone()));
            p.insert("Attachment0", PropVal::Ref(v.attachment0));
            p.insert("Attachment1", PropVal::Ref(v.attachment1));
            p.insert("IsBidirectional", PropVal::Bool(v.bidirectional));
        }
        _ => unreachable!("component routed to the physics property codec"),
    }
}
