use crate::instance::{
    ActuatorType, AlignMode, ClassId, ConstraintActuator, ConstraintBase, ConstraintBody,
    ConstraintComponent, ConstraintFrame, ConstraintLimits, OrientationAlignType,
    PartLinkComponent, PartLinkKind, VelocityMode,
};
use crate::serialize::props::value::{
    get_bool, get_color, get_f32, get_ref, get_u32, get_vector2, get_vector3,
};
use crate::serialize::props::{PropMap, PropVal};

pub(crate) fn constraint_props(constraint: &ConstraintComponent, p: &mut PropMap) {
    let base = &constraint.base;
    p.insert("Attachment0", PropVal::Ref(base.attachment0));
    p.insert("Attachment1", PropVal::Ref(base.attachment1));
    p.insert("Enabled", PropVal::Bool(base.enabled));
    p.insert("Visible", PropVal::Bool(base.visible));
    p.insert("Color", PropVal::Color(base.color));
    match &constraint.body {
        ConstraintBody::BallSocket {
            limits_enabled,
            upper_angle,
            twist_limits_enabled,
            twist_lower_angle,
            twist_upper_angle,
            restitution,
            radius,
        } => {
            p.insert("LimitsEnabled", PropVal::Bool(*limits_enabled));
            p.insert("UpperAngle", PropVal::Float(*upper_angle));
            p.insert("TwistLimitsEnabled", PropVal::Bool(*twist_limits_enabled));
            p.insert("TwistLowerAngle", PropVal::Float(*twist_lower_angle));
            p.insert("TwistUpperAngle", PropVal::Float(*twist_upper_angle));
            p.insert("Restitution", PropVal::Float(*restitution));
            p.insert("Radius", PropVal::Float(*radius));
        }
        ConstraintBody::Hinge {
            limits,
            actuator,
            radius,
        } => {
            limit_props(limits, "LimitsEnabled", "LowerLimit", "UpperLimit", p);
            p.insert("Restitution", PropVal::Float(limits.restitution));
            actuator_props(actuator, HINGE_ACTUATOR, p);
            p.insert("Radius", PropVal::Float(*radius));
        }
        ConstraintBody::Rod {
            length,
            thickness,
            limit_angle_0,
            limit_angle_1,
            limits_enabled,
        } => {
            p.insert("Length", PropVal::Float(*length));
            p.insert("Thickness", PropVal::Float(*thickness));
            p.insert("LimitAngle0", PropVal::Float(*limit_angle_0));
            p.insert("LimitAngle1", PropVal::Float(*limit_angle_1));
            p.insert("LimitsEnabled", PropVal::Bool(*limits_enabled));
        }
        ConstraintBody::Rope {
            length,
            thickness,
            restitution,
            winch_enabled,
            winch_target,
            winch_speed,
            winch_force,
        } => {
            p.insert("Length", PropVal::Float(*length));
            p.insert("Thickness", PropVal::Float(*thickness));
            p.insert("Restitution", PropVal::Float(*restitution));
            p.insert("WinchEnabled", PropVal::Bool(*winch_enabled));
            p.insert("WinchTarget", PropVal::Float(*winch_target));
            p.insert("WinchSpeed", PropVal::Float(*winch_speed));
            p.insert("WinchForce", PropVal::Float(*winch_force));
        }
        ConstraintBody::Spring {
            free_length,
            stiffness,
            damping,
            max_force,
            limits_enabled,
            min_length,
            max_length,
            coils,
            radius,
            thickness,
        } => {
            p.insert("FreeLength", PropVal::Float(*free_length));
            p.insert("Stiffness", PropVal::Float(*stiffness));
            p.insert("Damping", PropVal::Float(*damping));
            p.insert("MaxForce", PropVal::Float(*max_force));
            p.insert("LimitsEnabled", PropVal::Bool(*limits_enabled));
            p.insert("MinLength", PropVal::Float(*min_length));
            p.insert("MaxLength", PropVal::Float(*max_length));
            p.insert("Coils", PropVal::Float(*coils));
            p.insert("Radius", PropVal::Float(*radius));
            p.insert("Thickness", PropVal::Float(*thickness));
        }
        ConstraintBody::Prismatic {
            limits,
            actuator,
            size,
        } => {
            limit_props(limits, "LimitsEnabled", "LowerLimit", "UpperLimit", p);
            p.insert("Restitution", PropVal::Float(limits.restitution));
            actuator_props(actuator, SLIDE_ACTUATOR, p);
            p.insert("Size", PropVal::Float(*size));
        }
        ConstraintBody::Cylindrical {
            slide_limits,
            slide_actuator,
            angular_limits,
            angular_actuator,
            world_limits_enabled,
            inclination_angle,
            size,
        } => {
            limit_props(slide_limits, "LimitsEnabled", "LowerLimit", "UpperLimit", p);
            p.insert("Restitution", PropVal::Float(slide_limits.restitution));
            actuator_props(slide_actuator, SLIDE_ACTUATOR, p);
            limit_props(
                angular_limits,
                "AngularLimitsEnabled",
                "AngularLowerLimit",
                "AngularUpperLimit",
                p,
            );
            p.insert(
                "AngularRestitution",
                PropVal::Float(angular_limits.restitution),
            );
            actuator_props(angular_actuator, CYLINDER_ANGULAR_ACTUATOR, p);
            p.insert("WorldLimitsEnabled", PropVal::Bool(*world_limits_enabled));
            p.insert("InclinationAngle", PropVal::Float(*inclination_angle));
            p.insert("Size", PropVal::Float(*size));
        }
        ConstraintBody::Universal {
            limits_enabled,
            max_angle,
            restitution,
            radius,
        } => {
            p.insert("LimitsEnabled", PropVal::Bool(*limits_enabled));
            p.insert("MaxAngle", PropVal::Float(*max_angle));
            p.insert("Restitution", PropVal::Float(*restitution));
            p.insert("Radius", PropVal::Float(*radius));
        }
        ConstraintBody::TorsionSpring {
            stiffness,
            damping,
            max_torque,
            max_angular_acceleration,
            restitution,
            coils,
            radius,
        } => {
            p.insert("Stiffness", PropVal::Float(*stiffness));
            p.insert("Damping", PropVal::Float(*damping));
            p.insert("MaxTorque", PropVal::Float(*max_torque));
            p.insert(
                "MaxAngularAcceleration",
                PropVal::Float(*max_angular_acceleration),
            );
            p.insert("Restitution", PropVal::Float(*restitution));
            p.insert("Coils", PropVal::Float(*coils));
            p.insert("Radius", PropVal::Float(*radius));
        }
        ConstraintBody::Plane => {}
        ConstraintBody::AlignPosition {
            mode,
            position,
            max_force,
            max_velocity,
            responsiveness,
            rigidity_enabled,
            apply_at_center_of_mass,
            reaction_force_enabled,
        } => {
            p.insert("Mode", PropVal::Token(u32::from(mode.wire_id())));
            p.insert("Position", PropVal::Vector3(position.to_array()));
            p.insert("MaxForce", PropVal::Float(*max_force));
            p.insert("MaxVelocity", PropVal::Float(*max_velocity));
            p.insert("Responsiveness", PropVal::Float(*responsiveness));
            p.insert("RigidityEnabled", PropVal::Bool(*rigidity_enabled));
            p.insert(
                "ApplyAtCenterOfMass",
                PropVal::Bool(*apply_at_center_of_mass),
            );
            p.insert(
                "ReactionForceEnabled",
                PropVal::Bool(*reaction_force_enabled),
            );
        }
        ConstraintBody::AlignOrientation {
            mode,
            align_type,
            transform,
            primary_axis_only,
            max_torque,
            max_angular_velocity,
            responsiveness,
            rigidity_enabled,
            reaction_torque_enabled,
        } => {
            p.insert("Mode", PropVal::Token(u32::from(mode.wire_id())));
            p.insert("AlignType", PropVal::Token(u32::from(align_type.wire_id())));
            p.insert(
                "Transform",
                PropVal::Transform {
                    position: transform.0.to_array(),
                    rotation: transform.1.to_array(),
                },
            );
            p.insert("PrimaryAxisOnly", PropVal::Bool(*primary_axis_only));
            p.insert("MaxTorque", PropVal::Float(*max_torque));
            p.insert("MaxAngularVelocity", PropVal::Float(*max_angular_velocity));
            p.insert("Responsiveness", PropVal::Float(*responsiveness));
            p.insert("RigidityEnabled", PropVal::Bool(*rigidity_enabled));
            p.insert(
                "ReactionTorqueEnabled",
                PropVal::Bool(*reaction_torque_enabled),
            );
        }
        ConstraintBody::LinearVelocity {
            vector,
            relative_to,
            max_force,
            mode,
            line_direction,
            line_velocity,
            plane_velocity,
        } => {
            p.insert("VectorVelocity", PropVal::Vector3(vector.to_array()));
            p.insert(
                "RelativeTo",
                PropVal::Token(u32::from(relative_to.wire_id())),
            );
            p.insert("MaxForce", PropVal::Float(*max_force));
            p.insert(
                "VelocityConstraintMode",
                PropVal::Token(u32::from(mode.wire_id())),
            );
            p.insert("LineDirection", PropVal::Vector3(line_direction.to_array()));
            p.insert("LineVelocity", PropVal::Float(*line_velocity));
            p.insert("PlaneVelocity", PropVal::Vector2(*plane_velocity));
        }
        ConstraintBody::AngularVelocity {
            vector,
            relative_to,
            max_torque,
            reaction_torque_enabled,
        } => {
            p.insert("AngularVelocity", PropVal::Vector3(vector.to_array()));
            p.insert(
                "RelativeTo",
                PropVal::Token(u32::from(relative_to.wire_id())),
            );
            p.insert("MaxTorque", PropVal::Float(*max_torque));
            p.insert(
                "ReactionTorqueEnabled",
                PropVal::Bool(*reaction_torque_enabled),
            );
        }
        ConstraintBody::VectorForce {
            force,
            relative_to,
            apply_at_center_of_mass,
        } => {
            p.insert("Force", PropVal::Vector3(force.to_array()));
            p.insert(
                "RelativeTo",
                PropVal::Token(u32::from(relative_to.wire_id())),
            );
            p.insert(
                "ApplyAtCenterOfMass",
                PropVal::Bool(*apply_at_center_of_mass),
            );
        }
        ConstraintBody::Torque {
            torque,
            relative_to,
        } => {
            p.insert("Torque", PropVal::Vector3(torque.to_array()));
            p.insert(
                "RelativeTo",
                PropVal::Token(u32::from(relative_to.wire_id())),
            );
        }
        ConstraintBody::LineForce {
            magnitude,
            max_force,
            apply_at_center_of_mass,
            inverse_square_law,
        } => {
            p.insert("Magnitude", PropVal::Float(*magnitude));
            p.insert("MaxForce", PropVal::Float(*max_force));
            p.insert(
                "ApplyAtCenterOfMass",
                PropVal::Bool(*apply_at_center_of_mass),
            );
            p.insert("InverseSquareLaw", PropVal::Bool(*inverse_square_law));
        }
    }
}

