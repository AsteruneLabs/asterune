use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};

use asterune_runtime::physics::{BodyDesc, ColliderDesc, Element, PhysicsScene};
use glam::{Quat, Vec3};
use rapier3d::na::{Quaternion, UnitQuaternion};
use rapier3d::prelude::*;

use crate::instance;
use crate::instance::object::{KinematicTarget, Shape};
use crate::instance::{GravityFieldSample, InstanceId};
use crate::physics::buoyancy::{WaterRegion, buoyancy_samples};
use crate::physics::constants::{
    CCD_MOTION_RATIO, DEFAULT_WATER_VISCOSITY, MAX_BODY_SPEED, MAX_BODY_SPIN, PHYSICS_DT,
    SLEEP_ANGULAR_NUMERATOR, SLEEP_LINEAR_THRESHOLD, SLEEP_TIME, WATER_BOB_RESPONSE,
    WATER_CURRENT_RESPONSE, WATER_DENSITY, WORLD_BOUND,
};
use crate::physics::contacts::encode_contact_properties;
use crate::physics::types::{
    BodyDiagnostics, BodyEntry, ContactGeometry, EntryKind, PartContactEvent, PartContactState,
    PhysicsTuning, PhysicsWorld, SyncedState,
};
use crate::world::{CollisionGroups, DEFAULT_GRAVITY, SimulationAuthority, part_collision_shape};

const MASSLESS_DENSITY_SCALE: f32 = 1.0e-6;

fn structure_key(
    kind: EntryKind,
    remote: bool,
    body: Option<&BodyDesc>,
    colliders: &[&ColliderDesc],
) -> u64 {
    let mut hasher = rustc_hash::FxHasher::default();
    (kind as u8, remote).hash(&mut hasher);
    if let Some(body) = body {
        (body.mass.to_bits(), body.massless, body.mass_from_colliders).hash(&mut hasher);
    }
    for collider in colliders {
        collider.id.hash(&mut hasher);
        let local = if body.is_some() {
            collider.local
        } else {
            Default::default()
        };
        local
            .position
            .to_array()
            .map(f32::to_bits)
            .hash(&mut hasher);
        local
            .rotation
            .to_array()
            .map(f32::to_bits)
            .hash(&mut hasher);
        collider.config.hash(&mut hasher);
    }
    hasher.finish()
}

impl PhysicsWorld {
    pub(super) fn refresh_entry_lists(&mut self) {
        if !self.entry_lists_dirty {
            return;
        }
        self.entry_lists_dirty = false;
        self.water_entries.clear();
        self.remote_entries.clear();
        self.loose_entries.clear();
        for (id, entry) in &self.entries {
            let (water, remote, loose) = Self::lists_of(&entry.synced);
            if water {
                self.water_entries.push(*id);
            }
            if remote {
                self.remote_entries.push(*id);
            }
            if loose {
                self.loose_entries.push(*id);
            }
        }
        self.water_entries.sort_unstable();
        self.remote_entries.sort_unstable();
        self.loose_entries.sort_unstable();
    }

    fn lists_of(synced: &SyncedState) -> (bool, bool, bool) {
        (
            synced.water,
            synced.remote,
            synced.remote || synced.kind != EntryKind::Static,
        )
    }

    pub(crate) fn entry_lists_match_a_rebuild(&self) -> bool {
        let mut lists = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (id, entry) in &self.entries {
            let (water, remote, loose) = Self::lists_of(&entry.synced);
            if water {
                lists.0.push(*id);
            }
            if remote {
                lists.1.push(*id);
            }
            if loose {
                lists.2.push(*id);
            }
            if let Some(body) = entry.body.filter(|body| self.bodies[*body].is_dynamic()) {
                lists.3.push((*id, body));
            }
        }
        lists.0.sort_unstable();
        lists.1.sort_unstable();
        lists.2.sort_unstable();
        lists.3.sort_unstable_by_key(|(id, _)| *id);
        self.water_entries == lists.0
            && self.remote_entries == lists.1
            && self.loose_entries == lists.2
            && self.dynamic_entries == lists.3
    }

    pub(super) fn refresh_body_set(&mut self) {
        self.water_regions.clear();
        for index in 0..self.water_entries.len() {
            let Some(entry) = self.entries.get(&self.water_entries[index]) else {
                continue;
            };
            let boxed = matches!(entry.synced.shape, Shape::Block | Shape::Truss);
            let shape = entry
                .colliders
                .first()
                .filter(|_| !boxed)
                .and_then(|(_, handle, _)| self.colliders.get(*handle))
                .map(|collider| {
                    let local = collider.position_wrt_parent().copied().unwrap_or_default();
                    (collider.shared_shape().clone(), local)
                });
            self.water_regions.push(WaterRegion::new(
                entry.synced.position,
                entry.synced.rotation,
                entry.synced.size.abs() * 0.5,
                entry.synced.velocity,
                shape,
                self.pool_waves.get(&self.water_entries[index]).cloned(),
            ));
        }
        self.water_regions.extend(
            self.waters
                .iter()
                .filter(|(surface, _)| !surface.is_empty())
                .map(|(surface, waves)| {
                    WaterRegion::over_ground(std::sync::Arc::clone(surface), waves.clone())
                }),
        );
        if !self.body_set_dirty {
            return;
        }
        self.body_set_dirty = false;
        self.dynamic_entries.clear();
        self.dynamic_entries
            .extend(self.entries.iter().filter_map(|(id, entry)| {
                let body = entry.body.filter(|body| self.bodies[*body].is_dynamic())?;
                Some((*id, body))
            }));
        self.dynamic_entries.sort_unstable_by_key(|(id, _)| *id);
    }

