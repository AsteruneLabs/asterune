use asterune_platform::time::Instant;
use std::sync::OnceLock;

use Access::{Read, Write};
use HostSystem as H;
use ScriptSystem as S;
use WorldSystem as W;

use crate::WorldRef;
use crate::instance::ComponentClass;
use crate::world::SimulationAuthority;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    Input,
    Events,
    BeforeAnimation,
    Animation,
    Timers,
    BeforeSimulation,
    Parallel,
    Sync,
    Simulation,
    Update,
    Interaction,
    Replication,
    Render,
}

impl Stage {
    pub const ALL: [Stage; 13] = [
        Stage::Input,
        Stage::Events,
        Stage::BeforeAnimation,
        Stage::Animation,
        Stage::Timers,
        Stage::BeforeSimulation,
        Stage::Parallel,
        Stage::Sync,
        Stage::Simulation,
        Stage::Update,
        Stage::Interaction,
        Stage::Replication,
        Stage::Render,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Input => "Input",
            Stage::Events => "Events",
            Stage::BeforeAnimation => "BeforeAnimation",
            Stage::Animation => "Animation",
            Stage::Timers => "Timers",
            Stage::BeforeSimulation => "BeforeSimulation",
            Stage::Parallel => "Parallel",
            Stage::Sync => "Sync",
            Stage::Simulation => "Simulation",
            Stage::Update => "Update",
            Stage::Interaction => "Interaction",
            Stage::Replication => "Replication",
            Stage::Render => "Render",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hosts {
    client: bool,
    server: bool,
}

impl Hosts {
    pub const CLIENT: Hosts = Hosts {
        client: true,
        server: false,
    };
    pub const SERVER: Hosts = Hosts {
        client: false,
        server: true,
    };
    pub const BOTH: Hosts = Hosts {
        client: true,
        server: true,
    };

    pub fn client(self) -> bool {
        self.client
    }

    pub fn server(self) -> bool {
        self.server
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Client,
    Server,
    Solo,
}

impl Role {
    pub fn runs(self, hosts: Hosts) -> bool {
        match self {
            Role::Client => hosts.client,
            Role::Server => hosts.server,
            Role::Solo => hosts.client || hosts.server,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScriptSystem {
    RefreshStats,
    ComponentDefinitions,
    InstanceEvents,
    StartScripts,
    Sounds,
    Videos,
    PreAnimationSignal,
    PreAnimationSystems,
    Animations,
    Tweens,
    CameraInterpolation,
    Jobs,
    Clock,
    TimedDestroys,
    Sleepers,
    Deferred,
    PreSimulationSignal,
    PreSimulationSystems,
    ParallelPhase,
    Resynchronize,
    Touches,
    PostSimulationSignal,
    PostSimulationSystems,
    PhysicsStep,
    AfterPhysicsStep,
    LateDeferred,
    RequestExpiry,
    ChildWaits,
    ComponentLifecycle,
    ProximityPrompts,
    InteractionEvents,
    LocalRemotes,
    SettleInvocations,
    CameraBehaviours,
    PreRenderSignal,
    PreRenderSystems,
    RenderEvents,
}

impl ScriptSystem {
    pub fn entity_phase(self) -> Option<crate::system_phase::SystemPhase> {
        use crate::system_phase::SystemPhase as P;
        match self {
            ScriptSystem::PreAnimationSystems => Some(P::BeforeAnimation),
            ScriptSystem::PreSimulationSystems => Some(P::BeforeSimulation),
            ScriptSystem::ParallelPhase => Some(P::Parallel),
            ScriptSystem::PostSimulationSystems => Some(P::Update),
            ScriptSystem::PreRenderSystems => Some(P::Render),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorldSystem {
    Bindings,
    Constraints,
    Assemblies,
    Ownership,
    Controllers,
    Physics,
    WeldOffsets,
    Explosions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostSystem {
    ClientInput,
    NetworkPoll,
    GuiFocus,
    RemoteInterpolation,
    CameraBrain,
    ServerCommands,
    MotionBaseline,
    AuthoredMotion,
    WorldSubsteps,
    RemoteImpulses,
    LateMotionBaseline,
    LateAuthoredMotion,
    ClientRemotes,
    ServiceRequests,
    Lifecycle,
    ServerReplication,
    Broadcast,
    ClientReplication,
    PlaceRequests,
    CoreRequests,
    ScriptCamera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineSystem {
    Script(ScriptSystem),
    World(WorldSystem),
    Host(HostSystem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    Class(ComponentClass),
    Tree,
    Astra,
    Scheduler,
    Solver,
    Ownership,
    Contacts,
    Character,
    Network,
    Camera,
    MotionBaseline,
    Components,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read(Data),
    Write(Data),
}

pub struct SystemSpec {
    pub system: EngineSystem,
    pub stage: Stage,
    pub after: &'static [EngineSystem],
    pub hosts: Hosts,
    pub label: &'static str,
    pub touches: &'static [Access],
}

const fn s(system: ScriptSystem) -> EngineSystem {
    EngineSystem::Script(system)
}
const fn w(system: WorldSystem) -> EngineSystem {
    EngineSystem::World(system)
}
const fn h(system: HostSystem) -> EngineSystem {
    EngineSystem::Host(system)
}

pub const FRAME: &[SystemSpec] = &[
    SystemSpec {
        system: h(H::ClientInput),
        stage: Stage::Input,
        after: &[],
        hosts: Hosts::CLIENT,
        label: "client input",
        touches: &[Write(Data::Character), Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::NetworkPoll),
        stage: Stage::Input,
        after: &[h(H::ClientInput)],
        hosts: Hosts::CLIENT,
        label: "network poll",
        touches: &[Write(Data::Network), Write(Data::Tree), Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::GuiFocus),
        stage: Stage::Input,
        after: &[h(H::NetworkPoll)],
        hosts: Hosts::CLIENT,
        label: "gui focus",
        touches: &[Write(Data::Class(ComponentClass::Gui))],
    },
    SystemSpec {
        system: h(H::RemoteInterpolation),
        stage: Stage::Input,
        after: &[h(H::NetworkPoll)],
        hosts: Hosts::CLIENT,
        label: "remote interpolation",
        touches: &[
            Read(Data::Network),
            Write(Data::Class(ComponentClass::Object)),
        ],
    },
    SystemSpec {
        system: h(H::ServerCommands),
        stage: Stage::Input,
        after: &[],
        hosts: Hosts::SERVER,
        label: "server commands",
        touches: &[
            Write(Data::Network),
            Write(Data::Tree),
            Write(Data::Astra),
            Write(Data::MotionBaseline),
        ],
    },
    SystemSpec {
        system: h(H::MotionBaseline),
        stage: Stage::Events,
        after: &[],
        hosts: Hosts::SERVER,
        label: "motion baseline",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::MotionBaseline),
        ],
    },
    SystemSpec {
        system: s(S::RefreshStats),
        stage: Stage::Events,
        after: &[],
        hosts: Hosts::BOTH,
        label: "stats",
        touches: &[Read(Data::Tree)],
    },
    SystemSpec {
        system: s(S::ComponentDefinitions),
        stage: Stage::Events,
        after: &[],
        hosts: Hosts::BOTH,
        label: "component definitions",
        touches: &[
            Read(Data::Class(ComponentClass::Definition)),
            Write(Data::Components),
        ],
    },
    SystemSpec {
        system: s(S::InstanceEvents),
        stage: Stage::Events,
        after: &[s(S::ComponentDefinitions)],
        hosts: Hosts::BOTH,
        label: "instance events",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::StartScripts),
        stage: Stage::Events,
        after: &[s(S::InstanceEvents)],
        hosts: Hosts::BOTH,
        label: "start scripts",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::Sounds),
        stage: Stage::Events,
        after: &[s(S::StartScripts)],
        hosts: Hosts::BOTH,
        label: "sounds",
        touches: &[
            Write(Data::Class(ComponentClass::Sound)),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: s(S::Videos),
        stage: Stage::Events,
        after: &[s(S::Sounds)],
        hosts: Hosts::BOTH,
        label: "videos",
        touches: &[Write(Data::Class(ComponentClass::Gui)), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PreAnimationSignal),
        stage: Stage::BeforeAnimation,
        after: &[],
        hosts: Hosts::BOTH,
        label: "BeforeAnimation",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PreAnimationSystems),
        stage: Stage::BeforeAnimation,
        after: &[s(S::PreAnimationSignal)],
        hosts: Hosts::BOTH,
        label: "BeforeAnimation systems",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::Animations),
        stage: Stage::Animation,
        after: &[],
        hosts: Hosts::BOTH,
        label: "animations",
        touches: &[
            Write(Data::Class(ComponentClass::PhysicsBinding)),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: s(S::Tweens),
        stage: Stage::Animation,
        after: &[s(S::Animations)],
        hosts: Hosts::BOTH,
        label: "tweens",
        touches: &[
            Write(Data::Class(ComponentClass::Object)),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: s(S::CameraInterpolation),
        stage: Stage::Animation,
        after: &[s(S::Tweens)],
        hosts: Hosts::BOTH,
        label: "camera interpolation",
        touches: &[
            Write(Data::Class(ComponentClass::Camera)),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: s(S::Jobs),
        stage: Stage::Animation,
        after: &[s(S::CameraInterpolation)],
        hosts: Hosts::BOTH,
        label: "jobs",
        touches: &[Write(Data::Character), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::Clock),
        stage: Stage::Timers,
        after: &[],
        hosts: Hosts::BOTH,
        label: "clock",
        touches: &[Write(Data::Scheduler)],
    },
    SystemSpec {
        system: s(S::TimedDestroys),
        stage: Stage::Timers,
        after: &[s(S::Clock)],
        hosts: Hosts::BOTH,
        label: "timed destroys",
        touches: &[Write(Data::Scheduler), Write(Data::Tree)],
    },
    SystemSpec {
        system: s(S::Sleepers),
        stage: Stage::Timers,
        after: &[s(S::TimedDestroys)],
        hosts: Hosts::BOTH,
        label: "sleepers",
        touches: &[Write(Data::Scheduler), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::Deferred),
        stage: Stage::Timers,
        after: &[s(S::Sleepers)],
        hosts: Hosts::BOTH,
        label: "deferred",
        touches: &[Write(Data::Scheduler), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PreSimulationSignal),
        stage: Stage::BeforeSimulation,
        after: &[],
        hosts: Hosts::BOTH,
        label: "BeforeSimulation",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PreSimulationSystems),
        stage: Stage::BeforeSimulation,
        after: &[s(S::PreSimulationSignal)],
        hosts: Hosts::BOTH,
        label: "BeforeSimulation systems",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::ParallelPhase),
        stage: Stage::Parallel,
        after: &[],
        hosts: Hosts::BOTH,
        label: "parallel phase",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::Resynchronize),
        stage: Stage::Sync,
        after: &[],
        hosts: Hosts::BOTH,
        label: "resynchronize",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::AuthoredMotion),
        stage: Stage::Sync,
        after: &[s(S::Resynchronize)],
        hosts: Hosts::SERVER,
        label: "authored motion",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::MotionBaseline),
            Write(Data::Network),
        ],
    },
    SystemSpec {
        system: h(H::WorldSubsteps),
        stage: Stage::Simulation,
        after: &[],
        hosts: Hosts::CLIENT,
        label: "world substeps",
        touches: &[
            Write(Data::Character),
            Write(Data::Class(ComponentClass::Object)),
        ],
    },
    SystemSpec {
        system: w(W::Bindings),
        stage: Stage::Simulation,
        after: &[h(H::WorldSubsteps)],
        hosts: Hosts::BOTH,
        label: "bindings",
        touches: &[
            Read(Data::Tree),
            Write(Data::Class(ComponentClass::PhysicsBinding)),
        ],
    },
    SystemSpec {
        system: w(W::Constraints),
        stage: Stage::Simulation,
        after: &[w(W::Bindings)],
        hosts: Hosts::BOTH,
        label: "constraints",
        touches: &[Read(Data::Class(ComponentClass::PhysicsBinding))],
    },
    SystemSpec {
        system: w(W::Assemblies),
        stage: Stage::Simulation,
        after: &[w(W::Constraints)],
        hosts: Hosts::BOTH,
        label: "assemblies",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::Ownership),
        ],
    },
    SystemSpec {
        system: w(W::Ownership),
        stage: Stage::Simulation,
        after: &[w(W::Assemblies)],
        hosts: Hosts::BOTH,
        label: "ownership",
        touches: &[
            Write(Data::Ownership),
            Write(Data::Class(ComponentClass::Object)),
        ],
    },
    SystemSpec {
        system: s(S::PhysicsStep),
        stage: Stage::Simulation,
        after: &[w(W::Ownership)],
        hosts: Hosts::BOTH,
        label: "PhysicsStep",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: w(W::Controllers),
        stage: Stage::Simulation,
        after: &[s(S::PhysicsStep)],
        hosts: Hosts::BOTH,
        label: "character controllers",
        touches: &[
            Read(Data::Ownership),
            Write(Data::Character),
            Write(Data::Class(ComponentClass::Object)),
        ],
    },
    SystemSpec {
        system: w(W::Physics),
        stage: Stage::Simulation,
        after: &[w(W::Controllers)],
        hosts: Hosts::BOTH,
        label: "physics",
        touches: &[
            Write(Data::Solver),
            Write(Data::Contacts),
            Write(Data::Class(ComponentClass::Object)),
        ],
    },
    SystemSpec {
        system: s(S::AfterPhysicsStep),
        stage: Stage::Simulation,
        after: &[w(W::Physics)],
        hosts: Hosts::BOTH,
        label: "AfterPhysicsStep",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: w(W::WeldOffsets),
        stage: Stage::Simulation,
        after: &[s(S::AfterPhysicsStep)],
        hosts: Hosts::BOTH,
        label: "weld offsets",
        touches: &[Write(Data::Class(ComponentClass::PhysicsBinding))],
    },
    SystemSpec {
        system: w(W::Explosions),
        stage: Stage::Simulation,
        after: &[w(W::WeldOffsets)],
        hosts: Hosts::BOTH,
        label: "explosions",
        touches: &[
            Write(Data::Class(ComponentClass::Explosion)),
            Write(Data::Character),
            Write(Data::Tree),
        ],
    },
    SystemSpec {
        system: h(H::RemoteImpulses),
        stage: Stage::Simulation,
        after: &[w(W::Explosions)],
        hosts: Hosts::SERVER,
        label: "remote impulses",
        touches: &[Write(Data::Network)],
    },
    SystemSpec {
        system: h(H::LateMotionBaseline),
        stage: Stage::Simulation,
        after: &[w(W::Explosions)],
        hosts: Hosts::SERVER,
        label: "late motion baseline",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::MotionBaseline),
        ],
    },
    SystemSpec {
        system: s(S::Touches),
        stage: Stage::Simulation,
        after: &[w(W::Explosions), h(H::LateMotionBaseline)],
        hosts: Hosts::BOTH,
        label: "touches",
        touches: &[Write(Data::Contacts), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PostSimulationSignal),
        stage: Stage::Update,
        after: &[],
        hosts: Hosts::BOTH,
        label: "Update",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PostSimulationSystems),
        stage: Stage::Update,
        after: &[s(S::PostSimulationSignal)],
        hosts: Hosts::BOTH,
        label: "Update systems",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::LateDeferred),
        stage: Stage::Interaction,
        after: &[],
        hosts: Hosts::BOTH,
        label: "late deferred",
        touches: &[Write(Data::Scheduler), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::RequestExpiry),
        stage: Stage::Interaction,
        after: &[s(S::LateDeferred)],
        hosts: Hosts::BOTH,
        label: "request expiry",
        touches: &[Read(Data::Scheduler), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::ChildWaits),
        stage: Stage::Interaction,
        after: &[s(S::RequestExpiry)],
        hosts: Hosts::BOTH,
        label: "child waits",
        touches: &[Read(Data::Tree), Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::ComponentLifecycle),
        stage: Stage::Interaction,
        after: &[s(S::ChildWaits)],
        hosts: Hosts::BOTH,
        label: "component lifecycle",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: s(S::ProximityPrompts),
        stage: Stage::Interaction,
        after: &[s(S::ComponentLifecycle)],
        hosts: Hosts::BOTH,
        label: "proximity prompts",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: s(S::InteractionEvents),
        stage: Stage::Interaction,
        after: &[s(S::ProximityPrompts)],
        hosts: Hosts::BOTH,
        label: "interaction events",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::LocalRemotes),
        stage: Stage::Interaction,
        after: &[s(S::InteractionEvents)],
        hosts: Hosts::SERVER,
        label: "local remotes",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::SettleInvocations),
        stage: Stage::Interaction,
        after: &[s(S::LocalRemotes)],
        hosts: Hosts::BOTH,
        label: "settle invocations",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::LateAuthoredMotion),
        stage: Stage::Interaction,
        after: &[s(S::SettleInvocations)],
        hosts: Hosts::SERVER,
        label: "late authored motion",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::MotionBaseline),
            Write(Data::Network),
        ],
    },
    SystemSpec {
        system: h(H::ClientRemotes),
        stage: Stage::Interaction,
        after: &[s(S::SettleInvocations)],
        hosts: Hosts::CLIENT,
        label: "client remotes",
        touches: &[Read(Data::Astra), Write(Data::Network)],
    },
    SystemSpec {
        system: h(H::ServiceRequests),
        stage: Stage::Interaction,
        after: &[h(H::LateAuthoredMotion)],
        hosts: Hosts::SERVER,
        label: "service requests",
        touches: &[Write(Data::Network), Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::Lifecycle),
        stage: Stage::Interaction,
        after: &[h(H::ServiceRequests)],
        hosts: Hosts::SERVER,
        label: "lifecycle",
        touches: &[
            Write(Data::Character),
            Write(Data::Tree),
            Write(Data::Network),
            Write(Data::Astra),
        ],
    },
    SystemSpec {
        system: h(H::ServerReplication),
        stage: Stage::Replication,
        after: &[],
        hosts: Hosts::SERVER,
        label: "server replication",
        touches: &[Write(Data::Network)],
    },
    SystemSpec {
        system: h(H::Broadcast),
        stage: Stage::Replication,
        after: &[h(H::ServerReplication)],
        hosts: Hosts::SERVER,
        label: "broadcast",
        touches: &[Write(Data::Network)],
    },
    SystemSpec {
        system: h(H::ClientReplication),
        stage: Stage::Replication,
        after: &[],
        hosts: Hosts::CLIENT,
        label: "client replication",
        touches: &[Read(Data::Character), Write(Data::Network)],
    },
    SystemSpec {
        system: h(H::PlaceRequests),
        stage: Stage::Render,
        after: &[],
        hosts: Hosts::CLIENT,
        label: "place requests",
        touches: &[Write(Data::Tree), Write(Data::Network)],
    },
    SystemSpec {
        system: s(S::CameraBehaviours),
        stage: Stage::Render,
        after: &[h(H::PlaceRequests)],
        hosts: Hosts::CLIENT,
        label: "camera behaviours",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::CameraBrain),
        stage: Stage::Render,
        after: &[s(S::CameraBehaviours)],
        hosts: Hosts::CLIENT,
        label: "camera brain",
        touches: &[
            Read(Data::Class(ComponentClass::Object)),
            Write(Data::Class(ComponentClass::Camera)),
        ],
    },
    SystemSpec {
        system: s(S::PreRenderSignal),
        stage: Stage::Render,
        after: &[h(H::CameraBrain)],
        hosts: Hosts::CLIENT,
        label: "Render",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::PreRenderSystems),
        stage: Stage::Render,
        after: &[s(S::PreRenderSignal)],
        hosts: Hosts::CLIENT,
        label: "Render systems",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: s(S::RenderEvents),
        stage: Stage::Render,
        after: &[s(S::PreRenderSystems)],
        hosts: Hosts::CLIENT,
        label: "render events",
        touches: &[Write(Data::Astra)],
    },
    SystemSpec {
        system: h(H::CoreRequests),
        stage: Stage::Render,
        after: &[s(S::RenderEvents)],
        hosts: Hosts::CLIENT,
        label: "core requests",
        touches: &[Write(Data::Astra), Write(Data::Class(ComponentClass::Gui))],
    },
    SystemSpec {
        system: h(H::ScriptCamera),
        stage: Stage::Render,
        after: &[h(H::CoreRequests)],
        hosts: Hosts::CLIENT,
        label: "script camera",
        touches: &[
            Read(Data::Class(ComponentClass::Camera)),
            Write(Data::Camera),
        ],
    },
];