#[derive(Clone, Copy)]
struct ActuatorNames {
    kind: &'static str,
    velocity: &'static str,
    max_acceleration: &'static str,
    max_force: &'static str,
    target: &'static str,
    speed: &'static str,
    servo_max_force: &'static str,
    linear_responsiveness: Option<&'static str>,
}

const HINGE_ACTUATOR: ActuatorNames = ActuatorNames {
    kind: "ActuatorType",
    velocity: "AngularVelocity",
    max_acceleration: "MotorMaxAcceleration",
    max_force: "MotorMaxTorque",
    target: "TargetAngle",
    speed: "AngularSpeed",
    servo_max_force: "ServoMaxTorque",
    linear_responsiveness: None,
};

const SLIDE_ACTUATOR: ActuatorNames = ActuatorNames {
    kind: "ActuatorType",
    velocity: "Velocity",
    max_acceleration: "MotorMaxAcceleration",
    max_force: "MotorMaxForce",
    target: "TargetPosition",
    speed: "Speed",
    servo_max_force: "ServoMaxForce",
    linear_responsiveness: Some("LinearResponsiveness"),
};

const CYLINDER_ANGULAR_ACTUATOR: ActuatorNames = ActuatorNames {
    kind: "AngularActuatorType",
    velocity: "AngularVelocity",
    max_acceleration: "MotorMaxAngularAcceleration",
    max_force: "MotorMaxTorque",
    target: "TargetAngle",
    speed: "AngularSpeed",
    servo_max_force: "ServoMaxTorque",
    linear_responsiveness: None,
};

