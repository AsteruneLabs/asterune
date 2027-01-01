use super::{Handle, WorldEdit, WorldError, WorldRead};
use crate::instance::{
    ClassId, ConstraintBody, ConstraintComponent, InstanceComponent, InstanceId,
};
use crate::world::World;

fn wrong(world: &World, id: InstanceId, class: &'static str) -> WorldError {
    super::component_view::wrong(world, id, class)
}

macro_rules! constraint_view {
    ($read:ident, $write:ident, $class:ident) => {
        #[derive(Clone, Copy)]
        pub struct $read<'w> {
            component: &'w ConstraintComponent,
            #[allow(dead_code)]
            world: &'w World,
            #[allow(dead_code)]
            id: InstanceId,
        }

        impl<'w> $read<'w> {
            #[doc(hidden)]
            pub fn of(world: &'w World, id: InstanceId) -> Result<Self, WorldError> {
                match world.node(id) {
                    Some(node) if node.class == ClassId::$class => match &node.component {
                        InstanceComponent::Constraint(component) => Ok(Self {
                            component,
                            world,
                            id,
                        }),
                        _ => Err(wrong(world, id, stringify!($class))),
                    },
                    _ => Err(wrong(world, id, stringify!($class))),
                }
            }
        }

        pub struct $write<'w> {
            world: &'w mut World,
            id: InstanceId,
        }

        impl<'w> $write<'w> {
            #[doc(hidden)]
            pub fn unchecked(world: &'w mut World, id: InstanceId) -> Self {
                Self { world, id }
            }

            pub fn get(&self) -> Result<$read<'_>, WorldError> {
                $read::of(self.world, self.id)
            }

            fn edit(
                &mut self,
                member: &'static str,
                change: impl FnOnce(&mut ConstraintBody) -> bool,
            ) -> Result<(), WorldError> {
                $read::of(self.world, self.id)?;
                let id = self.id;
                let Some(node) = self.world.node_mut(id) else {
                    return Err(wrong(self.world, id, stringify!($class)));
                };
                let InstanceComponent::Constraint(component) = &mut node.component else {
                    return Err(wrong(self.world, id, stringify!($class)));
                };
                if !change(&mut component.body) {
                    return Err(wrong(self.world, id, stringify!($class)));
                }
                self.world.instances_mut().notify_changed(id, member);
                Ok(())
            }
        }
    };
}

constraint_view!(
    CylindricalConstraintRef,
    CylindricalConstraintMut,
    CylindricalConstraint
);
impl CylindricalConstraintRef<'_> {
    pub fn angular_lower_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { angular_limits, .. } => angular_limits.lower,
            _ => 0.0,
        }
    }

    pub fn angular_restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { angular_limits, .. } => angular_limits.restitution,
            _ => 0.0,
        }
    }

    pub fn angular_speed(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => angular_actuator.speed,
            _ => 0.0,
        }
    }

    pub fn angular_upper_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { angular_limits, .. } => angular_limits.upper,
            _ => 0.0,
        }
    }

    pub fn angular_velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => angular_actuator.velocity,
            _ => 0.0,
        }
    }

    pub fn inclination_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                inclination_angle, ..
            } => *inclination_angle,
            _ => 0.0,
        }
    }

    pub fn linear_responsiveness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.linear_responsiveness
            }
            _ => 0.0,
        }
    }

    pub fn lower_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_limits, .. } => slide_limits.lower,
            _ => 0.0,
        }
    }

    pub fn motor_max_acceleration(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => slide_actuator.max_acceleration,
            _ => 0.0,
        }
    }

    pub fn motor_max_angular_acceleration(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => angular_actuator.max_acceleration,
            _ => 0.0,
        }
    }

    pub fn motor_max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => slide_actuator.max_force,
            _ => 0.0,
        }
    }

    pub fn motor_max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => angular_actuator.max_force,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_limits, .. } => slide_limits.restitution,
            _ => 0.0,
        }
    }

    pub fn servo_max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => slide_actuator.servo_max_force,
            _ => 0.0,
        }
    }

    pub fn servo_max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => angular_actuator.servo_max_force,
            _ => 0.0,
        }
    }

    pub fn size(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { size, .. } => *size,
            _ => 0.0,
        }
    }

    pub fn speed(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => slide_actuator.speed,
            _ => 0.0,
        }
    }

    pub fn target_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => angular_actuator.target,
            _ => 0.0,
        }
    }

    pub fn target_position(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => slide_actuator.target,
            _ => 0.0,
        }
    }

    pub fn upper_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_limits, .. } => slide_limits.upper,
            _ => 0.0,
        }
    }

    pub fn velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => slide_actuator.velocity,
            _ => 0.0,
        }
    }

    pub fn angular_limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Cylindrical { angular_limits, .. } => angular_limits.enabled,
            _ => false,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Cylindrical { slide_limits, .. } => slide_limits.enabled,
            _ => false,
        }
    }

    pub fn world_limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                world_limits_enabled,
                ..
            } => *world_limits_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "CylindricalConstraint", family = "cylindrical_constraint.tuning", read = CylindricalConstraintRef)]
impl CylindricalConstraintMut<'_> {
    /// Lower angle limit in degrees.
    #[api(
        property = "AngularLowerLimit", get = angular_lower_limit, replicate, changed,
        reflect = property("AngularLowerLimit", Variant::Float(-45.0))
    )]
    pub fn set_angular_lower_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularLowerLimit", |body| match body {
            ConstraintBody::Cylindrical { angular_limits, .. } => {
                angular_limits.lower = value;
                true
            }
            _ => false,
        })
    }

    /// Angular restitution from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "AngularRestitution", get = angular_restitution, replicate, changed,
        reflect = property("AngularRestitution", Variant::Float(0.0))
    )]
    pub fn set_angular_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularRestitution", |body| match body {
            ConstraintBody::Cylindrical { angular_limits, .. } => {
                angular_limits.restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Servo angular speed in radians per second.
    #[api(
        property = "AngularSpeed", get = angular_speed, replicate, changed,
        reflect = property("AngularSpeed", Variant::Float(0.0))
    )]
    pub fn set_angular_speed(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularSpeed", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.speed = value;
                true
            }
            _ => false,
        })
    }

    /// Upper angle limit in degrees.
    #[api(
        property = "AngularUpperLimit", get = angular_upper_limit, replicate, changed,
        reflect = property("AngularUpperLimit", Variant::Float(45.0))
    )]
    pub fn set_angular_upper_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularUpperLimit", |body| match body {
            ConstraintBody::Cylindrical { angular_limits, .. } => {
                angular_limits.upper = value;
                true
            }
            _ => false,
        })
    }

    /// Target motor velocity in radians per second.
    #[api(
        property = "AngularVelocity", get = angular_velocity, replicate, changed,
        reflect = property("AngularVelocity", Variant::Float(0.0))
    )]
    pub fn set_angular_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularVelocity", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Angle between the rotation and sliding axes in degrees.
    #[api(
        property = "InclinationAngle", get = inclination_angle, replicate, changed,
        reflect = property("InclinationAngle", Variant::Float(0.0))
    )]
    pub fn set_inclination_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("InclinationAngle", |body| match body {
            ConstraintBody::Cylindrical {
                inclination_angle, ..
            } => {
                *inclination_angle = value;
                true
            }
            _ => false,
        })
    }

    /// Servo response rate when approaching the target position.
    #[api(
        property = "LinearResponsiveness", get = linear_responsiveness, replicate, changed,
        reflect = property("LinearResponsiveness", Variant::Float(45.0))
    )]
    pub fn set_linear_responsiveness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LinearResponsiveness", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.linear_responsiveness = value;
                true
            }
            _ => false,
        })
    }

    /// Lower travel limit along the axis in metres.
    #[api(
        property = "LowerLimit", get = lower_limit, replicate, changed,
        reflect = property("LowerLimit", Variant::Float(-1.5))
    )]
    pub fn set_lower_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LowerLimit", |body| match body {
            ConstraintBody::Cylindrical { slide_limits, .. } => {
                slide_limits.lower = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor acceleration.
    #[api(
        property = "MotorMaxAcceleration", get = motor_max_acceleration, replicate, changed,
        reflect = property("MotorMaxAcceleration", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_acceleration(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxAcceleration", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.max_acceleration = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum angular motor acceleration in radians per second squared.
    #[api(
        property = "MotorMaxAngularAcceleration", get = motor_max_angular_acceleration, replicate, changed,
        reflect = property("MotorMaxAngularAcceleration", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_angular_acceleration(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxAngularAcceleration", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.max_acceleration = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor force in newtons.
    #[api(
        property = "MotorMaxForce", get = motor_max_force, replicate, changed,
        reflect = property("MotorMaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxForce", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor torque in newton metres.
    #[api(
        property = "MotorMaxTorque", get = motor_max_torque, replicate, changed,
        reflect = property("MotorMaxTorque", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxTorque", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::Cylindrical { slide_limits, .. } => {
                slide_limits.restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum servo force in newtons.
    #[api(
        property = "ServoMaxForce", get = servo_max_force, replicate, changed,
        reflect = property("ServoMaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_servo_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("ServoMaxForce", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.servo_max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum servo torque in newton metres.
    #[api(
        property = "ServoMaxTorque", get = servo_max_torque, replicate, changed,
        reflect = property("ServoMaxTorque", Variant::Float(f64::INFINITY))
    )]
    pub fn set_servo_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("ServoMaxTorque", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.servo_max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Display size in metres.
    #[api(
        property = "Size", get = size, replicate, changed,
        reflect = property("Size", Variant::Float(0.25))
    )]
    pub fn set_size(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Size", |body| match body {
            ConstraintBody::Cylindrical { size, .. } => {
                *size = value;
                true
            }
            _ => false,
        })
    }

    /// Servo speed along the axis in metres per second.
    #[api(
        property = "Speed", get = speed, replicate, changed,
        reflect = property("Speed", Variant::Float(0.0))
    )]
    pub fn set_speed(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Speed", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.speed = value;
                true
            }
            _ => false,
        })
    }

    /// Target servo angle in degrees.
    #[api(
        property = "TargetAngle", get = target_angle, replicate, changed,
        reflect = property("TargetAngle", Variant::Float(0.0))
    )]
    pub fn set_target_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("TargetAngle", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.target = value;
                true
            }
            _ => false,
        })
    }

    /// Servo target position along the axis in metres.
    #[api(
        property = "TargetPosition", get = target_position, replicate, changed,
        reflect = property("TargetPosition", Variant::Float(0.0))
    )]
    pub fn set_target_position(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("TargetPosition", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.target = value;
                true
            }
            _ => false,
        })
    }

    /// Upper travel limit along the axis in metres.
    #[api(
        property = "UpperLimit", get = upper_limit, replicate, changed,
        reflect = property("UpperLimit", Variant::Float(1.5))
    )]
    pub fn set_upper_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("UpperLimit", |body| match body {
            ConstraintBody::Cylindrical { slide_limits, .. } => {
                slide_limits.upper = value;
                true
            }
            _ => false,
        })
    }

    /// Motor speed along the axis in metres per second.
    #[api(
        property = "Velocity", get = velocity, replicate, changed,
        reflect = property("Velocity", Variant::Float(0.0))
    )]
    pub fn set_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Velocity", |body| match body {
            ConstraintBody::Cylindrical { slide_actuator, .. } => {
                slide_actuator.velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts rotation to the angular limits.
    #[api(
        property = "AngularLimitsEnabled", get = angular_limits_enabled, replicate, changed,
        reflect = property("AngularLimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_angular_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("AngularLimitsEnabled", |body| match body {
            ConstraintBody::Cylindrical { angular_limits, .. } => {
                angular_limits.enabled = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::Cylindrical { slide_limits, .. } => {
                slide_limits.enabled = value;
                true
            }
            _ => false,
        })
    }

    /// Measures limits in world coordinates instead of relative to the attachments.
    #[api(
        property = "WorldLimitsEnabled", get = world_limits_enabled, replicate, changed,
        reflect = property("WorldLimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_world_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("WorldLimitsEnabled", |body| match body {
            ConstraintBody::Cylindrical {
                world_limits_enabled,
                ..
            } => {
                *world_limits_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(HingeConstraintRef, HingeConstraintMut, HingeConstraint);
impl HingeConstraintRef<'_> {
    pub fn angular_speed(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { actuator, .. } => actuator.speed,
            _ => 0.0,
        }
    }

    pub fn angular_velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { actuator, .. } => actuator.velocity,
            _ => 0.0,
        }
    }

    pub fn lower_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { limits, .. } => limits.lower,
            _ => 0.0,
        }
    }

    pub fn motor_max_acceleration(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { actuator, .. } => actuator.max_acceleration,
            _ => 0.0,
        }
    }

    pub fn motor_max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { actuator, .. } => actuator.max_force,
            _ => 0.0,
        }
    }

    pub fn radius(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { radius, .. } => *radius,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { limits, .. } => limits.restitution,
            _ => 0.0,
        }
    }

    pub fn servo_max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { actuator, .. } => actuator.servo_max_force,
            _ => 0.0,
        }
    }

    pub fn target_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { actuator, .. } => actuator.target,
            _ => 0.0,
        }
    }

    pub fn upper_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Hinge { limits, .. } => limits.upper,
            _ => 0.0,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Hinge { limits, .. } => limits.enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "HingeConstraint", family = "hinge_constraint.tuning", read = HingeConstraintRef)]
