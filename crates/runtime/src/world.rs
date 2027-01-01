mod authority;
mod baked_light;
mod collision;
pub(crate) use collision::convex_centroid;
mod character;
mod collision_groups;
mod environment;
pub mod ground;
pub mod instance_replica;
mod model;
pub mod water;
pub use asterune_game_protocol::{
    MotionInterpolation, MotionReplication, PhysicsAuthority, SimulationSettings,
};
pub use model::EnvironmentBlend;
pub use model::paths;
pub use model::{
    content, engine_ui, features, gui_input, instance_signals, mouse, player_notices, stats,
    terrain_jobs, tweens,
};
pub mod motor;
pub mod navigation;
mod query;
mod query_index;
mod remote_motion;
pub mod replica;
#[doc(hidden)]
pub mod settling_tree;

#[cfg(test)]
mod tests;

pub use self::authority::{RemoteImpulse, SimulationAuthority};
pub use self::baked_light::LightingScenarioState;
pub use self::character::{CharacterStateType, ControlInput};
use self::collision::PrimitiveShapeHit;
pub(crate) use self::collision::collision_bounds;
pub use self::collision::collision_bounds_of;
#[doc(hidden)]
pub use self::collision::part_collision_shape;
pub use self::collision::{Aabb, PreparedOverlap, PrimitiveCollider, PrimitiveRayHit};
#[doc(hidden)]
pub use self::collision_groups::CollisionGroups;
pub(crate) use self::environment::{
    CHARACTER_GRAVITY_SCALE, DEFAULT_JUMP_HEIGHT, DEFAULT_WALK_SPEED,
};
pub use self::environment::{
    ClientGraphics, DEFAULT_GRAVITY, Lighting, moon_direction, sun_direction,
};
pub(crate) use self::model::NativeCameraBehaviour;
pub(crate) use self::model::body::up_and_yaw;
#[doc(hidden)]
pub use self::model::body::{facing, yaw_facing};
pub use self::model::camera::CameraView;
pub use self::model::controllers::{
    ControllerEvent, ControllerEventKind, ControllerStep, MovementProfile, mode_name,
};
pub(crate) use self::model::default_component;
pub use self::model::interest::{InterestAnchor, InterestVolume, ReplicationRules};
pub use self::model::movement_goals::{GoalTarget, MovementGoalState};
pub(crate) use self::model::movement_modes::NativeMode;
pub use self::model::movement_modes::{CustomMove, ModeContext, MovementModeLogic};
pub use self::model::movement_trace::{CorrectionMark, ModeTransition};
#[doc(hidden)]
pub use self::model::parallel::ParallelWorld;
pub use self::model::prediction::{
    BeforeTick, INPUT_REDUNDANCY, INPUT_SEND_EVERY, MovementSnapshot, PredictionClient,
    PredictionServer, TICK_DT,
};
pub use self::model::prompts::PromptEvent;
pub(crate) use self::model::prompts::PromptsSnapshot;
pub use self::model::rig::{MAX_RIG_JOINTS, RigDefinition, RigError, RigJoint};
pub use self::model::{
    ANNOUNCEMENTS_KEPT, Announcement, FocusChange, GuiServiceEventKind, UiCommand, UiEvent,
};
pub use self::model::{
    BindableFired, BindableInvoked, BodyState, CHAT_MAX_CHARS, ChatMessage, ColliderMotion,
    ControlError, ControlIntent, CsgError, DataStoreResult, Drawable, EmoteRequest, EventLog,
    GuiEditError, GuiProperty, HttpResult, InvocationReceived, InvocationResult, MIN_SIZE,
    MotionInbox, MotionKey, NATIVES_LEFT_OUT_ATTRIBUTE, NO_ON_INVOKE, Notice, ObjectEditError,
    PACKAGES_ATTRIBUTE, Received, RemoteEventReceived, RemoteRejection, SoundEditError, SoundEvent,
    SoundEventKind, SoundProperty, UDim2, World, chat_text, motion_owner, motion_state,
    settle_world_membership,
};
pub use self::model::{
    BreakEvent, CAMERA_BLEND_EASE_IN_OUT, CameraBehaviourLogic, CameraShot, CameraStage,
    ClickEvent, ClickKind, PartTouch, PlayerEvent, RigContext, RigSubject, RigWrite, TriggerChange,
    camera_blend_weight,
};
pub use self::model::{
    CaptureReply, FileChange, MonitorInfo, PickedFile, SocketEvent, SystemResult, SystemValue,
    WindowEvent, WindowRequest, WindowState,
};
pub use self::model::{
    HttpCall, HttpCallKind, HttpCallStatus, HttpStreamEvent, HttpStreamEventKind, ServerSentEvent,
    WebSocketEvent, WebSocketEventKind, http,
};
pub use self::model::{SceneSnapshot, SnapshotScene};
pub use self::query::{
    QueryFilterType, QueryShape, WorldQueryFilter, WorldRaycastHit, query_shape_for_part,
};
pub(crate) use self::query_index::QueryIndex;
pub use self::remote_motion::{PeerClock, RemoteMotionSample, RemoteMotionTrack, RemoteTimeline};
use crate::api::Containment;
use crate::instance::ArenaError;
pub use crate::instance::object::{NetworkOwner, NetworkOwnershipRule};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentRefusal {
    Containment(Containment),
    Arena(ArenaError),
}

impl ParentRefusal {
    pub fn reason(self) -> String {
        match self {
            Self::Containment(verdict) => verdict.reason(),
            Self::Arena(ArenaError::Cycle) => {
                "an Instance cannot be made a descendant of itself".to_owned()
            }
            Self::Arena(ArenaError::ParentDestroyed) => "the new parent is destroyed".to_owned(),
            Self::Arena(ArenaError::ParentLocked) => "this Instance's parent is locked".to_owned(),
            Self::Arena(ArenaError::Missing) => "this Instance no longer exists".to_owned(),
            Self::Arena(other) => format!("{other:?}"),
        }
    }
}
