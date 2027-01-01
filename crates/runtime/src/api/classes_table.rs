use super::capability::{Capability, Contexts};
use super::class::{ClassSpec, abstract_class, class, root_class, service, singleton};
use super::family::Family;
use crate::instance::ClassId::*;

const RIGGING: &[&str] = &["Object", "World"];
const GUI_ROOTS: &[&str] = &["PlayerUI", "EngineUI", "World", "Folder"];
const ADORNED_GUI_ROOTS: &[&str] = &["GuiLayerCollector", "PlayerUI", "EngineUI", "Object"];

pub(super) static CLASSES: &[ClassSpec] = &[
    root_class(),
    abstract_class("Constraint", "Instance")
        .under(RIGGING)
        .in_family(Family::Physics),
    abstract_class("FaceInstance", "Instance")
        .attached_to(&["Object"])
        .in_family(Family::Appearance),
    abstract_class("GuiBase", "Instance").in_family(Family::Interface),
    abstract_class("Light", "Instance")
        .attached_to(&["Object"])
        .leaf()
        .in_family(Family::Lighting),
    abstract_class("LuaSourceContainer", "Instance")
        .ubiquitous()
        .in_family(Family::Script),
    abstract_class("PartAdornment", "Instance").in_family(Family::Appearance),
    abstract_class("SoundEffect", "Instance")
        .attached_to(&["Sound", "SoundGroup"])
        .leaf()
        .in_family(Family::Sound),
    abstract_class("BaseScript", "LuaSourceContainer"),
    abstract_class("GuiBase2d", "GuiBase"),
    abstract_class("SlidingBallConstraint", "Constraint"),
    abstract_class("GuiLayerCollector", "GuiBase2d")
        .under(GUI_ROOTS)
        .accepts(&["GuiObject", "BillboardGui", "SurfaceGui"]),
    abstract_class("GuiObject", "GuiBase2d")
        .under(&["GuiBase2d"])
        .accepts(&["GuiObject"]),
    abstract_class("GuiButton", "GuiObject"),
    abstract_class("GuiLabel", "GuiObject"),
    service(World, "Instance").holds_things(),
    service(Players, "Instance").accepts(&["Player"]),
    service(Time, "Instance"),
    service(Shared, "Instance").stores(),
    service(Server, "Instance")
        .in_contexts(Contexts::SERVER_SIDE)
        .stores(),
    service(Client, "Instance").stores(),
    service(Tweens, "Instance"),
    service(Tags, "Instance"),
    service(Physics, "Instance"),
    service(Navigation, "Instance"),
    service(Audio, "Instance").accepts(&["Sound", "SoundGroup"]),
    service(Input, "Instance"),
    service(Chat, "Instance"),
    service(Http, "Instance"),
    service(Files, "Instance"),
    service(OS, "Instance"),
    service(Sockets, "Instance"),
    service(GamePlatform, "Instance"),
    service(Window, "Instance"),
    service(Storage, "Instance"),
    service(Scenes, "Instance"),
    service(Tests, "Instance").needs(Capability::TestAutomation),
    service(Log, "Instance"),
    service(Text, "Instance"),
    service(Stats, "Instance").accepts(&["StatsItem"]),
    service(Animations, "Instance"),
    service(Selection, "Instance")
        .in_contexts(Contexts::STUDIO)
        .needs(Capability::StudioEdit),
    service(History, "Instance")
        .in_contexts(Contexts::STUDIO)
        .needs(Capability::StudioEdit),
    service(EngineUI, "Instance")
        .needs(Capability::CoreUi)
        .accepts(&["GuiLayerCollector", "Folder", "LuaSourceContainer"]),
    service(UI, "Instance"),
    service(Scripts, "Instance"),
    service(Network, "Instance"),
    service(Settings, "Instance"),
    service(Replication, "Instance"),
    service(Prompts, "Instance"),
    service(Assets, "Instance"),
    service(VR, "Instance"),
    service(Localization, "Instance").accepts(&["TranslationTable"]),
    service(Materials, "Instance").accepts(&["MaterialVariant"]),
    service(Graphics, "Instance"),
    service(Reflection, "Instance"),
    service(Components, "Instance"),
    class(PathfindingLink, "Instance")
        .leaf()
        .in_family(Family::Physics),
    class(ShaderEffect, "Instance")
        .under(&["Environment", "Camera"])
        .leaf()
        .in_family(Family::Lighting),
    class(SurfaceShader, "Instance")
        .lives_in("Materials")
        .leaf()
        .in_family(Family::Appearance),
    class(ParticleOperator, "Instance")
        .lives_in("Shared")
        .leaf()
        .in_family(Family::Effect),
    class(GuiShader, "Instance")
        .lives_in("Shared")
        .leaf()
        .in_family(Family::Appearance),
    singleton(DataModel, "Instance")
        .unparentable()
        .in_family(Family::Service),
    class(StatsItem, "Instance")
        .attached_to(&["Stats", "StatsItem"])
        .accepts(&["StatsItem"]),
    class(Camera, "Instance").under(&["World", "SceneFrame"]),
    class(Script, "BaseScript").lives_in("Server"),
    class(ModuleScript, "LuaSourceContainer").lives_in("Shared"),
    class(ComponentDefinition, "LuaSourceContainer").lives_in("Shared"),
    class(System, "BaseScript").lives_in("Server"),
    class(ExecutionGroup, "Instance")
        .ubiquitous()
        .holds_things()
        .in_family(Family::Script)
        .lives_in("Server"),
    class(Animation, "Instance").in_family(Family::Animation),
    class(KeyframeSequence, "Instance")
        .accepts(&["Keyframe"])
        .in_family(Family::Animation),
    class(Keyframe, "Instance")
        .under(&["KeyframeSequence"])
        .accepts(&["Pose", "KeyframeMarker"])
        .in_family(Family::Animation),
    class(KeyframeMarker, "Instance")
        .attached_to(&["Keyframe"])
        .leaf()
        .in_family(Family::Animation),
    class(AnimationGraph, "Instance")
        .accepts(&["Animation", "KeyframeSequence", "Folder"])
        .in_family(Family::Animation),
    class(RetargetProfile, "Instance")
        .leaf()
        .in_family(Family::Animation),
    abstract_class("RigControl", "Instance").in_family(Family::Animation),
    class(IKControl, "RigControl")
        .leaf()
        .in_family(Family::Animation),
    class(LookAtControl, "RigControl")
        .leaf()
        .in_family(Family::Animation),
    class(FootPlacementControl, "RigControl")
        .leaf()
        .in_family(Family::Animation),
    class(SpringControl, "RigControl")
        .leaf()
        .in_family(Family::Animation),
    class(Pose, "Instance")
        .attached_to(&["Keyframe", "Pose"])
        .accepts(&["Pose"])
        .in_family(Family::Animation),
    class(RemoteEvent, "Instance")
        .ubiquitous()
        .in_family(Family::Script)
        .lives_in("Shared"),
    class(RemoteFunction, "Instance")
        .ubiquitous()
        .in_family(Family::Script)
        .lives_in("Shared"),
    class(Sound, "Instance")
        .accepts(&["SoundEffect"])
        .in_family(Family::Sound)
        .lives_in("Audio"),
    class(SoundGroup, "Instance")
        .accepts(&["SoundEffect", "SoundGroup"])
        .in_family(Family::Sound)
        .lives_in("Audio"),
    class(ChorusSoundEffect, "SoundEffect"),
    class(EchoSoundEffect, "SoundEffect"),
    class(EqualizerSoundEffect, "SoundEffect"),
    class(FlangeSoundEffect, "SoundEffect"),
    class(PitchShiftSoundEffect, "SoundEffect"),
    class(TremoloSoundEffect, "SoundEffect"),
    class(DistortionSoundEffect, "SoundEffect"),
    class(CompressorSoundEffect, "SoundEffect"),
    class(Object, "Instance")
        .holds_things()
        .in_family(Family::Object),
    class(Folder, "Instance")
        .ubiquitous()
        .holds_things()
        .in_family(Family::Object),
    class(TranslationTable, "Instance").in_family(Family::Value),
    class(Motor6D, "Instance")
        .under(RIGGING)
        .in_family(Family::Physics),
    class(Explosion, "Instance")
        .under(&["World"])
        .leaf()
        .in_family(Family::Effect),
    class(Decal, "FaceInstance"),
    class(MaterialVariant, "Instance")
        .under(&["Materials", "Folder"])
        .lives_in("Materials")
        .leaf()
        .in_family(Family::Appearance),
    class(Environment, "Instance")
        .under(&["World", "Object", "Folder"])
        .accepts(&["ShaderEffect"])
        .in_family(Family::Lighting),
    class(LightingScenario, "Instance")
        .under(&["World", "Object", "Folder", "LightingScenario"])
        .holds_things()
        .in_family(Family::Lighting),
    class(PointLight, "Light"),
    class(SpotLight, "Light"),
    class(SurfaceLight, "Light"),
    class(AreaLight, "Light"),
    class(ParticleEmitter, "Instance")
        .attached_to(&["Object"])
        .leaf()
        .in_family(Family::Effect),
    class(Foliage, "Instance")
        .ubiquitous()
        .leaf()
        .in_family(Family::Effect),
    class(BallSocketConstraint, "Constraint"),
    class(HingeConstraint, "Constraint"),
    class(RodConstraint, "Constraint"),
    class(RopeConstraint, "Constraint"),
    class(SpringConstraint, "Constraint"),
    class(PrismaticConstraint, "SlidingBallConstraint"),
    class(CylindricalConstraint, "SlidingBallConstraint"),
    class(UniversalConstraint, "Constraint"),
    class(TorsionSpringConstraint, "Constraint"),
    class(PlaneConstraint, "Constraint"),
    class(AlignPosition, "Constraint"),
    class(AlignOrientation, "Constraint"),
    class(LinearVelocity, "Constraint"),
    class(AngularVelocity, "Constraint"),
    class(VectorForce, "Constraint"),
    class(Torque, "Constraint"),
    class(LineForce, "Constraint"),
    class(Weld, "Instance")
        .under(RIGGING)
        .in_family(Family::Physics),
    class(NoCollisionConstraint, "Instance")
        .under(RIGGING)
        .in_family(Family::Physics),
    class(Beam, "Instance").in_family(Family::Effect),
    class(Trail, "Instance").in_family(Family::Effect),
    class(BindableEvent, "Instance")
        .ubiquitous()
        .in_family(Family::Script)
        .lives_in("Shared"),
    class(BindableFunction, "Instance")
        .ubiquitous()
        .in_family(Family::Script)
        .lives_in("Shared"),
    class(ScreenGui, "GuiLayerCollector").lives_in("PlayerUI"),
    class(BillboardGui, "GuiLayerCollector").under(ADORNED_GUI_ROOTS),
    class(SurfaceGui, "GuiLayerCollector").under(ADORNED_GUI_ROOTS),
    class(Frame, "GuiObject"),
    class(ImageLabel, "GuiLabel"),
    class(ImageButton, "GuiButton"),
    class(TextLabel, "GuiLabel"),
    class(TextButton, "GuiButton"),
    class(TextBox, "GuiObject"),
    class(ScrollingFrame, "GuiObject"),
    class(SceneFrame, "GuiObject").accepts(&["GuiObject", "Object", "Camera"]),
    class(VideoFrame, "GuiObject"),
    singleton(Player, "Instance")
        .player_replicated()
        .under(&["Players"])
        .accepts(&["PlayerUI", "Object"]),
    class(PlayerUI, "Instance")
        .player_replicated()
        .under(&["Player"])
        .accepts(&["GuiLayerCollector"])
        .in_family(Family::Interface),
    singleton(Terrain, "Instance").under(&["World", "Folder", "Object"]),
    singleton(Mouse, "Instance").unparentable(),
    singleton(PlayerMouse, "Mouse"),
];
