use super::value::{clamped_token, get_bool, get_f32, get_i32, get_ref, get_vector3};
use super::{PropMap, PropVal};
use crate::instance::{CONTROLLER_FLAGS, CONTROLLER_NUMBERS, ClassId};
use crate::place::{Component, Record};

pub(super) fn decode(class: ClassId, p: &PropMap) -> Component {
    use ClassId::*;
    match class {
        Players => Component::PlayersService(crate::instance::PlayersServiceComponent {
            max_players: get_i32(p, "MaxPlayers").unwrap_or(50).max(1) as u32,
        }),
        _ => unreachable!("class routed to the characters property codec"),
    }
}

pub(super) fn encode(record: &Record, p: &mut PropMap) {
    match &record.component {
        Component::PlayersService(v) => {
            p.insert(
                "MaxPlayers",
                PropVal::Int(v.max_players.min(i32::MAX as u32) as i32),
            );
        }
        _ => unreachable!("component routed to the characters property codec"),
    }
}

pub(super) fn controller(p: &PropMap) -> crate::instance::MovementComponent {
    let mut controller = crate::instance::MovementComponent::default();
    for property in crate::instance::CONTROLLER_NUMBERS {
        if let Some(value) = get_f32(p, property.name) {
            (property.set)(&mut controller, value);
        }
    }
    for property in crate::instance::CONTROLLER_FLAGS {
        if let Some(value) = get_bool(p, property.name) {
            (property.set)(&mut controller, value);
        }
    }
    controller.root = get_ref(p, "Root");
    if let Some(size) = get_vector3(p, "HitboxSize") {
        controller.tuning.hitbox = glam::Vec3::from_array(size);
    }
    if let Some(up) = get_vector3(p, "UpDirection") {
        controller.up_direction = up;
    }
    controller.tuning.collision_type =
        clamped_token(p, "CollisionType", crate::enums::CHARACTER_COLLISION_TYPES);
    controller.tuning = controller.tuning.sanitized();
    controller
}

pub(super) fn controller_props(v: &crate::instance::MovementComponent, p: &mut PropMap) {
    for property in CONTROLLER_NUMBERS {
        p.insert(property.name, PropVal::Float((property.get)(v)));
    }
    for property in CONTROLLER_FLAGS {
        p.insert(property.name, PropVal::Bool((property.get)(v)));
    }
    p.insert("Root", PropVal::Ref(v.root));
    p.insert("HitboxSize", PropVal::Vector3(v.tuning.hitbox.to_array()));
    p.insert("UpDirection", PropVal::Vector3(v.up_direction));
    p.insert(
        "CollisionType",
        PropVal::Token(u32::from(v.tuning.collision_type)),
    );
}
