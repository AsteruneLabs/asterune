use std::sync::Arc;

use glam::Vec3;

use super::value::{
    get_blob, get_bool, get_color, get_content, get_f32, get_i32, get_physical_properties, get_ref,
    get_string, get_transform, get_u32, get_vector2, get_vector3,
};
use super::{PropMap, PropVal};
use crate::enums::PhysicalProperties;
use crate::instance::object::{
    Animator, BodyMode, BuiltinComponent, CameraCollision, CameraNoise, CameraRig, Clickable,
    ClimbMode, Climbable, Collider, ColliderShape, ColliderSource, ComponentKind, Composer,
    Confiner, Controllable, Curve, CurveMesh, CurveScatter, CurveTerrain, DecalProjector,
    Destructible, Dolly, EntitySpawner, FallMode, FarLook, Fidelity, FirstPerson, FlyMode,
    FogVolume, Follow, FollowCurve, Geometry, GeometrySource, GravityField, GroupComposer,
    Highlight, ImpulseListener, ImpulseSource, KinematicTarget, LightProbeVolume, LodGroup, LookAt,
    MeshAsset, NavArea, ObjectComponent, Orbit, PanTilt, ParticleAttractor, Pose, ProximityPrompt,
    ReflectionProbe, Renderable, RigidBody, Shape, StateDrivenRig, SwimMode, TargetGroup,
    TerrainStamp, ThirdPerson, TrackedPose, Trigger, Volume, WalkMode, Water, WaterForm,
    finite_gravity_scale, optional_text,
};
use crate::instance::{GeometryRecord, SurfaceAppearanceComponent};

#[derive(Clone, Debug, Default)]
pub(crate) struct ObjectRecord {
    pub object: ObjectComponent,
    pub mesh: Option<GeometryRecord>,
    pub world_frame: bool,
}

impl ObjectRecord {
    pub(crate) fn of(object: &ObjectComponent) -> Self {
        let mut object = object.clone();
        let mesh = match object
            .geometry
            .as_mut()
            .map(|geometry| &mut geometry.source)
        {
            Some(source @ GeometrySource::Mesh(_)) => {
                let GeometrySource::Mesh(mesh) =
                    std::mem::replace(source, GeometrySource::Primitive(Shape::Block))
                else {
                    unreachable!("matched above")
                };
                Some(mesh.to_record())
            }
            _ => None,
        };
        let world_frame = object.world_authoritative();
        Self {
            object,
            mesh,
            world_frame,
        }
    }

    pub(crate) fn to_object(&self) -> ObjectComponent {
        let mut object = self.object.clone();
        if let (Some(mesh), Some(geometry)) = (&self.mesh, object.geometry.as_mut()) {
            geometry.source = GeometrySource::Mesh(Box::new(
                crate::instance::GeometryComponent::from_record(mesh),
            ));
        }
        object
    }

    pub(crate) fn forget_bake_requests(&mut self) {
        if let Some(probe) = self.object.reflection_probe_mut() {
            probe.bake_request = 0;
        }
        if let Some(volume) = self.object.light_probe_volume_mut() {
            volume.bake_request = 0;
        }
    }

    pub(crate) fn mesh_mut(&mut self) -> Option<&mut GeometryRecord> {
        self.mesh.as_mut()
    }
}

pub(crate) const LOCAL_TRANSFORM: &str = "LocalTransform";

pub(crate) const WORLD_TRANSFORM: &str = "Transform";
pub(crate) const SCALE: &str = "Scale";

pub(crate) fn presence(kind: ComponentKind) -> &'static str {
    kind.saved_key()
}

macro_rules! fields {
    ($($konst:ident = $name:literal),* $(,)?) => {
        $(pub(crate) const $konst: &str = $name;)*
    };
}

