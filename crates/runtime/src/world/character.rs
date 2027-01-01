use glam::Vec3;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum CharacterStateType {
    FallingDown = 0,
    Ragdoll = 1,
    GettingUp = 2,
    Jumping = 3,
    Swimming = 4,
    #[default]
    Freefall = 5,
    Flying = 6,
    Landed = 7,
    Running = 8,
    RunningNoPhysics = 10,
    StrafingNoPhysics = 11,
    Climbing = 12,
    Seated = 13,
    PlatformStanding = 14,
    Dead = 15,
    Physics = 16,
    None = 18,
}

impl CharacterStateType {
    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::FallingDown,
            1 => Self::Ragdoll,
            2 => Self::GettingUp,
            3 => Self::Jumping,
            4 => Self::Swimming,
            5 => Self::Freefall,
            6 => Self::Flying,
            7 => Self::Landed,
            8 => Self::Running,
            10 => Self::RunningNoPhysics,
            11 => Self::StrafingNoPhysics,
            12 => Self::Climbing,
            13 => Self::Seated,
            14 => Self::PlatformStanding,
            15 => Self::Dead,
            16 => Self::Physics,
            18 => Self::None,
            _ => return None,
        })
    }

    pub const fn value(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlInput {
    pub direction: Vec3,
    pub camera_relative: bool,
}
