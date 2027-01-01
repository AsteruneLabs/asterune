use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::instance::{InstanceId, JointComponent};
use crate::physics::scene::{BodyDesc, ColliderDesc, Element, PhysicsScene};
use crate::world::{Aabb, NetworkOwner, NetworkOwnershipRule};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssemblyPart {
    pub anchored: bool,
    pub mass: f32,
    pub position: glam::Vec3,
    pub size: glam::Vec3,
    pub velocity: glam::Vec3,
    pub rot_velocity: glam::Vec3,
    pub assembly_root: InstanceId,
    pub network_owner: NetworkOwner,
    pub network_ownership_rule: NetworkOwnershipRule,
    pub network_owner_cooldown: f32,
}

impl AssemblyPart {
    pub fn of_body(body: &BodyDesc) -> Self {
        Self {
            anchored: !body.dynamic(),
            mass: if body.massless { 0.0 } else { body.mass },
            position: body.world.position,
            size: body.half_extent * 2.0,
            velocity: body.linear_velocity,
            rot_velocity: body.angular_velocity,
            assembly_root: body.id,
            network_owner: body.network_owner,
            network_ownership_rule: body.ownership_rule,
            network_owner_cooldown: body.owner_cooldown,
        }
    }

    pub fn of_static(collider: &ColliderDesc) -> Self {
        Self {
            anchored: true,
            mass: collider.mass(),
            position: collider.world.position,
            size: collider.shape.size,
            velocity: glam::Vec3::ZERO,
            rot_velocity: glam::Vec3::ZERO,
            assembly_root: collider.id,
            network_owner: NetworkOwner::Server,
            network_ownership_rule: NetworkOwnershipRule::Automatic,
            network_owner_cooldown: 0.0,
        }
    }

