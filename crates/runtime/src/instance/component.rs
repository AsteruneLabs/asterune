mod animation;
mod characters;
mod constraints;
mod effects;
mod environment;
mod foliage;
mod gravity;
mod interaction;
mod lighting;
mod navigation;
mod parts;
mod players;
mod scripting;
mod services;
mod shader_effect;
mod shader_source;
mod sound;
mod values;

use std::borrow::{Borrow, BorrowMut};

pub use self::animation::{
    AnimationComponent, AnimationGraphComponent, AnimationsComponent, KeyframeComponent,
    KeyframeMarkerComponent, KeyframeSequenceComponent, PoseComponent, RetargetProfileComponent,
    RigControlComponent, RigControlKind,
};
pub use self::characters::{
    CONTROLLER_FLAGS, CONTROLLER_NUMBERS, ControllerInput, ControllerRuntime,
    FaceAppearanceComponent, FlagProperty, LayeredMove, MoveMix, MovementComponent, NumberProperty,
    layer_moves,
};
pub use self::constraints::{
    ActuatorType, AlignMode, ConstraintActuator, ConstraintBase, ConstraintBody,
    ConstraintComponent, ConstraintFrame, ConstraintLimits, JointComponent, JointKind,
    OrientationAlignType, PartLinkComponent, PartLinkKind, VelocityMode,
};
pub use self::effects::{BeamComponent, ExplosionComponent, ParticleComponent, TrailComponent};
pub use self::environment::{Environment, EnvironmentComponent, EnvironmentComponents};
pub use self::foliage::{
    CellBlob, FOLIAGE_CELL, FoliageBlobError, FoliageCell, FoliageComponent, FoliageShape,
    FoliageType, MAX_FOLIAGE_SHAPES, MAX_FOLIAGE_TYPES, Placement as FoliagePlacement,
    brush as foliage_brush, scatter as foliage_scatter,
};
pub use self::gravity::{
    COLLIDER_SHAPES, COLLISION_FIDELITIES, GRAVITY_FALLOFFS, GRAVITY_FIELD_SHAPES,
    GravityFieldSample, GravityFieldSampleSettings, gravity_at,
};
pub use self::interaction::{ChatComponent, PromptsComponent};
pub use self::lighting::{
    AtmosphereComponent, CloudsComponent, FogEffect, LightComponent, LightingRecord,
    LightingScenarioComponent, LightmapsComponent, PostEffectComponent, SceneEnvironment,
    SkyComponent,
};
pub use self::navigation::PathfindingComponent;
pub use self::parts::{MaterialVariantComponent, SurfaceAppearanceComponent};
pub use self::players::{PlayerComponent, PlayersServiceComponent};
pub use self::scripting::{
    ExecutionGroupComponent, RemoteComponent, RemoteDeliveryMode, ScriptComponent,
};
pub use self::services::{
    CAMERA_PROJECTIONS, CameraComponent, CameraInterpolation, DEFAULT_NEAR_CLIP,
    DEFAULT_VIEW_DISTANCE, DEFAULT_VIEWPORT, FOCUS_RING_COLOR, NetworkMutability,
    NetworkSettingsComponent, NetworkTransportChoice, PhysicsSettingsComponent,
    SelectionServiceComponent, StatsItemComponent, StatsMetric, TranslationTableComponent,
    UiComponent, VIEW_DISTANCE_RANGE, WorldRecord,
};
pub use self::shader_effect::ShaderEffectComponent;
pub use self::shader_source::{
    GUI_SHADER_TEMPLATE, PARTICLE_OPERATOR_TEMPLATE, SURFACE_SHADER_TEMPLATE,
    ShaderSourceComponent, effective_source,
};
pub use self::sound::{AudioComponent, SoundComponent, SoundEffectComponent, SoundGroupComponent};
pub use self::values::{
    ColorSequenceComponent, ColorSequenceKeypointComponent, NumberRangeComponent,
    NumberSequenceComponent, NumberSequenceKeypointComponent, constant_color_sequence,
    constant_number_sequence,
};
use crate::gui::{GuiLayerComponent, GuiObjectComponent};
use crate::instance::TerrainComponent;
use crate::instance::object::ObjectComponent;