    pub(super) fn clear_forces(&mut self) {
        for (_, handle) in &self.dynamic_entries {
            if let Some(body) = self.bodies.get_mut(*handle) {
                body.reset_forces(false);
                body.reset_torques(false);
            }
        }
    }

    pub(crate) fn set_gravity(&mut self, gravity: Vec3, fields: Vec<GravityFieldSample>) {
        self.gravity_vector = if gravity.is_finite() {
            gravity
        } else {
            Vec3::new(0.0, -DEFAULT_GRAVITY, 0.0)
        };
        self.gravity_fields = fields;
    }

    pub(super) fn apply_gravity_fields(&mut self) {
        if self.gravity_fields.is_empty() && self.field_bodies.is_empty() {
            return;
        }
        let world = self.gravity_vector;
        let mut pulled = rustc_hash::FxHashSet::default();
        for index in 0..self.dynamic_entries.len() {
            let (id, handle) = self.dynamic_entries[index];
            let scale = self
                .entries
                .get(&id)
                .map_or(1.0, |entry| entry.synced.gravity_scale);
            let Some(body) = self.bodies.get_mut(handle) else {
                continue;
            };
            if !body.is_dynamic() {
                continue;
            }
            let center = body.center_of_mass();
            let gravity = instance::gravity_at(
                world,
                &self.gravity_fields,
                Vec3::new(center.x, center.y, center.z),
            );
            if (gravity - world).length_squared() < 1e-6 {
                if self.field_bodies.contains(&handle) {
                    body.set_gravity_scale(scale, true);
                }
                continue;
            }
            pulled.insert(handle);
            body.set_gravity_scale(0.0, false);
            let force = gravity * body.mass() * scale;
            body.add_force(vector![force.x, force.y, force.z], true);
        }
        self.field_bodies = pulled;
    }

    pub(super) fn apply_buoyancy(&mut self, gravity: f32) {
        if self.water_regions.is_empty() && self.water_submersion.is_empty() {
            return;
        }
        let viscosity = self.tuning.water_viscosity / DEFAULT_WATER_VISCOSITY;
        for index in 0..self.dynamic_entries.len() {
            let (id, handle) = self.dynamic_entries[index];
            let Some((rotation, shape, size, offset, volume)) =
                self.entries.get(&id).map(|entry| {
                    (
                        entry.synced.rotation,
                        entry.synced.shape,
                        entry.synced.size,
                        entry.synced.size_offset,
                        entry.volume,
                    )
                })
            else {
                continue;
            };
            let body = &mut self.bodies[handle];
            let translation = body.translation();
            let turn = body.rotation();
            let turn = Quat::from_xyzw(turn.i, turn.j, turn.k, turn.w);
            let center = Vec3::new(translation.x, translation.y, translation.z) + turn * offset;
            let samples = buoyancy_samples(center, rotation, shape, size, &self.water_regions);
            let fraction = samples.iter().map(|sample| sample.ratio).sum::<f32>();
            let previous_fraction = if fraction > 0.0 {
                self.water_submersion.insert(id, fraction).unwrap_or(0.0)
            } else {
                self.water_submersion.remove(&id).unwrap_or(0.0)
            };
            if previous_fraction <= 0.001
                && fraction > 0.001
                && body.linvel().y < -1.0
                && self.water_impacts.len()
                    < asterune_runtime::physics::constants::WATER_IMPACTS_KEPT
            {
                self.water_impacts.push((center, -body.linvel().y));
            }
            if fraction <= 0.0 {
                continue;
            }
            let mass = body.mass();
            let linear_velocity = *body.linvel();
            let angular_velocity = *body.angvel();
            let body_center = *body.center_of_mass();
            for sample in samples.iter() {
                if sample.ratio <= 0.0 {
                    continue;
                }
                let buoyancy = WATER_DENSITY * volume * sample.ratio * gravity;
                let point = point![sample.point.x, sample.point.y, sample.point.z];
                body.add_force_at_point(vector![0.0, buoyancy, 0.0], point, true);

                let arm = point - body_center;
                let point_velocity = linear_velocity + angular_velocity.cross(&arm);
                let relative = vector![
                    sample.water_velocity.x - point_velocity.x,
                    sample.water_velocity.y - point_velocity.y,
                    sample.water_velocity.z - point_velocity.z,
                ];
                let mut drag = relative * (WATER_CURRENT_RESPONSE * sample.ratio);
                drag.y += relative.y * WATER_BOB_RESPONSE * sample.cut;
                let drag = drag * (mass * viscosity);
                body.add_force_at_point(drag, point, true);
            }
        }
    }

