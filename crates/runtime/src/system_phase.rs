use crate::instance::{ClassId, InstanceArena, InstanceId};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum SystemPhase {
    BeforeAnimation,
    BeforeSimulation,
    Parallel,
    Update,
    Render,
    PhysicsStep,
    AfterPhysicsStep,
}

impl SystemPhase {
    pub const ALL: [SystemPhase; 7] = [
        SystemPhase::BeforeAnimation,
        SystemPhase::BeforeSimulation,
        SystemPhase::Parallel,
        SystemPhase::PhysicsStep,
        SystemPhase::AfterPhysicsStep,
        SystemPhase::Update,
        SystemPhase::Render,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            SystemPhase::BeforeAnimation => "BeforeAnimation",
            SystemPhase::BeforeSimulation => "BeforeSimulation",
            SystemPhase::Parallel => "Parallel",
            SystemPhase::Update => "Update",
            SystemPhase::Render => "Render",
            SystemPhase::PhysicsStep => "PhysicsStep",
            SystemPhase::AfterPhysicsStep => "AfterPhysicsStep",
        }
    }

    #[doc(hidden)]
    pub fn from_option(name: &str) -> Option<Self> {
        match name {
            "BeforeAnimation" => Some(SystemPhase::BeforeAnimation),
            "BeforeSimulation" => Some(SystemPhase::BeforeSimulation),
            "Update" => Some(SystemPhase::Update),
            "Render" => Some(SystemPhase::Render),
            "PhysicsStep" => Some(SystemPhase::PhysicsStep),
            "AfterPhysicsStep" => Some(SystemPhase::AfterPhysicsStep),
            _ => None,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            SystemPhase::BeforeAnimation => 0,
            SystemPhase::BeforeSimulation => 1,
            SystemPhase::Parallel => 2,
            SystemPhase::Update => 3,
            SystemPhase::Render => 4,
            SystemPhase::PhysicsStep => 5,
            SystemPhase::AfterPhysicsStep => 6,
        }
    }

    pub fn stage(self) -> crate::schedule::Stage {
        use crate::schedule::Stage;
        match self {
            SystemPhase::BeforeAnimation => Stage::BeforeAnimation,
            SystemPhase::BeforeSimulation => Stage::BeforeSimulation,
            SystemPhase::Parallel => Stage::Parallel,
            SystemPhase::Update => Stage::Update,
            SystemPhase::Render => Stage::Render,
            SystemPhase::PhysicsStep | SystemPhase::AfterPhysicsStep => Stage::Simulation,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemPlace {
    Server,
    Client,
    Template,
}

pub const INERT_SYSTEM: &str = "a System runs in Server or Client";

pub fn system_place(arena: &InstanceArena, id: InstanceId) -> Option<SystemPlace> {
    let mut cursor = arena.get(id)?.parent;
    while let Some(current) = cursor {
        let node = arena.get(current)?;
        match node.class {
            ClassId::Server => return Some(SystemPlace::Server),
            ClassId::Client => return Some(SystemPlace::Client),
            _ => cursor = node.parent,
        }
    }
    None
}