    fn of_element(scene: &PhysicsScene, element: Element) -> Option<Self> {
        match element {
            Element::Body(id) => scene.body(id).map(Self::of_body),
            Element::Static(id) => scene
                .collider(id)
                .filter(|collider| collider.body.is_none())
                .map(Self::of_static),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhysicalLink {
    pub object0: InstanceId,
    pub object1: InstanceId,
    pub rigid: bool,
}

impl PhysicalLink {
    pub fn of_joint(joint: &JointComponent) -> Option<Self> {
        if !joint.enabled {
            return None;
        }
        let (Some(object0), Some(object1)) = (joint.object0, joint.object1) else {
            return None;
        };
        Some(Self {
            object0,
            object1,
            rigid: joint_is_rigid(joint.kind),
        })
    }
}

pub fn joint_is_rigid(kind: crate::instance::JointKind) -> bool {
    use crate::instance::JointKind;
    match kind {
        JointKind::Motor6D => true,
        JointKind::Socket => false,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssemblyInfo {
    pub root: InstanceId,
    pub parts: Vec<InstanceId>,
    pub anchored: bool,
    pub mechanism: usize,
    pub grounded: bool,
    slots: Vec<u32>,
    key: InstanceId,
}

#[derive(Clone, Copy, Debug)]
enum MembershipChange {
    Added {
        id: InstanceId,
    },
    Removed {
        id: InstanceId,
        slot: u32,
        last: u32,
    },
}

impl MembershipChange {
    fn id(&self) -> InstanceId {
        match self {
            Self::Added { id } | Self::Removed { id, .. } => *id,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AssemblyPartSet {
    ids: Vec<InstanceId>,
    parts: Vec<AssemblyPart>,
    revisions: Vec<u64>,
    lookup: HashMap<InstanceId, u32, crate::instance::BuildIdHasher>,
    populated: bool,
    dirty: Vec<u32>,
    dirty_mark: Vec<bool>,
    grouping_dirty: bool,
    touched: Vec<u32>,
    touched_mark: Vec<bool>,
    log_revision: u64,
    changes: Vec<MembershipChange>,
    written_scratch: Vec<Element>,
    regrouped: bool,
}

impl AssemblyPartSet {
    pub fn refresh(&mut self, scene: &PhysicsScene) {
        self.grouping_dirty = false;
        self.regrouped = false;
        self.changes.clear();
        for slot in self.touched.drain(..) {
            self.touched_mark[slot as usize] = false;
        }
        let mut written = std::mem::take(&mut self.written_scratch);
        written.clear();
        let has_changes = if self.populated
            && let Some(changed) = scene.changed_since(self.log_revision)
        {
            written.extend(changed);
            true
        } else {
            false
        };
        if !has_changes {
            self.written_scratch = written;
            self.rebuild(scene);
            return;
        }
        written.sort_unstable_by_key(|element| element.id());
        written.dedup();
        self.log_revision = scene.revision();
        for &element in &written {
            let id = element.id();
            let fresh = AssemblyPart::of_element(scene, element);
            match (fresh, self.slot(id)) {
                (Some(part), None) => self.join(id, part, self.log_revision),
                (None, Some(slot)) => self.leave(slot),
                (Some(updated), Some(slot)) => {
                    let previous = self.parts[slot];
                    let updated = AssemblyPart {
                        assembly_root: previous.assembly_root,
                        ..updated
                    };
                    if previous.anchored != updated.anchored || previous.mass != updated.mass {
                        self.grouping_dirty = true;
                        self.regrouped = true;
                    }
                    self.parts[slot] = updated;
                    self.revisions[slot] = self.log_revision;
                    if !std::mem::replace(&mut self.touched_mark[slot], true) {
                        self.touched.push(slot as u32);
                    }
                }
                (None, None) => {}
            }
        }
        self.written_scratch = written;
    }

    fn rebuild(&mut self, scene: &PhysicsScene) {
        self.populated = true;
        self.grouping_dirty = true;
        self.regrouped = true;
        self.ids.clear();
        self.parts.clear();
        self.revisions.clear();
        self.lookup.clear();
        self.dirty.clear();
        self.dirty_mark.clear();
        self.touched.clear();
        self.touched_mark.clear();
        let revision = scene.revision();
        let mut elements: Vec<(InstanceId, AssemblyPart)> = scene
            .bodies()
            .map(|body| (body.id, AssemblyPart::of_body(body)))
            .chain(
                scene
                    .colliders()
                    .filter(|collider| collider.body.is_none())
                    .map(|collider| (collider.id, AssemblyPart::of_static(collider))),
            )
            .collect();
        elements.sort_unstable_by_key(|(id, _)| *id);
        for (id, part) in elements {
            self.push(id, part, revision);
        }
        self.log_revision = revision;
    }

    fn push(&mut self, id: InstanceId, part: AssemblyPart, revision: u64) {
        self.lookup.insert(id, self.ids.len() as u32);
        self.ids.push(id);
        self.parts.push(part);
        self.revisions.push(revision);
        self.dirty_mark.push(false);
        self.touched_mark.push(false);
    }

    fn join(&mut self, id: InstanceId, part: AssemblyPart, revision: u64) {
        self.push(id, part, revision);
        self.grouping_dirty = true;
        self.changes.push(MembershipChange::Added { id });
        let slot = self.ids.len() - 1;
        self.touched_mark[slot] = true;
        self.touched.push(slot as u32);
    }

    fn leave(&mut self, slot: usize) {
        let id = self.ids[slot];
        let last = self.ids.len() as u32 - 1;
        self.swap_remove(slot);
        self.grouping_dirty = true;
        self.changes.push(MembershipChange::Removed {
            id,
            slot: slot as u32,
            last,
        });
    }

    fn swap_remove(&mut self, slot: usize) {
        let last = self.ids.len() - 1;
        let id = self.ids[slot];
        self.lookup.remove(&id);
        let remap = |list: &mut Vec<u32>, marks: &mut Vec<bool>| {
            if marks[slot] {
                list.retain(|other| *other as usize != slot);
            }
            if slot != last && marks[last] {
                for other in list.iter_mut() {
                    if *other as usize == last {
                        *other = slot as u32;
                    }
                }
            }
            marks.swap_remove(slot);
        };
        remap(&mut self.dirty, &mut self.dirty_mark);
        remap(&mut self.touched, &mut self.touched_mark);
        self.ids.swap_remove(slot);
        self.parts.swap_remove(slot);
        self.revisions.swap_remove(slot);
        if slot != last {
            self.lookup.insert(self.ids[slot], slot as u32);
        }
    }

    pub fn grouping_dirty(&self) -> bool {
        self.grouping_dirty
    }

    fn assembly_touched(&self, assembly: &AssemblyInfo) -> bool {
        assembly
            .slots
            .iter()
            .any(|slot| self.touched_mark[*slot as usize])
    }

    fn touched_slots(&self) -> &[u32] {
        &self.touched
    }

    fn touched(&mut self, slot: usize) {
        if std::mem::replace(&mut self.dirty_mark[slot], true) {
            return;
        }
        self.dirty.push(slot as u32);
    }

    pub fn take_dirty(&mut self) -> Vec<usize> {
        let dirty: Vec<usize> = self.dirty.iter().map(|slot| *slot as usize).collect();
        for slot in &dirty {
            self.dirty_mark[*slot] = false;
        }
        self.dirty.clear();
        dirty
    }

    pub fn apply_assembly_roots(&mut self, assemblies: &[AssemblyInfo]) {
        for assembly in assemblies {
            for slot in &assembly.slots {
                let slot = *slot as usize;
                if self.parts[slot].assembly_root == assembly.root {
                    continue;
                }
                self.parts[slot].assembly_root = assembly.root;
                self.touched(slot);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    pub fn ids(&self) -> &[InstanceId] {
        &self.ids
    }
    pub fn parts(&self) -> &[AssemblyPart] {
        &self.parts
    }
    pub fn slot(&self, id: InstanceId) -> Option<usize> {
        self.lookup.get(&id).map(|slot| *slot as usize)
    }
    pub fn get(&self, id: InstanceId) -> Option<&AssemblyPart> {
        self.parts.get(self.slot(id)?)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MovingAssemblyStage {
    moving_grounded: BTreeSet<InstanceId>,
    moving_animated: BTreeSet<InstanceId>,
    moving_dynamic: BTreeSet<InstanceId>,
    assembly_of_slot: Vec<u32>,
    loose_assemblies: Vec<u32>,
    mechanism_start: Vec<u32>,
    mechanism_members: Vec<u32>,
}

impl MovingAssemblyStage {
    pub fn update(
        &mut self,
        assemblies: &[AssemblyInfo],
        parts: &AssemblyPartSet,
        joints: &[(InstanceId, JointComponent)],
        full: bool,
    ) {
        self.update_patched(assemblies, parts, joints, full, full);
    }

    pub fn update_patched(
        &mut self,
        assemblies: &[AssemblyInfo],
        parts: &AssemblyPartSet,
        joints: &[(InstanceId, JointComponent)],
        reindex: bool,
        full: bool,
    ) {
        self.moving_animated.clear();
        if full {
            self.moving_grounded.clear();
            self.moving_dynamic.clear();
        } else if reindex {
            for change in &parts.changes {
                if let MembershipChange::Removed { id, .. } = change {
                    self.moving_grounded.remove(id);
                    self.moving_dynamic.remove(id);
                }
            }
        }
        let all = parts.parts();
        if reindex {
            self.assembly_of_slot.clear();
            self.assembly_of_slot.resize(all.len(), u32::MAX);
            self.loose_assemblies.clear();
            self.mechanism_start.clear();
            self.mechanism_start.resize(assemblies.len() + 1, 0);
            for (index, assembly) in assemblies.iter().enumerate() {
                for slot in &assembly.slots {
                    if let Some(entry) = self.assembly_of_slot.get_mut(*slot as usize) {
                        *entry = index as u32;
                    }
                }
                if !assembly.grounded {
                    self.loose_assemblies.push(index as u32);
                }
                if assembly.mechanism < assemblies.len() {
                    self.mechanism_start[assembly.mechanism + 1] += 1;
                }
            }
            for mechanism in 0..assemblies.len() {
                self.mechanism_start[mechanism + 1] += self.mechanism_start[mechanism];
            }
            self.mechanism_members.clear();
            self.mechanism_members
                .resize(self.mechanism_start[assemblies.len()] as usize, 0);
            let mut cursor = self.mechanism_start.clone();
            for (index, assembly) in assemblies.iter().enumerate() {
                if assembly.mechanism < assemblies.len() {
                    let at = &mut cursor[assembly.mechanism];
                    self.mechanism_members[*at as usize] = index as u32;
                    *at += 1;
                }
            }
        }
        let mut file = |assembly: &AssemblyInfo| {
            let moving = assembly.slots.iter().any(|slot| {
                let part = &all[*slot as usize];
                part.velocity.length_squared() > 1e-6 || part.rot_velocity.length_squared() > 1e-6
            });
            if !full {
                self.moving_grounded.remove(&assembly.root);
                self.moving_dynamic.remove(&assembly.root);
            }
            if moving && assembly.anchored {
                self.moving_grounded.insert(assembly.root);
            } else if moving {
                self.moving_dynamic.insert(assembly.root);
            }
        };
        if full {
            assemblies.iter().for_each(&mut file);
        } else {
            let mut touched: Vec<usize> = parts
                .touched_slots()
                .iter()
                .filter_map(|slot| self.assembly_of_slot.get(*slot as usize).copied())
                .filter(|index| *index != u32::MAX)
                .map(|index| index as usize)
                .collect();
            touched.sort_unstable();
            touched.dedup();
            for index in touched {
                if let Some(assembly) = assemblies.get(index) {
                    file(assembly);
                }
            }
        }
        for (_, joint) in joints {
            if !joint.enabled || !matches!(joint.kind, crate::instance::JointKind::Motor6D) {
                continue;
            }
            if let Some(root) = joint
                .object0
                .and_then(|part| parts.get(part))
                .map(|part| part.assembly_root)
            {
                self.moving_animated.insert(root);
            }
        }
    }

    pub fn moving_grounded(&self) -> &BTreeSet<InstanceId> {
        &self.moving_grounded
    }
    pub fn moving_animated(&self) -> &BTreeSet<InstanceId> {
        &self.moving_animated
    }
    pub fn moving_dynamic(&self) -> &BTreeSet<InstanceId> {
        &self.moving_dynamic
    }
}

pub const OWNERSHIP_RADIUS: f32 = 70.0;
pub const OWNERSHIP_RELEASE_RADIUS: f32 = 89.6;
const OWNERSHIP_SWITCH_COOLDOWN: f32 = 1.0;
const OWNERSHIP_HYSTERESIS: f32 = 3.36;
const OWNERSHIP_HYSTERESIS_RATIO: f32 = 0.75;
pub const OWNERSHIP_CONTACT_REACH: f32 = 0.42;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct OwnerRanking {
    closest: Option<(i64, f32)>,
    held: Option<(i64, f32)>,
}

impl OwnerRanking {
    fn rank<'a>(
        current: NetworkOwner,
        players: impl Iterator<Item = &'a (i64, Aabb)>,
        mechanism: &Aabb,
    ) -> Self {
        let mut ranking = Self::default();
        for (id, body) in players {
            let distance = body.gap(mechanism);
            if ranking
                .closest
                .is_none_or(|(_, best)| distance.total_cmp(&best).is_lt())
            {
                ranking.closest = Some((*id, distance));
            }
            if current == NetworkOwner::Player(*id) {
                ranking.held = Some((*id, distance));
            }
        }
        ranking
    }

    #[cfg(test)]
    pub fn of(current: NetworkOwner, distances: &[(i64, f32)]) -> Self {
        Self {
            closest: distances
                .iter()
                .copied()
                .min_by(|(_, a), (_, b)| a.total_cmp(b)),
            held: match current {
                NetworkOwner::Player(id) => {
                    distances.iter().copied().find(|(player, _)| *player == id)
                }
                NetworkOwner::Server => None,
            },
        }
    }
}

pub fn automatic_owner(current: NetworkOwner, ranking: OwnerRanking) -> NetworkOwner {
    let OwnerRanking { closest, held } = ranking;
    let held = held.filter(|(_, distance)| *distance <= OWNERSHIP_RELEASE_RADIUS);
    if let Some((current_id, current_distance)) = held {
        let Some((closest_id, closest_distance)) = closest else {
            return current;
        };
        if closest_id == current_id {
            return current;
        }
        let threshold = (current_distance * OWNERSHIP_HYSTERESIS_RATIO)
            .max(current_distance - OWNERSHIP_HYSTERESIS);
        return if closest_distance < threshold {
            NetworkOwner::Player(closest_id)
        } else {
            current
        };
    }
    closest
        .filter(|(_, distance)| *distance <= OWNERSHIP_RADIUS)
        .map_or(NetworkOwner::Server, |(id, _)| NetworkOwner::Player(id))
}

fn contact_claim(current: NetworkOwner, ranking: OwnerRanking) -> bool {
    let Some((challenger, distance)) = ranking.closest else {
        return false;
    };
    if distance > OWNERSHIP_CONTACT_REACH || current == NetworkOwner::Player(challenger) {
        return false;
    }
    match current {
        NetworkOwner::Server => true,
        NetworkOwner::Player(_) => ranking
            .held
            .is_none_or(|(_, held)| held > OWNERSHIP_CONTACT_REACH),
    }
}

pub fn update_network_owners(
    parts: &mut AssemblyPartSet,
    assemblies: &[AssemblyInfo],
    stage: &MovingAssemblyStage,
    players: &[(i64, Option<Aabb>)],
    silent: &[i64],
    visible: Option<impl Fn(i64, InstanceId) -> bool>,
    authority: crate::world::PhysicsAuthority,
    dt: f32,
    full: bool,
) {
    let indexed = !full && stage.mechanism_start.len() == assemblies.len() + 1;
    let members: BTreeMap<usize, Vec<usize>> = if indexed {
        let mut mechanisms: Vec<usize> = stage
            .loose_assemblies
            .iter()
            .map(|index| assemblies[*index as usize].mechanism)
            .chain(
                parts
                    .touched_slots()
                    .iter()
                    .filter_map(|slot| stage.assembly_of_slot.get(*slot as usize))
                    .filter(|index| **index != u32::MAX)
                    .filter(|index| !assemblies[**index as usize].anchored)
                    .map(|index| assemblies[*index as usize].mechanism),
            )
            .collect();
        mechanisms.sort_unstable();
        mechanisms.dedup();
        mechanisms
            .into_iter()
            .map(|mechanism| {
                let (from, to) = (
                    stage.mechanism_start[mechanism] as usize,
                    stage.mechanism_start[mechanism + 1] as usize,
                );
                let indices = stage.mechanism_members[from..to]
                    .iter()
                    .map(|index| *index as usize)
                    .collect();
                (mechanism, indices)
            })
            .collect()
    } else {
        wanted_mechanisms(parts, assemblies, full)
    };
    assign_owners(
        parts, assemblies, &members, players, silent, visible, authority, dt,
    );
}

fn wanted_mechanisms(
    parts: &AssemblyPartSet,
    assemblies: &[AssemblyInfo],
    full: bool,
) -> BTreeMap<usize, Vec<usize>> {
    let mut wanted = vec![false; assemblies.len()];
    let mut settled = vec![true; assemblies.len()];
    let mut rules: Vec<Option<NetworkOwnershipRule>> = vec![None; assemblies.len()];
    for assembly in assemblies {
        let mechanism = assembly.mechanism;
        if wanted[mechanism] {
            continue;
        }
        if !assembly.grounded || (!assembly.anchored && parts.assembly_touched(assembly)) {
            wanted[mechanism] = true;
            continue;
        }
        if full && settled[mechanism] {
            for slot in &assembly.slots {
                let part = &parts.parts[*slot as usize];
                let rule = *rules[mechanism].get_or_insert(part.network_ownership_rule);
                if part.network_owner != NetworkOwner::Server
                    || part.network_owner_cooldown != 0.0
                    || part.network_ownership_rule != rule
                {
                    settled[mechanism] = false;
                    break;
                }
            }
        }
    }
    if full {
        for (wanted, settled) in wanted.iter_mut().zip(&settled) {
            *wanted |= !settled;
        }
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, assembly) in assemblies.iter().enumerate() {
        if wanted[assembly.mechanism] {
            members.entry(assembly.mechanism).or_default().push(index);
        }
    }
    members
}

fn assign_owners(
    parts: &mut AssemblyPartSet,
    assemblies: &[AssemblyInfo],
    members: &BTreeMap<usize, Vec<usize>>,
    players: &[(i64, Option<Aabb>)],
    silent: &[i64],
    visible: Option<impl Fn(i64, InstanceId) -> bool>,
    authority: crate::world::PhysicsAuthority,
    dt: f32,
) {
    let ranked: Vec<(i64, Aabb)> = players
        .iter()
        .filter(|(player, _)| !silent.contains(player))
        .filter_map(|&(player, position)| Some((player, position?)))
        .collect();
    for indices in members.values() {
        let grounded = assemblies[indices[0]].grounded;
        let Some(primary) = indices
            .iter()
            .copied()
            .filter(|index| !assemblies[*index].anchored)
            .max_by(|a, b| {
                let mass = |index: usize| {
                    parts
                        .slot(assemblies[index].root)
                        .map_or(0.0, |slot| parts.parts[slot].mass)
                };
                mass(*a).total_cmp(&mass(*b)).then_with(|| b.cmp(a))
            })
            .or(indices.first().copied())
        else {
            continue;
        };
        let Some(root_slot) = parts.slot(assemblies[primary].root) else {
            continue;
        };
        let root_part = &parts.parts[root_slot];
        let mut owner = root_part.network_owner;
        let mut rule = root_part.network_ownership_rule;
        let mut cooldown = (root_part.network_owner_cooldown - dt.max(0.0)).max(0.0);
        if rule == NetworkOwnershipRule::Manual
            && matches!(owner, NetworkOwner::Player(id) if !players.iter().any(|(player, _)| *player == id))
        {
            owner = NetworkOwner::Server;
            rule = NetworkOwnershipRule::Automatic;
            cooldown = 0.0;
        }
        let eligible = |player| {
            visible.as_ref().is_none_or(|admits| {
                indices.iter().all(|&index| {
                    assemblies[index]
                        .parts
                        .iter()
                        .all(|&part| admits(player, part))
                })
            })
        };
        if grounded
            || (rule == NetworkOwnershipRule::Automatic
                && authority == crate::world::PhysicsAuthority::Server)
            || (rule == NetworkOwnershipRule::Manual
                && matches!(owner, NetworkOwner::Player(id) if !eligible(id)))
        {
            owner = NetworkOwner::Server;
            cooldown = 0.0;
        } else if rule == NetworkOwnershipRule::Automatic {
            let bounds = mechanism_bounds(parts, assemblies, indices);
            let candidates = ranked.iter().filter(|(player, _)| eligible(*player));
            let ranking = OwnerRanking::rank(owner, candidates, &bounds);
            if matches!(owner, NetworkOwner::Player(_)) && ranking.held.is_none() {
                cooldown = 0.0;
            }
            let candidate = automatic_owner(owner, ranking);
            if candidate != owner && (cooldown == 0.0 || contact_claim(owner, ranking)) {
                owner = candidate;
                cooldown = OWNERSHIP_SWITCH_COOLDOWN;
            }
        }
        for index in indices {
            for slot in &assemblies[*index].slots {
                let slot = *slot as usize;
                let part = &mut parts.parts[slot];
                if part.anchored
                    || part.network_owner == owner
                        && part.network_ownership_rule == rule
                        && part.network_owner_cooldown == cooldown
                {
                    continue;
                }
                part.network_owner = owner;
                part.network_ownership_rule = rule;
                part.network_owner_cooldown = cooldown;
                parts.touched(slot);
            }
        }
    }
}

fn mechanism_bounds(
    parts: &AssemblyPartSet,
    assemblies: &[AssemblyInfo],
    indices: &[usize],
) -> Aabb {
    let mut min = glam::Vec3::splat(f32::INFINITY);
    let mut max = glam::Vec3::splat(f32::NEG_INFINITY);
    for index in indices {
        let (centre, half) = assembly_bounds(parts, &assemblies[*index]);
        min = min.min(centre - half);
        max = max.max(centre + half);
    }
    Aabb { min, max }
}

fn assembly_bounds(parts: &AssemblyPartSet, assembly: &AssemblyInfo) -> (glam::Vec3, glam::Vec3) {
    let mut min = glam::Vec3::splat(f32::INFINITY);
    let mut max = glam::Vec3::splat(f32::NEG_INFINITY);
    for slot in &assembly.slots {
        let part = &parts.parts[*slot as usize];
        let half = part.size.abs() * 0.5;
        min = min.min(part.position - half);
        max = max.max(part.position + half);
    }
    if !min.is_finite() || !max.is_finite() {
        let position = parts
            .slot(assembly.root)
            .map_or(glam::Vec3::ZERO, |slot| parts.parts[slot].position);
        return (position, glam::Vec3::ZERO);
    }
    ((min + max) * 0.5, (max - min) * 0.5)
}

pub fn assembly_fingerprint(parts: &AssemblyPartSet, links: &[PhysicalLink]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |value: u64| {
        hash ^= value;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    };
    mix(parts.len() as u64);
    for (id, part) in parts.ids().iter().zip(parts.parts()) {
        mix(*id);
        mix(u64::from(part.anchored));
        mix(u64::from(part.mass.to_bits()));
    }
    mix(links.len() as u64);
    for link in links {
        mix(link.object0);
        mix(link.object1);
        mix(u64::from(link.rigid));
    }
    hash
}

pub fn build_assemblies(parts: &AssemblyPartSet, links: &[PhysicalLink]) -> Vec<AssemblyInfo> {
    fn find(parent: &mut [u32], index: u32) -> u32 {
        let mut root = index;
        while parent[root as usize] != root {
            root = parent[root as usize];
        }
        let mut cursor = index;
        while parent[cursor as usize] != root {
            let next = parent[cursor as usize];
            parent[cursor as usize] = root;
            cursor = next;
        }
        root
    }
    let ids = parts.ids();
    let all = parts.parts();
    let count = ids.len();
    let mut parent: Vec<u32> = (0..count as u32).collect();
    let slots_of =
        |link: &PhysicalLink| Some((parts.slot(link.object0)?, parts.slot(link.object1)?));
    for link in links.iter().filter(|link| link.rigid) {
        let Some((a, b)) = slots_of(link) else {
            continue;
        };
        let ra = find(&mut parent, a as u32);
        let rb = find(&mut parent, b as u32);
        if ra != rb {
            parent[rb as usize] = ra;
        }
    }
    let roots: Vec<u32> = (0..count as u32)
        .map(|slot| find(&mut parent, slot))
        .collect();
    let mut order: Vec<u32> = (0..count as u32).collect();
    order.sort_unstable_by_key(|slot| (ids[roots[*slot as usize] as usize], ids[*slot as usize]));
    let mut assembly_of_root: Vec<u32> = vec![u32::MAX; count];
    let mut assemblies: Vec<AssemblyInfo> = Vec::new();
    let mut start = 0;
    while start < order.len() {
        let root_slot = roots[order[start] as usize];
        let mut end = start + 1;
        while end < order.len() && roots[order[end] as usize] == root_slot {
            end += 1;
        }
        let group = &order[start..end];
        let anchored = group.iter().any(|slot| all[*slot as usize].anchored);
        let root = group
            .iter()
            .filter(|slot| all[**slot as usize].anchored == anchored)
            .max_by(|a, b| {
                all[**a as usize]
                    .mass
                    .total_cmp(&all[**b as usize].mass)
                    .then_with(|| ids[**b as usize].cmp(&ids[**a as usize]))
            })
            .map(|slot| ids[*slot as usize])
            .unwrap();
        assembly_of_root[root_slot as usize] = assemblies.len() as u32;
        assemblies.push(AssemblyInfo {
            root,
            parts: group.iter().map(|slot| ids[*slot as usize]).collect(),
            anchored,
            mechanism: 0,
            grounded: anchored,
            slots: group.to_vec(),
            key: ids[root_slot as usize],
        });
        start = end;
    }

    let mut mechanism_parent: Vec<u32> = (0..assemblies.len() as u32).collect();
    for link in links.iter().filter(|link| !link.rigid) {
        let Some((a, b)) = slots_of(link) else {
            continue;
        };
        let a = assembly_of_root[roots[a] as usize];
        let b = assembly_of_root[roots[b] as usize];
        let (ra, rb) = (
            find(&mut mechanism_parent, a),
            find(&mut mechanism_parent, b),
        );
        if ra != rb {
            mechanism_parent[rb as usize] = ra;
        }
    }
    let mut numbering: Vec<u32> = vec![u32::MAX; assemblies.len()];
    let mut next = 0;
    let mut grounded: Vec<bool> = vec![false; assemblies.len()];
    for index in 0..assemblies.len() {
        let root = find(&mut mechanism_parent, index as u32) as usize;
        if numbering[root] == u32::MAX {
            numbering[root] = next;
            next += 1;
        }
        assemblies[index].mechanism = numbering[root] as usize;
        if assemblies[index].anchored {
            grounded[root] = true;
        }
    }
    for index in 0..assemblies.len() {
        let root = find(&mut mechanism_parent, index as u32) as usize;
        assemblies[index].grounded = grounded[root];
    }
    assemblies
}

pub(crate) fn patch_assemblies(
    assemblies: &mut Vec<AssemblyInfo>,
    parts: &AssemblyPartSet,
    links: &[PhysicalLink],
    stage: &MovingAssemblyStage,
) -> Option<Vec<AssemblyInfo>> {
    const MADE: u32 = u32::MAX;
    if parts.regrouped || parts.changes.is_empty() || assemblies.is_empty() {
        return None;
    }
    let joined = |id: InstanceId| {
        links
            .iter()
            .any(|link| link.object0 == id || link.object1 == id)
    };
    if parts.changes.iter().any(|change| joined(change.id())) {
        return None;
    }
    let removed = parts
        .changes
        .iter()
        .filter(|change| matches!(change, MembershipChange::Removed { .. }))
        .count();
    let before = (parts.len() + removed).checked_sub(parts.changes.len() - removed)?;
    if stage.assembly_of_slot.len() != before {
        return None;
    }
    let mut assembly_of = stage.assembly_of_slot.clone();
    let mut doomed = vec![false; assemblies.len()];
    let mut moves: Vec<(usize, u32, u32)> = Vec::new();
    let mut made: Vec<InstanceId> = Vec::new();
    for change in &parts.changes {
        match *change {
            MembershipChange::Added { id } => {
                assembly_of.push(MADE);
                made.push(id);
            }
            MembershipChange::Removed { id, slot, last } => {
                let (slot, last) = (slot as usize, last as usize);
                if last + 1 != assembly_of.len() || slot > last {
                    return None;
                }
                match assembly_of[slot] {
                    MADE => made.retain(|other| *other != id),
                    index => {
                        let assembly = assemblies.get(index as usize)?;
                        if assembly.slots.len() != 1 || doomed[index as usize] {
                            return None;
                        }
                        doomed[index as usize] = true;
                    }
                }
                let moved = assembly_of[last];
                if slot != last && moved != MADE {
                    moves.push((moved as usize, last as u32, slot as u32));
                }
                assembly_of[slot] = moved;
                assembly_of.pop();
            }
        }
    }
    let mut added: Vec<AssemblyInfo> = Vec::with_capacity(made.len());
    for id in made {
        let slot = parts.slot(id)?;
        let anchored = parts.parts()[slot].anchored;
        added.push(AssemblyInfo {
            root: id,
            parts: vec![id],
            anchored,
            mechanism: usize::MAX,
            grounded: anchored,
            slots: vec![slot as u32],
            key: id,
        });
    }
    added.sort_unstable_by_key(|assembly| assembly.key);
    for (index, from, to) in moves {
        let slot = assemblies[index]
            .slots
            .iter_mut()
            .find(|slot| **slot == from);
        *slot.expect("a moved part is in the assembly the index names") = to;
    }
    let mechanisms = assemblies.len() + added.len();
    let mut number = vec![usize::MAX; mechanisms];
    let mut next = 0;
    let kept_last = assemblies
        .iter()
        .zip(&doomed)
        .rev()
        .find(|(_, doomed)| !**doomed)
        .map(|(assembly, _)| assembly.key);
    if added
        .first()
        .is_none_or(|first| kept_last.is_none_or(|last| first.key > last))
    {
        let mut index = 0;
        assemblies.retain(|_| {
            index += 1;
            !doomed[index - 1]
        });
        let kept = assemblies.len();
        assemblies.extend(added.iter().cloned());
        for (at, assembly) in assemblies.iter_mut().enumerate() {
            let label = if at < kept {
                assembly.mechanism
            } else {
                assemblies_mechanism_label(mechanisms, at - kept, added.len())
            };
            if number[label] == usize::MAX {
                number[label] = next;
                next += 1;
            }
            assembly.mechanism = number[label];
        }
        return Some(added);
    }
    let mut merged = Vec::with_capacity(assemblies.len() + added.len());
    let mut old = std::mem::take(assemblies)
        .into_iter()
        .zip(doomed)
        .filter(|(_, doomed)| !doomed)
        .map(|(assembly, _)| assembly)
        .peekable();
    let mut new = added.iter().cloned().enumerate().peekable();
    loop {
        let take_new = match (old.peek(), new.peek()) {
            (None, None) => break,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (Some(old), Some((_, new))) => new.key < old.key,
        };
        let (mut assembly, label) = if take_new {
            let (index, assembly) = new.next().expect("peeked");
            let label = assemblies_mechanism_label(mechanisms, index, added.len());
            (assembly, label)
        } else {
            let assembly = old.next().expect("peeked");
            let label = assembly.mechanism;
            (assembly, label)
        };
        if number[label] == usize::MAX {
            number[label] = next;
            next += 1;
        }
        assembly.mechanism = number[label];
        merged.push(assembly);
    }
    *assemblies = merged;
    Some(added)
}

fn assemblies_mechanism_label(mechanisms: usize, index: usize, made: usize) -> usize {
    mechanisms - made + index
}

#[cfg(test)]
mod network_ownership_tests {
    use super::{
        OWNERSHIP_CONTACT_REACH, OWNERSHIP_RADIUS, OWNERSHIP_RELEASE_RADIUS, OwnerRanking,
        automatic_owner, contact_claim,
    };
    use crate::world::NetworkOwner;

    #[test]
    fn distant_assemblies_server_owned() {
        assert_eq!(
            automatic_owner(
                NetworkOwner::Server,
                OwnerRanking::of(NetworkOwner::Server, &[(1, OWNERSHIP_RADIUS + 40.0)])
            ),
            NetworkOwner::Server
        );
        assert_eq!(
            automatic_owner(
                NetworkOwner::Server,
                OwnerRanking::of(NetworkOwner::Server, &[])
            ),
            NetworkOwner::Server
        );
        assert_eq!(
            automatic_owner(
                NetworkOwner::Server,
                OwnerRanking::of(NetworkOwner::Server, &[(1, OWNERSHIP_RADIUS - 1.0)])
            ),
            NetworkOwner::Player(1)
        );
    }

    #[test]
    fn ownership_release_hysteresis() {
        let owner = NetworkOwner::Player(1);
        for distance in [OWNERSHIP_RADIUS + 1.0, OWNERSHIP_RELEASE_RADIUS - 1.0] {
            assert_eq!(
                automatic_owner(owner, OwnerRanking::of(owner, &[(1, distance)])),
                owner,
                "dropped the assembly at {distance} metres"
            );
        }
        assert_eq!(
            automatic_owner(
                owner,
                OwnerRanking::of(owner, &[(1, OWNERSHIP_RELEASE_RADIUS + 1.0)])
            ),
            NetworkOwner::Server
        );
    }

    #[test]
    fn ownership_transfers_when_owner_leaves() {
        assert_eq!(
            automatic_owner(
                NetworkOwner::Player(1),
                OwnerRanking::of(NetworkOwner::Player(1), &[(2, 30.0)])
            ),
            NetworkOwner::Player(2)
        );
    }

    #[test]
    fn nearer_player_claims_ownership() {
        let owner = NetworkOwner::Player(1);
        assert_eq!(
            automatic_owner(owner, OwnerRanking::of(owner, &[(1, 4.0), (2, 0.0)])),
            NetworkOwner::Player(2),
            "a player touching it lost to one standing four metres away"
        );
        assert_eq!(
            automatic_owner(owner, OwnerRanking::of(owner, &[(1, 4.0), (2, 3.5)])),
            owner,
            "a barely-nearer player took an assembly that was not theirs"
        );
    }

    #[test]
    fn contact_claim_bypasses_cooldown() {
        assert!(contact_claim(
            NetworkOwner::Player(1),
            OwnerRanking::of(
                NetworkOwner::Player(1),
                &[(1, 1.68), (2, OWNERSHIP_CONTACT_REACH - 0.14)]
            )
        ));
        assert!(!contact_claim(
            NetworkOwner::Player(1),
            OwnerRanking::of(NetworkOwner::Player(1), &[(1, 0.056), (2, 0.028)])
        ));
        assert!(!contact_claim(
            NetworkOwner::Player(1),
            OwnerRanking::of(NetworkOwner::Player(1), &[(1, 2.52), (2, 1.12)])
        ));
        assert!(contact_claim(
            NetworkOwner::Server,
            OwnerRanking::of(NetworkOwner::Server, &[(2, 0.14)])
        ));
    }
}

#[cfg(test)]
mod build_tests {
    use super::*;
    use crate::world::{NetworkOwner, NetworkOwnershipRule};

    fn reference_build(parts: &AssemblyPartSet, links: &[PhysicalLink]) -> Vec<AssemblyInfo> {
        fn find(parent: &mut BTreeMap<InstanceId, InstanceId>, id: InstanceId) -> InstanceId {
            let value = parent[&id];
            if value == id {
                id
            } else {
                let root = find(parent, value);
                parent.insert(id, root);
                root
            }
        }
        let mut parent: BTreeMap<_, _> = parts.ids().iter().map(|id| (*id, *id)).collect();
        for link in links.iter().filter(|link| link.rigid) {
            if !parent.contains_key(&link.object0) || !parent.contains_key(&link.object1) {
                continue;
            }
            let ra = find(&mut parent, link.object0);
            let rb = find(&mut parent, link.object1);
            if ra != rb {
                parent.insert(rb, ra);
            }
        }
        let mut groups: BTreeMap<InstanceId, BTreeSet<InstanceId>> = BTreeMap::new();
        for id in parts.ids().iter().copied() {
            let root = find(&mut parent, id);
            groups.entry(root).or_default().insert(id);
        }
        let mut assemblies: Vec<AssemblyInfo> = groups
            .into_iter()
            .map(|(key, ids)| {
                let parts_in_group: Vec<_> = ids.into_iter().collect();
                let at = |id: &InstanceId| &parts.parts()[parts.slot(*id).unwrap()];
                let anchored = parts_in_group.iter().any(|id| at(id).anchored);
                let root = parts_in_group
                    .iter()
                    .copied()
                    .filter(|id| at(id).anchored == anchored)
                    .max_by(|a, b| at(a).mass.total_cmp(&at(b).mass).then_with(|| b.cmp(a)))
                    .unwrap();
                let slots = parts_in_group
                    .iter()
                    .map(|id| parts.slot(*id).unwrap() as u32)
                    .collect();
                AssemblyInfo {
                    root,
                    parts: parts_in_group,
                    anchored,
                    mechanism: 0,
                    grounded: anchored,
                    slots,
                    key,
                }
            })
            .collect();

        let mut assembly_of_root: BTreeMap<InstanceId, usize> = BTreeMap::new();
        for (index, assembly) in assemblies.iter().enumerate() {
            let root = find(&mut parent, assembly.root);
            assembly_of_root.insert(root, index);
        }
        let mut mechanism_parent: Vec<usize> = (0..assemblies.len()).collect();
        fn find_mechanism(parent: &mut [usize], index: usize) -> usize {
            let mut root = index;
            while parent[root] != root {
                root = parent[root];
            }
            let mut cursor = index;
            while parent[cursor] != root {
                let next = parent[cursor];
                parent[cursor] = root;
                cursor = next;
            }
            root
        }
        for link in links.iter().filter(|link| !link.rigid) {
            if !parent.contains_key(&link.object0) || !parent.contains_key(&link.object1) {
                continue;
            }
            let a = assembly_of_root[&find(&mut parent, link.object0)];
            let b = assembly_of_root[&find(&mut parent, link.object1)];
            let (ra, rb) = (
                find_mechanism(&mut mechanism_parent, a),
                find_mechanism(&mut mechanism_parent, b),
            );
            if ra != rb {
                mechanism_parent[rb] = ra;
            }
        }
        let mut numbering: BTreeMap<usize, usize> = BTreeMap::new();
        let mut grounded: Vec<bool> = vec![false; assemblies.len()];
        for index in 0..assemblies.len() {
            let root = find_mechanism(&mut mechanism_parent, index);
            let next = numbering.len();
            let mechanism = *numbering.entry(root).or_insert(next);
            assemblies[index].mechanism = mechanism;
            if assemblies[index].anchored {
                grounded[root] = true;
            }
        }
        for index in 0..assemblies.len() {
            let root = find_mechanism(&mut mechanism_parent, index);
            assemblies[index].grounded = grounded[root];
        }
        assemblies
    }

    fn part(anchored: bool, mass: f32) -> AssemblyPart {
        AssemblyPart {
            anchored,
            mass,
            position: glam::Vec3::ZERO,
            size: glam::Vec3::ONE,
            velocity: glam::Vec3::ZERO,
            rot_velocity: glam::Vec3::ZERO,
            assembly_root: 0,
            network_owner: NetworkOwner::Server,
            network_ownership_rule: NetworkOwnershipRule::Automatic,
            network_owner_cooldown: 0.0,
        }
    }

    #[test]
    fn patched_assemblies_match_rebuild() {
        let mut seed = 0x51f1_5eed_c0ff_ee01u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..100 {
            let mut set = AssemblyPartSet::default();
            let mut fresh_id: InstanceId = 500;
            let mut fresh = |next: &mut dyn FnMut() -> u64| {
                fresh_id += 1 + next() % 3;
                fresh_id
            };
            let count = 2 + (next() % 200) as usize;
            for _ in 0..count {
                let id = fresh(&mut next);
                set.push(id, part(next() % 5 == 0, (next() % 4) as f32), 0);
            }
            let ids = set.ids().to_vec();
            let links: Vec<PhysicalLink> = (0..next() % (count as u64 / 2 + 1))
                .map(|_| PhysicalLink {
                    object0: ids[(next() % count as u64) as usize],
                    object1: ids[(next() % count as u64) as usize],
                    rigid: next() % 3 != 0,
                })
                .collect();
            let linked = |id: InstanceId| links.iter().any(|l| l.object0 == id || l.object1 == id);
            let mut assemblies = build_assemblies(&set, &links);
            let mut stage = MovingAssemblyStage::default();
            stage.update(&assemblies, &set, &[], true);
            let mut kept = stage.clone();
            for refresh in 0..6 {
                set.changes.clear();
                set.regrouped = false;
                for _ in 0..1 + next() % 12 {
                    let free: Vec<usize> = (0..set.len())
                        .filter(|slot| !linked(set.ids()[*slot]))
                        .collect();
                    if next() % 2 == 0 && !free.is_empty() {
                        set.leave(free[(next() % free.len() as u64) as usize]);
                    } else {
                        let low = 1 + next() % 499;
                        let id = if next() % 4 == 0 && set.slot(low).is_none() {
                            low
                        } else {
                            fresh(&mut next)
                        };
                        let mut made = part(next() % 4 == 0, (next() % 4) as f32);
                        if next() % 3 == 0 {
                            made.velocity = glam::Vec3::new(1.0, 0.0, 0.0);
                        }
                        set.join(id, made, 0);
                    }
                }
                let expected = build_assemblies(&set, &links);
                let made = patch_assemblies(&mut assemblies, &set, &links, &stage)
                    .unwrap_or_else(|| panic!("round {round} refresh {refresh}: refused"));
                assert_eq!(assemblies, expected, "round {round} refresh {refresh}");
                for assembly in &made {
                    assert!(expected.iter().any(|built| built.root == assembly.root
                        && built.parts == assembly.parts
                        && built.slots == assembly.slots));
                }
                stage.update(&assemblies, &set, &[], true);
                kept.update_patched(&assemblies, &set, &[], true, false);
                assert_eq!(
                    kept, stage,
                    "round {round} refresh {refresh}: the kept stage"
                );
            }
            if let Some(slot) = (0..set.len()).find(|slot| linked(set.ids()[*slot])) {
                set.changes.clear();
                set.leave(slot);
                let before = assemblies.clone();
                assert!(patch_assemblies(&mut assemblies, &set, &links, &stage).is_none());
                assert_eq!(assemblies, before, "a refused patch changes nothing");
            }
        }
    }

    #[test]
    fn slot_builder_matches_map_builder() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..200 {
            let count = 1 + (next() % 300) as usize;
            let mut set = AssemblyPartSet::default();
            let mut ids: Vec<InstanceId> = (0..count as u64).map(|i| 1000 + i * 7).collect();
            for i in (1..ids.len()).rev() {
                ids.swap(i, (next() % (i as u64 + 1)) as usize);
            }
            for id in &ids {
                let mass = (next() % 4) as f32;
                set.push(*id, part(next() % 5 == 0, mass), 0);
            }
            let links: Vec<PhysicalLink> = (0..(next() % (count as u64 + 1)))
                .map(|_| PhysicalLink {
                    object0: if next() % 20 == 0 {
                        7
                    } else {
                        ids[(next() % count as u64) as usize]
                    },
                    object1: ids[(next() % count as u64) as usize],
                    rigid: next() % 3 != 0,
                })
                .collect();
            assert_eq!(
                build_assemblies(&set, &links),
                reference_build(&set, &links),
                "round {round}"
            );
        }
    }
}