    pub(super) fn set_track_impacts(&mut self, enabled: bool) {
        if self.track_impacts == enabled {
            return;
        }
        self.track_impacts = enabled;
        self.disturb();
        let events = if enabled {
            ActiveEvents::CONTACT_FORCE_EVENTS
        } else {
            ActiveEvents::empty()
        };
        let mut objects: Vec<ColliderHandle> = self.collider_objects.keys().copied().collect();
        objects.sort_unstable_by_key(|handle| handle.into_raw_parts());
        for handle in objects {
            if let Some(collider) = self.colliders.get_mut(handle) {
                collider.set_active_events(events);
            }
        }
        self.last_pushes.clear();
        if enabled {
            let touching = self.active_contacts.iter().map(|(pair, _)| *pair);
            self.last_pushes
                .extend(touching.map(|pair| (pair, f32::INFINITY)));
        } else {
            self.impacts.clear();
            self.fresh_parts.clear();
        }
    }

    pub(crate) fn set_tuning(&mut self, tuning: PhysicsTuning) {
        if self.tuning == tuning {
            return;
        }
        let sleeping_changed = self.tuning.allow_sleep != tuning.allow_sleep;
        self.tuning = tuning;
        self.disturb();
        if !sleeping_changed {
            return;
        }
        for index in 0..self.dynamic_entries.len() {
            let (id, handle) = self.dynamic_entries[index];
            let size = self.entries.get(&id).map(|entry| entry.synced.size);
            let Some(body) = self.bodies.get_mut(handle) else {
                continue;
            };
            let activation = body.activation_mut();
            if tuning.allow_sleep {
                activation.normalized_linear_threshold = SLEEP_LINEAR_THRESHOLD;
                activation.angular_threshold = SLEEP_ANGULAR_NUMERATOR
                    / (size.map_or(0.28, |size| size.length() * 0.5)).max(0.028);
                activation.time_until_sleep = SLEEP_TIME;
            } else {
                activation.normalized_linear_threshold = -1.0;
                activation.angular_threshold = -1.0;
                body.wake_up(true);
            }
        }
    }

    fn remove_entry(&mut self, id: InstanceId) {
        self.water_submersion.remove(&id);
        if let Some(entry) = self.entries.remove(&id) {
            for (_, collider, _) in &entry.colliders {
                self.collider_objects.remove(collider);
            }
            self.remove_solver(&entry);
            self.bodies_rebuilt = true;
            self.refile(id);
        }
    }

    fn refile(&mut self, id: InstanceId) {
        let entry = self.entries.get(&id);
        let at = self
            .dynamic_entries
            .partition_point(|(other, _)| *other < id);
        if self
            .dynamic_entries
            .get(at)
            .is_some_and(|(other, _)| *other == id)
        {
            self.dynamic_entries.remove(at);
        }
        if let Some(body) = entry
            .and_then(|entry| entry.body)
            .filter(|body| self.bodies[*body].is_dynamic())
        {
            self.dynamic_entries.insert(at, (id, body));
        }
        if self.entry_lists_dirty {
            return;
        }
        let belongs = entry.map_or((false, false, false), |entry| Self::lists_of(&entry.synced));
        for (list, belongs) in [
            (&mut self.water_entries, belongs.0),
            (&mut self.remote_entries, belongs.1),
            (&mut self.loose_entries, belongs.2),
        ] {
            match (list.binary_search(&id), belongs) {
                (Ok(at), false) => {
                    list.remove(at);
                }
                (Err(at), true) => list.insert(at, id),
                _ => {}
            }
        }
    }

    pub(super) fn sync_scene(
        &mut self,
        scene: &PhysicsScene,
        collision: &CollisionGroups,
        authority: SimulationAuthority,
    ) {
        let mut ids = std::mem::take(&mut self.sync_ids);
        ids.clear();
        let incremental = if let Some(revision) = self.scene_revision
            && let Some(changed) = scene.changed_since(revision)
        {
            ids.extend(changed.map(Element::id));
            true
        } else {
            false
        };
        if !incremental {
            self.bodies_rebuilt = true;
            self.body_set_dirty = true;
            self.entry_lists_dirty = true;
            let live: HashSet<InstanceId> = scene
                .bodies()
                .map(|body| body.id)
                .chain(scene.colliders().filter(|c| c.body.is_none()).map(|c| c.id))
                .collect();
            let mut stale: Vec<InstanceId> = self
                .entries
                .keys()
                .filter(|id| !live.contains(id))
                .copied()
                .collect();
            stale.sort_unstable();
            for id in stale {
                self.remove_entry(id);
            }
            ids.extend(
                scene.bodies().map(|body| body.id).chain(
                    scene
                        .colliders()
                        .filter(|collider| collider.body.is_none())
                        .map(|collider| collider.id),
                ),
            );
        }
        self.scene_revision = Some(scene.revision());
        ids.sort_unstable();
        ids.dedup();
        let mut colliders: Vec<&ColliderDesc> = Vec::new();
        for &id in &ids {
            if let Some(body) = scene.body(id) {
                colliders.clear();
                colliders.extend(scene.body_colliders(id));
                if Self::skips_relayed_rig(body, &colliders, authority) {
                    self.remove_entry(id);
                } else {
                    self.sync_element(id, Some(body), &colliders, collision, authority);
                }
            } else if let Some(collider) = scene.collider(id).filter(|c| c.body.is_none()) {
                self.sync_element(id, None, &[collider], collision, authority);
            } else {
                self.remove_entry(id);
            }
        }
        self.sync_ids = ids;
    }

