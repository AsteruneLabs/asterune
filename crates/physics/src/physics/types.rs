use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use rapier3d::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::instance::{BuildIdHasher, GravityFieldSample, InstanceId, JointComponent};
use crate::physics::broad_phase::SceneBroadPhase;
use crate::physics::buoyancy::WaterRegion;
pub(crate) use asterune_runtime::physics::data::{
    BodyDiagnostics, ContactGeometry, PartContactEvent, PartContactState, PhysicsTuning,
    QueuedImpulse, RenderMotion,
};

use crate::instance::object::Shape;
use crate::physics::constraints::ConstraintEntry;
use crate::physics::terrain::TerrainBodies;
use crate::world::DEFAULT_GRAVITY;
use asterune_runtime::world::water::waves::Waves;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntryKind {
    Static,
    Dynamic,
    Kinematic,
    Rig,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SyncedState {
    pub(super) position: Vec3,
    pub(super) rotation: Quat,
    pub(super) size: Vec3,
    pub(super) size_offset: Vec3,
    pub(super) shape: Shape,
    pub(super) kind: EntryKind,
    pub(super) remote: bool,
    pub(super) water: bool,
    pub(super) velocity: Vec3,
    pub(super) rot_velocity: Vec3,
    pub(super) gravity_scale: f32,
    pub(super) structure: u64,
}

impl SyncedState {
    pub(super) fn anchored(&self) -> bool {
        !matches!(self.kind, EntryKind::Dynamic)
    }
}

pub(super) struct BodyEntry {
    pub(super) body: Option<RigidBodyHandle>,
    pub(super) colliders: Vec<(InstanceId, ColliderHandle, String)>,
    pub(super) synced: SyncedState,
    pub(super) volume: f32,
}

pub(super) struct JointEntry {
    pub(super) handle: ImpulseJointHandle,
    pub(super) state: JointComponent,
}

pub(crate) struct PhysicsWorld {
    pub(super) pipeline: PhysicsPipeline,
    pub(super) islands: IslandManager,
    pub(super) broad_phase: SceneBroadPhase,
    pub(super) narrow_phase: NarrowPhase,
    pub(super) bodies: RigidBodySet,
    pub(super) colliders: ColliderSet,
    pub(super) impulse_joints: ImpulseJointSet,
    pub(super) multibody_joints: MultibodyJointSet,
    pub(super) ccd: CCDSolver,
    pub(super) entries: std::collections::HashMap<u64, BodyEntry, BuildIdHasher>,
    pub(super) collider_objects: FxHashMap<ColliderHandle, InstanceId>,
    pub(super) limb_shapes: super::limbs::LimbShapes,
    pub(super) joint_entries: BTreeMap<InstanceId, JointEntry>,
    pub(super) bodies_rebuilt: bool,
    pub(super) scene_revision: Option<u64>,
    pub(super) still_steps: u32,
    pub(super) dynamic_entries: Vec<(InstanceId, RigidBodyHandle)>,
    pub(super) water_regions: Vec<WaterRegion>,
    pub(super) waters: Vec<(
        std::sync::Arc<asterune_core_types::terrain::water::WaterSurface>,
        Option<Waves>,
    )>,
    pub(super) pool_waves: FxHashMap<InstanceId, Waves>,
    pub(super) body_set_dirty: bool,
    pub(super) water_entries: Vec<InstanceId>,
    pub(super) remote_entries: Vec<InstanceId>,
    pub(super) loose_entries: Vec<InstanceId>,
    pub(super) entry_lists_dirty: bool,
    pub(super) constraint_entries:
        std::collections::HashMap<InstanceId, ConstraintEntry, BuildIdHasher>,
    pub(super) driven_constraints: Vec<InstanceId>,
    pub(super) water_submersion: BTreeMap<u64, f32>,
    pub(super) water_impacts: Vec<(Vec3, f32)>,
    pub(super) active_contacts: Vec<((u64, u64), ContactGeometry)>,
    pub(super) contact_scratch: Vec<((u64, u64), ContactGeometry)>,
    pub(super) contact_candidates: Vec<((u64, u64), u32, ContactGeometry)>,
    pub(super) contact_events: Vec<PartContactEvent>,
    pub(super) impacts: Vec<ContactGeometry>,
    pub(super) last_pushes: FxHashMap<(u64, u64), f32>,
    pub(super) impact_prev_pushes: FxHashMap<(u64, u64), f32>,
    pub(super) impact_now: FxHashMap<(u64, u64), (f32, Vec3)>,
    pub(super) impact_touching: FxHashSet<(u64, u64)>,
    pub(super) impact_hits: Vec<(ColliderHandle, ColliderHandle, f32, Vec3)>,
    pub(super) sync_ids: Vec<InstanceId>,
    pub(super) fresh_parts: Vec<u64>,
    pub(super) queued_impulses: Vec<QueuedImpulse>,
    pub(super) kinematic_targets:
        std::collections::HashMap<InstanceId, (RigidBodyHandle, Isometry<Real>), BuildIdHasher>,
    pub(super) gravity_vector: Vec3,
    pub(super) gravity_fields: Vec<GravityFieldSample>,
    pub(super) field_bodies: FxHashSet<RigidBodyHandle>,
    pub(crate) accumulator: f32,
    pub(crate) motion: RenderMotion,
    pub(super) collision_revision: u64,
    pub(super) anchor: RigidBodyHandle,
    pub(super) track_impacts: bool,
    pub(super) tuning: PhysicsTuning,
    pub(super) terrain: TerrainBodies,
    pub(super) entity_bodies: crate::physics::entities::EntityBodies,
}

impl Default for PhysicsWorld {
    fn default() -> Self {
        let mut bodies = RigidBodySet::new();
        let anchor = bodies.insert(RigidBodyBuilder::fixed().build());

        Self {
            pipeline: PhysicsPipeline::new(),
            islands: IslandManager::new(),
            broad_phase: SceneBroadPhase::default(),
            narrow_phase: NarrowPhase::new(),
            bodies,
            colliders: ColliderSet::new(),
            impulse_joints: ImpulseJointSet::new(),
            multibody_joints: MultibodyJointSet::new(),
            ccd: CCDSolver::new(),
            entries: Default::default(),
            joint_entries: BTreeMap::new(),
            bodies_rebuilt: false,
            scene_revision: None,
            still_steps: 0,
            collider_objects: Default::default(),
            limb_shapes: Default::default(),
            dynamic_entries: Vec::new(),
            water_regions: Vec::new(),
            body_set_dirty: true,
            water_entries: Vec::new(),
            waters: Vec::new(),
            pool_waves: FxHashMap::default(),
            remote_entries: Vec::new(),
            loose_entries: Vec::new(),
            entry_lists_dirty: true,
            constraint_entries: Default::default(),
            driven_constraints: Vec::new(),
            water_submersion: BTreeMap::new(),
            water_impacts: Vec::new(),
            active_contacts: Vec::new(),
            contact_scratch: Vec::new(),
            contact_candidates: Vec::new(),
            contact_events: Vec::new(),
            impacts: Vec::new(),
            last_pushes: FxHashMap::default(),
            impact_prev_pushes: FxHashMap::default(),
            impact_now: FxHashMap::default(),
            impact_touching: FxHashSet::default(),
            impact_hits: Vec::new(),
            sync_ids: Vec::new(),
            fresh_parts: Vec::new(),
            queued_impulses: Vec::new(),
            kinematic_targets: Default::default(),
            gravity_vector: Vec3::new(0.0, -DEFAULT_GRAVITY, 0.0),
            gravity_fields: Vec::new(),
            field_bodies: Default::default(),
            accumulator: 0.0,
            motion: RenderMotion::default(),
            collision_revision: u64::MAX,
            anchor,
            track_impacts: false,
            tuning: PhysicsTuning::default(),
            terrain: Default::default(),
            entity_bodies: Default::default(),
        }
    }
}