fields! {
    GEOMETRY_SHAPE = "Geometry.Shape",
    GEOMETRY_SIZE = "Geometry.Size",
    GEOMETRY_MESH = "Geometry.Mesh",
    GEOMETRY_DEFORMATION = "Geometry.Deformation",
    GEOMETRY_OPERANDS = "Geometry.Operands",
    GEOMETRY_EXTENT = "Geometry.Extent",
    GEOMETRY_ASSET = "Geometry.Asset",
    GEOMETRY_MESH_OFFSET = "Geometry.MeshOffset",
    GEOMETRY_MESH_SCALE = "Geometry.MeshScale",
    RENDER_COLOR = "Renderable.Color",
    RENDER_MATERIAL = "Renderable.Material",
    RENDER_TRANSPARENCY = "Renderable.Transparency",
    RENDER_REFLECTANCE = "Renderable.Reflectance",
    RENDER_CAST_SHADOW = "Renderable.CastShadow",
    RENDER_LIGHTMAP_SCALE = "Renderable.LightmapScale",
    RENDER_VISIBLE = "Renderable.Visible",
    RENDER_LAYER = "Renderable.RenderLayer",
    RENDER_VISIBILITY_MASK = "Renderable.VisibilityMask",
    RENDER_MATERIAL_ASSET = "Renderable.MaterialAsset",
    RENDER_MATERIAL_VARIANT = "Renderable.MaterialVariant",
    RENDER_TEXTURE = "Renderable.TextureId",
    RENDER_VERTEX_COLOR = "Renderable.VertexColor",
    RENDER_SURFACE = "Renderable.Surface",
    RENDER_HIDDEN_BONES = "Renderable.HiddenBones",
    COLLIDER_ENABLED = "Collider.Enabled",
    COLLIDER_SHAPE = "Collider.Shape",
    COLLIDER_SIZE = "Collider.Size",
    COLLIDER_FIDELITY = "Collider.Fidelity",
    COLLIDER_SENSOR = "Collider.Sensor",
    COLLIDER_CAN_QUERY = "Collider.CanQuery",
    COLLIDER_CAN_TOUCH = "Collider.CanTouch",
    COLLIDER_MASSLESS = "Collider.Massless",
    COLLIDER_MATERIAL = "Collider.Material",
    COLLIDER_PHYSICAL = "Collider.CustomPhysicalProperties",
    COLLIDER_GROUP = "Collider.CollisionGroup",
    COLLIDER_SURFACE_VELOCITY = "Collider.SurfaceVelocity",
    BODY_MODE = "RigidBody.Mode",
    BODY_TARGET = "RigidBody.Target",
    BODY_PARENT_OFFSET = "RigidBody.ParentOffset",
    BODY_LINEAR_VELOCITY = "RigidBody.LinearVelocity",
    BODY_ANGULAR_VELOCITY = "RigidBody.AngularVelocity",
    BODY_GRAVITY_SCALE = "RigidBody.GravityScale",
    BODY_MASS = "RigidBody.Mass",
    BODY_MASSLESS = "RigidBody.Massless",
    CONTROLLABLE_CONTEXTS = "Controllable.Contexts",
    WALK_MODE_WALKSPEED = "WalkMode.WalkSpeed",
    WALK_MODE_ACCELERATION = "WalkMode.Acceleration",
    WALK_MODE_DECELERATION = "WalkMode.Deceleration",
    WALK_MODE_RESPONSIVENESS = "WalkMode.Responsiveness",
    WALK_MODE_STEPHEIGHT = "WalkMode.StepHeight",
    WALK_MODE_MAXSLOPEANGLE = "WalkMode.MaxSlopeAngle",
    WALK_MODE_FLOORSNAPDISTANCE = "WalkMode.FloorSnapDistance",
    WALK_MODE_COYOTETIME = "WalkMode.CoyoteTime",
    WALK_MODE_AUTOJUMP = "WalkMode.AutoJump",
    WALK_MODE_ROOTMOTION = "WalkMode.RootMotion",
    FALL_MODE_JUMPHEIGHT = "FallMode.JumpHeight",
    FALL_MODE_AIRACCELERATION = "FallMode.AirAcceleration",
    FALL_MODE_AIRJUMPS = "FallMode.AirJumps",
    FALL_MODE_JUMPBUFFERTIME = "FallMode.JumpBufferTime",
    FALL_MODE_GRAVITYSCALE = "FallMode.GravityScale",
    SWIM_MODE_SPEED = "SwimMode.Speed",
    SWIM_MODE_ACCELERATION = "SwimMode.Acceleration",
    SWIM_MODE_VERTICALACCELERATION = "SwimMode.VerticalAcceleration",
    SWIM_MODE_RESPONSIVENESS = "SwimMode.Responsiveness",
    SWIM_MODE_DEPTH = "SwimMode.Depth",
    CLIMB_MODE_SPEED = "ClimbMode.Speed",
    CLIMB_MODE_REACH = "ClimbMode.Reach",
    CLIMB_MODE_ENGAGE = "ClimbMode.Engage",
    FLY_MODE_ACTIVE = "FlyMode.Active",
    FLY_MODE_SPEED = "FlyMode.Speed",
    FLY_MODE_ACCELERATION = "FlyMode.Acceleration",
    TRIGGER_ENABLED = "Trigger.Enabled",
    TRIGGER_BELOW = "Trigger.Below",
    CAMERA_COLLISION_RADIUS = "CameraCollision.Radius",
    CAMERA_COLLISION_DAMPING = "CameraCollision.Damping",
    CAMERA_RIG_ENABLED = "CameraRig.Enabled",
    CAMERA_RIG_PRIORITY = "CameraRig.Priority",
    CAMERA_RIG_CHANNELS = "CameraRig.Channels",
    CAMERA_RIG_FIELDOFVIEW = "CameraRig.FieldOfView",
    CAMERA_RIG_BLENDTIME = "CameraRig.BlendTime",
    CAMERA_RIG_BLENDSTYLE = "CameraRig.BlendStyle",
    CAMERA_RIG_UPDATEALWAYS = "CameraRig.UpdateAlways",
    FOLLOW_TARGET = "Follow.Target",
    FOLLOW_OFFSET = "Follow.Offset",
    FOLLOW_INTARGETSPACE = "Follow.InTargetSpace",
    FOLLOW_DAMPING = "Follow.Damping",
    ORBIT_TARGET = "Orbit.Target",
    ORBIT_DISTANCE = "Orbit.Distance",
    ORBIT_MINDISTANCE = "Orbit.MinDistance",
    ORBIT_MAXDISTANCE = "Orbit.MaxDistance",
    ORBIT_YAW = "Orbit.Yaw",
    ORBIT_PITCH = "Orbit.Pitch",
    ORBIT_HEIGHT = "Orbit.Height",
    ORBIT_DAMPING = "Orbit.Damping",
    ORBIT_ZOOMACTION = "Orbit.ZoomAction",
    ORBIT_FIRSTPERSONBELOW = "Orbit.FirstPersonBelow",
    ORBIT_ZOOMDAMPING = "Orbit.ZoomDamping",
    THIRD_PERSON_TARGET = "ThirdPerson.Target",
    THIRD_PERSON_DISTANCE = "ThirdPerson.Distance",
    THIRD_PERSON_SHOULDEROFFSET = "ThirdPerson.ShoulderOffset",
    THIRD_PERSON_DAMPING = "ThirdPerson.Damping",
    FIRST_PERSON_TARGET = "FirstPerson.Target",
    FIRST_PERSON_HEIGHT = "FirstPerson.Height",
    DOLLY_PATH = "Dolly.Path",
    DOLLY_POSITION = "Dolly.Position",
    DOLLY_TRACK = "Dolly.Track",
    DOLLY_DAMPING = "Dolly.Damping",
    LOOK_AT_TARGET = "LookAt.Target",
    LOOK_AT_OFFSET = "LookAt.Offset",
    LOOK_AT_DAMPING = "LookAt.Damping",
    COMPOSER_TARGET = "Composer.Target",
    COMPOSER_OFFSET = "Composer.Offset",
    COMPOSER_SCREENX = "Composer.ScreenX",
    COMPOSER_SCREENY = "Composer.ScreenY",
    COMPOSER_DEADZONEWIDTH = "Composer.DeadZoneWidth",
    COMPOSER_DEADZONEHEIGHT = "Composer.DeadZoneHeight",
    COMPOSER_SOFTZONEWIDTH = "Composer.SoftZoneWidth",
    COMPOSER_SOFTZONEHEIGHT = "Composer.SoftZoneHeight",
    COMPOSER_DAMPING = "Composer.Damping",
    PAN_TILT_YAW = "PanTilt.Yaw",
    PAN_TILT_PITCH = "PanTilt.Pitch",
    PAN_TILT_MINPITCH = "PanTilt.MinPitch",
    PAN_TILT_MAXPITCH = "PanTilt.MaxPitch",
    PAN_TILT_ACTION = "PanTilt.Action",
    PAN_TILT_SENSITIVITY = "PanTilt.Sensitivity",
    CONFINER_BOUNDS = "Confiner.Bounds",
    CONFINER_PADDING = "Confiner.Padding",
    CAMERA_NOISE_AMPLITUDE = "CameraNoise.Amplitude",
    CAMERA_NOISE_POSITIONAMPLITUDE = "CameraNoise.PositionAmplitude",
    CAMERA_NOISE_FREQUENCY = "CameraNoise.Frequency",
    IMPULSE_SOURCE_SHAPE = "ImpulseSource.Shape",
    IMPULSE_SOURCE_STRENGTH = "ImpulseSource.Strength",
    IMPULSE_SOURCE_DURATION = "ImpulseSource.Duration",
    IMPULSE_SOURCE_RADIUS = "ImpulseSource.Radius",
    IMPULSE_SOURCE_PROPAGATIONSPEED = "ImpulseSource.PropagationSpeed",
    IMPULSE_SOURCE_CHANNELS = "ImpulseSource.Channels",
    IMPULSE_LISTENER_CHANNELS = "ImpulseListener.Channels",
    IMPULSE_LISTENER_GAIN = "ImpulseListener.Gain",
    TRACKED_POSE_SOURCE = "TrackedPose.Source",
    CURVE_TYPE = "Curve.Type",
    CURVE_CLOSED = "Curve.Closed",
    CURVE_POINTS = "Curve.Points",
    DESTRUCTIBLE_PATTERN = "Destructible.Pattern",
    DESTRUCTIBLE_PIECES = "Destructible.Pieces",
    DESTRUCTIBLE_SEED = "Destructible.Seed",
    DESTRUCTIBLE_INSIDE_COLOR = "Destructible.InsideColor",
    DESTRUCTIBLE_INSIDE_MATERIAL = "Destructible.InsideMaterial",
    DESTRUCTIBLE_INSIDE_TEXTURE = "Destructible.InsideTexture",
    DESTRUCTIBLE_STRENGTH = "Destructible.Strength",
    DESTRUCTIBLE_DAMAGE_RADIUS = "Destructible.DamageRadius",
    DESTRUCTIBLE_BREAK_ON_IMPACT = "Destructible.BreakOnImpact",
    DESTRUCTIBLE_COLLAPSE = "Destructible.Collapse",
    DESTRUCTIBLE_DEBRIS_LIFETIME = "Destructible.DebrisLifetime",
    DESTRUCTIBLE_MAX_DEBRIS = "Destructible.MaxDebris",
    FAR_LOOK_FROM_LEVEL = "FarLook.FromLevel",
    FAR_LOOK_COLOR_MAP = "FarLook.ColorMap",
    FAR_LOOK_NORMAL_MAP = "FarLook.NormalMap",
    FAR_LOOK_ROUGHNESS_MAP = "FarLook.RoughnessMap",
    FAR_LOOK_METALNESS_MAP = "FarLook.MetalnessMap",
    FAR_LOOK_OCCLUSION_MAP = "FarLook.OcclusionMap",
    FAR_LOOK_EMISSIVE_MASK = "FarLook.EmissiveMask",
    FOLLOW_CURVE_CURVE = "FollowCurve.Curve",
    FOLLOW_CURVE_SPEED = "FollowCurve.Speed",
    FOLLOW_CURVE_DISTANCE = "FollowCurve.Distance",
    FOLLOW_CURVE_END = "FollowCurve.End",
    FOLLOW_CURVE_ALIGN = "FollowCurve.Align",
    FOLLOW_CURVE_PLAYING = "FollowCurve.Playing",
    FOLLOW_CURVE_OFFSET = "FollowCurve.Offset",
    CURVE_MESH_CURVE = "CurveMesh.Curve",
    CURVE_MESH_PROFILE = "CurveMesh.Profile",
    CURVE_MESH_WIDTH = "CurveMesh.Width",
    CURVE_MESH_HEIGHT = "CurveMesh.Height",
    CURVE_MESH_SIDES = "CurveMesh.Sides",
    CURVE_MESH_SPACING = "CurveMesh.Spacing",
    CURVE_MESH_TEXTURE_LENGTH = "CurveMesh.TextureLength",
    CURVE_TERRAIN_ENABLED = "CurveTerrain.Enabled",
    CURVE_TERRAIN_CURVE = "CurveTerrain.Curve",
    CURVE_TERRAIN_MODE = "CurveTerrain.Mode",
    CURVE_TERRAIN_WIDTH = "CurveTerrain.Width",
    CURVE_TERRAIN_DEPTH = "CurveTerrain.Depth",
    CURVE_TERRAIN_MATERIAL = "CurveTerrain.Material",
    CURVE_TERRAIN_LAYER = "CurveTerrain.Layer",
    CURVE_TERRAIN_SHOULDER = "CurveTerrain.Shoulder",
    CURVE_TERRAIN_SOFTNESS = "CurveTerrain.Softness",
    CURVE_TERRAIN_BREAKUP = "CurveTerrain.Breakup",
    CURVE_TERRAIN_ORDER = "CurveTerrain.Order",
    TERRAIN_STAMP_ENABLED = "TerrainStamp.Enabled",
    TERRAIN_STAMP_SHAPE = "TerrainStamp.Shape",
    TERRAIN_STAMP_IMAGE = "TerrainStamp.Image",
    TERRAIN_STAMP_SIZE = "TerrainStamp.Size",
    TERRAIN_STAMP_SEED = "TerrainStamp.Seed",
    TERRAIN_STAMP_MODE = "TerrainStamp.Mode",
    TERRAIN_STAMP_FALLOFF = "TerrainStamp.Falloff",
    TERRAIN_STAMP_MATERIAL = "TerrainStamp.Material",
    TERRAIN_STAMP_LAYER = "TerrainStamp.Layer",
    TERRAIN_STAMP_BARE_SLOPE = "TerrainStamp.BareSlope",
    TERRAIN_STAMP_ORDER = "TerrainStamp.Order",
    WATER_ENABLED = "Water.Enabled",
    WATER_FORM = "Water.Form",
    WATER_CURVE = "Water.Curve",
    WATER_WIDTH = "Water.Width",
    WATER_DEPTH = "Water.Depth",
    WATER_BANK = "Water.Bank",
    WATER_BED_MATERIAL = "Water.BedMaterial",
    WATER_BED_LAYER = "Water.BedLayer",
    WATER_SPEED = "Water.Speed",
    WATER_REACH = "Water.Reach",
    WATER_COLOR = "Water.Color",
    WATER_TRANSPARENCY = "Water.Transparency",
    WATER_WAVE_SIZE = "Water.WaveSize",
    WATER_WAVE_SPEED = "Water.WaveSpeed",
    WATER_WAVE_LENGTH = "Water.WaveLength",
    WATER_WAVE_DIRECTION = "Water.WaveDirection",
    WATER_WAVE_SPREAD = "Water.WaveSpread",
    WATER_CHOPPINESS = "Water.Choppiness",
    WATER_RIPPLES = "Water.Ripples",
    WATER_REFLECTANCE = "Water.Reflectance",
    WATER_ROUGHNESS = "Water.Roughness",
    WATER_REFRACTION = "Water.Refraction",
    WATER_CAUSTICS = "Water.Caustics",
    WATER_SCATTERING = "Water.Scattering",
    WATER_SCATTER_COLOR = "Water.ScatterColor",
    WATER_FOAM = "Water.Foam",
    WATER_SHORE_FOAM = "Water.ShoreFoam",
    WATER_FOAM_COLOR = "Water.FoamColor",
    WATER_LIVE = "Water.Live",
    WATER_SOUND_VOLUME = "Water.SoundVolume",
    CURVE_SCATTER_CURVE = "CurveScatter.Curve",
    CURVE_SCATTER_TEMPLATE = "CurveScatter.Template",
    CURVE_SCATTER_SPACING = "CurveScatter.Spacing",
    CURVE_SCATTER_JITTER = "CurveScatter.Jitter",
    CURVE_SCATTER_SPREAD = "CurveScatter.Spread",
    CURVE_SCATTER_ALIGN = "CurveScatter.Align",
    CURVE_SCATTER_TURN = "CurveScatter.Turn",
    CURVE_SCATTER_SEED = "CurveScatter.Seed",
    CURVE_SCATTER_STRETCH = "CurveScatter.Stretch",
    CURVE_SCATTER_OFFSET = "CurveScatter.Offset",
    TARGET_GROUP_TAG = "TargetGroup.Tag",
    TARGET_GROUP_PADDING = "TargetGroup.Padding",
    GROUP_COMPOSER_TARGET = "GroupComposer.Target",
    GROUP_COMPOSER_FRAMING = "GroupComposer.Framing",
    GROUP_COMPOSER_ADJUSTFIELDOFVIEW = "GroupComposer.AdjustFieldOfView",
    GROUP_COMPOSER_MINFIELDOFVIEW = "GroupComposer.MinFieldOfView",
    GROUP_COMPOSER_MAXFIELDOFVIEW = "GroupComposer.MaxFieldOfView",
    GROUP_COMPOSER_MINDISTANCE = "GroupComposer.MinDistance",
    GROUP_COMPOSER_MAXDISTANCE = "GroupComposer.MaxDistance",
    GROUP_COMPOSER_DAMPING = "GroupComposer.Damping",
    STATE_DRIVEN_RIG_TARGET = "StateDrivenRig.Target",
    LOD_MODE = "LodGroup.Mode",
    LOD_RANGE = "LodGroup.VisibilityRange",
    RIG_SKELETON_ROOT = "Animator.SkeletonRoot",
    MOVEMENT_ENABLED = "Movement.Enabled",
    MOVEMENT_HIPHEIGHT = "Movement.HipHeight",
    MOVEMENT_TURNSPEED = "Movement.TurnSpeed",
    MOVEMENT_MASS = "Movement.Mass",
    MOVEMENT_PUSHSTRENGTH = "Movement.PushStrength",
    MOVEMENT_AUTOROTATE = "Movement.AutoRotate",
    MOVEMENT_ROOT = "Movement.Root",
    MOVEMENT_HITBOXSIZE = "Movement.HitboxSize",
    MOVEMENT_UPDIRECTION = "Movement.UpDirection",
    MOVEMENT_COLLISIONTYPE = "Movement.CollisionType",
    HIGHLIGHT_ENABLED = "Highlight.Enabled",
    HIGHLIGHT_SHAPE = "Highlight.Shape",
    HIGHLIGHT_COLOR = "Highlight.Color",
    HIGHLIGHT_TRANSPARENCY = "Highlight.Transparency",
    HIGHLIGHT_LINETHICKNESS = "Highlight.LineThickness",
    HIGHLIGHT_FILLCOLOR = "Highlight.FillColor",
    HIGHLIGHT_FILLTRANSPARENCY = "Highlight.FillTransparency",
    HIGHLIGHT_ALWAYSONTOP = "Highlight.AlwaysOnTop",
    GRAVITY_FIELD_ENABLED = "GravityField.Enabled",
    GRAVITY_FIELD_SHAPE = "GravityField.Shape",
    GRAVITY_FIELD_STRENGTH = "GravityField.Strength",
    GRAVITY_FIELD_RADIUS = "GravityField.Radius",
    GRAVITY_FIELD_DIRECTION = "GravityField.Direction",
    GRAVITY_FIELD_FALLOFF = "GravityField.Falloff",
    GRAVITY_FIELD_PRIORITY = "GravityField.Priority",
    GRAVITY_FIELD_ADDITIVE = "GravityField.Additive",
    CLICKABLE_MAXACTIVATIONDISTANCE = "Clickable.MaxActivationDistance",
    PARTICLE_ATTRACTOR_ENABLED = "ParticleAttractor.Enabled",
    PARTICLE_ATTRACTOR_STRENGTH = "ParticleAttractor.Strength",
    PARTICLE_ATTRACTOR_SHAPE = "ParticleAttractor.Shape",
    PARTICLE_ATTRACTOR_RADIUS = "ParticleAttractor.Radius",
    PARTICLE_ATTRACTOR_ATTENUATION = "ParticleAttractor.Attenuation",
    PARTICLE_ATTRACTOR_DIRECTIONALITY = "ParticleAttractor.Directionality",
    ENTITY_SPAWNER_ENABLED = "EntitySpawner.Enabled",
    ENTITY_SPAWNER_COUNT = "EntitySpawner.Count",
    ENTITY_SPAWNER_SHAPE = "EntitySpawner.Shape",
    ENTITY_SPAWNER_COLOR = "EntitySpawner.Color",
    ENTITY_SPAWNER_ENTITYSIZE = "EntitySpawner.EntitySize",
    ENTITY_SPAWNER_SPEED = "EntitySpawner.Speed",
    ENTITY_SPAWNER_SPIN = "EntitySpawner.Spin",
    ENTITY_SPAWNER_LIFETIME = "EntitySpawner.Lifetime",
    ENTITY_SPAWNER_GRAVITYSCALE = "EntitySpawner.GravityScale",
    FOG_VOLUME_ENABLED = "FogVolume.Enabled",
    FOG_VOLUME_SHAPE = "FogVolume.Shape",
    FOG_VOLUME_DENSITY = "FogVolume.Density",
    FOG_VOLUME_ALBEDO = "FogVolume.Albedo",
    FOG_VOLUME_EMISSION = "FogVolume.Emission",
    FOG_VOLUME_EMISSIONBRIGHTNESS = "FogVolume.EmissionBrightness",
    FOG_VOLUME_HEIGHTFALLOFF = "FogVolume.HeightFalloff",
    FOG_VOLUME_EDGEFADE = "FogVolume.EdgeFade",
    FOG_VOLUME_ANISOTROPY = "FogVolume.Anisotropy",
    FOG_VOLUME_NOISE = "FogVolume.Noise",
    FOG_VOLUME_NOISESCALE = "FogVolume.NoiseScale",
    FOG_VOLUME_NOISEVELOCITY = "FogVolume.NoiseVelocity",
    FOG_VOLUME_DENSITYTEXTURE = "FogVolume.DensityTexture",
    REFLECTION_PROBE_ENABLED = "ReflectionProbe.Enabled",
    REFLECTION_PROBE_INTENSITY = "ReflectionProbe.Intensity",
    REFLECTION_PROBE_BLENDDISTANCE = "ReflectionProbe.BlendDistance",
    REFLECTION_PROBE_PARALLAXCORRECTION = "ReflectionProbe.ParallaxCorrection",
    REFLECTION_PROBE_UPDATEMODE = "ReflectionProbe.UpdateMode",
    REFLECTION_PROBE_PROJECTIONSIZE = "ReflectionProbe.ProjectionSize",
    REFLECTION_PROBE_PROJECTIONOFFSET = "ReflectionProbe.ProjectionOffset",
    REFLECTION_PROBE_PRIORITY = "ReflectionProbe.Priority",
    REFLECTION_PROBE_BAKEDLIGHTING = "ReflectionProbe.BakedLighting",
    LIGHT_PROBE_VOLUME_ENABLED = "LightProbeVolume.Enabled",
    LIGHT_PROBE_VOLUME_INTENSITY = "LightProbeVolume.Intensity",
    LIGHT_PROBE_VOLUME_PROBESPACING = "LightProbeVolume.ProbeSpacing",
    LIGHT_PROBE_VOLUME_BOUNCES = "LightProbeVolume.Bounces",
    LIGHT_PROBE_VOLUME_BLENDDISTANCE = "LightProbeVolume.BlendDistance",
    LIGHT_PROBE_VOLUME_SKYOCCLUSION = "LightProbeVolume.SkyOcclusion",
    LIGHT_PROBE_VOLUME_NORMALBIAS = "LightProbeVolume.NormalBias",
    LIGHT_PROBE_VOLUME_VIEWBIAS = "LightProbeVolume.ViewBias",
    LIGHT_PROBE_VOLUME_PRIORITY = "LightProbeVolume.Priority",
    LIGHT_PROBE_VOLUME_BAKEDLIGHTING = "LightProbeVolume.BakedLighting",
    DECAL_PROJECTOR_ENABLED = "DecalProjector.Enabled",
    DECAL_PROJECTOR_TEXTURE = "DecalProjector.Texture",
    DECAL_PROJECTOR_NORMALMAP = "DecalProjector.NormalMap",
    DECAL_PROJECTOR_SURFACEMAP = "DecalProjector.SurfaceMap",
    DECAL_PROJECTOR_COLOR = "DecalProjector.Color",
    DECAL_PROJECTOR_TRANSPARENCY = "DecalProjector.Transparency",
    DECAL_PROJECTOR_ANGLEFADE = "DecalProjector.AngleFade",
    DECAL_PROJECTOR_SORTORDER = "DecalProjector.SortOrder",
    VOLUME_ENABLED = "Volume.Enabled",
    VOLUME_GLOBAL = "Volume.Global",
    VOLUME_SHAPE = "Volume.Shape",
    VOLUME_PRIORITY = "Volume.Priority",
    VOLUME_BLENDDISTANCE = "Volume.BlendDistance",
    VOLUME_WEIGHT = "Volume.Weight",
    VOLUME_REVERB = "Volume.Reverb",
    PROXIMITY_PROMPT_ENABLED = "ProximityPrompt.Enabled",
    PROXIMITY_PROMPT_ACTIONTEXT = "ProximityPrompt.ActionText",
    PROXIMITY_PROMPT_OBJECTTEXT = "ProximityPrompt.ObjectText",
    PROXIMITY_PROMPT_HOLDDURATION = "ProximityPrompt.HoldDuration",
    PROXIMITY_PROMPT_MAXACTIVATIONDISTANCE = "ProximityPrompt.MaxActivationDistance",
    PROXIMITY_PROMPT_REQUIRESLINEOFSIGHT = "ProximityPrompt.RequiresLineOfSight",
    PROXIMITY_PROMPT_CLICKABLEPROMPT = "ProximityPrompt.ClickablePrompt",
    PROXIMITY_PROMPT_KEYBOARDKEYCODE = "ProximityPrompt.KeyboardKeyCode",
    PROXIMITY_PROMPT_GAMEPADKEYCODE = "ProximityPrompt.GamepadKeyCode",
    PROXIMITY_PROMPT_EXCLUSIVITY = "ProximityPrompt.Exclusivity",
    PROXIMITY_PROMPT_STYLE = "ProximityPrompt.Style",
    PROXIMITY_PROMPT_UIOFFSET = "ProximityPrompt.UIOffset",
    NAV_AREA_LABEL = "NavArea.Label",
    NAV_AREA_PASSTHROUGH = "NavArea.PassThrough",
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FieldSpec {
    pub prop: &'static str,
    pub kind: ComponentKind,
    pub enum_name: Option<&'static str>,
    pub value: FieldValue,
    pub ref_class: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldValue {
    Bool,
    Vector2,
    UDim,
    UDim2,
    Int,
    Float,
    Token,
    Color,
    Vector3,
    Transform,
    String,
    Content,
    Ref,
    Physical,
    Blob(crate::blobs::BlobKind),
    Json,
}

impl FieldSpec {
    pub fn field(&self) -> &'static str {
        self.prop
            .split_once('.')
            .map_or(self.prop, |(_, field)| field)
    }
}

const fn spec(
    prop: &'static str,
    kind: ComponentKind,
    enum_name: Option<&'static str>,
    value: FieldValue,
) -> FieldSpec {
    FieldSpec {
        prop,
        kind,
        enum_name,
        value,
        ref_class: None,
    }
}

impl FieldSpec {
    const fn naming(mut self, class: &'static str) -> Self {
        self.ref_class = Some(class);
        self
    }
}

use crate::blobs::BlobKind;
use ComponentKind as K;
use FieldValue as V;

pub(crate) const FIELDS: &[FieldSpec] = &[
    spec(GEOMETRY_SHAPE, K::Geometry, Some("Shape"), V::Token),
    spec(GEOMETRY_SIZE, K::Geometry, None, V::Vector3),
    spec(GEOMETRY_MESH, K::Geometry, None, V::Blob(BlobKind::Mesh)),
    spec(
        GEOMETRY_DEFORMATION,
        K::Geometry,
        None,
        V::Blob(BlobKind::Deform),
    ),
    spec(GEOMETRY_OPERANDS, K::Geometry, None, V::Json),
    spec(GEOMETRY_EXTENT, K::Geometry, None, V::Vector3),
    spec(GEOMETRY_ASSET, K::Geometry, None, V::Content),
    spec(GEOMETRY_MESH_OFFSET, K::Geometry, None, V::Vector3),
    spec(GEOMETRY_MESH_SCALE, K::Geometry, None, V::Vector3),
    spec(RENDER_COLOR, K::Renderable, None, V::Color),
    spec(RENDER_MATERIAL, K::Renderable, Some("Material"), V::Token),
    spec(RENDER_TRANSPARENCY, K::Renderable, None, V::Float),
    spec(RENDER_REFLECTANCE, K::Renderable, None, V::Float),
    spec(RENDER_CAST_SHADOW, K::Renderable, None, V::Bool),
    spec(RENDER_LIGHTMAP_SCALE, K::Renderable, None, V::Float),
    spec(RENDER_VISIBLE, K::Renderable, None, V::Bool),
    spec(RENDER_LAYER, K::Renderable, Some("RenderLayer"), V::Token),
    spec(RENDER_VISIBILITY_MASK, K::Renderable, None, V::Int),
    spec(RENDER_MATERIAL_ASSET, K::Renderable, None, V::String),
    spec(RENDER_MATERIAL_VARIANT, K::Renderable, None, V::String),
    spec(RENDER_TEXTURE, K::Renderable, None, V::Content),
    spec(RENDER_VERTEX_COLOR, K::Renderable, None, V::Color),
    spec(RENDER_SURFACE, K::Renderable, None, V::Json),
    spec(RENDER_HIDDEN_BONES, K::Renderable, None, V::String),
    spec(COLLIDER_ENABLED, K::Collider, None, V::Bool),
    spec(COLLIDER_SHAPE, K::Collider, Some("ColliderShape"), V::Token),
    spec(COLLIDER_SIZE, K::Collider, None, V::Vector3),
    spec(
        COLLIDER_FIDELITY,
        K::Collider,
        Some("CollisionFidelity"),
        V::Token,
    ),
    spec(COLLIDER_SENSOR, K::Collider, None, V::Bool),
    spec(COLLIDER_CAN_QUERY, K::Collider, None, V::Bool),
    spec(COLLIDER_CAN_TOUCH, K::Collider, None, V::Bool),
    spec(COLLIDER_MASSLESS, K::Collider, None, V::Bool),
    spec(COLLIDER_MATERIAL, K::Collider, Some("Material"), V::Token),
    spec(COLLIDER_PHYSICAL, K::Collider, None, V::Physical),
    spec(COLLIDER_GROUP, K::Collider, None, V::String),
    spec(COLLIDER_SURFACE_VELOCITY, K::Collider, None, V::Vector3),
    spec(BODY_MODE, K::RigidBody, Some("BodyMode"), V::Token),
    spec(BODY_TARGET, K::RigidBody, Some("KinematicTarget"), V::Token),
    spec(BODY_PARENT_OFFSET, K::RigidBody, None, V::Transform),
    spec(BODY_LINEAR_VELOCITY, K::RigidBody, None, V::Vector3),
    spec(BODY_ANGULAR_VELOCITY, K::RigidBody, None, V::Vector3),
    spec(BODY_GRAVITY_SCALE, K::RigidBody, None, V::Float),
    spec(BODY_MASS, K::RigidBody, None, V::Float),
    spec(BODY_MASSLESS, K::RigidBody, None, V::Bool),
    spec(CONTROLLABLE_CONTEXTS, K::Controllable, None, V::String),
    spec(WALK_MODE_WALKSPEED, K::WalkMode, None, V::Float),
    spec(WALK_MODE_ACCELERATION, K::WalkMode, None, V::Float),
    spec(WALK_MODE_DECELERATION, K::WalkMode, None, V::Float),
    spec(WALK_MODE_RESPONSIVENESS, K::WalkMode, None, V::Float),
    spec(WALK_MODE_STEPHEIGHT, K::WalkMode, None, V::Float),
    spec(WALK_MODE_MAXSLOPEANGLE, K::WalkMode, None, V::Float),
    spec(WALK_MODE_FLOORSNAPDISTANCE, K::WalkMode, None, V::Float),
    spec(WALK_MODE_COYOTETIME, K::WalkMode, None, V::Float),
    spec(WALK_MODE_AUTOJUMP, K::WalkMode, None, V::Bool),
    spec(WALK_MODE_ROOTMOTION, K::WalkMode, None, V::Bool),
    spec(FALL_MODE_JUMPHEIGHT, K::FallMode, None, V::Float),
    spec(FALL_MODE_AIRACCELERATION, K::FallMode, None, V::Float),
    spec(FALL_MODE_AIRJUMPS, K::FallMode, None, V::Int),
    spec(FALL_MODE_JUMPBUFFERTIME, K::FallMode, None, V::Float),
    spec(FALL_MODE_GRAVITYSCALE, K::FallMode, None, V::Float),
    spec(SWIM_MODE_SPEED, K::SwimMode, None, V::Float),
    spec(SWIM_MODE_ACCELERATION, K::SwimMode, None, V::Float),
    spec(SWIM_MODE_VERTICALACCELERATION, K::SwimMode, None, V::Float),
    spec(SWIM_MODE_RESPONSIVENESS, K::SwimMode, None, V::Float),
    spec(SWIM_MODE_DEPTH, K::SwimMode, None, V::Float),
    spec(CLIMB_MODE_SPEED, K::ClimbMode, None, V::Float),
    spec(CLIMB_MODE_REACH, K::ClimbMode, None, V::Float),
    spec(CLIMB_MODE_ENGAGE, K::ClimbMode, None, V::Float),
    spec(FLY_MODE_ACTIVE, K::FlyMode, None, V::Bool),
    spec(FLY_MODE_SPEED, K::FlyMode, None, V::Float),
    spec(FLY_MODE_ACCELERATION, K::FlyMode, None, V::Float),
    spec(TRIGGER_ENABLED, K::Trigger, None, V::Bool),
    spec(TRIGGER_BELOW, K::Trigger, None, V::Bool),
    spec(CAMERA_COLLISION_RADIUS, K::CameraCollision, None, V::Float),
    spec(CAMERA_COLLISION_DAMPING, K::CameraCollision, None, V::Float),
    spec(CAMERA_RIG_ENABLED, K::CameraRig, None, V::Bool),
    spec(CAMERA_RIG_PRIORITY, K::CameraRig, None, V::Int),
    spec(CAMERA_RIG_CHANNELS, K::CameraRig, None, V::Int),
    spec(CAMERA_RIG_FIELDOFVIEW, K::CameraRig, None, V::Float),
    spec(CAMERA_RIG_BLENDTIME, K::CameraRig, None, V::Float),
    spec(
        CAMERA_RIG_BLENDSTYLE,
        K::CameraRig,
        Some("CameraBlendStyle"),
        V::Token,
    ),
    spec(CAMERA_RIG_UPDATEALWAYS, K::CameraRig, None, V::Bool),
    spec(FOLLOW_TARGET, K::Follow, None, V::Ref),
    spec(FOLLOW_OFFSET, K::Follow, None, V::Vector3),
    spec(FOLLOW_INTARGETSPACE, K::Follow, None, V::Bool),
    spec(FOLLOW_DAMPING, K::Follow, None, V::Float),
    spec(ORBIT_TARGET, K::Orbit, None, V::Ref),
    spec(ORBIT_DISTANCE, K::Orbit, None, V::Float),
    spec(ORBIT_MINDISTANCE, K::Orbit, None, V::Float),
    spec(ORBIT_MAXDISTANCE, K::Orbit, None, V::Float),
    spec(ORBIT_YAW, K::Orbit, None, V::Float),
    spec(ORBIT_PITCH, K::Orbit, None, V::Float),
    spec(ORBIT_HEIGHT, K::Orbit, None, V::Float),
    spec(ORBIT_DAMPING, K::Orbit, None, V::Float),
    spec(ORBIT_ZOOMACTION, K::Orbit, None, V::String),
    spec(ORBIT_FIRSTPERSONBELOW, K::Orbit, None, V::Float),
    spec(ORBIT_ZOOMDAMPING, K::Orbit, None, V::Float),
    spec(THIRD_PERSON_TARGET, K::ThirdPerson, None, V::Ref),
    spec(THIRD_PERSON_DISTANCE, K::ThirdPerson, None, V::Float),
    spec(
        THIRD_PERSON_SHOULDEROFFSET,
        K::ThirdPerson,
        None,
        V::Vector3,
    ),
    spec(THIRD_PERSON_DAMPING, K::ThirdPerson, None, V::Float),
    spec(FIRST_PERSON_TARGET, K::FirstPerson, None, V::Ref),
    spec(FIRST_PERSON_HEIGHT, K::FirstPerson, None, V::Float),
    spec(DOLLY_PATH, K::Dolly, None, V::Ref),
    spec(DOLLY_POSITION, K::Dolly, None, V::Float),
    spec(DOLLY_TRACK, K::Dolly, None, V::Ref),
    spec(DOLLY_DAMPING, K::Dolly, None, V::Float),
    spec(LOOK_AT_TARGET, K::LookAt, None, V::Ref),
    spec(LOOK_AT_OFFSET, K::LookAt, None, V::Vector3),
    spec(LOOK_AT_DAMPING, K::LookAt, None, V::Float),
    spec(COMPOSER_TARGET, K::Composer, None, V::Ref),
    spec(COMPOSER_OFFSET, K::Composer, None, V::Vector3),
    spec(COMPOSER_SCREENX, K::Composer, None, V::Float),
    spec(COMPOSER_SCREENY, K::Composer, None, V::Float),
    spec(COMPOSER_DEADZONEWIDTH, K::Composer, None, V::Float),
    spec(COMPOSER_DEADZONEHEIGHT, K::Composer, None, V::Float),
    spec(COMPOSER_SOFTZONEWIDTH, K::Composer, None, V::Float),
    spec(COMPOSER_SOFTZONEHEIGHT, K::Composer, None, V::Float),
    spec(COMPOSER_DAMPING, K::Composer, None, V::Float),
    spec(PAN_TILT_YAW, K::PanTilt, None, V::Float),
    spec(PAN_TILT_PITCH, K::PanTilt, None, V::Float),
    spec(PAN_TILT_MINPITCH, K::PanTilt, None, V::Float),
    spec(PAN_TILT_MAXPITCH, K::PanTilt, None, V::Float),
    spec(PAN_TILT_ACTION, K::PanTilt, None, V::String),
    spec(PAN_TILT_SENSITIVITY, K::PanTilt, None, V::Float),
    spec(CONFINER_BOUNDS, K::Confiner, None, V::Ref),
    spec(CONFINER_PADDING, K::Confiner, None, V::Float),
    spec(CAMERA_NOISE_AMPLITUDE, K::CameraNoise, None, V::Float),
    spec(
        CAMERA_NOISE_POSITIONAMPLITUDE,
        K::CameraNoise,
        None,
        V::Float,
    ),
    spec(CAMERA_NOISE_FREQUENCY, K::CameraNoise, None, V::Float),
    spec(
        IMPULSE_SOURCE_SHAPE,
        K::ImpulseSource,
        Some("ImpulseShape"),
        V::Token,
    ),
    spec(IMPULSE_SOURCE_STRENGTH, K::ImpulseSource, None, V::Float),
    spec(IMPULSE_SOURCE_DURATION, K::ImpulseSource, None, V::Float),
    spec(IMPULSE_SOURCE_RADIUS, K::ImpulseSource, None, V::Float),
    spec(
        IMPULSE_SOURCE_PROPAGATIONSPEED,
        K::ImpulseSource,
        None,
        V::Float,
    ),
    spec(IMPULSE_SOURCE_CHANNELS, K::ImpulseSource, None, V::Int),
    spec(IMPULSE_LISTENER_CHANNELS, K::ImpulseListener, None, V::Int),
    spec(IMPULSE_LISTENER_GAIN, K::ImpulseListener, None, V::Float),
    spec(
        TRACKED_POSE_SOURCE,
        K::TrackedPose,
        Some("UserTransform"),
        V::Token,
    ),
    spec(CURVE_TYPE, K::Curve, Some("CurveType"), V::Token),
    spec(CURVE_CLOSED, K::Curve, None, V::Bool),
    spec(CURVE_POINTS, K::Curve, None, V::Json),
    spec(
        DESTRUCTIBLE_PATTERN,
        K::Destructible,
        Some("FracturePattern"),
        V::Token,
    ),
    spec(DESTRUCTIBLE_PIECES, K::Destructible, None, V::Int),
    spec(DESTRUCTIBLE_SEED, K::Destructible, None, V::Int),
    spec(DESTRUCTIBLE_INSIDE_COLOR, K::Destructible, None, V::Color),
    spec(
        DESTRUCTIBLE_INSIDE_MATERIAL,
        K::Destructible,
        Some("Material"),
        V::Token,
    ),
    spec(
        DESTRUCTIBLE_INSIDE_TEXTURE,
        K::Destructible,
        None,
        V::Content,
    ),
    spec(DESTRUCTIBLE_STRENGTH, K::Destructible, None, V::Float),
    spec(DESTRUCTIBLE_DAMAGE_RADIUS, K::Destructible, None, V::Float),
    spec(DESTRUCTIBLE_BREAK_ON_IMPACT, K::Destructible, None, V::Bool),
    spec(DESTRUCTIBLE_COLLAPSE, K::Destructible, None, V::Bool),
    spec(
        DESTRUCTIBLE_DEBRIS_LIFETIME,
        K::Destructible,
        None,
        V::Float,
    ),
    spec(DESTRUCTIBLE_MAX_DEBRIS, K::Destructible, None, V::Int),
    spec(FAR_LOOK_FROM_LEVEL, K::FarLook, None, V::Int),
    spec(FAR_LOOK_COLOR_MAP, K::FarLook, None, V::Content),
    spec(FAR_LOOK_NORMAL_MAP, K::FarLook, None, V::Content),
    spec(FAR_LOOK_ROUGHNESS_MAP, K::FarLook, None, V::Content),
    spec(FAR_LOOK_METALNESS_MAP, K::FarLook, None, V::Content),
    spec(FAR_LOOK_OCCLUSION_MAP, K::FarLook, None, V::Content),
    spec(FAR_LOOK_EMISSIVE_MASK, K::FarLook, None, V::Content),
    spec(FOLLOW_CURVE_CURVE, K::FollowCurve, None, V::Ref),
    spec(FOLLOW_CURVE_SPEED, K::FollowCurve, None, V::Float),
    spec(FOLLOW_CURVE_DISTANCE, K::FollowCurve, None, V::Float),
    spec(FOLLOW_CURVE_END, K::FollowCurve, Some("CurveEnd"), V::Token),
    spec(FOLLOW_CURVE_ALIGN, K::FollowCurve, None, V::Bool),
    spec(FOLLOW_CURVE_PLAYING, K::FollowCurve, None, V::Bool),
    spec(FOLLOW_CURVE_OFFSET, K::FollowCurve, None, V::Vector3),
    spec(CURVE_MESH_CURVE, K::CurveMesh, None, V::Ref),
    spec(
        CURVE_MESH_PROFILE,
        K::CurveMesh,
        Some("CurveMeshProfile"),
        V::Token,
    ),
    spec(CURVE_MESH_WIDTH, K::CurveMesh, None, V::Float),
    spec(CURVE_MESH_HEIGHT, K::CurveMesh, None, V::Float),
    spec(CURVE_MESH_SIDES, K::CurveMesh, None, V::Int),
    spec(CURVE_MESH_SPACING, K::CurveMesh, None, V::Float),
    spec(CURVE_MESH_TEXTURE_LENGTH, K::CurveMesh, None, V::Float),
    spec(CURVE_TERRAIN_ENABLED, K::CurveTerrain, None, V::Bool),
    spec(CURVE_TERRAIN_CURVE, K::CurveTerrain, None, V::Ref),
    spec(
        CURVE_TERRAIN_MODE,
        K::CurveTerrain,
        Some("CurveTerrainMode"),
        V::Token,
    ),
    spec(CURVE_TERRAIN_WIDTH, K::CurveTerrain, None, V::Float),
    spec(CURVE_TERRAIN_DEPTH, K::CurveTerrain, None, V::Float),
    spec(
        CURVE_TERRAIN_MATERIAL,
        K::CurveTerrain,
        Some("Material"),
        V::Token,
    ),
    spec(CURVE_TERRAIN_LAYER, K::CurveTerrain, None, V::String),
    spec(CURVE_TERRAIN_SHOULDER, K::CurveTerrain, None, V::Float),
    spec(CURVE_TERRAIN_SOFTNESS, K::CurveTerrain, None, V::Float),
    spec(CURVE_TERRAIN_BREAKUP, K::CurveTerrain, None, V::Float),
    spec(CURVE_TERRAIN_ORDER, K::CurveTerrain, None, V::Int),
    spec(TERRAIN_STAMP_ENABLED, K::TerrainStamp, None, V::Bool),
    spec(
        TERRAIN_STAMP_SHAPE,
        K::TerrainStamp,
        Some("TerrainStampShape"),
        V::Token,
    ),
    spec(TERRAIN_STAMP_IMAGE, K::TerrainStamp, None, V::Content),
    spec(TERRAIN_STAMP_SIZE, K::TerrainStamp, None, V::Vector3),
    spec(TERRAIN_STAMP_SEED, K::TerrainStamp, None, V::Int),
    spec(
        TERRAIN_STAMP_MODE,
        K::TerrainStamp,
        Some("TerrainStampMode"),
        V::Token,
    ),
    spec(TERRAIN_STAMP_FALLOFF, K::TerrainStamp, None, V::Float),
    spec(
        TERRAIN_STAMP_MATERIAL,
        K::TerrainStamp,
        Some("Material"),
        V::Token,
    ),
    spec(TERRAIN_STAMP_LAYER, K::TerrainStamp, None, V::String),
    spec(TERRAIN_STAMP_BARE_SLOPE, K::TerrainStamp, None, V::Float),
    spec(TERRAIN_STAMP_ORDER, K::TerrainStamp, None, V::Int),
    spec(WATER_ENABLED, K::Water, None, V::Bool),
    spec(WATER_FORM, K::Water, Some("WaterForm"), V::Token),
    spec(WATER_CURVE, K::Water, None, V::Ref),
    spec(WATER_WIDTH, K::Water, None, V::Float),
    spec(WATER_DEPTH, K::Water, None, V::Float),
    spec(WATER_BANK, K::Water, None, V::Float),
    spec(WATER_BED_MATERIAL, K::Water, Some("Material"), V::Token),
    spec(WATER_BED_LAYER, K::Water, None, V::String),
    spec(WATER_SPEED, K::Water, None, V::Float),
    spec(WATER_REACH, K::Water, None, V::Float),
    spec(WATER_COLOR, K::Water, None, V::Color),
    spec(WATER_TRANSPARENCY, K::Water, None, V::Float),
    spec(WATER_WAVE_SIZE, K::Water, None, V::Float),
    spec(WATER_WAVE_SPEED, K::Water, None, V::Float),
    spec(WATER_WAVE_LENGTH, K::Water, None, V::Float),
    spec(WATER_WAVE_DIRECTION, K::Water, None, V::Vector3),
    spec(WATER_WAVE_SPREAD, K::Water, None, V::Float),
    spec(WATER_CHOPPINESS, K::Water, None, V::Float),
    spec(WATER_RIPPLES, K::Water, None, V::Float),
    spec(WATER_REFLECTANCE, K::Water, None, V::Float),
    spec(WATER_ROUGHNESS, K::Water, None, V::Float),
    spec(WATER_REFRACTION, K::Water, None, V::Float),
    spec(WATER_CAUSTICS, K::Water, None, V::Float),
    spec(WATER_SCATTERING, K::Water, None, V::Float),
    spec(WATER_SCATTER_COLOR, K::Water, None, V::Color),
    spec(WATER_FOAM, K::Water, None, V::Float),
    spec(WATER_SHORE_FOAM, K::Water, None, V::Float),
    spec(WATER_FOAM_COLOR, K::Water, None, V::Color),
    spec(WATER_LIVE, K::Water, None, V::Bool),
    spec(WATER_SOUND_VOLUME, K::Water, None, V::Float),
    spec(CURVE_SCATTER_CURVE, K::CurveScatter, None, V::Ref),
    spec(CURVE_SCATTER_TEMPLATE, K::CurveScatter, None, V::Ref),
    spec(CURVE_SCATTER_SPACING, K::CurveScatter, None, V::Float),
    spec(CURVE_SCATTER_JITTER, K::CurveScatter, None, V::Float),
    spec(CURVE_SCATTER_SPREAD, K::CurveScatter, None, V::Float),
    spec(CURVE_SCATTER_ALIGN, K::CurveScatter, None, V::Bool),
    spec(CURVE_SCATTER_TURN, K::CurveScatter, None, V::Float),
    spec(CURVE_SCATTER_SEED, K::CurveScatter, None, V::Int),
    spec(CURVE_SCATTER_STRETCH, K::CurveScatter, None, V::Bool),
    spec(CURVE_SCATTER_OFFSET, K::CurveScatter, None, V::Vector3),
    spec(TARGET_GROUP_TAG, K::TargetGroup, None, V::String),
    spec(TARGET_GROUP_PADDING, K::TargetGroup, None, V::Float),
    spec(GROUP_COMPOSER_TARGET, K::GroupComposer, None, V::Ref),
    spec(GROUP_COMPOSER_FRAMING, K::GroupComposer, None, V::Float),
    spec(
        GROUP_COMPOSER_ADJUSTFIELDOFVIEW,
        K::GroupComposer,
        None,
        V::Bool,
    ),
    spec(
        GROUP_COMPOSER_MINFIELDOFVIEW,
        K::GroupComposer,
        None,
        V::Float,
    ),
    spec(
        GROUP_COMPOSER_MAXFIELDOFVIEW,
        K::GroupComposer,
        None,
        V::Float,
    ),
    spec(GROUP_COMPOSER_MINDISTANCE, K::GroupComposer, None, V::Float),
    spec(GROUP_COMPOSER_MAXDISTANCE, K::GroupComposer, None, V::Float),
    spec(GROUP_COMPOSER_DAMPING, K::GroupComposer, None, V::Float),
    spec(STATE_DRIVEN_RIG_TARGET, K::StateDrivenRig, None, V::Ref),
    spec(LOD_MODE, K::LodGroup, Some("ModelLevelOfDetail"), V::Token),
    spec(LOD_RANGE, K::LodGroup, None, V::Float),
    spec(RIG_SKELETON_ROOT, K::Animator, None, V::Ref),
    spec(MOVEMENT_ENABLED, K::Movement, None, V::Bool),
    spec(MOVEMENT_HIPHEIGHT, K::Movement, None, V::Float),
    spec(MOVEMENT_TURNSPEED, K::Movement, None, V::Float),
    spec(MOVEMENT_MASS, K::Movement, None, V::Float),
    spec(MOVEMENT_PUSHSTRENGTH, K::Movement, None, V::Float),
    spec(MOVEMENT_AUTOROTATE, K::Movement, None, V::Bool),
    spec(MOVEMENT_ROOT, K::Movement, None, V::Ref),
    spec(MOVEMENT_HITBOXSIZE, K::Movement, None, V::Vector3),
    spec(MOVEMENT_UPDIRECTION, K::Movement, None, V::Vector3),
    spec(
        MOVEMENT_COLLISIONTYPE,
        K::Movement,
        Some("CharacterCollisionType"),
        V::Token,
    ),
    spec(HIGHLIGHT_ENABLED, K::Highlight, None, V::Bool),
    spec(
        HIGHLIGHT_SHAPE,
        K::Highlight,
        Some("HighlightShape"),
        V::Token,
    ),
    spec(HIGHLIGHT_COLOR, K::Highlight, None, V::Color),
    spec(HIGHLIGHT_TRANSPARENCY, K::Highlight, None, V::Float),
    spec(HIGHLIGHT_LINETHICKNESS, K::Highlight, None, V::Float),
    spec(HIGHLIGHT_FILLCOLOR, K::Highlight, None, V::Color),
    spec(HIGHLIGHT_FILLTRANSPARENCY, K::Highlight, None, V::Float),
    spec(HIGHLIGHT_ALWAYSONTOP, K::Highlight, None, V::Bool),
    spec(GRAVITY_FIELD_ENABLED, K::GravityField, None, V::Bool),
    spec(
        GRAVITY_FIELD_SHAPE,
        K::GravityField,
        Some("GravityFieldShape"),
        V::Token,
    ),
    spec(GRAVITY_FIELD_STRENGTH, K::GravityField, None, V::Float),
    spec(GRAVITY_FIELD_RADIUS, K::GravityField, None, V::Float),
    spec(GRAVITY_FIELD_DIRECTION, K::GravityField, None, V::Vector3),
    spec(
        GRAVITY_FIELD_FALLOFF,
        K::GravityField,
        Some("GravityFalloff"),
        V::Token,
    ),
    spec(GRAVITY_FIELD_PRIORITY, K::GravityField, None, V::Int),
    spec(GRAVITY_FIELD_ADDITIVE, K::GravityField, None, V::Bool),
    spec(
        CLICKABLE_MAXACTIVATIONDISTANCE,
        K::Clickable,
        None,
        V::Float,
    ),
    spec(
        PARTICLE_ATTRACTOR_ENABLED,
        K::ParticleAttractor,
        None,
        V::Bool,
    ),
    spec(
        PARTICLE_ATTRACTOR_STRENGTH,
        K::ParticleAttractor,
        None,
        V::Float,
    ),
    spec(
        PARTICLE_ATTRACTOR_SHAPE,
        K::ParticleAttractor,
        Some("ParticleAttractorShape"),
        V::Token,
    ),
    spec(
        PARTICLE_ATTRACTOR_RADIUS,
        K::ParticleAttractor,
        None,
        V::Float,
    ),
    spec(
        PARTICLE_ATTRACTOR_ATTENUATION,
        K::ParticleAttractor,
        None,
        V::Float,
    ),
    spec(
        PARTICLE_ATTRACTOR_DIRECTIONALITY,
        K::ParticleAttractor,
        None,
        V::Float,
    ),
    spec(ENTITY_SPAWNER_ENABLED, K::EntitySpawner, None, V::Bool),
    spec(ENTITY_SPAWNER_COUNT, K::EntitySpawner, None, V::Int),
    spec(
        ENTITY_SPAWNER_SHAPE,
        K::EntitySpawner,
        Some("Shape"),
        V::Token,
    ),
    spec(ENTITY_SPAWNER_COLOR, K::EntitySpawner, None, V::Color),
    spec(
        ENTITY_SPAWNER_ENTITYSIZE,
        K::EntitySpawner,
        None,
        V::Vector3,
    ),
    spec(ENTITY_SPAWNER_SPEED, K::EntitySpawner, None, V::Float),
    spec(ENTITY_SPAWNER_SPIN, K::EntitySpawner, None, V::Float),
    spec(ENTITY_SPAWNER_LIFETIME, K::EntitySpawner, None, V::Float),
    spec(
        ENTITY_SPAWNER_GRAVITYSCALE,
        K::EntitySpawner,
        None,
        V::Float,
    ),
    spec(FOG_VOLUME_ENABLED, K::FogVolume, None, V::Bool),
    spec(
        FOG_VOLUME_SHAPE,
        K::FogVolume,
        Some("FogVolumeShape"),
        V::Token,
    ),
    spec(FOG_VOLUME_DENSITY, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_ALBEDO, K::FogVolume, None, V::Color),
    spec(FOG_VOLUME_EMISSION, K::FogVolume, None, V::Color),
    spec(FOG_VOLUME_EMISSIONBRIGHTNESS, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_HEIGHTFALLOFF, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_EDGEFADE, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_ANISOTROPY, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_NOISE, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_NOISESCALE, K::FogVolume, None, V::Float),
    spec(FOG_VOLUME_NOISEVELOCITY, K::FogVolume, None, V::Vector3),
    spec(FOG_VOLUME_DENSITYTEXTURE, K::FogVolume, None, V::Content),
    spec(REFLECTION_PROBE_ENABLED, K::ReflectionProbe, None, V::Bool),
    spec(
        REFLECTION_PROBE_INTENSITY,
        K::ReflectionProbe,
        None,
        V::Float,
    ),
    spec(
        REFLECTION_PROBE_BLENDDISTANCE,
        K::ReflectionProbe,
        None,
        V::Float,
    ),
    spec(
        REFLECTION_PROBE_PARALLAXCORRECTION,
        K::ReflectionProbe,
        None,
        V::Bool,
    ),
    spec(
        REFLECTION_PROBE_UPDATEMODE,
        K::ReflectionProbe,
        Some("ReflectionProbeUpdateMode"),
        V::Token,
    ),
    spec(
        REFLECTION_PROBE_PROJECTIONSIZE,
        K::ReflectionProbe,
        None,
        V::Vector3,
    ),
    spec(
        REFLECTION_PROBE_PROJECTIONOFFSET,
        K::ReflectionProbe,
        None,
        V::Vector3,
    ),
    spec(REFLECTION_PROBE_PRIORITY, K::ReflectionProbe, None, V::Int),
    spec(
        REFLECTION_PROBE_BAKEDLIGHTING,
        K::ReflectionProbe,
        None,
        V::Content,
    ),
    spec(
        LIGHT_PROBE_VOLUME_ENABLED,
        K::LightProbeVolume,
        None,
        V::Bool,
    ),
    spec(
        LIGHT_PROBE_VOLUME_INTENSITY,
        K::LightProbeVolume,
        None,
        V::Float,
    ),
    spec(
        LIGHT_PROBE_VOLUME_PROBESPACING,
        K::LightProbeVolume,
        None,
        V::Float,
    ),
    spec(
        LIGHT_PROBE_VOLUME_BOUNCES,
        K::LightProbeVolume,
        None,
        V::Int,
    ),
    spec(
        LIGHT_PROBE_VOLUME_BLENDDISTANCE,
        K::LightProbeVolume,
        None,
        V::Float,
    ),
    spec(
        LIGHT_PROBE_VOLUME_SKYOCCLUSION,
        K::LightProbeVolume,
        None,
        V::Bool,
    ),
    spec(
        LIGHT_PROBE_VOLUME_NORMALBIAS,
        K::LightProbeVolume,
        None,
        V::Float,
    ),
    spec(
        LIGHT_PROBE_VOLUME_VIEWBIAS,
        K::LightProbeVolume,
        None,
        V::Float,
    ),
    spec(
        LIGHT_PROBE_VOLUME_PRIORITY,
        K::LightProbeVolume,
        None,
        V::Int,
    ),
    spec(
        LIGHT_PROBE_VOLUME_BAKEDLIGHTING,
        K::LightProbeVolume,
        None,
        V::Content,
    ),
    spec(DECAL_PROJECTOR_ENABLED, K::DecalProjector, None, V::Bool),
    spec(DECAL_PROJECTOR_TEXTURE, K::DecalProjector, None, V::Content),
    spec(
        DECAL_PROJECTOR_NORMALMAP,
        K::DecalProjector,
        None,
        V::Content,
    ),
    spec(
        DECAL_PROJECTOR_SURFACEMAP,
        K::DecalProjector,
        None,
        V::Content,
    ),
    spec(DECAL_PROJECTOR_COLOR, K::DecalProjector, None, V::Color),
    spec(
        DECAL_PROJECTOR_TRANSPARENCY,
        K::DecalProjector,
        None,
        V::Float,
    ),
    spec(DECAL_PROJECTOR_ANGLEFADE, K::DecalProjector, None, V::Float),
    spec(DECAL_PROJECTOR_SORTORDER, K::DecalProjector, None, V::Int),
    spec(VOLUME_ENABLED, K::Volume, None, V::Bool),
    spec(VOLUME_GLOBAL, K::Volume, None, V::Bool),
    spec(VOLUME_SHAPE, K::Volume, Some("VolumeShape"), V::Token),
    spec(VOLUME_PRIORITY, K::Volume, None, V::Int),
    spec(VOLUME_BLENDDISTANCE, K::Volume, None, V::Float),
    spec(VOLUME_WEIGHT, K::Volume, None, V::Float),
    spec(VOLUME_REVERB, K::Volume, Some("ReverbType"), V::Token),
    spec(PROXIMITY_PROMPT_ENABLED, K::ProximityPrompt, None, V::Bool),
    spec(
        PROXIMITY_PROMPT_ACTIONTEXT,
        K::ProximityPrompt,
        None,
        V::String,
    ),
    spec(
        PROXIMITY_PROMPT_OBJECTTEXT,
        K::ProximityPrompt,
        None,
        V::String,
    ),
    spec(
        PROXIMITY_PROMPT_HOLDDURATION,
        K::ProximityPrompt,
        None,
        V::Float,
    ),
    spec(
        PROXIMITY_PROMPT_MAXACTIVATIONDISTANCE,
        K::ProximityPrompt,
        None,
        V::Float,
    ),
    spec(
        PROXIMITY_PROMPT_REQUIRESLINEOFSIGHT,
        K::ProximityPrompt,
        None,
        V::Bool,
    ),
    spec(
        PROXIMITY_PROMPT_CLICKABLEPROMPT,
        K::ProximityPrompt,
        None,
        V::Bool,
    ),
    spec(
        PROXIMITY_PROMPT_KEYBOARDKEYCODE,
        K::ProximityPrompt,
        Some("KeyCode"),
        V::Token,
    ),
    spec(
        PROXIMITY_PROMPT_GAMEPADKEYCODE,
        K::ProximityPrompt,
        Some("KeyCode"),
        V::Token,
    ),
    spec(
        PROXIMITY_PROMPT_EXCLUSIVITY,
        K::ProximityPrompt,
        Some("ProximityPromptExclusivity"),
        V::Token,
    ),
    spec(
        PROXIMITY_PROMPT_STYLE,
        K::ProximityPrompt,
        Some("ProximityPromptStyle"),
        V::Token,
    ),
    spec(
        PROXIMITY_PROMPT_UIOFFSET,
        K::ProximityPrompt,
        None,
        V::Vector2,
    ),
    spec(NAV_AREA_LABEL, K::NavArea, None, V::String),
    spec(NAV_AREA_PASSTHROUGH, K::NavArea, None, V::Bool),
    spec("Layout.Enabled", K::Layout, None, V::Bool),
    spec("Layout.Flow", K::Layout, Some("Flow"), V::Token),
    spec("Layout.Gap", K::Layout, None, V::UDim),
    spec("Layout.LineGap", K::Layout, None, V::UDim),
    spec("Layout.Align", K::Layout, Some("Align"), V::Token),
    spec("Layout.Justify", K::Layout, Some("Justify"), V::Token),
    spec("Layout.Wrap", K::Layout, None, V::Bool),
    spec("Layout.CellSize", K::Layout, None, V::UDim2),
    spec("Layout.CellPadding", K::Layout, None, V::UDim2),
    spec("Layout.Page", K::Layout, None, V::Int),
    spec("Padding.Left", K::Padding, None, V::UDim),
    spec("Padding.Right", K::Padding, None, V::UDim),
    spec("Padding.Top", K::Padding, None, V::UDim),
    spec("Padding.Bottom", K::Padding, None, V::UDim),
    spec("Scale.Value", K::Scale, None, V::Float),
    spec("SizeLimit.MinSize", K::SizeLimit, None, V::Vector2),
    spec("SizeLimit.MaxSize", K::SizeLimit, None, V::Vector2),
    spec("TextSizeLimit.Min", K::TextSizeLimit, None, V::Int),
    spec("TextSizeLimit.Max", K::TextSizeLimit, None, V::Int),
    spec("AspectRatio.Ratio", K::AspectRatio, None, V::Float),
    spec(
        "AspectRatio.Type",
        K::AspectRatio,
        Some("AspectType"),
        V::Token,
    ),
    spec(
        "AspectRatio.DominantAxis",
        K::AspectRatio,
        Some("DominantAxis"),
        V::Token,
    ),
    spec("Corner.Radius", K::Corner, None, V::UDim),
    spec("Outline.Enabled", K::Outline, None, V::Bool),
    spec("Outline.Thickness", K::Outline, None, V::Float),
    spec("Outline.Color", K::Outline, None, V::Color),
    spec("Outline.Transparency", K::Outline, None, V::Float),
    spec("Stroke.Enabled", K::Stroke, None, V::Bool),
    spec("Stroke.Thickness", K::Stroke, None, V::Float),
    spec("Stroke.Color", K::Stroke, None, V::Color),
    spec("Stroke.Transparency", K::Stroke, None, V::Float),
    spec("Stroke.Mode", K::Stroke, Some("ApplyStrokeMode"), V::Token),
    spec("Stroke.Alignment", K::Stroke, Some("StrokeAlign"), V::Token),
    spec("Stroke.DashLength", K::Stroke, None, V::Float),
    spec("Stroke.DashGap", K::Stroke, None, V::Float),
    spec("Stroke.Stops", K::Stroke, None, V::String),
    spec("Stroke.Direction", K::Stroke, None, V::Vector2),
    spec("Gradient.Enabled", K::Gradient, None, V::Bool),
    spec(
        "Gradient.Sweep",
        K::Gradient,
        Some("GradientSweep"),
        V::Token,
    ),
    spec(
        "Gradient.Paints",
        K::Gradient,
        Some("PaintTarget"),
        V::Token,
    ),
    spec("Gradient.Direction", K::Gradient, None, V::Vector2),
    spec("Gradient.Origin", K::Gradient, None, V::Vector2),
    spec("Gradient.Reach", K::Gradient, None, V::Float),
    spec("Gradient.Round", K::Gradient, None, V::Bool),
    spec("Gradient.Stops", K::Gradient, None, V::String),
    spec("Shadow.Enabled", K::Shadow, None, V::Bool),
    spec("Shadow.Color", K::Shadow, None, V::Color),
    spec("Shadow.Opacity", K::Shadow, None, V::Float),
    spec("Shadow.Blur", K::Shadow, None, V::Float),
    spec("Shadow.Spread", K::Shadow, None, V::Float),
    spec("Shadow.Cast", K::Shadow, None, V::Vector2),
    spec("InnerShadow.Enabled", K::InnerShadow, None, V::Bool),
    spec("InnerShadow.Color", K::InnerShadow, None, V::Color),
    spec("InnerShadow.Opacity", K::InnerShadow, None, V::Float),
    spec("InnerShadow.Blur", K::InnerShadow, None, V::Float),
    spec("InnerShadow.Spread", K::InnerShadow, None, V::Float),
    spec("InnerShadow.Cast", K::InnerShadow, None, V::Vector2),
    spec("Backdrop.Enabled", K::Backdrop, None, V::Bool),
    spec("Backdrop.Blur", K::Backdrop, None, V::Float),
    spec("Backdrop.Saturation", K::Backdrop, None, V::Float),
    spec("Effect.Enabled", K::Effect, None, V::Bool),
    spec("Effect.Shader", K::Effect, None, V::Ref).naming("GuiShader"),
    spec("Effect.Target", K::Effect, Some("EffectTarget"), V::Token),
    spec("Effect.Progress", K::Effect, None, V::Float),
    spec("Effect.Intensity", K::Effect, None, V::Float),
    spec("Effect.Speed", K::Effect, None, V::Float),
    spec("Effect.Scale", K::Effect, None, V::Float),
    spec("Effect.Seed", K::Effect, None, V::Float),
    spec("Effect.Origin", K::Effect, None, V::Vector2),
    spec("Effect.Direction", K::Effect, None, V::Vector2),
    spec("Effect.Color", K::Effect, None, V::Color),
    spec("Effect.Color2", K::Effect, None, V::Color),
    spec("Effect.Color3", K::Effect, None, V::Color),
    spec("Effect.Overflow", K::Effect, None, V::Float),
    spec("Effect.Duration", K::Effect, None, V::Float),
    spec("Effect.Replay", K::Effect, None, V::Int),
    spec("Effect.BehindBlur", K::Effect, None, V::Float),
    spec("Line.Enabled", K::Line, None, V::Bool),
    spec("Line.Points", K::Line, None, V::String),
    spec("Line.Curved", K::Line, None, V::Bool),
    spec("Line.Closed", K::Line, None, V::Bool),
    spec("Line.Thickness", K::Line, None, V::Float),
    spec("Line.Color", K::Line, None, V::Color),
    spec("Line.Transparency", K::Line, None, V::Float),
    spec("Line.Stops", K::Line, None, V::String),
    spec("Line.DashLength", K::Line, None, V::Float),
    spec("Line.DashGap", K::Line, None, V::Float),
    spec("Line.Glow", K::Line, None, V::Float),
    spec("Line.GlowTransparency", K::Line, None, V::Float),
    spec("Line.FillColor", K::Line, None, V::Color),
    spec("Line.FillTransparency", K::Line, None, V::Float),
    spec("Sky.SkyboxHdr", K::Sky, None, V::Content),
    spec("Sky.StarCount", K::Sky, None, V::Int),
    spec("Sky.CelestialBodiesShown", K::Sky, None, V::Bool),
    spec("Sky.SkyBrightness", K::Sky, None, V::Float),
    spec("Sky.TwilightGlow", K::Sky, None, V::Float),
    spec("Sky.SkyboxBrightness", K::Sky, None, V::Float),
    spec("Sky.SkyboxRotation", K::Sky, None, V::Float),
    spec("Sky.SunAngularSize", K::Sky, None, V::Float),
    spec("Sky.MoonAngularSize", K::Sky, None, V::Float),
    spec("Sky.MoonPhase", K::Sky, None, V::Float),
    spec("Sky.SkyboxBk", K::Sky, None, V::Content),
    spec("Sky.SkyboxDn", K::Sky, None, V::Content),
    spec("Sky.SkyboxFt", K::Sky, None, V::Content),
    spec("Sky.SkyboxLf", K::Sky, None, V::Content),
    spec("Sky.SkyboxRt", K::Sky, None, V::Content),
    spec("Sky.SkyboxUp", K::Sky, None, V::Content),
    spec("Atmosphere.Density", K::Atmosphere, None, V::Float),
    spec("Atmosphere.Color", K::Atmosphere, None, V::Color),
    spec("Atmosphere.DecayColor", K::Atmosphere, None, V::Color),
    spec("Atmosphere.Glare", K::Atmosphere, None, V::Float),
    spec("Atmosphere.Haze", K::Atmosphere, None, V::Float),
    spec("Atmosphere.DistanceOffset", K::Atmosphere, None, V::Float),
    spec("Atmosphere.HeightFalloff", K::Atmosphere, None, V::Float),
    spec("Atmosphere.HeightOffset", K::Atmosphere, None, V::Float),
    spec("Atmosphere.PlanetRadius", K::Atmosphere, None, V::Float),
    spec(
        "Atmosphere.RayleighScattering",
        K::Atmosphere,
        None,
        V::Float,
    ),
    spec("Atmosphere.MieScattering", K::Atmosphere, None, V::Float),
    spec("Atmosphere.OzoneAbsorption", K::Atmosphere, None, V::Float),
    spec("Clouds.Cover", K::Clouds, None, V::Float),
    spec("Clouds.Density", K::Clouds, None, V::Float),
    spec("Clouds.Color", K::Clouds, None, V::Color),
    spec("Clouds.WindSpeed", K::Clouds, None, V::Float),
    spec("Clouds.WindDirection", K::Clouds, None, V::Vector3),
    spec("Clouds.Altitude", K::Clouds, None, V::Float),
    spec("Clouds.Thickness", K::Clouds, None, V::Float),
    spec("Clouds.Detail", K::Clouds, None, V::Float),
    spec("Clouds.Seed", K::Clouds, None, V::Int),
    spec("Clouds.Scale", K::Clouds, None, V::Float),
    spec("Clouds.Variation", K::Clouds, None, V::Float),
    spec("Clouds.Evolution", K::Clouds, None, V::Float),
    spec("Clouds.HighCover", K::Clouds, None, V::Float),
    spec("Clouds.HighImage", K::Clouds, None, V::Content),
    spec("Clouds.Enabled", K::Clouds, None, V::Bool),
    spec("Lightmaps.Enabled", K::Lightmaps, None, V::Bool),
    spec("Lightmaps.TexelsPerMetre", K::Lightmaps, None, V::Float),
    spec("Lightmaps.MaxAtlasSize", K::Lightmaps, None, V::Int),
    spec("Lightmaps.Padding", K::Lightmaps, None, V::Int),
    spec("Lightmaps.MaxCharts", K::Lightmaps, None, V::Int),
    spec("Lightmaps.Bounces", K::Lightmaps, None, V::Int),
    spec("Lightmaps.Samples", K::Lightmaps, None, V::Int),
    spec("Lightmaps.BakedLighting", K::Lightmaps, None, V::Content),
    spec("Bloom.Intensity", K::Bloom, None, V::Float),
    spec("Bloom.Size", K::Bloom, None, V::Float),
    spec("Bloom.Threshold", K::Bloom, None, V::Float),
    spec("Bloom.EnergyConserving", K::Bloom, None, V::Bool),
    spec("Bloom.GlowHalo", K::Bloom, None, V::Float),
    spec("Bloom.GlowHaloSize", K::Bloom, None, V::Float),
    spec("Bloom.Enabled", K::Bloom, None, V::Bool),
    spec("Blur.Size", K::Blur, None, V::Float),
    spec("Blur.Enabled", K::Blur, None, V::Bool),
    spec(
        "ColorCorrection.Brightness",
        K::ColorCorrection,
        None,
        V::Float,
    ),
    spec(
        "ColorCorrection.Contrast",
        K::ColorCorrection,
        None,
        V::Float,
    ),
    spec(
        "ColorCorrection.Saturation",
        K::ColorCorrection,
        None,
        V::Float,
    ),
    spec(
        "ColorCorrection.TintColor",
        K::ColorCorrection,
        None,
        V::Color,
    ),
    spec("ColorCorrection.Enabled", K::ColorCorrection, None, V::Bool),
    spec("ColorGrading.ShadowsTint", K::ColorGrading, None, V::Color),
    spec("ColorGrading.MidtonesTint", K::ColorGrading, None, V::Color),
    spec(
        "ColorGrading.HighlightsTint",
        K::ColorGrading,
        None,
        V::Color,
    ),
    spec("ColorGrading.Temperature", K::ColorGrading, None, V::Float),
    spec("ColorGrading.Tint", K::ColorGrading, None, V::Float),
    spec(
        "ColorGrading.LookupTable",
        K::ColorGrading,
        None,
        V::Content,
    ),
    spec(
        "ColorGrading.LookupStrength",
        K::ColorGrading,
        None,
        V::Float,
    ),
    spec("ColorGrading.Enabled", K::ColorGrading, None, V::Bool),
    spec(
        "DepthOfField.FocusDistance",
        K::DepthOfField,
        None,
        V::Float,
    ),
    spec(
        "DepthOfField.InFocusRadius",
        K::DepthOfField,
        None,
        V::Float,
    ),
    spec(
        "DepthOfField.NearIntensity",
        K::DepthOfField,
        None,
        V::Float,
    ),
    spec("DepthOfField.FarIntensity", K::DepthOfField, None, V::Float),
    spec("DepthOfField.Enabled", K::DepthOfField, None, V::Bool),
    spec("SunRays.Intensity", K::SunRays, None, V::Float),
    spec("SunRays.Spread", K::SunRays, None, V::Float),
    spec("SunRays.Enabled", K::SunRays, None, V::Bool),
    spec("Vignette.Intensity", K::Vignette, None, V::Float),
    spec("Vignette.Size", K::Vignette, None, V::Float),
    spec("Vignette.Smoothness", K::Vignette, None, V::Float),
    spec("Vignette.Color", K::Vignette, None, V::Color),
    spec("Vignette.Enabled", K::Vignette, None, V::Bool),
    spec(
        "ChromaticAberration.Intensity",
        K::ChromaticAberration,
        None,
        V::Float,
    ),
    spec(
        "ChromaticAberration.Enabled",
        K::ChromaticAberration,
        None,
        V::Bool,
    ),
    spec(
        "LensDistortion.Intensity",
        K::LensDistortion,
        None,
        V::Float,
    ),
    spec("LensDistortion.Zoom", K::LensDistortion, None, V::Float),
    spec("LensDistortion.Enabled", K::LensDistortion, None, V::Bool),
    spec("FilmGrain.Intensity", K::FilmGrain, None, V::Float),
    spec("FilmGrain.Size", K::FilmGrain, None, V::Float),
    spec("FilmGrain.Enabled", K::FilmGrain, None, V::Bool),
    spec("MotionBlur.Intensity", K::MotionBlur, None, V::Float),
    spec("MotionBlur.Enabled", K::MotionBlur, None, V::Bool),
    spec(
        "LocalExposure.HighlightContrastScale",
        K::LocalExposure,
        None,
        V::Float,
    ),
    spec(
        "LocalExposure.ShadowContrastScale",
        K::LocalExposure,
        None,
        V::Float,
    ),
    spec(
        "LocalExposure.DetailStrength",
        K::LocalExposure,
        None,
        V::Float,
    ),
    spec("LocalExposure.Enabled", K::LocalExposure, None, V::Bool),
    spec(
        "GlobalIllumination.IndirectIntensity",
        K::GlobalIllumination,
        None,
        V::Float,
    ),
    spec(
        "GlobalIllumination.Enabled",
        K::GlobalIllumination,
        None,
        V::Bool,
    ),
    spec("LensFlare.Intensity", K::LensFlare, None, V::Float),
    spec("LensFlare.Threshold", K::LensFlare, None, V::Float),
    spec("LensFlare.Color", K::LensFlare, None, V::Color),
    spec("LensFlare.Halo", K::LensFlare, None, V::Float),
    spec("LensFlare.Dirt", K::LensFlare, None, V::Float),
    spec("LensFlare.Enabled", K::LensFlare, None, V::Bool),
    spec("Wetness.Wetness", K::Wetness, None, V::Float),
    spec("Wetness.Puddles", K::Wetness, None, V::Float),
    spec("Wetness.Rain", K::Wetness, None, V::Float),
    spec("Wetness.Enabled", K::Wetness, None, V::Bool),
    spec("Snow.Coverage", K::Snow, None, V::Float),
    spec("Snow.Enabled", K::Snow, None, V::Bool),
    spec("Fog.Density", K::Fog, None, V::Float),
    spec("Fog.Color", K::Fog, None, V::Color),
    spec("Fog.Height", K::Fog, None, V::Float),
    spec("Fog.HeightFalloff", K::Fog, None, V::Float),
    spec("Fog.StartDistance", K::Fog, None, V::Float),
    spec("Fog.Anisotropy", K::Fog, None, V::Float),
    spec("Fog.Emission", K::Fog, None, V::Color),
    spec("Fog.EmissionBrightness", K::Fog, None, V::Float),
    spec("Fog.SunScattering", K::Fog, None, V::Float),
    spec("Fog.LightScattering", K::Fog, None, V::Float),
    spec("Fog.AmbientScattering", K::Fog, None, V::Float),
    spec("Fog.MultipleScattering", K::Fog, None, V::Float),
    spec("Fog.Diffusion", K::Fog, None, V::Float),
    spec("Fog.DiffusionSize", K::Fog, None, V::Float),
    spec("Fog.Noise", K::Fog, None, V::Float),
    spec("Fog.NoiseScale", K::Fog, None, V::Float),
    spec("Fog.NoiseVelocity", K::Fog, None, V::Vector3),
    spec("Fog.Volumetric", K::Fog, None, V::Bool),
    spec("Fog.VolumetricDistance", K::Fog, None, V::Float),
    spec("Fog.Smoothing", K::Fog, None, V::Float),
    spec("Fog.Enabled", K::Fog, None, V::Bool),
];

pub(crate) fn is_linear_color(prop: &str) -> bool {
    matches!(prop, RENDER_COLOR | ENTITY_SPAWNER_COLOR)
}

pub(crate) fn takes_only_finite(prop: &str) -> bool {
    FIELDS.iter().any(|spec| {
        spec.prop == prop
            && matches!(
                spec.kind,
                K::ParticleAttractor
                    | K::EntitySpawner
                    | K::FogVolume
                    | K::ReflectionProbe
                    | K::LightProbeVolume
                    | K::DecalProjector
            )
    })
}

pub(crate) fn placeholder(value: FieldValue) -> Option<PropVal> {
    Some(match value {
        V::Bool => PropVal::Bool(false),
        V::Int => PropVal::Int(0),
        V::Float => PropVal::Float(0.0),
        V::Token => PropVal::Token(0),
        V::Color => PropVal::Color([0.0; 3]),
        V::Vector3 => PropVal::Vector3([0.0; 3]),
        V::Vector2 => PropVal::Vector2([0.0; 2]),
        V::UDim | V::UDim2 => PropVal::UDim2 {
            x: (0.0, 0),
            y: (0.0, 0),
        },
        V::Transform => PropVal::Transform {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        },
        V::String => PropVal::String(String::new()),
        V::Content => PropVal::Content(String::new()),
        V::Ref => PropVal::Ref(None),
        V::Physical => PropVal::PhysicalProperties(None),
        V::Blob(_) | V::Json => return None,
    })
}

const REFLECTION_PROBE_BAKE_REQUEST: &str = "ReflectionProbe.BakeRequest";
const LIGHT_PROBE_VOLUME_BAKE_REQUEST: &str = "LightProbeVolume.BakeRequest";

pub(crate) const LIVE_PROPS: [&str; 2] = [
    REFLECTION_PROBE_BAKE_REQUEST,
    LIGHT_PROBE_VOLUME_BAKE_REQUEST,
];

pub(crate) fn prop_names() -> impl Iterator<Item = &'static str> {
    [LOCAL_TRANSFORM, WORLD_TRANSFORM, SCALE]
        .into_iter()
        .chain(ComponentKind::ALL.map(presence))
        .chain(FIELDS.iter().map(|spec| spec.prop))
        .chain(LIVE_PROPS)
}

