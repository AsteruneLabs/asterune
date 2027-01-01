mod animation;
mod animation_assets;
#[doc(hidden)]
pub mod animators;
mod assets;
mod attractors;
mod billboards;
mod bodies;
mod boxes;
mod camera;
mod class;
pub(crate) mod component_view;
mod components;
mod constraints;
mod control;
mod data_model;
mod decals;
mod engine_enum;
mod entities;
mod error;
mod explosions;
mod families;
mod gradients;
mod gravity;
mod gui;
mod gui_input;
mod gui_service;
mod handle;
mod input_service;
mod instance;
mod interactions;
mod joints;
mod keyframes;
mod lighting;
mod lights;
pub mod math;
mod metadata;
pub(crate) mod movement;
mod navigation;
mod remote_args;
mod spawn;
pub use crate::gui::{Corner, Effect, Layout, Padding, Stroke};
pub use crate::places::Departure;
pub use crate::video::VideoEvent;
pub use crate::world::SoundEvent;
pub use crate::world::gui_input::{GuiInputEvent, GuiInputKind};
pub use metadata::InstanceEvent;
pub use navigation::Instances;
pub use remote_args::{FromRemoteArgs, FromRemoteValue, IntoRemoteArgs};
pub use spawn::{ChildSpec, Named, NamedClass, ObjectSpec, Spawn};
mod chat_service;
mod component_service;
mod localization;
mod material_service;
mod materials;
mod mouse;
mod network;
mod network_settings;
mod object;
pub use crate::instance::object::{
    Animator, BodyMode, BuiltinComponent, Clickable, ClimbMode, Climbable, Collider, ColliderShape,
    ColliderSource, ComponentKind, DecalProjector, EntitySpawner, FallMode, Fidelity, FlyMode,
    FogVolume, Geometry, GeometrySource, KinematicTarget, LightProbeVolume, LodGroup, NetworkOwner,
    NetworkOwnershipRule, ParticleAttractor, ProximityPrompt, ReflectionProbe, Renderable,
    RigidBody, Shape, SwimMode, Trigger, Volume, WalkMode,
};
#[doc(hidden)]
pub use object::Drawing;
pub use object::{
    AnimatorMut, AnimatorRef, Builtin, ClickableMut, ClickableRef, ColliderMut, ColliderRef,
    ComponentMut, ComponentRef, Contact, GeometryMut, GeometryRef, GravityFieldMut,
    GravityFieldRef, HighlightMut, HighlightRef, LodGroupMut, LodGroupRef, Material, NavAreaMut,
    NavAreaRef, OBJECT_CONTACT, OBJECT_CURVE, OBJECT_CURVE_EDIT, OBJECT_DESTRUCTIBLE,
    OBJECT_EXTENT, OBJECT_FRAME, OBJECT_GROUP, OBJECT_RIG, OBJECT_SOLID, ObjectMut, ObjectRef,
    RenderLayer, RenderableMut, RenderableRef, RigJointInfo, RigidBodyMut, RigidBodyRef,
    TriggerMut, TriggerRef,
};
pub(crate) use object::{
    degrees_of, object_contact_reflection, object_curve_edit_reflection, object_curve_reflection,
    object_destructible_reflection, object_extent_reflection, object_frame_reflection,
    object_group_reflection, object_rig_reflection, rotation_of,
};
#[doc(hidden)]
pub use object::{
    object_contact, object_curve, object_curve_edit, object_destructible, object_extent,
    object_frame, object_group, object_rig, object_solid,
};
mod part_links;
mod particles;
mod pathfinding;
mod pathfinding_service;
mod physics_service;
mod place_service;
mod places;
#[doc(hidden)]
pub mod player_settings;
mod players;
mod players_service;
mod prompts;
mod properties;
mod query;
mod regions;
mod remotes;
mod replication;
mod ribbons;
mod rig_controls;
mod scene_frames;
pub mod scenes;
mod scrolling;
mod service_misc;
mod services;
mod settings_view;
mod shader_effects;
mod shader_sources;
mod sound;
mod sound_effects;
mod sound_groups;
mod sound_service;
mod spawners;
mod stats;
mod storage;
mod surfaces;
mod system_services;
mod terrain;
mod time;
mod translation;
mod ui_components;
mod videos;
mod vr;
mod world_settings;

