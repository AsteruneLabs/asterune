use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::instance::{ClassId, InstanceId};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ActuatorType {
    #[default]
    None,
    Motor,
    Servo,
}

impl ActuatorType {
    pub const fn wire_id(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Motor => 1,
            Self::Servo => 2,
        }
    }
    pub const fn from_wire_id(value: u8) -> Self {
        match value {
            1 => Self::Motor,
            2 => Self::Servo,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ConstraintFrame {
    #[default]
    World,
    Attachment0,
    Attachment1,
}

impl ConstraintFrame {
    pub const fn wire_id(self) -> u8 {
        match self {
            Self::World => 0,
            Self::Attachment0 => 1,
            Self::Attachment1 => 2,
        }
    }
    pub const fn from_wire_id(value: u8) -> Self {
        match value {
            1 => Self::Attachment0,
            2 => Self::Attachment1,
            _ => Self::World,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum AlignMode {
    OneAttachment,
    #[default]
    TwoAttachment,
}

impl AlignMode {
    pub const fn wire_id(self) -> u8 {
        match self {
            Self::OneAttachment => 0,
            Self::TwoAttachment => 1,
        }
    }
    pub const fn from_wire_id(value: u8) -> Self {
        match value {
            0 => Self::OneAttachment,
            _ => Self::TwoAttachment,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum OrientationAlignType {
    #[default]
    AllAxes,
    PrimaryAxis,
    PrimaryAxisLookAt,
    PrimaryAxisParallel,
    PrimaryAxisPerpendicular,
}

impl OrientationAlignType {
    pub const fn wire_id(self) -> u8 {
        match self {
            Self::AllAxes => 0,
            Self::PrimaryAxis => 1,
            Self::PrimaryAxisLookAt => 2,
            Self::PrimaryAxisParallel => 3,
            Self::PrimaryAxisPerpendicular => 4,
        }
    }
    pub const fn from_wire_id(value: u8) -> Self {
        match value {
            1 => Self::PrimaryAxis,
            2 => Self::PrimaryAxisLookAt,
            3 => Self::PrimaryAxisParallel,
            4 => Self::PrimaryAxisPerpendicular,
            _ => Self::AllAxes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConstraintBase {
    pub attachment0: Option<InstanceId>,
    pub attachment1: Option<InstanceId>,
    pub enabled: bool,
    pub visible: bool,
    pub color: [f32; 3],
}

impl Default for ConstraintBase {
    fn default() -> Self {
        Self {
            attachment0: None,
            attachment1: None,
            enabled: true,
            visible: false,
            color: [1.0, 0.686, 0.0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConstraintLimits {
    pub enabled: bool,
    pub lower: f32,
    pub upper: f32,
    pub restitution: f32,
}

impl Default for ConstraintLimits {
    fn default() -> Self {
        Self {
            enabled: false,
            lower: -45.0,
            upper: 45.0,
            restitution: 0.0,
        }
    }
}

fn unlimited<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    Ok(Option::<f32>::deserialize(deserializer)?.unwrap_or(f32::INFINITY))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConstraintActuator {
    pub actuator_type: ActuatorType,
    pub velocity: f32,
    #[serde(deserialize_with = "unlimited")]
    pub max_acceleration: f32,
    #[serde(deserialize_with = "unlimited")]
    pub max_force: f32,
    pub target: f32,
    pub speed: f32,
    #[serde(deserialize_with = "unlimited")]
    pub servo_max_force: f32,
    pub linear_responsiveness: f32,
}

impl Default for ConstraintActuator {
    fn default() -> Self {
        Self {
            actuator_type: ActuatorType::None,
            velocity: 0.0,
            max_acceleration: f32::INFINITY,
            max_force: f32::INFINITY,
            target: 0.0,
            speed: 0.0,
            servo_max_force: f32::INFINITY,
            linear_responsiveness: 45.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ConstraintBody {
    BallSocket {
        limits_enabled: bool,
        upper_angle: f32,
        twist_limits_enabled: bool,
        twist_lower_angle: f32,
        twist_upper_angle: f32,
        restitution: f32,
        radius: f32,
    },
    Hinge {
        limits: ConstraintLimits,
        actuator: ConstraintActuator,
        radius: f32,
    },
    Rod {
        length: f32,
        thickness: f32,
        limit_angle_0: f32,
        limit_angle_1: f32,
        limits_enabled: bool,
    },
    Rope {
        length: f32,
        thickness: f32,
        restitution: f32,
        winch_enabled: bool,
        winch_target: f32,
        winch_speed: f32,
        winch_force: f32,
    },
    Spring {
        free_length: f32,
        stiffness: f32,
        damping: f32,
        #[serde(deserialize_with = "unlimited")]
        max_force: f32,
        limits_enabled: bool,
        min_length: f32,
        #[serde(deserialize_with = "unlimited")]
        max_length: f32,
        coils: f32,
        radius: f32,
        thickness: f32,
    },
    Prismatic {
        limits: ConstraintLimits,
        actuator: ConstraintActuator,
        size: f32,
    },
    Cylindrical {
        slide_limits: ConstraintLimits,
        slide_actuator: ConstraintActuator,
        angular_limits: ConstraintLimits,
        angular_actuator: ConstraintActuator,
        world_limits_enabled: bool,
        inclination_angle: f32,
        size: f32,
    },
    Universal {
        limits_enabled: bool,
        #[serde(deserialize_with = "unlimited")]
        max_angle: f32,
        restitution: f32,
        radius: f32,
    },
    TorsionSpring {
        stiffness: f32,
        damping: f32,
        #[serde(deserialize_with = "unlimited")]
        max_torque: f32,
        #[serde(deserialize_with = "unlimited")]
        max_angular_acceleration: f32,
        restitution: f32,
        coils: f32,
        radius: f32,
    },
    Plane,
    AlignPosition {
        mode: AlignMode,
        position: Vec3,
        #[serde(deserialize_with = "unlimited")]
        max_force: f32,
        #[serde(deserialize_with = "unlimited")]
        max_velocity: f32,
        responsiveness: f32,
        rigidity_enabled: bool,
        apply_at_center_of_mass: bool,
        reaction_force_enabled: bool,
    },
    AlignOrientation {
        mode: AlignMode,
        align_type: OrientationAlignType,
        transform: (Vec3, Quat),
        primary_axis_only: bool,
        #[serde(deserialize_with = "unlimited")]
        max_torque: f32,
        #[serde(deserialize_with = "unlimited")]
        max_angular_velocity: f32,
        responsiveness: f32,
        rigidity_enabled: bool,
        reaction_torque_enabled: bool,
    },
    LinearVelocity {
        vector: Vec3,
        relative_to: ConstraintFrame,
        #[serde(deserialize_with = "unlimited")]
        max_force: f32,
        mode: VelocityMode,
        line_direction: Vec3,
        line_velocity: f32,
        plane_velocity: [f32; 2],
    },
    AngularVelocity {
        vector: Vec3,
        relative_to: ConstraintFrame,
        #[serde(deserialize_with = "unlimited")]
        max_torque: f32,
        reaction_torque_enabled: bool,
    },
    VectorForce {
        force: Vec3,
        relative_to: ConstraintFrame,
        apply_at_center_of_mass: bool,
    },
    Torque {
        torque: Vec3,
        relative_to: ConstraintFrame,
    },
    LineForce {
        magnitude: f32,
        #[serde(deserialize_with = "unlimited")]
        max_force: f32,
        apply_at_center_of_mass: bool,
        inverse_square_law: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum VelocityMode {
    #[default]
    Vector,
    Line,
    Plane,
}

impl VelocityMode {
    pub const fn wire_id(self) -> u8 {
        match self {
            Self::Vector => 0,
            Self::Line => 1,
            Self::Plane => 2,
        }
    }
    pub const fn from_wire_id(value: u8) -> Self {
        match value {
            1 => Self::Line,
            2 => Self::Plane,
            _ => Self::Vector,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConstraintComponent {
    pub base: ConstraintBase,
    pub body: ConstraintBody,
}

impl ConstraintComponent {
    pub fn for_class(class: ClassId) -> Option<Self> {
        let body = match class {
            ClassId::BallSocketConstraint => ConstraintBody::BallSocket {
                limits_enabled: false,
                upper_angle: 45.0,
                twist_limits_enabled: false,
                twist_lower_angle: -45.0,
                twist_upper_angle: 45.0,
                restitution: 0.0,
                radius: 0.042,
            },
            ClassId::HingeConstraint => ConstraintBody::Hinge {
                limits: ConstraintLimits::default(),
                actuator: ConstraintActuator::default(),
                radius: 0.042,
            },
            ClassId::RodConstraint => ConstraintBody::Rod {
                length: 1.5,
                thickness: 0.042,
                limit_angle_0: 0.0,
                limit_angle_1: 0.0,
                limits_enabled: false,
            },
            ClassId::RopeConstraint => ConstraintBody::Rope {
                length: 1.5,
                thickness: 0.014,
                restitution: 0.0,
                winch_enabled: false,
                winch_target: 0.0,
                winch_speed: 0.0,
                winch_force: 0.0,
            },
            ClassId::SpringConstraint => ConstraintBody::Spring {
                free_length: 0.5,
                stiffness: 200.0,
                damping: 21.952,
                max_force: f32::INFINITY,
                limits_enabled: false,
                min_length: 0.0,
                max_length: 3.0,
                coils: 3.0,
                radius: 0.056,
                thickness: 0.028,
            },
            ClassId::PrismaticConstraint => ConstraintBody::Prismatic {
                limits: ConstraintLimits {
                    lower: -1.5,
                    upper: 1.5,
                    ..ConstraintLimits::default()
                },
                actuator: ConstraintActuator::default(),
                size: 0.25,
            },
            ClassId::CylindricalConstraint => ConstraintBody::Cylindrical {
                slide_limits: ConstraintLimits {
                    lower: -1.5,
                    upper: 1.5,
                    ..ConstraintLimits::default()
                },
                slide_actuator: ConstraintActuator::default(),
                angular_limits: ConstraintLimits::default(),
                angular_actuator: ConstraintActuator::default(),
                world_limits_enabled: false,
                inclination_angle: 0.0,
                size: 0.25,
            },
            ClassId::UniversalConstraint => ConstraintBody::Universal {
                limits_enabled: false,
                max_angle: 45.0,
                restitution: 0.0,
                radius: 0.042,
            },
            ClassId::TorsionSpringConstraint => ConstraintBody::TorsionSpring {
                stiffness: 344.2,
                damping: 86.05,
                max_torque: f32::INFINITY,
                max_angular_acceleration: f32::INFINITY,
                restitution: 0.0,
                coils: 4.0,
                radius: 0.056,
            },
            ClassId::PlaneConstraint => ConstraintBody::Plane,
            ClassId::AlignPosition => ConstraintBody::AlignPosition {
                mode: AlignMode::TwoAttachment,
                position: Vec3::ZERO,
                max_force: 60_000.0,
                max_velocity: f32::INFINITY,
                responsiveness: 10.0,
                rigidity_enabled: false,
                apply_at_center_of_mass: false,
                reaction_force_enabled: false,
            },
            ClassId::AlignOrientation => ConstraintBody::AlignOrientation {
                mode: AlignMode::TwoAttachment,
                align_type: OrientationAlignType::AllAxes,
                transform: (Vec3::ZERO, Quat::IDENTITY),
                primary_axis_only: false,
                max_torque: 17_210.4,
                max_angular_velocity: f32::INFINITY,
                responsiveness: 10.0,
                rigidity_enabled: false,
                reaction_torque_enabled: false,
            },
            ClassId::LinearVelocity => ConstraintBody::LinearVelocity {
                vector: Vec3::ZERO,
                relative_to: ConstraintFrame::World,
                max_force: f32::INFINITY,
                mode: VelocityMode::Vector,
                line_direction: Vec3::X,
                line_velocity: 0.0,
                plane_velocity: [0.0, 0.0],
            },
            ClassId::AngularVelocity => ConstraintBody::AngularVelocity {
                vector: Vec3::ZERO,
                relative_to: ConstraintFrame::World,
                max_torque: f32::INFINITY,
                reaction_torque_enabled: false,
            },
            ClassId::VectorForce => ConstraintBody::VectorForce {
                force: Vec3::ZERO,
                relative_to: ConstraintFrame::Attachment0,
                apply_at_center_of_mass: false,
            },
            ClassId::Torque => ConstraintBody::Torque {
                torque: Vec3::ZERO,
                relative_to: ConstraintFrame::Attachment0,
            },
            ClassId::LineForce => ConstraintBody::LineForce {
                magnitude: 0.0,
                max_force: f32::INFINITY,
                apply_at_center_of_mass: false,
                inverse_square_law: false,
            },
            _ => return None,
        };
        Some(Self {
            base: ConstraintBase::default(),
            body,
        })
    }

    pub fn is_force(&self) -> bool {
        matches!(
            self.body,
            ConstraintBody::AlignPosition { .. }
                | ConstraintBody::AlignOrientation { .. }
                | ConstraintBody::LinearVelocity { .. }
                | ConstraintBody::AngularVelocity { .. }
                | ConstraintBody::VectorForce { .. }
                | ConstraintBody::Torque { .. }
                | ConstraintBody::LineForce { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartLinkComponent {
    pub kind: PartLinkKind,
    pub object0: Option<InstanceId>,
    pub object1: Option<InstanceId>,
    pub enabled: bool,
    pub captured: Option<(Vec3, Quat)>,
}

impl PartLinkComponent {
    pub fn for_class(class: ClassId) -> Option<Self> {
        let kind = match class {
            ClassId::Weld => PartLinkKind::Weld,
            ClassId::NoCollisionConstraint => PartLinkKind::NoCollision,
            _ => return None,
        };
        Some(Self {
            kind,
            object0: None,
            object1: None,
            enabled: true,
            captured: None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PartLinkKind {
    Weld,
    NoCollision,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum JointKind {
    Motor6D,
    Socket,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JointComponent {
    pub kind: JointKind,
    pub object0: Option<InstanceId>,
    pub object1: Option<InstanceId>,
    pub c0_position: Vec3,
    pub c0_rotation: Quat,
    pub c1_position: Vec3,
    pub c1_rotation: Quat,
    pub desired_angle: f32,
    pub max_velocity: f32,
    pub transform_position: Vec3,
    pub transform_rotation: Quat,
    pub enabled: bool,
}

impl JointComponent {
    pub fn new(kind: JointKind) -> Self {
        Self {
            kind,
            object0: None,
            object1: None,
            c0_position: Vec3::ZERO,
            c0_rotation: Quat::IDENTITY,
            c1_position: Vec3::ZERO,
            c1_rotation: Quat::IDENTITY,
            desired_angle: 0.0,
            max_velocity: 0.0,
            transform_position: Vec3::ZERO,
            transform_rotation: Quat::IDENTITY,
            enabled: true,
        }
    }
}
