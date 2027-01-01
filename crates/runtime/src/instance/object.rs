mod components;
pub mod curve_mesh;
pub mod curve_scatter;
pub mod curve_terrain;
pub(crate) mod poses;
mod recipes;
mod registry;
pub(crate) mod river_bed;
mod terrain_stamp;

pub use components::*;
pub use poses::PoseTable;
pub use recipes::{RECIPES, Recipe, RecipeGroup, RecipeInfo};
pub use registry::{
    Category, EnabledField, FieldInfo, Host, KINDS, KindInfo, Unit, reference_markdown,
};

use glam::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Default for Pose {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Pose {
    pub const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };

    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    pub fn at(position: Vec3) -> Self {
        Self::new(position, Quat::IDENTITY)
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, other: Pose) -> Pose {
        Pose {
            position: self.position + self.rotation * other.position,
            rotation: (self.rotation * other.rotation).normalize(),
        }
    }

    #[inline]
    pub fn inverse(self) -> Pose {
        let rotation = self.rotation.conjugate();
        Pose {
            position: rotation * -self.position,
            rotation,
        }
    }

    #[inline]
    pub fn relative(self, other: Pose) -> Pose {
        self.inverse().mul(other)
    }

    #[inline]
    pub fn transform_point(self, point: Vec3) -> Vec3 {
        self.position + self.rotation * point
    }

    pub fn is_finite(self) -> bool {
        self.position.is_finite() && self.rotation.is_finite()
    }

    pub fn settled(self) -> Pose {
        Pose {
            position: if self.position.is_finite() {
                self.position
            } else {
                Vec3::ZERO
            },
            rotation: settled_rotation(self.rotation),
        }
    }

    pub fn to_arrays(self) -> ([f32; 3], [f32; 4]) {
        (self.position.to_array(), self.rotation.to_array())
    }

    pub fn from_arrays(position: [f32; 3], rotation: [f32; 4]) -> Pose {
        Pose::new(Vec3::from_array(position), Quat::from_array(rotation)).settled()
    }
}

impl From<(Vec3, Quat)> for Pose {
    fn from((position, rotation): (Vec3, Quat)) -> Self {
        Self { position, rotation }
    }
}

impl From<Pose> for (Vec3, Quat) {
    fn from(pose: Pose) -> Self {
        (pose.position, pose.rotation)
    }
}