pub use crate::animation::player::{
    AnimationEvent, AnimationEventKind, AnimationSource, AnimationTarget, GraphId, Track, TrackId,
};
pub use crate::gui::TextXAlignment;
pub use crate::instance::geometry::EditableMesh as Mesh;
pub use crate::providers::files::{FileInfo, FileLocation, FileRoot, OpenMode};
pub use crate::providers::platform::{OverlayPage, PlatformEvent, PlatformUser};
pub use crate::providers::sockets::Received as SocketReceived;
pub use crate::providers::system::{
    HardwareInfo, PickFilter, PickRequest, PowerInfo, ProcessOutput, ProcessRequest,
};
pub use crate::reflection::{EnumValue, UDimValue as UDim, Variant};
pub use crate::session::{
    CoreActionRequest, CoreSettingRequest, CoreSettingValue, DataStoreResponse, JoinStage,
    SessionStatus, SessionSwitch,
};
pub use crate::session::{HttpResponse, SocketMessage};
pub use crate::world::UDim2;
pub use crate::world::content::{AssetStatus, ContentPreloaded};
pub use crate::world::navigation::{NavAction, NavAgent, NavStatus, NavWaypoint};
pub use crate::world::paths::{
    Path, PathEvent, PathEventKind, PathId, PathRequestId, PathRequestStatus,
};
pub use crate::world::terrain_jobs::{
    FieldEdit, TerrainJobEvent, TerrainJobId, TerrainJobProgress, TerrainJobStatus,
};
pub use crate::world::tweens::{PlaybackState, TweenEvent, TweenId, TweenInfo, TweenValue};
pub use crate::world::{
    BindableFired, DataStoreResult, HttpResult, InvocationReceived, InvocationResult,
    RemoteEventReceived,
};
pub use crate::world::{CharacterStateType, ChatMessage, EmoteRequest, Notice};
pub use crate::world::{
    FileChange, MonitorInfo, PickedFile, SocketEvent, SystemResult, SystemValue, WindowEvent,
};
pub use crate::world::{
    HttpCall, HttpCallKind, HttpCallStatus, HttpStreamEvent, HttpStreamEventKind, ServerSentEvent,
    WebSocketEvent, WebSocketEventKind,
};
pub use crate::world::{SceneSnapshot, SnapshotScene};
#[doc(hidden)]
pub use animation::animation_track;
pub use animation::{ANIMATION_TRACK, AnimationPriority, TrackMut, TrackRef};
pub(crate) use animation_assets::animation_asset_reflection;
pub use animation_assets::{
    ANIMATION_ASSET, ANIMATION_SERVICE_CLIPS, ANIMATION_SERVICE_QUERIES, AnimationAssetMut,
    AnimationAssetRef, AnimationsMut, AnimationsRef,
};
#[doc(hidden)]
pub use animation_assets::{animation_asset, animation_service_clips, animation_service_queries};
pub use assets::{
    ASSET_SERVICE_CONTENT, ASSET_SERVICE_PRELOAD, ASSET_SERVICE_QUERIES, AssetsMut, AssetsRef,
    ContentItem, EditableImageHandle, EditableImageOptions, Wait, WaitKind, Waits,
};
#[doc(hidden)]
pub use assets::{asset_service_content, asset_service_preload, asset_service_queries};
pub(crate) use assets::{
    asset_service_content_reflection, asset_service_preload_reflection,
    asset_service_queries_reflection,
};
pub use attractors::{ParticleAttractorMut, ParticleAttractorRef, ParticleAttractorShape};
pub use billboards::{BILLBOARD_GUI_LAYER, BILLBOARD_GUI_PLACEMENT, BillboardMut, BillboardRef};
#[doc(hidden)]
pub use billboards::{billboard_gui_layer, billboard_gui_placement};
pub(crate) use billboards::{billboard_gui_layer_reflection, billboard_gui_placement_reflection};
pub use boxes::{
    BakeState, DecalProjectorMut, DecalProjectorRef, FogVolumeMut, FogVolumeRef, FogVolumeShape,
    LightProbeVolumeMut, LightProbeVolumeRef, ReflectionProbeMut, ReflectionProbeRef,
    ReflectionProbeUpdateMode, VolumeMut, VolumeRef, VolumeShape,
};
pub use camera::{
    CAMERA_CONTROL, CAMERA_PLACEMENT, CAMERA_PROJECTION, CAMERA_PROJECTION_QUERIES, CAMERA_QUERIES,
    CAMERA_SIGNALS, CAMERA_VIEW, CameraBlendStyle, CameraMut, CameraProjection, CameraRef,
    ProjectionMatrix,
};
#[doc(hidden)]
pub use camera::{
    camera_control, camera_placement, camera_projection, camera_projection_queries, camera_queries,
    camera_signals, camera_view,
};
pub(crate) use camera::{
    camera_control_reflection, camera_placement_reflection, camera_projection_queries_reflection,
    camera_projection_reflection, camera_queries_reflection, camera_signals_reflection,
    camera_view_reflection,
};
#[doc(hidden)]
pub use chat_service::chat_bubbles;
pub(crate) use chat_service::chat_bubbles_reflection;
pub use chat_service::{BUBBLE_ANCHOR, Bubble, BubbleColor, CHAT_BUBBLES, ChatMut, ChatRef};
pub use class::{
    Animation, AnimationGraph, BillboardGui, BindableEvent, BindableFunction, Camera, Class,
    Folder, Frame, GuiObject, GuiShader, ImageButton, ImageLabel, Instance, Keyframe,
    KeyframeSequence, MaterialVariant, ModuleScript, Object, ParticleEmitter, ParticleOperator,
    PlayerUI, Pose, RemoteEvent, RemoteFunction, ScreenGui, Sound, SoundGroup, SurfaceShader,
    Terrain, TextBox, TextButton, TextLabel, Weld,
};
#[doc(hidden)]
pub use component_service::component_service_definitions;
pub use component_service::{
    COMPONENT_SERVICE_DEFINITIONS, ComponentSchema, ComponentsMut, ComponentsRef,
};
pub use components::{ComponentDef, FieldDef, FieldValue};
pub use constraints::{
    ALIGN_ORIENTATION_GOAL, ALIGN_ORIENTATION_TUNING, ALIGN_POSITION_GOAL, ALIGN_POSITION_TUNING,
    ANGULAR_VELOCITY_FRAME, ANGULAR_VELOCITY_GOAL, ANGULAR_VELOCITY_TUNING, ActuatorRelativeTo,
    ActuatorType, AlignOrientationMut, AlignOrientationRef, AlignPositionMut, AlignPositionRef,
    AlignType, AngularVelocityMut, AngularVelocityRef, BALL_SOCKET_CONSTRAINT_TUNING,
    BallSocketConstraintMut, BallSocketConstraintRef, CONSTRAINT_BASE, CONSTRAINT_STATE,
    CYLINDRICAL_CONSTRAINT_ACTUATOR, CYLINDRICAL_CONSTRAINT_READING,
    CYLINDRICAL_CONSTRAINT_ROTATION, CYLINDRICAL_CONSTRAINT_TUNING, ConstraintMut, ConstraintRef,
    CylindricalConstraintMut, CylindricalConstraintRef, HINGE_CONSTRAINT_ACTUATOR,
    HINGE_CONSTRAINT_READING, HINGE_CONSTRAINT_TUNING, HingeConstraintMut, HingeConstraintRef,
    LINE_FORCE_TUNING, LINEAR_VELOCITY_FRAME, LINEAR_VELOCITY_GOAL, LINEAR_VELOCITY_TUNING,
    LineForceMut, LineForceRef, LinearVelocityMut, LinearVelocityRef, OrientationAlignmentMode,
    PRISMATIC_CONSTRAINT_ACTUATOR, PRISMATIC_CONSTRAINT_READING, PRISMATIC_CONSTRAINT_TUNING,
    PositionAlignmentMode, PrismaticConstraintMut, PrismaticConstraintRef, ROD_CONSTRAINT_READING,
    ROD_CONSTRAINT_TUNING, ROPE_CONSTRAINT_READING, ROPE_CONSTRAINT_TUNING, RodConstraintMut,
    RodConstraintRef, RopeConstraintMut, RopeConstraintRef, SPRING_CONSTRAINT_READING,
    SPRING_CONSTRAINT_TUNING, SpringConstraintMut, SpringConstraintRef, TORQUE_FRAME,
    TORQUE_TORQUE, TORSION_SPRING_CONSTRAINT_READING, TORSION_SPRING_CONSTRAINT_TUNING, TorqueMut,
    TorqueRef, TorsionSpringConstraintMut, TorsionSpringConstraintRef, UNIVERSAL_CONSTRAINT_TUNING,
    UniversalConstraintMut, UniversalConstraintRef, VECTOR_FORCE_FORCE, VECTOR_FORCE_FRAME,
    VECTOR_FORCE_TUNING, VectorForceMut, VectorForceRef, VelocityConstraintMode,
};
#[doc(hidden)]
pub use constraints::{
    align_orientation_goal, align_orientation_tuning, align_position_goal, align_position_tuning,
    angular_velocity_frame, angular_velocity_goal, angular_velocity_tuning,
    ball_socket_constraint_tuning, constraint_base, constraint_state,
    cylindrical_constraint_actuator, cylindrical_constraint_reading,
    cylindrical_constraint_rotation, cylindrical_constraint_tuning, hinge_constraint_actuator,
    hinge_constraint_reading, hinge_constraint_tuning, line_force_tuning, linear_velocity_frame,
    linear_velocity_goal, linear_velocity_tuning, prismatic_constraint_actuator,
    prismatic_constraint_reading, prismatic_constraint_tuning, rod_constraint_reading,
    rod_constraint_tuning, rope_constraint_reading, rope_constraint_tuning,
    spring_constraint_reading, spring_constraint_tuning, torque_frame, torque_torque,
    torsion_spring_constraint_reading, torsion_spring_constraint_tuning,
    universal_constraint_tuning, vector_force_force, vector_force_frame, vector_force_tuning,
};
pub(crate) use constraints::{
    align_orientation_goal_reflection, align_orientation_tuning_reflection,
    align_position_goal_reflection, align_position_tuning_reflection,
    angular_velocity_frame_reflection, angular_velocity_goal_reflection,
    angular_velocity_tuning_reflection, ball_socket_constraint_tuning_reflection,
    constraint_base_reflection, constraint_state_reflection,
    cylindrical_constraint_actuator_reflection, cylindrical_constraint_reading_reflection,
    cylindrical_constraint_rotation_reflection, cylindrical_constraint_tuning_reflection,
    hinge_constraint_actuator_reflection, hinge_constraint_reading_reflection,
    hinge_constraint_tuning_reflection, line_force_tuning_reflection,
    linear_velocity_frame_reflection, linear_velocity_goal_reflection,
    linear_velocity_tuning_reflection, prismatic_constraint_actuator_reflection,
    prismatic_constraint_reading_reflection, prismatic_constraint_tuning_reflection,
    rod_constraint_reading_reflection, rod_constraint_tuning_reflection,
    rope_constraint_reading_reflection, rope_constraint_tuning_reflection,
    spring_constraint_reading_reflection, spring_constraint_tuning_reflection,
    torque_frame_reflection, torque_torque_reflection,
    torsion_spring_constraint_reading_reflection, torsion_spring_constraint_tuning_reflection,
    universal_constraint_tuning_reflection, vector_force_force_reflection,
    vector_force_frame_reflection, vector_force_tuning_reflection,
};
#[doc(hidden)]
pub use data_model::data_model_identity;
pub use data_model::{DATA_MODEL_IDENTITY, DataModelRef};
#[doc(hidden)]
pub use decals::{DECAL_FACE, DECAL_TILING, DecalMut, DecalRef, FACE_INSTANCE_LOOK};
#[doc(hidden)]
pub use decals::{decal_face, decal_tiling, face_instance_look};
pub(crate) use decals::{
    decal_face_reflection, decal_tiling_reflection, face_instance_look_reflection,
};
pub use engine_enum::EngineEnum;
pub use entities::{EntitiesMut, EntitiesRef};
pub use error::WorldError;
pub(crate) use explosions::explosion_signals_reflection;
pub use explosions::{
    EXPLOSION_BLAST, EXPLOSION_SIGNALS, EXPLOSION_SPIN, ExplosionHit, ExplosionMut, ExplosionRef,
};
#[doc(hidden)]
pub use explosions::{explosion_blast, explosion_signals, explosion_spin};
pub use families::FAMILIES;
pub use gradients::{GradientStops, GradientSweep, PaintTarget};
pub use gravity::{GravityFalloff, GravityFieldShape};
pub use gui::{
    AccessibleChecked, AccessibleExpanded, AccessibleRole, ArrowKeys, AutomaticSize, BorderMode,
    CornerRadii, FocusScope, GUI_BASE2D_GEOMETRY, GUI_OBJECT_FOCUS, GUI_OBJECT_FRAME,
    GUI_OBJECT_STATE, GuiBaseMut, GuiBaseRef, GuiLayout, GuiState, InputSink, SizeConstraint,
};
pub use gui::{
    BuiltInUI, GUI_BUTTON_BEHAVIOR, GUI_OBJECT_BEHAVIOR, GUI_OBJECT_IMAGE, GUI_OBJECT_LAYOUT,
    GUI_OBJECT_STYLE, GUI_OBJECT_TEXT, GuiMut, GuiRect, GuiRef, SCREEN_GUI_LAYER,
    SCREEN_GUI_TOGGLE, ScreenGuiMut, ScreenGuiRef, TextBoxRef,
};
pub use gui::{
    FontFace, FontStyle, FontWeight, GUI_OBJECT_TEXT_LAYOUT, GUI_OBJECT_TYPOGRAPHY,
    TEXT_BOX_EDITING, TEXT_BOX_SELECTION, TextTruncate, TextYAlignment,
};
#[doc(hidden)]
pub use gui::{gui_base2d_geometry, gui_object_focus, gui_object_frame, gui_object_state};
pub(crate) use gui::{
    gui_base2d_geometry_reflection, gui_object_focus_reflection, gui_object_frame_reflection,
    gui_object_state_reflection,
};
#[doc(hidden)]
pub use gui::{
    gui_button_behavior, gui_object_behavior, gui_object_image, gui_object_layout,
    gui_object_style, gui_object_text, screen_gui_layer, screen_gui_toggle,
};
pub(crate) use gui::{
    gui_button_behavior_reflection, gui_object_behavior_reflection, gui_object_image_reflection,
    gui_object_layout_reflection, gui_object_style_reflection, gui_object_text_reflection,
    screen_gui_layer_reflection, screen_gui_toggle_reflection,
};
#[doc(hidden)]
pub use gui::{
    gui_object_text_layout, gui_object_typography, text_box_editing, text_box_selection,
};
pub(crate) use gui::{gui_object_typography_reflection, text_box_editing_reflection};
pub use gui_input::{
    GUI_BUTTON_ACTIVATION, GUI_BUTTON_PRESS, GUI_OBJECT_FOCUS_SIGNALS, GUI_OBJECT_INPUT,
    GUI_OBJECT_LINKS, GuiButtonRef, TEXT_BOX_PRESS,
};
#[doc(hidden)]
pub use gui_input::{
    gui_button_activation, gui_button_press, gui_object_focus_signals, gui_object_input,
    gui_object_links, text_box_press,
};
pub(crate) use gui_input::{
    gui_button_activation_reflection, gui_button_press_reflection,
    gui_object_focus_signals_reflection, gui_object_input_reflection, gui_object_links_reflection,
    text_box_press_reflection,
};
pub use gui_service::{
    GUI_SERVICE_CORE, GUI_SERVICE_FOCUS, GUI_SERVICE_QUERIES, GUI_SERVICE_SCREEN,
    GUI_SERVICE_SIGNALS, UiMut, UiRef,
};
#[doc(hidden)]
pub use gui_service::{
    gui_service_core, gui_service_focus, gui_service_queries, gui_service_screen,
    gui_service_signals,
};
pub(crate) use gui_service::{
    gui_service_core_reflection, gui_service_focus_reflection, gui_service_queries_reflection,
    gui_service_screen_reflection, gui_service_signals_reflection,
};
pub use handle::{Handle, SceneId};
pub use input_service::{
    HeldInput, INPUT_SERVICE_DEVICES, INPUT_SERVICE_GAMEPADS, INPUT_SERVICE_QUERIES,
    INPUT_SERVICE_SIGNALS, INPUT_SERVICE_VIEW, InputMut, InputObject, InputRef, MouseBehavior,
    PreferredInput,
};
#[doc(hidden)]
pub use input_service::{
    input_service_devices, input_service_gamepads, input_service_queries, input_service_signals,
    input_service_view,
};
pub(crate) use instance::instance_identity_reflection;
pub use instance::{
    Attributes, DestroyOptions, INSTANCE_EDITS, INSTANCE_IDENTITY, INSTANCE_QUERIES,
    INSTANCE_SIGNALS, InstanceMut, InstanceRef,
};
#[doc(hidden)]
pub use instance::{instance_edits, instance_identity, instance_queries, instance_signals};
pub use interactions::{
    ClickEvent, ClickKind, PartTouch, PlayerEvent, PromptEvent, TouchSide, TriggerEvent,
};
#[doc(hidden)]
pub use joints::motor6d_joint;
pub(crate) use joints::motor6d_joint_reflection;
pub use joints::{MOTOR6D_JOINT, MotorMut, MotorRef};
pub use keyframes::{
    ANIMATION_GRAPH_DATA, AnimationGraphMut, AnimationGraphRef, KEYFRAME_MARKER_VALUE,
    KeyframeMarkerMut, KeyframeMarkerRef, RETARGET_PROFILE_DATA, RetargetProfileMut,
    RetargetProfileRef,
};
pub use keyframes::{
    KEYFRAME_POSES, KEYFRAME_QUERIES, KEYFRAME_SEQUENCE_CLIP, KEYFRAME_SEQUENCE_QUERIES,
    KeyframeMut, KeyframeRef, KeyframeSequenceMut, KeyframeSequenceRef, POSE_KEY, POSE_QUERIES,
    PoseEasingDirection, PoseEasingStyle, PoseMut, PoseRef,
};
#[doc(hidden)]
pub use keyframes::{animation_graph_data, keyframe_marker_value, retarget_profile_data};
pub(crate) use keyframes::{
    animation_graph_data_reflection, keyframe_marker_value_reflection,
    retarget_profile_data_reflection,
};
#[doc(hidden)]
pub use keyframes::{
    keyframe_poses, keyframe_queries, keyframe_sequence_clip, keyframe_sequence_queries, pose_key,
    pose_queries,
};
pub(crate) use keyframes::{
    keyframe_poses_reflection, keyframe_queries_reflection, keyframe_sequence_clip_reflection,
    keyframe_sequence_queries_reflection, pose_key_reflection, pose_queries_reflection,
};
pub use lighting::{
    EnvironmentMut, EnvironmentRef, ExposureMode, LIGHTING_ENVIRONMENT, LIGHTING_EXPOSURE,
    LIGHTING_QUERIES, LightingStyle, Tonemapper,
};
#[doc(hidden)]
pub use lighting::{lighting_environment, lighting_exposure, lighting_queries};
pub(crate) use lighting::{
    lighting_environment_reflection, lighting_exposure_reflection, lighting_queries_reflection,
};
pub use lights::{
    AREA_LIGHT_SHAPE, LIGHT_EMISSION, LIGHT_OUTPUT, LightMut, LightRef, LightRenderLayer,
    SPOT_LIGHT_CONE,
};
#[doc(hidden)]
pub use lights::{area_light_shape, light_emission, light_output, spot_light_cone};
pub(crate) use lights::{
    area_light_shape_reflection, light_emission_reflection, light_output_reflection,
    spot_light_cone_reflection,
};
#[doc(hidden)]
pub use localization::localization_service_locale;
pub(crate) use localization::localization_service_locale_reflection;
pub use localization::{
    LOCALIZATION_SERVICE_LOCALE, LocalizationMut, LocalizationRef, TranslationSubject, Translator,
};
#[doc(hidden)]
pub use material_service::material_service_library;
pub use material_service::{MATERIAL_SERVICE_LIBRARY, MaterialsMut, MaterialsRef};
pub use materials::{
    MATERIAL_VARIANT_CHANNELS, MATERIAL_VARIANT_LOOK, MATERIAL_VARIANT_SHADER,
    MATERIAL_VARIANT_SHADER_STATE, MaterialVariantMut, MaterialVariantRef,
};
#[doc(hidden)]
pub use materials::{
    material_variant_channels, material_variant_look, material_variant_shader,
    material_variant_shader_state,
};
pub(crate) use materials::{
    material_variant_channels_reflection, material_variant_look_reflection,
    material_variant_shader_reflection, material_variant_shader_state_reflection,
};
pub use math::{
    Color, ColorKeypoint, ColorSequence, NumberKeypoint, NumberRange, NumberSequence, Quat, Ray,
    Rect, Region3, Transform, Vec2, Vec3,
};
pub use mouse::{
    MouseMut, MouseRef, PLAYER_MOUSE_POINTER, PLAYER_MOUSE_SETTINGS, PLAYER_MOUSE_SIGNALS,
    PlayerMouse,
};
#[doc(hidden)]
pub use mouse::{player_mouse_pointer, player_mouse_settings, player_mouse_signals};
pub use movement::{
    CharacterCollisionType, ControllerMut, ControllerRef, LayeredMoveOptions, MOVEMENT_BODY,
    MOVEMENT_DRIVE, MOVEMENT_MOTION, MOVEMENT_SIMULATION, MOVEMENT_SIMULATION_QUERIES,
    MOVEMENT_TUNING, MoveTarget, MoveToOptions, MovementGoal, MovementIntent,
};
#[doc(hidden)]
pub use movement::{
    movement_body, movement_drive, movement_motion, movement_simulation,
    movement_simulation_queries, movement_tuning,
};
pub use network::{
    NETWORK_SERVICE_JOINING, NETWORK_SERVICE_LISTENING, NETWORK_SERVICE_SESSION,
    NETWORK_SERVICE_TRAFFIC, NetworkConnection, NetworkMut, NetworkRef, NetworkStats, NetworkView,
};
#[doc(hidden)]
pub use network::{
    network_service_joining, network_service_listening, network_service_session,
    network_service_traffic,
};
pub(crate) use network::{
    network_service_joining_reflection, network_service_listening_reflection,
    network_service_session_reflection, network_service_traffic_reflection,
};
pub use network_settings::{NetworkSettingsMut, NetworkSettingsRef};
#[doc(hidden)]
pub use part_links::{PART_LINK_LINK, PART_LINK_STATE, PartLinkMut, PartLinkRef};
#[doc(hidden)]
pub use part_links::{part_link_link, part_link_state};
pub(crate) use part_links::{part_link_link_reflection, part_link_state_reflection};
pub use particles::{
    EmitterMut, EmitterRef, NormalId, PARTICLE_EMITTER_APPEARANCE, PARTICLE_EMITTER_BURSTS,
    PARTICLE_EMITTER_COLLISION, PARTICLE_EMITTER_EMISSION, PARTICLE_EMITTER_OPERATOR,
    PARTICLE_EMITTER_OPERATOR_STATE, ParticleCollisionMode, ParticleEmitterPreset,
    ParticleFlipbookLayout, ParticleFlipbookMode, ParticleOrientation, ParticleSubEmitterTrigger,
    ShaderParameter,
};
#[doc(hidden)]
pub use particles::{
    particle_emitter_appearance, particle_emitter_bursts, particle_emitter_collision,
    particle_emitter_emission, particle_emitter_operator, particle_emitter_operator_state,
};
pub(crate) use particles::{
    particle_emitter_appearance_reflection, particle_emitter_bursts_reflection,
    particle_emitter_collision_reflection, particle_emitter_emission_reflection,
    particle_emitter_operator_reflection, particle_emitter_operator_state_reflection,
};
#[doc(hidden)]
pub use pathfinding::pathfinding_link_ends;
pub(crate) use pathfinding::pathfinding_link_ends_reflection;
pub use pathfinding::{PATHFINDING_LINK_ENDS, PathfindingLinkMut, PathfindingLinkRef};
#[doc(hidden)]
pub use pathfinding_service::pathfinding_service_paths;
pub(crate) use pathfinding_service::pathfinding_service_paths_reflection;
pub use pathfinding_service::{NavigationMut, NavigationRef, PATHFINDING_SERVICE_PATHS};
pub use physics_service::{
    CollisionGroup, PHYSICS_SERVICE_GROUPS, PHYSICS_SERVICE_QUERIES, PhysicsMut, PhysicsRef,
};
#[doc(hidden)]
pub use physics_service::{physics_service_groups, physics_service_queries};
pub(crate) use physics_service::{
    physics_service_groups_reflection, physics_service_queries_reflection,
};
pub use place_service::{
    PLACE_SERVICE_LISTING, PLACE_SERVICE_MOVES, PlaceSession, PlaceTarget, ScenesMut, ScenesRef,
};
#[doc(hidden)]
pub use place_service::{place_service_listing, place_service_moves};
pub(crate) use place_service::{place_service_listing_reflection, place_service_moves_reflection};
pub use places::{Arrival, PlaceDescriptor, PlaceMove};
pub use player_settings::{
    JoinData, PLAYER_ACCOUNT, PLAYER_ACTIONS, PLAYER_CHAT, PLAYER_CONTROLS, PLAYER_IDENTITY,
    PLAYER_NOTICES, PLAYER_QUERIES, PLAYER_SETTINGS, PLAYER_SOCIAL, PlayerMut, PlayerRef,
    TeleportState,
};
#[doc(hidden)]
pub use player_settings::{
    player_account, player_actions, player_chat, player_controls, player_identity, player_notices,
    player_queries, player_settings, player_social,
};
pub(crate) use player_settings::{
    player_account_reflection, player_actions_reflection, player_chat_reflection,
    player_notices_reflection, player_settings_reflection, player_social_reflection,
};
pub use players::PlayerId;
#[doc(hidden)]
pub use players_service::{
    PLAYERS_ACTIONS, PLAYERS_ROSTER, PLAYERS_SIGNALS, PlayersRef, RosterMut, RosterRef,
};
#[doc(hidden)]
pub use players_service::{players_actions, players_roster, players_signals};
pub(crate) use players_service::{
    players_actions_reflection, players_roster_reflection, players_signals_reflection,
};
pub use prompts::{
    InputType, KeyCode, PROXIMITY_PROMPT_SERVICE_OPTIONS, PROXIMITY_PROMPT_SERVICE_SHOWN,
    PROXIMITY_PROMPT_SERVICE_SIGNALS, PromptsMut, PromptsRef, ProximityPromptExclusivity,
    ProximityPromptMut, ProximityPromptRef, ProximityPromptStyle,
};
#[doc(hidden)]
pub use prompts::{
    proximity_prompt_service_options, proximity_prompt_service_shown,
    proximity_prompt_service_signals,
};
pub(crate) use prompts::{
    proximity_prompt_service_options_reflection, proximity_prompt_service_shown_reflection,
    proximity_prompt_service_signals_reflection,
};
pub use query::{RaycastHit, RaycastParams};
#[doc(hidden)]
pub use regions::lighting_scenario_blend;
pub(crate) use regions::lighting_scenario_blend_reflection;
pub use regions::{LIGHTING_SCENARIO_BLEND, LightingScenarioMut, LightingScenarioRef};
pub use remotes::{
    REMOTE_EVENT_FIRING, REMOTE_EVENT_QUERIES, REMOTE_EVENT_TRANSPORT, REMOTE_FUNCTION_QUERIES,
    REMOTE_FUNCTION_TRANSPORT, RemoteArguments, RemoteEventMut, RemoteEventRef, RemoteFunctionMut,
    RemoteFunctionRef,
};
#[doc(hidden)]
pub use remotes::{
    remote_event_firing, remote_event_queries, remote_event_transport, remote_function_queries,
    remote_function_transport,
};
pub(crate) use remotes::{
    remote_event_firing_reflection, remote_event_queries_reflection,
    remote_event_transport_reflection, remote_function_queries_reflection,
    remote_function_transport_reflection,
};
pub use replication::{
    REPLICATION_SERVICE_QUERIES, REPLICATION_SERVICE_RULES, ReplicationMut, ReplicationRef,
    ViewAnchor,
};
#[doc(hidden)]
pub use replication::{replication_service_queries, replication_service_rules};
pub(crate) use replication::{
    replication_service_queries_reflection, replication_service_rules_reflection,
};
pub use ribbons::{
    BEAM_RIBBON, BEAM_SHAPE, BeamMut, BeamRef, TRAIL_RIBBON, TRAIL_SHAPE, TextureMode, TrailMut,
    TrailRef,
};
#[doc(hidden)]
pub use ribbons::{beam_ribbon, beam_shape, trail_ribbon, trail_shape};
pub(crate) use ribbons::{
    beam_ribbon_reflection, beam_shape_reflection, trail_ribbon_reflection, trail_shape_reflection,
};
pub use rig_controls::{
    FOOT_PLACEMENT_CONTROL_FEET, FootPlacementControlMut, FootPlacementControlRef,
    IK_CONTROL_REACH, IkControlMut, IkControlRef, IkSolver, LOOK_AT_CONTROL_AIM, LookAtControlMut,
    LookAtControlRef, RIG_CONTROL_BASE, RIG_CONTROL_CHAIN, RIG_CONTROL_TARGET, RigControlMut,
    RigControlRef, SPRING_CONTROL_SPRING, SpringControlMut, SpringControlRef,
};
#[doc(hidden)]
pub use rig_controls::{
    foot_placement_control_feet, ik_control_reach, look_at_control_aim, rig_control_base,
    rig_control_chain, rig_control_target, spring_control_spring,
};
pub(crate) use rig_controls::{
    foot_placement_control_feet_reflection, ik_control_reach_reflection,
    look_at_control_aim_reflection, rig_control_base_reflection, rig_control_chain_reflection,
    rig_control_target_reflection, spring_control_spring_reflection,
};
pub use scene_frames::{
    SCENE_FRAME_DRAWING, SCENE_FRAME_VIEW, SceneFrameMut, SceneFrameRef, SceneFraming,
    SceneRenderMode,
};
#[doc(hidden)]
pub use scene_frames::{scene_frame_drawing, scene_frame_view};
pub(crate) use scene_frames::{scene_frame_drawing_reflection, scene_frame_view_reflection};
pub use scenes::{
    LoadOptions, LoadedScene, SceneEvent, SceneEventKind, SceneHandle, SceneRef, SceneState,
};
#[doc(hidden)]
pub use scrolling::scrolling_frame_canvas;
pub(crate) use scrolling::scrolling_frame_canvas_reflection;
pub use scrolling::{SCROLLING_FRAME_CANVAS, ScrollingFrameMut, ScrollingFrameRef};
#[doc(hidden)]
pub use service_misc::request_http;
pub use service_misc::{
    AntiAliasingMethod, EasingDirection, EasingStyle, GRAPHICS_SERVICE_QUALITY, GRAPHICS_SETTINGS,
    GraphicsMut, GraphicsQuality, GraphicsRef, HTTP_SERVICE_HELPERS, HTTP_SERVICE_QUERIES,
    HTTP_SERVICE_REQUESTS, HttpCallId, HttpMut, HttpRef, HttpRequest, HttpStreamId,
    PhysicsSettingsMut, PhysicsSettingsRef, TAG_SERVICE_INDEX, TEXT_SERVICE_METRICS,
    TWEEN_SERVICE_MATH, TWEEN_SERVICE_TWEENS, TagsMut, TagsRef, TextMut, TextRef, TweensMut,
    TweensRef, WebSocketId, WebSocketRequest,
};
#[doc(hidden)]
pub use service_misc::{
    graphics_service_quality, http_service_helpers, http_service_queries, http_service_requests,
    tag_service_index, text_service_metrics, tween_service_math, tween_service_tweens,
};
pub(crate) use service_misc::{http_service_requests_reflection, tween_service_tweens_reflection};
pub use services::{Bytes, GLOBAL_SCOPE, RemoteValue};
pub use settings_view::{SETTINGS_QUERIES, SETTINGS_REGISTRY, SettingsMut, SettingsRef};
#[doc(hidden)]
pub use settings_view::{settings_queries, settings_registry};
pub(crate) use settings_view::{settings_queries_reflection, settings_registry_reflection};
pub use shader_effects::{
    SHADER_EFFECT_PASS, SHADER_EFFECT_STATE, ShaderEffectMut, ShaderEffectRef,
};
#[doc(hidden)]
pub use shader_effects::{shader_effect_pass, shader_effect_state};
pub(crate) use shader_effects::{shader_effect_pass_reflection, shader_effect_state_reflection};
pub use shader_sources::{
    GUI_SHADER_COMPILE, GUI_SHADER_SOURCE, GuiShaderMut, GuiShaderRef, PARTICLE_OPERATOR_COMPILE,
    PARTICLE_OPERATOR_SOURCE, ParticleOperatorMut, ParticleOperatorRef, SURFACE_SHADER_COMPILE,
    SURFACE_SHADER_SOURCE, SurfaceShaderMut, SurfaceShaderRef,
};
#[doc(hidden)]
pub use shader_sources::{
    gui_shader_compile, gui_shader_source, particle_operator_compile, particle_operator_source,
    surface_shader_compile, surface_shader_source,
};
pub use sound::{
    PcmSamplesIn, SOUND_CONTROL, SOUND_PCM, SOUND_PLAYBACK, SOUND_ROUTING, SOUND_SIGNALS,
    SOUND_SPATIAL, SOUND_STATE, SoundMut, SoundRef, SoundRouteRef,
};
#[doc(hidden)]
pub use sound::{
    sound_control, sound_pcm, sound_playback, sound_routing, sound_signals, sound_spatial,
    sound_state,
};
pub(crate) use sound::{
    sound_control_reflection, sound_pcm_reflection, sound_playback_reflection,
    sound_routing_reflection, sound_signals_reflection, sound_spatial_reflection,
    sound_state_reflection,
};
pub use sound_effects::{
    CHORUS_SOUND_EFFECT_SHAPE, COMPRESSOR_SOUND_EFFECT_SHAPE, ChorusSoundEffectMut,
    ChorusSoundEffectRef, CompressorSoundEffectMut, CompressorSoundEffectRef,
    DISTORTION_SOUND_EFFECT_SHAPE, DistortionSoundEffectMut, DistortionSoundEffectRef,
    ECHO_SOUND_EFFECT_SHAPE, EQUALIZER_SOUND_EFFECT_BANDS, EchoSoundEffectMut, EchoSoundEffectRef,
    EqualizerSoundEffectMut, EqualizerSoundEffectRef, FLANGE_SOUND_EFFECT_SHAPE,
    FlangeSoundEffectMut, FlangeSoundEffectRef, PITCH_SHIFT_SOUND_EFFECT_SHAPE,
    PitchShiftSoundEffectMut, PitchShiftSoundEffectRef, SOUND_EFFECT_BASE, SoundEffectMut,
    SoundEffectRef, TREMOLO_SOUND_EFFECT_SHAPE, TremoloSoundEffectMut, TremoloSoundEffectRef,
};
#[doc(hidden)]
pub use sound_effects::{
    chorus_sound_effect_shape, compressor_sound_effect_shape, distortion_sound_effect_shape,
    echo_sound_effect_shape, equalizer_sound_effect_bands, flange_sound_effect_shape,
    pitch_shift_sound_effect_shape, sound_effect_base, tremolo_sound_effect_shape,
};
pub(crate) use sound_effects::{
    chorus_sound_effect_shape_reflection, compressor_sound_effect_shape_reflection,
    distortion_sound_effect_shape_reflection, echo_sound_effect_shape_reflection,
    equalizer_sound_effect_bands_reflection, flange_sound_effect_shape_reflection,
    pitch_shift_sound_effect_shape_reflection, sound_effect_base_reflection,
    tremolo_sound_effect_shape_reflection,
};
#[doc(hidden)]
pub use sound_groups::sound_group_mix;
pub(crate) use sound_groups::sound_group_mix_reflection;
pub use sound_groups::{SOUND_GROUP_MIX, SoundGroupMut, SoundGroupRef};
pub use sound_service::{
    AudioMut, AudioRef, ReverbType, SOUND_SERVICE_LISTENER, SOUND_SERVICE_LISTENING,
    SOUND_SERVICE_MIX,
};
#[doc(hidden)]
pub use sound_service::{sound_service_listener, sound_service_listening, sound_service_mix};
pub(crate) use sound_service::{
    sound_service_listener_reflection, sound_service_listening_reflection,
    sound_service_mix_reflection,
};
pub use spawners::{
    EntitySpawnerMut, EntitySpawnerRef, FOLIAGE_COUNTS, FOLIAGE_STREAMING, FoliageMut, FoliageRef,
};
#[doc(hidden)]
pub use spawners::{foliage_counts, foliage_streaming};
pub(crate) use spawners::{foliage_counts_reflection, foliage_streaming_reflection};
pub use stats::{
    STATS_ITEM_QUERIES, STATS_ITEM_VALUE, STATS_MEMORY, STATS_REPORTS, StatsItemMut, StatsItemRef,
    StatsMut, StatsRef,
};
#[doc(hidden)]
pub use stats::{stats_item_queries, stats_item_value, stats_memory, stats_reports};
pub(crate) use stats::{
    stats_item_queries_reflection, stats_item_value_reflection, stats_memory_reflection,
    stats_reports_reflection,
};
#[doc(hidden)]
pub use storage::storage_service_stores;
pub(crate) use storage::storage_service_stores_reflection;
pub use storage::{STORAGE_SERVICE_STORES, StorageMut, StorageRef, Store};
#[doc(hidden)]
pub use surfaces::surface_gui_surface;
pub(crate) use surfaces::surface_gui_surface_reflection;
pub use surfaces::{SURFACE_GUI_SURFACE, SurfaceGuiMut, SurfaceGuiRef, SurfaceGuiSizingMode};
pub use system_services::{
    FileHandleId, FileWatchId, FilesMut, GamePlatformMut, OS_INFO, OsMut, OsRef, Platform,
    SocketId, SocketsMut, SystemCallId, WINDOW_ACTIONS, WINDOW_SIGNALS, WINDOW_STATE,
    WINDOW_STATUS, WindowMode, WindowMut, WindowRef,
};
#[doc(hidden)]
pub use system_services::{os_info, window_actions, window_signals, window_state, window_status};
pub use terrain::{
    GenerateSettings, GroundMaterial, HeightRows, SculptOptions, TERRAIN_EDITS, TERRAIN_EXTENT,
    TERRAIN_JOBS, TERRAIN_MATERIALS, TERRAIN_QUERIES, TerrainCopy, TerrainLayer, TerrainLayers,
    TerrainMut, TerrainRef, TerrainRule, TerrainRules, TraceSettings, TracedWater,
};
#[doc(hidden)]
pub use terrain::{
    terrain_edits, terrain_extent, terrain_jobs, terrain_materials, terrain_queries,
};
pub(crate) use time::time_state_reflection;
pub use time::{TIME_STATE, TIME_STEP, TimeMut, TimeRef};
#[doc(hidden)]
pub use time::{time_state, time_step};
pub use translation::{
    TRANSLATION_TABLE_ENTRIES, TRANSLATION_TABLE_LOOKUP, TranslationRow, TranslationTableMut,
    TranslationTableRef,
};
#[doc(hidden)]
pub use translation::{translation_table_entries, translation_table_lookup};
pub(crate) use translation::{
    translation_table_entries_reflection, translation_table_lookup_reflection,
};
pub use ui_components::{
    Align, ApplyStrokeMode, AspectType, DominantAxis, EffectTarget, Flow, Justify, StrokeAlign,
};
pub use videos::{
    ResamplerMode, RollOffMode, ScaleType, VIDEO_FRAME_CONTROL, VIDEO_FRAME_PICTURE,
    VIDEO_FRAME_PLAYBACK, VIDEO_FRAME_SIGNALS, VIDEO_FRAME_STATE, VideoFrameMut, VideoFrameRef,
};
#[doc(hidden)]
pub use videos::{
    video_frame_control, video_frame_picture, video_frame_playback, video_frame_signals,
    video_frame_state,
};
pub(crate) use videos::{
    video_frame_control_reflection, video_frame_picture_reflection,
    video_frame_playback_reflection, video_frame_signals_reflection, video_frame_state_reflection,
};
pub use vr::{
    ControllerButton, UserTransform, VR_SERVICE_ACTIONS, VR_SERVICE_QUERIES, VR_SERVICE_SETTINGS,
    VR_SERVICE_SIGNALS, VR_SERVICE_STATE, VrController, VrLaserPointerMode, VrLocomotion,
    VrMovementDirection, VrMut, VrRef, VrScaling, VrSessionState, VrTouchpad, VrTouchpadMode,
    VrTurnMode,
};
#[doc(hidden)]
pub use vr::{
    vr_service_actions, vr_service_queries, vr_service_settings, vr_service_signals,
    vr_service_state,
};
pub use world_settings::{
    WORLD_CLOCK, WORLD_ENVIRONMENT, WORLD_GROUND, WORLD_QUERIES, WaterSample, WorldSettingsMut,
    WorldSettingsRef,
};
#[doc(hidden)]
pub use world_settings::{world_clock, world_environment, world_ground, world_queries};