fn prefixed(kind: ComponentKind, bare: PropMap, p: &mut PropMap) {
    for (name, value) in bare {
        if let Some(spec) = FIELDS
            .iter()
            .find(|spec| spec.kind == kind && spec.field() == name)
        {
            p.insert(spec.prop, value);
        }
    }
}

fn bare(kind: ComponentKind, p: &PropMap) -> PropMap {
    p.iter()
        .filter_map(|(prop, value)| {
            let spec = field(prop)?;
            (spec.kind == kind).then(|| (spec.field(), value.clone()))
        })
        .collect()
}

pub(crate) fn field(prop: &str) -> Option<&'static FieldSpec> {
    FIELDS.iter().find(|spec| spec.prop == prop)
}

pub(crate) fn field_prop(kind: ComponentKind, name: &str) -> Option<&'static str> {
    FIELDS
        .iter()
        .find(|spec| spec.kind == kind && spec.field() == name)
        .map(|spec| spec.prop)
}

/// Whether a file says the field even at its default. How a body moves is its
/// game's choice, and what it chose must not follow the engine's fallbacks.
pub(crate) fn always_written(spec: &FieldSpec) -> bool {
    use ComponentKind as K;
    match spec.kind {
        K::WalkMode | K::FallMode | K::SwimMode | K::ClimbMode | K::FlyMode => true,
        K::Movement => matches!(
            spec.prop,
            MOVEMENT_HITBOXSIZE
                | MOVEMENT_HIPHEIGHT
                | MOVEMENT_TURNSPEED
                | MOVEMENT_MASS
                | MOVEMENT_PUSHSTRENGTH
        ),
        _ => false,
    }
}

