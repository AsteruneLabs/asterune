use mlua::UserDataFields;

use crate::instance::{
    ClassId, ConstraintBody, ConstraintComponent, InstanceComponent, InstanceId,
};
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::LuaTreeInstance;

fn require_constraint(
    ctx: &Ctx,
    id: InstanceId,
    member: &str,
    classes: &[ClassId],
) -> mlua::Result<ConstraintComponent> {
    let world = ctx.world.borrow();
    let node = world
        .node(id)
        .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
    if !classes.contains(&node.class) {
        return Err(constraint_member_error(member, classes));
    }
    match &node.component {
        InstanceComponent::Constraint(component) => Ok(*component),
        _ => Err(constraint_member_error(member, classes)),
    }
}

fn edit_constraint(
    ctx: &Ctx,
    id: InstanceId,
    member: &str,
    classes: &[ClassId],
    edit: impl FnOnce(&mut ConstraintComponent) -> bool,
) -> mlua::Result<()> {
    let mut world = ctx.world.borrow_mut();
    let node = world
        .node_mut(id)
        .ok_or_else(|| mlua::Error::runtime("Instance is destroyed"))?;
    if !classes.contains(&node.class) {
        return Err(constraint_member_error(member, classes));
    }
    let InstanceComponent::Constraint(component) = &mut node.component else {
        return Err(constraint_member_error(member, classes));
    };
    if !edit(component) {
        return Err(constraint_member_error(member, classes));
    }
    world.instances_mut().notify_changed(id, member.to_owned());
    Ok(())
}

fn constraint_member_error(member: &str, classes: &[ClassId]) -> mlua::Error {
    let names: Vec<&str> = classes.iter().map(|class| class.name()).collect();
    mlua::Error::runtime(format!("{member} is only valid on {}", names.join(", ")))
}