#[derive(Clone, Debug, Default)]
pub enum InstanceComponent {
    #[default]
    None,
    Camera(CameraComponent),
    Object(crate::instance::object::ObjectComponent),
    Joint(JointComponent),
    Explosion(ExplosionComponent),
    FaceAppearance(FaceAppearanceComponent),
    LightingScenario(LightingScenarioComponent),
    MaterialVariant(MaterialVariantComponent),
    Light(LightComponent),
    Particle(ParticleComponent),
    Constraint(ConstraintComponent),
    PartLink(PartLinkComponent),
    Beam(BeamComponent),
    Trail(TrailComponent),
    Prompts(PromptsComponent),
    Chat(ChatComponent),
    Audio(AudioComponent),
    StatsItem(StatsItemComponent),
    SelectionService(SelectionServiceComponent),
    UI(UiComponent),
    Animations(AnimationsComponent),
    PhysicsSettings(PhysicsSettingsComponent),
    NetworkSettings(NetworkSettingsComponent),
    TranslationTable(TranslationTableComponent),
    Sound(SoundComponent),
    SoundGroup(SoundGroupComponent),
    SoundEffect(SoundEffectComponent),
    PlayersService(PlayersServiceComponent),
    Player(PlayerComponent),
    Script(ScriptComponent),
    ExecutionGroup(ExecutionGroupComponent),
    Pathfinding(PathfindingComponent),
    ShaderEffect(ShaderEffectComponent),
    ShaderSource(ShaderSourceComponent),
    Animation(AnimationComponent),
    KeyframeSequence(KeyframeSequenceComponent),
    Keyframe(KeyframeComponent),
    Pose(PoseComponent),
    KeyframeMarker(KeyframeMarkerComponent),
    AnimationGraph(AnimationGraphComponent),
    RetargetProfile(RetargetProfileComponent),
    RigControl(RigControlComponent),
    GuiLayer(GuiLayerComponent),
    GuiObject(GuiObjectComponent),
    Terrain(Box<TerrainComponent>),
    Environment(SceneEnvironment),
    WorldSettings(WorldRecord),
    Remote(RemoteComponent),
    Foliage(Box<FoliageComponent>),
}

pub trait ComponentData: Sized + 'static {
    const VARIANT: &'static str;

    fn of(component: &InstanceComponent) -> Option<&Self>;

    fn of_mut(component: &mut InstanceComponent) -> Option<&mut Self>;
}

macro_rules! component_data {
    ($($variant:ident => $ty:ident),* $(,)?) => {
        $(
            impl ComponentData for $ty {
                const VARIANT: &'static str = stringify!($variant);

                fn of(component: &InstanceComponent) -> Option<&Self> {
                    match component {
                        InstanceComponent::$variant(data) => Some(Borrow::borrow(data)),
                        _ => None,
                    }
                }

                fn of_mut(component: &mut InstanceComponent) -> Option<&mut Self> {
                    match component {
                        InstanceComponent::$variant(data) => Some(BorrowMut::borrow_mut(data)),
                        _ => None,
                    }
                }
            }
        )*

        pub const COMPONENT_DATA_TYPES: &[(&str, &str)] =
            &[$((stringify!($ty), stringify!($variant))),*];
    };
}

component_data! {
    Camera => CameraComponent,
    Object => ObjectComponent,
    Joint => JointComponent,
    Explosion => ExplosionComponent,
    FaceAppearance => FaceAppearanceComponent,
    LightingScenario => LightingScenarioComponent,
    MaterialVariant => MaterialVariantComponent,
    Light => LightComponent,
    Particle => ParticleComponent,
    Constraint => ConstraintComponent,
    PartLink => PartLinkComponent,
    Beam => BeamComponent,
    Trail => TrailComponent,
    Prompts => PromptsComponent,
    Chat => ChatComponent,
    Audio => AudioComponent,
    StatsItem => StatsItemComponent,
    SelectionService => SelectionServiceComponent,
    UI => UiComponent,
    Animations => AnimationsComponent,
    PhysicsSettings => PhysicsSettingsComponent,
    NetworkSettings => NetworkSettingsComponent,
    TranslationTable => TranslationTableComponent,
    Sound => SoundComponent,
    SoundGroup => SoundGroupComponent,
    SoundEffect => SoundEffectComponent,
    PlayersService => PlayersServiceComponent,
    Player => PlayerComponent,
    Script => ScriptComponent,
    ExecutionGroup => ExecutionGroupComponent,
    Pathfinding => PathfindingComponent,
    ShaderEffect => ShaderEffectComponent,
    ShaderSource => ShaderSourceComponent,
    Animation => AnimationComponent,
    KeyframeSequence => KeyframeSequenceComponent,
    Keyframe => KeyframeComponent,
    Pose => PoseComponent,
    KeyframeMarker => KeyframeMarkerComponent,
    AnimationGraph => AnimationGraphComponent,
    RetargetProfile => RetargetProfileComponent,
    RigControl => RigControlComponent,
    GuiLayer => GuiLayerComponent,
    GuiObject => GuiObjectComponent,
    Terrain => TerrainComponent,
    Environment => SceneEnvironment,
    WorldSettings => WorldRecord,
    Remote => RemoteComponent,
    Foliage => FoliageComponent,
}

macro_rules! object_component_data {
    ($($ty:ty => $get:ident, $get_mut:ident;)*) => {$(
        impl ComponentData for $ty {
            const VARIANT: &'static str = "Object";

            fn of(component: &InstanceComponent) -> Option<&Self> {
                match component {
                    InstanceComponent::Object(object) => object.$get(),
                    _ => None,
                }
            }

            fn of_mut(component: &mut InstanceComponent) -> Option<&mut Self> {
                match component {
                    InstanceComponent::Object(object) => object.$get_mut(),
                    _ => None,
                }
            }
        }
    )*};
}

object_component_data! {
    MovementComponent => movement, movement_mut;
}