impl HingeConstraintMut<'_> {
    /// Servo angular speed in radians per second.
    #[api(
        property = "AngularSpeed", get = angular_speed, replicate, changed,
        reflect = property("AngularSpeed", Variant::Float(0.0))
    )]
    pub fn set_angular_speed(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularSpeed", |body| match body {
            ConstraintBody::Hinge { actuator, .. } => {
                actuator.speed = value;
                true
            }
            _ => false,
        })
    }

    /// Target motor velocity in radians per second.
    #[api(
        property = "AngularVelocity", get = angular_velocity, replicate, changed,
        reflect = property("AngularVelocity", Variant::Float(0.0))
    )]
    pub fn set_angular_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("AngularVelocity", |body| match body {
            ConstraintBody::Hinge { actuator, .. } => {
                actuator.velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Lower angle limit in degrees.
    #[api(
        property = "LowerLimit", get = lower_limit, replicate, changed,
        reflect = property("LowerLimit", Variant::Float(-45.0))
    )]
    pub fn set_lower_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LowerLimit", |body| match body {
            ConstraintBody::Hinge { limits, .. } => {
                limits.lower = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor acceleration.
    #[api(
        property = "MotorMaxAcceleration", get = motor_max_acceleration, replicate, changed,
        reflect = property("MotorMaxAcceleration", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_acceleration(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxAcceleration", |body| match body {
            ConstraintBody::Hinge { actuator, .. } => {
                actuator.max_acceleration = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor torque in newton metres.
    #[api(
        property = "MotorMaxTorque", get = motor_max_torque, replicate, changed,
        reflect = property("MotorMaxTorque", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxTorque", |body| match body {
            ConstraintBody::Hinge { actuator, .. } => {
                actuator.max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Display radius in metres.
    #[api(
        property = "Radius", get = radius, replicate, changed,
        reflect = property("Radius", Variant::Float(0.042))
    )]
    pub fn set_radius(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Radius", |body| match body {
            ConstraintBody::Hinge { radius, .. } => {
                *radius = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::Hinge { limits, .. } => {
                limits.restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum servo torque in newton metres.
    #[api(
        property = "ServoMaxTorque", get = servo_max_torque, replicate, changed,
        reflect = property("ServoMaxTorque", Variant::Float(f64::INFINITY))
    )]
    pub fn set_servo_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("ServoMaxTorque", |body| match body {
            ConstraintBody::Hinge { actuator, .. } => {
                actuator.servo_max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Target servo angle in degrees.
    #[api(
        property = "TargetAngle", get = target_angle, replicate, changed,
        reflect = property("TargetAngle", Variant::Float(0.0))
    )]
    pub fn set_target_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("TargetAngle", |body| match body {
            ConstraintBody::Hinge { actuator, .. } => {
                actuator.target = value;
                true
            }
            _ => false,
        })
    }

    /// Upper angle limit in degrees.
    #[api(
        property = "UpperLimit", get = upper_limit, replicate, changed,
        reflect = property("UpperLimit", Variant::Float(45.0))
    )]
    pub fn set_upper_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("UpperLimit", |body| match body {
            ConstraintBody::Hinge { limits, .. } => {
                limits.upper = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::Hinge { limits, .. } => {
                limits.enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(SpringConstraintRef, SpringConstraintMut, SpringConstraint);
impl SpringConstraintRef<'_> {
    pub fn coils(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { coils, .. } => *coils,
            _ => 0.0,
        }
    }

    pub fn damping(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { damping, .. } => *damping,
            _ => 0.0,
        }
    }

    pub fn free_length(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { free_length, .. } => *free_length,
            _ => 0.0,
        }
    }

    pub fn max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { max_force, .. } => *max_force,
            _ => 0.0,
        }
    }

    pub fn max_length(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { max_length, .. } => *max_length,
            _ => 0.0,
        }
    }

    pub fn min_length(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { min_length, .. } => *min_length,
            _ => 0.0,
        }
    }

    pub fn radius(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { radius, .. } => *radius,
            _ => 0.0,
        }
    }

    pub fn stiffness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { stiffness, .. } => *stiffness,
            _ => 0.0,
        }
    }

    pub fn thickness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Spring { thickness, .. } => *thickness,
            _ => 0.0,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Spring { limits_enabled, .. } => *limits_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "SpringConstraint", family = "spring_constraint.tuning", read = SpringConstraintRef)]
impl SpringConstraintMut<'_> {
    /// Number of visible spring coils.
    #[api(
        property = "Coils", get = coils, replicate, changed,
        reflect = property("Coils", Variant::Float(3.0))
    )]
    pub fn set_coils(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Coils", |body| match body {
            ConstraintBody::Spring { coils, .. } => {
                *coils = value;
                true
            }
            _ => false,
        })
    }

    /// Damping that resists spring oscillation.
    #[api(
        property = "Damping", get = damping, replicate, changed,
        reflect = property("Damping", Variant::Float(21.952))
    )]
    pub fn set_damping(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Damping", |body| match body {
            ConstraintBody::Spring { damping, .. } => {
                *damping = value;
                true
            }
            _ => false,
        })
    }

    /// Rest length in metres. The spring exerts no restoring force at this length.
    #[api(
        property = "FreeLength", get = free_length, replicate, changed,
        reflect = property("FreeLength", Variant::Float(0.5))
    )]
    pub fn set_free_length(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("FreeLength", |body| match body {
            ConstraintBody::Spring { free_length, .. } => {
                *free_length = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum force in newtons.
    #[api(
        property = "MaxForce", get = max_force, replicate, changed,
        reflect = property("MaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxForce", |body| match body {
            ConstraintBody::Spring { max_force, .. } => {
                *max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum extended spring length in metres.
    #[api(
        property = "MaxLength", get = max_length, replicate, changed,
        reflect = property("MaxLength", Variant::Float(3.0))
    )]
    pub fn set_max_length(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxLength", |body| match body {
            ConstraintBody::Spring { max_length, .. } => {
                *max_length = value;
                true
            }
            _ => false,
        })
    }

    /// Minimum compressed spring length in metres.
    #[api(
        property = "MinLength", get = min_length, replicate, changed,
        reflect = property("MinLength", Variant::Float(0.0))
    )]
    pub fn set_min_length(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MinLength", |body| match body {
            ConstraintBody::Spring { min_length, .. } => {
                *min_length = value;
                true
            }
            _ => false,
        })
    }

    /// Display radius in metres.
    #[api(
        property = "Radius", get = radius, replicate, changed,
        reflect = property("Radius", Variant::Float(0.056))
    )]
    pub fn set_radius(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Radius", |body| match body {
            ConstraintBody::Spring { radius, .. } => {
                *radius = value;
                true
            }
            _ => false,
        })
    }

    /// Spring stiffness.
    #[api(
        property = "Stiffness", get = stiffness, replicate, changed,
        reflect = property("Stiffness", Variant::Float(200.0))
    )]
    pub fn set_stiffness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Stiffness", |body| match body {
            ConstraintBody::Spring { stiffness, .. } => {
                *stiffness = value;
                true
            }
            _ => false,
        })
    }

    /// Display thickness in metres.
    #[api(
        property = "Thickness", get = thickness, replicate, changed,
        reflect = property("Thickness", Variant::Float(0.028))
    )]
    pub fn set_thickness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Thickness", |body| match body {
            ConstraintBody::Spring { thickness, .. } => {
                *thickness = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::Spring { limits_enabled, .. } => {
                *limits_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(
    TorsionSpringConstraintRef,
    TorsionSpringConstraintMut,
    TorsionSpringConstraint
);
impl TorsionSpringConstraintRef<'_> {
    pub fn coils(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring { coils, .. } => *coils,
            _ => 0.0,
        }
    }

    pub fn damping(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring { damping, .. } => *damping,
            _ => 0.0,
        }
    }

    pub fn max_angular_acceleration(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring {
                max_angular_acceleration,
                ..
            } => *max_angular_acceleration,
            _ => 0.0,
        }
    }

    pub fn max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring { max_torque, .. } => *max_torque,
            _ => 0.0,
        }
    }

    pub fn radius(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring { radius, .. } => *radius,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring { restitution, .. } => *restitution,
            _ => 0.0,
        }
    }

    pub fn stiffness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::TorsionSpring { stiffness, .. } => *stiffness,
            _ => 0.0,
        }
    }
}