fn actuator_props(actuator: &ConstraintActuator, names: ActuatorNames, p: &mut PropMap) {
    p.insert(
        names.kind,
        PropVal::Token(u32::from(actuator.actuator_type.wire_id())),
    );
    p.insert(names.velocity, PropVal::Float(actuator.velocity));
    p.insert(
        names.max_acceleration,
        PropVal::Float(actuator.max_acceleration),
    );
    p.insert(names.max_force, PropVal::Float(actuator.max_force));
    p.insert(names.target, PropVal::Float(actuator.target));
    p.insert(names.speed, PropVal::Float(actuator.speed));
    p.insert(
        names.servo_max_force,
        PropVal::Float(actuator.servo_max_force),
    );
    if let Some(name) = names.linear_responsiveness {
        p.insert(name, PropVal::Float(actuator.linear_responsiveness));
    }
}

fn limit_props(
    limits: &ConstraintLimits,
    enabled: &'static str,
    lower: &'static str,
    upper: &'static str,
    p: &mut PropMap,
) {
    p.insert(enabled, PropVal::Bool(limits.enabled));
    p.insert(lower, PropVal::Float(limits.lower));
    p.insert(upper, PropVal::Float(limits.upper));
}

pub(crate) fn constraint_from_props(class: ClassId, p: &PropMap) -> Option<ConstraintComponent> {
    let defaults = ConstraintComponent::for_class(class)?;
    let base = ConstraintBase {
        attachment0: get_ref(p, "Attachment0"),
        attachment1: get_ref(p, "Attachment1"),
        enabled: get_bool(p, "Enabled").unwrap_or(defaults.base.enabled),
        visible: get_bool(p, "Visible").unwrap_or(defaults.base.visible),
        color: get_color(p, "Color").unwrap_or(defaults.base.color),
    };
    let body = match defaults.body {
        ConstraintBody::BallSocket {
            limits_enabled,
            upper_angle,
            twist_limits_enabled,
            twist_lower_angle,
            twist_upper_angle,
            restitution,
            radius,
        } => ConstraintBody::BallSocket {
            limits_enabled: get_bool(p, "LimitsEnabled").unwrap_or(limits_enabled),
            upper_angle: get_f32(p, "UpperAngle").unwrap_or(upper_angle),
            twist_limits_enabled: get_bool(p, "TwistLimitsEnabled").unwrap_or(twist_limits_enabled),
            twist_lower_angle: get_f32(p, "TwistLowerAngle").unwrap_or(twist_lower_angle),
            twist_upper_angle: get_f32(p, "TwistUpperAngle").unwrap_or(twist_upper_angle),
            restitution: get_f32(p, "Restitution").unwrap_or(restitution),
            radius: get_f32(p, "Radius").unwrap_or(radius),
        },
        ConstraintBody::Hinge {
            limits,
            actuator,
            radius,
        } => ConstraintBody::Hinge {
            limits: limits_from(
                p,
                limits,
                "LimitsEnabled",
                "LowerLimit",
                "UpperLimit",
                "Restitution",
            ),
            actuator: actuator_from(p, actuator, HINGE_ACTUATOR),
            radius: get_f32(p, "Radius").unwrap_or(radius),
        },
        ConstraintBody::Rod {
            length,
            thickness,
            limit_angle_0,
            limit_angle_1,
            limits_enabled,
        } => ConstraintBody::Rod {
            length: get_f32(p, "Length").unwrap_or(length),
            thickness: get_f32(p, "Thickness").unwrap_or(thickness),
            limit_angle_0: get_f32(p, "LimitAngle0").unwrap_or(limit_angle_0),
            limit_angle_1: get_f32(p, "LimitAngle1").unwrap_or(limit_angle_1),
            limits_enabled: get_bool(p, "LimitsEnabled").unwrap_or(limits_enabled),
        },
        ConstraintBody::Rope {
            length,
            thickness,
            restitution,
            winch_enabled,
            winch_target,
            winch_speed,
            winch_force,
        } => ConstraintBody::Rope {
            length: get_f32(p, "Length").unwrap_or(length),
            thickness: get_f32(p, "Thickness").unwrap_or(thickness),
            restitution: get_f32(p, "Restitution").unwrap_or(restitution),
            winch_enabled: get_bool(p, "WinchEnabled").unwrap_or(winch_enabled),
            winch_target: get_f32(p, "WinchTarget").unwrap_or(winch_target),
            winch_speed: get_f32(p, "WinchSpeed").unwrap_or(winch_speed),
            winch_force: get_f32(p, "WinchForce").unwrap_or(winch_force),
        },
        ConstraintBody::Spring {
            free_length,
            stiffness,
            damping,
            max_force,
            limits_enabled,
            min_length,
            max_length,
            coils,
            radius,
            thickness,
        } => ConstraintBody::Spring {
            free_length: get_f32(p, "FreeLength").unwrap_or(free_length),
            stiffness: get_f32(p, "Stiffness").unwrap_or(stiffness),
            damping: get_f32(p, "Damping").unwrap_or(damping),
            max_force: get_f32(p, "MaxForce").unwrap_or(max_force),
            limits_enabled: get_bool(p, "LimitsEnabled").unwrap_or(limits_enabled),
            min_length: get_f32(p, "MinLength").unwrap_or(min_length),
            max_length: get_f32(p, "MaxLength").unwrap_or(max_length),
            coils: get_f32(p, "Coils").unwrap_or(coils),
            radius: get_f32(p, "Radius").unwrap_or(radius),
            thickness: get_f32(p, "Thickness").unwrap_or(thickness),
        },
        ConstraintBody::Prismatic {
            limits,
            actuator,
            size,
        } => ConstraintBody::Prismatic {
            limits: limits_from(
                p,
                limits,
                "LimitsEnabled",
                "LowerLimit",
                "UpperLimit",
                "Restitution",
            ),
            actuator: actuator_from(p, actuator, SLIDE_ACTUATOR),
            size: get_f32(p, "Size").unwrap_or(size),
        },
        ConstraintBody::Cylindrical {
            slide_limits,
            slide_actuator,
            angular_limits,
            angular_actuator,
            world_limits_enabled,
            inclination_angle,
            size,
        } => ConstraintBody::Cylindrical {
            slide_limits: limits_from(
                p,
                slide_limits,
                "LimitsEnabled",
                "LowerLimit",
                "UpperLimit",
                "Restitution",
            ),
            slide_actuator: actuator_from(p, slide_actuator, SLIDE_ACTUATOR),
            angular_limits: limits_from(
                p,
                angular_limits,
                "AngularLimitsEnabled",
                "AngularLowerLimit",
                "AngularUpperLimit",
                "AngularRestitution",
            ),
            angular_actuator: actuator_from(p, angular_actuator, CYLINDER_ANGULAR_ACTUATOR),
            world_limits_enabled: get_bool(p, "WorldLimitsEnabled").unwrap_or(world_limits_enabled),
            inclination_angle: get_f32(p, "InclinationAngle").unwrap_or(inclination_angle),
            size: get_f32(p, "Size").unwrap_or(size),
        },
        ConstraintBody::Universal {
            limits_enabled,
            max_angle,
            restitution,
            radius,
        } => ConstraintBody::Universal {
            limits_enabled: get_bool(p, "LimitsEnabled").unwrap_or(limits_enabled),
            max_angle: get_f32(p, "MaxAngle").unwrap_or(max_angle),
            restitution: get_f32(p, "Restitution").unwrap_or(restitution),
            radius: get_f32(p, "Radius").unwrap_or(radius),
        },
        ConstraintBody::TorsionSpring {
            stiffness,
            damping,
            max_torque,
            max_angular_acceleration,
            restitution,
            coils,
            radius,
        } => ConstraintBody::TorsionSpring {
            stiffness: get_f32(p, "Stiffness").unwrap_or(stiffness),
            damping: get_f32(p, "Damping").unwrap_or(damping),
            max_torque: get_f32(p, "MaxTorque").unwrap_or(max_torque),
            max_angular_acceleration: get_f32(p, "MaxAngularAcceleration")
                .unwrap_or(max_angular_acceleration),
            restitution: get_f32(p, "Restitution").unwrap_or(restitution),
            coils: get_f32(p, "Coils").unwrap_or(coils),
            radius: get_f32(p, "Radius").unwrap_or(radius),
        },
        ConstraintBody::Plane => ConstraintBody::Plane,
        ConstraintBody::AlignPosition {
            mode,
            position,
            max_force,
            max_velocity,
            responsiveness,
            rigidity_enabled,
            apply_at_center_of_mass,
            reaction_force_enabled,
        } => ConstraintBody::AlignPosition {
            mode: get_u32(p, "Mode").map_or(mode, |value| AlignMode::from_wire_id(value as u8)),
            position: get_vector3(p, "Position").map_or(position, glam::Vec3::from_array),
            max_force: get_f32(p, "MaxForce").unwrap_or(max_force),
            max_velocity: get_f32(p, "MaxVelocity").unwrap_or(max_velocity),
            responsiveness: get_f32(p, "Responsiveness").unwrap_or(responsiveness),
            rigidity_enabled: get_bool(p, "RigidityEnabled").unwrap_or(rigidity_enabled),
            apply_at_center_of_mass: get_bool(p, "ApplyAtCenterOfMass")
                .unwrap_or(apply_at_center_of_mass),
            reaction_force_enabled: get_bool(p, "ReactionForceEnabled")
                .unwrap_or(reaction_force_enabled),
        },
        ConstraintBody::AlignOrientation {
            mode,
            align_type,
            transform,
            primary_axis_only,
            max_torque,
            max_angular_velocity,
            responsiveness,
            rigidity_enabled,
            reaction_torque_enabled,
        } => ConstraintBody::AlignOrientation {
            mode: get_u32(p, "Mode").map_or(mode, |value| AlignMode::from_wire_id(value as u8)),
            align_type: get_u32(p, "AlignType").map_or(align_type, |value| {
                OrientationAlignType::from_wire_id(value as u8)
            }),
            transform: match p.get("Transform") {
                Some(PropVal::Transform { position, rotation }) => (
                    glam::Vec3::from_array(*position),
                    glam::Quat::from_array(*rotation),
                ),
                _ => transform,
            },
            primary_axis_only: get_bool(p, "PrimaryAxisOnly").unwrap_or(primary_axis_only),
            max_torque: get_f32(p, "MaxTorque").unwrap_or(max_torque),
            max_angular_velocity: get_f32(p, "MaxAngularVelocity").unwrap_or(max_angular_velocity),
            responsiveness: get_f32(p, "Responsiveness").unwrap_or(responsiveness),
            rigidity_enabled: get_bool(p, "RigidityEnabled").unwrap_or(rigidity_enabled),
            reaction_torque_enabled: get_bool(p, "ReactionTorqueEnabled")
                .unwrap_or(reaction_torque_enabled),
        },
        ConstraintBody::LinearVelocity {
            vector,
            relative_to,
            max_force,
            mode,
            line_direction,
            line_velocity,
            plane_velocity,
        } => ConstraintBody::LinearVelocity {
            vector: get_vector3(p, "VectorVelocity").map_or(vector, glam::Vec3::from_array),
            relative_to: frame_from(p, relative_to),
            max_force: get_f32(p, "MaxForce").unwrap_or(max_force),
            mode: get_u32(p, "VelocityConstraintMode")
                .map_or(mode, |value| VelocityMode::from_wire_id(value as u8)),
            line_direction: get_vector3(p, "LineDirection")
                .map_or(line_direction, glam::Vec3::from_array),
            line_velocity: get_f32(p, "LineVelocity").unwrap_or(line_velocity),
            plane_velocity: get_vector2(p, "PlaneVelocity").unwrap_or(plane_velocity),
        },
        ConstraintBody::AngularVelocity {
            vector,
            relative_to,
            max_torque,
            reaction_torque_enabled,
        } => ConstraintBody::AngularVelocity {
            vector: get_vector3(p, "AngularVelocity").map_or(vector, glam::Vec3::from_array),
            relative_to: frame_from(p, relative_to),
            max_torque: get_f32(p, "MaxTorque").unwrap_or(max_torque),
            reaction_torque_enabled: get_bool(p, "ReactionTorqueEnabled")
                .unwrap_or(reaction_torque_enabled),
        },
        ConstraintBody::VectorForce {
            force,
            relative_to,
            apply_at_center_of_mass,
        } => ConstraintBody::VectorForce {
            force: get_vector3(p, "Force").map_or(force, glam::Vec3::from_array),
            relative_to: frame_from(p, relative_to),
            apply_at_center_of_mass: get_bool(p, "ApplyAtCenterOfMass")
                .unwrap_or(apply_at_center_of_mass),
        },
        ConstraintBody::Torque {
            torque,
            relative_to,
        } => ConstraintBody::Torque {
            torque: get_vector3(p, "Torque").map_or(torque, glam::Vec3::from_array),
            relative_to: frame_from(p, relative_to),
        },
        ConstraintBody::LineForce {
            magnitude,
            max_force,
            apply_at_center_of_mass,
            inverse_square_law,
        } => ConstraintBody::LineForce {
            magnitude: get_f32(p, "Magnitude").unwrap_or(magnitude),
            max_force: get_f32(p, "MaxForce").unwrap_or(max_force),
            apply_at_center_of_mass: get_bool(p, "ApplyAtCenterOfMass")
                .unwrap_or(apply_at_center_of_mass),
            inverse_square_law: get_bool(p, "InverseSquareLaw").unwrap_or(inverse_square_law),
        },
    };
    Some(ConstraintComponent { base, body })
}

