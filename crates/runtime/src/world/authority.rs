use glam::Vec3;

use crate::instance::object::NetworkOwner;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SimulationAuthority {
    #[default]
    Standalone,
    Server,
    Client(i64),
}

impl SimulationAuthority {
    pub fn simulates(self, owner: NetworkOwner) -> bool {
        match self {
            Self::Standalone => true,
            Self::Server => owner == NetworkOwner::Server,
            Self::Client(player) => owner == NetworkOwner::Player(player),
        }
    }

    pub fn assigns_ownership(self) -> bool {
        !matches!(self, Self::Client(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemoteImpulse {
    pub body: u64,
    pub owner: NetworkOwner,
    pub delta_velocity: Vec3,
    pub delta_rot_velocity: Vec3,
}