#[asterune_macros::api(class = "TorsionSpringConstraint", family = "torsion_spring_constraint.tuning", read = TorsionSpringConstraintRef)]
impl TorsionSpringConstraintMut<'_> {
    /// Number of visible spring coils.
    #[api(
        property = "Coils", get = coils, replicate, changed,
        reflect = property("Coils", Variant::Float(4.0))
    )]
    pub fn set_coils(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Coils", |body| match body {
            ConstraintBody::TorsionSpring { coils, .. } => {
                *coils = value;
                true
            }
            _ => false,
        })
    }

    /// Damping that resists spring oscillation.
    #[api(
        property = "Damping", get = damping, replicate, changed,
        reflect = property("Damping", Variant::Float(86.05))
    )]
    pub fn set_damping(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Damping", |body| match body {
            ConstraintBody::TorsionSpring { damping, .. } => {
                *damping = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum angular acceleration in radians per second squared.
    #[api(
        property = "MaxAngularAcceleration", get = max_angular_acceleration, replicate, changed,
        reflect = property("MaxAngularAcceleration", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_angular_acceleration(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxAngularAcceleration", |body| match body {
            ConstraintBody::TorsionSpring {
                max_angular_acceleration,
                ..
            } => {
                *max_angular_acceleration = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum torque in newton metres.
    #[api(
        property = "MaxTorque", get = max_torque, replicate, changed,
        reflect = property("MaxTorque", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxTorque", |body| match body {
            ConstraintBody::TorsionSpring { max_torque, .. } => {
                *max_torque = value;
                true
            }
            _ => false,
        })
    }

    /// Display radius in metres.
    #[api(
        property = "Radius", get = radius, replicate, changed,
        reflect = property("Radius", Variant::Float(0.056))
    )]
    pub fn set_radius(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Radius", |body| match body {
            ConstraintBody::TorsionSpring { radius, .. } => {
                *radius = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::TorsionSpring { restitution, .. } => {
                *restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Spring stiffness.
    #[api(
        property = "Stiffness", get = stiffness, replicate, changed,
        reflect = property("Stiffness", Variant::Float(344.2))
    )]
    pub fn set_stiffness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Stiffness", |body| match body {
            ConstraintBody::TorsionSpring { stiffness, .. } => {
                *stiffness = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(RodConstraintRef, RodConstraintMut, RodConstraint);
impl RodConstraintRef<'_> {
    pub fn length(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rod { length, .. } => *length,
            _ => 0.0,
        }
    }

    pub fn limit_angle0(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rod { limit_angle_0, .. } => *limit_angle_0,
            _ => 0.0,
        }
    }

    pub fn limit_angle1(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rod { limit_angle_1, .. } => *limit_angle_1,
            _ => 0.0,
        }
    }

    pub fn thickness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rod { thickness, .. } => *thickness,
            _ => 0.0,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Rod { limits_enabled, .. } => *limits_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "RodConstraint", family = "rod_constraint.tuning", read = RodConstraintRef)]
impl RodConstraintMut<'_> {
    /// Distance maintained between attachments in metres.
    #[api(
        property = "Length", get = length, replicate, changed,
        reflect = property("Length", Variant::Float(1.5))
    )]
    pub fn set_length(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Length", |body| match body {
            ConstraintBody::Rod { length, .. } => {
                *length = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum swing from Attachment0's axis in degrees.
    #[api(
        property = "LimitAngle0", get = limit_angle0, replicate, changed,
        reflect = property("LimitAngle0", Variant::Float(0.0))
    )]
    pub fn set_limit_angle0(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LimitAngle0", |body| match body {
            ConstraintBody::Rod { limit_angle_0, .. } => {
                *limit_angle_0 = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum swing from Attachment1's axis in degrees.
    #[api(
        property = "LimitAngle1", get = limit_angle1, replicate, changed,
        reflect = property("LimitAngle1", Variant::Float(0.0))
    )]
    pub fn set_limit_angle1(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LimitAngle1", |body| match body {
            ConstraintBody::Rod { limit_angle_1, .. } => {
                *limit_angle_1 = value;
                true
            }
            _ => false,
        })
    }

    /// Display thickness in metres.
    #[api(
        property = "Thickness", get = thickness, replicate, changed,
        reflect = property("Thickness", Variant::Float(0.042))
    )]
    pub fn set_thickness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Thickness", |body| match body {
            ConstraintBody::Rod { thickness, .. } => {
                *thickness = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::Rod { limits_enabled, .. } => {
                *limits_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(RopeConstraintRef, RopeConstraintMut, RopeConstraint);
impl RopeConstraintRef<'_> {
    pub fn length(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rope { length, .. } => *length,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rope { restitution, .. } => *restitution,
            _ => 0.0,
        }
    }

    pub fn thickness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rope { thickness, .. } => *thickness,
            _ => 0.0,
        }
    }

    pub fn winch_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rope { winch_force, .. } => *winch_force,
            _ => 0.0,
        }
    }

    pub fn winch_speed(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rope { winch_speed, .. } => *winch_speed,
            _ => 0.0,
        }
    }

    pub fn winch_target(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Rope { winch_target, .. } => *winch_target,
            _ => 0.0,
        }
    }

    pub fn winch_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Rope { winch_enabled, .. } => *winch_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "RopeConstraint", family = "rope_constraint.tuning", read = RopeConstraintRef)]
impl RopeConstraintMut<'_> {
    /// Distance maintained between attachments in metres.
    #[api(
        property = "Length", get = length, replicate, changed,
        reflect = property("Length", Variant::Float(1.5))
    )]
    pub fn set_length(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Length", |body| match body {
            ConstraintBody::Rope { length, .. } => {
                *length = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::Rope { restitution, .. } => {
                *restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Display thickness in metres.
    #[api(
        property = "Thickness", get = thickness, replicate, changed,
        reflect = property("Thickness", Variant::Float(0.014))
    )]
    pub fn set_thickness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Thickness", |body| match body {
            ConstraintBody::Rope { thickness, .. } => {
                *thickness = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum winch force in newtons.
    #[api(
        property = "WinchForce", get = winch_force, replicate, changed,
        reflect = property("WinchForce", Variant::Float(0.0))
    )]
    pub fn set_winch_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("WinchForce", |body| match body {
            ConstraintBody::Rope { winch_force, .. } => {
                *winch_force = value;
                true
            }
            _ => false,
        })
    }

    /// Winch speed in metres per second.
    #[api(
        property = "WinchSpeed", get = winch_speed, replicate, changed,
        reflect = property("WinchSpeed", Variant::Float(0.0))
    )]
    pub fn set_winch_speed(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("WinchSpeed", |body| match body {
            ConstraintBody::Rope { winch_speed, .. } => {
                *winch_speed = value;
                true
            }
            _ => false,
        })
    }

    /// Target rope length in metres.
    #[api(
        property = "WinchTarget", get = winch_target, replicate, changed,
        reflect = property("WinchTarget", Variant::Float(0.0))
    )]
    pub fn set_winch_target(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("WinchTarget", |body| match body {
            ConstraintBody::Rope { winch_target, .. } => {
                *winch_target = value;
                true
            }
            _ => false,
        })
    }

    /// Drives the rope toward the target length.
    #[api(
        property = "WinchEnabled", get = winch_enabled, replicate, changed,
        reflect = property("WinchEnabled", Variant::Bool(false))
    )]
    pub fn set_winch_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("WinchEnabled", |body| match body {
            ConstraintBody::Rope { winch_enabled, .. } => {
                *winch_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(LinearVelocityRef, LinearVelocityMut, LinearVelocity);
impl LinearVelocityRef<'_> {
    pub fn line_velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::LinearVelocity { line_velocity, .. } => *line_velocity,
            _ => 0.0,
        }
    }

    pub fn max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::LinearVelocity { max_force, .. } => *max_force,
            _ => 0.0,
        }
    }
}