pub(crate) fn is_builtin_prop(prop: &str) -> bool {
    ComponentKind::from_saved_key(prop).is_some() || field(prop).is_some()
}

pub(crate) fn builtin_defaults(kind: ComponentKind) -> PropMap {
    if let Some(gui) = kind.gui() {
        return super::gui::components::defaults(gui);
    }
    if kind.environment() {
        return super::environment::defaults(kind);
    }
    let mut object = ObjectComponent::default();
    object.insert(BuiltinComponent::default_of(kind), 0);
    let mut props = PropMap::new();
    builtin_props(&object, None, kind, &mut props);
    props.remove(presence(kind));
    props
}

pub(crate) fn field_default(prop: &str) -> Option<&'static PropVal> {
    static DEFAULTS: std::sync::OnceLock<PropMap> = std::sync::OnceLock::new();
    DEFAULTS
        .get_or_init(|| {
            ComponentKind::ALL
                .into_iter()
                .flat_map(builtin_defaults)
                .collect()
        })
        .get(prop)
}

pub(crate) fn transform(pose: Pose) -> PropVal {
    let (position, rotation) = pose.to_arrays();
    PropVal::Transform { position, rotation }
}

fn text(value: &Option<Arc<str>>) -> PropVal {
    PropVal::String(value.as_deref().unwrap_or("").to_owned())
}

fn physical(value: Option<PhysicalProperties>) -> PropVal {
    PropVal::PhysicalProperties(value.map(|c| {
        [
            c.density,
            c.friction,
            c.elasticity,
            c.friction_weight,
            c.elasticity_weight,
        ]
    }))
}

pub(crate) fn object_props(record: &ObjectRecord, p: &mut PropMap) {
    let object = &record.object;
    p.insert(
        if object.world_authoritative() {
            WORLD_TRANSFORM
        } else {
            LOCAL_TRANSFORM
        },
        transform(object.frame),
    );
    if object.scale != 1.0 {
        p.insert(SCALE, PropVal::Float(object.scale));
    }
    for kind in object.kinds() {
        builtin_props(object, record.mesh.as_ref(), kind, p);
    }
}