pub(crate) fn constraint_number(component: &ConstraintComponent, member: &str) -> Option<f32> {
    Some(match (&component.body, member) {
        (ConstraintBody::Cylindrical { angular_limits, .. }, "AngularLowerLimit") => {
            angular_limits.lower
        }
        (ConstraintBody::Cylindrical { angular_limits, .. }, "AngularRestitution") => {
            angular_limits.restitution
        }
        (ConstraintBody::Hinge { actuator, .. }, "AngularSpeed") => actuator.speed,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "AngularSpeed",
        ) => angular_actuator.speed,
        (ConstraintBody::Cylindrical { angular_limits, .. }, "AngularUpperLimit") => {
            angular_limits.upper
        }
        (ConstraintBody::Hinge { actuator, .. }, "AngularVelocity") => actuator.velocity,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "AngularVelocity",
        ) => angular_actuator.velocity,
        (ConstraintBody::Spring { coils, .. }, "Coils") => *coils,
        (ConstraintBody::TorsionSpring { coils, .. }, "Coils") => *coils,
        (ConstraintBody::Spring { damping, .. }, "Damping") => *damping,
        (ConstraintBody::TorsionSpring { damping, .. }, "Damping") => *damping,
        (ConstraintBody::Spring { free_length, .. }, "FreeLength") => *free_length,
        (
            ConstraintBody::Cylindrical {
                inclination_angle, ..
            },
            "InclinationAngle",
        ) => *inclination_angle,
        (ConstraintBody::Rod { length, .. }, "Length") => *length,
        (ConstraintBody::Rope { length, .. }, "Length") => *length,
        (ConstraintBody::Rod { limit_angle_0, .. }, "LimitAngle0") => *limit_angle_0,
        (ConstraintBody::Rod { limit_angle_1, .. }, "LimitAngle1") => *limit_angle_1,
        (ConstraintBody::LinearVelocity { line_velocity, .. }, "LineVelocity") => *line_velocity,
        (ConstraintBody::Prismatic { actuator, .. }, "LinearResponsiveness") => {
            actuator.linear_responsiveness
        }
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "LinearResponsiveness") => {
            slide_actuator.linear_responsiveness
        }
        (ConstraintBody::Hinge { limits, .. }, "LowerLimit") => limits.lower,
        (ConstraintBody::Prismatic { limits, .. }, "LowerLimit") => limits.lower,
        (ConstraintBody::Cylindrical { slide_limits, .. }, "LowerLimit") => slide_limits.lower,
        (ConstraintBody::LineForce { magnitude, .. }, "Magnitude") => *magnitude,
        (ConstraintBody::Universal { max_angle, .. }, "MaxAngle") => *max_angle,
        (
            ConstraintBody::TorsionSpring {
                max_angular_acceleration,
                ..
            },
            "MaxAngularAcceleration",
        ) => *max_angular_acceleration,
        (
            ConstraintBody::AlignOrientation {
                max_angular_velocity,
                ..
            },
            "MaxAngularVelocity",
        ) => *max_angular_velocity,
        (ConstraintBody::Spring { max_force, .. }, "MaxForce") => *max_force,
        (ConstraintBody::AlignPosition { max_force, .. }, "MaxForce") => *max_force,
        (ConstraintBody::LinearVelocity { max_force, .. }, "MaxForce") => *max_force,
        (ConstraintBody::LineForce { max_force, .. }, "MaxForce") => *max_force,
        (ConstraintBody::Spring { max_length, .. }, "MaxLength") => *max_length,
        (ConstraintBody::TorsionSpring { max_torque, .. }, "MaxTorque") => *max_torque,
        (ConstraintBody::AlignOrientation { max_torque, .. }, "MaxTorque") => *max_torque,
        (ConstraintBody::AngularVelocity { max_torque, .. }, "MaxTorque") => *max_torque,
        (ConstraintBody::AlignPosition { max_velocity, .. }, "MaxVelocity") => *max_velocity,
        (ConstraintBody::Spring { min_length, .. }, "MinLength") => *min_length,
        (ConstraintBody::Hinge { actuator, .. }, "MotorMaxAcceleration") => {
            actuator.max_acceleration
        }
        (ConstraintBody::Prismatic { actuator, .. }, "MotorMaxAcceleration") => {
            actuator.max_acceleration
        }
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "MotorMaxAcceleration") => {
            slide_actuator.max_acceleration
        }
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "MotorMaxAngularAcceleration",
        ) => angular_actuator.max_acceleration,
        (ConstraintBody::Prismatic { actuator, .. }, "MotorMaxForce") => actuator.max_force,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "MotorMaxForce") => {
            slide_actuator.max_force
        }
        (ConstraintBody::Hinge { actuator, .. }, "MotorMaxTorque") => actuator.max_force,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "MotorMaxTorque",
        ) => angular_actuator.max_force,
        (ConstraintBody::BallSocket { radius, .. }, "Radius") => *radius,
        (ConstraintBody::Universal { radius, .. }, "Radius") => *radius,
        (ConstraintBody::Hinge { radius, .. }, "Radius") => *radius,
        (ConstraintBody::Spring { radius, .. }, "Radius") => *radius,
        (ConstraintBody::TorsionSpring { radius, .. }, "Radius") => *radius,
        (ConstraintBody::AlignPosition { responsiveness, .. }, "Responsiveness") => *responsiveness,
        (ConstraintBody::AlignOrientation { responsiveness, .. }, "Responsiveness") => {
            *responsiveness
        }
        (ConstraintBody::BallSocket { restitution, .. }, "Restitution") => *restitution,
        (ConstraintBody::Universal { restitution, .. }, "Restitution") => *restitution,
        (ConstraintBody::Hinge { limits, .. }, "Restitution") => limits.restitution,
        (ConstraintBody::Rope { restitution, .. }, "Restitution") => *restitution,
        (ConstraintBody::Prismatic { limits, .. }, "Restitution") => limits.restitution,
        (ConstraintBody::Cylindrical { slide_limits, .. }, "Restitution") => {
            slide_limits.restitution
        }
        (ConstraintBody::TorsionSpring { restitution, .. }, "Restitution") => *restitution,
        (ConstraintBody::Prismatic { actuator, .. }, "ServoMaxForce") => actuator.servo_max_force,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "ServoMaxForce") => {
            slide_actuator.servo_max_force
        }
        (ConstraintBody::Hinge { actuator, .. }, "ServoMaxTorque") => actuator.servo_max_force,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "ServoMaxTorque",
        ) => angular_actuator.servo_max_force,
        (ConstraintBody::Prismatic { size, .. }, "Size") => *size,
        (ConstraintBody::Cylindrical { size, .. }, "Size") => *size,
        (ConstraintBody::Prismatic { actuator, .. }, "Speed") => actuator.speed,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "Speed") => slide_actuator.speed,
        (ConstraintBody::Spring { stiffness, .. }, "Stiffness") => *stiffness,
        (ConstraintBody::TorsionSpring { stiffness, .. }, "Stiffness") => *stiffness,
        (ConstraintBody::Hinge { actuator, .. }, "TargetAngle") => actuator.target,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "TargetAngle",
        ) => angular_actuator.target,
        (ConstraintBody::Prismatic { actuator, .. }, "TargetPosition") => actuator.target,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "TargetPosition") => {
            slide_actuator.target
        }
        (ConstraintBody::Rod { thickness, .. }, "Thickness") => *thickness,
        (ConstraintBody::Rope { thickness, .. }, "Thickness") => *thickness,
        (ConstraintBody::Spring { thickness, .. }, "Thickness") => *thickness,
        (
            ConstraintBody::BallSocket {
                twist_lower_angle, ..
            },
            "TwistLowerAngle",
        ) => *twist_lower_angle,
        (
            ConstraintBody::BallSocket {
                twist_upper_angle, ..
            },
            "TwistUpperAngle",
        ) => *twist_upper_angle,
        (ConstraintBody::BallSocket { upper_angle, .. }, "UpperAngle") => *upper_angle,
        (ConstraintBody::Hinge { limits, .. }, "UpperLimit") => limits.upper,
        (ConstraintBody::Prismatic { limits, .. }, "UpperLimit") => limits.upper,
        (ConstraintBody::Cylindrical { slide_limits, .. }, "UpperLimit") => slide_limits.upper,
        (ConstraintBody::Prismatic { actuator, .. }, "Velocity") => actuator.velocity,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "Velocity") => slide_actuator.velocity,
        (ConstraintBody::Rope { winch_force, .. }, "WinchForce") => *winch_force,
        (ConstraintBody::Rope { winch_speed, .. }, "WinchSpeed") => *winch_speed,
        (ConstraintBody::Rope { winch_target, .. }, "WinchTarget") => *winch_target,
        _ => return None,
    })
}

