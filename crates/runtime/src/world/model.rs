pub(super) mod body;
pub(super) mod camera;
mod colliders;
mod control;
pub use control::{ControlError, ControlIntent};
mod frame_events;
mod interactions;
mod triggers;
pub use interactions::{ClickEvent, ClickKind, PartTouch, PlayerEvent};
pub use triggers::TriggerChange;
mod gui_service;
pub use gui_service::{
    ANNOUNCEMENTS_KEPT, Announcement, FocusChange, GuiServiceEventKind, UiCommand, UiEvent,
};
mod sound_edits;
mod videos;
pub use data_stores::DataStoreResult;
pub use frame_events::{
    CHAT_MAX_CHARS, ChatMessage, EmoteRequest, EventLog, NATIVES_LEFT_OUT_ATTRIBUTE, Notice,
    PACKAGES_ATTRIBUTE, chat_text,
};
pub use http::{
    HttpCall, HttpCallKind, HttpCallStatus, HttpResult, HttpStreamEvent, HttpStreamEventKind,
    ServerSentEvent, WebSocketEvent, WebSocketEventKind,
};
pub use remotes::{
    BindableFired, BindableInvoked, InvocationReceived, InvocationResult, NO_ON_INVOKE,
    RemoteEventReceived, RemoteRejection,
};
pub use sound_edits::{SoundEditError, SoundEvent, SoundEventKind, SoundProperty};
mod constraints;
mod csg;
pub use csg::CsgError;
pub use destruction::BreakEvent;
pub mod content;
pub(super) mod controllers;
mod data_stores;
pub mod http;
pub mod platform;
pub mod sockets;
pub mod system;
pub mod window;
pub use sockets::SocketEvent;
pub use system::{FileChange, PickedFile, SystemResult, SystemValue};
pub use window::{CaptureReply, MonitorInfo, WindowEvent, WindowRequest, WindowState};
mod deform;
mod destruction;
pub(super) mod fixed;
pub(super) mod gravity;
mod instances;
pub mod paths;
mod remotes;
pub mod terrain_jobs;
mod timed_destroy;
pub mod tweens;
pub(crate) use instances::default_component;
mod control_of;
pub mod engine_ui;
pub mod features;
mod gui_edits;
pub mod gui_input;
mod input_bindings;
pub mod instance_signals;
pub(super) mod interest;
mod lighting;
mod project_settings;
mod volumes;
pub use volumes::EnvironmentBlend;
pub mod mouse;
pub(super) mod movement_goals;
pub(super) mod movement_modes;
pub(super) mod movement_trace;
mod navigation;
pub(super) mod parallel;
pub mod player_notices;
pub(super) mod prediction;
pub use gui_edits::{GuiEditError, GuiProperty, UDim2};
mod body_motion;
mod objects;
pub use body_motion::{BodyState, MotionInbox, MotionKey, Received, motion_owner, motion_state};
pub use objects::{ColliderMotion, Drawable, MIN_SIZE, ObjectEditError};
pub(super) mod prompts;
pub(super) mod rig;
mod setup;
pub use setup::settle_world_membership;
mod scenes;
mod simulation;
mod snapshots;
pub use scenes::{SceneSnapshot, SnapshotScene};
mod camera_brain;
mod spawning;
pub(crate) use camera_brain::NativeCameraBehaviour;
pub use camera_brain::{
    CAMERA_BLEND_EASE_IN_OUT, CameraBehaviourLogic, CameraStage, RigContext, RigSubject, RigWrite,
    Shot as CameraShot, camera_blend_weight,
};

pub mod stats;
mod terrain;
mod water;

use std::collections::{HashMap, HashSet};
use std::sync::RwLock;

use glam::Vec3;