    fn skips_relayed_rig(
        body: &BodyDesc,
        colliders: &[&ColliderDesc],
        authority: SimulationAuthority,
    ) -> bool {
        authority == SimulationAuthority::Server
            && body.target == KinematicTarget::Rig
            && colliders.iter().all(|collider| !collider.solid)
    }

    fn sync_element(
        &mut self,
        id: InstanceId,
        body: Option<&BodyDesc>,
        colliders: &[&ColliderDesc],
        collision: &CollisionGroups,
        authority: SimulationAuthority,
    ) {
        let kind = match body {
            None => EntryKind::Static,
            Some(body) if body.dynamic() => EntryKind::Dynamic,
            Some(body) if body.target == KinematicTarget::Rig => EntryKind::Rig,
            Some(_) => EntryKind::Kinematic,
        };
        let remote =
            body.is_some_and(|body| body.dynamic() && !authority.simulates(body.network_owner));
        let (position, rotation, size, shape) = match body {
            Some(body) => (
                body.world.position,
                body.world.rotation,
                body.half_extent * 2.0,
                Shape::Block,
            ),
            None => {
                let collider = colliders[0];
                (
                    collider.world.position,
                    collider.world.rotation,
                    collider.shape.size,
                    collider.shape.shape,
                )
            }
        };
        let state = SyncedState {
            position,
            rotation,
            size,
            size_offset: body.map_or(Vec3::ZERO, |body| body.bounds_center),
            shape,
            kind,
            remote,
            water: body.is_none() && colliders.iter().any(|collider| collider.water),
            velocity: body.map_or_else(
                || {
                    colliders
                        .first()
                        .map_or(Vec3::ZERO, |collider| collider.surface_velocity)
                },
                |body| body.linear_velocity,
            ),
            rot_velocity: body.map_or(Vec3::ZERO, |body| body.angular_velocity),
            gravity_scale: body.map_or(1.0, |body| body.gravity_scale),
            structure: structure_key(kind, remote, body, colliders),
        };
        let rebuild = self
            .entries
            .get(&id)
            .is_none_or(|entry| entry.synced.structure != state.structure);
        if rebuild {
            self.build_entry(id, body, colliders, state, collision);
            return;
        }
        let groups_changed = {
            let entry = &self.entries[&id];
            entry
                .colliders
                .iter()
                .zip(colliders)
                .any(|((_, _, group), collider)| group != collider.collision_group())
        };
        if groups_changed {
            let entry = self.entries.get_mut(&id).expect("held");
            for ((_, handle, group), collider) in entry.colliders.iter_mut().zip(colliders) {
                *group = collider.collision_group().to_owned();
                self.colliders[*handle]
                    .set_collision_groups(crate::physics::interaction_for(collision, group));
            }
        }
        let entry = self.entries.get_mut(&id).expect("held");
        if entry.synced == state {
            return;
        }
        let Some(body) = entry.body else {
            if entry.synced.position != state.position || entry.synced.rotation != state.rotation {
                let from = isometry(entry.synced.position, entry.synced.rotation);
                let to = isometry(state.position, state.rotation);
                for (_, handle, _) in &entry.colliders {
                    if let Some(collider) = self.colliders.get_mut(*handle) {
                        let local = from.inverse() * collider.position();
                        collider.set_position(to * local);
                    }
                }
            }
            entry.synced = state;
            return;
        };
        let rigid = &mut self.bodies[body];
        if state.kind == EntryKind::Dynamic {
            let (hard, soft) = ccd_for(state.size, state.velocity, state.rot_velocity);
            rigid.enable_ccd(hard);
            rigid.set_soft_ccd_prediction(soft);
        }
        let moved =
            entry.synced.position != state.position || entry.synced.rotation != state.rotation;
        if moved {
            let pose = isometry(state.position, state.rotation);
            if rigid.body_type() == RigidBodyType::KinematicPositionBased {
                self.kinematic_targets.insert(id, (body, pose));
            } else {
                rigid.set_position(pose, true);
            }
        }
        if entry.synced.velocity != state.velocity && state.kind != EntryKind::Rig {
            let velocity = finite_or_zero(state.velocity);
            rigid.set_linvel(vector![velocity.x, velocity.y, velocity.z], true);
        }
        if entry.synced.rot_velocity != state.rot_velocity && state.kind != EntryKind::Rig {
            let spin = finite_or_zero(state.rot_velocity);
            rigid.set_angvel(vector![spin.x, spin.y, spin.z], true);
        }
        if entry.synced.gravity_scale != state.gravity_scale {
            rigid.set_gravity_scale(state.gravity_scale, false);
            rigid.wake_up(true);
        }
        entry.synced = state;
        if moved && entry.synced.kind == EntryKind::Static {
            let partners: Vec<RigidBodyHandle> = self
                .impulse_joints
                .attached_joints(body)
                .map(|(first, second, _, _)| if first == body { second } else { first })
                .collect();
            for partner in partners {
                if let Some(partner) = self.bodies.get_mut(partner) {
                    partner.wake_up(true);
                }
            }
        }
    }

