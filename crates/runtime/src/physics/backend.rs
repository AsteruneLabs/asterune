use std::collections::BTreeMap;

use glam::Vec3;

use crate::instance::{GravityFieldSample, InstanceArena, InstanceId, JointComponent};
use crate::physics::data::{
    BodyDiagnostics, ConstraintBinding, ConstraintReading, ContactGeometry, PartContactEvent,
    PartLinkBinding, PhysicsTuning, QueuedImpulse, RenderMotion,
};
use crate::world::{CollisionGroups, SimulationAuthority};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyState {
    Fixed,
    Kinematic,
    Asleep,
    Awake,
}

#[doc(hidden)]
pub trait PhysicsBackend: Send + Sync {
    fn motion(&self) -> Option<&RenderMotion> {
        None
    }

    fn accumulator(&self) -> f32 {
        0.0
    }

    fn terrain_collider_count(&self) -> usize {
        0
    }

    fn entry_lists_match_a_rebuild(&self) -> bool {
        false
    }

    fn has_body(&self, _part_id: u64) -> bool {
        false
    }

    fn body_state(&self, _part_id: u64) -> Option<BodyState> {
        None
    }

    fn body_count(&self) -> usize {
        0
    }

    fn sleeping_body_count(&self) -> usize {
        0
    }

    fn entity_collider_cells(&self) -> usize {
        0
    }

    fn drain_water_impacts(&mut self) -> Vec<(Vec3, f32)> {
        Vec::new()
    }

    fn drain_contact_events(&mut self) -> Vec<PartContactEvent> {
        Vec::new()
    }

    fn drain_impacts(&mut self) -> Vec<ContactGeometry> {
        Vec::new()
    }

    fn contact_geometry(&self, _first: u64, _second: u64) -> Option<ContactGeometry> {
        None
    }

    fn contacts_of(&self, _part: u64) -> Vec<ContactGeometry> {
        Vec::new()
    }

    fn diagnostics(&self) -> BTreeMap<u64, BodyDiagnostics> {
        BTreeMap::new()
    }

    fn constraint_reading(&self, _binding: &ConstraintBinding) -> Option<ConstraintReading> {
        None
    }

    fn velocity_at_point(&self, _part: u64, _point: Vec3) -> Option<Vec3> {
        None
    }

    fn queue_impulse(&mut self, _impulse: QueuedImpulse) {}

    fn set_gravity(&mut self, _gravity: Vec3, _fields: Vec<GravityFieldSample>) {}

    fn set_tuning(&mut self, _tuning: PhysicsTuning) {}

    fn sync_entity_colliders(&mut self, _entities: &crate::entities::Entities) {}

    fn sync_ground(&mut self, _ground: Option<crate::world::ground::Ground>) {}

    fn sync_waters(&mut self, _waters: &crate::world::water::Waters) {}

    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        _scene: &crate::physics::PhysicsScene,
        _instances: &mut InstanceArena,
        _gravity: f32,
        _elapsed: f32,
        _joints: &[(InstanceId, JointComponent)],
        _changed_joints: &[usize],
        _joints_rebuilt: bool,
        _constraints: &[ConstraintBinding],
        _links: &[PartLinkBinding],
        _collision: &CollisionGroups,
        _authority: SimulationAuthority,
    ) {
    }
}

struct Absent;
impl PhysicsBackend for Absent {}

#[doc(hidden)]
pub struct PhysicsFactory {
    pub new_world: fn() -> Box<dyn PhysicsBackend>,
    pub start_workers: fn(&'static str),
}

inventory::collect!(PhysicsFactory);

fn factory() -> Option<&'static PhysicsFactory> {
    inventory::iter::<PhysicsFactory>.into_iter().next()
}

pub(crate) fn enabled() -> bool {
    factory().is_some()
}

pub(crate) fn new_physics_world() -> Box<dyn PhysicsBackend> {
    factory().map_or_else(
        || Box::new(Absent) as Box<_>,
        |factory| (factory.new_world)(),
    )
}

pub fn start_physics_workers(name: &'static str) {
    if let Some(factory) = factory() {
        (factory.start_workers)(name);
    }
}