impl EngineSystem {
    pub const COUNT: usize = FRAME.len();

    pub fn index(self) -> usize {
        FRAME
            .iter()
            .position(|spec| spec.system == self)
            .expect("every engine system is declared in FRAME")
    }

    pub fn spec(self) -> &'static SystemSpec {
        &FRAME[self.index()]
    }

    pub fn label(self) -> &'static str {
        self.spec().label
    }

    pub fn stage(self) -> Stage {
        self.spec().stage
    }
}

fn order_rows() -> &'static [usize] {
    static ORDER: OnceLock<Vec<usize>> = OnceLock::new();
    ORDER.get_or_init(|| sort(FRAME).expect("the frame's system graph is acyclic"))
}

pub fn frame_order() -> impl Iterator<Item = EngineSystem> {
    order_rows().iter().map(|&row| FRAME[row].system)
}

pub(crate) fn world_step_order() -> &'static [WorldSystem] {
    static ORDER: OnceLock<Vec<WorldSystem>> = OnceLock::new();
    ORDER.get_or_init(|| {
        frame_order()
            .filter_map(|system| match system {
                EngineSystem::World(world) => Some(world),
                _ => None,
            })
            .collect()
    })
}

fn sort(table: &[SystemSpec]) -> Result<Vec<usize>, EngineSystem> {
    let index = |system: EngineSystem| {
        table
            .iter()
            .position(|spec| spec.system == system)
            .unwrap_or_else(|| panic!("{system:?} follows a system the table does not declare"))
    };
    let edges: Vec<Vec<usize>> = table
        .iter()
        .map(|spec| spec.after.iter().map(|&before| index(before)).collect())
        .collect();
    let mut waiting: Vec<usize> = edges.iter().map(Vec::len).collect();
    let mut placed = vec![false; table.len()];
    let mut order = Vec::with_capacity(table.len());
    while order.len() < table.len() {
        let Some(next) = (0..table.len()).find(|&row| !placed[row] && waiting[row] == 0) else {
            let stuck = (0..table.len())
                .find(|&row| !placed[row])
                .expect("rows remain");
            return Err(table[stuck].system);
        };
        placed[next] = true;
        order.push(next);
        for (row, before) in edges.iter().enumerate() {
            if !placed[row] {
                waiting[row] -= before.iter().filter(|&&edge| edge == next).count();
            }
        }
    }
    Ok(order)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemTimings([f32; EngineSystem::COUNT]);

impl Default for SystemTimings {
    fn default() -> Self {
        Self([0.0; EngineSystem::COUNT])
    }
}

impl SystemTimings {
    pub fn get(&self, system: EngineSystem) -> f32 {
        self.0[system.index()]
    }

    pub fn set(&mut self, system: EngineSystem, ms: f32) {
        self.0[system.index()] = ms;
    }

    pub fn rows(&self) -> impl Iterator<Item = (EngineSystem, f32)> + '_ {
        FRAME.iter().zip(self.0).map(|(spec, ms)| (spec.system, ms))
    }

    pub fn stage(&self, stage: Stage) -> f32 {
        FRAME
            .iter()
            .zip(self.0)
            .filter(|(spec, _)| spec.stage == stage)
            .map(|(_, ms)| ms)
            .sum()
    }

    pub fn sum(&self, mut matches: impl FnMut(EngineSystem) -> bool) -> f32 {
        FRAME
            .iter()
            .zip(self.0)
            .filter(|(spec, _)| matches(spec.system))
            .map(|(_, ms)| ms)
            .sum()
    }

    pub fn total(&self) -> f32 {
        self.0.iter().sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldStep {
    pub dt: f32,
    pub authority: SimulationAuthority,
}

pub struct Frame {
    dt: f32,
    role: Role,
    simulates: bool,
    world_step: Option<WorldStep>,
    first: Stage,
    last: Stage,
    timings: SystemTimings,
    halted: bool,
}

impl Frame {
    pub fn new(dt: f32, role: Role) -> Self {
        Self {
            dt,
            role,
            simulates: true,
            world_step: None,
            first: Stage::Input,
            last: Stage::Render,
            timings: SystemTimings::default(),
            halted: false,
        }
    }

    pub fn scripts_only(dt: f32, role: Role) -> Self {
        Self {
            simulates: false,
            ..Self::new(dt, role)
        }
    }

    pub fn with_world_step(mut self, dt: f32, authority: SimulationAuthority) -> Self {
        self.world_step = Some(WorldStep { dt, authority });
        self
    }

    pub fn stages(mut self, first: Stage, last: Stage) -> Self {
        self.first = first;
        self.last = last;
        self
    }

    pub fn step_world(&mut self, dt: f32, authority: SimulationAuthority) {
        self.world_step = Some(WorldStep { dt, authority });
    }

    pub fn halt(&mut self) {
        self.halted = true;
    }

    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn world_step(&self) -> Option<WorldStep> {
        self.world_step
    }

    pub fn halted(&self) -> bool {
        self.halted
    }

    pub fn timings(&self) -> &SystemTimings {
        &self.timings
    }

    fn schedules(&self, spec: &SystemSpec) -> bool {
        spec.stage >= self.first
            && spec.stage <= self.last
            && (self.simulates || spec.stage != Stage::Simulation)
            && match spec.system {
                EngineSystem::World(_) => self.world_step.is_some(),
                _ => true,
            }
    }
}

pub trait ScriptRuntime {
    fn run_script_system(&self, system: ScriptSystem, frame: &mut Frame);

    fn wants_fixed_ticks(&self) -> bool;

    fn step_movement_modes(&self, _dt: f32) {}

    fn collect_between_frames(&self);

    fn record_frame_timings(&self, frame: &Frame, total_ms: f32);
}

pub trait FrameHost {
    fn scripts(&self) -> Option<&dyn ScriptRuntime>;

    fn world(&self) -> &WorldRef;

    fn run(&mut self, system: HostSystem, frame: &mut Frame);
}

pub fn run_frame<Host: FrameHost + ?Sized>(host: &mut Host, frame: &mut Frame) {
    let started = Instant::now();
    let mut mark = started;
    let native = host.world().borrow().native().is_some();
    {
        let mut world = host.world().borrow_mut();
        world.begin_frame_events();
        world.advance_clock(frame.dt);
        if native {
            world.begin_native_frame(frame.dt);
        }
    }
    let mut stage = frame.first;
    let mut actions_settled = false;
    for &row in role_rows(frame.role) {
        let spec = &FRAME[row];
        if (spec.system == w(W::Physics) && !crate::physics::enabled()) || !frame.schedules(spec) {
            continue;
        }
        if !actions_settled && spec.stage > Stage::Input {
            if native && stage <= Stage::Input {
                finish_native_stages(host, frame, stage, Some(Stage::Events));
                stage = Stage::Events;
            }
            host.world().borrow_mut().settle_input_actions(frame.dt);
            actions_settled = true;
        }
        if native && spec.stage > stage {
            finish_native_stages(host, frame, stage, Some(spec.stage));
            stage = spec.stage;
        }
        match spec.system {
            EngineSystem::Script(ScriptSystem::PhysicsStep) => run_fixed_block(host, frame),
            EngineSystem::Script(ScriptSystem::AfterPhysicsStep)
            | EngineSystem::World(WorldSystem::Controllers | WorldSystem::Physics) => {}
            EngineSystem::Script(system) => match host.scripts() {
                Some(scripts) => scripts.run_script_system(system, frame),
                None => {
                    if let Some(phase) = system.entity_phase() {
                        host.world().borrow_mut().run_entity_phase(phase, frame.dt);
                    }
                    match system {
                        ScriptSystem::Animations => {
                            host.world().borrow_mut().step_animations(frame.dt)
                        }
                        ScriptSystem::Sounds => host.world().borrow_mut().step_sounds(frame.dt),
                        ScriptSystem::Videos => {
                            host.world().borrow_mut().step_videos(frame.dt);
                        }
                        ScriptSystem::Tweens => host.world().borrow_mut().step_tweens(frame.dt),
                        ScriptSystem::Jobs => {
                            let mut world = host.world().borrow_mut();
                            world.step_paths(frame.dt);
                            world.step_terrain_jobs();
                            world.step_scenes();
                            world.drain_controller_steps();
                        }
                        ScriptSystem::Touches => {
                            let mut world = host.world().borrow_mut();
                            world.step_touches();
                            world.step_triggers();
                        }
                        ScriptSystem::ProximityPrompts => {
                            let mut world = host.world().borrow_mut();
                            let now = world.clock();
                            world.step_proximity_prompts(now);
                        }
                        ScriptSystem::CameraInterpolation => {
                            host.world()
                                .borrow_mut()
                                .step_camera_interpolation(frame.dt);
                        }
                        ScriptSystem::TimedDestroys => {
                            host.world().borrow_mut().expire_timed_destroys();
                        }
                        ScriptSystem::RefreshStats => {
                            let mut world = host.world().borrow_mut();
                            let physics_ms = world.last_step_millis();
                            world.refresh_stats(crate::world::stats::StatsInputs {
                                physics_ms,
                                total_ms: frame.timings.0.iter().sum(),
                                delta_seconds: frame.dt,
                                ..Default::default()
                            });
                        }
                        ScriptSystem::InstanceEvents | ScriptSystem::InteractionEvents => {
                            let mut world = host.world().borrow_mut();
                            world.settle_lighting_record();
                            world.settle_project_settings();
                            world.drain_instance_events();
                        }
                        _ => {}
                    }
                }
            },
            EngineSystem::World(system) => {
                let step = frame.world_step.expect("scheduled only with a world step");
                host.world().borrow_mut().run_world_system(system, step);
            }
            EngineSystem::Host(system) => host.run(system, frame),
        }
        let now = Instant::now();
        frame.timings.0[row] = (now - mark).as_secs_f32() * 1000.0;
        mark = now;
        if frame.halted {
            return;
        }
    }
    if native {
        finish_native_stages(host, frame, stage, None);
        host.world().borrow_mut().end_native_frame();
    }
    if let Some(scripts) = host.scripts() {
        scripts.collect_between_frames();
    }
    if let Some(scripts) = host.scripts() {
        scripts.record_frame_timings(frame, (mark - started).as_secs_f32() * 1000.0);
    }
}

fn finish_native_stages<Host: FrameHost + ?Sized>(
    host: &mut Host,
    frame: &Frame,
    from: Stage,
    to: Option<Stage>,
) {
    for stage in Stage::ALL {
        if stage < from || to.is_some_and(|to| stage >= to) || stage > frame.last {
            continue;
        }
        if stage == Stage::Simulation && !frame.simulates {
            continue;
        }
        host.world().borrow_mut().run_native_stage(stage);
    }
}

fn run_fixed_block<Host: FrameHost + ?Sized>(host: &mut Host, frame: &mut Frame) {
    let Some(step) = frame.world_step else {
        return;
    };
    let ticks = host.world().borrow_mut().advance_fixed_clock(step.dt);
    let wants = host
        .scripts()
        .is_some_and(|scripts| scripts.wants_fixed_ticks());
    host.world().borrow_mut().note_fixed_ticking(wants);
    if !wants {
        if let Some(scripts) = host.scripts() {
            scripts.step_movement_modes(step.dt);
        }
        let mut world = host.world().borrow_mut();
        for _ in 0..ticks {
            world.begin_fixed_tick();
        }
        world.run_world_system(WorldSystem::Controllers, step);
        world.run_world_system(WorldSystem::Physics, step);
        return;
    }
    let fixed_dt = host.world().borrow().fixed_delta_time();
    let tick_step = WorldStep {
        dt: fixed_dt,
        authority: step.authority,
    };
    let frame_dt = frame.dt;
    frame.dt = fixed_dt;
    for _ in 0..ticks {
        host.world().borrow_mut().begin_fixed_tick();
        if let Some(scripts) = host.scripts() {
            scripts.run_script_system(ScriptSystem::PhysicsStep, frame);
            scripts.step_movement_modes(tick_step.dt);
        }
        {
            let mut world = host.world().borrow_mut();
            world.run_world_system(WorldSystem::Controllers, tick_step);
            world.run_world_system(WorldSystem::Physics, tick_step);
        }
        if let Some(scripts) = host.scripts() {
            scripts.run_script_system(ScriptSystem::AfterPhysicsStep, frame);
        }
        if frame.halted {
            break;
        }
    }
    frame.dt = frame_dt;
}

fn role_rows(role: Role) -> &'static [usize] {
    static ROWS: OnceLock<[Vec<usize>; 3]> = OnceLock::new();
    let rows = ROWS.get_or_init(|| {
        [Role::Client, Role::Server, Role::Solo].map(|role| {
            order_rows()
                .iter()
                .copied()
                .filter(|&row| role.runs(FRAME[row].hosts))
                .collect()
        })
    });
    match role {
        Role::Client => &rows[0],
        Role::Server => &rows[1],
        Role::Solo => &rows[2],
    }
}

#[cfg(test)]
mod tests;
