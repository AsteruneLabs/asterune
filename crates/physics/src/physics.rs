mod bodies;
mod broad_phase;
mod buoyancy;
mod constants;
mod constraints;
mod contacts;
mod entities;
mod impulses;
mod limbs;
mod step;
mod terrain;
mod types;
mod workers;
use std::collections::BTreeMap;

use asterune_runtime::physics::data::*;
use asterune_runtime::physics::{PhysicsBackend, PhysicsFactory};
use glam::Vec3;
use rapier3d::prelude::{Group, InteractionGroups};

use crate::entities::Entities;
use crate::instance::{GravityFieldSample, InstanceArena, InstanceId, JointComponent};
use asterune_runtime::world::water::Waters;

use crate::world::ground::Ground;
use crate::world::{CollisionGroups, SimulationAuthority};
use types::PhysicsWorld;

fn interaction_for(collision: &CollisionGroups, group: &str) -> InteractionGroups {
    let (membership, filter) = collision.interaction_masks(group);
    InteractionGroups::new(
        Group::from_bits_truncate(membership),
        Group::from_bits_truncate(filter),
    )
}

inventory::submit! {
    PhysicsFactory {
        new_world: || Box::new(PhysicsWorld::default()),
        start_workers: workers::start_physics_workers,
    }
}

impl PhysicsBackend for PhysicsWorld {
    fn motion(&self) -> Option<&RenderMotion> {
        Some(&self.motion)
    }

    fn accumulator(&self) -> f32 {
        self.accumulator
    }

    fn terrain_collider_count(&self) -> usize {
        self.terrain_collider_count()
    }

    fn entry_lists_match_a_rebuild(&self) -> bool {
        self.entry_lists_match_a_rebuild()
    }

    fn has_body(&self, part_id: u64) -> bool {
        self.has_body(part_id)
    }

    fn body_state(&self, part_id: u64) -> Option<asterune_runtime::physics::BodyState> {
        self.body_state(part_id)
    }

    fn body_count(&self) -> usize {
        self.body_count()
    }

    fn sleeping_body_count(&self) -> usize {
        self.sleeping_body_count()
    }

    fn entity_collider_cells(&self) -> usize {
        self.entity_collider_cells()
    }

    fn drain_water_impacts(&mut self) -> Vec<(Vec3, f32)> {
        self.drain_water_impacts()
    }

    fn drain_contact_events(&mut self) -> Vec<PartContactEvent> {
        self.drain_contact_events()
    }

    fn drain_impacts(&mut self) -> Vec<ContactGeometry> {
        std::mem::take(&mut self.impacts)
    }

    fn contact_geometry(&self, first: u64, second: u64) -> Option<ContactGeometry> {
        self.contact_geometry(first, second)
    }

    fn contacts_of(&self, part: u64) -> Vec<ContactGeometry> {
        self.contacts_of(part)
    }

    fn diagnostics(&self) -> BTreeMap<u64, BodyDiagnostics> {
        self.diagnostics()
    }

    fn constraint_reading(&self, binding: &ConstraintBinding) -> Option<ConstraintReading> {
        self.constraint_reading(binding)
    }

    fn velocity_at_point(&self, part: u64, point: Vec3) -> Option<Vec3> {
        self.velocity_at_point(part, point)
    }

    fn queue_impulse(&mut self, impulse: QueuedImpulse) {
        self.queue_impulse(impulse)
    }

    fn set_gravity(&mut self, gravity: Vec3, fields: Vec<GravityFieldSample>) {
        self.set_gravity(gravity, fields)
    }

    fn set_tuning(&mut self, tuning: PhysicsTuning) {
        self.set_tuning(tuning)
    }

    fn sync_entity_colliders(&mut self, entities: &Entities) {
        self.sync_entity_colliders(entities)
    }

    fn sync_ground(&mut self, ground: Option<Ground>) {
        self.terrain.set_ground(ground);
    }

    fn sync_waters(&mut self, waters: &Waters) {
        self.waters.clear();
        self.waters.extend(
            waters
                .bodies()
                .map(|body| (std::sync::Arc::clone(&body.surface), body.waves.clone())),
        );
        self.pool_waves.clear();
        self.pool_waves.extend(waters.pools().cloned());
    }

    fn step(
        &mut self,
        scene: &asterune_runtime::physics::PhysicsScene,
        instances: &mut InstanceArena,
        gravity: f32,
        elapsed: f32,
        joints: &[(InstanceId, JointComponent)],
        changed_joints: &[usize],
        joints_rebuilt: bool,
        constraints: &[ConstraintBinding],
        links: &[PartLinkBinding],
        collision: &CollisionGroups,
        authority: SimulationAuthority,
    ) {
        self.step(
            scene,
            instances,
            gravity,
            elapsed,
            joints,
            changed_joints,
            joints_rebuilt,
            constraints,
            links,
            collision,
            authority,
        );
    }
}