pub(crate) fn builtin_props(
    object: &ObjectComponent,
    mesh: Option<&GeometryRecord>,
    kind: ComponentKind,
    p: &mut PropMap,
) {
    if kind.environment() {
        if let Some(component) = object.environment().and_then(|held| held.get(kind)) {
            super::environment::component_props(component, p);
        }
        return;
    }
    if !kind.on_object() {
        return;
    }
    p.insert(presence(kind), PropVal::Bool(true));
    match kind {
        K::Geometry => {
            let Some(geometry) = &object.geometry else {
                return;
            };
            p.insert(GEOMETRY_SIZE, PropVal::Vector3(geometry.size.to_array()));
            match (&geometry.source, mesh) {
                (_, Some(mesh)) => mesh_props(mesh, p),
                (GeometrySource::Mesh(held), None) => mesh_props(&held.to_record(), p),
                (GeometrySource::Primitive(shape), None) => {
                    p.insert(GEOMETRY_SHAPE, PropVal::Token(*shape as u32));
                }
                (GeometrySource::Asset(asset), None) => {
                    p.insert(GEOMETRY_ASSET, PropVal::Content(asset.asset.clone()));
                    p.insert(
                        GEOMETRY_MESH_OFFSET,
                        PropVal::Vector3(asset.offset.to_array()),
                    );
                    p.insert(
                        GEOMETRY_MESH_SCALE,
                        PropVal::Vector3(asset.scale.to_array()),
                    );
                }
            }
        }
        K::Renderable => {
            let Some(r) = &object.renderable else {
                return;
            };
            p.insert(
                RENDER_COLOR,
                PropVal::Color([r.color[0], r.color[1], r.color[2]]),
            );
            p.insert(RENDER_MATERIAL, PropVal::Token(u32::from(r.material)));
            p.insert(RENDER_TRANSPARENCY, PropVal::Float(r.transparency));
            p.insert(RENDER_REFLECTANCE, PropVal::Float(r.reflectance));
            p.insert(RENDER_CAST_SHADOW, PropVal::Bool(r.cast_shadow));
            p.insert(RENDER_LIGHTMAP_SCALE, PropVal::Float(r.lightmap_scale));
            p.insert(RENDER_VISIBLE, PropVal::Bool(r.visible));
            p.insert(RENDER_LAYER, PropVal::Token(u32::from(r.render_layer)));
            p.insert(
                RENDER_VISIBILITY_MASK,
                PropVal::Int(r.visibility_mask as i32),
            );
            p.insert(RENDER_MATERIAL_ASSET, text(&r.material_asset));
            p.insert(RENDER_MATERIAL_VARIANT, text(&r.material_variant));
            p.insert(RENDER_HIDDEN_BONES, text(&r.hidden_bones));
            p.insert(
                RENDER_TEXTURE,
                PropVal::Content(r.texture.as_deref().unwrap_or("").to_owned()),
            );
            p.insert(RENDER_VERTEX_COLOR, PropVal::Color(r.vertex_color));
            if let Some(surface) = &r.surface
                && let Ok(json) = serde_json::to_vec(&**surface)
            {
                p.insert(RENDER_SURFACE, PropVal::Blob(json.into()));
            }
        }
        K::Collider => {
            let Some(c) = &object.collider else {
                return;
            };
            p.insert(COLLIDER_ENABLED, PropVal::Bool(c.enabled));
            match c.source {
                ColliderSource::Primitive { shape, size } => {
                    p.insert(COLLIDER_SHAPE, PropVal::Token(shape as u32));
                    p.insert(COLLIDER_SIZE, PropVal::Vector3(size.to_array()));
                }
                ColliderSource::FromGeometry { fidelity } => {
                    p.insert(COLLIDER_FIDELITY, PropVal::Token(fidelity as u32));
                }
            }
            p.insert(COLLIDER_SENSOR, PropVal::Bool(c.sensor));
            p.insert(COLLIDER_CAN_QUERY, PropVal::Bool(c.can_query));
            p.insert(COLLIDER_CAN_TOUCH, PropVal::Bool(c.can_touch));
            p.insert(COLLIDER_MASSLESS, PropVal::Bool(c.massless));
            p.insert(COLLIDER_MATERIAL, PropVal::Token(u32::from(c.material)));
            p.insert(COLLIDER_PHYSICAL, physical(c.custom_physical_properties));
            p.insert(
                COLLIDER_GROUP,
                PropVal::String(c.collision_group.as_deref().unwrap_or("Default").to_owned()),
            );
            if c.surface_velocity != Vec3::ZERO {
                p.insert(
                    COLLIDER_SURFACE_VELOCITY,
                    PropVal::Vector3(c.surface_velocity.to_array()),
                );
            }
        }
        K::RigidBody => {
            let Some(b) = &object.body else {
                return;
            };
            p.insert(BODY_MODE, PropVal::Token(b.mode as u32));
            p.insert(BODY_TARGET, PropVal::Token(b.target as u32));
            if b.target == KinematicTarget::Parent {
                p.insert(BODY_PARENT_OFFSET, transform(b.parent_offset));
            }
            p.insert(
                BODY_LINEAR_VELOCITY,
                PropVal::Vector3(b.linear_velocity.to_array()),
            );
            p.insert(
                BODY_ANGULAR_VELOCITY,
                PropVal::Vector3(b.angular_velocity.to_array()),
            );
            p.insert(BODY_GRAVITY_SCALE, PropVal::Float(b.gravity_scale));
            p.insert(BODY_MASS, PropVal::Float(b.mass.unwrap_or(0.0)));
            p.insert(BODY_MASSLESS, PropVal::Bool(b.massless));
        }
        K::Climbable => {}
        K::WalkMode => {
            if let Some(c) = object.walk_mode() {
                p.insert(WALK_MODE_WALKSPEED, PropVal::Float(c.walk_speed));
                p.insert(WALK_MODE_ACCELERATION, PropVal::Float(c.acceleration));
                p.insert(WALK_MODE_DECELERATION, PropVal::Float(c.deceleration));
                p.insert(WALK_MODE_RESPONSIVENESS, PropVal::Float(c.responsiveness));
                p.insert(WALK_MODE_STEPHEIGHT, PropVal::Float(c.step_height));
                p.insert(WALK_MODE_MAXSLOPEANGLE, PropVal::Float(c.max_slope_angle));
                p.insert(WALK_MODE_FLOORSNAPDISTANCE, PropVal::Float(c.floor_snap));
                p.insert(WALK_MODE_COYOTETIME, PropVal::Float(c.coyote_time));
                p.insert(WALK_MODE_AUTOJUMP, PropVal::Bool(c.auto_jump));
                p.insert(WALK_MODE_ROOTMOTION, PropVal::Bool(c.root_motion));
            }
        }
        K::FallMode => {
            if let Some(c) = object.fall_mode() {
                p.insert(FALL_MODE_JUMPHEIGHT, PropVal::Float(c.jump_height));
                p.insert(
                    FALL_MODE_AIRACCELERATION,
                    PropVal::Float(c.air_acceleration),
                );
                p.insert(
                    FALL_MODE_AIRJUMPS,
                    PropVal::Int(c.air_jumps.min(i32::MAX as u32) as i32),
                );
                p.insert(FALL_MODE_JUMPBUFFERTIME, PropVal::Float(c.jump_buffer));
                p.insert(FALL_MODE_GRAVITYSCALE, PropVal::Float(c.gravity_scale));
            }
        }
        K::SwimMode => {
            if let Some(c) = object.swim_mode() {
                p.insert(SWIM_MODE_SPEED, PropVal::Float(c.speed));
                p.insert(SWIM_MODE_ACCELERATION, PropVal::Float(c.acceleration));
                p.insert(
                    SWIM_MODE_VERTICALACCELERATION,
                    PropVal::Float(c.vertical_acceleration),
                );
                p.insert(SWIM_MODE_RESPONSIVENESS, PropVal::Float(c.responsiveness));
                p.insert(SWIM_MODE_DEPTH, PropVal::Float(c.depth));
            }
        }
        K::ClimbMode => {
            if let Some(c) = object.climb_mode() {
                p.insert(CLIMB_MODE_SPEED, PropVal::Float(c.speed));
                p.insert(CLIMB_MODE_REACH, PropVal::Float(c.reach));
                p.insert(CLIMB_MODE_ENGAGE, PropVal::Float(c.engage));
            }
        }
        K::FlyMode => {
            if let Some(c) = object.fly_mode() {
                p.insert(FLY_MODE_ACTIVE, PropVal::Bool(c.active));
                p.insert(FLY_MODE_SPEED, PropVal::Float(c.speed));
                p.insert(FLY_MODE_ACCELERATION, PropVal::Float(c.acceleration));
            }
        }
        K::Trigger => {
            if let Some(c) = object.trigger() {
                p.insert(TRIGGER_ENABLED, PropVal::Bool(c.enabled));
                p.insert(TRIGGER_BELOW, PropVal::Bool(c.below));
            }
        }
        K::CameraCollision => {
            if let Some(c) = object.camera_collision() {
                p.insert(CAMERA_COLLISION_RADIUS, PropVal::Float(c.radius));
                p.insert(CAMERA_COLLISION_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::CameraRig => {
            if let Some(c) = object.camera_rig() {
                p.insert(CAMERA_RIG_ENABLED, PropVal::Bool(c.enabled));
                p.insert(CAMERA_RIG_PRIORITY, PropVal::Int(c.priority));
                p.insert(CAMERA_RIG_CHANNELS, PropVal::Int(c.channels));
                p.insert(CAMERA_RIG_FIELDOFVIEW, PropVal::Float(c.field_of_view));
                p.insert(CAMERA_RIG_BLENDTIME, PropVal::Float(c.blend_time));
                p.insert(
                    CAMERA_RIG_BLENDSTYLE,
                    PropVal::Token(u32::from(c.blend_style)),
                );
                p.insert(CAMERA_RIG_UPDATEALWAYS, PropVal::Bool(c.update_always));
            }
        }
        K::Follow => {
            if let Some(c) = object.follow() {
                p.insert(FOLLOW_TARGET, PropVal::Ref(c.target));
                p.insert(FOLLOW_OFFSET, PropVal::Vector3(c.offset.to_array()));
                p.insert(FOLLOW_INTARGETSPACE, PropVal::Bool(c.in_target_space));
                p.insert(FOLLOW_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::Orbit => {
            if let Some(c) = object.orbit() {
                p.insert(ORBIT_TARGET, PropVal::Ref(c.target));
                p.insert(ORBIT_DISTANCE, PropVal::Float(c.distance));
                p.insert(ORBIT_MINDISTANCE, PropVal::Float(c.min_distance));
                p.insert(ORBIT_MAXDISTANCE, PropVal::Float(c.max_distance));
                p.insert(ORBIT_YAW, PropVal::Float(c.yaw));
                p.insert(ORBIT_PITCH, PropVal::Float(c.pitch));
                p.insert(ORBIT_HEIGHT, PropVal::Float(c.height));
                p.insert(ORBIT_DAMPING, PropVal::Float(c.damping));
                p.insert(ORBIT_ZOOMACTION, PropVal::String(c.zoom_action.clone()));
                p.insert(ORBIT_FIRSTPERSONBELOW, PropVal::Float(c.first_person_below));
                p.insert(ORBIT_ZOOMDAMPING, PropVal::Float(c.zoom_damping));
            }
        }
        K::ThirdPerson => {
            if let Some(c) = object.third_person() {
                p.insert(THIRD_PERSON_TARGET, PropVal::Ref(c.target));
                p.insert(THIRD_PERSON_DISTANCE, PropVal::Float(c.distance));
                p.insert(
                    THIRD_PERSON_SHOULDEROFFSET,
                    PropVal::Vector3(c.shoulder_offset.to_array()),
                );
                p.insert(THIRD_PERSON_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::FirstPerson => {
            if let Some(c) = object.first_person() {
                p.insert(FIRST_PERSON_TARGET, PropVal::Ref(c.target));
                p.insert(FIRST_PERSON_HEIGHT, PropVal::Float(c.height));
            }
        }
        K::Dolly => {
            if let Some(c) = object.dolly() {
                p.insert(DOLLY_PATH, PropVal::Ref(c.path));
                p.insert(DOLLY_POSITION, PropVal::Float(c.position));
                p.insert(DOLLY_TRACK, PropVal::Ref(c.track));
                p.insert(DOLLY_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::LookAt => {
            if let Some(c) = object.look_at() {
                p.insert(LOOK_AT_TARGET, PropVal::Ref(c.target));
                p.insert(LOOK_AT_OFFSET, PropVal::Vector3(c.offset.to_array()));
                p.insert(LOOK_AT_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::Composer => {
            if let Some(c) = object.composer() {
                p.insert(COMPOSER_TARGET, PropVal::Ref(c.target));
                p.insert(COMPOSER_OFFSET, PropVal::Vector3(c.offset.to_array()));
                p.insert(COMPOSER_SCREENX, PropVal::Float(c.screen_x));
                p.insert(COMPOSER_SCREENY, PropVal::Float(c.screen_y));
                p.insert(COMPOSER_DEADZONEWIDTH, PropVal::Float(c.dead_zone_width));
                p.insert(COMPOSER_DEADZONEHEIGHT, PropVal::Float(c.dead_zone_height));
                p.insert(COMPOSER_SOFTZONEWIDTH, PropVal::Float(c.soft_zone_width));
                p.insert(COMPOSER_SOFTZONEHEIGHT, PropVal::Float(c.soft_zone_height));
                p.insert(COMPOSER_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::PanTilt => {
            if let Some(c) = object.pan_tilt() {
                p.insert(PAN_TILT_YAW, PropVal::Float(c.yaw));
                p.insert(PAN_TILT_PITCH, PropVal::Float(c.pitch));
                p.insert(PAN_TILT_MINPITCH, PropVal::Float(c.min_pitch));
                p.insert(PAN_TILT_MAXPITCH, PropVal::Float(c.max_pitch));
                p.insert(PAN_TILT_ACTION, PropVal::String(c.action.clone()));
                p.insert(PAN_TILT_SENSITIVITY, PropVal::Float(c.sensitivity));
            }
        }
        K::Confiner => {
            if let Some(c) = object.confiner() {
                p.insert(CONFINER_BOUNDS, PropVal::Ref(c.bounds));
                p.insert(CONFINER_PADDING, PropVal::Float(c.padding));
            }
        }
        K::CameraNoise => {
            if let Some(c) = object.camera_noise() {
                p.insert(CAMERA_NOISE_AMPLITUDE, PropVal::Float(c.amplitude));
                p.insert(
                    CAMERA_NOISE_POSITIONAMPLITUDE,
                    PropVal::Float(c.position_amplitude),
                );
                p.insert(CAMERA_NOISE_FREQUENCY, PropVal::Float(c.frequency));
            }
        }
        K::ImpulseSource => {
            if let Some(c) = object.impulse_source() {
                p.insert(IMPULSE_SOURCE_SHAPE, PropVal::Token(u32::from(c.shape)));
                p.insert(IMPULSE_SOURCE_STRENGTH, PropVal::Float(c.strength));
                p.insert(IMPULSE_SOURCE_DURATION, PropVal::Float(c.duration));
                p.insert(IMPULSE_SOURCE_RADIUS, PropVal::Float(c.radius));
                p.insert(
                    IMPULSE_SOURCE_PROPAGATIONSPEED,
                    PropVal::Float(c.propagation_speed),
                );
                p.insert(IMPULSE_SOURCE_CHANNELS, PropVal::Int(c.channels));
            }
        }
        K::ImpulseListener => {
            if let Some(c) = object.impulse_listener() {
                p.insert(IMPULSE_LISTENER_CHANNELS, PropVal::Int(c.channels));
                p.insert(IMPULSE_LISTENER_GAIN, PropVal::Float(c.gain));
            }
        }
        K::TrackedPose => {
            if let Some(c) = object.tracked_pose() {
                p.insert(TRACKED_POSE_SOURCE, PropVal::Token(u32::from(c.source)));
            }
        }
        K::Curve => {
            if let Some(c) = object.curve() {
                let shape = c.shape();
                p.insert(CURVE_TYPE, PropVal::Token(curve_type_token(shape.kind)));
                p.insert(CURVE_CLOSED, PropVal::Bool(shape.closed));
                if let Ok(json) = serde_json::to_vec(&shape.points) {
                    p.insert(CURVE_POINTS, PropVal::Blob(json.into()));
                }
            }
        }
        K::CurveTerrain => {
            if let Some(c) = object.curve_terrain() {
                p.insert(CURVE_TERRAIN_ENABLED, PropVal::Bool(c.enabled));
                p.insert(CURVE_TERRAIN_CURVE, PropVal::Ref(c.curve));
                p.insert(CURVE_TERRAIN_MODE, PropVal::Token(u32::from(c.mode)));
                p.insert(CURVE_TERRAIN_WIDTH, PropVal::Float(c.width));
                p.insert(CURVE_TERRAIN_DEPTH, PropVal::Float(c.depth));
                p.insert(
                    CURVE_TERRAIN_MATERIAL,
                    PropVal::Token(u32::from(c.material)),
                );
                p.insert(CURVE_TERRAIN_LAYER, PropVal::String(c.layer.clone()));
                p.insert(CURVE_TERRAIN_SHOULDER, PropVal::Float(c.shoulder));
                p.insert(CURVE_TERRAIN_SOFTNESS, PropVal::Float(c.softness));
                p.insert(CURVE_TERRAIN_BREAKUP, PropVal::Float(c.breakup));
                p.insert(CURVE_TERRAIN_ORDER, PropVal::Int(c.order));
            }
        }
        K::TerrainStamp => {
            if let Some(c) = object.terrain_stamp() {
                p.insert(TERRAIN_STAMP_ENABLED, PropVal::Bool(c.enabled));
                p.insert(TERRAIN_STAMP_SHAPE, PropVal::Token(u32::from(c.shape)));
                p.insert(TERRAIN_STAMP_IMAGE, PropVal::Content(c.image.clone()));
                p.insert(TERRAIN_STAMP_SIZE, PropVal::Vector3(c.size.to_array()));
                p.insert(TERRAIN_STAMP_SEED, PropVal::Int(c.seed as i32));
                p.insert(TERRAIN_STAMP_MODE, PropVal::Token(u32::from(c.mode)));
                p.insert(TERRAIN_STAMP_FALLOFF, PropVal::Float(c.falloff));
                p.insert(
                    TERRAIN_STAMP_MATERIAL,
                    PropVal::Token(u32::from(c.material)),
                );
                p.insert(TERRAIN_STAMP_LAYER, PropVal::String(c.layer.clone()));
                p.insert(TERRAIN_STAMP_BARE_SLOPE, PropVal::Float(c.bare_slope));
                p.insert(TERRAIN_STAMP_ORDER, PropVal::Int(c.order));
            }
        }
        K::Water => {
            if let Some(c) = object.water() {
                p.insert(WATER_ENABLED, PropVal::Bool(c.enabled));
                p.insert(WATER_FORM, PropVal::Token(c.form as u32));
                p.insert(WATER_CURVE, PropVal::Ref(c.curve));
                p.insert(WATER_WIDTH, PropVal::Float(c.width));
                p.insert(WATER_DEPTH, PropVal::Float(c.depth));
                p.insert(WATER_BANK, PropVal::Float(c.bank));
                p.insert(WATER_BED_MATERIAL, PropVal::Token(u32::from(c.bed)));
                p.insert(WATER_BED_LAYER, PropVal::String(c.bed_layer.clone()));
                p.insert(WATER_SPEED, PropVal::Float(c.speed));
                p.insert(WATER_REACH, PropVal::Float(c.reach));
                p.insert(WATER_COLOR, PropVal::Color(c.look.color));
                p.insert(WATER_TRANSPARENCY, PropVal::Float(c.look.transparency));
                p.insert(WATER_WAVE_SIZE, PropVal::Float(c.look.wave_size));
                p.insert(WATER_WAVE_SPEED, PropVal::Float(c.look.wave_speed));
                p.insert(WATER_WAVE_LENGTH, PropVal::Float(c.look.wave_length));
                p.insert(
                    WATER_WAVE_DIRECTION,
                    PropVal::Vector3(c.look.wave_direction),
                );
                p.insert(WATER_WAVE_SPREAD, PropVal::Float(c.look.wave_spread));
                p.insert(WATER_CHOPPINESS, PropVal::Float(c.look.choppiness));
                p.insert(WATER_RIPPLES, PropVal::Float(c.look.ripples));
                p.insert(WATER_REFLECTANCE, PropVal::Float(c.look.reflectance));
                p.insert(WATER_ROUGHNESS, PropVal::Float(c.look.roughness));
                p.insert(WATER_REFRACTION, PropVal::Float(c.look.refraction));
                p.insert(WATER_CAUSTICS, PropVal::Float(c.look.caustics));
                p.insert(WATER_SCATTERING, PropVal::Float(c.look.scattering));
                p.insert(WATER_SCATTER_COLOR, PropVal::Color(c.look.scatter_color));
                p.insert(WATER_FOAM, PropVal::Float(c.look.foam));
                p.insert(WATER_SHORE_FOAM, PropVal::Float(c.look.shore_foam));
                p.insert(WATER_FOAM_COLOR, PropVal::Color(c.look.foam_color));
                p.insert(WATER_LIVE, PropVal::Bool(c.live));
                p.insert(WATER_SOUND_VOLUME, PropVal::Float(c.sound_volume));
            }
        }
        K::CurveScatter => {
            if let Some(c) = object.curve_scatter() {
                p.insert(CURVE_SCATTER_CURVE, PropVal::Ref(c.curve));
                p.insert(CURVE_SCATTER_TEMPLATE, PropVal::Ref(c.template));
                p.insert(CURVE_SCATTER_SPACING, PropVal::Float(c.spacing));
                p.insert(CURVE_SCATTER_JITTER, PropVal::Float(c.jitter));
                p.insert(CURVE_SCATTER_SPREAD, PropVal::Float(c.spread));
                p.insert(CURVE_SCATTER_ALIGN, PropVal::Bool(c.align));
                p.insert(CURVE_SCATTER_TURN, PropVal::Float(c.turn));
                p.insert(CURVE_SCATTER_SEED, PropVal::Int(c.seed as i32));
                p.insert(CURVE_SCATTER_STRETCH, PropVal::Bool(c.stretch));
                p.insert(CURVE_SCATTER_OFFSET, PropVal::Vector3(c.offset.to_array()));
            }
        }
        K::CurveMesh => {
            if let Some(c) = object.curve_mesh() {
                p.insert(CURVE_MESH_CURVE, PropVal::Ref(c.curve));
                p.insert(CURVE_MESH_PROFILE, PropVal::Token(u32::from(c.profile)));
                p.insert(CURVE_MESH_WIDTH, PropVal::Float(c.width));
                p.insert(CURVE_MESH_HEIGHT, PropVal::Float(c.height));
                p.insert(CURVE_MESH_SIDES, PropVal::Int(c.sides as i32));
                p.insert(CURVE_MESH_SPACING, PropVal::Float(c.spacing));
                p.insert(CURVE_MESH_TEXTURE_LENGTH, PropVal::Float(c.texture_length));
            }
        }
        K::Destructible => {
            if let Some(c) = object.destructible() {
                p.insert(DESTRUCTIBLE_PATTERN, PropVal::Token(u32::from(c.pattern)));
                p.insert(DESTRUCTIBLE_PIECES, PropVal::Int(c.pieces as i32));
                p.insert(DESTRUCTIBLE_SEED, PropVal::Int(c.seed as i32));
                p.insert(DESTRUCTIBLE_INSIDE_COLOR, PropVal::Color(c.inside_color));
                p.insert(
                    DESTRUCTIBLE_INSIDE_MATERIAL,
                    PropVal::Token(u32::from(c.inside_material)),
                );
                p.insert(
                    DESTRUCTIBLE_INSIDE_TEXTURE,
                    PropVal::Content(c.inside_texture.as_deref().unwrap_or("").to_owned()),
                );
                p.insert(DESTRUCTIBLE_STRENGTH, PropVal::Float(c.strength));
                p.insert(DESTRUCTIBLE_DAMAGE_RADIUS, PropVal::Float(c.damage_radius));
                p.insert(
                    DESTRUCTIBLE_BREAK_ON_IMPACT,
                    PropVal::Bool(c.break_on_impact),
                );
                p.insert(DESTRUCTIBLE_COLLAPSE, PropVal::Bool(c.collapse));
                p.insert(
                    DESTRUCTIBLE_DEBRIS_LIFETIME,
                    PropVal::Float(c.debris_lifetime),
                );
                p.insert(DESTRUCTIBLE_MAX_DEBRIS, PropVal::Int(c.max_debris as i32));
            }
        }
        K::FarLook => {
            if let Some(c) = object.far_look() {
                let content = |text: &Option<Arc<str>>| {
                    PropVal::Content(text.as_deref().unwrap_or("").to_owned())
                };
                p.insert(FAR_LOOK_FROM_LEVEL, PropVal::Int(i32::from(c.from_level)));
                p.insert(FAR_LOOK_COLOR_MAP, content(&c.color_map));
                p.insert(FAR_LOOK_NORMAL_MAP, content(&c.normal_map));
                p.insert(FAR_LOOK_ROUGHNESS_MAP, content(&c.roughness_map));
                p.insert(FAR_LOOK_METALNESS_MAP, content(&c.metalness_map));
                p.insert(FAR_LOOK_OCCLUSION_MAP, content(&c.occlusion_map));
                p.insert(FAR_LOOK_EMISSIVE_MASK, content(&c.emissive_mask));
            }
        }
        K::FollowCurve => {
            if let Some(c) = object.follow_curve() {
                p.insert(FOLLOW_CURVE_CURVE, PropVal::Ref(c.curve));
                p.insert(FOLLOW_CURVE_SPEED, PropVal::Float(c.speed));
                p.insert(FOLLOW_CURVE_DISTANCE, PropVal::Float(c.distance));
                p.insert(FOLLOW_CURVE_END, PropVal::Token(u32::from(c.end)));
                p.insert(FOLLOW_CURVE_ALIGN, PropVal::Bool(c.align));
                p.insert(FOLLOW_CURVE_PLAYING, PropVal::Bool(c.playing));
                p.insert(FOLLOW_CURVE_OFFSET, PropVal::Vector3(c.offset.to_array()));
            }
        }
        K::TargetGroup => {
            if let Some(c) = object.target_group() {
                p.insert(TARGET_GROUP_TAG, PropVal::String(c.tag.clone()));
                p.insert(TARGET_GROUP_PADDING, PropVal::Float(c.padding));
            }
        }
        K::GroupComposer => {
            if let Some(c) = object.group_composer() {
                p.insert(GROUP_COMPOSER_TARGET, PropVal::Ref(c.target));
                p.insert(GROUP_COMPOSER_FRAMING, PropVal::Float(c.framing));
                p.insert(
                    GROUP_COMPOSER_ADJUSTFIELDOFVIEW,
                    PropVal::Bool(c.adjust_field_of_view),
                );
                p.insert(
                    GROUP_COMPOSER_MINFIELDOFVIEW,
                    PropVal::Float(c.min_field_of_view),
                );
                p.insert(
                    GROUP_COMPOSER_MAXFIELDOFVIEW,
                    PropVal::Float(c.max_field_of_view),
                );
                p.insert(GROUP_COMPOSER_MINDISTANCE, PropVal::Float(c.min_distance));
                p.insert(GROUP_COMPOSER_MAXDISTANCE, PropVal::Float(c.max_distance));
                p.insert(GROUP_COMPOSER_DAMPING, PropVal::Float(c.damping));
            }
        }
        K::StateDrivenRig => {
            if let Some(c) = object.state_driven_rig() {
                p.insert(STATE_DRIVEN_RIG_TARGET, PropVal::Ref(c.target));
            }
        }
        K::Controllable => {
            if let Some(c) = object.controllable() {
                p.insert(
                    CONTROLLABLE_CONTEXTS,
                    PropVal::String(c.contexts.join(", ")),
                );
            }
        }
        K::LodGroup => {
            let Some(l) = object.lod_group() else {
                return;
            };
            p.insert(LOD_MODE, PropVal::Token(u32::from(l.mode)));
            p.insert(LOD_RANGE, PropVal::Float(l.visibility_range));
        }
        K::Animator => {
            let Some(r) = object.animator() else {
                return;
            };
            p.insert(RIG_SKELETON_ROOT, PropVal::Ref(r.skeleton_root));
        }
        K::Movement => {
            let Some(c) = object.movement() else {
                return;
            };
            let mut fields = PropMap::new();
            super::characters::controller_props(c, &mut fields);
            prefixed(K::Movement, fields, p);
        }
        K::Highlight => {
            let Some(c) = object.highlight() else {
                return;
            };
            p.insert(HIGHLIGHT_ENABLED, PropVal::Bool(c.enabled));
            p.insert(HIGHLIGHT_SHAPE, PropVal::Token(u32::from(c.shape)));
            p.insert(HIGHLIGHT_COLOR, PropVal::Color(c.color));
            p.insert(HIGHLIGHT_TRANSPARENCY, PropVal::Float(c.transparency));
            p.insert(HIGHLIGHT_LINETHICKNESS, PropVal::Float(c.line_thickness));
            p.insert(HIGHLIGHT_FILLCOLOR, PropVal::Color(c.fill_color));
            p.insert(HIGHLIGHT_ALWAYSONTOP, PropVal::Bool(c.always_on_top));
            p.insert(
                HIGHLIGHT_FILLTRANSPARENCY,
                PropVal::Float(c.fill_transparency),
            );
        }
        K::GravityField => {
            let Some(c) = object.gravity_field() else {
                return;
            };
            p.insert(GRAVITY_FIELD_ENABLED, PropVal::Bool(c.enabled));
            p.insert(GRAVITY_FIELD_SHAPE, PropVal::Token(u32::from(c.shape)));
            p.insert(GRAVITY_FIELD_STRENGTH, PropVal::Float(c.strength));
            p.insert(GRAVITY_FIELD_RADIUS, PropVal::Float(c.radius));
            p.insert(GRAVITY_FIELD_DIRECTION, PropVal::Vector3(c.direction));
            p.insert(GRAVITY_FIELD_FALLOFF, PropVal::Token(u32::from(c.falloff)));
            p.insert(GRAVITY_FIELD_PRIORITY, PropVal::Int(c.priority));
            p.insert(GRAVITY_FIELD_ADDITIVE, PropVal::Bool(c.additive));
        }
        K::Clickable => {
            let Some(c) = object.clickable() else {
                return;
            };
            p.insert(
                CLICKABLE_MAXACTIVATIONDISTANCE,
                PropVal::Float(c.max_activation_distance),
            );
        }
        K::ParticleAttractor => {
            let Some(c) = object.particle_attractor() else {
                return;
            };
            p.insert(PARTICLE_ATTRACTOR_ENABLED, PropVal::Bool(c.enabled));
            p.insert(PARTICLE_ATTRACTOR_STRENGTH, PropVal::Float(c.strength));
            p.insert(PARTICLE_ATTRACTOR_SHAPE, PropVal::Token(u32::from(c.shape)));
            p.insert(PARTICLE_ATTRACTOR_RADIUS, PropVal::Float(c.radius));
            p.insert(
                PARTICLE_ATTRACTOR_ATTENUATION,
                PropVal::Float(c.attenuation),
            );
            p.insert(
                PARTICLE_ATTRACTOR_DIRECTIONALITY,
                PropVal::Float(c.directionality),
            );
        }
        K::EntitySpawner => {
            let Some(c) = object.entity_spawner() else {
                return;
            };
            p.insert(ENTITY_SPAWNER_ENABLED, PropVal::Bool(c.enabled));
            p.insert(
                ENTITY_SPAWNER_COUNT,
                PropVal::Int(c.count.min(i32::MAX as u32) as i32),
            );
            p.insert(ENTITY_SPAWNER_SHAPE, PropVal::Token(u32::from(c.shape)));
            p.insert(ENTITY_SPAWNER_COLOR, PropVal::Color(c.color));
            p.insert(
                ENTITY_SPAWNER_ENTITYSIZE,
                PropVal::Vector3(c.entity_size.to_array()),
            );
            p.insert(ENTITY_SPAWNER_SPEED, PropVal::Float(c.speed));
            p.insert(ENTITY_SPAWNER_SPIN, PropVal::Float(c.spin));
            p.insert(ENTITY_SPAWNER_LIFETIME, PropVal::Float(c.lifetime));
            p.insert(ENTITY_SPAWNER_GRAVITYSCALE, PropVal::Float(c.gravity_scale));
        }
        K::FogVolume => {
            let Some(c) = object.fog_volume() else {
                return;
            };
            p.insert(FOG_VOLUME_ENABLED, PropVal::Bool(c.enabled));
            p.insert(FOG_VOLUME_SHAPE, PropVal::Token(u32::from(c.shape)));
            p.insert(FOG_VOLUME_DENSITY, PropVal::Float(c.density));
            p.insert(FOG_VOLUME_ALBEDO, PropVal::Color(c.albedo));
            p.insert(FOG_VOLUME_EMISSION, PropVal::Color(c.emission));
            p.insert(
                FOG_VOLUME_EMISSIONBRIGHTNESS,
                PropVal::Float(c.emission_brightness),
            );
            p.insert(FOG_VOLUME_HEIGHTFALLOFF, PropVal::Float(c.height_falloff));
            p.insert(FOG_VOLUME_EDGEFADE, PropVal::Float(c.edge_fade));
            p.insert(FOG_VOLUME_ANISOTROPY, PropVal::Float(c.anisotropy));
            p.insert(FOG_VOLUME_NOISE, PropVal::Float(c.noise));
            p.insert(FOG_VOLUME_NOISESCALE, PropVal::Float(c.noise_scale));
            p.insert(FOG_VOLUME_NOISEVELOCITY, PropVal::Vector3(c.noise_velocity));
            p.insert(
                FOG_VOLUME_DENSITYTEXTURE,
                PropVal::Content(c.density_texture.clone()),
            );
        }
        K::ReflectionProbe => {
            let Some(c) = object.reflection_probe() else {
                return;
            };
            p.insert(REFLECTION_PROBE_ENABLED, PropVal::Bool(c.enabled));
            p.insert(REFLECTION_PROBE_INTENSITY, PropVal::Float(c.intensity));
            p.insert(
                REFLECTION_PROBE_BLENDDISTANCE,
                PropVal::Float(c.blend_distance),
            );
            p.insert(
                REFLECTION_PROBE_PARALLAXCORRECTION,
                PropVal::Bool(c.parallax_correction),
            );
            p.insert(
                REFLECTION_PROBE_UPDATEMODE,
                PropVal::Token(u32::from(c.update_mode)),
            );
            p.insert(
                REFLECTION_PROBE_PROJECTIONSIZE,
                PropVal::Vector3(c.projection_size),
            );
            p.insert(
                REFLECTION_PROBE_PROJECTIONOFFSET,
                PropVal::Vector3(c.projection_offset),
            );
            p.insert(REFLECTION_PROBE_PRIORITY, PropVal::Int(c.priority));
            p.insert(
                REFLECTION_PROBE_BAKEDLIGHTING,
                PropVal::Content(c.baked_lighting.clone()),
            );
            if c.bake_request != 0 {
                p.insert(
                    REFLECTION_PROBE_BAKE_REQUEST,
                    PropVal::Int(c.bake_request as i32),
                );
            }
        }
        K::LightProbeVolume => {
            let Some(c) = object.light_probe_volume() else {
                return;
            };
            p.insert(LIGHT_PROBE_VOLUME_ENABLED, PropVal::Bool(c.enabled));
            p.insert(LIGHT_PROBE_VOLUME_INTENSITY, PropVal::Float(c.intensity));
            p.insert(
                LIGHT_PROBE_VOLUME_PROBESPACING,
                PropVal::Float(c.probe_spacing),
            );
            p.insert(
                LIGHT_PROBE_VOLUME_BOUNCES,
                PropVal::Int(i32::from(c.bounces)),
            );
            p.insert(
                LIGHT_PROBE_VOLUME_BLENDDISTANCE,
                PropVal::Float(c.blend_distance),
            );
            p.insert(
                LIGHT_PROBE_VOLUME_SKYOCCLUSION,
                PropVal::Bool(c.sky_occlusion),
            );
            p.insert(LIGHT_PROBE_VOLUME_NORMALBIAS, PropVal::Float(c.normal_bias));
            p.insert(LIGHT_PROBE_VOLUME_VIEWBIAS, PropVal::Float(c.view_bias));
            p.insert(LIGHT_PROBE_VOLUME_PRIORITY, PropVal::Int(c.priority));
            p.insert(
                LIGHT_PROBE_VOLUME_BAKEDLIGHTING,
                PropVal::Content(c.baked_lighting.clone()),
            );
            if c.bake_request != 0 {
                p.insert(
                    LIGHT_PROBE_VOLUME_BAKE_REQUEST,
                    PropVal::Int(c.bake_request as i32),
                );
            }
        }
        K::DecalProjector => {
            let Some(c) = object.decal_projector() else {
                return;
            };
            p.insert(DECAL_PROJECTOR_ENABLED, PropVal::Bool(c.enabled));
            p.insert(DECAL_PROJECTOR_TEXTURE, PropVal::Content(c.texture.clone()));
            p.insert(
                DECAL_PROJECTOR_NORMALMAP,
                PropVal::Content(c.normal_map.clone()),
            );
            p.insert(
                DECAL_PROJECTOR_SURFACEMAP,
                PropVal::Content(c.surface_map.clone()),
            );
            p.insert(DECAL_PROJECTOR_COLOR, PropVal::Color(c.color));
            p.insert(DECAL_PROJECTOR_TRANSPARENCY, PropVal::Float(c.transparency));
            p.insert(DECAL_PROJECTOR_ANGLEFADE, PropVal::Float(c.angle_fade));
            p.insert(DECAL_PROJECTOR_SORTORDER, PropVal::Int(c.sort_order));
        }
        K::Volume => {
            let Some(c) = object.volume() else {
                return;
            };
            p.insert(VOLUME_ENABLED, PropVal::Bool(c.enabled));
            p.insert(VOLUME_GLOBAL, PropVal::Bool(c.global));
            p.insert(VOLUME_SHAPE, PropVal::Token(u32::from(c.shape)));
            p.insert(VOLUME_PRIORITY, PropVal::Int(c.priority));
            p.insert(VOLUME_BLENDDISTANCE, PropVal::Float(c.blend_distance));
            p.insert(VOLUME_WEIGHT, PropVal::Float(c.weight));
            p.insert(VOLUME_REVERB, PropVal::Token(u32::from(c.reverb)));
        }
        K::ProximityPrompt => {
            let Some(c) = object.proximity_prompt() else {
                return;
            };
            p.insert(PROXIMITY_PROMPT_ENABLED, PropVal::Bool(c.enabled));
            p.insert(
                PROXIMITY_PROMPT_ACTIONTEXT,
                PropVal::String(c.action_text.clone()),
            );
            p.insert(
                PROXIMITY_PROMPT_OBJECTTEXT,
                PropVal::String(c.object_text.clone()),
            );
            p.insert(
                PROXIMITY_PROMPT_HOLDDURATION,
                PropVal::Float(c.hold_duration),
            );
            p.insert(
                PROXIMITY_PROMPT_MAXACTIVATIONDISTANCE,
                PropVal::Float(c.max_activation_distance),
            );
            p.insert(
                PROXIMITY_PROMPT_REQUIRESLINEOFSIGHT,
                PropVal::Bool(c.requires_line_of_sight),
            );
            p.insert(
                PROXIMITY_PROMPT_CLICKABLEPROMPT,
                PropVal::Bool(c.clickable_prompt),
            );
            p.insert(
                PROXIMITY_PROMPT_KEYBOARDKEYCODE,
                PropVal::Token(c.keyboard_key_code),
            );
            p.insert(
                PROXIMITY_PROMPT_GAMEPADKEYCODE,
                PropVal::Token(c.gamepad_key_code),
            );
            p.insert(
                PROXIMITY_PROMPT_EXCLUSIVITY,
                PropVal::Token(u32::from(c.exclusivity)),
            );
            p.insert(PROXIMITY_PROMPT_STYLE, PropVal::Token(u32::from(c.style)));
            p.insert(PROXIMITY_PROMPT_UIOFFSET, PropVal::Vector2(c.ui_offset));
        }
        K::NavArea => {
            let Some(c) = object.nav_area() else {
                return;
            };
            p.insert(NAV_AREA_LABEL, PropVal::String(c.label.clone()));
            p.insert(NAV_AREA_PASSTHROUGH, PropVal::Bool(c.pass_through));
        }
        _ => {}
    }
}

fn mesh_props(mesh: &GeometryRecord, p: &mut PropMap) {
    if let Some(hash) = mesh.mesh_ref {
        p.insert(
            GEOMETRY_MESH,
            PropVal::BlobRef(crate::blobs::BlobKind::Mesh, hash),
        );
    } else if !mesh.mesh.is_empty() {
        p.insert(GEOMETRY_MESH, PropVal::Blob(Arc::clone(&mesh.mesh)));
    }
    if !mesh.deformation.is_empty() {
        p.insert(
            GEOMETRY_DEFORMATION,
            PropVal::Blob(mesh.deformation.as_slice().into()),
        );
    }
    if let Some(extent) = mesh.extent {
        p.insert(GEOMETRY_EXTENT, PropVal::Vector3(extent));
    }
    if !mesh.operands.is_empty()
        && let Ok(bytes) = serde_json::to_vec(&mesh.operands)
    {
        p.insert(GEOMETRY_OPERANDS, PropVal::Blob(bytes.into()));
    }
}

fn has(p: &PropMap, kind: ComponentKind) -> bool {
    matches!(p.get(presence(kind)), Some(PropVal::Bool(true)))
}

fn vec3(p: &PropMap, key: &str) -> Option<Vec3> {
    get_vector3(p, key)
        .map(Vec3::from_array)
        .filter(|v| v.is_finite())
}

fn pose(p: &PropMap, key: &str) -> Option<Pose> {
    get_transform(p, key).map(|(position, rotation)| Pose::from_arrays(position, rotation))
}

pub(crate) fn object_record_from_props(p: &PropMap) -> ObjectRecord {
    // A body's frame is saved as its world frame, a follower's relative to
    // its parent; each reads its own first. A binary file fills the other
    // column's cell with a zero, which must not win. A hand-written file
    // may give either; the arena converts once the tree is in place.
    let body = has(p, ComponentKind::RigidBody);
    let (frame, world) = match (pose(p, WORLD_TRANSFORM), pose(p, LOCAL_TRANSFORM)) {
        (Some(world), _) if body => (world, true),
        (_, Some(local)) => (local, false),
        (Some(world), None) => (world, true),
        (None, None) => (Pose::IDENTITY, false),
    };
    let mut object = ObjectComponent {
        frame,
        placed: true,
        scale: get_f32(p, SCALE)
            .filter(|scale| scale.is_finite() && *scale > 0.0)
            .unwrap_or(1.0),
        ..ObjectComponent::default()
    };
    let mut mesh = None;
    for kind in ComponentKind::ALL {
        if !kind.on_object() || !has(p, kind) {
            continue;
        }
        let builtin = match kind {
            K::Geometry => {
                let defaults = Geometry::default();
                let size = vec3(p, GEOMETRY_SIZE).unwrap_or(defaults.size);
                let source = if p.contains_key(GEOMETRY_MESH) || p.contains_key(GEOMETRY_OPERANDS) {
                    mesh = Some(mesh_record(p));
                    GeometrySource::Primitive(Shape::Block)
                } else if let Some(asset) =
                    get_content(p, GEOMETRY_ASSET).filter(|asset| !asset.is_empty())
                {
                    GeometrySource::Asset(Box::new(MeshAsset {
                        asset,
                        offset: vec3(p, GEOMETRY_MESH_OFFSET).unwrap_or(Vec3::ZERO),
                        scale: vec3(p, GEOMETRY_MESH_SCALE).unwrap_or(Vec3::ONE),
                    }))
                } else {
                    GeometrySource::Primitive(Shape::from_wire_id(
                        get_u32(p, GEOMETRY_SHAPE).unwrap_or(Shape::Block as u32) as u8,
                    ))
                };
                BuiltinComponent::Geometry(Geometry {
                    stamp: 0,
                    size: size.max(Vec3::ZERO),
                    source,
                })
            }
            K::Renderable => {
                let d = Renderable::default();
                let color =
                    get_color(p, RENDER_COLOR).unwrap_or([d.color[0], d.color[1], d.color[2]]);
                BuiltinComponent::Renderable(Renderable {
                    stamp: 0,
                    color: [color[0], color[1], color[2], 1.0],
                    material: get_u32(p, RENDER_MATERIAL).map_or(d.material, |m| m as u8),
                    transparency: get_f32(p, RENDER_TRANSPARENCY)
                        .unwrap_or(d.transparency)
                        .clamp(0.0, 1.0),
                    reflectance: get_f32(p, RENDER_REFLECTANCE)
                        .unwrap_or(d.reflectance)
                        .clamp(0.0, 1.0),
                    cast_shadow: get_bool(p, RENDER_CAST_SHADOW).unwrap_or(d.cast_shadow),
                    lightmap_scale: get_f32(p, RENDER_LIGHTMAP_SCALE)
                        .unwrap_or(d.lightmap_scale)
                        .clamp(0.0, 16.0),
                    visible: get_bool(p, RENDER_VISIBLE).unwrap_or(d.visible),
                    render_layer: get_u32(p, RENDER_LAYER)
                        .map_or(d.render_layer, |layer| layer.min(u32::from(u8::MAX)) as u8),
                    visibility_mask: get_i32(p, RENDER_VISIBILITY_MASK)
                        .map_or(d.visibility_mask, |mask| mask as u32),
                    material_asset: get_string(p, RENDER_MATERIAL_ASSET)
                        .and_then(|text| optional_text(&text)),
                    material_variant: get_string(p, RENDER_MATERIAL_VARIANT)
                        .and_then(|text| optional_text(&text)),
                    hidden_bones: get_string(p, RENDER_HIDDEN_BONES)
                        .and_then(|text| optional_text(&text)),
                    texture: get_content(p, RENDER_TEXTURE).and_then(|text| optional_text(&text)),
                    vertex_color: get_color(p, RENDER_VERTEX_COLOR).unwrap_or(d.vertex_color),
                    surface: get_blob(p, RENDER_SURFACE)
                        .and_then(|json| {
                            serde_json::from_slice::<SurfaceAppearanceComponent>(json).ok()
                        })
                        .map(Box::new),
                })
            }
            K::Collider => {
                let d = Collider::default();
                let size = vec3(p, COLLIDER_SIZE).filter(|size| size.min_element() > 0.0);
                let source = match (size, get_u32(p, COLLIDER_SHAPE)) {
                    (Some(size), shape) => ColliderSource::Primitive {
                        shape: ColliderShape::from_wire_id(shape.unwrap_or(0) as u8),
                        size,
                    },
                    (None, Some(shape)) if !p.contains_key(COLLIDER_SIZE) => {
                        ColliderSource::Primitive {
                            shape: ColliderShape::from_wire_id(shape as u8),
                            size: Vec3::ONE,
                        }
                    }
                    _ => ColliderSource::FromGeometry {
                        fidelity: Fidelity::from_wire_id(
                            get_u32(p, COLLIDER_FIDELITY).unwrap_or(0) as u8,
                        ),
                    },
                };
                BuiltinComponent::Collider(Collider {
                    stamp: 0,
                    enabled: get_bool(p, COLLIDER_ENABLED).unwrap_or(d.enabled),
                    source,
                    sensor: get_bool(p, COLLIDER_SENSOR).unwrap_or(d.sensor),
                    can_query: get_bool(p, COLLIDER_CAN_QUERY).unwrap_or(d.can_query),
                    can_touch: get_bool(p, COLLIDER_CAN_TOUCH).unwrap_or(d.can_touch),
                    massless: get_bool(p, COLLIDER_MASSLESS).unwrap_or(d.massless),
                    material: get_u32(p, COLLIDER_MATERIAL).map_or(d.material, |m| m as u8),
                    custom_physical_properties: get_physical_properties(p, COLLIDER_PHYSICAL)
                        .map(|c| PhysicalProperties::custom(c[0], c[1], c[2], c[3], c[4])),
                    collision_group: get_string(p, COLLIDER_GROUP)
                        .filter(|group| group != "Default")
                        .and_then(|text| optional_text(&text)),
                    surface_velocity: vec3(p, COLLIDER_SURFACE_VELOCITY).unwrap_or(Vec3::ZERO),
                })
            }
            K::RigidBody => {
                let d = RigidBody::default();
                BuiltinComponent::RigidBody(Box::new(RigidBody {
                    stamp: 0,
                    mode: match get_u32(p, BODY_MODE) {
                        Some(1) => BodyMode::Kinematic,
                        _ => BodyMode::Dynamic,
                    },
                    target: match get_u32(p, BODY_TARGET) {
                        Some(1) => KinematicTarget::Parent,
                        Some(2) => KinematicTarget::Rig,
                        _ => KinematicTarget::World,
                    },
                    parent_offset: pose(p, BODY_PARENT_OFFSET).unwrap_or(Pose::IDENTITY),
                    linear_velocity: vec3(p, BODY_LINEAR_VELOCITY).unwrap_or(Vec3::ZERO),
                    angular_velocity: vec3(p, BODY_ANGULAR_VELOCITY).unwrap_or(Vec3::ZERO),
                    gravity_scale: finite_gravity_scale(
                        get_f32(p, BODY_GRAVITY_SCALE).unwrap_or(d.gravity_scale),
                    ),
                    mass: get_f32(p, BODY_MASS).filter(|mass| mass.is_finite() && *mass > 0.0),
                    massless: get_bool(p, BODY_MASSLESS).unwrap_or(d.massless),
                    ..d
                }))
            }
            K::Trigger => BuiltinComponent::Trigger(Trigger {
                stamp: 0,
                enabled: get_bool(p, TRIGGER_ENABLED).unwrap_or(true),
                below: get_bool(p, TRIGGER_BELOW).unwrap_or(false),
            }),
            K::CameraCollision => {
                let d = CameraCollision::default();
                BuiltinComponent::CameraCollision(CameraCollision {
                    stamp: 0,
                    radius: get_f32(p, CAMERA_COLLISION_RADIUS)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.radius),
                    damping: get_f32(p, CAMERA_COLLISION_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::CameraRig => {
                let d = CameraRig::default();
                BuiltinComponent::CameraRig(CameraRig {
                    stamp: 0,
                    enabled: get_bool(p, CAMERA_RIG_ENABLED).unwrap_or(d.enabled),
                    priority: get_i32(p, CAMERA_RIG_PRIORITY).unwrap_or(d.priority),
                    channels: get_i32(p, CAMERA_RIG_CHANNELS).unwrap_or(d.channels),
                    field_of_view: get_f32(p, CAMERA_RIG_FIELDOFVIEW)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.field_of_view),
                    blend_time: get_f32(p, CAMERA_RIG_BLENDTIME)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.blend_time),
                    blend_style: get_u32(p, CAMERA_RIG_BLENDSTYLE)
                        .map_or(d.blend_style, |v| v.min(u32::from(u8::MAX)) as u8),
                    update_always: get_bool(p, CAMERA_RIG_UPDATEALWAYS).unwrap_or(d.update_always),
                })
            }
            K::Follow => {
                let d = Follow::default();
                BuiltinComponent::Follow(Follow {
                    stamp: 0,
                    target: get_ref(p, FOLLOW_TARGET),
                    offset: get_vector3(p, FOLLOW_OFFSET)
                        .map(Vec3::from_array)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.offset),
                    in_target_space: get_bool(p, FOLLOW_INTARGETSPACE).unwrap_or(d.in_target_space),
                    damping: get_f32(p, FOLLOW_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::Orbit => {
                let d = Orbit::default();
                BuiltinComponent::Orbit(Orbit {
                    stamp: 0,
                    target: get_ref(p, ORBIT_TARGET),
                    distance: get_f32(p, ORBIT_DISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.distance),
                    min_distance: get_f32(p, ORBIT_MINDISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.min_distance),
                    max_distance: get_f32(p, ORBIT_MAXDISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.max_distance),
                    yaw: get_f32(p, ORBIT_YAW)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.yaw),
                    pitch: get_f32(p, ORBIT_PITCH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.pitch),
                    height: get_f32(p, ORBIT_HEIGHT)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.height),
                    damping: get_f32(p, ORBIT_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                    zoom_action: get_string(p, ORBIT_ZOOMACTION).unwrap_or(d.zoom_action),
                    first_person_below: get_f32(p, ORBIT_FIRSTPERSONBELOW)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.first_person_below),
                    zoom_damping: get_f32(p, ORBIT_ZOOMDAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.zoom_damping)
                        .max(0.0),
                })
            }
            K::ThirdPerson => {
                let d = ThirdPerson::default();
                BuiltinComponent::ThirdPerson(ThirdPerson {
                    stamp: 0,
                    target: get_ref(p, THIRD_PERSON_TARGET),
                    distance: get_f32(p, THIRD_PERSON_DISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.distance),
                    shoulder_offset: get_vector3(p, THIRD_PERSON_SHOULDEROFFSET)
                        .map(Vec3::from_array)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.shoulder_offset),
                    damping: get_f32(p, THIRD_PERSON_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::FirstPerson => {
                let d = FirstPerson::default();
                BuiltinComponent::FirstPerson(FirstPerson {
                    stamp: 0,
                    target: get_ref(p, FIRST_PERSON_TARGET),
                    height: get_f32(p, FIRST_PERSON_HEIGHT)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.height),
                })
            }
            K::Dolly => {
                let d = Dolly::default();
                BuiltinComponent::Dolly(Dolly {
                    stamp: 0,
                    path: get_ref(p, DOLLY_PATH),
                    position: get_f32(p, DOLLY_POSITION)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.position),
                    track: get_ref(p, DOLLY_TRACK),
                    damping: get_f32(p, DOLLY_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::LookAt => {
                let d = LookAt::default();
                BuiltinComponent::LookAt(LookAt {
                    stamp: 0,
                    target: get_ref(p, LOOK_AT_TARGET),
                    offset: get_vector3(p, LOOK_AT_OFFSET)
                        .map(Vec3::from_array)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.offset),
                    damping: get_f32(p, LOOK_AT_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::Composer => {
                let d = Composer::default();
                BuiltinComponent::Composer(Composer {
                    stamp: 0,
                    target: get_ref(p, COMPOSER_TARGET),
                    offset: get_vector3(p, COMPOSER_OFFSET)
                        .map(Vec3::from_array)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.offset),
                    screen_x: get_f32(p, COMPOSER_SCREENX)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.screen_x),
                    screen_y: get_f32(p, COMPOSER_SCREENY)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.screen_y),
                    dead_zone_width: get_f32(p, COMPOSER_DEADZONEWIDTH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.dead_zone_width),
                    dead_zone_height: get_f32(p, COMPOSER_DEADZONEHEIGHT)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.dead_zone_height),
                    soft_zone_width: get_f32(p, COMPOSER_SOFTZONEWIDTH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.soft_zone_width),
                    soft_zone_height: get_f32(p, COMPOSER_SOFTZONEHEIGHT)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.soft_zone_height),
                    damping: get_f32(p, COMPOSER_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::PanTilt => {
                let d = PanTilt::default();
                BuiltinComponent::PanTilt(PanTilt {
                    stamp: 0,
                    yaw: get_f32(p, PAN_TILT_YAW)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.yaw),
                    pitch: get_f32(p, PAN_TILT_PITCH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.pitch),
                    min_pitch: get_f32(p, PAN_TILT_MINPITCH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.min_pitch),
                    max_pitch: get_f32(p, PAN_TILT_MAXPITCH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.max_pitch),
                    action: get_string(p, PAN_TILT_ACTION).unwrap_or(d.action),
                    sensitivity: get_f32(p, PAN_TILT_SENSITIVITY)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.sensitivity),
                })
            }
            K::Confiner => {
                let d = Confiner::default();
                BuiltinComponent::Confiner(Confiner {
                    stamp: 0,
                    bounds: get_ref(p, CONFINER_BOUNDS),
                    padding: get_f32(p, CONFINER_PADDING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.padding),
                })
            }
            K::CameraNoise => {
                let d = CameraNoise::default();
                BuiltinComponent::CameraNoise(CameraNoise {
                    stamp: 0,
                    amplitude: get_f32(p, CAMERA_NOISE_AMPLITUDE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.amplitude),
                    position_amplitude: get_f32(p, CAMERA_NOISE_POSITIONAMPLITUDE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.position_amplitude),
                    frequency: get_f32(p, CAMERA_NOISE_FREQUENCY)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.frequency),
                })
            }
            K::ImpulseSource => {
                let d = ImpulseSource::default();
                BuiltinComponent::ImpulseSource(ImpulseSource {
                    stamp: 0,
                    shape: get_u32(p, IMPULSE_SOURCE_SHAPE)
                        .map_or(d.shape, |v| v.min(u32::from(u8::MAX)) as u8),
                    strength: get_f32(p, IMPULSE_SOURCE_STRENGTH)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.strength),
                    duration: get_f32(p, IMPULSE_SOURCE_DURATION)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.duration),
                    radius: get_f32(p, IMPULSE_SOURCE_RADIUS)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.radius),
                    propagation_speed: get_f32(p, IMPULSE_SOURCE_PROPAGATIONSPEED)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.propagation_speed),
                    channels: get_i32(p, IMPULSE_SOURCE_CHANNELS).unwrap_or(d.channels),
                })
            }
            K::ImpulseListener => {
                let d = ImpulseListener::default();
                BuiltinComponent::ImpulseListener(ImpulseListener {
                    stamp: 0,
                    channels: get_i32(p, IMPULSE_LISTENER_CHANNELS).unwrap_or(d.channels),
                    gain: get_f32(p, IMPULSE_LISTENER_GAIN)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.gain),
                })
            }
            K::Curve => {
                let d = Curve::default();
                let points = match get_blob(p, CURVE_POINTS) {
                    Some(json) => {
                        serde_json::from_slice::<Vec<asterune_geometry::CurvePoint>>(json)
                            .unwrap_or_default()
                    }
                    None => d.shape().points.clone(),
                };
                BuiltinComponent::Curve(Curve::of(asterune_geometry::Curve::new(
                    get_u32(p, CURVE_TYPE).map_or(d.shape().kind, curve_type_of),
                    get_bool(p, CURVE_CLOSED).unwrap_or(d.shape().closed),
                    points,
                )))
            }
            K::CurveTerrain => {
                let d = CurveTerrain::default();
                let share = |name, fallback: f32| {
                    get_f32(p, name)
                        .filter(|v| v.is_finite())
                        .map_or(fallback, |v| v.clamp(0.0, 1.0))
                };
                let positive = |name, fallback: f32| {
                    get_f32(p, name)
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .map_or(fallback, |v| v.min(CurveTerrain::WIDEST))
                };
                BuiltinComponent::CurveTerrain(CurveTerrain {
                    stamp: 0,
                    enabled: get_bool(p, CURVE_TERRAIN_ENABLED).unwrap_or(d.enabled),
                    curve: get_ref(p, CURVE_TERRAIN_CURVE),
                    mode: get_u32(p, CURVE_TERRAIN_MODE).map_or(d.mode, |v| v.min(4) as u8),
                    width: positive(CURVE_TERRAIN_WIDTH, d.width),
                    depth: positive(CURVE_TERRAIN_DEPTH, d.depth),
                    material: get_u32(p, CURVE_TERRAIN_MATERIAL)
                        .filter(|v| (*v as usize) < crate::enums::MATERIALS.len())
                        .map_or(d.material, |v| v as u8),
                    layer: get_string(p, CURVE_TERRAIN_LAYER).unwrap_or(d.layer),
                    shoulder: get_f32(p, CURVE_TERRAIN_SHOULDER)
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .map_or(d.shoulder, |v| v.min(CurveTerrain::WIDEST)),
                    softness: share(CURVE_TERRAIN_SOFTNESS, d.softness),
                    breakup: share(CURVE_TERRAIN_BREAKUP, d.breakup),
                    order: get_i32(p, CURVE_TERRAIN_ORDER).unwrap_or(d.order),
                })
            }
            K::TerrainStamp => {
                let d = TerrainStamp::default();
                BuiltinComponent::TerrainStamp(TerrainStamp {
                    stamp: 0,
                    enabled: get_bool(p, TERRAIN_STAMP_ENABLED).unwrap_or(d.enabled),
                    shape: get_u32(p, TERRAIN_STAMP_SHAPE).map_or(d.shape, |v| v.min(5) as u8),
                    image: get_content(p, TERRAIN_STAMP_IMAGE).unwrap_or(d.image),
                    size: vec3(p, TERRAIN_STAMP_SIZE)
                        .filter(|size| size.is_finite() && size.cmpgt(Vec3::ZERO).all())
                        .map_or(d.size, |size| size.min(Vec3::splat(TerrainStamp::WIDEST))),
                    seed: get_i32(p, TERRAIN_STAMP_SEED).map_or(d.seed, |v| v as u32),
                    mode: get_u32(p, TERRAIN_STAMP_MODE).map_or(d.mode, |v| v.min(3) as u8),
                    falloff: get_f32(p, TERRAIN_STAMP_FALLOFF)
                        .filter(|v| v.is_finite())
                        .map_or(d.falloff, |v| v.clamp(0.0, 1.0)),
                    material: get_u32(p, TERRAIN_STAMP_MATERIAL)
                        .filter(|v| (*v as usize) < crate::enums::MATERIALS.len())
                        .map_or(d.material, |v| v as u8),
                    layer: get_string(p, TERRAIN_STAMP_LAYER).unwrap_or(d.layer),
                    bare_slope: get_f32(p, TERRAIN_STAMP_BARE_SLOPE)
                        .filter(|v| v.is_finite())
                        .map_or(d.bare_slope, |v| v.clamp(0.0, 90.0)),
                    order: get_i32(p, TERRAIN_STAMP_ORDER).unwrap_or(d.order),
                })
            }
            K::Water => {
                let d = Water::default();
                let look = d.look;
                let within = |name, least: f32, most: f32, fallback: f32| {
                    get_f32(p, name)
                        .filter(|v| v.is_finite())
                        .map_or(fallback, |v| v.clamp(least, most))
                };
                BuiltinComponent::Water(Water {
                    stamp: 0,
                    enabled: get_bool(p, WATER_ENABLED).unwrap_or(d.enabled),
                    form: get_u32(p, WATER_FORM).map_or(d.form, WaterForm::from_token),
                    curve: get_ref(p, WATER_CURVE),
                    width: within(WATER_WIDTH, 0.5, 400.0, d.width),
                    depth: within(WATER_DEPTH, 0.0, 50.0, d.depth),
                    bank: within(WATER_BANK, 0.0, 100.0, d.bank),
                    bed: get_u32(p, WATER_BED_MATERIAL)
                        .filter(|v| (*v as usize) < crate::enums::MATERIALS.len())
                        .map_or(d.bed, |v| v as u8),
                    bed_layer: get_string(p, WATER_BED_LAYER).unwrap_or(d.bed_layer),
                    speed: within(WATER_SPEED, 0.05, 12.0, d.speed),
                    reach: within(WATER_REACH, 1.0, 2000.0, d.reach),
                    live: get_bool(p, WATER_LIVE).unwrap_or(d.live),
                    sound_volume: within(WATER_SOUND_VOLUME, 0.0, 4.0, d.sound_volume),
                    look: asterune_game_protocol::WaterLook {
                        color: get_color(p, WATER_COLOR).unwrap_or(look.color),
                        transparency: within(WATER_TRANSPARENCY, 0.0, 1.0, look.transparency),
                        wave_size: within(WATER_WAVE_SIZE, 0.0, 0.5, look.wave_size),
                        wave_speed: within(WATER_WAVE_SPEED, 0.0, 25.0, look.wave_speed),
                        wave_length: within(WATER_WAVE_LENGTH, 0.0, 500.0, look.wave_length),
                        wave_direction: get_vector3(p, WATER_WAVE_DIRECTION)
                            .filter(|way| way.iter().all(|v| v.is_finite()))
                            .unwrap_or(look.wave_direction),
                        wave_spread: within(WATER_WAVE_SPREAD, 0.0, 1.0, look.wave_spread),
                        choppiness: within(WATER_CHOPPINESS, 0.0, 2.0, look.choppiness),
                        ripples: within(WATER_RIPPLES, 0.0, 4.0, look.ripples),
                        reflectance: within(WATER_REFLECTANCE, 0.0, 1.0, look.reflectance),
                        roughness: within(WATER_ROUGHNESS, 0.0, 1.0, look.roughness),
                        refraction: within(WATER_REFRACTION, 0.0, 4.0, look.refraction),
                        caustics: within(WATER_CAUSTICS, 0.0, 4.0, look.caustics),
                        scattering: within(WATER_SCATTERING, 0.0, 4.0, look.scattering),
                        scatter_color: get_color(p, WATER_SCATTER_COLOR)
                            .unwrap_or(look.scatter_color),
                        foam: within(WATER_FOAM, 0.0, 4.0, look.foam),
                        shore_foam: within(WATER_SHORE_FOAM, 0.0, 4.0, look.shore_foam),
                        foam_color: get_color(p, WATER_FOAM_COLOR).unwrap_or(look.foam_color),
                    },
                })
            }
            K::CurveScatter => {
                let d = CurveScatter::default();
                let finite = |name, fallback: f32| {
                    get_f32(p, name)
                        .filter(|v| v.is_finite())
                        .unwrap_or(fallback)
                };
                BuiltinComponent::CurveScatter(CurveScatter {
                    stamp: 0,
                    curve: get_ref(p, CURVE_SCATTER_CURVE),
                    template: get_ref(p, CURVE_SCATTER_TEMPLATE),
                    spacing: finite(CURVE_SCATTER_SPACING, d.spacing).max(0.1),
                    jitter: finite(CURVE_SCATTER_JITTER, d.jitter).clamp(0.0, 1.0),
                    spread: finite(CURVE_SCATTER_SPREAD, d.spread).max(0.0),
                    align: get_bool(p, CURVE_SCATTER_ALIGN).unwrap_or(d.align),
                    turn: finite(CURVE_SCATTER_TURN, d.turn),
                    seed: get_i32(p, CURVE_SCATTER_SEED).map_or(d.seed, |v| v as u32),
                    stretch: get_bool(p, CURVE_SCATTER_STRETCH).unwrap_or(d.stretch),
                    offset: get_vector3(p, CURVE_SCATTER_OFFSET)
                        .map(Vec3::from_array)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.offset),
                    built: 0,
                    cloned: 0,
                })
            }
            K::CurveMesh => {
                let d = CurveMesh::default();
                let positive = |name, fallback: f32| {
                    get_f32(p, name)
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(fallback)
                };
                BuiltinComponent::CurveMesh(CurveMesh {
                    stamp: 0,
                    curve: get_ref(p, CURVE_MESH_CURVE),
                    profile: get_u32(p, CURVE_MESH_PROFILE).map_or(d.profile, |v| v.min(4) as u8),
                    width: positive(CURVE_MESH_WIDTH, d.width),
                    height: positive(CURVE_MESH_HEIGHT, d.height),
                    sides: get_i32(p, CURVE_MESH_SIDES).map_or(d.sides, |v| v.clamp(3, 64) as u32),
                    spacing: positive(CURVE_MESH_SPACING, d.spacing),
                    texture_length: positive(CURVE_MESH_TEXTURE_LENGTH, d.texture_length),
                    built: 0,
                })
            }
            K::Destructible => {
                let d = Destructible::default();
                let positive = |key, fallback: f32| {
                    get_f32(p, key)
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .unwrap_or(fallback)
                };
                BuiltinComponent::Destructible(Destructible {
                    stamp: 0,
                    pattern: get_u32(p, DESTRUCTIBLE_PATTERN).map_or(d.pattern, |v| v.min(3) as u8),
                    pieces: get_i32(p, DESTRUCTIBLE_PIECES).map_or(d.pieces, |v| {
                        v.clamp(2, Destructible::MAX_PIECES as i32) as u32
                    }),
                    seed: get_i32(p, DESTRUCTIBLE_SEED).map_or(d.seed, |v| v as u32),
                    inside_color: get_color(p, DESTRUCTIBLE_INSIDE_COLOR).unwrap_or(d.inside_color),
                    inside_material: get_u32(p, DESTRUCTIBLE_INSIDE_MATERIAL)
                        .map_or(d.inside_material, |m| m as u8),
                    inside_texture: get_content(p, DESTRUCTIBLE_INSIDE_TEXTURE)
                        .and_then(|text| optional_text(&text)),
                    strength: positive(DESTRUCTIBLE_STRENGTH, d.strength),
                    damage_radius: positive(DESTRUCTIBLE_DAMAGE_RADIUS, d.damage_radius),
                    break_on_impact: get_bool(p, DESTRUCTIBLE_BREAK_ON_IMPACT)
                        .unwrap_or(d.break_on_impact),
                    collapse: get_bool(p, DESTRUCTIBLE_COLLAPSE).unwrap_or(d.collapse),
                    debris_lifetime: positive(DESTRUCTIBLE_DEBRIS_LIFETIME, d.debris_lifetime),
                    max_debris: get_i32(p, DESTRUCTIBLE_MAX_DEBRIS)
                        .map_or(d.max_debris, |v| v.max(0) as u32),
                })
            }
            K::FarLook => {
                let map = |key| get_content(p, key).and_then(|text| optional_text(&text));
                BuiltinComponent::FarLook(FarLook {
                    stamp: 0,
                    from_level: get_i32(p, FAR_LOOK_FROM_LEVEL)
                        .map_or(FarLook::default().from_level, |v| v.clamp(1, 8) as u8),
                    color_map: map(FAR_LOOK_COLOR_MAP),
                    normal_map: map(FAR_LOOK_NORMAL_MAP),
                    roughness_map: map(FAR_LOOK_ROUGHNESS_MAP),
                    metalness_map: map(FAR_LOOK_METALNESS_MAP),
                    occlusion_map: map(FAR_LOOK_OCCLUSION_MAP),
                    emissive_mask: map(FAR_LOOK_EMISSIVE_MASK),
                })
            }
            K::FollowCurve => {
                let d = FollowCurve::default();
                BuiltinComponent::FollowCurve(FollowCurve {
                    stamp: 0,
                    curve: get_ref(p, FOLLOW_CURVE_CURVE),
                    speed: get_f32(p, FOLLOW_CURVE_SPEED)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.speed),
                    distance: get_f32(p, FOLLOW_CURVE_DISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.distance),
                    end: get_u32(p, FOLLOW_CURVE_END).map_or(d.end, |v| v.min(2) as u8),
                    align: get_bool(p, FOLLOW_CURVE_ALIGN).unwrap_or(d.align),
                    playing: get_bool(p, FOLLOW_CURVE_PLAYING).unwrap_or(d.playing),
                    offset: get_vector3(p, FOLLOW_CURVE_OFFSET)
                        .map(Vec3::from_array)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.offset),
                    reversed: false,
                })
            }
            K::TrackedPose => {
                let d = TrackedPose::default();
                BuiltinComponent::TrackedPose(TrackedPose {
                    stamp: 0,
                    source: get_u32(p, TRACKED_POSE_SOURCE).map_or(d.source, |v| v.min(2) as u8),
                })
            }
            K::TargetGroup => {
                let d = TargetGroup::default();
                BuiltinComponent::TargetGroup(TargetGroup {
                    stamp: 0,
                    tag: get_string(p, TARGET_GROUP_TAG).unwrap_or(d.tag),
                    padding: get_f32(p, TARGET_GROUP_PADDING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.padding),
                })
            }
            K::GroupComposer => {
                let d = GroupComposer::default();
                BuiltinComponent::GroupComposer(GroupComposer {
                    stamp: 0,
                    target: get_ref(p, GROUP_COMPOSER_TARGET),
                    framing: get_f32(p, GROUP_COMPOSER_FRAMING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.framing),
                    adjust_field_of_view: get_bool(p, GROUP_COMPOSER_ADJUSTFIELDOFVIEW)
                        .unwrap_or(d.adjust_field_of_view),
                    min_field_of_view: get_f32(p, GROUP_COMPOSER_MINFIELDOFVIEW)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.min_field_of_view),
                    max_field_of_view: get_f32(p, GROUP_COMPOSER_MAXFIELDOFVIEW)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.max_field_of_view),
                    min_distance: get_f32(p, GROUP_COMPOSER_MINDISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.min_distance),
                    max_distance: get_f32(p, GROUP_COMPOSER_MAXDISTANCE)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.max_distance),
                    damping: get_f32(p, GROUP_COMPOSER_DAMPING)
                        .filter(|v| v.is_finite())
                        .unwrap_or(d.damping),
                })
            }
            K::StateDrivenRig => BuiltinComponent::StateDrivenRig(StateDrivenRig {
                stamp: 0,
                target: get_ref(p, STATE_DRIVEN_RIG_TARGET),
            }),
            K::Climbable => BuiltinComponent::Climbable(Climbable::default()),
            K::WalkMode => {
                let d = WalkMode::default();
                BuiltinComponent::WalkMode(WalkMode {
                    stamp: 0,
                    walk_speed: get_f32(p, WALK_MODE_WALKSPEED).unwrap_or(d.walk_speed),
                    acceleration: get_f32(p, WALK_MODE_ACCELERATION).unwrap_or(d.acceleration),
                    deceleration: get_f32(p, WALK_MODE_DECELERATION).unwrap_or(d.deceleration),
                    responsiveness: get_f32(p, WALK_MODE_RESPONSIVENESS)
                        .unwrap_or(d.responsiveness),
                    step_height: get_f32(p, WALK_MODE_STEPHEIGHT).unwrap_or(d.step_height),
                    max_slope_angle: get_f32(p, WALK_MODE_MAXSLOPEANGLE)
                        .unwrap_or(d.max_slope_angle),
                    floor_snap: get_f32(p, WALK_MODE_FLOORSNAPDISTANCE).unwrap_or(d.floor_snap),
                    coyote_time: get_f32(p, WALK_MODE_COYOTETIME).unwrap_or(d.coyote_time),
                    auto_jump: get_bool(p, WALK_MODE_AUTOJUMP).unwrap_or(d.auto_jump),
                    root_motion: get_bool(p, WALK_MODE_ROOTMOTION).unwrap_or(d.root_motion),
                })
            }
            K::FallMode => {
                let d = FallMode::default();
                BuiltinComponent::FallMode(FallMode {
                    stamp: 0,
                    jump_height: get_f32(p, FALL_MODE_JUMPHEIGHT).unwrap_or(d.jump_height),
                    air_acceleration: get_f32(p, FALL_MODE_AIRACCELERATION)
                        .unwrap_or(d.air_acceleration),
                    air_jumps: get_u32(p, FALL_MODE_AIRJUMPS).unwrap_or(d.air_jumps),
                    jump_buffer: get_f32(p, FALL_MODE_JUMPBUFFERTIME).unwrap_or(d.jump_buffer),
                    gravity_scale: get_f32(p, FALL_MODE_GRAVITYSCALE).unwrap_or(d.gravity_scale),
                })
            }
            K::SwimMode => {
                let d = SwimMode::default();
                BuiltinComponent::SwimMode(SwimMode {
                    stamp: 0,
                    speed: get_f32(p, SWIM_MODE_SPEED).unwrap_or(d.speed),
                    acceleration: get_f32(p, SWIM_MODE_ACCELERATION).unwrap_or(d.acceleration),
                    vertical_acceleration: get_f32(p, SWIM_MODE_VERTICALACCELERATION)
                        .unwrap_or(d.vertical_acceleration),
                    responsiveness: get_f32(p, SWIM_MODE_RESPONSIVENESS)
                        .unwrap_or(d.responsiveness),
                    depth: get_f32(p, SWIM_MODE_DEPTH).unwrap_or(d.depth),
                })
            }
            K::ClimbMode => {
                let d = ClimbMode::default();
                BuiltinComponent::ClimbMode(ClimbMode {
                    stamp: 0,
                    speed: get_f32(p, CLIMB_MODE_SPEED).unwrap_or(d.speed),
                    reach: get_f32(p, CLIMB_MODE_REACH).unwrap_or(d.reach),
                    engage: get_f32(p, CLIMB_MODE_ENGAGE).unwrap_or(d.engage),
                })
            }
            K::FlyMode => {
                let d = FlyMode::default();
                BuiltinComponent::FlyMode(FlyMode {
                    stamp: 0,
                    active: get_bool(p, FLY_MODE_ACTIVE).unwrap_or(d.active),
                    speed: get_f32(p, FLY_MODE_SPEED).unwrap_or(d.speed),
                    acceleration: get_f32(p, FLY_MODE_ACCELERATION).unwrap_or(d.acceleration),
                })
            }
            K::Controllable => BuiltinComponent::Controllable(Controllable {
                stamp: 0,
                contexts: get_string(p, CONTROLLABLE_CONTEXTS)
                    .map(|text| {
                        text.split(',')
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            K::LodGroup => BuiltinComponent::LodGroup(LodGroup {
                stamp: 0,
                mode: get_u32(p, LOD_MODE).unwrap_or(0).min(u32::from(u8::MAX)) as u8,
                visibility_range: get_f32(p, LOD_RANGE)
                    .filter(|range| range.is_finite())
                    .unwrap_or(0.0)
                    .max(0.0),
            }),
            K::NavArea => {
                let d = NavArea::default();
                BuiltinComponent::NavArea(NavArea {
                    stamp: 0,
                    label: get_string(p, NAV_AREA_LABEL).unwrap_or(d.label),
                    pass_through: get_bool(p, NAV_AREA_PASSTHROUGH).unwrap_or(d.pass_through),
                })
            }
            K::Clickable => {
                let d = Clickable::default();
                BuiltinComponent::Clickable(Clickable {
                    stamp: 0,
                    max_activation_distance: get_f32(p, CLICKABLE_MAXACTIVATIONDISTANCE)
                        .map(|m| m.max(0.0))
                        .unwrap_or(d.max_activation_distance),
                })
            }
            K::ParticleAttractor => {
                let d = ParticleAttractor::default();
                BuiltinComponent::ParticleAttractor(ParticleAttractor {
                    stamp: 0,
                    enabled: get_bool(p, PARTICLE_ATTRACTOR_ENABLED).unwrap_or(d.enabled),
                    strength: get_f32(p, PARTICLE_ATTRACTOR_STRENGTH).unwrap_or(d.strength),
                    shape: get_u32(p, PARTICLE_ATTRACTOR_SHAPE).map_or(d.shape, |v| v.min(1) as u8),
                    radius: get_f32(p, PARTICLE_ATTRACTOR_RADIUS).map_or(d.radius, |v| v.max(0.0)),
                    attenuation: get_f32(p, PARTICLE_ATTRACTOR_ATTENUATION)
                        .map_or(d.attenuation, |v| v.max(0.0)),
                    directionality: get_f32(p, PARTICLE_ATTRACTOR_DIRECTIONALITY)
                        .map_or(d.directionality, |v| v.clamp(0.0, 1.0)),
                })
            }
            K::EntitySpawner => {
                let d = EntitySpawner::default();
                BuiltinComponent::EntitySpawner(EntitySpawner {
                    stamp: 0,
                    enabled: get_bool(p, ENTITY_SPAWNER_ENABLED).unwrap_or(d.enabled),
                    count: get_i32(p, ENTITY_SPAWNER_COUNT).map_or(d.count, |v| {
                        v.clamp(0, EntitySpawner::MAX_COUNT as i32) as u32
                    }),
                    shape: get_u32(p, ENTITY_SPAWNER_SHAPE)
                        .map_or(d.shape, |v| Shape::from_wire_id(v.min(255) as u8) as u8),
                    color: get_color(p, ENTITY_SPAWNER_COLOR).unwrap_or(d.color),
                    entity_size: get_vector3(p, ENTITY_SPAWNER_ENTITYSIZE)
                        .map_or(d.entity_size, |v| {
                            Vec3::from_array(v).max(Vec3::splat(0.001))
                        }),
                    speed: get_f32(p, ENTITY_SPAWNER_SPEED).map_or(d.speed, |v| v.max(0.0)),
                    spin: get_f32(p, ENTITY_SPAWNER_SPIN).map_or(d.spin, |v| v.max(0.0)),
                    lifetime: get_f32(p, ENTITY_SPAWNER_LIFETIME)
                        .map_or(d.lifetime, |v| v.max(0.0)),
                    gravity_scale: get_f32(p, ENTITY_SPAWNER_GRAVITYSCALE)
                        .unwrap_or(d.gravity_scale),
                })
            }
            K::FogVolume => {
                let d = FogVolume::default();
                BuiltinComponent::FogVolume(FogVolume {
                    stamp: 0,
                    enabled: get_bool(p, FOG_VOLUME_ENABLED).unwrap_or(d.enabled),
                    shape: get_u32(p, FOG_VOLUME_SHAPE).map_or(d.shape, |v| v.min(2) as u8),
                    density: get_f32(p, FOG_VOLUME_DENSITY).map_or(d.density, |v| v.max(0.0)),
                    albedo: get_color(p, FOG_VOLUME_ALBEDO).unwrap_or(d.albedo),
                    emission: get_color(p, FOG_VOLUME_EMISSION).unwrap_or(d.emission),
                    emission_brightness: get_f32(p, FOG_VOLUME_EMISSIONBRIGHTNESS)
                        .map_or(d.emission_brightness, |v| v.max(0.0)),
                    height_falloff: get_f32(p, FOG_VOLUME_HEIGHTFALLOFF)
                        .map_or(d.height_falloff, |v| v.max(0.0)),
                    edge_fade: get_f32(p, FOG_VOLUME_EDGEFADE)
                        .map_or(d.edge_fade, |v| v.clamp(0.0, 1.0)),
                    anisotropy: get_f32(p, FOG_VOLUME_ANISOTROPY)
                        .map_or(d.anisotropy, |v| v.clamp(-0.9, 0.9)),
                    noise: get_f32(p, FOG_VOLUME_NOISE).map_or(d.noise, |v| v.clamp(0.0, 1.0)),
                    noise_scale: get_f32(p, FOG_VOLUME_NOISESCALE)
                        .map_or(d.noise_scale, |v| v.max(0.01)),
                    noise_velocity: get_vector3(p, FOG_VOLUME_NOISEVELOCITY)
                        .unwrap_or(d.noise_velocity),
                    density_texture: get_content(p, FOG_VOLUME_DENSITYTEXTURE)
                        .unwrap_or(d.density_texture),
                })
            }
            K::ReflectionProbe => {
                let d = ReflectionProbe::default();
                BuiltinComponent::ReflectionProbe(ReflectionProbe {
                    stamp: 0,
                    enabled: get_bool(p, REFLECTION_PROBE_ENABLED).unwrap_or(d.enabled),
                    intensity: get_f32(p, REFLECTION_PROBE_INTENSITY)
                        .map_or(d.intensity, |v| v.clamp(0.0, 16.0)),
                    blend_distance: get_f32(p, REFLECTION_PROBE_BLENDDISTANCE)
                        .map_or(d.blend_distance, |v| v.max(0.0)),
                    parallax_correction: get_bool(p, REFLECTION_PROBE_PARALLAXCORRECTION)
                        .unwrap_or(d.parallax_correction),
                    update_mode: get_u32(p, REFLECTION_PROBE_UPDATEMODE)
                        .map_or(d.update_mode, |v| v.min(3) as u8),
                    projection_size: get_vector3(p, REFLECTION_PROBE_PROJECTIONSIZE)
                        .map_or(d.projection_size, |v| v.map(|axis| axis.max(0.0))),
                    projection_offset: get_vector3(p, REFLECTION_PROBE_PROJECTIONOFFSET)
                        .unwrap_or(d.projection_offset),
                    priority: get_i32(p, REFLECTION_PROBE_PRIORITY)
                        .map_or(d.priority, |v| v.clamp(-1_000_000, 1_000_000)),
                    baked_lighting: get_content(p, REFLECTION_PROBE_BAKEDLIGHTING)
                        .unwrap_or(d.baked_lighting),
                    bake_request: get_i32(p, REFLECTION_PROBE_BAKE_REQUEST).unwrap_or(0) as u32,
                    bake_state: 0,
                })
            }
            K::LightProbeVolume => {
                let d = LightProbeVolume::default();
                BuiltinComponent::LightProbeVolume(LightProbeVolume {
                    stamp: 0,
                    enabled: get_bool(p, LIGHT_PROBE_VOLUME_ENABLED).unwrap_or(d.enabled),
                    intensity: get_f32(p, LIGHT_PROBE_VOLUME_INTENSITY)
                        .map_or(d.intensity, |v| v.clamp(0.0, 16.0)),
                    probe_spacing: get_f32(p, LIGHT_PROBE_VOLUME_PROBESPACING)
                        .map_or(d.probe_spacing, |v| v.max(0.125)),
                    bounces: get_i32(p, LIGHT_PROBE_VOLUME_BOUNCES)
                        .map_or(d.bounces, |v| v.clamp(1, 4) as u8),
                    blend_distance: get_f32(p, LIGHT_PROBE_VOLUME_BLENDDISTANCE)
                        .map_or(d.blend_distance, |v| v.max(0.0)),
                    sky_occlusion: get_bool(p, LIGHT_PROBE_VOLUME_SKYOCCLUSION)
                        .unwrap_or(d.sky_occlusion),
                    normal_bias: get_f32(p, LIGHT_PROBE_VOLUME_NORMALBIAS)
                        .map_or(d.normal_bias, |v| v.clamp(0.0, 2.0)),
                    view_bias: get_f32(p, LIGHT_PROBE_VOLUME_VIEWBIAS)
                        .map_or(d.view_bias, |v| v.clamp(0.0, 2.0)),
                    priority: get_i32(p, LIGHT_PROBE_VOLUME_PRIORITY)
                        .map_or(d.priority, |v| v.clamp(-1_000_000, 1_000_000)),
                    baked_lighting: get_content(p, LIGHT_PROBE_VOLUME_BAKEDLIGHTING)
                        .unwrap_or(d.baked_lighting),
                    bake_request: get_i32(p, LIGHT_PROBE_VOLUME_BAKE_REQUEST).unwrap_or(0) as u32,
                    bake_state: 0,
                })
            }
            K::DecalProjector => {
                let d = DecalProjector::default();
                BuiltinComponent::DecalProjector(DecalProjector {
                    stamp: 0,
                    enabled: get_bool(p, DECAL_PROJECTOR_ENABLED).unwrap_or(d.enabled),
                    texture: get_content(p, DECAL_PROJECTOR_TEXTURE).unwrap_or(d.texture),
                    normal_map: get_content(p, DECAL_PROJECTOR_NORMALMAP).unwrap_or(d.normal_map),
                    surface_map: get_content(p, DECAL_PROJECTOR_SURFACEMAP)
                        .unwrap_or(d.surface_map),
                    color: get_color(p, DECAL_PROJECTOR_COLOR).unwrap_or(d.color),
                    transparency: get_f32(p, DECAL_PROJECTOR_TRANSPARENCY)
                        .map_or(d.transparency, |v| v.clamp(0.0, 1.0)),
                    angle_fade: get_f32(p, DECAL_PROJECTOR_ANGLEFADE)
                        .map_or(d.angle_fade, |v| v.clamp(0.0, 1.0)),
                    sort_order: get_i32(p, DECAL_PROJECTOR_SORTORDER).unwrap_or(d.sort_order),
                })
            }
            K::Volume => {
                let d = Volume::default();
                BuiltinComponent::Volume(Volume {
                    stamp: 0,
                    enabled: get_bool(p, VOLUME_ENABLED).unwrap_or(d.enabled),
                    global: get_bool(p, VOLUME_GLOBAL).unwrap_or(d.global),
                    shape: get_u32(p, VOLUME_SHAPE).map_or(d.shape, |v| v.min(1) as u8),
                    priority: get_i32(p, VOLUME_PRIORITY)
                        .map_or(d.priority, |v| v.clamp(-1_000_000, 1_000_000)),
                    blend_distance: get_f32(p, VOLUME_BLENDDISTANCE)
                        .map_or(d.blend_distance, |v| v.max(0.0)),
                    weight: get_f32(p, VOLUME_WEIGHT).map_or(d.weight, |v| v.clamp(0.0, 1.0)),
                    reverb: get_u32(p, VOLUME_REVERB).map_or(d.reverb, |v| v.min(23) as u8),
                })
            }
            K::ProximityPrompt => {
                let d = ProximityPrompt::default();
                BuiltinComponent::ProximityPrompt(ProximityPrompt {
                    stamp: 0,
                    enabled: get_bool(p, PROXIMITY_PROMPT_ENABLED).unwrap_or(d.enabled),
                    action_text: get_string(p, PROXIMITY_PROMPT_ACTIONTEXT)
                        .unwrap_or(d.action_text),
                    object_text: get_string(p, PROXIMITY_PROMPT_OBJECTTEXT)
                        .unwrap_or(d.object_text),
                    hold_duration: get_f32(p, PROXIMITY_PROMPT_HOLDDURATION)
                        .map_or(d.hold_duration, |v| v.max(0.0)),
                    max_activation_distance: get_f32(p, PROXIMITY_PROMPT_MAXACTIVATIONDISTANCE)
                        .map_or(d.max_activation_distance, |v| v.max(0.0)),
                    requires_line_of_sight: get_bool(p, PROXIMITY_PROMPT_REQUIRESLINEOFSIGHT)
                        .unwrap_or(d.requires_line_of_sight),
                    clickable_prompt: get_bool(p, PROXIMITY_PROMPT_CLICKABLEPROMPT)
                        .unwrap_or(d.clickable_prompt),
                    keyboard_key_code: get_u32(p, PROXIMITY_PROMPT_KEYBOARDKEYCODE)
                        .unwrap_or(d.keyboard_key_code),
                    gamepad_key_code: get_u32(p, PROXIMITY_PROMPT_GAMEPADKEYCODE)
                        .unwrap_or(d.gamepad_key_code),
                    exclusivity: get_u32(p, PROXIMITY_PROMPT_EXCLUSIVITY)
                        .map_or(d.exclusivity, |v| v.min(2) as u8),
                    style: get_u32(p, PROXIMITY_PROMPT_STYLE).map_or(d.style, |v| v.min(1) as u8),
                    ui_offset: get_vector2(p, PROXIMITY_PROMPT_UIOFFSET).unwrap_or(d.ui_offset),
                })
            }
            K::GravityField => {
                let d = GravityField::default();
                BuiltinComponent::GravityField(GravityField {
                    stamp: 0,
                    enabled: get_bool(p, GRAVITY_FIELD_ENABLED).unwrap_or(d.enabled),
                    shape: get_u32(p, GRAVITY_FIELD_SHAPE)
                        .map(|v| v.min(1) as u8)
                        .unwrap_or(d.shape),
                    strength: get_f32(p, GRAVITY_FIELD_STRENGTH)
                        .filter(|v| v.is_finite())
                        .map(|v| v.clamp(-1.0e4, 1.0e4))
                        .unwrap_or(d.strength),
                    radius: get_f32(p, GRAVITY_FIELD_RADIUS)
                        .filter(|v| v.is_finite())
                        .map(|v| v.clamp(0.0, 2.8e5))
                        .unwrap_or(d.radius),
                    direction: get_vector3(p, GRAVITY_FIELD_DIRECTION)
                        .filter(|v| {
                            v.iter().all(|c| c.is_finite())
                                && v.iter().map(|c| c * c).sum::<f32>() > 1e-8
                        })
                        .unwrap_or(d.direction),
                    falloff: get_u32(p, GRAVITY_FIELD_FALLOFF)
                        .map(|v| v.min(2) as u8)
                        .unwrap_or(d.falloff),
                    priority: get_i32(p, GRAVITY_FIELD_PRIORITY)
                        .map(|v| v.clamp(-1_000_000, 1_000_000))
                        .unwrap_or(d.priority),
                    additive: get_bool(p, GRAVITY_FIELD_ADDITIVE).unwrap_or(d.additive),
                })
            }
            K::Highlight => {
                let d = Highlight::default();
                BuiltinComponent::Highlight(Highlight {
                    stamp: 0,
                    enabled: get_bool(p, HIGHLIGHT_ENABLED).unwrap_or(d.enabled),
                    shape: get_u32(p, HIGHLIGHT_SHAPE)
                        .map(|v| v.min(1) as u8)
                        .unwrap_or(d.shape),
                    color: get_color(p, HIGHLIGHT_COLOR).unwrap_or(d.color),
                    transparency: get_f32(p, HIGHLIGHT_TRANSPARENCY)
                        .map(|v| v.clamp(0.0, 1.0))
                        .unwrap_or(d.transparency),
                    line_thickness: get_f32(p, HIGHLIGHT_LINETHICKNESS)
                        .map(|v| v.max(0.0))
                        .unwrap_or(d.line_thickness),
                    fill_color: get_color(p, HIGHLIGHT_FILLCOLOR).unwrap_or(d.fill_color),
                    fill_transparency: get_f32(p, HIGHLIGHT_FILLTRANSPARENCY)
                        .map(|v| v.clamp(0.0, 1.0))
                        .unwrap_or(d.fill_transparency),
                    always_on_top: get_bool(p, HIGHLIGHT_ALWAYSONTOP).unwrap_or(d.always_on_top),
                })
            }
            K::Movement => BuiltinComponent::Movement(Box::new(super::characters::controller(
                &bare(K::Movement, p),
            ))),
            K::Animator => BuiltinComponent::Animator(Animator {
                stamp: 0,
                skeleton_root: get_ref(p, RIG_SKELETON_ROOT),
            }),
            _ => continue,
        };
        object.insert(builtin, 0);
    }
    if object.volume().is_some() {
        for component in super::environment::components_from_props(p).iter() {
            if component
                .kind()
                .info()
                .lives_on(crate::instance::object::Host::Volume)
            {
                object.insert(
                    BuiltinComponent::Environment(Box::new(component.clone())),
                    0,
                );
            }
        }
    }
    ObjectRecord {
        object,
        mesh,
        world_frame: world,
    }
}

fn mesh_record(p: &PropMap) -> GeometryRecord {
    GeometryRecord {
        mesh: match p.get(GEOMETRY_MESH) {
            Some(PropVal::Blob(bytes)) => Arc::clone(bytes),
            _ => Default::default(),
        },
        mesh_ref: match p.get(GEOMETRY_MESH) {
            Some(PropVal::BlobRef(crate::blobs::BlobKind::Mesh, hash)) => Some(*hash),
            _ => None,
        },
        mesh_project: None,
        operands: get_blob(p, GEOMETRY_OPERANDS)
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default(),
        extent: get_vector3(p, GEOMETRY_EXTENT),
        texture: String::new(),
        deformation: get_blob(p, GEOMETRY_DEFORMATION)
            .map(<[u8]>::to_vec)
            .unwrap_or_default(),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
enum PropWire {
    String(String),
    Content(String),
    Blob(Vec<u8>),
    Bool(bool),
    Int(i32),
    Float(f32),
    Token(u32),
    Color([f32; 3]),
    Vector3([f32; 3]),
    Transform([f32; 3], [f32; 4]),
    Ref(Option<crate::instance::InstanceId>),
    Physical(Option<[f32; 5]>),
    Vector2([f32; 2]),
}

impl serde::Serialize for ObjectRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut props = PropMap::new();
        object_props(self, &mut props);
        let wire: std::collections::BTreeMap<&str, PropWire> = props
            .into_iter()
            .filter_map(|(name, value)| {
                Some((
                    name,
                    match value {
                        PropVal::String(v) => PropWire::String(v),
                        PropVal::Content(v) => PropWire::Content(v),
                        PropVal::Blob(v) => PropWire::Blob(v.to_vec()),
                        PropVal::Bool(v) => PropWire::Bool(v),
                        PropVal::Int(v) => PropWire::Int(v),
                        PropVal::Float(v) => PropWire::Float(v),
                        PropVal::Token(v) => PropWire::Token(v),
                        PropVal::Color(v) => PropWire::Color(v),
                        PropVal::Vector2(v) => PropWire::Vector2(v),
                        PropVal::Vector3(v) => PropWire::Vector3(v),
                        PropVal::Transform { position, rotation } => {
                            PropWire::Transform(position, rotation)
                        }
                        PropVal::Ref(v) => PropWire::Ref(v),
                        PropVal::PhysicalProperties(v) => PropWire::Physical(v),
                        _ => return None,
                    },
                ))
            })
            .collect();
        wire.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for ObjectRecord {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire: std::collections::BTreeMap<String, PropWire> =
            serde::Deserialize::deserialize(deserializer)?;
        let mut props = PropMap::new();
        for (name, value) in wire {
            let Some(name) = super::intern_prop_name(&name) else {
                continue;
            };
            props.insert(
                name,
                match value {
                    PropWire::String(v) => PropVal::String(v),
                    PropWire::Content(v) => PropVal::Content(v),
                    PropWire::Blob(v) => PropVal::Blob(v.into()),
                    PropWire::Bool(v) => PropVal::Bool(v),
                    PropWire::Int(v) => PropVal::Int(v),
                    PropWire::Float(v) => PropVal::Float(v),
                    PropWire::Token(v) => PropVal::Token(v),
                    PropWire::Color(v) => PropVal::Color(v),
                    PropWire::Vector2(v) => PropVal::Vector2(v),
                    PropWire::Vector3(v) => PropVal::Vector3(v),
                    PropWire::Transform(position, rotation) => {
                        PropVal::Transform { position, rotation }
                    }
                    PropWire::Ref(v) => PropVal::Ref(v),
                    PropWire::Physical(v) => PropVal::PhysicalProperties(v),
                },
            );
        }
        Ok(object_record_from_props(&props))
    }
}

fn curve_type_token(kind: asterune_geometry::CurveKind) -> u32 {
    match kind {
        asterune_geometry::CurveKind::CatmullRom => 0,
        asterune_geometry::CurveKind::Bezier => 1,
    }
}

fn curve_type_of(token: u32) -> asterune_geometry::CurveKind {
    if token == 1 {
        asterune_geometry::CurveKind::Bezier
    } else {
        asterune_geometry::CurveKind::CatmullRom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_fields_use_defaults_and_skip_serialization() {
        for kind in ComponentKind::ALL
            .into_iter()
            .filter(|kind| kind.on_object())
        {
            let mut object = ObjectComponent::default();
            for needed in kind.requires() {
                object.insert(BuiltinComponent::default_of(*needed), 0);
            }
            object.insert(BuiltinComponent::default_of(kind), 0);
            let record = ObjectRecord::of(&object);
            let mut written = PropMap::new();
            object_props(&record, &mut written);
            let mut bare = PropMap::new();
            for (key, value) in &written {
                if !key.contains('.') || key.starts_with('@') {
                    bare.insert(*key, value.clone());
                }
            }
            for needed in kind.requires() {
                bare.insert(presence(*needed), PropVal::Bool(true));
            }
            let mut again = PropMap::new();
            object_props(&object_record_from_props(&bare), &mut again);
            for (key, value) in &written {
                assert_eq!(
                    again.get(*key),
                    Some(value),
                    "{key}: left out, it reads back as something else"
                );
            }
        }
    }
}