#[asterune_macros::api(class = "LinearVelocity", family = "linear_velocity.tuning", read = LinearVelocityRef)]
impl LinearVelocityMut<'_> {
    /// Target speed along the line in metres per second.
    #[api(
        property = "LineVelocity", get = line_velocity, replicate, changed,
        reflect = property("LineVelocity", Variant::Float(0.0))
    )]
    pub fn set_line_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LineVelocity", |body| match body {
            ConstraintBody::LinearVelocity { line_velocity, .. } => {
                *line_velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum force in newtons.
    #[api(
        property = "MaxForce", get = max_force, replicate, changed,
        reflect = property("MaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxForce", |body| match body {
            ConstraintBody::LinearVelocity { max_force, .. } => {
                *max_force = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(
    PrismaticConstraintRef,
    PrismaticConstraintMut,
    PrismaticConstraint
);
impl PrismaticConstraintRef<'_> {
    pub fn linear_responsiveness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.linear_responsiveness,
            _ => 0.0,
        }
    }

    pub fn lower_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { limits, .. } => limits.lower,
            _ => 0.0,
        }
    }

    pub fn motor_max_acceleration(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.max_acceleration,
            _ => 0.0,
        }
    }

    pub fn motor_max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.max_force,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { limits, .. } => limits.restitution,
            _ => 0.0,
        }
    }

    pub fn servo_max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.servo_max_force,
            _ => 0.0,
        }
    }

    pub fn size(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { size, .. } => *size,
            _ => 0.0,
        }
    }

    pub fn speed(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.speed,
            _ => 0.0,
        }
    }

    pub fn target_position(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.target,
            _ => 0.0,
        }
    }

    pub fn upper_limit(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { limits, .. } => limits.upper,
            _ => 0.0,
        }
    }

    pub fn velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Prismatic { actuator, .. } => actuator.velocity,
            _ => 0.0,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Prismatic { limits, .. } => limits.enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "PrismaticConstraint", family = "prismatic_constraint.tuning", read = PrismaticConstraintRef)]
impl PrismaticConstraintMut<'_> {
    /// Servo response rate when approaching the target position.
    #[api(
        property = "LinearResponsiveness", get = linear_responsiveness, replicate, changed,
        reflect = property("LinearResponsiveness", Variant::Float(45.0))
    )]
    pub fn set_linear_responsiveness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LinearResponsiveness", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.linear_responsiveness = value;
                true
            }
            _ => false,
        })
    }

    /// Lower travel limit along the axis in metres.
    #[api(
        property = "LowerLimit", get = lower_limit, replicate, changed,
        reflect = property("LowerLimit", Variant::Float(-1.5))
    )]
    pub fn set_lower_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("LowerLimit", |body| match body {
            ConstraintBody::Prismatic { limits, .. } => {
                limits.lower = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor acceleration.
    #[api(
        property = "MotorMaxAcceleration", get = motor_max_acceleration, replicate, changed,
        reflect = property("MotorMaxAcceleration", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_acceleration(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxAcceleration", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.max_acceleration = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum motor force in newtons.
    #[api(
        property = "MotorMaxForce", get = motor_max_force, replicate, changed,
        reflect = property("MotorMaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_motor_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MotorMaxForce", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::Prismatic { limits, .. } => {
                limits.restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum servo force in newtons.
    #[api(
        property = "ServoMaxForce", get = servo_max_force, replicate, changed,
        reflect = property("ServoMaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_servo_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("ServoMaxForce", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.servo_max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Display size in metres.
    #[api(
        property = "Size", get = size, replicate, changed,
        reflect = property("Size", Variant::Float(0.25))
    )]
    pub fn set_size(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Size", |body| match body {
            ConstraintBody::Prismatic { size, .. } => {
                *size = value;
                true
            }
            _ => false,
        })
    }

    /// Servo speed along the axis in metres per second.
    #[api(
        property = "Speed", get = speed, replicate, changed,
        reflect = property("Speed", Variant::Float(0.0))
    )]
    pub fn set_speed(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Speed", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.speed = value;
                true
            }
            _ => false,
        })
    }

    /// Servo target position along the axis in metres.
    #[api(
        property = "TargetPosition", get = target_position, replicate, changed,
        reflect = property("TargetPosition", Variant::Float(0.0))
    )]
    pub fn set_target_position(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("TargetPosition", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.target = value;
                true
            }
            _ => false,
        })
    }

    /// Upper travel limit along the axis in metres.
    #[api(
        property = "UpperLimit", get = upper_limit, replicate, changed,
        reflect = property("UpperLimit", Variant::Float(1.5))
    )]
    pub fn set_upper_limit(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("UpperLimit", |body| match body {
            ConstraintBody::Prismatic { limits, .. } => {
                limits.upper = value;
                true
            }
            _ => false,
        })
    }

    /// Motor speed along the axis in metres per second.
    #[api(
        property = "Velocity", get = velocity, replicate, changed,
        reflect = property("Velocity", Variant::Float(0.0))
    )]
    pub fn set_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Velocity", |body| match body {
            ConstraintBody::Prismatic { actuator, .. } => {
                actuator.velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::Prismatic { limits, .. } => {
                limits.enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(LineForceRef, LineForceMut, LineForce);
impl LineForceRef<'_> {
    pub fn magnitude(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::LineForce { magnitude, .. } => *magnitude,
            _ => 0.0,
        }
    }

    pub fn max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::LineForce { max_force, .. } => *max_force,
            _ => 0.0,
        }
    }

    pub fn apply_at_center_of_mass(&self) -> bool {
        match &self.component.body {
            ConstraintBody::LineForce {
                apply_at_center_of_mass,
                ..
            } => *apply_at_center_of_mass,
            _ => false,
        }
    }

    pub fn inverse_square_law(&self) -> bool {
        match &self.component.body {
            ConstraintBody::LineForce {
                inverse_square_law, ..
            } => *inverse_square_law,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "LineForce", family = "line_force.tuning", read = LineForceRef)]
impl LineForceMut<'_> {
    /// Force magnitude in newtons.
    #[api(
        property = "Magnitude", get = magnitude, replicate, changed,
        reflect = property("Magnitude", Variant::Float(0.0))
    )]
    pub fn set_magnitude(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Magnitude", |body| match body {
            ConstraintBody::LineForce { magnitude, .. } => {
                *magnitude = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum force in newtons.
    #[api(
        property = "MaxForce", get = max_force, replicate, changed,
        reflect = property("MaxForce", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxForce", |body| match body {
            ConstraintBody::LineForce { max_force, .. } => {
                *max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Applies force at the assembly's centre of mass instead of the attachment.
    #[api(
        property = "ApplyAtCenterOfMass", get = apply_at_center_of_mass, replicate, changed,
        reflect = property("ApplyAtCenterOfMass", Variant::Bool(false))
    )]
    pub fn set_apply_at_center_of_mass(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("ApplyAtCenterOfMass", |body| match body {
            ConstraintBody::LineForce {
                apply_at_center_of_mass,
                ..
            } => {
                *apply_at_center_of_mass = value;
                true
            }
            _ => false,
        })
    }

    /// Reduces force in proportion to the inverse square of the distance between attachments.
    #[api(
        property = "InverseSquareLaw", get = inverse_square_law, replicate, changed,
        reflect = property("InverseSquareLaw", Variant::Bool(false))
    )]
    pub fn set_inverse_square_law(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("InverseSquareLaw", |body| match body {
            ConstraintBody::LineForce {
                inverse_square_law, ..
            } => {
                *inverse_square_law = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(
    UniversalConstraintRef,
    UniversalConstraintMut,
    UniversalConstraint
);
impl UniversalConstraintRef<'_> {
    pub fn max_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Universal { max_angle, .. } => *max_angle,
            _ => 0.0,
        }
    }

    pub fn radius(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Universal { radius, .. } => *radius,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::Universal { restitution, .. } => *restitution,
            _ => 0.0,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::Universal { limits_enabled, .. } => *limits_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "UniversalConstraint", family = "universal_constraint.tuning", read = UniversalConstraintRef)]
impl UniversalConstraintMut<'_> {
    /// Maximum angle between the two axes in degrees.
    #[api(
        property = "MaxAngle", get = max_angle, replicate, changed,
        reflect = property("MaxAngle", Variant::Float(45.0))
    )]
    pub fn set_max_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxAngle", |body| match body {
            ConstraintBody::Universal { max_angle, .. } => {
                *max_angle = value;
                true
            }
            _ => false,
        })
    }

    /// Display radius in metres.
    #[api(
        property = "Radius", get = radius, replicate, changed,
        reflect = property("Radius", Variant::Float(0.042))
    )]
    pub fn set_radius(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Radius", |body| match body {
            ConstraintBody::Universal { radius, .. } => {
                *radius = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::Universal { restitution, .. } => {
                *restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::Universal { limits_enabled, .. } => {
                *limits_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(AlignOrientationRef, AlignOrientationMut, AlignOrientation);
impl AlignOrientationRef<'_> {
    pub fn max_angular_velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AlignOrientation {
                max_angular_velocity,
                ..
            } => *max_angular_velocity,
            _ => 0.0,
        }
    }

    pub fn max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AlignOrientation { max_torque, .. } => *max_torque,
            _ => 0.0,
        }
    }

    pub fn responsiveness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AlignOrientation { responsiveness, .. } => *responsiveness,
            _ => 0.0,
        }
    }

    pub fn primary_axis_only(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AlignOrientation {
                primary_axis_only, ..
            } => *primary_axis_only,
            _ => false,
        }
    }

    pub fn reaction_torque_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AlignOrientation {
                reaction_torque_enabled,
                ..
            } => *reaction_torque_enabled,
            _ => false,
        }
    }

    pub fn rigidity_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AlignOrientation {
                rigidity_enabled, ..
            } => *rigidity_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "AlignOrientation", family = "align_orientation.tuning", read = AlignOrientationRef)]
