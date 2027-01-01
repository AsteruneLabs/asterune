use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::Vec3;

use crate::enums::{MATERIAL_WATER, PhysicalProperties};
use crate::instance::object::{
    BodyMode, ColliderSource, KinematicTarget, NetworkOwner, NetworkOwnershipRule, ObjectComponent,
    Pose, RigidBody,
};
use crate::instance::{BuildIdHasher, InstanceArena, InstanceId};
use crate::physics::{ResolvedShape, collider_shape};
use crate::world::{Aabb, PrimitiveCollider};

#[derive(Clone, Debug, PartialEq)]
pub struct ColliderDesc {
    pub id: InstanceId,
    pub body: Option<InstanceId>,
    pub world: Pose,
    pub local: Pose,
    pub shape: ResolvedShape,
    pub solid: bool,
    pub sensor: bool,
    pub water: bool,
    pub surface_velocity: Vec3,
    pub can_query: bool,
    pub can_touch: bool,
    pub massless: bool,
    pub climbable: bool,
    pub material: u8,
    pub physical: PhysicalProperties,
    pub group: Arc<str>,
    pub volume: f32,
    pub rig: Option<InstanceId>,
    pub bounds: Aabb,
    pub config: u64,
}

impl ColliderDesc {
    pub fn primitive(&self) -> PrimitiveCollider {
        PrimitiveCollider {
            object: Some(self.id),
            body: self.body,
            position: self.world.position,
            rotation: self.world.rotation,
            size: self.shape.size,
            shape: self.shape.shape,
            bounds: self.bounds,
            mesh: self.shape.exact.clone(),
            climbable: self.climbable,
        }
    }

    fn move_in_place(&mut self, world: Pose) -> bool {
        if self.world == world && (self.body.is_some() || self.local == world) {
            return false;
        }
        self.world = world;
        if self.body.is_none() {
            self.local = world;
        }
        self.bounds = PrimitiveCollider::compute_bounds(
            world.position,
            world.rotation,
            self.shape.size,
            self.shape.shape,
            self.shape.exact.as_ref(),
        );
        true
    }

    pub fn mass(&self) -> f32 {
        if !self.solid || self.massless {
            0.0
        } else {
            self.volume * self.physical.density
        }
    }

