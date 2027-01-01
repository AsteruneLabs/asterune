use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use rapier3d::prelude::*;

use crate::world::settling_tree::SettlingTree;

#[derive(Default)]
pub(super) struct SceneBroadPhase {
    inner: BroadPhaseMultiSap,
    statics: StaticColliderIndex,
    movers: HashMap<ColliderHandle, MoverPairs>,
    mover_tree: SettlingTree<ColliderHandle>,
    mover_tree_live: bool,
    inner_modified: Vec<ColliderHandle>,
    inner_removed: Vec<ColliderHandle>,
    overlapping: Vec<ColliderHandle>,
    added: Vec<ColliderHandle>,
    gone: Vec<ColliderHandle>,
}

#[derive(Default)]
struct MoverPairs {
    statics: Vec<ColliderHandle>,
    fat: Option<rapier3d::parry::bounding_volume::Aabb>,
}

const MOVER_MARGIN: f32 = 0.2;

#[derive(Default)]
struct StaticColliderIndex {
    entries: HashMap<ColliderHandle, StaticEntry>,
    tree: SettlingTree<ColliderHandle>,
}

struct StaticEntry {
    aabb: rapier3d::parry::bounding_volume::Aabb,
    movers: HashSet<ColliderHandle>,
}

impl StaticColliderIndex {
    fn contains(&self, handle: ColliderHandle) -> bool {
        self.entries.contains_key(&handle)
    }

    fn remove(&mut self, handle: ColliderHandle) -> HashSet<ColliderHandle> {
        let Some(entry) = self.entries.remove(&handle) else {
            return HashSet::default();
        };
        self.tree.remove(handle);
        entry.movers
    }

    fn place(
        &mut self,
        handle: ColliderHandle,
        aabb: rapier3d::parry::bounding_volume::Aabb,
    ) -> bool {
        use rapier3d::parry::bounding_volume::BoundingVolume;
        let filed = match self.entries.entry(handle) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                if entry.get().aabb.contains(&aabb) {
                    return false;
                }
                let grown = aabb.loosened(MOVER_MARGIN);
                entry.get_mut().aabb = grown;
                grown
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(StaticEntry {
                    aabb,
                    movers: HashSet::default(),
                });
                aabb
            }
        };
        self.tree.set(handle, filed);
        true
    }

    fn query_into(
        &self,
        aabb: &rapier3d::parry::bounding_volume::Aabb,
        found: &mut Vec<ColliderHandle>,
    ) {
        found.clear();
        self.tree.intersecting(aabb, |handle| {
            found.push(handle);
            true
        });
        found.sort_unstable_by_key(|handle| handle_key(*handle));
    }

    #[cfg(test)]
    fn query(&self, aabb: &rapier3d::parry::bounding_volume::Aabb) -> Vec<ColliderHandle> {
        let mut found = Vec::new();
        self.query_into(aabb, &mut found);
        found
    }
}

fn handle_key(handle: ColliderHandle) -> (u32, u32) {
    handle.into_raw_parts()
}