impl AlignOrientationMut<'_> {
    /// Maximum angular speed in radians per second.
    #[api(
        property = "MaxAngularVelocity", get = max_angular_velocity, replicate, changed,
        reflect = property("MaxAngularVelocity", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_angular_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxAngularVelocity", |body| match body {
            ConstraintBody::AlignOrientation {
                max_angular_velocity,
                ..
            } => {
                *max_angular_velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum torque in newton metres.
    #[api(
        property = "MaxTorque", get = max_torque, replicate, changed,
        reflect = property("MaxTorque", Variant::Float(17_210.4))
    )]
    pub fn set_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxTorque", |body| match body {
            ConstraintBody::AlignOrientation { max_torque, .. } => {
                *max_torque = value;
                true
            }
            _ => false,
        })
    }

    /// Response rate when approaching the target.
    #[api(
        property = "Responsiveness", get = responsiveness, replicate, changed,
        reflect = property("Responsiveness", Variant::Float(10.0))
    )]
    pub fn set_responsiveness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Responsiveness", |body| match body {
            ConstraintBody::AlignOrientation { responsiveness, .. } => {
                *responsiveness = value;
                true
            }
            _ => false,
        })
    }

    /// Aligns only the primary axis and allows free rotation around it.
    #[api(
        property = "PrimaryAxisOnly", get = primary_axis_only, replicate, changed,
        reflect = property("PrimaryAxisOnly", Variant::Bool(false))
    )]
    pub fn set_primary_axis_only(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("PrimaryAxisOnly", |body| match body {
            ConstraintBody::AlignOrientation {
                primary_axis_only, ..
            } => {
                *primary_axis_only = value;
                true
            }
            _ => false,
        })
    }

    /// Applies an equal and opposite torque to Attachment1's assembly.
    #[api(
        property = "ReactionTorqueEnabled", get = reaction_torque_enabled, replicate, changed,
        reflect = property("ReactionTorqueEnabled", Variant::Bool(false))
    )]
    pub fn set_reaction_torque_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("ReactionTorqueEnabled", |body| match body {
            ConstraintBody::AlignOrientation {
                reaction_torque_enabled,
                ..
            } => {
                *reaction_torque_enabled = value;
                true
            }
            _ => false,
        })
    }

    /// Ignores the limits and lets the solver reach the target as quickly as possible.
    #[api(
        property = "RigidityEnabled", get = rigidity_enabled, replicate, changed,
        reflect = property("RigidityEnabled", Variant::Bool(false))
    )]
    pub fn set_rigidity_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("RigidityEnabled", |body| match body {
            ConstraintBody::AlignOrientation {
                rigidity_enabled, ..
            } => {
                *rigidity_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(AlignPositionRef, AlignPositionMut, AlignPosition);
impl AlignPositionRef<'_> {
    pub fn max_force(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AlignPosition { max_force, .. } => *max_force,
            _ => 0.0,
        }
    }

    pub fn max_velocity(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AlignPosition { max_velocity, .. } => *max_velocity,
            _ => 0.0,
        }
    }

    pub fn responsiveness(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AlignPosition { responsiveness, .. } => *responsiveness,
            _ => 0.0,
        }
    }

    pub fn apply_at_center_of_mass(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AlignPosition {
                apply_at_center_of_mass,
                ..
            } => *apply_at_center_of_mass,
            _ => false,
        }
    }

    pub fn reaction_force_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AlignPosition {
                reaction_force_enabled,
                ..
            } => *reaction_force_enabled,
            _ => false,
        }
    }

    pub fn rigidity_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AlignPosition {
                rigidity_enabled, ..
            } => *rigidity_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "AlignPosition", family = "align_position.tuning", read = AlignPositionRef)]
impl AlignPositionMut<'_> {
    /// Maximum force in newtons.
    #[api(
        property = "MaxForce", get = max_force, replicate, changed,
        reflect = property("MaxForce", Variant::Float(60_000.0))
    )]
    pub fn set_max_force(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxForce", |body| match body {
            ConstraintBody::AlignPosition { max_force, .. } => {
                *max_force = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum speed in metres per second.
    #[api(
        property = "MaxVelocity", get = max_velocity, replicate, changed,
        reflect = property("MaxVelocity", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_velocity(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxVelocity", |body| match body {
            ConstraintBody::AlignPosition { max_velocity, .. } => {
                *max_velocity = value;
                true
            }
            _ => false,
        })
    }

    /// Response rate when approaching the target.
    #[api(
        property = "Responsiveness", get = responsiveness, replicate, changed,
        reflect = property("Responsiveness", Variant::Float(10.0))
    )]
    pub fn set_responsiveness(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Responsiveness", |body| match body {
            ConstraintBody::AlignPosition { responsiveness, .. } => {
                *responsiveness = value;
                true
            }
            _ => false,
        })
    }

    /// Applies force at the assembly's centre of mass instead of the attachment.
    #[api(
        property = "ApplyAtCenterOfMass", get = apply_at_center_of_mass, replicate, changed,
        reflect = property("ApplyAtCenterOfMass", Variant::Bool(false))
    )]
    pub fn set_apply_at_center_of_mass(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("ApplyAtCenterOfMass", |body| match body {
            ConstraintBody::AlignPosition {
                apply_at_center_of_mass,
                ..
            } => {
                *apply_at_center_of_mass = value;
                true
            }
            _ => false,
        })
    }

    /// Applies an equal and opposite force to Attachment1's assembly.
    #[api(
        property = "ReactionForceEnabled", get = reaction_force_enabled, replicate, changed,
        reflect = property("ReactionForceEnabled", Variant::Bool(false))
    )]
    pub fn set_reaction_force_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("ReactionForceEnabled", |body| match body {
            ConstraintBody::AlignPosition {
                reaction_force_enabled,
                ..
            } => {
                *reaction_force_enabled = value;
                true
            }
            _ => false,
        })
    }

    /// Ignores the limits and lets the solver reach the target as quickly as possible.
    #[api(
        property = "RigidityEnabled", get = rigidity_enabled, replicate, changed,
        reflect = property("RigidityEnabled", Variant::Bool(false))
    )]
    pub fn set_rigidity_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("RigidityEnabled", |body| match body {
            ConstraintBody::AlignPosition {
                rigidity_enabled, ..
            } => {
                *rigidity_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(AngularVelocityRef, AngularVelocityMut, AngularVelocity);
impl AngularVelocityRef<'_> {
    pub fn max_torque(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::AngularVelocity { max_torque, .. } => *max_torque,
            _ => 0.0,
        }
    }

    pub fn reaction_torque_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::AngularVelocity {
                reaction_torque_enabled,
                ..
            } => *reaction_torque_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "AngularVelocity", family = "angular_velocity.tuning", read = AngularVelocityRef)]
impl AngularVelocityMut<'_> {
    /// Maximum torque in newton metres.
    #[api(
        property = "MaxTorque", get = max_torque, replicate, changed,
        reflect = property("MaxTorque", Variant::Float(f64::INFINITY))
    )]
    pub fn set_max_torque(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("MaxTorque", |body| match body {
            ConstraintBody::AngularVelocity { max_torque, .. } => {
                *max_torque = value;
                true
            }
            _ => false,
        })
    }

    /// Applies an equal and opposite torque to Attachment1's assembly.
    #[api(
        property = "ReactionTorqueEnabled", get = reaction_torque_enabled, replicate, changed,
        reflect = property("ReactionTorqueEnabled", Variant::Bool(false))
    )]
    pub fn set_reaction_torque_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("ReactionTorqueEnabled", |body| match body {
            ConstraintBody::AngularVelocity {
                reaction_torque_enabled,
                ..
            } => {
                *reaction_torque_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(
    BallSocketConstraintRef,
    BallSocketConstraintMut,
    BallSocketConstraint
);
impl BallSocketConstraintRef<'_> {
    pub fn radius(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::BallSocket { radius, .. } => *radius,
            _ => 0.0,
        }
    }

    pub fn restitution(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::BallSocket { restitution, .. } => *restitution,
            _ => 0.0,
        }
    }

    pub fn twist_lower_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::BallSocket {
                twist_lower_angle, ..
            } => *twist_lower_angle,
            _ => 0.0,
        }
    }

    pub fn twist_upper_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::BallSocket {
                twist_upper_angle, ..
            } => *twist_upper_angle,
            _ => 0.0,
        }
    }

    pub fn upper_angle(&self) -> f32 {
        match &self.component.body {
            ConstraintBody::BallSocket { upper_angle, .. } => *upper_angle,
            _ => 0.0,
        }
    }

    pub fn limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::BallSocket { limits_enabled, .. } => *limits_enabled,
            _ => false,
        }
    }

    pub fn twist_limits_enabled(&self) -> bool {
        match &self.component.body {
            ConstraintBody::BallSocket {
                twist_limits_enabled,
                ..
            } => *twist_limits_enabled,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "BallSocketConstraint", family = "ball_socket_constraint.tuning", read = BallSocketConstraintRef)]