use crate::instance::{ClassId, InstanceId};
use crate::world::World;

pub(crate) trait Finite: Copy {
    fn all_finite(self) -> bool;
}

impl Finite for f32 {
    fn all_finite(self) -> bool {
        self.is_finite()
    }
}

impl Finite for f64 {
    fn all_finite(self) -> bool {
        self.is_finite()
    }
}

impl Finite for glam::Vec2 {
    fn all_finite(self) -> bool {
        self.is_finite()
    }
}

impl Finite for glam::Vec3 {
    fn all_finite(self) -> bool {
        self.is_finite()
    }
}

impl Finite for math::Transform {
    fn all_finite(self) -> bool {
        self.position.is_finite() && self.rotation.is_finite()
    }
}

pub(crate) fn finite<T: Finite>(property: &'static str, value: T) -> Result<T, WorldError> {
    if value.all_finite() {
        Ok(value)
    } else {
        Err(WorldError::Invalid {
            property,
            reason: "must be finite".into(),
        })
    }
}

#[derive(Clone, Copy)]
pub struct WorldRead<'w> {
    world: &'w World,
    drawing: bool,
}

pub struct WorldEdit<'w> {
    world: &'w mut World,
    drawing: bool,
}

impl<'w> WorldRead<'w> {
    pub fn new(world: &'w World) -> Self {
        Self {
            world,
            drawing: false,
        }
    }