    pub(super) fn pin_remote_bodies(&mut self) {
        for id in &self.remote_entries {
            let Some(entry) = self.entries.get(id) else {
                continue;
            };
            let Some(body) = entry.body else {
                continue;
            };
            let body = &mut self.bodies[body];
            let pose = isometry(entry.synced.position, entry.synced.rotation);
            if *body.position() != pose {
                body.set_position(pose, false);
            }
            let velocity = finite_or_zero(entry.synced.velocity).clamp_length_max(MAX_BODY_SPEED);
            body.set_linvel(vector![velocity.x, velocity.y, velocity.z], false);
            let spin = finite_or_zero(entry.synced.rot_velocity).clamp_length_max(MAX_BODY_SPIN);
            body.set_angvel(vector![spin.x, spin.y, spin.z], false);
        }
    }

    fn build_entry(
        &mut self,
        id: InstanceId,
        body: Option<&BodyDesc>,
        colliders: &[&ColliderDesc],
        state: SyncedState,
        collision: &CollisionGroups,
    ) {
        self.bodies_rebuilt = true;
        if let Some(old) = self.entries.remove(&id) {
            for (_, collider, _) in &old.colliders {
                self.collider_objects.remove(collider);
            }
            self.remove_solver(&old);
        }
        let size = state.size.max(Vec3::splat(0.001));
        let builder = match state.kind {
            EntryKind::Static => RigidBodyBuilder::fixed(),
            EntryKind::Dynamic if state.remote => RigidBodyBuilder::kinematic_velocity_based(),
            EntryKind::Rig | EntryKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
            EntryKind::Dynamic => {
                let (hard, soft) = ccd_for(state.size, state.velocity, state.rot_velocity);
                RigidBodyBuilder::dynamic()
                    .ccd_enabled(hard)
                    .soft_ccd_prediction(soft)
                    .can_sleep(true)
            }
        };
        let velocity = finite_or_zero(state.velocity);
        let spin = finite_or_zero(state.rot_velocity);
        let mut rigid_body = builder
            .gravity_scale(state.gravity_scale)
            .position(isometry(state.position, state.rotation))
            .linvel(vector![velocity.x, velocity.y, velocity.z])
            .angvel(vector![spin.x, spin.y, spin.z])
            .user_data(u128::from(id))
            .build();
        if state.kind == EntryKind::Dynamic {
            let activation = rigid_body.activation_mut();
            activation.normalized_linear_threshold = SLEEP_LINEAR_THRESHOLD;
            activation.angular_threshold =
                SLEEP_ANGULAR_NUMERATOR / (size.length() * 0.5).max(0.028);
            activation.time_until_sleep = SLEEP_TIME;
        }
        let from_colliders: f32 = colliders.iter().map(|collider| collider.mass()).sum();
        let mass_scale = match body {
            Some(body) if body.massless => MASSLESS_DENSITY_SCALE,
            Some(body) if !body.mass_from_colliders && from_colliders > 0.0 => {
                body.mass / from_colliders
            }
            _ => 1.0,
        };
        if let Some(body) = body
            && state.kind == EntryKind::Dynamic
            && from_colliders <= 0.0
        {
            let radius = (size.length() * 0.5).max(0.05);
            let mass = if body.massless {
                MASSLESS_DENSITY_SCALE
            } else {
                body.mass.max(1.0e-3)
            };
            rigid_body.set_additional_mass_properties(
                MassProperties::from_ball(
                    mass / ((4.0 / 3.0) * std::f32::consts::PI * radius.powi(3)),
                    radius,
                ),
                false,
            );
        }
        let handle = (state.kind != EntryKind::Static).then(|| self.bodies.insert(rigid_body));
        let mut held = Vec::with_capacity(colliders.len());
        let mut volume = 0.0;
        for collider in colliders {
            let physical = collider.physical;
            let (shape, local_rotation) = part_collision_shape(
                collider.shape.shape,
                collider.shape.size.max(Vec3::splat(0.001)),
                collider.shape.exact.as_ref(),
            );
            let movement = body.and_then(|body| body.movement);
            let shape = match movement {
                Some(_) => self.limb_shapes.felt(shape),
                None => shape,
            };
            let measured = shape.mass_properties(1.0).mass();
            let density = if collider.mass() > 0.0 && measured.is_finite() && measured > 1.0e-6 {
                collider.mass() / measured * mass_scale
            } else {
                0.0
            };
            if collider.solid && !collider.massless {
                volume += collider.volume;
            }
            let local = if body.is_some() {
                collider.local
            } else {
                Default::default()
            };
            let group = collider.collision_group().to_owned();
            let custom_weights = (physical.friction_weight - 1.0).abs() > f32::EPSILON
                || (physical.elasticity_weight - 1.0).abs() > f32::EPSILON;
            let mut builder = ColliderBuilder::new(shape)
                .density(density)
                .friction(physical.friction)
                .restitution(physical.elasticity)
                .friction_combine_rule(CoefficientCombineRule::Average)
                .restitution_combine_rule(CoefficientCombineRule::Average)
                .active_hooks(if custom_weights {
                    ActiveHooks::MODIFY_SOLVER_CONTACTS
                } else {
                    ActiveHooks::empty()
                })
                .active_events(if self.track_impacts {
                    ActiveEvents::CONTACT_FORCE_EVENTS
                } else {
                    ActiveEvents::empty()
                })
                .contact_force_event_threshold(crate::physics::contacts::impact_force_threshold())
                .user_data(encode_contact_properties(physical))
                .collision_groups(crate::physics::interaction_for(collision, &group))
                .sensor(!collider.solid || body.is_some_and(|body| !body.pushes()))
                .position(isometry(local.position, local.rotation * local_rotation));
            if state.kind == EntryKind::Static {
                builder = builder.mass_properties(MassProperties::default());
            }
            if let Some(movement) = movement {
                builder = builder
                    .active_hooks(ActiveHooks::FILTER_INTERSECTION_PAIR)
                    .user_data(crate::physics::contacts::rig_user_data(movement));
            }
            if state.remote || state.kind != EntryKind::Dynamic {
                builder = builder.active_collision_types(
                    ActiveCollisionTypes::default()
                        | ActiveCollisionTypes::KINEMATIC_FIXED
                        | ActiveCollisionTypes::KINEMATIC_KINEMATIC,
                );
            }
            let solver = match handle {
                Some(handle) => {
                    self.colliders
                        .insert_with_parent(builder.build(), handle, &mut self.bodies)
                }
                None => self.colliders.insert(
                    builder
                        .position(isometry(state.position, state.rotation * local_rotation))
                        .build(),
                ),
            };
            self.collider_objects.insert(solver, collider.id);
            self.fresh_parts.push(collider.id);
            held.push((collider.id, solver, group));
        }
        self.entries.insert(
            id,
            BodyEntry {
                body: handle,
                colliders: held,
                synced: state,
                volume,
            },
        );
        self.refile(id);
    }

