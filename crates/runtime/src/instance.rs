mod arena;
pub(crate) use arena::Census;
pub(crate) use arena::LoadedNode;
mod builder;
mod chunk;
mod class;
mod component;
pub mod composition;
pub mod ecs;
mod event;
pub mod geometry;
mod guid;
mod material_variants;
pub mod object;
pub mod paths;
pub mod placement;
pub mod refs;
mod region;
pub use refs::{remap_instance_refs, visit_instance_refs};
pub use region::Region;
mod spatial;
pub mod terrain;

pub use arena::{
    AncestorQuery, ArenaCheckpoint, ArenaDifferences, ArenaError, BuildIdHasher, BuiltinError,
    ComponentClass, ExternalRefs, InstanceArena, InstanceNode, InstanceOrigin, SaveFilter,
    TopologyChanges,
};
pub use builder::InstanceBuilder;
pub use class::{ClassId, superclass_of};
pub use component::{
    ActuatorType, AlignMode, AnimationComponent, AnimationGraphComponent, AnimationsComponent,
    AtmosphereComponent, AudioComponent, BeamComponent, CAMERA_PROJECTIONS, COLLIDER_SHAPES,
    COLLISION_FIDELITIES, COMPONENT_DATA_TYPES, CONTROLLER_FLAGS, CONTROLLER_NUMBERS,
    CameraComponent, CameraInterpolation, CellBlob, ChatComponent, CloudsComponent,
    ColorSequenceComponent, ColorSequenceKeypointComponent, ComponentData, ConstraintActuator,
    ConstraintBase, ConstraintBody, ConstraintComponent, ConstraintFrame, ConstraintLimits,
    ControllerInput, ControllerRuntime, DEFAULT_NEAR_CLIP, DEFAULT_VIEW_DISTANCE, DEFAULT_VIEWPORT,
    Environment, EnvironmentComponent, EnvironmentComponents, ExecutionGroupComponent,
    ExplosionComponent, FOCUS_RING_COLOR, FOLIAGE_CELL, FaceAppearanceComponent, FlagProperty,
    FogEffect, FoliageBlobError, FoliageCell, FoliageComponent, FoliagePlacement, FoliageShape,
    FoliageType, GRAVITY_FALLOFFS, GRAVITY_FIELD_SHAPES, GUI_SHADER_TEMPLATE, GravityFieldSample,
    GravityFieldSampleSettings, InstanceComponent, JointComponent, JointKind, KeyframeComponent,
    KeyframeMarkerComponent, KeyframeSequenceComponent, LayeredMove, LightComponent,
    LightingRecord, LightingScenarioComponent, LightmapsComponent, MAX_FOLIAGE_SHAPES,
    MAX_FOLIAGE_TYPES, MaterialVariantComponent, MoveMix, MovementComponent, NetworkMutability,
    NetworkSettingsComponent, NetworkTransportChoice, NumberProperty, NumberRangeComponent,
    NumberSequenceComponent, NumberSequenceKeypointComponent, OrientationAlignType,
    PARTICLE_OPERATOR_TEMPLATE, PartLinkComponent, PartLinkKind, ParticleComponent,
    PathfindingComponent, PhysicsSettingsComponent, PlayerComponent, PlayersServiceComponent,
    PoseComponent, PostEffectComponent, PromptsComponent, RemoteComponent, RemoteDeliveryMode,
    RetargetProfileComponent, RigControlComponent, RigControlKind, SURFACE_SHADER_TEMPLATE,
    SceneEnvironment, ScriptComponent, SelectionServiceComponent, ShaderEffectComponent,
    ShaderSourceComponent, SkyComponent, SoundComponent, SoundEffectComponent, SoundGroupComponent,
    StatsItemComponent, StatsMetric, SurfaceAppearanceComponent, TrailComponent,
    TranslationTableComponent, UiComponent, VIEW_DISTANCE_RANGE, VelocityMode, WorldRecord,
    constant_color_sequence, constant_number_sequence, effective_source, foliage_brush,
    foliage_scatter, gravity_at, layer_moves,
};
pub use event::{InstanceEvent, InstanceEventKind};
pub use geometry::{
    BakedGeometry, BooleanOp, Combined, EdgeKey, EditableMesh, GeometryComponent, GeometryError,
    GeometryRecord, GeometryShape, OperandRecord, RenderVertex,
};
pub use guid::{Guid, GuidGenerator, fresh_unique_id};
pub use material_variants::{MissingVariant, missing_material_variants};
pub use terrain::{TerrainComponent, TerrainField, TerrainMaterial, TerrainRecord};

pub use crate::gui::{
    ButtonProperties, GuiClipRect, GuiLayerComponent, GuiLayoutComponent, GuiLayoutRect,
    GuiObjectComponent, GuiObjectKind, TextProperties, TextXAlignment, TextYAlignment,
    resolve_gui_layout, resolve_gui_layout_in_rect,
};

pub type InstanceId = u64;