impl BallSocketConstraintMut<'_> {
    /// Display radius in metres.
    #[api(
        property = "Radius", get = radius, replicate, changed,
        reflect = property("Radius", Variant::Float(0.042))
    )]
    pub fn set_radius(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Radius", |body| match body {
            ConstraintBody::BallSocket { radius, .. } => {
                *radius = value;
                true
            }
            _ => false,
        })
    }

    /// Restitution at the limits from 0 for no bounce to 1 for a fully elastic limit.
    #[api(
        property = "Restitution", get = restitution, replicate, changed,
        reflect = property("Restitution", Variant::Float(0.0))
    )]
    pub fn set_restitution(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("Restitution", |body| match body {
            ConstraintBody::BallSocket { restitution, .. } => {
                *restitution = value;
                true
            }
            _ => false,
        })
    }

    /// Lower twist limit in degrees.
    #[api(
        property = "TwistLowerAngle", get = twist_lower_angle, replicate, changed,
        reflect = property("TwistLowerAngle", Variant::Float(-45.0))
    )]
    pub fn set_twist_lower_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("TwistLowerAngle", |body| match body {
            ConstraintBody::BallSocket {
                twist_lower_angle, ..
            } => {
                *twist_lower_angle = value;
                true
            }
            _ => false,
        })
    }

    /// Upper twist limit in degrees.
    #[api(
        property = "TwistUpperAngle", get = twist_upper_angle, replicate, changed,
        reflect = property("TwistUpperAngle", Variant::Float(45.0))
    )]
    pub fn set_twist_upper_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("TwistUpperAngle", |body| match body {
            ConstraintBody::BallSocket {
                twist_upper_angle, ..
            } => {
                *twist_upper_angle = value;
                true
            }
            _ => false,
        })
    }

    /// Maximum swing cone angle in degrees.
    #[api(
        property = "UpperAngle", get = upper_angle, replicate, changed,
        reflect = property("UpperAngle", Variant::Float(45.0))
    )]
    pub fn set_upper_angle(&mut self, value: f32) -> Result<(), WorldError> {
        self.edit("UpperAngle", |body| match body {
            ConstraintBody::BallSocket { upper_angle, .. } => {
                *upper_angle = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts movement to the configured limits.
    #[api(
        property = "LimitsEnabled", get = limits_enabled, replicate, changed,
        reflect = property("LimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("LimitsEnabled", |body| match body {
            ConstraintBody::BallSocket { limits_enabled, .. } => {
                *limits_enabled = value;
                true
            }
            _ => false,
        })
    }

    /// Restricts twist to the configured angular limits.
    #[api(
        property = "TwistLimitsEnabled", get = twist_limits_enabled, replicate, changed,
        reflect = property("TwistLimitsEnabled", Variant::Bool(false))
    )]
    pub fn set_twist_limits_enabled(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("TwistLimitsEnabled", |body| match body {
            ConstraintBody::BallSocket {
                twist_limits_enabled,
                ..
            } => {
                *twist_limits_enabled = value;
                true
            }
            _ => false,
        })
    }
}

constraint_view!(VectorForceRef, VectorForceMut, VectorForce);
impl VectorForceRef<'_> {
    pub fn apply_at_center_of_mass(&self) -> bool {
        match &self.component.body {
            ConstraintBody::VectorForce {
                apply_at_center_of_mass,
                ..
            } => *apply_at_center_of_mass,
            _ => false,
        }
    }
}

#[asterune_macros::api(class = "VectorForce", family = "vector_force.tuning", read = VectorForceRef)]
impl VectorForceMut<'_> {
    /// Applies force at the assembly's centre of mass instead of the attachment.
    #[api(
        property = "ApplyAtCenterOfMass", get = apply_at_center_of_mass, replicate, changed,
        reflect = property("ApplyAtCenterOfMass", Variant::Bool(false))
    )]
    pub fn set_apply_at_center_of_mass(&mut self, value: bool) -> Result<(), WorldError> {
        self.edit("ApplyAtCenterOfMass", |body| match body {
            ConstraintBody::VectorForce {
                apply_at_center_of_mass,
                ..
            } => {
                *apply_at_center_of_mass = value;
                true
            }
            _ => false,
        })
    }
}

impl WorldRead<'_> {
    pub fn cylindrical_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<CylindricalConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        CylindricalConstraintRef::of(self.world, id)
    }

    pub fn hinge_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<HingeConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        HingeConstraintRef::of(self.world, id)
    }

    pub fn spring_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<SpringConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        SpringConstraintRef::of(self.world, id)
    }

    pub fn torsion_spring_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<TorsionSpringConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        TorsionSpringConstraintRef::of(self.world, id)
    }

    pub fn rod_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<RodConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        RodConstraintRef::of(self.world, id)
    }

    pub fn rope_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<RopeConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        RopeConstraintRef::of(self.world, id)
    }

    pub fn linear_velocity<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<LinearVelocityRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        LinearVelocityRef::of(self.world, id)
    }

    pub fn prismatic_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<PrismaticConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        PrismaticConstraintRef::of(self.world, id)
    }

    pub fn line_force<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<LineForceRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        LineForceRef::of(self.world, id)
    }

    pub fn universal_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<UniversalConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        UniversalConstraintRef::of(self.world, id)
    }

    pub fn align_orientation<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<AlignOrientationRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        AlignOrientationRef::of(self.world, id)
    }

    pub fn align_position<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<AlignPositionRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        AlignPositionRef::of(self.world, id)
    }

    pub fn angular_velocity<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<AngularVelocityRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        AngularVelocityRef::of(self.world, id)
    }

    pub fn ball_socket_constraint<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<BallSocketConstraintRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        BallSocketConstraintRef::of(self.world, id)
    }

    pub fn vector_force<C: super::Class>(
        &self,
        handle: Handle<C>,
    ) -> Result<VectorForceRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        VectorForceRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn cylindrical_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<CylindricalConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        CylindricalConstraintRef::of(self.world, id)?;
        Ok(CylindricalConstraintMut::unchecked(self.world, id))
    }

    pub fn hinge_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<HingeConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        HingeConstraintRef::of(self.world, id)?;
        Ok(HingeConstraintMut::unchecked(self.world, id))
    }

    pub fn spring_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<SpringConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        SpringConstraintRef::of(self.world, id)?;
        Ok(SpringConstraintMut::unchecked(self.world, id))
    }

    pub fn torsion_spring_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<TorsionSpringConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        TorsionSpringConstraintRef::of(self.world, id)?;
        Ok(TorsionSpringConstraintMut::unchecked(self.world, id))
    }

    pub fn rod_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<RodConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        RodConstraintRef::of(self.world, id)?;
        Ok(RodConstraintMut::unchecked(self.world, id))
    }

    pub fn rope_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<RopeConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        RopeConstraintRef::of(self.world, id)?;
        Ok(RopeConstraintMut::unchecked(self.world, id))
    }

    pub fn linear_velocity_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<LinearVelocityMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        LinearVelocityRef::of(self.world, id)?;
        Ok(LinearVelocityMut::unchecked(self.world, id))
    }

    pub fn prismatic_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<PrismaticConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        PrismaticConstraintRef::of(self.world, id)?;
        Ok(PrismaticConstraintMut::unchecked(self.world, id))
    }

    pub fn line_force_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<LineForceMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        LineForceRef::of(self.world, id)?;
        Ok(LineForceMut::unchecked(self.world, id))
    }

    pub fn universal_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<UniversalConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        UniversalConstraintRef::of(self.world, id)?;
        Ok(UniversalConstraintMut::unchecked(self.world, id))
    }

    pub fn align_orientation_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<AlignOrientationMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        AlignOrientationRef::of(self.world, id)?;
        Ok(AlignOrientationMut::unchecked(self.world, id))
    }

    pub fn align_position_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<AlignPositionMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        AlignPositionRef::of(self.world, id)?;
        Ok(AlignPositionMut::unchecked(self.world, id))
    }

    pub fn angular_velocity_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<AngularVelocityMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        AngularVelocityRef::of(self.world, id)?;
        Ok(AngularVelocityMut::unchecked(self.world, id))
    }

    pub fn ball_socket_constraint_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<BallSocketConstraintMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        BallSocketConstraintRef::of(self.world, id)?;
        Ok(BallSocketConstraintMut::unchecked(self.world, id))
    }

    pub fn vector_force_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<VectorForceMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        VectorForceRef::of(self.world, id)?;
        Ok(VectorForceMut::unchecked(self.world, id))
    }
}

constraint_view!(TorqueRef, TorqueMut, Torque);

impl WorldRead<'_> {
    pub fn torque<C: super::Class>(&self, handle: Handle<C>) -> Result<TorqueRef<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        TorqueRef::of(self.world, id)
    }
}

impl WorldEdit<'_> {
    pub fn torque_mut<C: super::Class>(
        &mut self,
        handle: Handle<C>,
    ) -> Result<TorqueMut<'_>, WorldError> {
        let id = super::handle::resolve(self.world, handle)?;
        TorqueRef::of(self.world, id)?;
        Ok(TorqueMut::unchecked(self.world, id))
    }
}

super::engine_enum::engine_enum! {
    ActuatorType = "ActuatorType", crate::enums::ACTUATOR_TYPES {
        None = 0,
        Motor = 1,
        Servo = 2,
    }
}

super::engine_enum::engine_enum! {
    ActuatorRelativeTo = "ActuatorRelativeTo", crate::enums::ACTUATOR_RELATIVE_TO {
        World = 0,
        Attachment0 = 1,
        Attachment1 = 2,
    }
}

super::engine_enum::engine_enum! {
    PositionAlignmentMode = "PositionAlignmentMode", crate::enums::POSITION_ALIGNMENT_MODES {
        OneAttachment = 0,

        TwoAttachment = 1,
    }
}

super::engine_enum::engine_enum! {
    OrientationAlignmentMode = "OrientationAlignmentMode", crate::enums::ORIENTATION_ALIGNMENT_MODES {
        OneAttachment = 0,
        TwoAttachment = 1,
    }
}

super::engine_enum::engine_enum! {
    AlignType = "AlignType", crate::enums::ALIGN_TYPES {
        AllAxes = 0,
        PrimaryAxis = 1,
        PrimaryAxisLookAt = 2,
        PrimaryAxisParallel = 3,
        PrimaryAxisPerpendicular = 4,
    }
}

super::engine_enum::engine_enum! {
    VelocityConstraintMode = "VelocityConstraintMode", crate::enums::VELOCITY_CONSTRAINT_MODES {
        Vector = 0,
        Line = 1,
        Plane = 2,
    }
}

use crate::instance::{
    ActuatorType as BodyActuatorType, AlignMode, ConstraintFrame, OrientationAlignType,
    VelocityMode,
};

fn wire<E: super::EngineEnum>(wire: u8, fallback: E) -> E {
    E::from_value(u32::from(wire)).unwrap_or(fallback)
}

fn wire_of<E: super::EngineEnum>(value: E) -> u8 {
    value.value() as u8
}

fn reading(world: &World, id: InstanceId) -> crate::physics::ConstraintReading {
    world.constraint_reading(id).unwrap_or_default()
}