    fn remove_solver(&mut self, entry: &BodyEntry) {
        match entry.body {
            Some(body) => self.remove_body(body),
            None => {
                for (_, collider, _) in &entry.colliders {
                    self.colliders
                        .remove(*collider, &mut self.islands, &mut self.bodies, true);
                }
            }
        }
    }

    pub(super) fn joint_body(&mut self, id: InstanceId) -> Option<RigidBodyHandle> {
        let entry = self.entries.get(&id)?;
        if let Some(body) = entry.body {
            return Some(body);
        }
        let pose = isometry(entry.synced.position, entry.synced.rotation);
        let colliders: Vec<ColliderHandle> = entry
            .colliders
            .iter()
            .map(|(_, handle, _)| *handle)
            .collect();
        let body = self.bodies.insert(
            RigidBodyBuilder::fixed()
                .position(pose)
                .user_data(u128::from(id))
                .build(),
        );
        for handle in colliders {
            let Some(local) = self
                .colliders
                .get(handle)
                .map(|collider| pose.inverse() * collider.position())
            else {
                continue;
            };
            self.colliders
                .set_parent(handle, Some(body), &mut self.bodies);
            if let Some(collider) = self.colliders.get_mut(handle) {
                collider.set_position_wrt_parent(local);
            }
        }
        self.entries.get_mut(&id)?.body = Some(body);
        Some(body)
    }

    pub(super) fn entry_pose(&self, entry: &BodyEntry) -> Isometry<f32> {
        entry
            .body
            .and_then(|body| self.bodies.get(body))
            .map_or_else(
                || isometry(entry.synced.position, entry.synced.rotation),
                |body| *body.position(),
            )
    }

    fn remove_body(&mut self, body: RigidBodyHandle) {
        self.bodies.remove(
            body,
            &mut self.islands,
            &mut self.colliders,
            &mut self.impulse_joints,
            &mut self.multibody_joints,
            true,
        );
    }

    pub(crate) fn diagnostics(&self) -> BTreeMap<u64, BodyDiagnostics> {
        let mut result: BTreeMap<u64, BodyDiagnostics> = self
            .collider_objects
            .iter()
            .map(|(handle, id)| {
                let sleeping = self
                    .colliders
                    .get(*handle)
                    .and_then(Collider::parent)
                    .and_then(|body| self.bodies.get(body))
                    .is_some_and(RigidBody::is_sleeping);
                (
                    *id,
                    BodyDiagnostics {
                        sleeping,
                        contacts: Vec::new(),
                    },
                )
            })
            .collect();
        for pair in self
            .narrow_phase
            .contact_pairs()
            .filter(|pair| pair.has_any_active_contact)
        {
            let first = self.collider_part_id(pair.collider1);
            let second = self.collider_part_id(pair.collider2);
            if first != 0
                && let Some(entry) = result.get_mut(&first)
            {
                entry.contacts.push(second);
            }
            if second != 0
                && let Some(entry) = result.get_mut(&second)
            {
                entry.contacts.push(first);
            }
        }
        for entry in result.values_mut() {
            entry.contacts.sort_unstable();
            entry.contacts.dedup();
        }
        result
    }