pub fn settled_rotation(raw: Quat) -> Quat {
    if !raw.is_finite() || raw.length_squared() <= 1e-12 {
        Quat::IDENTITY
    } else if raw.is_normalized() {
        raw
    } else {
        raw.normalize()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectComponent {
    pub frame: Pose,
    pub in_world: bool,
    pub placed: bool,
    pub scale: f32,
    pub pose_scale: Vec3,
    pub collision_scale: Vec3,
    pub geometry: Option<Geometry>,
    pub renderable: Option<Renderable>,
    pub collider: Option<Collider>,
    pub body: Option<Box<RigidBody>>,
    pub extras: Option<Box<Extras>>,
}

impl Default for ObjectComponent {
    fn default() -> Self {
        Self {
            frame: Pose::IDENTITY,
            in_world: false,
            placed: false,
            scale: 1.0,
            pose_scale: Vec3::ONE,
            collision_scale: Vec3::ONE,
            geometry: None,
            renderable: None,
            collider: None,
            body: None,
            extras: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    pub climbable: Option<Climbable>,
    pub controllable: Option<Controllable>,
    pub walk_mode: Option<WalkMode>,
    pub fall_mode: Option<FallMode>,
    pub swim_mode: Option<SwimMode>,
    pub climb_mode: Option<ClimbMode>,
    pub fly_mode: Option<FlyMode>,
    pub trigger: Option<Trigger>,
    pub camera_collision: Option<CameraCollision>,
    pub camera_rig: Option<CameraRig>,
    pub follow: Option<Follow>,
    pub orbit: Option<Orbit>,
    pub third_person: Option<ThirdPerson>,
    pub first_person: Option<FirstPerson>,
    pub dolly: Option<Dolly>,
    pub look_at: Option<LookAt>,
    pub composer: Option<Composer>,
    pub pan_tilt: Option<PanTilt>,
    pub confiner: Option<Confiner>,
    pub camera_noise: Option<CameraNoise>,
    pub impulse_source: Option<ImpulseSource>,
    pub impulse_listener: Option<ImpulseListener>,
    pub tracked_pose: Option<TrackedPose>,
    pub curve: Option<Curve>,
    pub follow_curve: Option<FollowCurve>,
    pub destructible: Option<Destructible>,
    pub far_look: Option<FarLook>,
    pub curve_mesh: Option<CurveMesh>,
    pub curve_scatter: Option<CurveScatter>,
    pub curve_terrain: Option<CurveTerrain>,
    pub terrain_stamp: Option<TerrainStamp>,
    pub water: Option<Water>,
    pub target_group: Option<TargetGroup>,
    pub group_composer: Option<GroupComposer>,
    pub state_driven_rig: Option<StateDrivenRig>,
    pub lod_group: Option<LodGroup>,
    pub animator: Option<Animator>,
    pub movement: Option<Box<crate::instance::MovementComponent>>,
    pub highlight: Option<Highlight>,
    pub gravity_field: Option<GravityField>,
    pub clickable: Option<Clickable>,
    pub proximity_prompt: Option<ProximityPrompt>,
    pub volume: Option<Volume>,
    pub decal_projector: Option<DecalProjector>,
    pub light_probe_volume: Option<LightProbeVolume>,
    pub reflection_probe: Option<ReflectionProbe>,
    pub fog_volume: Option<FogVolume>,
    pub entity_spawner: Option<EntitySpawner>,
    pub particle_attractor: Option<ParticleAttractor>,
    pub nav_area: Option<NavArea>,
    pub environment: crate::instance::EnvironmentComponents,
}

impl Extras {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl ObjectComponent {
    pub fn at(frame: Pose) -> Self {
        Self {
            frame,
            placed: true,
            ..Self::default()
        }
    }

    #[inline]
    pub fn world_authoritative(&self) -> bool {
        self.body.is_some()
    }

    pub fn has(&self, kind: ComponentKind) -> bool {
        self.stamp(kind).is_some()
    }

    pub fn needed_by(&self, kind: ComponentKind) -> Option<ComponentKind> {
        if kind == ComponentKind::Geometry
            && self.collider.as_ref().is_some_and(Collider::needs_geometry)
        {
            return Some(ComponentKind::Collider);
        }
        if kind == ComponentKind::Volume {
            return self.environment()?.kinds().next();
        }
        self.kinds().find(|other| other.requires().contains(&kind))
    }

    pub fn environment(&self) -> Option<&crate::instance::EnvironmentComponents> {
        let extras = self.extras.as_deref()?;
        extras.volume.is_some().then_some(&extras.environment)
    }

    pub fn kinds(&self) -> impl Iterator<Item = ComponentKind> + '_ {
        ComponentKind::ALL
            .iter()
            .copied()
            .filter(|kind| self.has(*kind))
    }

    pub fn stamp(&self, kind: ComponentKind) -> Option<u64> {
        let extras = self.extras.as_deref();
        match kind {
            ComponentKind::Geometry => self.geometry.as_ref().map(|c| c.stamp),
            ComponentKind::Renderable => self.renderable.as_ref().map(|c| c.stamp),
            ComponentKind::Collider => self.collider.as_ref().map(|c| c.stamp),
            ComponentKind::RigidBody => self.body.as_ref().map(|c| c.stamp),
            ComponentKind::Climbable => extras?.climbable.as_ref().map(|c| c.stamp),
            ComponentKind::Controllable => extras?.controllable.as_ref().map(|c| c.stamp),
            ComponentKind::WalkMode => extras?.walk_mode.as_ref().map(|c| c.stamp),
            ComponentKind::FallMode => extras?.fall_mode.as_ref().map(|c| c.stamp),
            ComponentKind::SwimMode => extras?.swim_mode.as_ref().map(|c| c.stamp),
            ComponentKind::ClimbMode => extras?.climb_mode.as_ref().map(|c| c.stamp),
            ComponentKind::FlyMode => extras?.fly_mode.as_ref().map(|c| c.stamp),
            ComponentKind::Trigger => extras?.trigger.as_ref().map(|c| c.stamp),
            ComponentKind::CameraCollision => extras?.camera_collision.as_ref().map(|c| c.stamp),
            ComponentKind::CameraRig => extras?.camera_rig.as_ref().map(|c| c.stamp),
            ComponentKind::Follow => extras?.follow.as_ref().map(|c| c.stamp),
            ComponentKind::Orbit => extras?.orbit.as_ref().map(|c| c.stamp),
            ComponentKind::ThirdPerson => extras?.third_person.as_ref().map(|c| c.stamp),
            ComponentKind::FirstPerson => extras?.first_person.as_ref().map(|c| c.stamp),
            ComponentKind::Dolly => extras?.dolly.as_ref().map(|c| c.stamp),
            ComponentKind::LookAt => extras?.look_at.as_ref().map(|c| c.stamp),
            ComponentKind::Composer => extras?.composer.as_ref().map(|c| c.stamp),
            ComponentKind::PanTilt => extras?.pan_tilt.as_ref().map(|c| c.stamp),
            ComponentKind::Confiner => extras?.confiner.as_ref().map(|c| c.stamp),
            ComponentKind::CameraNoise => extras?.camera_noise.as_ref().map(|c| c.stamp),
            ComponentKind::ImpulseSource => extras?.impulse_source.as_ref().map(|c| c.stamp),
            ComponentKind::ImpulseListener => extras?.impulse_listener.as_ref().map(|c| c.stamp),
            ComponentKind::TrackedPose => extras?.tracked_pose.as_ref().map(|c| c.stamp),
            ComponentKind::Curve => extras?.curve.as_ref().map(|c| c.stamp),
            ComponentKind::FollowCurve => extras?.follow_curve.as_ref().map(|c| c.stamp),
            ComponentKind::Destructible => extras?.destructible.as_ref().map(|c| c.stamp),
            ComponentKind::FarLook => extras?.far_look.as_ref().map(|c| c.stamp),
            ComponentKind::CurveMesh => extras?.curve_mesh.as_ref().map(|c| c.stamp),
            ComponentKind::CurveScatter => extras?.curve_scatter.as_ref().map(|c| c.stamp),
            ComponentKind::CurveTerrain => extras?.curve_terrain.as_ref().map(|c| c.stamp),
            ComponentKind::TerrainStamp => extras?.terrain_stamp.as_ref().map(|c| c.stamp),
            ComponentKind::Water => extras?.water.as_ref().map(|c| c.stamp),
            ComponentKind::TargetGroup => extras?.target_group.as_ref().map(|c| c.stamp),
            ComponentKind::GroupComposer => extras?.group_composer.as_ref().map(|c| c.stamp),
            ComponentKind::StateDrivenRig => extras?.state_driven_rig.as_ref().map(|c| c.stamp),
            ComponentKind::LodGroup => extras?.lod_group.as_ref().map(|c| c.stamp),
            ComponentKind::Animator => extras?.animator.as_ref().map(|c| c.stamp),
            ComponentKind::Movement => extras?.movement.as_ref().map(|c| c.stamp),
            ComponentKind::Highlight => extras?.highlight.as_ref().map(|c| c.stamp),
            ComponentKind::GravityField => extras?.gravity_field.as_ref().map(|c| c.stamp),
            ComponentKind::Clickable => extras?.clickable.as_ref().map(|c| c.stamp),
            ComponentKind::ProximityPrompt => extras?.proximity_prompt.as_ref().map(|c| c.stamp),
            ComponentKind::Volume => extras?.volume.as_ref().map(|c| c.stamp),
            ComponentKind::DecalProjector => extras?.decal_projector.as_ref().map(|c| c.stamp),
            ComponentKind::LightProbeVolume => extras?.light_probe_volume.as_ref().map(|c| c.stamp),
            ComponentKind::ReflectionProbe => extras?.reflection_probe.as_ref().map(|c| c.stamp),
            ComponentKind::FogVolume => extras?.fog_volume.as_ref().map(|c| c.stamp),
            ComponentKind::EntitySpawner => extras?.entity_spawner.as_ref().map(|c| c.stamp),
            ComponentKind::ParticleAttractor => {
                extras?.particle_attractor.as_ref().map(|c| c.stamp)
            }
            ComponentKind::NavArea => extras?.nav_area.as_ref().map(|c| c.stamp),
            kind if kind.environment() => extras?.environment.get(kind).map(|c| c.stamp),
            _ => None,
        }
    }

    pub fn climbable(&self) -> Option<&Climbable> {
        self.extras.as_deref()?.climbable.as_ref()
    }

    pub fn controllable(&self) -> Option<&Controllable> {
        self.extras.as_deref()?.controllable.as_ref()
    }

    pub fn controllable_mut(&mut self) -> Option<&mut Controllable> {
        self.extras.as_deref_mut()?.controllable.as_mut()
    }

    pub fn walk_mode(&self) -> Option<&WalkMode> {
        self.extras.as_deref()?.walk_mode.as_ref()
    }

    pub fn walk_mode_mut(&mut self) -> Option<&mut WalkMode> {
        self.extras.as_deref_mut()?.walk_mode.as_mut()
    }

    pub fn fall_mode(&self) -> Option<&FallMode> {
        self.extras.as_deref()?.fall_mode.as_ref()
    }

    pub fn fall_mode_mut(&mut self) -> Option<&mut FallMode> {
        self.extras.as_deref_mut()?.fall_mode.as_mut()
    }

    pub fn swim_mode(&self) -> Option<&SwimMode> {
        self.extras.as_deref()?.swim_mode.as_ref()
    }

    pub fn swim_mode_mut(&mut self) -> Option<&mut SwimMode> {
        self.extras.as_deref_mut()?.swim_mode.as_mut()
    }

    pub fn climb_mode(&self) -> Option<&ClimbMode> {
        self.extras.as_deref()?.climb_mode.as_ref()
    }

    pub fn climb_mode_mut(&mut self) -> Option<&mut ClimbMode> {
        self.extras.as_deref_mut()?.climb_mode.as_mut()
    }

    pub fn trigger(&self) -> Option<&Trigger> {
        self.extras.as_deref()?.trigger.as_ref()
    }

    pub fn trigger_mut(&mut self) -> Option<&mut Trigger> {
        self.extras.as_deref_mut()?.trigger.as_mut()
    }

    pub fn camera_collision(&self) -> Option<&CameraCollision> {
        self.extras.as_deref()?.camera_collision.as_ref()
    }

    pub fn camera_collision_mut(&mut self) -> Option<&mut CameraCollision> {
        self.extras.as_deref_mut()?.camera_collision.as_mut()
    }

    pub fn camera_rig(&self) -> Option<&CameraRig> {
        self.extras.as_deref()?.camera_rig.as_ref()
    }

    pub fn camera_rig_mut(&mut self) -> Option<&mut CameraRig> {
        self.extras.as_deref_mut()?.camera_rig.as_mut()
    }

    pub fn follow(&self) -> Option<&Follow> {
        self.extras.as_deref()?.follow.as_ref()
    }

    pub fn follow_mut(&mut self) -> Option<&mut Follow> {
        self.extras.as_deref_mut()?.follow.as_mut()
    }

    pub fn orbit(&self) -> Option<&Orbit> {
        self.extras.as_deref()?.orbit.as_ref()
    }

    pub fn orbit_mut(&mut self) -> Option<&mut Orbit> {
        self.extras.as_deref_mut()?.orbit.as_mut()
    }

    pub fn third_person(&self) -> Option<&ThirdPerson> {
        self.extras.as_deref()?.third_person.as_ref()
    }

    pub fn third_person_mut(&mut self) -> Option<&mut ThirdPerson> {
        self.extras.as_deref_mut()?.third_person.as_mut()
    }

    pub fn first_person(&self) -> Option<&FirstPerson> {
        self.extras.as_deref()?.first_person.as_ref()
    }

    pub fn first_person_mut(&mut self) -> Option<&mut FirstPerson> {
        self.extras.as_deref_mut()?.first_person.as_mut()
    }

    pub fn dolly(&self) -> Option<&Dolly> {
        self.extras.as_deref()?.dolly.as_ref()
    }

    pub fn dolly_mut(&mut self) -> Option<&mut Dolly> {
        self.extras.as_deref_mut()?.dolly.as_mut()
    }

    pub fn look_at(&self) -> Option<&LookAt> {
        self.extras.as_deref()?.look_at.as_ref()
    }

    pub fn look_at_mut(&mut self) -> Option<&mut LookAt> {
        self.extras.as_deref_mut()?.look_at.as_mut()
    }

    pub fn composer(&self) -> Option<&Composer> {
        self.extras.as_deref()?.composer.as_ref()
    }

    pub fn composer_mut(&mut self) -> Option<&mut Composer> {
        self.extras.as_deref_mut()?.composer.as_mut()
    }

    pub fn pan_tilt(&self) -> Option<&PanTilt> {
        self.extras.as_deref()?.pan_tilt.as_ref()
    }

    pub fn pan_tilt_mut(&mut self) -> Option<&mut PanTilt> {
        self.extras.as_deref_mut()?.pan_tilt.as_mut()
    }

    pub fn confiner(&self) -> Option<&Confiner> {
        self.extras.as_deref()?.confiner.as_ref()
    }

    pub fn confiner_mut(&mut self) -> Option<&mut Confiner> {
        self.extras.as_deref_mut()?.confiner.as_mut()
    }

    pub fn camera_noise(&self) -> Option<&CameraNoise> {
        self.extras.as_deref()?.camera_noise.as_ref()
    }

    pub fn camera_noise_mut(&mut self) -> Option<&mut CameraNoise> {
        self.extras.as_deref_mut()?.camera_noise.as_mut()
    }

    pub fn impulse_source(&self) -> Option<&ImpulseSource> {
        self.extras.as_deref()?.impulse_source.as_ref()
    }

    pub fn impulse_source_mut(&mut self) -> Option<&mut ImpulseSource> {
        self.extras.as_deref_mut()?.impulse_source.as_mut()
    }

    pub fn impulse_listener(&self) -> Option<&ImpulseListener> {
        self.extras.as_deref()?.impulse_listener.as_ref()
    }

    pub fn impulse_listener_mut(&mut self) -> Option<&mut ImpulseListener> {
        self.extras.as_deref_mut()?.impulse_listener.as_mut()
    }

    pub fn tracked_pose(&self) -> Option<&TrackedPose> {
        self.extras.as_deref()?.tracked_pose.as_ref()
    }

    pub fn tracked_pose_mut(&mut self) -> Option<&mut TrackedPose> {
        self.extras.as_deref_mut()?.tracked_pose.as_mut()
    }

    pub fn curve(&self) -> Option<&Curve> {
        self.extras.as_deref()?.curve.as_ref()
    }

    pub fn curve_mut(&mut self) -> Option<&mut Curve> {
        self.extras.as_deref_mut()?.curve.as_mut()
    }

    pub fn curve_scatter(&self) -> Option<&CurveScatter> {
        self.extras.as_deref()?.curve_scatter.as_ref()
    }

    pub fn curve_scatter_mut(&mut self) -> Option<&mut CurveScatter> {
        self.extras.as_deref_mut()?.curve_scatter.as_mut()
    }

    pub fn water(&self) -> Option<&Water> {
        self.extras.as_deref()?.water.as_ref()
    }

    pub fn water_mut(&mut self) -> Option<&mut Water> {
        self.extras.as_deref_mut()?.water.as_mut()
    }

    pub fn terrain_stamp(&self) -> Option<&TerrainStamp> {
        self.extras.as_deref()?.terrain_stamp.as_ref()
    }

    pub fn terrain_stamp_mut(&mut self) -> Option<&mut TerrainStamp> {
        self.extras.as_deref_mut()?.terrain_stamp.as_mut()
    }

    pub fn curve_terrain(&self) -> Option<&CurveTerrain> {
        self.extras.as_deref()?.curve_terrain.as_ref()
    }

    pub fn curve_terrain_mut(&mut self) -> Option<&mut CurveTerrain> {
        self.extras.as_deref_mut()?.curve_terrain.as_mut()
    }

    pub fn curve_mesh(&self) -> Option<&CurveMesh> {
        self.extras.as_deref()?.curve_mesh.as_ref()
    }

    pub fn curve_mesh_mut(&mut self) -> Option<&mut CurveMesh> {
        self.extras.as_deref_mut()?.curve_mesh.as_mut()
    }

    pub fn follow_curve(&self) -> Option<&FollowCurve> {
        self.extras.as_deref()?.follow_curve.as_ref()
    }

    pub fn destructible(&self) -> Option<&Destructible> {
        self.extras.as_deref()?.destructible.as_ref()
    }

    pub fn follow_curve_mut(&mut self) -> Option<&mut FollowCurve> {
        self.extras.as_deref_mut()?.follow_curve.as_mut()
    }

    pub fn destructible_mut(&mut self) -> Option<&mut Destructible> {
        self.extras.as_deref_mut()?.destructible.as_mut()
    }

    pub fn far_look(&self) -> Option<&FarLook> {
        self.extras.as_deref()?.far_look.as_ref()
    }

    pub fn far_look_mut(&mut self) -> Option<&mut FarLook> {
        self.extras.as_deref_mut()?.far_look.as_mut()
    }

    pub fn target_group(&self) -> Option<&TargetGroup> {
        self.extras.as_deref()?.target_group.as_ref()
    }

    pub fn target_group_mut(&mut self) -> Option<&mut TargetGroup> {
        self.extras.as_deref_mut()?.target_group.as_mut()
    }

    pub fn group_composer(&self) -> Option<&GroupComposer> {
        self.extras.as_deref()?.group_composer.as_ref()
    }

    pub fn group_composer_mut(&mut self) -> Option<&mut GroupComposer> {
        self.extras.as_deref_mut()?.group_composer.as_mut()
    }

    pub fn state_driven_rig(&self) -> Option<&StateDrivenRig> {
        self.extras.as_deref()?.state_driven_rig.as_ref()
    }

    pub fn state_driven_rig_mut(&mut self) -> Option<&mut StateDrivenRig> {
        self.extras.as_deref_mut()?.state_driven_rig.as_mut()
    }

    pub fn fly_mode(&self) -> Option<&FlyMode> {
        self.extras.as_deref()?.fly_mode.as_ref()
    }

    pub fn fly_mode_mut(&mut self) -> Option<&mut FlyMode> {
        self.extras.as_deref_mut()?.fly_mode.as_mut()
    }

    pub fn lod_group(&self) -> Option<&LodGroup> {
        self.extras.as_deref()?.lod_group.as_ref()
    }

    pub fn lod_group_mut(&mut self) -> Option<&mut LodGroup> {
        self.extras.as_deref_mut()?.lod_group.as_mut()
    }

    pub fn animator(&self) -> Option<&Animator> {
        self.extras.as_deref()?.animator.as_ref()
    }

    pub fn animator_mut(&mut self) -> Option<&mut Animator> {
        self.extras.as_deref_mut()?.animator.as_mut()
    }

    pub fn movement(&self) -> Option<&crate::instance::MovementComponent> {
        self.extras.as_deref()?.movement.as_deref()
    }

    pub fn movement_mut(&mut self) -> Option<&mut crate::instance::MovementComponent> {
        self.extras.as_deref_mut()?.movement.as_deref_mut()
    }

    pub fn highlight(&self) -> Option<&Highlight> {
        self.extras.as_deref()?.highlight.as_ref()
    }

    pub fn highlight_mut(&mut self) -> Option<&mut Highlight> {
        self.extras.as_deref_mut()?.highlight.as_mut()
    }

    pub fn gravity_field(&self) -> Option<&GravityField> {
        self.extras.as_deref()?.gravity_field.as_ref()
    }

    pub fn gravity_field_mut(&mut self) -> Option<&mut GravityField> {
        self.extras.as_deref_mut()?.gravity_field.as_mut()
    }

    pub fn clickable(&self) -> Option<&Clickable> {
        self.extras.as_deref()?.clickable.as_ref()
    }

    pub fn clickable_mut(&mut self) -> Option<&mut Clickable> {
        self.extras.as_deref_mut()?.clickable.as_mut()
    }

    pub fn particle_attractor(&self) -> Option<&ParticleAttractor> {
        self.extras.as_deref()?.particle_attractor.as_ref()
    }

    pub fn particle_attractor_mut(&mut self) -> Option<&mut ParticleAttractor> {
        self.extras.as_deref_mut()?.particle_attractor.as_mut()
    }

    pub fn entity_spawner(&self) -> Option<&EntitySpawner> {
        self.extras.as_deref()?.entity_spawner.as_ref()
    }

    pub fn entity_spawner_mut(&mut self) -> Option<&mut EntitySpawner> {
        self.extras.as_deref_mut()?.entity_spawner.as_mut()
    }

    pub fn fog_volume(&self) -> Option<&FogVolume> {
        self.extras.as_deref()?.fog_volume.as_ref()
    }

    pub fn fog_volume_mut(&mut self) -> Option<&mut FogVolume> {
        self.extras.as_deref_mut()?.fog_volume.as_mut()
    }

    pub fn reflection_probe(&self) -> Option<&ReflectionProbe> {
        self.extras.as_deref()?.reflection_probe.as_ref()
    }

    pub fn reflection_probe_mut(&mut self) -> Option<&mut ReflectionProbe> {
        self.extras.as_deref_mut()?.reflection_probe.as_mut()
    }

    pub fn light_probe_volume(&self) -> Option<&LightProbeVolume> {
        self.extras.as_deref()?.light_probe_volume.as_ref()
    }

    pub fn light_probe_volume_mut(&mut self) -> Option<&mut LightProbeVolume> {
        self.extras.as_deref_mut()?.light_probe_volume.as_mut()
    }

    pub fn decal_projector(&self) -> Option<&DecalProjector> {
        self.extras.as_deref()?.decal_projector.as_ref()
    }

    pub fn decal_projector_mut(&mut self) -> Option<&mut DecalProjector> {
        self.extras.as_deref_mut()?.decal_projector.as_mut()
    }

    pub fn volume(&self) -> Option<&Volume> {
        self.extras.as_deref()?.volume.as_ref()
    }

    pub fn volume_mut(&mut self) -> Option<&mut Volume> {
        self.extras.as_deref_mut()?.volume.as_mut()
    }

    pub fn proximity_prompt(&self) -> Option<&ProximityPrompt> {
        self.extras.as_deref()?.proximity_prompt.as_ref()
    }

    pub fn proximity_prompt_mut(&mut self) -> Option<&mut ProximityPrompt> {
        self.extras.as_deref_mut()?.proximity_prompt.as_mut()
    }

    pub fn nav_area(&self) -> Option<&NavArea> {
        self.extras.as_deref()?.nav_area.as_ref()
    }

    pub fn nav_area_mut(&mut self) -> Option<&mut NavArea> {
        self.extras.as_deref_mut()?.nav_area.as_mut()
    }

    fn extras_mut(&mut self) -> &mut Extras {
        self.extras.get_or_insert_with(Default::default)
    }

    pub fn insert(&mut self, mut builtin: BuiltinComponent, stamp: u64) {
        builtin.set_stamp(stamp);
        match builtin {
            BuiltinComponent::Geometry(c) => self.geometry = Some(c),
            BuiltinComponent::Renderable(c) => self.renderable = Some(c),
            BuiltinComponent::Collider(c) => self.collider = Some(c),
            BuiltinComponent::RigidBody(c) => self.body = Some(c),
            BuiltinComponent::Climbable(c) => self.extras_mut().climbable = Some(c),
            BuiltinComponent::Controllable(c) => self.extras_mut().controllable = Some(c),
            BuiltinComponent::WalkMode(c) => self.extras_mut().walk_mode = Some(c),
            BuiltinComponent::FallMode(c) => self.extras_mut().fall_mode = Some(c),
            BuiltinComponent::SwimMode(c) => self.extras_mut().swim_mode = Some(c),
            BuiltinComponent::ClimbMode(c) => self.extras_mut().climb_mode = Some(c),
            BuiltinComponent::FlyMode(c) => self.extras_mut().fly_mode = Some(c),
            BuiltinComponent::Trigger(c) => self.extras_mut().trigger = Some(c),
            BuiltinComponent::CameraCollision(c) => self.extras_mut().camera_collision = Some(c),
            BuiltinComponent::CameraRig(c) => self.extras_mut().camera_rig = Some(c),
            BuiltinComponent::Follow(c) => self.extras_mut().follow = Some(c),
            BuiltinComponent::Orbit(c) => self.extras_mut().orbit = Some(c),
            BuiltinComponent::ThirdPerson(c) => self.extras_mut().third_person = Some(c),
            BuiltinComponent::FirstPerson(c) => self.extras_mut().first_person = Some(c),
            BuiltinComponent::Dolly(c) => self.extras_mut().dolly = Some(c),
            BuiltinComponent::LookAt(c) => self.extras_mut().look_at = Some(c),
            BuiltinComponent::Composer(c) => self.extras_mut().composer = Some(c),
            BuiltinComponent::PanTilt(c) => self.extras_mut().pan_tilt = Some(c),
            BuiltinComponent::Confiner(c) => self.extras_mut().confiner = Some(c),
            BuiltinComponent::CameraNoise(c) => self.extras_mut().camera_noise = Some(c),
            BuiltinComponent::ImpulseSource(c) => self.extras_mut().impulse_source = Some(c),
            BuiltinComponent::ImpulseListener(c) => self.extras_mut().impulse_listener = Some(c),
            BuiltinComponent::TrackedPose(c) => self.extras_mut().tracked_pose = Some(c),
            BuiltinComponent::Curve(c) => self.extras_mut().curve = Some(c),
            BuiltinComponent::FollowCurve(c) => self.extras_mut().follow_curve = Some(c),
            BuiltinComponent::Destructible(c) => self.extras_mut().destructible = Some(c),
            BuiltinComponent::FarLook(c) => self.extras_mut().far_look = Some(c),
            BuiltinComponent::CurveMesh(c) => self.extras_mut().curve_mesh = Some(c),
            BuiltinComponent::CurveScatter(c) => self.extras_mut().curve_scatter = Some(c),
            BuiltinComponent::CurveTerrain(c) => self.extras_mut().curve_terrain = Some(c),
            BuiltinComponent::TerrainStamp(c) => self.extras_mut().terrain_stamp = Some(c),
            BuiltinComponent::Water(c) => self.extras_mut().water = Some(c),
            BuiltinComponent::TargetGroup(c) => self.extras_mut().target_group = Some(c),
            BuiltinComponent::GroupComposer(c) => self.extras_mut().group_composer = Some(c),
            BuiltinComponent::StateDrivenRig(c) => self.extras_mut().state_driven_rig = Some(c),
            BuiltinComponent::LodGroup(c) => self.extras_mut().lod_group = Some(c),
            BuiltinComponent::Animator(c) => self.extras_mut().animator = Some(c),
            BuiltinComponent::Movement(c) => self.extras_mut().movement = Some(c),
            BuiltinComponent::Highlight(c) => self.extras_mut().highlight = Some(c),
            BuiltinComponent::GravityField(c) => self.extras_mut().gravity_field = Some(c),
            BuiltinComponent::Clickable(c) => self.extras_mut().clickable = Some(c),
            BuiltinComponent::ProximityPrompt(c) => self.extras_mut().proximity_prompt = Some(c),
            BuiltinComponent::Volume(c) => self.extras_mut().volume = Some(c),
            BuiltinComponent::DecalProjector(c) => self.extras_mut().decal_projector = Some(c),
            BuiltinComponent::LightProbeVolume(c) => self.extras_mut().light_probe_volume = Some(c),
            BuiltinComponent::ReflectionProbe(c) => self.extras_mut().reflection_probe = Some(c),
            BuiltinComponent::FogVolume(c) => self.extras_mut().fog_volume = Some(c),
            BuiltinComponent::EntitySpawner(c) => self.extras_mut().entity_spawner = Some(c),
            BuiltinComponent::ParticleAttractor(c) => {
                self.extras_mut().particle_attractor = Some(c)
            }
            BuiltinComponent::NavArea(c) => self.extras_mut().nav_area = Some(c),
            BuiltinComponent::Environment(c) => {
                self.extras_mut().environment.insert(*c);
            }
            BuiltinComponent::Gui(_) => {}
        }
    }

    pub fn take(&mut self, kind: ComponentKind) -> Option<BuiltinComponent> {
        if kind.gui().is_some() {
            return None;
        }
        match kind {
            ComponentKind::Geometry => self.geometry.take().map(BuiltinComponent::Geometry),
            ComponentKind::Renderable => self.renderable.take().map(BuiltinComponent::Renderable),
            ComponentKind::Collider => self.collider.take().map(BuiltinComponent::Collider),
            ComponentKind::RigidBody => self.body.take().map(BuiltinComponent::RigidBody),
            other => {
                let extras = self.extras.as_deref_mut()?;
                let taken = match other {
                    ComponentKind::Climbable => {
                        extras.climbable.take().map(BuiltinComponent::Climbable)
                    }
                    ComponentKind::Controllable => extras
                        .controllable
                        .take()
                        .map(BuiltinComponent::Controllable),
                    ComponentKind::WalkMode => {
                        extras.walk_mode.take().map(BuiltinComponent::WalkMode)
                    }
                    ComponentKind::FallMode => {
                        extras.fall_mode.take().map(BuiltinComponent::FallMode)
                    }
                    ComponentKind::SwimMode => {
                        extras.swim_mode.take().map(BuiltinComponent::SwimMode)
                    }
                    ComponentKind::ClimbMode => {
                        extras.climb_mode.take().map(BuiltinComponent::ClimbMode)
                    }
                    ComponentKind::FlyMode => extras.fly_mode.take().map(BuiltinComponent::FlyMode),
                    ComponentKind::Trigger => extras.trigger.take().map(BuiltinComponent::Trigger),
                    ComponentKind::CameraCollision => extras
                        .camera_collision
                        .take()
                        .map(BuiltinComponent::CameraCollision),
                    ComponentKind::CameraRig => {
                        extras.camera_rig.take().map(BuiltinComponent::CameraRig)
                    }
                    ComponentKind::Follow => extras.follow.take().map(BuiltinComponent::Follow),
                    ComponentKind::Orbit => extras.orbit.take().map(BuiltinComponent::Orbit),
                    ComponentKind::ThirdPerson => extras
                        .third_person
                        .take()
                        .map(BuiltinComponent::ThirdPerson),
                    ComponentKind::FirstPerson => extras
                        .first_person
                        .take()
                        .map(BuiltinComponent::FirstPerson),
                    ComponentKind::Dolly => extras.dolly.take().map(BuiltinComponent::Dolly),
                    ComponentKind::LookAt => extras.look_at.take().map(BuiltinComponent::LookAt),
                    ComponentKind::Composer => {
                        extras.composer.take().map(BuiltinComponent::Composer)
                    }
                    ComponentKind::PanTilt => extras.pan_tilt.take().map(BuiltinComponent::PanTilt),
                    ComponentKind::Confiner => {
                        extras.confiner.take().map(BuiltinComponent::Confiner)
                    }
                    ComponentKind::CameraNoise => extras
                        .camera_noise
                        .take()
                        .map(BuiltinComponent::CameraNoise),
                    ComponentKind::ImpulseSource => extras
                        .impulse_source
                        .take()
                        .map(BuiltinComponent::ImpulseSource),
                    ComponentKind::ImpulseListener => extras
                        .impulse_listener
                        .take()
                        .map(BuiltinComponent::ImpulseListener),
                    ComponentKind::TrackedPose => extras
                        .tracked_pose
                        .take()
                        .map(BuiltinComponent::TrackedPose),
                    ComponentKind::Curve => extras.curve.take().map(BuiltinComponent::Curve),
                    ComponentKind::FollowCurve => extras
                        .follow_curve
                        .take()
                        .map(BuiltinComponent::FollowCurve),
                    ComponentKind::Destructible => extras
                        .destructible
                        .take()
                        .map(BuiltinComponent::Destructible),
                    ComponentKind::FarLook => extras.far_look.take().map(BuiltinComponent::FarLook),
                    ComponentKind::CurveMesh => {
                        extras.curve_mesh.take().map(BuiltinComponent::CurveMesh)
                    }
                    ComponentKind::CurveScatter => extras
                        .curve_scatter
                        .take()
                        .map(BuiltinComponent::CurveScatter),
                    ComponentKind::CurveTerrain => extras
                        .curve_terrain
                        .take()
                        .map(BuiltinComponent::CurveTerrain),
                    ComponentKind::TerrainStamp => extras
                        .terrain_stamp
                        .take()
                        .map(BuiltinComponent::TerrainStamp),
                    ComponentKind::Water => extras.water.take().map(BuiltinComponent::Water),
                    ComponentKind::TargetGroup => extras
                        .target_group
                        .take()
                        .map(BuiltinComponent::TargetGroup),
                    ComponentKind::GroupComposer => extras
                        .group_composer
                        .take()
                        .map(BuiltinComponent::GroupComposer),
                    ComponentKind::StateDrivenRig => extras
                        .state_driven_rig
                        .take()
                        .map(BuiltinComponent::StateDrivenRig),
                    ComponentKind::LodGroup => {
                        extras.lod_group.take().map(BuiltinComponent::LodGroup)
                    }
                    ComponentKind::Animator => {
                        extras.animator.take().map(BuiltinComponent::Animator)
                    }
                    ComponentKind::Movement => {
                        extras.movement.take().map(BuiltinComponent::Movement)
                    }
                    ComponentKind::Highlight => {
                        extras.highlight.take().map(BuiltinComponent::Highlight)
                    }
                    ComponentKind::GravityField => extras
                        .gravity_field
                        .take()
                        .map(BuiltinComponent::GravityField),
                    ComponentKind::Clickable => {
                        extras.clickable.take().map(BuiltinComponent::Clickable)
                    }
                    ComponentKind::ParticleAttractor => extras
                        .particle_attractor
                        .take()
                        .map(BuiltinComponent::ParticleAttractor),
                    ComponentKind::EntitySpawner => extras
                        .entity_spawner
                        .take()
                        .map(BuiltinComponent::EntitySpawner),
                    ComponentKind::FogVolume => {
                        extras.fog_volume.take().map(BuiltinComponent::FogVolume)
                    }
                    ComponentKind::ReflectionProbe => extras
                        .reflection_probe
                        .take()
                        .map(BuiltinComponent::ReflectionProbe),
                    ComponentKind::LightProbeVolume => extras
                        .light_probe_volume
                        .take()
                        .map(BuiltinComponent::LightProbeVolume),
                    ComponentKind::DecalProjector => extras
                        .decal_projector
                        .take()
                        .map(BuiltinComponent::DecalProjector),
                    ComponentKind::Volume => extras.volume.take().map(BuiltinComponent::Volume),
                    ComponentKind::ProximityPrompt => extras
                        .proximity_prompt
                        .take()
                        .map(BuiltinComponent::ProximityPrompt),
                    ComponentKind::NavArea => extras.nav_area.take().map(BuiltinComponent::NavArea),
                    kind if kind.environment() => extras
                        .environment
                        .remove(kind)
                        .map(|c| BuiltinComponent::Environment(Box::new(c))),
                    _ => unreachable!("the in-place kinds are matched above"),
                };
                if extras.is_empty() {
                    self.extras = None;
                }
                taken
            }
        }
    }

    pub fn get(&self, kind: ComponentKind) -> Option<BuiltinComponent> {
        let extras = self.extras.as_deref();
        Some(match kind {
            ComponentKind::Geometry => BuiltinComponent::Geometry(self.geometry.clone()?),
            ComponentKind::Renderable => BuiltinComponent::Renderable(self.renderable.clone()?),
            ComponentKind::Collider => BuiltinComponent::Collider(self.collider.clone()?),
            ComponentKind::RigidBody => BuiltinComponent::RigidBody(self.body.clone()?),
            ComponentKind::Climbable => BuiltinComponent::Climbable(extras?.climbable.clone()?),
            ComponentKind::Controllable => {
                BuiltinComponent::Controllable(extras?.controllable.clone()?)
            }
            ComponentKind::WalkMode => BuiltinComponent::WalkMode(extras?.walk_mode.clone()?),
            ComponentKind::FallMode => BuiltinComponent::FallMode(extras?.fall_mode.clone()?),
            ComponentKind::SwimMode => BuiltinComponent::SwimMode(extras?.swim_mode.clone()?),
            ComponentKind::ClimbMode => BuiltinComponent::ClimbMode(extras?.climb_mode.clone()?),
            ComponentKind::FlyMode => BuiltinComponent::FlyMode(extras?.fly_mode.clone()?),
            ComponentKind::Trigger => BuiltinComponent::Trigger(extras?.trigger.clone()?),
            ComponentKind::CameraCollision => {
                BuiltinComponent::CameraCollision(extras?.camera_collision.clone()?)
            }
            ComponentKind::CameraRig => BuiltinComponent::CameraRig(extras?.camera_rig.clone()?),
            ComponentKind::Follow => BuiltinComponent::Follow(extras?.follow.clone()?),
            ComponentKind::Orbit => BuiltinComponent::Orbit(extras?.orbit.clone()?),
            ComponentKind::ThirdPerson => {
                BuiltinComponent::ThirdPerson(extras?.third_person.clone()?)
            }
            ComponentKind::FirstPerson => {
                BuiltinComponent::FirstPerson(extras?.first_person.clone()?)
            }
            ComponentKind::Dolly => BuiltinComponent::Dolly(extras?.dolly.clone()?),
            ComponentKind::LookAt => BuiltinComponent::LookAt(extras?.look_at.clone()?),
            ComponentKind::Composer => BuiltinComponent::Composer(extras?.composer.clone()?),
            ComponentKind::PanTilt => BuiltinComponent::PanTilt(extras?.pan_tilt.clone()?),
            ComponentKind::Confiner => BuiltinComponent::Confiner(extras?.confiner.clone()?),
            ComponentKind::CameraNoise => {
                BuiltinComponent::CameraNoise(extras?.camera_noise.clone()?)
            }
            ComponentKind::ImpulseSource => {
                BuiltinComponent::ImpulseSource(extras?.impulse_source.clone()?)
            }
            ComponentKind::ImpulseListener => {
                BuiltinComponent::ImpulseListener(extras?.impulse_listener.clone()?)
            }
            ComponentKind::TrackedPose => {
                BuiltinComponent::TrackedPose(extras?.tracked_pose.clone()?)
            }
            ComponentKind::Curve => BuiltinComponent::Curve(extras?.curve.clone()?),
            ComponentKind::FollowCurve => {
                BuiltinComponent::FollowCurve(extras?.follow_curve.clone()?)
            }
            ComponentKind::Destructible => {
                BuiltinComponent::Destructible(extras?.destructible.clone()?)
            }
            ComponentKind::FarLook => BuiltinComponent::FarLook(extras?.far_look.clone()?),
            ComponentKind::CurveMesh => BuiltinComponent::CurveMesh(extras?.curve_mesh.clone()?),
            ComponentKind::CurveScatter => {
                BuiltinComponent::CurveScatter(extras?.curve_scatter.clone()?)
            }
            ComponentKind::CurveTerrain => {
                BuiltinComponent::CurveTerrain(extras?.curve_terrain.clone()?)
            }
            ComponentKind::TerrainStamp => {
                BuiltinComponent::TerrainStamp(extras?.terrain_stamp.clone()?)
            }
            ComponentKind::Water => BuiltinComponent::Water(extras?.water.clone()?),
            ComponentKind::TargetGroup => {
                BuiltinComponent::TargetGroup(extras?.target_group.clone()?)
            }
            ComponentKind::GroupComposer => {
                BuiltinComponent::GroupComposer(extras?.group_composer.clone()?)
            }
            ComponentKind::StateDrivenRig => {
                BuiltinComponent::StateDrivenRig(extras?.state_driven_rig.clone()?)
            }
            ComponentKind::LodGroup => BuiltinComponent::LodGroup(extras?.lod_group.clone()?),
            ComponentKind::Animator => BuiltinComponent::Animator(extras?.animator.clone()?),
            ComponentKind::Movement => BuiltinComponent::Movement(extras?.movement.clone()?),
            ComponentKind::Highlight => BuiltinComponent::Highlight(extras?.highlight.clone()?),
            ComponentKind::GravityField => {
                BuiltinComponent::GravityField(extras?.gravity_field.clone()?)
            }
            ComponentKind::Clickable => BuiltinComponent::Clickable(extras?.clickable.clone()?),
            ComponentKind::ParticleAttractor => {
                BuiltinComponent::ParticleAttractor(extras?.particle_attractor.clone()?)
            }
            ComponentKind::EntitySpawner => {
                BuiltinComponent::EntitySpawner(extras?.entity_spawner.clone()?)
            }
            ComponentKind::FogVolume => BuiltinComponent::FogVolume(extras?.fog_volume.clone()?),
            ComponentKind::ReflectionProbe => {
                BuiltinComponent::ReflectionProbe(extras?.reflection_probe.clone()?)
            }
            ComponentKind::LightProbeVolume => {
                BuiltinComponent::LightProbeVolume(extras?.light_probe_volume.clone()?)
            }
            ComponentKind::DecalProjector => {
                BuiltinComponent::DecalProjector(extras?.decal_projector.clone()?)
            }
            ComponentKind::Volume => BuiltinComponent::Volume(extras?.volume.clone()?),
            ComponentKind::ProximityPrompt => {
                BuiltinComponent::ProximityPrompt(extras?.proximity_prompt.clone()?)
            }
            ComponentKind::NavArea => BuiltinComponent::NavArea(extras?.nav_area.clone()?),
            kind if kind.environment() => {
                BuiltinComponent::Environment(Box::new(extras?.environment.get(kind)?.clone()))
            }
            _ => return None,
        })
    }

    pub fn block(frame: Pose, size: Vec3, color: [f32; 4]) -> Self {
        let mut object = recipes::Recipe::Block.object();
        object.body = None;
        object.frame = frame;
        object.placed = true;
        if let Some(geometry) = object.geometry.as_mut() {
            geometry.size = size;
        }
        if let Some(renderable) = object.renderable.as_mut() {
            renderable.color = color;
        }
        object
    }

    pub fn color(&self) -> [f32; 4] {
        self.renderable
            .as_ref()
            .map_or([1.0; 4], |renderable| renderable.color)
    }

    pub fn size(&self) -> Vec3 {
        if let Some(geometry) = &self.geometry {
            return geometry.size;
        }
        match self.collider.as_ref().map(|collider| &collider.source) {
            Some(ColliderSource::Primitive { size, .. }) => *size,
            _ => Vec3::ZERO,
        }
    }

    pub fn collider_size(&self) -> Option<Vec3> {
        let size = match &self.collider.as_ref()?.source {
            ColliderSource::Primitive { size, .. } => *size,
            ColliderSource::FromGeometry { .. } => self.geometry.as_ref()?.size,
        };
        Some(size * self.collision_scale)
    }
}

pub const COLLISION_SCALE_STEP: f32 = 1.02;

pub fn collision_scale_for(scale: Vec3) -> Vec3 {
    let step = COLLISION_SCALE_STEP.ln();
    let axis = |value: f32| {
        let value = value.abs().max(1.0e-3);
        (step * (value.ln() / step).round()).exp()
    };
    Vec3::new(axis(scale.x), axis(scale.y), axis(scale.z))
}

pub(crate) fn curve_source(
    arena: &super::InstanceArena,
    id: super::InstanceId,
    named: Option<super::InstanceId>,
) -> Option<super::InstanceId> {
    let own = || arena.object(id)?.curve().map(|_| id);
    named.or_else(own).or_else(|| arena.get(id)?.parent)
}

#[cfg(test)]
mod tests;