    pub fn collision_group(&self) -> &str {
        &self.group
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BodyDesc {
    pub id: InstanceId,
    pub world: Pose,
    pub mode: BodyMode,
    pub target: KinematicTarget,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
    pub gravity_scale: f32,
    pub mass: f32,
    pub center_of_mass: Vec3,
    pub mass_from_colliders: bool,
    pub massless: bool,
    pub network_owner: NetworkOwner,
    pub ownership_rule: NetworkOwnershipRule,
    pub owner_cooldown: f32,
    pub colliders: Vec<InstanceId>,
    pub half_extent: Vec3,
    pub bounds_center: Vec3,
    pub movement: Option<InstanceId>,
}

impl BodyDesc {
    pub fn pushes(&self) -> bool {
        self.movement.is_none()
    }
}

impl BodyDesc {
    pub fn dynamic(&self) -> bool {
        self.mode == BodyMode::Dynamic
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Element {
    Body(InstanceId),
    Static(InstanceId),
}

impl Element {
    pub fn id(self) -> InstanceId {
        match self {
            Self::Body(id) | Self::Static(id) => id,
        }
    }
}

const CHANGE_LIMIT: usize = 1 << 14;

#[derive(Default)]
struct SyncScratch {
    dirty: Vec<InstanceId>,
    written: HashSet<InstanceId, BuildIdHasher>,
    followers: Vec<InstanceId>,
    seen: HashSet<InstanceId, BuildIdHasher>,
    entered: HashSet<InstanceId, BuildIdHasher>,
    stack: Vec<InstanceId>,
    moved_only: HashSet<InstanceId, BuildIdHasher>,
    colliders: HashSet<InstanceId, BuildIdHasher>,
    bodies: HashSet<InstanceId, BuildIdHasher>,
    reshaped: HashSet<InstanceId, BuildIdHasher>,
    ordered: Vec<InstanceId>,
    walked: usize,
}

#[derive(Default)]
pub struct PhysicsScene {
    colliders: DenseColliders,
    bodies: HashMap<InstanceId, BodyDesc, BuildIdHasher>,
    owned: HashMap<InstanceId, Vec<InstanceId>, BuildIdHasher>,
    changes: Vec<(u64, Element)>,
    changes_floor: u64,
    revision: u64,
    binding_revision: u64,
    collider_changes: Vec<(u64, InstanceId)>,
    collider_changes_floor: u64,
    cursor: Option<u64>,
    topology: u64,
    warned_massless: HashSet<InstanceId, BuildIdHasher>,
    centroids: rustc_hash::FxHashMap<usize, (parry3d::shape::SharedShape, Vec3)>,
    scratch: SyncScratch,
}

impl PhysicsScene {
    pub fn collider(&self, id: InstanceId) -> Option<&ColliderDesc> {
        self.colliders.get(&id)
    }

    pub fn body(&self, id: InstanceId) -> Option<&BodyDesc> {
        self.bodies.get(&id)
    }

    pub fn colliders(&self) -> impl Iterator<Item = &ColliderDesc> {
        self.colliders.values()
    }

    pub fn bodies(&self) -> impl Iterator<Item = &BodyDesc> {
        self.bodies.values()
    }

    pub fn collider_count(&self) -> usize {
        self.colliders.len()
    }

    pub fn body_count(&self) -> usize {
        self.bodies.len()
    }

    pub fn body_colliders(&self, body: InstanceId) -> impl Iterator<Item = &ColliderDesc> {
        self.bodies
            .get(&body)
            .into_iter()
            .flat_map(|desc| desc.colliders.iter())
            .filter_map(|id| self.colliders.get(id))
    }

    pub fn element_of(&self, object: InstanceId) -> Option<Element> {
        if self.bodies.contains_key(&object) {
            return Some(Element::Body(object));
        }
        let collider = self.colliders.get(&object)?;
        Some(match collider.body {
            Some(body) => Element::Body(body),
            None => Element::Static(object),
        })
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn anchor(&self, arena: &InstanceArena, object: InstanceId) -> Option<(InstanceId, Pose)> {
        let element = self.element_of(object).or_else(|| {
            arena
                .owning_body(object)
                .filter(|body| self.bodies.contains_key(body))
                .map(Element::Body)
                .or_else(|| {
                    let mut at = arena.parent_object(object);
                    while let Some(id) = at {
                        if let Some(element @ Element::Static(_)) = self.element_of(id) {
                            return Some(element);
                        }
                        at = arena.parent_object(id);
                    }
                    None
                })
        })?;
        Some((element.id(), offset_within(arena, object, element.id())?))
    }

    pub fn body_of(&self, arena: &InstanceArena, object: InstanceId) -> Option<&BodyDesc> {
        match self.element_of(object) {
            Some(Element::Body(id)) => self.bodies.get(&id),
            Some(Element::Static(_)) => None,
            None => self.bodies.get(&arena.owning_body(object)?),
        }
    }

    pub fn last_follower_walk(&self) -> usize {
        self.scratch.walked
    }

    pub fn binding_revision(&self) -> u64 {
        self.binding_revision
    }

    pub fn changed_since(&self, revision: u64) -> Option<impl Iterator<Item = Element> + '_> {
        if revision < self.changes_floor {
            return None;
        }
        let start = self.changes.partition_point(|(at, _)| *at <= revision);
        Some(self.changes[start..].iter().map(|(_, element)| *element))
    }

    fn note_change(&mut self, element: Element) {
        self.revision += 1;
        if self.changes.len() >= CHANGE_LIMIT {
            let cut = self.changes.len() - CHANGE_LIMIT / 2;
            self.changes_floor = self.changes[cut - 1].0;
            self.changes.drain(..cut);
        }
        self.changes.push((self.revision, element));
    }

    pub fn is_current(&self, arena: &InstanceArena) -> bool {
        self.cursor == Some(arena.global_mutation_revision())
    }

    pub fn sync(&mut self, arena: &InstanceArena) {
        let written_rev = arena.global_mutation_revision();
        if self.cursor == Some(written_rev) {
            return;
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.dirty.clear();
        let (has_log, comp_written) = if let Some(log) = self.cursor {
            if let Some(iter) = arena.objects_written_since(log) {
                scratch.dirty.extend(iter);
                let comps = arena.components_written_since(log).map(|it| {
                    scratch.written.clear();
                    scratch.written.extend(it);
                });
                (true, comps.is_some())
            } else {
                (false, false)
            }
        } else {
            (false, false)
        };
        self.cursor = Some(written_rev);
        let topology = std::mem::replace(&mut self.topology, arena.topology_revision());
        if has_log {
            if !comp_written {
                scratch.written.clear();
                scratch.written.extend(scratch.dirty.iter().copied());
            }
            self.fill_followers(arena, &mut scratch);
            scratch.moved_only.clear();
            if topology == arena.topology_revision() {
                scratch.moved_only.extend(
                    scratch
                        .followers
                        .iter()
                        .copied()
                        .filter(|id| !scratch.written.contains(id)),
                );
            }
            self.update_with_scratch(arena, &mut scratch);
            self.scratch = scratch;
        } else {
            self.scratch = scratch;
            self.rebuild(arena);
        }
    }

    pub fn sync_across(&mut self, before: &InstanceArena, arena: &InstanceArena) {
        if self.cursor.is_none() {
            return;
        }
        if !arena.shares_nodes_with(before) {
            *self = Self::default();
            return;
        }
        self.sync(before);
        let differences = arena.differences(before);
        let same_tree = differences.only_here.is_empty()
            && differences.only_there.is_empty()
            && differences
                .written
                .iter()
                .all(|&id| match (before.get(id), arena.get(id)) {
                    (Some(was), Some(now)) => {
                        let (was_object, now_object) = (before.object(id), arena.object(id));
                        was.parent == now.parent
                            && was_object.map(ObjectComponent::world_authoritative)
                                == now_object.map(ObjectComponent::world_authoritative)
                            && was_object.map(|object| object.animator().is_some())
                                == now_object.map(|object| object.animator().is_some())
                    }
                    _ => false,
                });
        let mut scratch = std::mem::take(&mut self.scratch);
        let (moved, alone): (Vec<InstanceId>, Vec<InstanceId>) = differences
            .written
            .into_iter()
            .partition(|&id| match (before.get(id), arena.get(id)) {
                (Some(was), Some(now)) => {
                    was.parent != now.parent || before.object(id) != arena.object(id)
                }
                _ => true,
            });
        scratch.dirty.clear();
        scratch.dirty.extend(moved);
        scratch.dirty.extend(differences.only_here);
        scratch.dirty.extend(differences.only_there);
        self.cursor = Some(arena.global_mutation_revision());
        self.topology = arena.topology_revision();
        scratch.written.clear();
        scratch.written.extend(scratch.dirty.iter().copied());
        scratch.written.extend(alone.iter().copied());
        self.fill_followers(arena, &mut scratch);
        for id in alone {
            if scratch.seen.insert(id) {
                scratch.followers.push(id);
            }
        }
        scratch.moved_only.clear();
        if same_tree {
            scratch.moved_only.extend(
                scratch
                    .followers
                    .iter()
                    .copied()
                    .filter(|id| !scratch.written.contains(id)),
            );
        }
        self.update_with_scratch(arena, &mut scratch);
        self.scratch = scratch;
    }

    fn fill_followers(&self, arena: &InstanceArena, scratch: &mut SyncScratch) {
        scratch.seen.clear();
        scratch.entered.clear();
        scratch.followers.clear();
        scratch.walked = 0;
        for &id in &scratch.dirty {
            if scratch.seen.insert(id) {
                scratch.followers.push(id);
            }
            if !scratch.entered.insert(id) {
                continue;
            }
            scratch.stack.clear();
            if let Some(node) = arena.get(id) {
                scratch.stack.extend(node.children.iter().copied());
            }
            while let Some(child) = scratch.stack.pop() {
                let Some(node) = arena.get(child) else {
                    continue;
                };
                scratch.walked += 1;
                // A body below keeps its own world frame; what hangs from
                // it is relative to it, so its colliders do not move.
                if arena
                    .object(child)
                    .is_some_and(ObjectComponent::world_authoritative)
                {
                    continue;
                }
                if (arena
                    .object(child)
                    .is_some_and(|object| object.collider.is_some())
                    || self.colliders.contains_key(&child))
                    && scratch.seen.insert(child)
                {
                    scratch.followers.push(child);
                }
                if node.class.holds_objects() && scratch.entered.insert(child) {
                    scratch.stack.extend(node.children.iter().copied());
                }
            }
        }
    }

    pub fn colliders_changed_since(
        &self,
        revision: u64,
    ) -> Option<impl Iterator<Item = InstanceId> + '_> {
        if revision < self.collider_changes_floor {
            return None;
        }
        let start = self
            .collider_changes
            .partition_point(|(at, _)| *at <= revision);
        Some(self.collider_changes[start..].iter().map(|(_, id)| *id))
    }

    fn note_collider_change(&mut self, id: InstanceId) {
        self.revision += 1;
        if self.collider_changes.len() >= CHANGE_LIMIT {
            let cut = self.collider_changes.len() - CHANGE_LIMIT / 2;
            self.collider_changes_floor = self.collider_changes[cut - 1].0;
            self.collider_changes.drain(..cut);
        }
        self.collider_changes.push((self.revision, id));
    }

    fn rebuild(&mut self, arena: &InstanceArena) {
        let mut ids: Vec<InstanceId> = self.colliders.keys().copied().collect();
        self.colliders.reserve_exact(
            arena
                .builtin_ids(crate::instance::object::ComponentKind::Collider)
                .len(),
        );
        ids.extend(self.bodies.keys().copied());
        ids.extend(
            arena
                .builtin_ids(crate::instance::object::ComponentKind::Collider)
                .iter(),
        );
        ids.extend(
            arena
                .builtin_ids(crate::instance::object::ComponentKind::RigidBody)
                .iter(),
        );
        ids.sort_unstable();
        ids.dedup();
        self.update(arena, ids);
        self.changes = Vec::new();
        self.changes_floor = self.revision;
        self.collider_changes = Vec::new();
        self.collider_changes_floor = self.revision;
    }

    fn update(&mut self, arena: &InstanceArena, dirty: Vec<InstanceId>) {
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.followers = dirty;
        scratch.moved_only.clear();
        self.update_with_scratch(arena, &mut scratch);
        self.scratch = scratch;
    }

    fn update_with_scratch(&mut self, arena: &InstanceArena, scratch: &mut SyncScratch) {
        if scratch.followers.is_empty() {
            return;
        }
        scratch.colliders.clear();
        scratch.bodies.clear();
        for &id in &scratch.followers {
            let object = live_object(arena, id);
            let is_body = object.is_some_and(ObjectComponent::world_authoritative);
            let was_body = self.bodies.contains_key(&id);
            if is_body || was_body {
                scratch.bodies.insert(id);
            }
            if is_body != was_body {
                self.binding_revision += 1;
                for below in arena.walk_descendants(id) {
                    if arena
                        .object(below)
                        .is_some_and(|object| object.collider.is_some())
                        || self.colliders.contains_key(&below)
                    {
                        scratch.colliders.insert(below);
                        scratch.moved_only.remove(&below);
                    }
                }
                if let Some(previous) = self.bodies.get(&id) {
                    scratch.colliders.extend(previous.colliders.iter().copied());
                }
            }
            if object.is_some_and(|object| object.collider.is_some())
                || self.colliders.contains_key(&id)
            {
                scratch.colliders.insert(id);
            }
        }
        scratch.reshaped.clear();
        scratch.ordered.clear();
        scratch.ordered.extend(scratch.colliders.iter().copied());
        scratch.ordered.sort_unstable();
        let dynamic = |body| {
            live_object(arena, body)
                .and_then(|object| object.body.as_deref())
                .is_some_and(|body| body.mode == BodyMode::Dynamic)
        };
        let written = &scratch.written;
        scratch.moved_only.retain(|id| {
            self.colliders
                .get(id)
                .is_some_and(|held| only_moved(arena, held, written))
        });
        let needs_resolve = scratch
            .ordered
            .iter()
            .filter(|id| !scratch.moved_only.contains(id))
            .count();
        let mut resolved: Vec<Option<Option<ColliderDesc>>> =
            if needs_resolve >= PARALLEL_RESOLVE_FROM {
                use rayon::prelude::*;
                let moved_only = &scratch.moved_only;
                scratch
                    .ordered
                    .par_iter()
                    .map(|&id| {
                        (!moved_only.contains(&id)).then(|| resolve_collider(arena, id, dynamic))
                    })
                    .collect()
            } else {
                Vec::new()
            };
        for i in 0..scratch.ordered.len() {
            let id = scratch.ordered[i];
            if scratch.moved_only.contains(&id)
                && let Some(held) = self.colliders.get_mut(&id)
                && let Some(world) = arena.world_pose(id)
            {
                let changed = held.move_in_place(world);
                let body = held.body;
                if changed {
                    self.note_collider_change(id);
                    if let Some(body) = body {
                        scratch.bodies.insert(body);
                    } else {
                        self.note_change(Element::Static(id));
                    }
                }
                continue;
            }
            let previous = self.colliders.get(&id).map(|desc| desc.body);
            let fresh = match resolved.get_mut(i).and_then(Option::take) {
                Some(fresh) => fresh,
                None => resolve_collider(arena, id, dynamic),
            };
            let owner = fresh.as_ref().map(|desc| desc.body);
            if previous != owner {
                self.binding_revision += 1;
                for body in [previous.flatten(), owner.flatten()].into_iter().flatten() {
                    scratch.bodies.insert(body);
                    scratch.reshaped.insert(body);
                }
            }
            let (unchanged, reshaped) = match (&fresh, self.colliders.get(&id)) {
                (Some(fresh), Some(held)) => (
                    fresh == held,
                    previous != owner
                        || fresh.config != held.config
                        || fresh.local != held.local
                        || fresh.group != held.group
                        || fresh.surface_velocity != held.surface_velocity
                        || fresh.climbable != held.climbable
                        || fresh.rig != held.rig,
                ),
                (None, None) => (true, false),
                _ => (false, true),
            };
            if previous != owner {
                if let Some(Some(old)) = previous
                    && let Some(list) = self.owned.get_mut(&old)
                {
                    list.retain(|other| *other != id);
                }
                if let Some(Some(new)) = owner {
                    let list = self.owned.entry(new).or_default();
                    if let Err(at) = list.binary_search(&id) {
                        list.insert(at, id);
                    }
                }
            }
            if !unchanged {
                self.note_collider_change(id);
            }
            match fresh {
                Some(desc) => {
                    if !unchanged && let Some(body) = desc.body {
                        scratch.bodies.insert(body);
                        if reshaped {
                            scratch.reshaped.insert(body);
                        }
                    }
                    let body = desc.body;
                    self.colliders.insert(id, desc);
                    if !unchanged && body.is_none() {
                        self.note_change(Element::Static(id));
                    }
                }
                None => {
                    if let Some(held) = self.colliders.remove(&id)
                        && held.body.is_none()
                    {
                        self.note_change(Element::Static(id));
                    }
                }
            }
            if previous == Some(None) && owner.is_some_and(|owner| owner.is_some()) {
                self.note_change(Element::Static(id));
            }
        }
        scratch.ordered.clear();
        scratch.ordered.extend(scratch.bodies.iter().copied());
        scratch.ordered.sort_unstable();
        for i in 0..scratch.ordered.len() {
            let id = scratch.ordered[i];
            if !scratch.reshaped.contains(&id)
                && let Some(object) = live_object(arena, id)
                && let Some(body) = object.body.as_deref()
                && let Some(held) = self.bodies.get_mut(&id)
            {
                let same_mass_mode = match body.mass {
                    Some(m) => !held.mass_from_colliders && held.mass == m,
                    None => {
                        held.mass_from_colliders || (held.mass == 1.0 && held.colliders.is_empty())
                    }
                };
                if same_mass_mode {
                    let movement = body_movement(arena, id, body);
                    let unchanged = held.world == object.frame
                        && held.movement == movement
                        && held.mode == body.mode
                        && held.target == body.target
                        && held.linear_velocity == body.linear_velocity
                        && held.angular_velocity == body.angular_velocity
                        && held.gravity_scale == body.gravity_scale
                        && held.massless == body.massless
                        && held.network_owner == body.network_owner
                        && held.ownership_rule == body.ownership_rule
                        && held.owner_cooldown == body.owner_cooldown;
                    if !unchanged {
                        held.world = object.frame;
                        held.movement = movement;
                        held.mode = body.mode;
                        held.target = body.target;
                        held.linear_velocity = body.linear_velocity;
                        held.angular_velocity = body.angular_velocity;
                        held.gravity_scale = body.gravity_scale;
                        held.massless = body.massless;
                        held.network_owner = body.network_owner;
                        held.ownership_rule = body.ownership_rule;
                        held.owner_cooldown = body.owner_cooldown;
                        self.note_change(Element::Body(id));
                    }
                    continue;
                }
            }
            let fresh = self.resolve_body(arena, id);
            let unchanged = match (&fresh, self.bodies.get(&id)) {
                (Some(fresh), Some(held)) => fresh == held,
                (None, None) => true,
                _ => false,
            };
            match fresh {
                Some(desc) => {
                    self.bodies.insert(id, desc);
                }
                None => {
                    self.bodies.remove(&id);
                    if self.owned.get(&id).is_some_and(Vec::is_empty) {
                        self.owned.remove(&id);
                    }
                }
            }
            if !unchanged || scratch.reshaped.contains(&id) {
                self.note_change(Element::Body(id));
            }
        }
    }

    fn resolve_body(&mut self, arena: &InstanceArena, id: InstanceId) -> Option<BodyDesc> {
        let object = live_object(arena, id)?;
        let body = object.body.as_deref()?;
        let colliders: Vec<InstanceId> = self.owned.get(&id).cloned().unwrap_or_default();
        let (mut mass, mut moment, mut min, mut max) =
            (0.0f32, Vec3::ZERO, Vec3::INFINITY, Vec3::NEG_INFINITY);
        for collider in colliders.iter().filter_map(|id| self.colliders.get(id)) {
            let weight = collider.mass();
            mass += weight;
            let centroid = match &collider.shape.exact {
                Some(exact) if exact.as_cylinder().is_some() || exact.as_capsule().is_some() => {
                    let com = exact.mass_properties(1.0).local_com;
                    Vec3::new(com.x, com.y, com.z)
                }
                Some(exact) => {
                    let key = std::sync::Arc::as_ptr(&exact.0) as *const () as usize;
                    if self.centroids.len() >= 512 && !self.centroids.contains_key(&key) {
                        self.centroids
                            .retain(|_, (shape, _)| Arc::strong_count(&shape.0) > 1);
                    }
                    self.centroids
                        .entry(key)
                        .or_insert_with(|| {
                            let com = exact.mass_properties(1.0).local_com;
                            (exact.clone(), Vec3::new(com.x, com.y, com.z))
                        })
                        .1
                }
                None => crate::world::convex_centroid(collider.shape.shape, collider.shape.size),
            };
            moment += collider.local.transform_point(centroid) * weight;
            let half = collider.shape.size * 0.5;
            let rotation = glam::Mat3::from_quat(collider.local.rotation);
            let reach = rotation.x_axis.abs() * half.x
                + rotation.y_axis.abs() * half.y
                + rotation.z_axis.abs() * half.z;
            min = min.min(collider.local.position - reach);
            max = max.max(collider.local.position + reach);
        }
        let from_colliders = mass > 0.0;
        let center_of_mass = if from_colliders {
            moment / mass
        } else {
            Vec3::ZERO
        };
        let resolved_mass = match body.mass {
            Some(mass) => mass,
            None if from_colliders => mass,
            None => {
                if body.mode == BodyMode::Dynamic && self.warned_massless.insert(id) {
                    tracing::warn!(
                        "{}: a dynamic RigidBody with no solid Collider weighs 1 kg",
                        arena.full_name(id).unwrap_or_default()
                    );
                }
                1.0
            }
        };
        let (half_extent, bounds_center) = if min.x.is_finite() {
            (((max - min) * 0.5).max(Vec3::ZERO), (min + max) * 0.5)
        } else {
            (Vec3::ZERO, Vec3::ZERO)
        };
        Some(BodyDesc {
            id,
            world: object.frame,
            mode: body.mode,
            target: body.target,
            linear_velocity: body.linear_velocity,
            angular_velocity: body.angular_velocity,
            gravity_scale: body.gravity_scale,
            mass: resolved_mass,
            center_of_mass,
            mass_from_colliders: body.mass.is_none() && from_colliders,
            massless: body.massless,
            network_owner: body.network_owner,
            ownership_rule: body.ownership_rule,
            owner_cooldown: body.owner_cooldown,
            colliders,
            half_extent,
            bounds_center,
            movement: body_movement(arena, id, body),
        })
    }
}

fn body_movement(arena: &InstanceArena, id: InstanceId, body: &RigidBody) -> Option<InstanceId> {
    body.rig_driven()
        .then(|| movement_driving(arena, id))
        .flatten()
}

fn movement_driving(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        if arena
            .object(current)
            .is_some_and(|object| object.movement().is_some())
        {
            return Some(current);
        }
        cursor = arena.get(current).and_then(|node| node.parent);
    }
    None
}

fn live_object(arena: &InstanceArena, id: InstanceId) -> Option<&ObjectComponent> {
    arena.object(id).filter(|object| object.in_world)
}

pub fn rig_of(arena: &InstanceArena, id: InstanceId) -> Option<InstanceId> {
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        if arena
            .object(current)
            .is_some_and(|object| object.animator().is_some())
        {
            return Some(current);
        }
        cursor = arena.parent_object(current);
    }
    None
}

fn climbable(arena: &InstanceArena, id: InstanceId, body: Option<InstanceId>) -> bool {
    let mut cursor = Some(id);
    while let Some(current) = cursor {
        if arena
            .object(current)
            .is_some_and(|object| object.climbable().is_some())
        {
            return true;
        }
        if Some(current) == body {
            return false;
        }
        cursor = arena.parent_object(current);
    }
    false
}

#[derive(Default)]
struct DenseColliders {
    index: HashMap<InstanceId, u32, BuildIdHasher>,
    items: Vec<ColliderDesc>,
}

impl DenseColliders {
    fn get(&self, id: &InstanceId) -> Option<&ColliderDesc> {
        self.index.get(id).map(|at| &self.items[*at as usize])
    }

    fn get_mut(&mut self, id: &InstanceId) -> Option<&mut ColliderDesc> {
        self.index.get(id).map(|at| &mut self.items[*at as usize])
    }

    fn contains_key(&self, id: &InstanceId) -> bool {
        self.index.contains_key(id)
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn values(&self) -> std::slice::Iter<'_, ColliderDesc> {
        self.items.iter()
    }

    fn keys(&self) -> impl Iterator<Item = &InstanceId> + '_ {
        self.items.iter().map(|desc| &desc.id)
    }

    fn reserve_exact(&mut self, total: usize) {
        let more = total.saturating_sub(self.items.len());
        self.items.reserve_exact(more);
        self.index.reserve(more);
    }

    fn insert(&mut self, id: InstanceId, desc: ColliderDesc) {
        debug_assert_eq!(desc.id, id);
        match self.index.get(&id) {
            Some(&at) => self.items[at as usize] = desc,
            None => {
                if self.items.len() == self.items.capacity() {
                    self.items.reserve_exact((self.items.len() / 8).max(64));
                }
                self.index.insert(id, self.items.len() as u32);
                self.items.push(desc);
            }
        }
    }

    fn remove(&mut self, id: &InstanceId) -> Option<ColliderDesc> {
        let at = self.index.remove(id)? as usize;
        let taken = self.items.swap_remove(at);
        if let Some(moved) = self.items.get(at) {
            self.index.insert(moved.id, at as u32);
        }
        Some(taken)
    }
}

fn only_moved(
    arena: &InstanceArena,
    held: &ColliderDesc,
    written: &HashSet<InstanceId, BuildIdHasher>,
) -> bool {
    let mut cursor = Some(held.id);
    while let Some(at) = cursor {
        if written.contains(&at) {
            return false;
        }
        if held.body == Some(at) {
            break;
        }
        cursor = arena.parent_object(at);
    }
    held.body
        .is_none_or(|body| offset_within(arena, held.id, body) == Some(held.local))
}

fn offset_within(arena: &InstanceArena, object: InstanceId, ancestor: InstanceId) -> Option<Pose> {
    let mut offset = Pose::IDENTITY;
    let mut at = object;
    while at != ancestor {
        let followed = arena
            .object(at)
            .is_some_and(|object| !object.world_authoritative());
        match (followed, arena.local_frame(at), arena.parent_object(at)) {
            (true, Some(local), Some(parent)) => {
                offset = local.mul(offset);
                at = parent;
            }
            _ => {
                let base = arena.world_pose(ancestor)?;
                return Some(base.relative(arena.world_pose(object)?));
            }
        }
    }
    Some(offset)
}

fn default_group() -> Arc<str> {
    static DEFAULT: std::sync::OnceLock<Arc<str>> = std::sync::OnceLock::new();
    DEFAULT.get_or_init(|| Arc::from("Default")).clone()
}

const PARALLEL_RESOLVE_FROM: usize = 512;

fn resolve_collider(
    arena: &InstanceArena,
    id: InstanceId,
    dynamic: impl Fn(InstanceId) -> bool,
) -> Option<ColliderDesc> {
    let object = live_object(arena, id)?;
    let collider = object.collider.as_ref()?;
    if !collider.is_active() {
        return None;
    }
    let body = arena.owning_body(id);
    let shape = collider_shape(object, body.is_some_and(&dynamic))?;
    let world = arena.world_pose(id)?;
    let local = match body {
        Some(body) => offset_within(arena, id, body)?,
        None => world,
    };
    let bounds = PrimitiveCollider::new(
        None,
        world.position,
        world.rotation,
        shape.size,
        shape.shape,
        shape.exact.clone(),
    )
    .bounds;
    let posed = object.collision_scale;
    let volume = match collider.source {
        ColliderSource::Primitive { shape, size } => shape.volume(size * posed),
        ColliderSource::FromGeometry { .. } => {
            object.geometry.as_ref().map_or(0.0, |g| g.volume()) * posed.x * posed.y * posed.z
        }
    };
    let physical = collider.physical_properties();
    let config = {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();
        (shape.shape as u8).hash(&mut hasher);
        shape.size.to_array().map(f32::to_bits).hash(&mut hasher);
        shape
            .exact
            .as_ref()
            .map(crate::physics::mesh::exact_key)
            .hash(&mut hasher);
        (
            collider.is_solid(),
            collider.sensor,
            collider.material == MATERIAL_WATER,
            collider.massless,
        )
            .hash(&mut hasher);
        (collider.can_touch, collider.can_query, collider.material).hash(&mut hasher);
        [
            physical.density,
            physical.friction,
            physical.elasticity,
            physical.friction_weight,
            physical.elasticity_weight,
        ]
        .map(f32::to_bits)
        .hash(&mut hasher);
        volume.to_bits().hash(&mut hasher);
        hasher.finish()
    };
    Some(ColliderDesc {
        id,
        body,
        world,
        local,
        shape,
        solid: collider.is_solid(),
        sensor: collider.sensor,
        water: collider.material == MATERIAL_WATER,
        surface_velocity: collider.surface_velocity,
        can_query: collider.can_query,
        can_touch: collider.can_touch,
        massless: collider.massless,
        climbable: climbable(arena, id, body),
        material: collider.material,
        physical,
        group: collider
            .collision_group
            .clone()
            .unwrap_or_else(default_group),
        volume,
        rig: rig_of(arena, id),
        bounds,
        config,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::object::{BuiltinComponent, Collider, ColliderShape};
    use crate::instance::{ClassId, InstanceComponent};

    fn spawn_dynamic_box(arena: &mut InstanceArena) -> InstanceId {
        let mut object = ObjectComponent::at(Pose::at(Vec3::new(0.0, 2.0, 0.0)));
        object.in_world = true;
        object.body = Some(Box::new(RigidBody::default()));
        object.collider = Some(Collider {
            source: ColliderSource::Primitive {
                shape: ColliderShape::Box,
                size: Vec3::splat(2.0),
            },
            ..Collider::default()
        });
        arena.allocate(ClassId::Object, "Box", InstanceComponent::Object(object))
    }

    #[test]
    fn collider_group_change_marks_owner_body_changed() {
        let mut arena = InstanceArena::new();
        let id = spawn_dynamic_box(&mut arena);
        let mut scene = PhysicsScene::default();
        scene.sync(&arena);
        let rev = scene.revision();

        arena
            .object_mut(id)
            .unwrap()
            .collider
            .as_mut()
            .unwrap()
            .collision_group = Some(Arc::from("NoCollide"));
        scene.sync(&arena);

        let changed: Vec<Element> = scene
            .changed_since(rev)
            .expect("incremental log stays valid")
            .collect();
        assert!(changed.contains(&Element::Body(id)));
        assert_eq!(scene.collider(id).unwrap().collision_group(), "NoCollide");
    }

    #[test]
    fn moved_body_updates_pose_and_keeps_mass() {
        let mut arena = InstanceArena::new();
        let id = spawn_dynamic_box(&mut arena);
        let mut scene = PhysicsScene::default();
        scene.sync(&arena);
        let initial_mass = scene.body(id).unwrap().mass;
        let rev = scene.revision();

        let moved = Pose::at(Vec3::new(4.0, 5.0, -3.0));
        arena.set_world_frame(id, moved);
        scene.sync(&arena);

        let changed: Vec<Element> = scene
            .changed_since(rev)
            .expect("incremental log stays valid")
            .collect();
        assert!(changed.contains(&Element::Body(id)));
        let body = scene.body(id).unwrap();
        assert_eq!(body.world, moved);
        assert_eq!(body.mass, initial_mass);
        assert_eq!(scene.collider(id).unwrap().world, moved);
    }

    #[test]
    fn limb_tracks_controller_acquisition_and_release() {
        let mut arena = InstanceArena::new();
        let mut root = ObjectComponent::at(Pose::IDENTITY);
        root.in_world = true;
        root.insert(BuiltinComponent::Movement(Default::default()), 1);
        let root = arena.allocate(
            ClassId::Object,
            "Character",
            InstanceComponent::Object(root),
        );
        let limb = spawn_dynamic_box(&mut arena);
        arena.set_parent(limb, Some(root)).unwrap();
        arena.object_mut(limb).unwrap().in_world = true;
        let mut scene = PhysicsScene::default();
        scene.sync(&arena);
        assert_eq!(scene.body(limb).unwrap().movement, None);

        for (step, mode, target, movement) in [
            (1.0, BodyMode::Kinematic, KinematicTarget::Rig, Some(root)),
            (2.0, BodyMode::Dynamic, KinematicTarget::default(), None),
        ] {
            let body = arena.object_mut(limb).unwrap().body.as_mut().unwrap();
            body.mode = mode;
            body.target = target;
            arena.set_world_frame(limb, Pose::at(Vec3::new(step, 2.0, 0.0)));
            scene.sync(&arena);
            assert_eq!(scene.body(limb).unwrap().movement, movement, "{mode:?}");
        }
    }
}