    pub(super) fn record_impacts(&mut self, collector: crate::physics::contacts::ImpactCollector) {
        const MAX_IMPACTS: usize = 4096;
        let hits = collector.hits.into_inner().unwrap_or_default();
        std::mem::swap(&mut self.last_pushes, &mut self.impact_prev_pushes);
        self.last_pushes.clear();
        self.fresh_parts.sort_unstable();
        self.impact_now.clear();
        for &(first, second, impulse, position) in &hits {
            let (raw0, raw1) = (self.collider_part_id(first), self.collider_part_id(second));
            if raw0 == 0 || raw1 == 0 || raw0 == raw1 {
                continue;
            }
            let held = self
                .impact_now
                .entry((raw0.min(raw1), raw0.max(raw1)))
                .or_insert((0.0, position));
            if impulse > held.0 {
                held.1 = position;
            }
            held.0 += impulse;
        }
        if self
            .impact_prev_pushes
            .keys()
            .any(|pair| !self.impact_now.contains_key(pair))
        {
            self.impact_touching.clear();
            for pair in self
                .narrow_phase
                .contact_pairs()
                .filter(|pair| pair.has_any_active_contact)
            {
                let a = self.collider_part_id(pair.collider1);
                let b = self.collider_part_id(pair.collider2);
                self.impact_touching.insert((a.min(b), a.max(b)));
            }
            for (pair, push) in &self.impact_prev_pushes {
                if !self.impact_now.contains_key(pair) && self.impact_touching.contains(pair) {
                    self.last_pushes.insert(*pair, *push);
                }
            }
        }
        for (&(object0, object1), &(impulse, position)) in &self.impact_now {
            self.last_pushes.insert((object0, object1), impulse);
            if !self.impact_prev_pushes.contains_key(&(object0, object1))
                && (self.fresh_parts.binary_search(&object0).is_ok()
                    || self.fresh_parts.binary_search(&object1).is_ok())
            {
                continue;
            }
            let rise = impulse
                - self
                    .impact_prev_pushes
                    .get(&(object0, object1))
                    .copied()
                    .unwrap_or(0.0);
            if rise < asterune_runtime::physics::IMPACT_FLOOR {
                continue;
            }
            let hit = ContactGeometry {
                object0,
                object1,
                position,
                normal: Vec3::ZERO,
                impulse: rise,
            };
            match self
                .impacts
                .iter()
                .position(|held| (held.object0, held.object1) == (object0, object1))
            {
                Some(index) if self.impacts[index].impulse < rise => self.impacts[index] = hit,
                Some(_) => {}
                None if self.impacts.len() < MAX_IMPACTS => self.impacts.push(hit),
                None => {}
            }
        }
        self.fresh_parts.clear();
        self.impact_hits = hits;
    }

    pub(super) fn capture_contacts(&mut self) {
        let mut found = std::mem::take(&mut self.contact_candidates);
        found.clear();
        let mut seq = 0u32;
        for pair in self
            .narrow_phase
            .contact_pairs()
            .filter(|pair| pair.has_any_active_contact)
        {
            let raw0 = self.collider_part_id(pair.collider1);
            let raw1 = self.collider_part_id(pair.collider2);
            if raw0 == 0 || raw1 == 0 || raw0 == raw1 {
                continue;
            }
            let (object0, object1, flip) = if raw0 < raw1 {
                (raw0, raw1, false)
            } else {
                (raw1, raw0, true)
            };
            let mut position = Vec3::ZERO;
            let mut normal = Vec3::ZERO;
            let mut impulse = 0.0;
            let mut points = 0.0;
            for manifold in &pair.manifolds {
                let manifold_normal = Vec3::new(
                    manifold.data.normal.x,
                    manifold.data.normal.y,
                    manifold.data.normal.z,
                ) * if flip { -1.0 } else { 1.0 };
                for contact in &manifold.data.solver_contacts {
                    position += Vec3::new(contact.point.x, contact.point.y, contact.point.z);
                    normal += manifold_normal;
                    impulse += contact.warmstart_impulse.abs();
                    points += 1.0;
                }
            }
            if points > 0.0 {
                position /= points;
                normal = normal.normalize_or_zero();
            }
            let order = 0x7fff_ffffu32.saturating_sub(seq);
            seq = seq.saturating_add(1);
            found.push((
                (object0, object1),
                order,
                ContactGeometry {
                    object0,
                    object1,
                    position,
                    normal,
                    impulse,
                },
            ));
        }
        seq = 0;
        for (collider0, collider1, intersecting) in self.narrow_phase.intersection_pairs() {
            if !intersecting {
                continue;
            }
            let raw0 = self.collider_part_id(collider0);
            let raw1 = self.collider_part_id(collider1);
            if raw0 == 0 || raw1 == 0 || raw0 == raw1 {
                continue;
            }
            let key = (raw0.min(raw1), raw0.max(raw1));
            let (first, second) = if raw0 < raw1 {
                (collider0, collider1)
            } else {
                (collider1, collider0)
            };
            let p0 = self.collider_position(first);
            let p1 = self.collider_position(second);
            let order = 0x8000_0000u32 | seq.min(0x7fff_ffffu32);
            seq = seq.saturating_add(1);
            found.push((
                key,
                order,
                ContactGeometry {
                    object0: key.0,
                    object1: key.1,
                    position: (p0 + p1) * 0.5,
                    normal: (p1 - p0).normalize_or_zero(),
                    impulse: 0.0,
                },
            ));
        }
        found.sort_unstable_by_key(|&(key, order, _)| (key, order));
        let mut current = std::mem::take(&mut self.contact_scratch);
        current.clear();
        let mut index = 0;
        while index < found.len() {
            let (key, _, chosen) = found[index];
            current.push((key, chosen));
            index += 1;
            while index < found.len() && found[index].0 == key {
                index += 1;
            }
        }
        let previous = &self.active_contacts;
        let (mut i, mut j) = (0, 0);
        while i < current.len() {
            while j < previous.len() && previous[j].0 < current[i].0 {
                j += 1;
            }
            if j >= previous.len() || previous[j].0 != current[i].0 {
                self.contact_events.push(PartContactEvent {
                    state: PartContactState::Began,
                    contact: current[i].1,
                });
            }
            i += 1;
        }
        let (mut i, mut j) = (0, 0);
        while j < previous.len() {
            while i < current.len() && current[i].0 < previous[j].0 {
                i += 1;
            }
            if i >= current.len() || current[i].0 != previous[j].0 {
                self.contact_events.push(PartContactEvent {
                    state: PartContactState::Ended,
                    contact: previous[j].1,
                });
            }
            j += 1;
        }
        self.contact_scratch = std::mem::replace(&mut self.active_contacts, current);
        self.contact_candidates = found;
    }

