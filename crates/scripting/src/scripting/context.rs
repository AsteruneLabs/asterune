use std::cell::Cell;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};

use mlua::{Function, Lua, Thread, Value, WeakLua};
use rustc_hash::FxHashMap;

use crate::WorldRef;
use crate::instance::{ClassId, InstanceComponent, InstanceId};
use crate::schedule::SystemTimings;
use crate::scripting::bindings::terrain_jobs::TerrainJobSignals;
use crate::scripting::components::api::ComponentSignal;
use crate::scripting::host::setup::{LogRecord, ScriptLog};
use crate::scripting::input::TouchState;
use crate::scripting::mouse::MouseRegistryRef;
use crate::scripting::parallel::groups::ParallelRuntime;
use crate::scripting::services::datastore::PendingDataStoreOperation;
use crate::scripting::services::history::HistoryBackend;
use crate::scripting::services::testing::TestFailure;
use crate::scripting::services::vr::VrHandHubs;
use crate::scripting::signals::{Hub, VmFunction};
use crate::scripting::systems::runtime::SystemRuntime;
#[allow(unused_imports)]
use crate::session::*;
use crate::shared_state::{Shared, SharedCell};

type TouchHubs = Shared<FxHashMap<u64, Hub>>;
type InstanceHubs = Shared<FxHashMap<(InstanceId, &'static str), Hub>>;
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum KeyedSignal {
    Property,
    Attribute,
    Message,
    Component,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RunPhase {
    Render,
    BeforeAnimation,
    BeforeSimulation,
    Update,
    PhysicsStep,
    AfterPhysicsStep,
}

type KeyedInstanceHubs = Shared<FxHashMap<(InstanceId, KeyedSignal), HashMap<String, Hub>>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScriptIdentity {
    Server,
    Client,
    EngineInternal,
    GameCore,
    Studio,
    Plugin,
}

impl ScriptIdentity {
    pub const fn execution(self) -> crate::api::ExecutionContext {
        use crate::api::ExecutionContext;
        match self {
            Self::Server => ExecutionContext::GameServer,
            Self::Client => ExecutionContext::GameClient,
            Self::EngineInternal | Self::GameCore => ExecutionContext::Core,
            Self::Studio => ExecutionContext::Studio,
            Self::Plugin => ExecutionContext::Plugin,
        }
    }

    pub const fn holds(self, capability: crate::api::Capability) -> bool {
        use crate::api::Capability;
        match self {
            Self::GameCore => matches!(
                capability,
                Capability::None
                    | Capability::LocalUser
                    | Capability::Network
                    | Capability::Storage
                    | Capability::Http
                    | Capability::CoreUi
            ),
            _ => capability.granted_to(self.execution()),
        }
    }

    pub(super) fn can_access(self, security: crate::reflection::Security) -> bool {
        use crate::reflection::Security;
        match security {
            Security::None => true,
            Security::Server => matches!(self, ScriptIdentity::Server | ScriptIdentity::Studio),
            Security::LocalUser => matches!(
                self,
                ScriptIdentity::EngineInternal | ScriptIdentity::GameCore | ScriptIdentity::Studio
            ),
            Security::Plugin => matches!(
                self,
                ScriptIdentity::EngineInternal
                    | ScriptIdentity::GameCore
                    | ScriptIdentity::Studio
                    | ScriptIdentity::Plugin
            ),
        }
    }

    pub const fn is_interface(self) -> bool {
        matches!(self, Self::EngineInternal | Self::GameCore)
    }

    pub const fn required_module(self, origin: crate::instance::InstanceOrigin) -> Option<Self> {
        use crate::instance::InstanceOrigin;
        match origin {
            InstanceOrigin::ToolTrusted => Some(self),
            InstanceOrigin::Authored | InstanceOrigin::EngineDefault => match self {
                Self::EngineInternal | Self::Plugin => None,
                Self::Studio => Some(Self::Server),
                other => Some(other),
            },
        }
    }
}

#[derive(Clone)]
pub(crate) struct VmThread {
    lua: mlua::WeakLua,
    pub(super) thread: Thread,
}

impl VmThread {
    pub(super) fn new(lua: &Lua, thread: Thread) -> Self {
        Self {
            lua: lua.weak(),
            thread,
        }
    }

    pub(super) fn vm(&self) -> Option<Lua> {
        self.lua.try_upgrade()
    }
}

impl VmThread {
    pub(super) fn key(&self) -> usize {
        self.thread.to_pointer() as usize
    }
}

impl std::ops::Deref for VmThread {
    type Target = Thread;

    fn deref(&self) -> &Thread {
        &self.thread
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum InvocationOrigin {
    Script,
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Invocation {
    pub(super) origin: InvocationOrigin,
    pub(super) started: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteInvocationResult {
    pub call_id: u64,
    pub result: std::result::Result<Vec<asterune_game_protocol::RemoteValue>, String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PendingRequestKind {
    Invocation,
    Http,
    DataStore,
    ContentPreload,
}

impl PendingRequestKind {
    pub(super) fn deadline_seconds(self) -> f64 {
        match self {
            Self::Invocation => 600.0,
            Self::Http | Self::DataStore => 60.0,
            Self::ContentPreload => 300.0,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Invocation => "the remote function call",
            Self::Http => "the HTTP request",
            Self::DataStore => "the data store request",
            Self::ContentPreload => "the content preload",
        }
    }
}

pub(super) struct RequestDeadline {
    pub(super) at: f64,
    pub(super) kind: PendingRequestKind,
    pub(super) id: u64,
}

impl Ord for RequestDeadline {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .at
            .total_cmp(&self.at)
            .then_with(|| other.id.cmp(&self.id))
    }
}
impl PartialOrd for RequestDeadline {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for RequestDeadline {
    fn eq(&self, other: &Self) -> bool {
        self.at.total_cmp(&other.at).is_eq() && self.id == other.id
    }
}
impl Eq for RequestDeadline {}

pub(super) struct SchedulerInner {
    pub(super) time: f64,
    pub(super) request_deadlines: BinaryHeap<RequestDeadline>,
    pub(super) sleeping: BinaryHeap<Sleeping>,
    pub(super) sleep_serial: u64,
    pub(super) deferred: Vec<(VmThread, Vec<Value>)>,
}

pub(super) struct PendingChildWait {
    pub(super) thread: VmThread,
    pub(super) parent: InstanceId,
    pub(super) name: String,
    pub(super) deadline: Option<f64>,
    pub(super) warn_at: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct StepTimings {
    pub(super) script_ms: f32,
    pub(super) physics_ms: f32,
    pub(super) total_ms: f32,
    pub(super) delta_seconds: f32,
    pub(super) systems: SystemTimings,
}

pub(super) struct Sleeping {
    pub(super) thread: VmThread,
    pub(super) wake: f64,
    pub(super) started: f64,
    pub(super) arguments: Vec<Value>,
    serial: u64,
}

impl Ord for Sleeping {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .wake
            .total_cmp(&self.wake)
            .then_with(|| other.serial.cmp(&self.serial))
    }
}
impl PartialOrd for Sleeping {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Sleeping {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial
    }
}
impl Eq for Sleeping {}

impl SchedulerInner {
    pub(super) fn expect_answer(&mut self, kind: PendingRequestKind, id: u64) {
        self.request_deadlines.push(RequestDeadline {
            at: self.time + kind.deadline_seconds(),
            kind,
            id,
        });
    }

    pub(super) fn sleep(
        &mut self,
        thread: VmThread,
        wake: f64,
        started: f64,
        arguments: Vec<Value>,
    ) {
        self.sleep_serial += 1;
        let serial = self.sleep_serial;
        self.sleeping.push(Sleeping {
            thread,
            wake,
            started,
            arguments,
            serial,
        });
    }
}

#[derive(Clone)]
pub(super) struct RenderBinding {
    pub(super) id: u64,
    pub(super) priority: i32,
    pub(super) callback: VmFunction,
}

pub(super) type Scheduler = Shared<SchedulerInner>;

type ModuleCache = Shared<FxHashMap<(Option<InstanceId>, InstanceId), (u32, Value)>>;
pub(super) type LaneVms = Shared<BTreeMap<usize, Lua>>;

#[derive(Default)]
pub(crate) struct ScriptRuns {
    next: u64,
    current: HashMap<InstanceId, u64>,
    owners: HashMap<u64, InstanceId>,
}

#[derive(Clone)]
pub(crate) struct Ctx(Arc<CtxState>);

impl std::ops::Deref for Ctx {
    type Target = CtxState;

    fn deref(&self) -> &CtxState {
        &self.0
    }
}

impl Ctx {
    pub(super) fn new(state: CtxState) -> Self {
        Self(Arc::new(state))
    }
}

pub(super) struct PlayerConnection {
    pub id: u64,
    pub address: Option<String>,
    pub joined_at: asterune_platform::time::Instant,
}

pub(crate) struct CtxState {
    pub(super) world: WorldRef,
    pub(super) touched: TouchHubs,
    pub(super) touch_ended: TouchHubs,
    pub(super) instance_events: InstanceHubs,
    pub(super) keyed_instance_events: KeyedInstanceHubs,
    pub(super) pending_child_waits: Shared<Vec<PendingChildWait>>,
    pub(super) join_filter: Shared<Option<VmFunction>>,
    pub(super) player_connections: Shared<HashMap<i64, PlayerConnection>>,
    pub(super) admin_commands: Shared<HashMap<String, VmFunction>>,
    pub(super) notices: Shared<Vec<(u64, String)>>,
    pub(super) remote_callbacks: Shared<HashMap<InstanceId, VmFunction>>,
    pub(crate) key_callbacks: Shared<HashMap<InstanceId, VmFunction>>,
    pub(super) remote_outbox: Shared<Vec<RemoteScriptMessage>>,
    pub(super) pending_invocations: Shared<HashMap<u64, VmThread>>,
    pub(super) next_call_id: SharedCell<u64>,
    pub(super) tween_hubs: Shared<HashMap<crate::world::tweens::TweenId, Hub>>,
    pub(super) tween_cursor: SharedCell<u64>,
    pub(crate) animation_handles: Shared<crate::scripting::characters::animation::AnimationHandles>,
    pub(crate) animation_cursor: SharedCell<u64>,
    pub(crate) sound_cursor: SharedCell<u64>,
    pub(crate) video_cursor: SharedCell<u64>,
    pub(crate) prompt_cursor: SharedCell<u64>,
    pub(crate) gui_service_cursor: SharedCell<u64>,
    pub(crate) click_cursor: SharedCell<u64>,
    pub(crate) trigger_cursor: SharedCell<u64>,
    pub(crate) remote_event_cursor: SharedCell<u64>,
    pub(crate) bindable_origin: u64,
    pub(crate) bindable_cursor: SharedCell<u64>,
    pub(crate) bindable_call_cursor: SharedCell<u64>,
    pub(super) bindable_answers: Shared<
        Vec<(
            u64,
            std::result::Result<Vec<asterune_game_protocol::RemoteValue>, String>,
        )>,
    >,
    pub(crate) remote_rejection_cursor: SharedCell<u64>,
    pub(crate) controller_cursor: SharedCell<u64>,
    pub(crate) player_notice_cursor: SharedCell<u64>,
    pub(crate) action_hubs: Shared<
        std::collections::HashMap<
            (Option<i64>, String, crate::input::ActionEventKind),
            crate::scripting::signals::Hub,
        >,
    >,
    pub(crate) action_event_cursor: Shared<std::collections::HashMap<Option<i64>, u64>>,
    pub(crate) departure_cursor: SharedCell<u64>,
    pub(crate) bubble_cursor: SharedCell<u64>,
    pub(crate) instance_signal_cursor: SharedCell<u64>,
    pub(crate) gui_input_cursor: SharedCell<u64>,
    pub(crate) network_cursor: SharedCell<u64>,
    pub(crate) explosion_cursor: SharedCell<u64>,
    pub(crate) break_cursor: SharedCell<u64>,
    pub(crate) player_cursor: SharedCell<u64>,
    pub(super) scheduler: Scheduler,
    pub(super) mouse: MouseRegistryRef,
    pub(super) vr_hands: Shared<[VrHandHubs; 2]>,
    pub(crate) vr_navigation_cursor: SharedCell<u64>,
    pub(crate) vr_event_cursor: SharedCell<u64>,
    pub(super) invoke_results: Shared<
        Vec<(
            u64,
            std::result::Result<Vec<asterune_game_protocol::RemoteValue>, String>,
        )>,
    >,
    pub(super) invocations: Shared<HashMap<u64, Invocation>>,
    pub(super) host_invoke_results: Shared<Vec<RemoteInvocationResult>>,
    pub(super) close_callbacks: Shared<Vec<VmFunction>>,
    pub(super) close_tasks: Shared<Vec<VmThread>>,
    pub(super) last_script_scan_revision: SharedCell<Option<(u64, u64)>>,
    pub(super) script_eligibility_revision: SharedCell<u64>,
    pub(super) host_identity: ScriptIdentity,
    pub(super) run_local_scripts: SharedCell<bool>,
    pub(crate) drawing: SharedCell<bool>,
    pub(super) run_early_scripts: SharedCell<bool>,
    pub(super) place_scripts_held: SharedCell<bool>,
    pub(super) auto_started_scripts: Shared<HashSet<InstanceId>>,
    pub(super) interface_waits: SharedCell<bool>,
    pub(crate) script_runs: Shared<ScriptRuns>,
    pub(super) module_cache: ModuleCache,
    pub(super) precompiled_scripts: Shared<FxHashMap<String, Arc<Vec<u8>>>>,
    pub(super) deferred_native:
        Shared<Option<std::collections::VecDeque<crate::scripting::signals::VmFunction>>>,
    pub(super) running_modules: Shared<HashSet<(Option<InstanceId>, InstanceId)>>,
    pub(super) pre_render: Hub,
    pub(super) pre_animation: Hub,
    pub(super) pre_simulation: Hub,
    pub(super) post_simulation: Hub,
    pub(super) fixed_pre_simulation: Hub,
    pub(super) fixed_post_simulation: Hub,
    pub(super) bound_render_steps: Shared<Vec<RenderBinding>>,
    pub(super) next_render_binding: SharedCell<u64>,
    pub(super) collection_added: Shared<HashMap<String, Hub>>,
    pub(super) component_signals: Shared<HashMap<(Arc<str>, ComponentSignal), Hub>>,
    pub(crate) builtin_lifecycle:
        Shared<HashMap<crate::instance::object::ComponentKind, BuiltinLifecycle>>,
    pub(crate) component_migrations: Shared<HashMap<Arc<str>, VmFunction>>,
    pub(super) systems: Shared<SystemRuntime>,
    pub(crate) entity_scripts: Shared<crate::scripting::bindings::entities::systems::EntityScripts>,
    pub(super) collection_removed: Shared<HashMap<String, Hub>>,
    pub(super) user_input_began: Hub,
    pub(super) user_input_ended: Hub,
    pub(super) user_input_changed: Hub,
    #[cfg(feature = "navigation")]
    pub(crate) path_signals: Shared<crate::scripting::services::pathfinding::PathSignals>,
    #[cfg(feature = "navigation")]
    pub(crate) path_cursor: SharedCell<u64>,
    pub(crate) terrain_job_signals: Shared<TerrainJobSignals>,
    pub(crate) terrain_job_cursor: SharedCell<u64>,
    pub(crate) scene_signals: Shared<crate::scripting::bindings::scenes::SceneSignals>,
    pub(crate) scene_event_cursor: SharedCell<u64>,
    pub(super) core_setters: Shared<HashMap<String, (Function, ScriptIdentity)>>,
    pub(super) core_getters: Shared<HashMap<String, (Function, ScriptIdentity)>>,
    pub(super) touch: Shared<TouchState>,
    pub(super) pending_data_stores: Shared<HashMap<u64, VmThread>>,
    pub(super) data_store_operations:
        Shared<HashMap<u64, (PendingDataStoreOperation, DataStoreRequestMessage)>>,
    pub(super) data_store_cursor: SharedCell<u64>,
    pub(super) pending_content_preloads: Shared<HashMap<u64, VmThread>>,
    pub(super) content_cursor: SharedCell<u64>,
    pub(super) pending_http: Shared<HashMap<u64, VmThread>>,
    pub(super) http_cursor: SharedCell<u64>,
    pub(crate) system_calls: Shared<crate::scripting::system::SystemCalls>,
    pub(crate) unshipped_chunks: Shared<std::collections::HashSet<String>>,
    pub(crate) authored_chunks: Shared<std::collections::HashSet<String>>,
    pub(crate) http_objects: Shared<crate::scripting::http::HttpObjects>,
    pub(super) http_stream_cursor: SharedCell<u64>,
    pub(super) web_socket_cursor: SharedCell<u64>,
    pub(super) history: Shared<Option<Box<dyn HistoryBackend>>>,
    pub(super) log_history: Shared<VecDeque<LogRecord>>,
    pub(super) log_message: Hub,
    pub(super) log_message_firing: SharedCell<bool>,
    pub(super) test_checks: SharedCell<u32>,
    pub(super) test_failures: SharedCell<u32>,
    pub(super) test_failed: Shared<Vec<TestFailure>>,
    pub(super) test_finished: SharedCell<bool>,
    pub(super) test_checked: Hub,
    pub(super) test_finished_hub: Hub,
    pub(super) free_script_id: Shared<Option<InstanceId>>,
    pub(super) step_timings: SharedCell<StepTimings>,
    pub(super) lua: WeakLua,
    pub(super) lanes: Weak<LaneVms>,
    pub(super) state_memory_limit: SharedCell<usize>,
    pub(super) scripted_instances: Shared<rustc_hash::FxHashSet<InstanceId>>,
    pub(super) signal_waits: Shared<HashMap<usize, Hub>>,
    pub(super) raised_size_told: SharedCell<bool>,
    pub(super) logs: Shared<VecDeque<ScriptLog>>,
    pub(super) console: Shared<crate::scripting::console::ConsoleState>,
    pub(super) parallel: Arc<ParallelRuntime>,
}

thread_local! {
    static ACTIVE_IDENTITY: Cell<Option<ScriptIdentity>> = const { Cell::new(None) };
}

pub(super) fn active_identity() -> Option<ScriptIdentity> {
    ACTIVE_IDENTITY.with(Cell::get)
}

pub(crate) fn running_core_scripts() -> bool {
    matches!(
        ACTIVE_IDENTITY.with(Cell::get),
        Some(ScriptIdentity::EngineInternal | ScriptIdentity::GameCore)
    )
}

impl Ctx {
    pub(super) fn identity(&self) -> ScriptIdentity {
        ACTIVE_IDENTITY
            .with(Cell::get)
            .unwrap_or(self.host_identity)
    }

    pub(super) fn is_client(&self) -> bool {
        match ACTIVE_IDENTITY.with(Cell::get) {
            Some(identity) => matches!(
                identity,
                ScriptIdentity::Client
                    | ScriptIdentity::EngineInternal
                    | ScriptIdentity::GameCore
                    | ScriptIdentity::Plugin
            ),
            None => self.host_identity == ScriptIdentity::Client || self.run_local_scripts.get(),
        }
    }

    pub(super) fn is_server(&self) -> bool {
        let server = |identity| matches!(identity, ScriptIdentity::Server | ScriptIdentity::Studio);
        match ACTIVE_IDENTITY.with(Cell::get) {
            Some(identity) => server(identity),
            None => server(self.host_identity),
        }
    }

    pub(super) fn with_identity<T>(
        &self,
        identity: Option<ScriptIdentity>,
        body: impl FnOnce() -> T,
    ) -> T {
        let previous = ACTIVE_IDENTITY.with(|active| {
            let previous = active.get();
            active.set(identity.or(previous));
            previous
        });
        let result = body();
        ACTIVE_IDENTITY.with(|active| active.set(previous));
        result
    }
    pub(super) fn resolve_local_player_id(&self) -> Option<i64> {
        self.world.borrow().local_player_id()
    }

    pub(super) fn run_phase_hub(&self, phase: RunPhase) -> &Hub {
        match phase {
            RunPhase::Render => &self.pre_render,
            RunPhase::BeforeAnimation => &self.pre_animation,
            RunPhase::BeforeSimulation => &self.pre_simulation,
            RunPhase::Update => &self.post_simulation,
            RunPhase::PhysicsStep => &self.fixed_pre_simulation,
            RunPhase::AfterPhysicsStep => &self.fixed_post_simulation,
        }
    }

    pub(super) fn prompt_lua(&self) -> Option<Lua> {
        self.lua.try_upgrade()
    }

    pub(super) fn lua_memory_used(&self) -> usize {
        let main = self.prompt_lua().as_ref().map_or(0, Lua::used_memory);
        let Some(lanes) = self.lanes.upgrade() else {
            return main;
        };
        main + lanes.borrow().values().map(Lua::used_memory).sum::<usize>()
    }

    pub(super) fn note_script_changed(&self, id: InstanceId) {
        let class = self.world.borrow().node(id).map(|node| node.class);
        match class {
            Some(ClassId::Script) => {
                self.auto_started_scripts.borrow_mut().remove(&id);
                self.end_script_run(id);
                self.script_eligibility_revision
                    .update(|revision| revision.wrapping_add(1));
            }
            Some(ClassId::System) => {
                self.auto_started_scripts.borrow_mut().remove(&id);
                self.end_script_run(id);
                self.systems.borrow_mut().remove(id);
                self.script_eligibility_revision
                    .update(|revision| revision.wrapping_add(1));
            }
            Some(ClassId::ModuleScript) => {
                self.module_cache
                    .borrow_mut()
                    .retain(|(_, module), _| *module != id);
            }
            _ => {}
        }
    }

    pub(crate) fn start_script_run(&self, id: InstanceId) -> u64 {
        self.end_script_run(id);
        let mut runs = self.script_runs.borrow_mut();
        runs.next += 1;
        let run = runs.next;
        runs.current.insert(id, run);
        runs.owners.insert(run, id);
        run
    }

    pub(crate) fn end_script_run(&self, id: InstanceId) {
        let mut runs = self.script_runs.borrow_mut();
        if let Some(run) = runs.current.remove(&id) {
            runs.owners.remove(&run);
        }
    }

    pub(crate) fn script_run_live(&self, run: Option<u64>) -> bool {
        let Some(run) = run else { return true };
        let Some(owner) = self.script_runs.borrow().owners.get(&run).copied() else {
            return false;
        };
        self.world.borrow().node(owner).is_some()
    }

    pub(super) fn note_scripted(&self, id: InstanceId) {
        self.scripted_instances.borrow_mut().insert(id);
    }

    pub(super) fn forget_signal_wait(&self, thread: &VmThread) {
        self.signal_waits.borrow_mut().remove(&thread.key());
    }

    pub(super) fn next_call_id(&self) -> u64 {
        self.next_call_id.update(|id| id.wrapping_add(1).max(1))
    }

    pub(super) fn free_script_instance(&self) -> InstanceId {
        if let Some(id) = *self.free_script_id.borrow()
            && self.world.borrow().node(id).is_some()
        {
            return id;
        }
        let id = {
            let mut world = self.world.borrow_mut();
            let world_root = world.world_root_id();
            let id = world.instances_mut().allocate(
                ClassId::Script,
                "Script",
                InstanceComponent::Script(Default::default()),
            );
            world.set_instance_parent(id, Some(world_root));
            id
        };
        *self.free_script_id.borrow_mut() = Some(id);
        id
    }
}

const _: () = {
    const fn assert_sync<T: Sync>() {}
    const fn assert_send<T: Send>() {}
    let _ = assert_send::<Ctx>;
    let _ = assert_sync::<Ctx>;
    let _ = assert_send::<mlua::Lua>;
};

impl Ctx {
    pub(crate) fn check_remote_arguments(
        &self,
        remote: InstanceId,
        arguments: &[asterune_game_protocol::RemoteValue],
    ) -> Result<(), String> {
        self.world
            .borrow()
            .check_remote_arguments(remote, arguments)
    }
}

pub(crate) struct BuiltinLifecycle {
    pub(crate) added: Hub,
    pub(crate) removed: Hub,
    pub(crate) known: std::collections::HashSet<(crate::instance::InstanceId, u64)>,
}