macro_rules! actuator {
    ($read:ident, $write:ident, $class:literal, family = $family:literal, $variant:ident.$field:ident) => {
        impl $read<'_> {
            pub fn actuator_type(&self) -> ActuatorType {
                match &self.component.body {
                    ConstraintBody::$variant { $field: actuator, .. } => {
                        wire(actuator.actuator_type.wire_id(), ActuatorType::None)
                    }
                    _ => ActuatorType::None,
                }
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            /// Actuator mode (none, motor or servo).
            #[api(
                property = "ActuatorType", get = actuator_type, ty = "Enum.ActuatorType", replicate, changed,
                reflect = property("ActuatorType", Variant::Enum(EnumValue { enum_name: "ActuatorType", value: 0 }))
            )]
            pub fn set_actuator_type(&mut self, kind: ActuatorType) -> Result<(), WorldError> {
                let kind = BodyActuatorType::from_wire_id(wire_of(kind));
                self.edit("ActuatorType", |body| match body {
                    ConstraintBody::$variant { $field: actuator, .. } => {
                        actuator.actuator_type = kind;
                        true
                    }
                    _ => false,
                })
            }
        }
    };
}

actuator!(
    HingeConstraintRef,
    HingeConstraintMut,
    "HingeConstraint",
    family = "hinge_constraint.actuator",
    Hinge.actuator
);
actuator!(
    PrismaticConstraintRef,
    PrismaticConstraintMut,
    "PrismaticConstraint",
    family = "prismatic_constraint.actuator",
    Prismatic.actuator
);
actuator!(
    CylindricalConstraintRef,
    CylindricalConstraintMut,
    "CylindricalConstraint",
    family = "cylindrical_constraint.actuator",
    Cylindrical.slide_actuator
);

impl CylindricalConstraintRef<'_> {
    pub fn angular_actuator_type(&self) -> ActuatorType {
        match &self.component.body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => wire(angular_actuator.actuator_type.wire_id(), ActuatorType::None),
            _ => ActuatorType::None,
        }
    }
}

#[asterune_macros::api(class = "CylindricalConstraint", family = "cylindrical_constraint.rotation", read = CylindricalConstraintRef)]
impl CylindricalConstraintMut<'_> {
    /// Rotational drive mode (none, motor or servo).
    #[api(
        property = "AngularActuatorType", get = angular_actuator_type, ty = "Enum.ActuatorType", replicate, changed,
        reflect = property("AngularActuatorType", Variant::Enum(EnumValue { enum_name: "ActuatorType", value: 0 }))
    )]
    pub fn set_angular_actuator_type(&mut self, kind: ActuatorType) -> Result<(), WorldError> {
        let kind = BodyActuatorType::from_wire_id(wire_of(kind));
        self.edit("AngularActuatorType", |body| match body {
            ConstraintBody::Cylindrical {
                angular_actuator, ..
            } => {
                angular_actuator.actuator_type = kind;
                true
            }
            _ => false,
        })
    }
}

macro_rules! reading {
    ($read:ident, $class:literal, family = $family:literal, $($member:literal => $getter:ident: $doc:literal = |$reading:ident| $value:expr),+ $(,)?) => {
        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $read<'_> {
            $(
                #[doc = $doc]
                #[api(
                    property = $member, read_only, ty = "number",
                    reflect = property($member, Variant::Float(0.0)).read_only()
                )]
                pub fn $getter(&self) -> f32 {
                    let $reading = reading(self.world, self.id);
                    $value
                }
            )+
        }
    };
}

reading!(HingeConstraintRef, "HingeConstraint", family = "hinge_constraint.reading",
    "CurrentAngle" => current_angle: "How far it has turned, in degrees." = |reading| reading.angle.to_degrees());
reading!(TorsionSpringConstraintRef, "TorsionSpringConstraint", family = "torsion_spring_constraint.reading",
    "CurrentAngle" => current_angle: "How far it has turned, in degrees." = |reading| reading.angle.to_degrees());
reading!(CylindricalConstraintRef, "CylindricalConstraint", family = "cylindrical_constraint.reading",
    "CurrentAngle" => current_angle: "How far it has turned, in degrees." = |reading| reading.angle.to_degrees(),
    "CurrentPosition" => current_position: "How far it has slid, in metres." = |reading| reading.position);
reading!(PrismaticConstraintRef, "PrismaticConstraint", family = "prismatic_constraint.reading",
    "CurrentPosition" => current_position: "How far it has slid, in metres." = |reading| reading.position);
reading!(RodConstraintRef, "RodConstraint", family = "rod_constraint.reading",
    "CurrentDistance" => current_distance: "How far apart its attachments are, in metres." = |reading| reading.distance);
reading!(RopeConstraintRef, "RopeConstraint", family = "rope_constraint.reading",
    "CurrentDistance" => current_distance: "How far apart its attachments are, in metres." = |reading| reading.distance);
reading!(SpringConstraintRef, "SpringConstraint", family = "spring_constraint.reading",
    "CurrentLength" => current_length: "How long it is now, in metres." = |reading| reading.distance);

macro_rules! relative_to {
    ($read:ident, $write:ident, $class:literal, family = $family:literal, $variant:ident) => {
        impl $read<'_> {
            pub fn relative_to(&self) -> ActuatorRelativeTo {
                match &self.component.body {
                    ConstraintBody::$variant { relative_to, .. } => {
                        wire(relative_to.wire_id(), ActuatorRelativeTo::World)
                    }
                    _ => ActuatorRelativeTo::World,
                }
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            /// Coordinate frame for force or velocity.
            #[api(
                property = "RelativeTo", get = relative_to, ty = "Enum.ActuatorRelativeTo", replicate, changed,
                reflect = property("RelativeTo", Variant::Enum(EnumValue { enum_name: "ActuatorRelativeTo", value: 0 }))
            )]
            pub fn set_relative_to(&mut self, frame: ActuatorRelativeTo) -> Result<(), WorldError> {
                let frame = ConstraintFrame::from_wire_id(wire_of(frame));
                self.edit("RelativeTo", |body| match body {
                    ConstraintBody::$variant { relative_to, .. } => {
                        *relative_to = frame;
                        true
                    }
                    _ => false,
                })
            }
        }
    };
}

relative_to!(
    VectorForceRef,
    VectorForceMut,
    "VectorForce",
    family = "vector_force.frame",
    VectorForce
);
relative_to!(
    TorqueRef,
    TorqueMut,
    "Torque",
    family = "torque.frame",
    Torque
);
relative_to!(
    LinearVelocityRef,
    LinearVelocityMut,
    "LinearVelocity",
    family = "linear_velocity.frame",
    LinearVelocity
);
relative_to!(
    AngularVelocityRef,
    AngularVelocityMut,
    "AngularVelocity",
    family = "angular_velocity.frame",
    AngularVelocity
);

macro_rules! vector_goal {
    ($read:ident, $write:ident, $class:literal, family = $family:literal, $variant:ident.$field:ident, $member:literal, $getter:ident, $setter:ident, $doc:literal) => {
        impl $read<'_> {
            #[doc = $doc]
            pub fn $getter(&self) -> super::Vec3 {
                match &self.component.body {
                    ConstraintBody::$variant { $field, .. } => *$field,
                    _ => super::Vec3::ZERO,
                }
            }
        }

        #[asterune_macros::api(class = $class, family = $family, read = $read)]
        impl $write<'_> {
            #[doc = $doc]
            #[api(
                                        property = $member, get = $getter, replicate, changed,
                                        reflect = property($member, Variant::Vector3([0.0; 3]))
                                    )]
            pub fn $setter(&mut self, value: super::Vec3) -> Result<(), WorldError> {
                self.edit($member, |body| match body {
                    ConstraintBody::$variant { $field, .. } => {
                        *$field = value;
                        true
                    }
                    _ => false,
                })
            }
        }
    };
}

vector_goal!(
    VectorForceRef,
    VectorForceMut,
    "VectorForce",
    family = "vector_force.force",
    VectorForce.force,
    "Force",
    force,
    set_force,
    "The force it applies, in newtons."
);
vector_goal!(
    TorqueRef,
    TorqueMut,
    "Torque",
    family = "torque.torque",
    Torque.torque,
    "Torque",
    torque,
    set_torque,
    "The torque it applies, in newton-metres."
);
vector_goal!(
    AngularVelocityRef,
    AngularVelocityMut,
    "AngularVelocity",
    family = "angular_velocity.goal",
    AngularVelocity.vector,
    "AngularVelocity",
    angular_velocity,
    set_angular_velocity,
    "The angular velocity it holds, in radians a second about each axis."
);

impl LinearVelocityRef<'_> {
    pub fn velocity_constraint_mode(&self) -> VelocityConstraintMode {
        match &self.component.body {
            ConstraintBody::LinearVelocity { mode, .. } => {
                wire(mode.wire_id(), VelocityConstraintMode::Vector)
            }
            _ => VelocityConstraintMode::Vector,
        }
    }
    pub fn vector_velocity(&self) -> super::Vec3 {
        match &self.component.body {
            ConstraintBody::LinearVelocity { vector, .. } => *vector,
            _ => super::Vec3::ZERO,
        }
    }
    pub fn line_direction(&self) -> super::Vec3 {
        match &self.component.body {
            ConstraintBody::LinearVelocity { line_direction, .. } => *line_direction,
            _ => super::Vec3::ZERO,
        }
    }
    pub fn plane_velocity(&self) -> super::Vec2 {
        match &self.component.body {
            ConstraintBody::LinearVelocity { plane_velocity, .. } => {
                super::Vec2::from_array(*plane_velocity)
            }
            _ => super::Vec2::ZERO,
        }
    }
}

