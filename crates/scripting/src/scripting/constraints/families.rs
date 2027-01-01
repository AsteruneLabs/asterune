use mlua::UserDataFields;

use crate::scripting::instances::class_dispatch::for_class;
use crate::scripting::instances::tree::LuaTreeInstance;
use crate::scripting::view_members::astra_view;
use crate::world_api::{
    AlignOrientationMut, AlignOrientationRef, AlignPositionMut, AlignPositionRef,
    AngularVelocityMut, AngularVelocityRef, BallSocketConstraintMut, BallSocketConstraintRef,
    CylindricalConstraintMut, CylindricalConstraintRef, HingeConstraintMut, HingeConstraintRef,
    LineForceMut, LineForceRef, LinearVelocityMut, LinearVelocityRef, PrismaticConstraintMut,
    PrismaticConstraintRef, RodConstraintMut, RodConstraintRef, RopeConstraintMut,
    RopeConstraintRef, SpringConstraintMut, SpringConstraintRef, TorsionSpringConstraintMut,
    TorsionSpringConstraintRef, UniversalConstraintMut, UniversalConstraintRef, VectorForceMut,
    VectorForceRef,
};
use crate::world_api::{ConstraintMut, ConstraintRef, TorqueMut, TorqueRef};

pub(crate) fn add_constraint_tuning_fields<F: UserDataFields<LuaTreeInstance>>(fields: &mut F) {
    for_class("CylindricalConstraint", || {
        crate::world_api::cylindrical_constraint_tuning!(
            astra_view,
            fields,
            CylindricalConstraintRef<'_>,
            CylindricalConstraintMut<'_>
        );
    });
    for_class("HingeConstraint", || {
        crate::world_api::hinge_constraint_tuning!(
            astra_view,
            fields,
            HingeConstraintRef<'_>,
            HingeConstraintMut<'_>
        );
    });
    for_class("SpringConstraint", || {
        crate::world_api::spring_constraint_tuning!(
            astra_view,
            fields,
            SpringConstraintRef<'_>,
            SpringConstraintMut<'_>
        );
    });
    for_class("TorsionSpringConstraint", || {
        crate::world_api::torsion_spring_constraint_tuning!(
            astra_view,
            fields,
            TorsionSpringConstraintRef<'_>,
            TorsionSpringConstraintMut<'_>
        );
    });
    for_class("RodConstraint", || {
        crate::world_api::rod_constraint_tuning!(
            astra_view,
            fields,
            RodConstraintRef<'_>,
            RodConstraintMut<'_>
        );
    });
    for_class("RopeConstraint", || {
        crate::world_api::rope_constraint_tuning!(
            astra_view,
            fields,
            RopeConstraintRef<'_>,
            RopeConstraintMut<'_>
        );
    });
    for_class("LinearVelocity", || {
        crate::world_api::linear_velocity_tuning!(
            astra_view,
            fields,
            LinearVelocityRef<'_>,
            LinearVelocityMut<'_>
        );
    });
    for_class("PrismaticConstraint", || {
        crate::world_api::prismatic_constraint_tuning!(
            astra_view,
            fields,
            PrismaticConstraintRef<'_>,
            PrismaticConstraintMut<'_>
        );
    });
    for_class("LineForce", || {
        crate::world_api::line_force_tuning!(
            astra_view,
            fields,
            LineForceRef<'_>,
            LineForceMut<'_>
        );
    });
    for_class("UniversalConstraint", || {
        crate::world_api::universal_constraint_tuning!(
            astra_view,
            fields,
            UniversalConstraintRef<'_>,
            UniversalConstraintMut<'_>
        );
    });
    for_class("AlignOrientation", || {
        crate::world_api::align_orientation_tuning!(
            astra_view,
            fields,
            AlignOrientationRef<'_>,
            AlignOrientationMut<'_>
        );
    });
    for_class("AlignPosition", || {
        crate::world_api::align_position_tuning!(
            astra_view,
            fields,
            AlignPositionRef<'_>,
            AlignPositionMut<'_>
        );
    });
    for_class("AngularVelocity", || {
        crate::world_api::angular_velocity_tuning!(
            astra_view,
            fields,
            AngularVelocityRef<'_>,
            AngularVelocityMut<'_>
        );
    });
    for_class("BallSocketConstraint", || {
        crate::world_api::ball_socket_constraint_tuning!(
            astra_view,
            fields,
            BallSocketConstraintRef<'_>,
            BallSocketConstraintMut<'_>
        );
    });
    for_class("VectorForce", || {
        crate::world_api::vector_force_tuning!(
            astra_view,
            fields,
            VectorForceRef<'_>,
            VectorForceMut<'_>
        );
    });
    for_class("Constraint", || {
        crate::world_api::constraint_base!(
            astra_view,
            fields,
            ConstraintRef<'_>,
            ConstraintMut<'_>
        );
        crate::world_api::constraint_state!(
            astra_view,
            fields,
            ConstraintRef<'_>,
            ConstraintMut<'_>
        );
    });
    for_class("HingeConstraint", || {
        crate::world_api::hinge_constraint_actuator!(
            astra_view,
            fields,
            HingeConstraintRef<'_>,
            HingeConstraintMut<'_>
        );
        crate::world_api::hinge_constraint_reading!(
            astra_view,
            fields,
            HingeConstraintRef<'_>,
            HingeConstraintMut<'_>
        );
    });
    for_class("PrismaticConstraint", || {
        crate::world_api::prismatic_constraint_actuator!(
            astra_view,
            fields,
            PrismaticConstraintRef<'_>,
            PrismaticConstraintMut<'_>
        );
        crate::world_api::prismatic_constraint_reading!(
            astra_view,
            fields,
            PrismaticConstraintRef<'_>,
            PrismaticConstraintMut<'_>
        );
    });
    for_class("CylindricalConstraint", || {
        crate::world_api::cylindrical_constraint_actuator!(
            astra_view,
            fields,
            CylindricalConstraintRef<'_>,
            CylindricalConstraintMut<'_>
        );
        crate::world_api::cylindrical_constraint_rotation!(
            astra_view,
            fields,
            CylindricalConstraintRef<'_>,
            CylindricalConstraintMut<'_>
        );
        crate::world_api::cylindrical_constraint_reading!(
            astra_view,
            fields,
            CylindricalConstraintRef<'_>,
            CylindricalConstraintMut<'_>
        );
    });
    for_class("TorsionSpringConstraint", || {
        crate::world_api::torsion_spring_constraint_reading!(
            astra_view,
            fields,
            TorsionSpringConstraintRef<'_>,
            TorsionSpringConstraintMut<'_>
        );
    });
    for_class("RodConstraint", || {
        crate::world_api::rod_constraint_reading!(
            astra_view,
            fields,
            RodConstraintRef<'_>,
            RodConstraintMut<'_>
        );
    });
    for_class("RopeConstraint", || {
        crate::world_api::rope_constraint_reading!(
            astra_view,
            fields,
            RopeConstraintRef<'_>,
            RopeConstraintMut<'_>
        );
    });
    for_class("SpringConstraint", || {
        crate::world_api::spring_constraint_reading!(
            astra_view,
            fields,
            SpringConstraintRef<'_>,
            SpringConstraintMut<'_>
        );
    });
    for_class("VectorForce", || {
        crate::world_api::vector_force_frame!(
            astra_view,
            fields,
            VectorForceRef<'_>,
            VectorForceMut<'_>
        );
        crate::world_api::vector_force_force!(
            astra_view,
            fields,
            VectorForceRef<'_>,
            VectorForceMut<'_>
        );
    });
    for_class("Torque", || {
        crate::world_api::torque_frame!(astra_view, fields, TorqueRef<'_>, TorqueMut<'_>);
        crate::world_api::torque_torque!(astra_view, fields, TorqueRef<'_>, TorqueMut<'_>);
    });
    for_class("LinearVelocity", || {
        crate::world_api::linear_velocity_frame!(
            astra_view,
            fields,
            LinearVelocityRef<'_>,
            LinearVelocityMut<'_>
        );
        crate::world_api::linear_velocity_goal!(
            astra_view,
            fields,
            LinearVelocityRef<'_>,
            LinearVelocityMut<'_>
        );
    });
    for_class("AngularVelocity", || {
        crate::world_api::angular_velocity_frame!(
            astra_view,
            fields,
            AngularVelocityRef<'_>,
            AngularVelocityMut<'_>
        );
        crate::world_api::angular_velocity_goal!(
            astra_view,
            fields,
            AngularVelocityRef<'_>,
            AngularVelocityMut<'_>
        );
    });
    for_class("AlignPosition", || {
        crate::world_api::align_position_goal!(
            astra_view,
            fields,
            AlignPositionRef<'_>,
            AlignPositionMut<'_>
        );
    });
    for_class("AlignOrientation", || {
        crate::world_api::align_orientation_goal!(
            astra_view,
            fields,
            AlignOrientationRef<'_>,
            AlignOrientationMut<'_>
        );
    });
}