    fn collider_part_id(&self, collider: ColliderHandle) -> u64 {
        self.collider_objects.get(&collider).copied().unwrap_or(0)
    }

    fn collider_position(&self, collider: ColliderHandle) -> Vec3 {
        self.colliders.get(collider).map_or(Vec3::ZERO, |collider| {
            let at = collider.position().translation;
            Vec3::new(at.x, at.y, at.z)
        })
    }
}

pub(super) fn requires_ccd(size: Vec3, velocity: Vec3, angular_velocity: Vec3) -> bool {
    let size = size.abs().max(Vec3::splat(0.001));
    let radius = size.length() * 0.5;
    let motion = (velocity.length() + angular_velocity.length() * radius) * PHYSICS_DT;
    motion > size.min_element() * CCD_MOTION_RATIO
}

pub(super) fn ccd_for(size: Vec3, velocity: Vec3, angular_velocity: Vec3) -> (bool, f32) {
    const SOFT_CCD_REACH: f32 = 0.14;
    if !requires_ccd(size, velocity, angular_velocity) {
        return (false, 0.0);
    }
    let travel = velocity.length() * PHYSICS_DT;
    if requires_ccd(size, velocity, Vec3::ZERO) && travel > SOFT_CCD_REACH {
        return (true, 0.0);
    }
    let radius = size.abs().length() * 0.5;
    (
        false,
        (travel + angular_velocity.length() * radius * PHYSICS_DT) * 2.0,
    )
}

pub(super) fn finite_or_zero(value: Vec3) -> Vec3 {
    if value.is_finite() { value } else { Vec3::ZERO }
}

pub(super) fn isometry(position: Vec3, rotation: Quat) -> Isometry<f32> {
    let rotation = if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    };
    let position = if position.is_finite() {
        position.clamp(Vec3::splat(-WORLD_BOUND), Vec3::splat(WORLD_BOUND))
    } else {
        Vec3::ZERO
    };
    Isometry::from_parts(
        Translation::new(position.x, position.y, position.z),
        UnitQuaternion::from_quaternion(Quaternion::new(
            rotation.w, rotation.x, rotation.y, rotation.z,
        )),
    )
}

#[cfg(test)]
mod ccd_tests {
    use glam::Vec3;

    use super::requires_ccd;

    #[test]
    fn spinning_rod_requires_ccd() {
        let rod = Vec3::new(2.8, 0.112, 0.112);
        assert!(!requires_ccd(rod, Vec3::ZERO, Vec3::ZERO));
        assert!(
            !requires_ccd(rod, Vec3::new(2.8, 0.0, 0.0), Vec3::ZERO),
            "2.8 m/s is 0.011 m a substep"
        );
        assert!(requires_ccd(rod, Vec3::new(11.2, 0.0, 0.0), Vec3::ZERO));
        assert!(requires_ccd(rod, Vec3::ZERO, Vec3::new(0.0, 20.0, 0.0)));
        assert!(!requires_ccd(rod, Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0)));
    }

    #[test]
    fn spin_and_moderate_speed_enable_soft_ccd() {
        use super::ccd_for;
        let rod = Vec3::new(2.8, 0.112, 0.112);
        assert_eq!(ccd_for(rod, Vec3::ZERO, Vec3::ZERO), (false, 0.0));
        let (hard, soft) = ccd_for(rod, Vec3::new(11.2, 0.0, 0.0), Vec3::ZERO);
        assert!(
            !hard && soft > 0.0,
            "0.047 m a step is predicted, not swept"
        );
        assert!(ccd_for(rod, Vec3::new(56.0, 0.0, 0.0), Vec3::ZERO).0);
        let (hard, soft) = ccd_for(rod, Vec3::ZERO, Vec3::new(0.0, 20.0, 0.0));
        assert!(!hard && soft > 0.0);
    }
}