fn frame_from(p: &PropMap, fallback: ConstraintFrame) -> ConstraintFrame {
    get_u32(p, "RelativeTo").map_or(fallback, |value| ConstraintFrame::from_wire_id(value as u8))
}

fn limits_from(
    p: &PropMap,
    fallback: ConstraintLimits,
    enabled: &str,
    lower: &str,
    upper: &str,
    restitution: &str,
) -> ConstraintLimits {
    ConstraintLimits {
        enabled: get_bool(p, enabled).unwrap_or(fallback.enabled),
        lower: get_f32(p, lower).unwrap_or(fallback.lower),
        upper: get_f32(p, upper).unwrap_or(fallback.upper),
        restitution: get_f32(p, restitution).unwrap_or(fallback.restitution),
    }
}

fn actuator_from(
    p: &PropMap,
    fallback: ConstraintActuator,
    names: ActuatorNames,
) -> ConstraintActuator {
    ConstraintActuator {
        actuator_type: get_u32(p, names.kind).map_or(fallback.actuator_type, |value| {
            ActuatorType::from_wire_id(value as u8)
        }),
        velocity: get_f32(p, names.velocity).unwrap_or(fallback.velocity),
        max_acceleration: get_f32(p, names.max_acceleration).unwrap_or(fallback.max_acceleration),
        max_force: get_f32(p, names.max_force).unwrap_or(fallback.max_force),
        target: get_f32(p, names.target).unwrap_or(fallback.target),
        speed: get_f32(p, names.speed).unwrap_or(fallback.speed),
        servo_max_force: get_f32(p, names.servo_max_force).unwrap_or(fallback.servo_max_force),
        linear_responsiveness: names
            .linear_responsiveness
            .and_then(|name| get_f32(p, name))
            .unwrap_or(fallback.linear_responsiveness),
    }
}

pub(crate) fn part_link_props(link: &PartLinkComponent, p: &mut PropMap) {
    p.insert("Object0", PropVal::Ref(link.object0));
    p.insert("Object1", PropVal::Ref(link.object1));
    p.insert("Enabled", PropVal::Bool(link.enabled));
}

pub(crate) fn part_link_from_props(class: ClassId, p: &PropMap) -> Option<PartLinkComponent> {
    let kind = match class {
        ClassId::Weld => PartLinkKind::Weld,
        ClassId::NoCollisionConstraint => PartLinkKind::NoCollision,
        _ => return None,
    };
    Some(PartLinkComponent {
        kind,
        object0: get_ref(p, "Object0"),
        object1: get_ref(p, "Object1"),
        enabled: get_bool(p, "Enabled").unwrap_or(true),
        captured: None,
    })
}