use crate::datamodel::DataModel;
use crate::instance::InstanceId;
use crate::physics::{
    AssemblyInfo, AssemblyPartSet, MovingAssemblyStage, PhysicalLink, PhysicsBackend,
    PhysicsBindings, PhysicsScene,
};
use crate::world::authority::RemoteImpulse;
use crate::world::collision_groups::CollisionGroups;
use crate::world::environment::Lighting;
use crate::world::ground::Ground;
use crate::world::instance_replica::InstanceMirror;
use crate::world::model::colliders::ColliderCache;
use crate::world::model::controllers::ControllerStep;
use crate::world::model::fixed::{FixedClock, PredictedDraw, WalkedDraw};
use crate::world::model::interest::ReplicationRules;
use crate::world::model::simulation::StepScratch;
use crate::world::model::water::WaterCache;
use crate::world::motor::CharacterColliderIndex;
use crate::world::remote_motion::{RemoteMotionTrack, RemoteTimeline};
use crate::world::{ClientGraphics, QueryIndex};

pub struct World {
    pub gravity: f32,
    pub gravity_direction: Vec3,
    pub lighting: Lighting,
    pub(super) graphics: ClientGraphics,
    pub(crate) network: crate::session::NetworkRuntimeStats,
    pub(crate) network_events: crate::world::EventLog<bool>,
    pub(crate) stats: stats::StatsState,
    pub(crate) gui_input: crate::world::EventLog<gui_input::GuiInputEvent>,
    pub(crate) instance_signals: crate::world::EventLog<(
        crate::instance::InstanceId,
        instance_signals::InstanceSignal,
    )>,
    pub(crate) player_notices: crate::world::EventLog<player_notices::PlayerNotice>,
    pub(crate) bubbles: crate::world::EventLog<crate::world_api::Bubble>,
    pub(crate) locale: String,
    pub(crate) material_library: crate::materials::MaterialLibrary,
    pub(crate) timed_destroys: timed_destroy::TimedDestroys,
    pub(crate) destruction: destruction::Destruction,
    pub(crate) http_enabled: bool,
    pub(crate) require_aliases: HashMap<String, InstanceId>,
    pub data_model: DataModel,
    pub(crate) scene: crate::world_api::SceneId,
    pub(crate) native: Option<Box<crate::native::NativeRuntime>>,
    pub(crate) animations: crate::animation::player::AnimationPlayer,
    pub(crate) vr: crate::vr::VrState,
    pub(crate) tracked_poses: crate::tracked_pose::TrackedPoses,
    pub(crate) input: crate::input::InputState,
    pub(crate) mice: mouse::Mice,
    pub(crate) control_intent: control::ControlIntent,
    pub(crate) local_player: Option<i64>,
    default_controls_enabled: bool,
    world_root_id: InstanceId,
    pub(super) physics: Box<dyn PhysicsBackend>,
    pub(super) water_entries: Vec<(Vec3, f32)>,
    remote_impulses: Vec<RemoteImpulse>,
    pub(super) remote_motion: HashMap<u64, RemoteMotionTrack>,
    pub(super) remote_timeline: RemoteTimeline,
    assemblies: Vec<AssemblyInfo>,
    assembly_fingerprint: u64,
    physical_links: Vec<PhysicalLink>,
    assembly_parts: AssemblyPartSet,
    pub(super) physics_scene: parking_lot::RwLock<PhysicsScene>,
    physics_bindings: PhysicsBindings,
    water_ids: RwLock<WaterCache>,
    primitive_colliders: RwLock<ColliderCache>,
    ground: RwLock<Option<Ground>>,
    waters: crate::world::water::Waters,
    ground_age: f32,
    pub(super) query_index: RwLock<QueryIndex>,
    moving_assembly_stage: MovingAssemblyStage,
    pub(crate) collision_groups: CollisionGroups,
    pub(crate) groups_stamp: u64,
    pub(crate) groups_revision: u64,
    last_step_millis: f32,
    pub(super) camera_brain: camera_brain::CameraBrain,
    pub(super) movement_trace: movement_trace::MovementTrace,
    pub(super) predicted_movements: std::collections::HashSet<InstanceId>,
    pub(super) movement_collider_index: Option<CharacterColliderIndex>,
    controller_steps: Vec<ControllerStep>,
    controller_events: crate::world::EventLog<controllers::ControllerEvent>,
    explosion_hits: crate::world::EventLog<crate::world_api::ExplosionHit>,
    warned_unbodied_movements: HashSet<InstanceId>,
    unbodied_for: HashMap<InstanceId, f32>,
    controlled: Option<controllers::Controlled>,
    controller_parts: HashMap<
        InstanceId,
        (
            crate::instance::object::BodyMode,
            crate::instance::object::KinematicTarget,
        ),
    >,
    step_scratch: StepScratch,
    join_payloads: HashMap<i64, asterune_game_protocol::RemoteValue>,
    core_actions: Vec<crate::session::CoreActionRequest>,
    session_switch: Option<crate::session::SessionSwitch>,
    session_switching: (bool, bool),
    session: crate::session::SessionStatus,
    core_settings: Vec<crate::session::CoreSettingRequest>,
    client_settings: serde_json::Value,
    package_permissions: std::collections::HashMap<String, Vec<String>>,
    features: features::FeatureState,
    input_bindings: crate::input_actions::InputBindings,
    input_frame: u64,
    input_actions_settled: Option<u64>,
    local_seats: Vec<crate::input_actions::LocalSeat>,
    pub(crate) networked: bool,
    serving: bool,
    simulation_settings: crate::world::SimulationSettings,
    control_seen: control_of::ControlSeen,
    menu: engine_ui::MenuState,
    data_stores: data_stores::DataStores,
    http: http::Http,
    pub(crate) system: system::SystemState,
    pub(crate) sockets: sockets::SocketsState,
    pub(crate) platform: platform::PlatformState,
    pub(crate) window: window::WindowRecord,
    remotes: remotes::Remotes,
    tweens: tweens::Tweens,
    paths: paths::Paths,
    terrain_jobs: terrain_jobs::TerrainJobs,
    content: content::ContentStore,
    chat: EventLog<frame_events::ChatMessage>,
    instance_events: EventLog<crate::instance::InstanceEvent>,
    video_events: EventLog<(crate::instance::InstanceId, crate::video::VideoEvent)>,
    notices: EventLog<frame_events::Notice>,
    ui_toggles: EventLog<String>,
    places: crate::places::Places,
    pub(crate) scenes: crate::scene::live::Scenes,
    shader_reports: crate::shaders::ShaderReports,
    interactions: interactions::Interactions,
    triggers: triggers::Triggers,
    prompts: prompts::Prompts,
    chat_outbox: Vec<String>,
    sound_events: EventLog<SoundEvent>,
    gui_service_events: EventLog<UiEvent>,
    ui_commands: Vec<UiCommand>,
    announcements: std::collections::VecDeque<gui_service::Announcement>,
    focus_first: Option<(InstanceId, InstanceId)>,
    game_identity: crate::session::GameIdentity,
    server_id: String,
    emotes: EventLog<frame_events::EmoteRequest>,
    lighting_synced: Option<crate::instance::LightingRecord>,
    project_settings: crate::project_settings::ResolvedSettings,
    settings_layers: crate::project_settings::SettingsLayers,
    settings_seen: u64,
    environment_blend: RwLock<volumes::BlendCache>,
    always_relevant: HashSet<InstanceId>,
    replication_rules: ReplicationRules,
    pub(super) fixed_clock: FixedClock,
    pub(super) predicted_draw: Option<PredictedDraw>,
    pub(super) walked_draws: HashMap<InstanceId, WalkedDraw>,
    pub(super) silent_players: Vec<i64>,
    pub(super) silent_players_changed: bool,
    current_camera: Option<InstanceId>,
    pub(super) first_camera: [std::sync::atomic::AtomicU64; 2],
    pub(super) instance_mirror: InstanceMirror,
    pub(super) prompt_requests: Vec<(InstanceId, bool)>,
    pub(super) last_scene: Option<asterune_game_protocol::SceneSnapshot>,
    pub(crate) runtime_bakes: HashMap<
        crate::baked_lighting::BakeOwner,
        std::sync::Arc<crate::baked_lighting::ProbeGridOrCube>,
    >,
    pub(crate) entities: crate::entities::Entities,
    pub(crate) clock: std::sync::Arc<dyn crate::providers::Clock>,
    pub(crate) entropy: std::sync::Arc<dyn crate::providers::Entropy>,
    pub(crate) rng: Option<u64>,
}