#[asterune_macros::api(class = "LinearVelocity", family = "linear_velocity.goal", read = LinearVelocityRef)]
impl LinearVelocityMut<'_> {
    /// Target velocity mode (vector, line or plane).
    #[api(
        property = "VelocityConstraintMode", get = velocity_constraint_mode, ty = "Enum.VelocityConstraintMode", replicate, changed,
        reflect = property("VelocityConstraintMode", Variant::Enum(EnumValue { enum_name: "VelocityConstraintMode", value: 0 }))
    )]
    pub fn set_velocity_constraint_mode(
        &mut self,
        mode: VelocityConstraintMode,
    ) -> Result<(), WorldError> {
        let mode = VelocityMode::from_wire_id(wire_of(mode));
        self.edit("VelocityConstraintMode", |body| match body {
            ConstraintBody::LinearVelocity { mode: slot, .. } => {
                *slot = mode;
                true
            }
            _ => false,
        })
    }

    /// Target velocity in Vector mode in metres per second.
    #[api(
        property = "VectorVelocity", get = vector_velocity, replicate, changed,
        reflect = property("VectorVelocity", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_vector_velocity(&mut self, velocity: super::Vec3) -> Result<(), WorldError> {
        self.edit("VectorVelocity", |body| match body {
            ConstraintBody::LinearVelocity { vector, .. } => {
                *vector = velocity;
                true
            }
            _ => false,
        })
    }

    /// Direction of travel in Line mode.
    #[api(
        property = "LineDirection", get = line_direction, replicate, changed,
        reflect = property("LineDirection", Variant::Vector3([1.0, 0.0, 0.0]))
    )]
    pub fn set_line_direction(&mut self, direction: super::Vec3) -> Result<(), WorldError> {
        self.edit("LineDirection", |body| match body {
            ConstraintBody::LinearVelocity { line_direction, .. } => {
                *line_direction = direction;
                true
            }
            _ => false,
        })
    }

    /// Target velocity along the attachment's two plane axes in metres per second.
    #[api(
        property = "PlaneVelocity", get = plane_velocity, replicate, changed,
        reflect = property("PlaneVelocity", Variant::Vector2([0.0; 2]))
    )]
    pub fn set_plane_velocity(&mut self, velocity: super::Vec2) -> Result<(), WorldError> {
        self.edit("PlaneVelocity", |body| match body {
            ConstraintBody::LinearVelocity { plane_velocity, .. } => {
                *plane_velocity = velocity.to_array();
                true
            }
            _ => false,
        })
    }
}

impl AlignPositionRef<'_> {
    pub fn mode(&self) -> PositionAlignmentMode {
        match &self.component.body {
            ConstraintBody::AlignPosition { mode, .. } => {
                wire(mode.wire_id(), PositionAlignmentMode::TwoAttachment)
            }
            _ => PositionAlignmentMode::TwoAttachment,
        }
    }
    pub fn position(&self) -> super::Vec3 {
        match &self.component.body {
            ConstraintBody::AlignPosition { position, .. } => *position,
            _ => super::Vec3::ZERO,
        }
    }
}

#[asterune_macros::api(class = "AlignPosition", family = "align_position.goal", read = AlignPositionRef)]
impl AlignPositionMut<'_> {
    /// Aligns to Position or to the second attachment.
    #[api(
        property = "Mode", get = mode, ty = "Enum.PositionAlignmentMode", replicate, changed,
        reflect = property("Mode", Variant::Enum(EnumValue { enum_name: "PositionAlignmentMode", value: 0 }))
    )]
    pub fn set_mode(&mut self, mode: PositionAlignmentMode) -> Result<(), WorldError> {
        let mode = AlignMode::from_wire_id(wire_of(mode));
        self.edit("Mode", |body| match body {
            ConstraintBody::AlignPosition { mode: slot, .. } => {
                *slot = mode;
                true
            }
            _ => false,
        })
    }

    /// Target position in OneAttachment mode.
    #[api(
        property = "Position", get = position, replicate, changed,
        reflect = property("Position", Variant::Vector3([0.0; 3]))
    )]
    pub fn set_position(&mut self, position: super::Vec3) -> Result<(), WorldError> {
        self.edit("Position", |body| match body {
            ConstraintBody::AlignPosition { position: slot, .. } => {
                *slot = position;
                true
            }
            _ => false,
        })
    }
}

impl AlignOrientationRef<'_> {
    pub fn mode(&self) -> OrientationAlignmentMode {
        match &self.component.body {
            ConstraintBody::AlignOrientation { mode, .. } => {
                wire(mode.wire_id(), OrientationAlignmentMode::TwoAttachment)
            }
            _ => OrientationAlignmentMode::TwoAttachment,
        }
    }
    pub fn align_type(&self) -> AlignType {
        match &self.component.body {
            ConstraintBody::AlignOrientation { align_type, .. } => {
                wire(align_type.wire_id(), AlignType::AllAxes)
            }
            _ => AlignType::AllAxes,
        }
    }
    pub fn transform(&self) -> super::Transform {
        match &self.component.body {
            ConstraintBody::AlignOrientation { transform, .. } => {
                super::Transform::new(transform.0, transform.1)
            }
            _ => super::Transform::IDENTITY,
        }
    }
}

#[asterune_macros::api(class = "AlignOrientation", family = "align_orientation.goal", read = AlignOrientationRef)]
impl AlignOrientationMut<'_> {
    /// Aligns to Transform or to the second attachment.
    #[api(
        property = "Mode", get = mode, ty = "Enum.OrientationAlignmentMode", replicate, changed,
        reflect = property("Mode", Variant::Enum(EnumValue { enum_name: "OrientationAlignmentMode", value: 0 }))
    )]
    pub fn set_mode(&mut self, mode: OrientationAlignmentMode) -> Result<(), WorldError> {
        let mode = AlignMode::from_wire_id(wire_of(mode));
        self.edit("Mode", |body| match body {
            ConstraintBody::AlignOrientation { mode: slot, .. } => {
                *slot = mode;
                true
            }
            _ => false,
        })
    }

    /// Axes used for alignment.
    #[api(
        property = "AlignType", get = align_type, ty = "Enum.AlignType", replicate, changed,
        reflect = property("AlignType", Variant::Enum(EnumValue { enum_name: "AlignType", value: 0 }))
    )]
    pub fn set_align_type(&mut self, align: AlignType) -> Result<(), WorldError> {
        let align = OrientationAlignType::from_wire_id(wire_of(align));
        self.edit("AlignType", |body| match body {
            ConstraintBody::AlignOrientation { align_type, .. } => {
                *align_type = align;
                true
            }
            _ => false,
        })
    }

    /// Target orientation in OneAttachment mode.
    #[api(
        property = "Transform", get = transform, replicate, changed,
        reflect = property("Transform", Variant::Transform(TransformValue { position: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] }))
    )]
    pub fn set_transform(&mut self, transform: super::Transform) -> Result<(), WorldError> {
        self.edit("Transform", |body| match body {
            ConstraintBody::AlignOrientation {
                transform: slot, ..
            } => {
                *slot = (transform.position, transform.rotation);
                true
            }
            _ => false,
        })
    }
}

super::component_view::component_view!(
    ConstraintRef,
    ConstraintMut,
    ConstraintComponent,
    "Constraint",
    constraint,
    constraint_mut
);

impl ConstraintRef<'_> {
    pub fn attachment0(&self) -> Option<Handle<super::Object>> {
        let id = self.component.base.attachment0?;
        self.world
            .node(id)
            .map(|_| Handle::new(self.world.scene_id(), id))
    }
    pub fn attachment1(&self) -> Option<Handle<super::Object>> {
        let id = self.component.base.attachment1?;
        self.world
            .node(id)
            .map(|_| Handle::new(self.world.scene_id(), id))
    }
    pub fn enabled(&self) -> bool {
        self.component.base.enabled
    }
    pub fn visible(&self) -> bool {
        self.component.base.visible
    }
    pub fn color(&self) -> super::Color {
        super::Color::from_array(self.component.base.color)
    }
}

#[asterune_macros::api(class = "Constraint", family = "constraint.base", read = ConstraintRef)]
impl ConstraintMut<'_> {
    /// Optional attachment at the first endpoint.
    #[api(
        property = "Attachment0", get = attachment0, replicate, changed,
        reflect = property("Attachment0", Variant::Instance(None))
    )]
    pub fn set_attachment0(
        &mut self,
        attachment: Option<Handle<super::Object>>,
    ) -> Result<(), WorldError> {
        self.set("Attachment0", attachment.map(Handle::id), |constraint| {
            &mut constraint.base.attachment0
        })
    }

    /// Optional attachment at the second endpoint.
    #[api(
        property = "Attachment1", get = attachment1, replicate, changed,
        reflect = property("Attachment1", Variant::Instance(None))
    )]
    pub fn set_attachment1(
        &mut self,
        attachment: Option<Handle<super::Object>>,
    ) -> Result<(), WorldError> {
        self.set("Attachment1", attachment.map(Handle::id), |constraint| {
            &mut constraint.base.attachment1
        })
    }

    /// Enables the constraint.
    #[api(
        property = "Enabled", get = enabled, replicate, changed,
        reflect = property("Enabled", Variant::Bool(true)).in_category(PropertyCategory::Behavior)
    )]
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.set("Enabled", enabled, |constraint| {
            &mut constraint.base.enabled
        })
    }

    /// Draws the constraint in the world.
    #[api(
        property = "Visible", get = visible, replicate, changed,
        reflect = property("Visible", Variant::Bool(false)).in_category(PropertyCategory::Appearance)
    )]
    pub fn set_visible(&mut self, visible: bool) -> Result<(), WorldError> {
        self.set("Visible", visible, |constraint| {
            &mut constraint.base.visible
        })
    }

    /// Display color of the constraint.
    #[api(
        property = "Color", get = color, replicate, changed,
        reflect = appearance("Color", Variant::Color([1.0, 0.686, 0.0]))
    )]
    pub fn set_color(&mut self, color: super::Color) -> Result<(), WorldError> {
        self.set("Color", color.to_array(), |constraint| {
            &mut constraint.base.color
        })
    }
}

#[asterune_macros::api(class = "Constraint", family = "constraint.state", read = ConstraintRef)]
impl ConstraintRef<'_> {
    /// True when enabled and both attachments belong to parts in the world.
    #[api(
        property = "Active", read_only,
        reflect = property("Active", Variant::Bool(false)).read_only()
    )]
    pub fn active(&self) -> bool {
        self.world.constraint_active(self.id)
    }
}