pub(crate) fn set_constraint_number(
    component: &mut ConstraintComponent,
    member: &str,
    value: f32,
) -> bool {
    match (&mut component.body, member) {
        (ConstraintBody::Cylindrical { angular_limits, .. }, "AngularLowerLimit") => {
            angular_limits.lower = value
        }
        (ConstraintBody::Cylindrical { angular_limits, .. }, "AngularRestitution") => {
            angular_limits.restitution = value
        }
        (ConstraintBody::Hinge { actuator, .. }, "AngularSpeed") => actuator.speed = value,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "AngularSpeed",
        ) => angular_actuator.speed = value,
        (ConstraintBody::Cylindrical { angular_limits, .. }, "AngularUpperLimit") => {
            angular_limits.upper = value
        }
        (ConstraintBody::Hinge { actuator, .. }, "AngularVelocity") => actuator.velocity = value,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "AngularVelocity",
        ) => angular_actuator.velocity = value,
        (ConstraintBody::Spring { coils, .. }, "Coils") => *coils = value,
        (ConstraintBody::TorsionSpring { coils, .. }, "Coils") => *coils = value,
        (ConstraintBody::Spring { damping, .. }, "Damping") => *damping = value,
        (ConstraintBody::TorsionSpring { damping, .. }, "Damping") => *damping = value,
        (ConstraintBody::Spring { free_length, .. }, "FreeLength") => *free_length = value,
        (
            ConstraintBody::Cylindrical {
                inclination_angle, ..
            },
            "InclinationAngle",
        ) => *inclination_angle = value,
        (ConstraintBody::Rod { length, .. }, "Length") => *length = value,
        (ConstraintBody::Rope { length, .. }, "Length") => *length = value,
        (ConstraintBody::Rod { limit_angle_0, .. }, "LimitAngle0") => *limit_angle_0 = value,
        (ConstraintBody::Rod { limit_angle_1, .. }, "LimitAngle1") => *limit_angle_1 = value,
        (ConstraintBody::LinearVelocity { line_velocity, .. }, "LineVelocity") => {
            *line_velocity = value
        }
        (ConstraintBody::Prismatic { actuator, .. }, "LinearResponsiveness") => {
            actuator.linear_responsiveness = value
        }
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "LinearResponsiveness") => {
            slide_actuator.linear_responsiveness = value
        }
        (ConstraintBody::Hinge { limits, .. }, "LowerLimit") => limits.lower = value,
        (ConstraintBody::Prismatic { limits, .. }, "LowerLimit") => limits.lower = value,
        (ConstraintBody::Cylindrical { slide_limits, .. }, "LowerLimit") => {
            slide_limits.lower = value
        }
        (ConstraintBody::LineForce { magnitude, .. }, "Magnitude") => *magnitude = value,
        (ConstraintBody::Universal { max_angle, .. }, "MaxAngle") => *max_angle = value,
        (
            ConstraintBody::TorsionSpring {
                max_angular_acceleration,
                ..
            },
            "MaxAngularAcceleration",
        ) => *max_angular_acceleration = value,
        (
            ConstraintBody::AlignOrientation {
                max_angular_velocity,
                ..
            },
            "MaxAngularVelocity",
        ) => *max_angular_velocity = value,
        (ConstraintBody::Spring { max_force, .. }, "MaxForce") => *max_force = value,
        (ConstraintBody::AlignPosition { max_force, .. }, "MaxForce") => *max_force = value,
        (ConstraintBody::LinearVelocity { max_force, .. }, "MaxForce") => *max_force = value,
        (ConstraintBody::LineForce { max_force, .. }, "MaxForce") => *max_force = value,
        (ConstraintBody::Spring { max_length, .. }, "MaxLength") => *max_length = value,
        (ConstraintBody::TorsionSpring { max_torque, .. }, "MaxTorque") => *max_torque = value,
        (ConstraintBody::AlignOrientation { max_torque, .. }, "MaxTorque") => *max_torque = value,
        (ConstraintBody::AngularVelocity { max_torque, .. }, "MaxTorque") => *max_torque = value,
        (ConstraintBody::AlignPosition { max_velocity, .. }, "MaxVelocity") => {
            *max_velocity = value
        }
        (ConstraintBody::Spring { min_length, .. }, "MinLength") => *min_length = value,
        (ConstraintBody::Hinge { actuator, .. }, "MotorMaxAcceleration") => {
            actuator.max_acceleration = value
        }
        (ConstraintBody::Prismatic { actuator, .. }, "MotorMaxAcceleration") => {
            actuator.max_acceleration = value
        }
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "MotorMaxAcceleration") => {
            slide_actuator.max_acceleration = value
        }
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "MotorMaxAngularAcceleration",
        ) => angular_actuator.max_acceleration = value,
        (ConstraintBody::Prismatic { actuator, .. }, "MotorMaxForce") => actuator.max_force = value,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "MotorMaxForce") => {
            slide_actuator.max_force = value
        }
        (ConstraintBody::Hinge { actuator, .. }, "MotorMaxTorque") => actuator.max_force = value,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "MotorMaxTorque",
        ) => angular_actuator.max_force = value,
        (ConstraintBody::BallSocket { radius, .. }, "Radius") => *radius = value,
        (ConstraintBody::Universal { radius, .. }, "Radius") => *radius = value,
        (ConstraintBody::Hinge { radius, .. }, "Radius") => *radius = value,
        (ConstraintBody::Spring { radius, .. }, "Radius") => *radius = value,
        (ConstraintBody::TorsionSpring { radius, .. }, "Radius") => *radius = value,
        (ConstraintBody::AlignPosition { responsiveness, .. }, "Responsiveness") => {
            *responsiveness = value
        }
        (ConstraintBody::AlignOrientation { responsiveness, .. }, "Responsiveness") => {
            *responsiveness = value
        }
        (ConstraintBody::BallSocket { restitution, .. }, "Restitution") => *restitution = value,
        (ConstraintBody::Universal { restitution, .. }, "Restitution") => *restitution = value,
        (ConstraintBody::Hinge { limits, .. }, "Restitution") => limits.restitution = value,
        (ConstraintBody::Rope { restitution, .. }, "Restitution") => *restitution = value,
        (ConstraintBody::Prismatic { limits, .. }, "Restitution") => limits.restitution = value,
        (ConstraintBody::Cylindrical { slide_limits, .. }, "Restitution") => {
            slide_limits.restitution = value
        }
        (ConstraintBody::TorsionSpring { restitution, .. }, "Restitution") => *restitution = value,
        (ConstraintBody::Prismatic { actuator, .. }, "ServoMaxForce") => {
            actuator.servo_max_force = value
        }
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "ServoMaxForce") => {
            slide_actuator.servo_max_force = value
        }
        (ConstraintBody::Hinge { actuator, .. }, "ServoMaxTorque") => {
            actuator.servo_max_force = value
        }
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "ServoMaxTorque",
        ) => angular_actuator.servo_max_force = value,
        (ConstraintBody::Prismatic { size, .. }, "Size") => *size = value,
        (ConstraintBody::Cylindrical { size, .. }, "Size") => *size = value,
        (ConstraintBody::Prismatic { actuator, .. }, "Speed") => actuator.speed = value,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "Speed") => {
            slide_actuator.speed = value
        }
        (ConstraintBody::Spring { stiffness, .. }, "Stiffness") => *stiffness = value,
        (ConstraintBody::TorsionSpring { stiffness, .. }, "Stiffness") => *stiffness = value,
        (ConstraintBody::Hinge { actuator, .. }, "TargetAngle") => actuator.target = value,
        (
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            },
            "TargetAngle",
        ) => angular_actuator.target = value,
        (ConstraintBody::Prismatic { actuator, .. }, "TargetPosition") => actuator.target = value,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "TargetPosition") => {
            slide_actuator.target = value
        }
        (ConstraintBody::Rod { thickness, .. }, "Thickness") => *thickness = value,
        (ConstraintBody::Rope { thickness, .. }, "Thickness") => *thickness = value,
        (ConstraintBody::Spring { thickness, .. }, "Thickness") => *thickness = value,
        (
            ConstraintBody::BallSocket {
                twist_lower_angle, ..
            },
            "TwistLowerAngle",
        ) => *twist_lower_angle = value,
        (
            ConstraintBody::BallSocket {
                twist_upper_angle, ..
            },
            "TwistUpperAngle",
        ) => *twist_upper_angle = value,
        (ConstraintBody::BallSocket { upper_angle, .. }, "UpperAngle") => *upper_angle = value,
        (ConstraintBody::Hinge { limits, .. }, "UpperLimit") => limits.upper = value,
        (ConstraintBody::Prismatic { limits, .. }, "UpperLimit") => limits.upper = value,
        (ConstraintBody::Cylindrical { slide_limits, .. }, "UpperLimit") => {
            slide_limits.upper = value
        }
        (ConstraintBody::Prismatic { actuator, .. }, "Velocity") => actuator.velocity = value,
        (ConstraintBody::Cylindrical { slide_actuator, .. }, "Velocity") => {
            slide_actuator.velocity = value
        }
        (ConstraintBody::Rope { winch_force, .. }, "WinchForce") => *winch_force = value,
        (ConstraintBody::Rope { winch_speed, .. }, "WinchSpeed") => *winch_speed = value,
        (ConstraintBody::Rope { winch_target, .. }, "WinchTarget") => *winch_target = value,
        _ => return false,
    }
    true
}
pub(crate) fn add_constraint_class_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for name in ["MaxVelocity"] {
        let classes = &[ClassId::AlignPosition];
        fields.add_field_method_get(name, move |_, this| {
            let component = require_constraint(&this.ctx, this.id, name, classes)?;
            constraint_number(&component, name)
                .ok_or_else(|| constraint_member_error(name, classes))
        });
    }
    for name in ["Radius"] {
        let classes = &[
            ClassId::BallSocketConstraint,
            ClassId::HingeConstraint,
            ClassId::SpringConstraint,
            ClassId::TorsionSpringConstraint,
            ClassId::UniversalConstraint,
        ];
        fields.add_field_method_get(name, move |_, this| {
            let component = require_constraint(&this.ctx, this.id, name, classes)?;
            constraint_number(&component, name)
                .ok_or_else(|| constraint_member_error(name, classes))
        });
        fields.add_field_method_set(name, move |_, this, value: f32| {
            edit_constraint(&this.ctx, this.id, name, classes, |component| {
                set_constraint_number(component, name, value)
            })
        });
    }
    for name in [
        "LinearResponsiveness",
        "MotorMaxForce",
        "ServoMaxForce",
        "TargetPosition",
    ] {
        let classes = &[ClassId::CylindricalConstraint, ClassId::PrismaticConstraint];
        fields.add_field_method_get(name, move |_, this| {
            let component = require_constraint(&this.ctx, this.id, name, classes)?;
            constraint_number(&component, name)
                .ok_or_else(|| constraint_member_error(name, classes))
        });
        fields.add_field_method_set(name, move |_, this, value: f32| {
            edit_constraint(&this.ctx, this.id, name, classes, |component| {
                set_constraint_number(component, name, value)
            })
        });
    }
    for name in ["FreeLength", "MaxLength"] {
        let classes = &[ClassId::SpringConstraint];
        fields.add_field_method_get(name, move |_, this| {
            let component = require_constraint(&this.ctx, this.id, name, classes)?;
            constraint_number(&component, name)
                .ok_or_else(|| constraint_member_error(name, classes))
        });
        fields.add_field_method_set(name, move |_, this, value: f32| {
            edit_constraint(&this.ctx, this.id, name, classes, |component| {
                set_constraint_number(component, name, value)
            })
        });
    }
    for name in ["Coils", "Damping", "Stiffness"] {
        let classes = &[ClassId::SpringConstraint, ClassId::TorsionSpringConstraint];
        fields.add_field_method_get(name, move |_, this| {
            let component = require_constraint(&this.ctx, this.id, name, classes)?;
            constraint_number(&component, name)
                .ok_or_else(|| constraint_member_error(name, classes))
        });
        fields.add_field_method_set(name, move |_, this, value: f32| {
            edit_constraint(&this.ctx, this.id, name, classes, |component| {
                set_constraint_number(component, name, value)
            })
        });
    }
}
