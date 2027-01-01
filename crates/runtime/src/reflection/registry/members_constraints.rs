use crate::instance::ClassId;
use crate::reflection::registry::descriptors::{MemberDescriptor, declared};

pub(super) fn add_members_constraints(id: ClassId, members: &mut Vec<MemberDescriptor>) {
    use ClassId::*;
    if id == Motor6D {
        members.extend(crate::world_api::motor6d_joint_reflection(id));
    }
    if id.is_a("Constraint") {
        let constraint_base = crate::world_api::constraint_base_reflection(id);
        let constraint_state = crate::world_api::constraint_state_reflection(id);
        members.extend([
            declared(&constraint_base, "Attachment0"),
            declared(&constraint_base, "Attachment1"),
            declared(&constraint_base, "Enabled"),
            declared(&constraint_base, "Visible"),
            declared(&constraint_base, "Color"),
            declared(&constraint_state, "Active"),
        ]);
    }
    if matches!(id, Weld | NoCollisionConstraint) {
        members.extend(crate::world_api::part_link_link_reflection(id));
        members.extend(crate::world_api::part_link_state_reflection(id));
    }
    if id == BallSocketConstraint {
        let ball_socket_constraint_tuning =
            crate::world_api::ball_socket_constraint_tuning_reflection(id);
        members.extend([
            declared(&ball_socket_constraint_tuning, "UpperAngle"),
            declared(&ball_socket_constraint_tuning, "TwistLowerAngle"),
            declared(&ball_socket_constraint_tuning, "TwistUpperAngle"),
            declared(&ball_socket_constraint_tuning, "Restitution"),
            declared(&ball_socket_constraint_tuning, "Radius"),
            declared(&ball_socket_constraint_tuning, "LimitsEnabled"),
            declared(&ball_socket_constraint_tuning, "TwistLimitsEnabled"),
        ]);
    }
    if id == UniversalConstraint {
        let universal_constraint_tuning =
            crate::world_api::universal_constraint_tuning_reflection(id);
        members.extend([
            declared(&universal_constraint_tuning, "MaxAngle"),
            declared(&universal_constraint_tuning, "Restitution"),
            declared(&universal_constraint_tuning, "Radius"),
            declared(&universal_constraint_tuning, "LimitsEnabled"),
        ]);
    }
    if id == HingeConstraint {
        let hinge_constraint_actuator = crate::world_api::hinge_constraint_actuator_reflection(id);
        let hinge_constraint_reading = crate::world_api::hinge_constraint_reading_reflection(id);
        let hinge_constraint_tuning = crate::world_api::hinge_constraint_tuning_reflection(id);
        members.extend([
            declared(&hinge_constraint_tuning, "LowerLimit"),
            declared(&hinge_constraint_tuning, "UpperLimit"),
            declared(&hinge_constraint_tuning, "Restitution"),
            declared(&hinge_constraint_tuning, "Radius"),
            declared(&hinge_constraint_tuning, "AngularVelocity"),
            declared(&hinge_constraint_tuning, "MotorMaxAcceleration"),
            declared(&hinge_constraint_tuning, "MotorMaxTorque"),
            declared(&hinge_constraint_tuning, "TargetAngle"),
            declared(&hinge_constraint_tuning, "AngularSpeed"),
            declared(&hinge_constraint_tuning, "ServoMaxTorque"),
            declared(&hinge_constraint_tuning, "LimitsEnabled"),
            declared(&hinge_constraint_actuator, "ActuatorType"),
            declared(&hinge_constraint_reading, "CurrentAngle"),
        ]);
    }
    if id == RodConstraint {
        let rod_constraint_reading = crate::world_api::rod_constraint_reading_reflection(id);
        let rod_constraint_tuning = crate::world_api::rod_constraint_tuning_reflection(id);
        members.extend([
            declared(&rod_constraint_tuning, "Length"),
            declared(&rod_constraint_tuning, "Thickness"),
            declared(&rod_constraint_tuning, "LimitAngle0"),
            declared(&rod_constraint_tuning, "LimitAngle1"),
            declared(&rod_constraint_tuning, "LimitsEnabled"),
            declared(&rod_constraint_reading, "CurrentDistance"),
        ]);
    }
    if id == RopeConstraint {
        let rope_constraint_reading = crate::world_api::rope_constraint_reading_reflection(id);
        let rope_constraint_tuning = crate::world_api::rope_constraint_tuning_reflection(id);
        members.extend([
            declared(&rope_constraint_tuning, "Length"),
            declared(&rope_constraint_tuning, "Thickness"),
            declared(&rope_constraint_tuning, "Restitution"),
            declared(&rope_constraint_tuning, "WinchTarget"),
            declared(&rope_constraint_tuning, "WinchSpeed"),
            declared(&rope_constraint_tuning, "WinchForce"),
            declared(&rope_constraint_tuning, "WinchEnabled"),
            declared(&rope_constraint_reading, "CurrentDistance"),
        ]);
    }
    if id == SpringConstraint {
        let spring_constraint_reading = crate::world_api::spring_constraint_reading_reflection(id);
        let spring_constraint_tuning = crate::world_api::spring_constraint_tuning_reflection(id);
        members.extend([
            declared(&spring_constraint_tuning, "FreeLength"),
            declared(&spring_constraint_tuning, "Stiffness"),
            declared(&spring_constraint_tuning, "Damping"),
            declared(&spring_constraint_tuning, "MaxForce"),
            declared(&spring_constraint_tuning, "MinLength"),
            declared(&spring_constraint_tuning, "MaxLength"),
            declared(&spring_constraint_tuning, "Coils"),
            declared(&spring_constraint_tuning, "Radius"),
            declared(&spring_constraint_tuning, "Thickness"),
            declared(&spring_constraint_tuning, "LimitsEnabled"),
            declared(&spring_constraint_reading, "CurrentLength"),
        ]);
    }
    if id == PrismaticConstraint {
        let prismatic_constraint_actuator =
            crate::world_api::prismatic_constraint_actuator_reflection(id);
        let prismatic_constraint_reading =
            crate::world_api::prismatic_constraint_reading_reflection(id);
        let prismatic_constraint_tuning =
            crate::world_api::prismatic_constraint_tuning_reflection(id);
        members.extend([
            declared(&prismatic_constraint_tuning, "LowerLimit"),
            declared(&prismatic_constraint_tuning, "UpperLimit"),
            declared(&prismatic_constraint_tuning, "Restitution"),
            declared(&prismatic_constraint_tuning, "Size"),
            declared(&prismatic_constraint_tuning, "Velocity"),
            declared(&prismatic_constraint_tuning, "MotorMaxAcceleration"),
            declared(&prismatic_constraint_tuning, "MotorMaxForce"),
            declared(&prismatic_constraint_tuning, "TargetPosition"),
            declared(&prismatic_constraint_tuning, "Speed"),
            declared(&prismatic_constraint_tuning, "ServoMaxForce"),
            declared(&prismatic_constraint_tuning, "LinearResponsiveness"),
            declared(&prismatic_constraint_tuning, "LimitsEnabled"),
            declared(&prismatic_constraint_actuator, "ActuatorType"),
            declared(&prismatic_constraint_reading, "CurrentPosition"),
        ]);
    }
    if id == CylindricalConstraint {
        let cylindrical_constraint_actuator =
            crate::world_api::cylindrical_constraint_actuator_reflection(id);
        let cylindrical_constraint_reading =
            crate::world_api::cylindrical_constraint_reading_reflection(id);
        let cylindrical_constraint_rotation =
            crate::world_api::cylindrical_constraint_rotation_reflection(id);
        let cylindrical_constraint_tuning =
            crate::world_api::cylindrical_constraint_tuning_reflection(id);
        members.extend([
            declared(&cylindrical_constraint_tuning, "LowerLimit"),
            declared(&cylindrical_constraint_tuning, "UpperLimit"),
            declared(&cylindrical_constraint_tuning, "Restitution"),
            declared(&cylindrical_constraint_tuning, "Size"),
            declared(&cylindrical_constraint_tuning, "Velocity"),
            declared(&cylindrical_constraint_tuning, "MotorMaxAcceleration"),
            declared(&cylindrical_constraint_tuning, "MotorMaxForce"),
            declared(&cylindrical_constraint_tuning, "TargetPosition"),
            declared(&cylindrical_constraint_tuning, "Speed"),
            declared(&cylindrical_constraint_tuning, "ServoMaxForce"),
            declared(&cylindrical_constraint_tuning, "LinearResponsiveness"),
            declared(&cylindrical_constraint_tuning, "AngularLowerLimit"),
            declared(&cylindrical_constraint_tuning, "AngularUpperLimit"),
            declared(&cylindrical_constraint_tuning, "AngularRestitution"),
            declared(&cylindrical_constraint_tuning, "AngularVelocity"),
            declared(
                &cylindrical_constraint_tuning,
                "MotorMaxAngularAcceleration",
            ),
            declared(&cylindrical_constraint_tuning, "MotorMaxTorque"),
            declared(&cylindrical_constraint_tuning, "TargetAngle"),
            declared(&cylindrical_constraint_tuning, "AngularSpeed"),
            declared(&cylindrical_constraint_tuning, "ServoMaxTorque"),
            declared(&cylindrical_constraint_tuning, "InclinationAngle"),
            declared(&cylindrical_constraint_tuning, "LimitsEnabled"),
            declared(&cylindrical_constraint_tuning, "AngularLimitsEnabled"),
            declared(&cylindrical_constraint_tuning, "WorldLimitsEnabled"),
            declared(&cylindrical_constraint_actuator, "ActuatorType"),
            declared(&cylindrical_constraint_rotation, "AngularActuatorType"),
            declared(&cylindrical_constraint_reading, "CurrentAngle"),
            declared(&cylindrical_constraint_reading, "CurrentPosition"),
        ]);
    }
    if id == TorsionSpringConstraint {
        let torsion_spring_constraint_reading =
            crate::world_api::torsion_spring_constraint_reading_reflection(id);
        let torsion_spring_constraint_tuning =
            crate::world_api::torsion_spring_constraint_tuning_reflection(id);
        members.extend([
            declared(&torsion_spring_constraint_tuning, "Stiffness"),
            declared(&torsion_spring_constraint_tuning, "Damping"),
            declared(&torsion_spring_constraint_tuning, "MaxTorque"),
            declared(&torsion_spring_constraint_tuning, "MaxAngularAcceleration"),
            declared(&torsion_spring_constraint_tuning, "Restitution"),
            declared(&torsion_spring_constraint_tuning, "Coils"),
            declared(&torsion_spring_constraint_tuning, "Radius"),
            declared(&torsion_spring_constraint_reading, "CurrentAngle"),
        ]);
    }
    if id == AlignPosition {
        let align_position_goal = crate::world_api::align_position_goal_reflection(id);
        let align_position_tuning = crate::world_api::align_position_tuning_reflection(id);
        members.extend([
            declared(&align_position_tuning, "MaxForce"),
            declared(&align_position_tuning, "MaxVelocity"),
            declared(&align_position_tuning, "Responsiveness"),
            declared(&align_position_tuning, "RigidityEnabled"),
            declared(&align_position_tuning, "ApplyAtCenterOfMass"),
            declared(&align_position_tuning, "ReactionForceEnabled"),
            declared(&align_position_goal, "Position"),
            declared(&align_position_goal, "Mode"),
        ]);
    }
    if id == AlignOrientation {
        let align_orientation_goal = crate::world_api::align_orientation_goal_reflection(id);
        let align_orientation_tuning = crate::world_api::align_orientation_tuning_reflection(id);
        members.extend([
            declared(&align_orientation_tuning, "MaxTorque"),
            declared(&align_orientation_tuning, "MaxAngularVelocity"),
            declared(&align_orientation_tuning, "Responsiveness"),
            declared(&align_orientation_tuning, "RigidityEnabled"),
            declared(&align_orientation_tuning, "PrimaryAxisOnly"),
            declared(&align_orientation_tuning, "ReactionTorqueEnabled"),
            declared(&align_orientation_goal, "Transform"),
            declared(&align_orientation_goal, "Mode"),
            declared(&align_orientation_goal, "AlignType"),
        ]);
    }
    if id == LinearVelocity {
        let linear_velocity_frame = crate::world_api::linear_velocity_frame_reflection(id);
        let linear_velocity_goal = crate::world_api::linear_velocity_goal_reflection(id);
        let linear_velocity_tuning = crate::world_api::linear_velocity_tuning_reflection(id);
        members.extend([
            declared(&linear_velocity_tuning, "MaxForce"),
            declared(&linear_velocity_tuning, "LineVelocity"),
            declared(&linear_velocity_goal, "VectorVelocity"),
            declared(&linear_velocity_goal, "LineDirection"),
            declared(&linear_velocity_goal, "PlaneVelocity"),
            declared(&linear_velocity_frame, "RelativeTo"),
            declared(&linear_velocity_goal, "VelocityConstraintMode"),
        ]);
    }
    if id == AngularVelocity {
        let angular_velocity_frame = crate::world_api::angular_velocity_frame_reflection(id);
        let angular_velocity_goal = crate::world_api::angular_velocity_goal_reflection(id);
        let angular_velocity_tuning = crate::world_api::angular_velocity_tuning_reflection(id);
        members.extend([
            declared(&angular_velocity_tuning, "MaxTorque"),
            declared(&angular_velocity_tuning, "ReactionTorqueEnabled"),
            declared(&angular_velocity_goal, "AngularVelocity"),
            declared(&angular_velocity_frame, "RelativeTo"),
        ]);
    }
    if id == VectorForce {
        let vector_force_force = crate::world_api::vector_force_force_reflection(id);
        let vector_force_frame = crate::world_api::vector_force_frame_reflection(id);
        let vector_force_tuning = crate::world_api::vector_force_tuning_reflection(id);
        members.extend([
            declared(&vector_force_tuning, "ApplyAtCenterOfMass"),
            declared(&vector_force_force, "Force"),
            declared(&vector_force_frame, "RelativeTo"),
        ]);
    }
    if id == Torque {
        let torque_frame = crate::world_api::torque_frame_reflection(id);
        let torque_torque = crate::world_api::torque_torque_reflection(id);
        members.extend([
            declared(&torque_torque, "Torque"),
            declared(&torque_frame, "RelativeTo"),
        ]);
    }
    if id == LineForce {
        let line_force_tuning = crate::world_api::line_force_tuning_reflection(id);
        members.extend([
            declared(&line_force_tuning, "Magnitude"),
            declared(&line_force_tuning, "MaxForce"),
            declared(&line_force_tuning, "ApplyAtCenterOfMass"),
            declared(&line_force_tuning, "InverseSquareLaw"),
        ]);
    }
}
