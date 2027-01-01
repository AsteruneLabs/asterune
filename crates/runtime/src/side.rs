use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};

pub const RUNS_ON_AUTO: u8 = 0;
pub const RUNS_ON_SERVER: u8 = 1;
pub const RUNS_ON_CLIENT: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Server,
    Client,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Inert {
    Shared,
    Contradicts { home: Side },
    NotAScript,
}

impl Inert {
    pub fn explain(self) -> &'static str {
        match self {
            Self::Shared => "a Script in Shared never runs: Shared holds modules to require",
            Self::Contradicts { home: Side::Server } => {
                "RunsOn is Client, but Server never reaches clients: move the Script to Client"
            }
            Self::Contradicts { home: Side::Client } => {
                "RunsOn is Server, but code in a client home runs on clients: move the Script to Server"
            }
            Self::NotAScript => "not a Script",
        }
    }
}

pub fn script_side(arena: &InstanceArena, id: InstanceId) -> Result<Side, Inert> {
    side(arena, id)
}

pub fn reaches_clients(arena: &InstanceArena, id: InstanceId) -> bool {
    side(arena, id) == Ok(Side::Client)
}

fn side(arena: &InstanceArena, id: InstanceId) -> Result<Side, Inert> {
    let node = arena.get(id).ok_or(Inert::NotAScript)?;
    if node.class != ClassId::Script {
        return Err(Inert::NotAScript);
    }
    let runs_on = match &node.component {
        InstanceComponent::Script(script) => script.runs_on,
        _ => RUNS_ON_AUTO,
    };
    let home = |side: Side| match (side, runs_on) {
        (_, RUNS_ON_AUTO) | (Side::Server, RUNS_ON_SERVER) | (Side::Client, RUNS_ON_CLIENT) => {
            Ok(side)
        }
        _ => Err(Inert::Contradicts { home: side }),
    };
    let mut cursor = node.parent;
    while let Some(current) = cursor {
        let Some(ancestor) = arena.get(current) else {
            break;
        };
        match ancestor.class {
            ClassId::Server => return home(Side::Server),
            ClassId::Client | ClassId::EngineUI => return home(Side::Client),
            ClassId::Shared => return Err(Inert::Shared),
            ClassId::PlayerUI => {
                let parent = ancestor
                    .parent
                    .and_then(|parent| arena.get(parent))
                    .map(|parent| parent.class);
                if parent == Some(ClassId::Player) {
                    return home(Side::Client);
                }
                cursor = ancestor.parent;
            }
            _ => cursor = ancestor.parent,
        }
    }
    Ok(match runs_on {
        RUNS_ON_CLIENT => Side::Client,
        _ => Side::Server,
    })
}