    pub fn drawing(mut self, drawing: bool) -> Self {
        self.drawing = drawing;
        self
    }

    pub fn id(&self) -> SceneId {
        self.world.scene_id()
    }

    pub fn resolve<T: Class>(&self, handle: Handle<T>) -> Result<InstanceId, WorldError> {
        handle::resolve(self.world, handle)
    }

    pub fn handle<T: Class>(&self, id: InstanceId) -> Result<Handle<T>, WorldError> {
        let found = self
            .world
            .node(id)
            .ok_or(WorldError::Gone { class: T::NAME, id })?;
        if !T::matches(found.class) {
            return Err(WorldError::WrongClass {
                expected: T::NAME,
                found: found.class.name(),
                id,
            });
        }
        Ok(Handle::new(self.id(), id))
    }

    pub fn object<T: Class<Family = Object>>(
        &self,
        handle: Handle<T>,
    ) -> Result<ObjectRef<'w>, WorldError> {
        let id = self.resolve(handle)?;
        ObjectRef::of(self.world, id, self.drawing)
    }

    pub fn component<C: Builtin>(
        &self,
        handle: Handle<Object>,
    ) -> Result<ComponentRef<'w, C>, WorldError> {
        self.object(handle)?.component::<C>()
    }

    pub fn name<T: Class>(&self, handle: Handle<T>) -> Result<&'w str, WorldError> {
        let id = self.resolve(handle)?;
        Ok(&self.world.node(id).expect("resolved").name)
    }

    pub fn parent<T: Class>(
        &self,
        handle: Handle<T>,
    ) -> Result<Option<Handle<Instance>>, WorldError> {
        Ok(self.instance(handle)?.parent())
    }

    pub fn instance_count(&self) -> usize {
        self.world.instances().len()
    }

    pub fn path_of<T: Class>(&self, handle: Handle<T>) -> String {
        match self.resolve(handle) {
            Ok(id) => self.path_of_id(id),
            Err(_) => "(gone)".into(),
        }
    }

    pub fn path_of_id(&self, id: crate::instance::InstanceId) -> String {
        let instances = self.world.instances();
        let root = self.world.data_model.root;
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some(current) = at.filter(|current| *current != root) {
            let Some(node) = instances.get(current) else {
                break;
            };
            names.push(node.name.clone());
            at = node.parent;
        }
        names.reverse();
        names.join(".")
    }

    pub fn service(&self, class: ClassId) -> Option<Handle<Instance>> {
        self.world
            .data_model
            .get_service(class)
            .map(|id| Handle::new(self.id(), id))
    }

    pub fn world(&self) -> &'w World {
        self.world
    }
}