fn sorted_difference(
    old: &[ColliderHandle],
    new: &[ColliderHandle],
    added: &mut Vec<ColliderHandle>,
    removed: &mut Vec<ColliderHandle>,
) {
    added.clear();
    removed.clear();
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        match handle_key(old[i]).cmp(&handle_key(new[j])) {
            std::cmp::Ordering::Less => {
                removed.push(old[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                added.push(new[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    removed.extend_from_slice(&old[i..]);
    added.extend_from_slice(&new[j..]);
}

fn sorted_insert(list: &mut Vec<ColliderHandle>, handle: ColliderHandle) {
    if let Err(at) = list.binary_search_by_key(&handle_key(handle), |other| handle_key(*other)) {
        list.insert(at, handle);
    }
}

fn sorted_remove(list: &mut Vec<ColliderHandle>, handle: ColliderHandle) {
    if let Ok(at) = list.binary_search_by_key(&handle_key(handle), |other| handle_key(*other)) {
        list.remove(at);
    }
}

fn finite_aabb(aabb: &rapier3d::parry::bounding_volume::Aabb) -> bool {
    aabb.mins
        .coords
        .iter()
        .chain(aabb.maxs.coords.iter())
        .all(|value| value.is_finite())
}

impl SceneBroadPhase {
    fn unpair_mover(&mut self, mover: ColliderHandle, events: &mut Vec<BroadPhasePairEvent>) {
        let Some(pairs) = self.movers.get_mut(&mover) else {
            return;
        };
        for handle in pairs.statics.drain(..) {
            events.push(BroadPhasePairEvent::DeletePair(ColliderPair::new(
                mover, handle,
            )));
            if let Some(entry) = self.statics.entries.get_mut(&handle) {
                entry.movers.remove(&mover);
            }
        }
    }

    fn unpair_static(
        &mut self,
        handle: ColliderHandle,
        movers: HashSet<ColliderHandle>,
        events: &mut Vec<BroadPhasePairEvent>,
    ) {
        let mut movers: Vec<_> = movers.into_iter().collect();
        movers.sort_unstable_by_key(|mover| handle_key(*mover));
        for mover in movers {
            events.push(BroadPhasePairEvent::DeletePair(ColliderPair::new(
                mover, handle,
            )));
            if let Some(pairs) = self.movers.get_mut(&mover) {
                sorted_remove(&mut pairs.statics, handle);
            }
        }
    }
}

impl BroadPhase for SceneBroadPhase {
    fn update(
        &mut self,
        dt: f32,
        prediction_distance: f32,
        colliders: &mut ColliderSet,
        bodies: &RigidBodySet,
        modified: &[ColliderHandle],
        removed: &[ColliderHandle],
        events: &mut Vec<BroadPhasePairEvent>,
    ) {
        if removed.is_empty() && modified.is_empty() {
            return;
        }
        self.inner_modified.clear();
        self.inner_removed.clear();
        for &handle in removed {
            if self.statics.contains(handle) {
                let movers = self.statics.remove(handle);
                self.unpair_static(handle, movers, events);
            } else {
                self.unpair_mover(handle, events);
                self.movers.remove(&handle);
                if self.mover_tree_live {
                    self.mover_tree.remove(handle);
                }
                self.inner_removed.push(handle);
            }
        }
        for &handle in modified {
            let Some(collider) = colliders.get(handle) else {
                continue;
            };
            if !collider.is_enabled() {
                if !self.statics.contains(handle) {
                    self.inner_modified.push(handle);
                }
                continue;
            }
            let anchored = collider
                .parent()
                .is_none_or(|parent| bodies.get(parent).is_some_and(RigidBody::is_fixed));
            let aabb = collider.compute_collision_aabb(prediction_distance / 2.0);
            if !finite_aabb(&aabb) {
                continue;
            }
            if anchored && !self.movers.contains_key(&handle) {
                if !self.statics.place(handle, aabb) {
                    continue;
                }
                let filed = self.statics.entries[&handle].aabb;
                self.overlapping.clear();
                if !self.movers.is_empty() {
                    if !self.mover_tree_live {
                        self.mover_tree = SettlingTree::default();
                        for (&mover, pairs) in &self.movers {
                            if let Some(fat) = pairs.fat {
                                self.mover_tree.set(mover, fat);
                            }
                        }
                        self.mover_tree_live = true;
                    }
                    self.mover_tree.intersecting(&filed, |mover| {
                        self.overlapping.push(mover);
                        true
                    });
                }
                let old = &self.statics.entries[&handle].movers;
                self.added.clear();
                self.gone.clear();
                if !self.overlapping.is_empty() || !old.is_empty() {
                    let mut next = HashSet::default();
                    next.reserve(self.overlapping.len());
                    for &mover in &self.overlapping {
                        next.insert(mover);
                        if !old.contains(&mover) {
                            self.added.push(mover);
                        }
                    }
                    for &mover in old {
                        if !next.contains(&mover) {
                            self.gone.push(mover);
                        }
                    }
                    self.added.sort_unstable_by_key(|mover| handle_key(*mover));
                    self.gone.sort_unstable_by_key(|mover| handle_key(*mover));
                    for mover in &self.gone {
                        events.push(BroadPhasePairEvent::DeletePair(ColliderPair::new(
                            *mover, handle,
                        )));
                        if let Some(pairs) = self.movers.get_mut(mover) {
                            sorted_remove(&mut pairs.statics, handle);
                        }
                    }
                    for mover in &self.added {
                        events.push(BroadPhasePairEvent::AddPair(ColliderPair::new(
                            *mover, handle,
                        )));
                        if let Some(pairs) = self.movers.get_mut(mover) {
                            sorted_insert(&mut pairs.statics, handle);
                        }
                    }
                    if let Some(entry) = self.statics.entries.get_mut(&handle) {
                        entry.movers = next;
                    }
                }
                continue;
            }
            if self.statics.contains(handle) {
                let movers = self.statics.remove(handle);
                self.unpair_static(handle, movers, events);
            }
            self.inner_modified.push(handle);
            let reach = collider
                .parent()
                .and_then(|parent| bodies.get(parent))
                .map_or(0.0, |body| {
                    let prediction = body.soft_ccd_prediction();
                    if prediction > 0.0 {
                        (body.linvel().norm() * dt).min(prediction)
                    } else {
                        0.0
                    }
                });
            let swept = aabb.loosened(reach);
            if self
                .movers
                .get(&handle)
                .and_then(|pairs| pairs.fat)
                .is_some_and(|fat| fat.contains(&swept))
            {
                continue;
            }
            let fat = swept.loosened(MOVER_MARGIN);
            self.statics.query_into(&fat, &mut self.overlapping);
            let pairs = self.movers.entry(handle).or_default();
            pairs.fat = Some(fat);
            if self.mover_tree_live {
                self.mover_tree.set(handle, fat);
            }
            sorted_difference(
                &pairs.statics,
                &self.overlapping,
                &mut self.added,
                &mut self.gone,
            );
            std::mem::swap(&mut pairs.statics, &mut self.overlapping);
            for &other in &self.gone {
                events.push(BroadPhasePairEvent::DeletePair(ColliderPair::new(
                    handle, other,
                )));
                if let Some(entry) = self.statics.entries.get_mut(&other) {
                    entry.movers.remove(&handle);
                }
            }
            for &other in &self.added {
                events.push(BroadPhasePairEvent::AddPair(ColliderPair::new(
                    handle, other,
                )));
                if let Some(entry) = self.statics.entries.get_mut(&other) {
                    entry.movers.insert(handle);
                }
            }
        }
        self.statics.tree.settle_if_crowded();
        if !self.inner_modified.is_empty() || !self.inner_removed.is_empty() {
            self.inner.update(
                dt,
                prediction_distance,
                colliders,
                bodies,
                &self.inner_modified,
                &self.inner_removed,
                events,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_static_pairs_with_movers_in_handle_order() {
        let mut bodies = RigidBodySet::new();
        let mut colliders = ColliderSet::new();
        let mut movers = Vec::new();
        for x in 0..40 {
            let body = bodies.insert(
                RigidBodyBuilder::dynamic()
                    .translation(vector![x as f32 * 3.0, 0.0, 0.0])
                    .build(),
            );
            let shape = ColliderBuilder::ball(0.5).build();
            movers.push(colliders.insert_with_parent(shape, body, &mut bodies));
        }
        let floor = colliders.insert(
            ColliderBuilder::cuboid(200.0, 0.5, 1.0)
                .translation(vector![0.0, -50.0, 0.0])
                .build(),
        );
        let mut broad = SceneBroadPhase::default();
        let mut update = |colliders: &mut ColliderSet, modified: &[_], removed: &[_]| {
            let mut events = Vec::new();
            broad.update(
                1.0 / 60.0,
                0.002,
                colliders,
                &bodies,
                modified,
                removed,
                &mut events,
            );
            events
                .into_iter()
                .filter_map(|event| match event {
                    BroadPhasePairEvent::AddPair(pair) | BroadPhasePairEvent::DeletePair(pair) => {
                        (pair.collider2 == floor).then_some(pair.collider1)
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut modified: Vec<_> = (0..40).map(|i| movers[i * 17 % 40]).collect();
        modified.push(floor);
        assert!(update(&mut colliders, &modified, &[]).is_empty());
        colliders[floor].set_translation(vector![0.0, 0.0, 0.0]);
        assert_eq!(update(&mut colliders, &[floor], &[]), movers, "met");
        colliders[floor].set_translation(vector![0.0, -50.0, 0.0]);
        assert_eq!(update(&mut colliders, &[floor], &[]), movers, "left");
        colliders[floor].set_translation(vector![0.0, 0.0, 0.0]);
        update(&mut colliders, &[floor], &[]);
        assert_eq!(update(&mut colliders, &[], &[floor]), movers, "removed");
    }

    #[test]
    fn idle_skip_matches_multi_sap() {
        let mut bodies = RigidBodySet::new();
        let mut reference = ColliderSet::new();
        let body = bodies.insert(RigidBodyBuilder::dynamic().build());
        let first = reference.insert_with_parent(
            ColliderBuilder::cuboid(2.0, 2.0, 2.0).build(),
            body,
            &mut bodies,
        );
        let body = bodies.insert(
            RigidBodyBuilder::dynamic()
                .translation(vector![1.0, 0.0, 0.0])
                .build(),
        );
        let second =
            reference.insert_with_parent(ColliderBuilder::ball(1.0).build(), body, &mut bodies);
        let mut optimized = reference.clone();
        let mut original = BroadPhaseMultiSap::new();
        let mut cached = SceneBroadPhase::default();
        for step in 0..10 {
            let (modified, removed) = match step {
                0 => (vec![first, second], vec![]),
                2 => {
                    for set in [&mut reference, &mut optimized] {
                        set[second].set_translation(vector![30.0, 0.0, 0.0]);
                    }
                    (vec![second], vec![])
                }
                4 => {
                    for set in [&mut reference, &mut optimized] {
                        set[first].set_shape(SharedShape::ball(40.0));
                    }
                    (vec![first], vec![])
                }
                6 => {
                    for set in [&mut reference, &mut optimized] {
                        set[second].set_enabled(false);
                    }
                    (vec![second], vec![second])
                }
                7 => {
                    for set in [&mut reference, &mut optimized] {
                        set[second].set_enabled(true);
                    }
                    (vec![second], vec![])
                }
                8 => (vec![], vec![second]),
                _ => (vec![], vec![]),
            };
            let mut expected = Vec::new();
            let mut actual = Vec::new();
            original.update(
                1.0 / 60.0,
                0.002,
                &mut reference,
                &bodies,
                &modified,
                &removed,
                &mut expected,
            );
            cached.update(
                1.0 / 60.0,
                0.002,
                &mut optimized,
                &bodies,
                &modified,
                &removed,
                &mut actual,
            );
            let canonical = |events: Vec<BroadPhasePairEvent>| {
                let mut events: Vec<_> = events
                    .iter()
                    .map(|event| match event {
                        BroadPhasePairEvent::AddPair(pair) => format!("add {pair:?}"),
                        BroadPhasePairEvent::DeletePair(pair) => format!("delete {pair:?}"),
                    })
                    .collect();
                events.sort();
                events
            };
            assert_eq!(canonical(actual), canonical(expected), "step {step}");
        }
    }
}

#[cfg(test)]
mod index_tests {
    use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};

    use super::*;

    #[test]
    fn large_static_bounds_match_scan() {
        let mut colliders = ColliderSet::new();
        let mut index = StaticColliderIndex::default();
        let mut handles = Vec::new();
        for x in 0..150 {
            let handle = colliders.insert(ColliderBuilder::ball(1.0).build());
            handles.push(handle);
            let center = point![x as f32 * 2000.0, 0.0, 0.0];
            index.place(
                handle,
                Aabb::from_half_extents(center, vector![600.0, 600.0, 600.0]),
            );
        }
        let check = |index: &mut StaticColliderIndex, probe: Aabb| {
            let mut expected: Vec<_> = index
                .entries
                .iter()
                .filter(|(_, entry)| entry.aabb.intersects(&probe))
                .map(|(handle, _)| *handle)
                .collect();
            expected.sort_unstable_by_key(|h| handle_key(*h));
            assert_eq!(index.query(&probe), expected);
        };
        let near = Aabb::from_half_extents(point![0.0, 0.0, 0.0], vector![10.0, 10.0, 10.0]);
        check(&mut index, near);
        assert_eq!(index.query(&near), vec![handles[0]]);
        for step in 0..100 {
            let handle = handles[step % handles.len()];
            index.place(
                handle,
                Aabb::from_half_extents(
                    point![0.0, step as f32 * 10.0, 0.0],
                    vector![20.0, 20.0, 20.0],
                ),
            );
            check(&mut index, near);
            if step % 3 == 0 {
                index.remove(handle);
                check(&mut index, near);
                index.place(handle, near);
                check(&mut index, near);
            }
        }
        let old = handles[0];
        index.remove(old);
        let mut bodies = RigidBodySet::new();
        let mut islands = IslandManager::new();
        colliders.remove(old, &mut islands, &mut bodies, false);
        let new = colliders.insert(ColliderBuilder::ball(1.0).build());
        assert_eq!(old.into_raw_parts().0, new.into_raw_parts().0);
        assert_ne!(old, new);
        index.place(new, near);
        check(&mut index, near);
        assert!(!index.query(&near).contains(&old));
        assert!(index.query(&near).contains(&new));
        let remaining: Vec<_> = index.entries.keys().copied().collect();
        for handle in remaining {
            index.remove(handle);
        }
        assert!(index.query(&near).is_empty());
        index.place(new, near);
        assert_eq!(index.query(&near), vec![new]);
    }
}

#[cfg(test)]
mod pair_tests {
    use super::*;

    #[test]
    fn packed_movers_match_scan_while_both_sides_move() {
        use rapier3d::parry::bounding_volume::BoundingVolume;
        use std::collections::HashSet;
        let mut bodies = RigidBodySet::new();
        let fixed_body = bodies.insert(RigidBodyBuilder::fixed().build());
        let moving_body = bodies.insert(RigidBodyBuilder::dynamic().build());
        let mut colliders = ColliderSet::new();
        let fixed: Vec<_> = (0..12)
            .map(|_| {
                colliders.insert_with_parent(
                    ColliderBuilder::cuboid(2.0, 2.0, 2.0),
                    fixed_body,
                    &mut bodies,
                )
            })
            .collect();
        let moving: Vec<_> = (0..67)
            .map(|_| {
                colliders.insert_with_parent(ColliderBuilder::ball(1.0), moving_body, &mut bodies)
            })
            .collect();
        let mut broad = SceneBroadPhase::default();
        let mut paired = HashSet::new();
        for step in 0..40 {
            for (i, &handle) in fixed.iter().chain(&moving).enumerate() {
                colliders[handle].set_translation(vector![
                    ((i * 17 + step * 7) % 47) as f32,
                    ((i + step) % 3) as f32,
                    ((i * 3 + step * 11) % 23) as f32
                ]);
            }
            let mut modified: Vec<_> = fixed.iter().chain(&moving).copied().collect();
            if step % 2 == 1 {
                modified.reverse();
            }
            let mut events = Vec::new();
            broad.update(
                1.0 / 240.0,
                0.002,
                &mut colliders,
                &bodies,
                &modified,
                &[],
                &mut events,
            );
            for event in events {
                let (add, pair) = match event {
                    BroadPhasePairEvent::AddPair(pair) => (true, pair),
                    BroadPhasePairEvent::DeletePair(pair) => (false, pair),
                };
                let key = if fixed.contains(&pair.collider1) && moving.contains(&pair.collider2) {
                    Some((pair.collider1, pair.collider2))
                } else if fixed.contains(&pair.collider2) && moving.contains(&pair.collider1) {
                    Some((pair.collider2, pair.collider1))
                } else {
                    None
                };
                if let Some(key) = key {
                    if add {
                        assert!(paired.insert(key));
                    } else {
                        assert!(paired.remove(&key));
                    }
                }
            }
            let mut expected = HashSet::new();
            for &a in &fixed {
                for &b in &moving {
                    if colliders[a]
                        .compute_collision_aabb(0.001)
                        .intersects(&colliders[b].compute_collision_aabb(0.001))
                    {
                        expected.insert((a, b));
                    }
                }
            }
            assert_eq!(paired, expected, "step {step}");
        }
    }

    #[test]
    fn fixed_moving_pairs_track_changes() {
        let mut bodies = RigidBodySet::new();
        let fixed = bodies.insert(RigidBodyBuilder::fixed().build());
        let moving = bodies.insert(RigidBodyBuilder::dynamic().build());
        let mut colliders = ColliderSet::new();
        let a = colliders.insert_with_parent(
            ColliderBuilder::cuboid(1000.0, 1.0, 1000.0),
            fixed,
            &mut bodies,
        );
        let b = colliders.insert_with_parent(ColliderBuilder::ball(1.0), moving, &mut bodies);
        let mut broad = SceneBroadPhase::default();
        let mut paired = false;
        for step in 0..7 {
            let (modified, removed, expected) = match step {
                0 => (vec![a, b], vec![], true),
                1 => {
                    colliders[a].set_translation(vector![0.0, -100.0, 0.0]);
                    (vec![a], vec![], false)
                }
                2 => {
                    colliders[b].set_translation(vector![0.0, -100.0, 0.0]);
                    (vec![b], vec![], true)
                }
                3 => {
                    colliders[a].set_shape(SharedShape::ball(200.0));
                    (vec![a], vec![], true)
                }
                4 => (vec![], vec![a], false),
                5 => (vec![a], vec![], true),
                _ => (vec![], vec![], true),
            };
            let mut events = Vec::new();
            broad.update(
                1.0 / 240.0,
                0.002,
                &mut colliders,
                &bodies,
                &modified,
                &removed,
                &mut events,
            );
            for event in events {
                match event {
                    BroadPhasePairEvent::AddPair(pair) => {
                        assert!(pair == ColliderPair::new(a, b) || pair == ColliderPair::new(b, a));
                        assert!(!paired, "duplicate pair at step {step}");
                        paired = true;
                    }
                    BroadPhasePairEvent::DeletePair(_) => {
                        assert!(paired, "unknown pair removed at step {step}");
                        paired = false;
                    }
                }
            }
            assert_eq!(paired, expected, "step {step}");
        }
    }

    #[test]
    fn drifting_movers_keep_every_touching_pair() {
        use rapier3d::parry::bounding_volume::BoundingVolume;
        use std::collections::HashSet;
        let mut bodies = RigidBodySet::new();
        let fixed_body = bodies.insert(RigidBodyBuilder::fixed().build());
        let moving_body = bodies.insert(RigidBodyBuilder::dynamic().build());
        let mut colliders = ColliderSet::new();
        let fixed: Vec<_> = (0..20)
            .map(|index| {
                colliders.insert_with_parent(
                    ColliderBuilder::cuboid(0.5, 0.5, 0.5).translation(vector![
                        index as f32 * 1.5,
                        0.0,
                        0.0
                    ]),
                    fixed_body,
                    &mut bodies,
                )
            })
            .collect();
        let mover =
            colliders.insert_with_parent(ColliderBuilder::ball(0.4), moving_body, &mut bodies);
        let mut broad = SceneBroadPhase::default();
        let mut paired = HashSet::new();
        let mut queries = 0;
        for step in 0..600 {
            let x = step as f32 * 0.05;
            colliders[mover].set_translation(vector![x, (step as f32 * 0.1).sin() * 0.3, 0.0]);
            let mut modified = vec![mover];
            if step == 0 {
                modified.extend(&fixed);
            }
            let before = broad.movers.get(&mover).and_then(|pairs| pairs.fat);
            let mut events = Vec::new();
            broad.update(
                1.0 / 240.0,
                0.002,
                &mut colliders,
                &bodies,
                &modified,
                &[],
                &mut events,
            );
            if broad.movers.get(&mover).and_then(|pairs| pairs.fat) != before {
                queries += 1;
            }
            for event in events {
                match event {
                    BroadPhasePairEvent::AddPair(pair) => assert!(paired.insert(pair.collider2)),
                    BroadPhasePairEvent::DeletePair(pair) => {
                        assert!(paired.remove(&pair.collider2))
                    }
                }
            }
            let tight = colliders[mover].compute_collision_aabb(0.001);
            let reach = tight.loosened(MOVER_MARGIN * 2.0 + 0.01);
            for &other in &fixed {
                let bounds = colliders[other].compute_collision_aabb(0.001);
                if bounds.intersects(&tight) {
                    assert!(paired.contains(&other), "touching pair missing at {step}");
                }
                if paired.contains(&other) {
                    assert!(
                        bounds.intersects(&reach),
                        "pair beyond the margin at {step}"
                    );
                }
            }
        }
        assert!(queries < 300, "{queries} lookups for 600 small moves");
    }

    #[test]
    fn drifting_statics_keep_every_touching_pair() {
        use rapier3d::parry::bounding_volume::BoundingVolume;
        use std::collections::HashSet;
        let mut bodies = RigidBodySet::new();
        let fixed_body = bodies.insert(RigidBodyBuilder::fixed().build());
        let moving_body = bodies.insert(RigidBodyBuilder::dynamic().build());
        let mut colliders = ColliderSet::new();
        let fixed: Vec<_> = (0..10)
            .map(|_| {
                colliders.insert_with_parent(
                    ColliderBuilder::cuboid(0.5, 0.5, 0.5),
                    fixed_body,
                    &mut bodies,
                )
            })
            .collect();
        let mover =
            colliders.insert_with_parent(ColliderBuilder::ball(0.4), moving_body, &mut bodies);
        let mut broad = SceneBroadPhase::default();
        let mut paired = HashSet::new();
        for step in 0..500 {
            for (index, &handle) in fixed.iter().enumerate() {
                let x = (step as f32 * 0.03 + index as f32 * 2.0) % 20.0 - 10.0;
                colliders[handle].set_translation(vector![x, (index as f32 * 0.7).sin(), 0.0]);
            }
            let mut modified = fixed.clone();
            if step == 0 {
                modified.push(mover);
            }
            let mut events = Vec::new();
            broad.update(
                1.0 / 240.0,
                0.002,
                &mut colliders,
                &bodies,
                &modified,
                &[],
                &mut events,
            );
            for event in events {
                match event {
                    BroadPhasePairEvent::AddPair(pair) => assert!(paired.insert(pair.collider2)),
                    BroadPhasePairEvent::DeletePair(pair) => {
                        assert!(paired.remove(&pair.collider2))
                    }
                }
            }
            let tight = colliders[mover].compute_collision_aabb(0.001);
            for &other in &fixed {
                let bounds = colliders[other].compute_collision_aabb(0.001);
                if bounds.intersects(&tight) {
                    assert!(paired.contains(&other), "touching pair missing at {step}");
                }
                if paired.contains(&other) {
                    let reach = tight.loosened(MOVER_MARGIN * 4.0 + 0.01);
                    assert!(
                        bounds.intersects(&reach),
                        "pair beyond the margins at {step}"
                    );
                }
            }
        }
    }
}
