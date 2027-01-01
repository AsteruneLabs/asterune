pub mod api;
pub use asterune_core_types::capabilities;
pub use asterune_core_types::color;
pub use asterune_core_types::natives;
pub mod datamodel;
pub use asterune_core_types::enums;
pub mod error;
pub mod input;
pub mod input_actions;
pub mod instance;
pub mod reflection;
pub mod restore;
pub mod tracked_pose;
pub mod vr;

pub mod animation;
pub mod astrux;
pub mod entities;
pub mod gui;
pub mod native;
#[doc(hidden)]
pub mod physics;
pub mod schedule;
pub mod simulation_trace;
pub mod world_api;
#[cfg(test)]
extern crate asterune_terrain as terrain;
#[cfg(test)]
pub(crate) mod test_warnings;
pub use asterune_core_types::text as text_metrics;
pub mod units;
pub mod world;

pub mod audio;
pub mod bundled;
pub mod console_access;
pub use asterune_core_types::images;
pub mod payload;
pub use asterune_core_types::phase;
pub mod packages;
pub mod profiler;
pub mod project_settings;
pub mod providers;
#[doc(hidden)]
pub mod remote_schema;
pub mod session;
pub mod settings;
pub mod shaders;
pub use asterune_core_types::shared_state;
pub mod side;
pub mod system_phase;
pub mod video;

pub use asterune_core_types::assets;
pub mod baked_lighting;
pub mod blobs;
pub mod game;
pub mod layout;
pub mod live_settings;
pub use asterune_core_types::materials;
pub mod place;
pub mod places;
pub mod project;
pub mod scene;
pub mod serialize;

pub mod devtools;
pub mod embed;
pub mod inspect;
pub use console_access::{ConsoleAccess, console_access, set_console_access};
pub mod log_pipe;
#[doc(hidden)]
pub mod modules;

pub type WorldRef = shared_state::WorldLock<world::World>;

pub use crate::session::{
    ContentRequestMessage, ContentResponse, CoreActionRequest, CoreSettingRequest,
    CoreSettingValue, DataStoreRequestKind, DataStoreRequestMessage, DataStoreResponse,
    PlaceRequestMessage, SessionInfo, SessionSwitch, StatsReportMessage,
};
pub use datamodel::{DataModelLoadError, SimulationState};
pub use enums::PhysicalProperties;
pub use error::EngineError;
pub use input::{InputDevices, InputEvent, InputRecord, InputState, TouchEvent};
pub use payload::{MissingArg, Payload, Require};
pub use physics::{
    AssemblyInfo, ContactGeometry, MovingAssemblyStage, PartContactEvent, PartContactState,
    start_physics_workers,
};
pub use simulation_trace::{SimulationTrace, TraceFrame, TracePart};
pub use vr::{
    DEFAULT_HAND_COLOR, VrButton, VrComfort, VrFrameInput, VrHandInput, VrJoint, VrPart, VrRequest,
};
pub use world::motor::{
    CharacterColliderIndex, MOTOR_FIXED_DT, MotorPolicy, MoveInput, Mover, StepEvents,
};
pub use world::{
    Aabb, CharacterStateType, ControlInput, ControlIntent, DEFAULT_GRAVITY, Drawable, Lighting,
    MAX_RIG_JOINTS, NetworkOwner, NetworkOwnershipRule, ParentRefusal, PeerClock, PreparedOverlap,
    PrimitiveCollider, PrimitiveRayHit, RemoteImpulse, RemoteMotionSample, RemoteMotionTrack,
    RemoteTimeline, RigDefinition, RigError, SimulationAuthority, World,
};