impl<'w> WorldEdit<'w> {
    pub fn new(world: &'w mut World) -> Self {
        Self {
            world,
            drawing: false,
        }
    }

    pub fn drawing(mut self, drawing: bool) -> Self {
        self.drawing = drawing;
        self
    }

    pub fn read(&self) -> WorldRead<'_> {
        WorldRead {
            world: self.world,
            drawing: self.drawing,
        }
    }

    pub fn id(&self) -> SceneId {
        self.world.scene_id()
    }

    pub fn object<T: Class<Family = Object>>(
        &self,
        handle: Handle<T>,
    ) -> Result<ObjectRef<'_>, WorldError> {
        self.read().object(handle)
    }

    pub fn object_mut<T: Class<Family = Object>>(
        &mut self,
        handle: Handle<T>,
    ) -> Result<ObjectMut<'_>, WorldError> {
        let id = handle::resolve(self.world, handle)?;
        ObjectMut::of(self.world, id, self.drawing)
    }

    pub fn component<C: Builtin>(
        &self,
        handle: Handle<Object>,
    ) -> Result<ComponentRef<'_, C>, WorldError> {
        self.read().component(handle)
    }

    pub fn component_mut<C: Builtin>(
        &mut self,
        handle: Handle<Object>,
    ) -> Result<ComponentMut<'_, C>, WorldError> {
        let id = handle::resolve(self.world, handle)?;
        if self
            .world
            .object(id)
            .is_some_and(|object| object.has(C::KIND))
        {
            Ok(ComponentMut::unchecked(self.world, id))
        } else {
            Err(WorldError::Refused {
                operation: "change the component",
                reason: format!("the Object has no {}", C::KIND.name()),
            })
        }
    }

    pub fn create_object(
        &mut self,
        name: &str,
        parent: Option<Handle<Instance>>,
    ) -> Result<Handle<Object>, WorldError> {
        let id = self.world.create_object(name);
        if let Some(parent) = parent {
            let parent = handle::resolve(self.world, parent)?;
            self.place_new(id, parent)?;
        }
        Ok(Handle::new(self.id(), id))
    }

    pub(crate) fn place_new(
        &mut self,
        id: InstanceId,
        parent: InstanceId,
    ) -> Result<(), WorldError> {
        self.world
            .try_set_instance_parent(id, Some(parent))
            .map_err(|refusal| {
                let _ = self.world.instances_mut().destroy(id);
                WorldError::Refused {
                    operation: "parent",
                    reason: refusal.reason(),
                }
            })
    }

    pub fn set_parent<T: Class, P: Class>(
        &mut self,
        handle: Handle<T>,
        parent: Option<Handle<P>>,
    ) -> Result<(), WorldError> {
        self.instance_mut(handle)?
            .set_parent(parent.map(Handle::upcast))
    }

    pub fn set_name<T: Class>(&mut self, handle: Handle<T>, name: &str) -> Result<(), WorldError> {
        self.instance_mut(handle)?.set_name(name.to_owned())
    }

    pub fn destroy<T: Class>(&mut self, handle: Handle<T>) -> Result<(), WorldError> {
        self.instance_mut(handle)?.destroy()
    }

    pub fn world(&mut self) -> &mut World {
        self.world
    }
}
