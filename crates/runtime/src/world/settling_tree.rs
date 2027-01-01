use std::cmp::Ordering;
use std::collections::BinaryHeap;

use parry3d::bounding_volume::{Aabb, SimdAabb};
use parry3d::math::{SIMD_WIDTH, SimdReal};
use parry3d::partitioning::{IndexedData, Qbvh};
use parry3d::query::visitors::BoundingVolumeIntersectionsVisitor;
#[cfg(test)]
use parry3d::query::visitors::RayIntersectionsVisitor;
use parry3d::query::{Ray, SimdRay};
use parry3d::simba::simd::{SimdBool as _, SimdValue};

const MIN_LOOSE: usize = 128;
const LOOSE_FRACTION: usize = 16;
const MAX_RESTLESS: usize = 1024;
const RESTLESS_REVIEW: u32 = 120;

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Absent,
    Tree,
    Loose(u32),
}

#[derive(Clone, Copy)]
struct Leaf {
    aabb: Aabb,
    place: Place,
    moved_epoch: u32,
    streak: u8,
    kept: bool,
}

impl Leaf {
    fn absent() -> Self {
        Self {
            aabb: Aabb::new_invalid(),
            place: Place::Absent,
            moved_epoch: 0,
            streak: 0,
            kept: false,
        }
    }
}

pub struct SettlingTree<K: IndexedData> {
    tree: Qbvh<K>,
    leaves: Vec<Leaf>,
    keys: Vec<Option<K>>,
    loose: Vec<K>,
    packed: Vec<SimdAabb>,
    len: usize,
    blanked: usize,
    epoch: u32,
    restless: usize,
    checks: u32,
}

impl<K: IndexedData> Default for SettlingTree<K> {
    fn default() -> Self {
        Self {
            tree: Qbvh::new(),
            leaves: Vec::new(),
            keys: Vec::new(),
            loose: Vec::new(),
            packed: Vec::new(),
            len: 0,
            blanked: 0,
            epoch: 1,
            restless: 0,
            checks: 0,
        }
    }
}

impl<K: IndexedData> SettlingTree<K> {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn set(&mut self, key: K, aabb: Aabb) {
        let index = key.index();
        if index >= self.leaves.len() {
            self.leaves.resize(index + 1, Leaf::absent());
            self.keys.resize(index + 1, None);
        }
        let epoch = self.epoch;
        let leaf = &mut self.leaves[index];
        match leaf.place {
            Place::Tree | Place::Loose(_) if leaf.aabb == aabb => return,
            _ => {}
        }
        if leaf.moved_epoch != epoch {
            leaf.streak = if leaf.moved_epoch.wrapping_add(1) == epoch {
                leaf.streak.saturating_add(1)
            } else {
                1
            };
            leaf.moved_epoch = epoch;
        }
        match leaf.place {
            Place::Tree => {
                self.tree.remove(key);
                self.blanked += 1;
                leaf.place = Place::Loose(self.loose.len() as u32);
                self.loose.push(key);
            }
            Place::Loose(_) => {}
            Place::Absent => {
                self.len += 1;
                leaf.place = Place::Loose(self.loose.len() as u32);
                self.loose.push(key);
            }
        }
        leaf.aabb = aabb;
        let Place::Loose(at) = leaf.place else {
            unreachable!("a changed leaf is loose")
        };
        self.keys[index] = Some(key);
        self.pack(at as usize, aabb);
    }

    fn pack(&mut self, at: usize, aabb: Aabb) {
        let chunk = at / SIMD_WIDTH;
        if chunk == self.packed.len() {
            self.packed.push(SimdAabb::new_invalid());
        }
        self.packed[chunk].replace(at % SIMD_WIDTH, aabb);
    }

    pub fn remove(&mut self, key: K) -> bool {
        let Some(leaf) = self.leaves.get_mut(key.index()) else {
            return false;
        };
        match leaf.place {
            Place::Absent => return false,
            Place::Tree => {
                self.tree.remove(key);
                self.blanked += 1;
            }
            Place::Loose(at) => {
                self.loose.swap_remove(at as usize);
                if let Some(&moved) = self.loose.get(at as usize) {
                    self.leaves[moved.index()].place = Place::Loose(at);
                    self.pack(at as usize, self.leaves[moved.index()].aabb);
                }
                let end = self.loose.len();
                if end.is_multiple_of(SIMD_WIDTH) {
                    self.packed.truncate(end / SIMD_WIDTH);
                } else {
                    self.packed[end / SIMD_WIDTH].replace(end % SIMD_WIDTH, Aabb::new_invalid());
                }
            }
        }
        let leaf = &mut self.leaves[key.index()];
        if leaf.kept {
            leaf.kept = false;
            self.restless -= 1;
        }
        leaf.place = Place::Absent;
        self.keys[key.index()] = None;
        self.len -= 1;
        true
    }

    pub fn settle_if_crowded(&mut self) {
        let limit = MIN_LOOSE.max(self.len / LOOSE_FRACTION);
        self.checks = self.checks.saturating_add(1);
        let fresh = self.loose.len().saturating_sub(self.restless);
        if fresh > limit
            || self.blanked > limit
            || (self.restless > 0 && self.checks >= RESTLESS_REVIEW)
        {
            self.settle_with(true);
        }
    }

    pub fn settle(&mut self) {
        self.settle_with(false);
    }

    fn settle_with(&mut self, keep_restless: bool) {
        if self.loose.is_empty() && self.blanked == 0 {
            return;
        }
        let epoch = self.epoch;
        if keep_restless
            && self.blanked == 0
            && self.loose.len() <= MAX_RESTLESS
            && self.loose.iter().all(|key| {
                let leaf = &self.leaves[key.index()];
                leaf.moved_epoch == epoch && leaf.streak >= 2
            })
        {
            for key in &self.loose {
                self.leaves[key.index()].kept = true;
            }
            self.restless = self.loose.len();
            self.checks = 0;
            self.epoch = self.epoch.wrapping_add(1).max(1);
            return;
        }
        let mut kept = std::mem::take(&mut self.loose);
        kept.retain(|key| {
            let leaf = &mut self.leaves[key.index()];
            leaf.kept = keep_restless && leaf.moved_epoch == epoch && leaf.streak >= 2;
            if !leaf.kept {
                leaf.place = Place::Tree;
            }
            leaf.kept
        });
        if kept.len() > MAX_RESTLESS {
            for key in kept.drain(MAX_RESTLESS..) {
                let leaf = &mut self.leaves[key.index()];
                leaf.kept = false;
                leaf.place = Place::Tree;
            }
        }
        self.tree = Qbvh::new();
        let filed: Vec<(K, Aabb)> = self
            .keys
            .iter()
            .zip(&self.leaves)
            .filter(|(_, leaf)| leaf.place == Place::Tree)
            .filter_map(|(key, leaf)| Some((key.as_ref().copied()?, leaf.aabb)))
            .collect();
        self.tree.clear_and_rebuild(filed.into_iter(), 0.0);
        self.packed.clear();
        for (at, key) in kept.iter().enumerate() {
            let leaf = &mut self.leaves[key.index()];
            leaf.place = Place::Loose(at as u32);
            let aabb = leaf.aabb;
            self.pack(at, aabb);
        }
        self.restless = kept.len();
        self.loose = kept;
        self.blanked = 0;
        self.checks = 0;
        self.epoch = self.epoch.wrapping_add(1).max(1);
    }

    pub fn intersecting(&self, aabb: &Aabb, mut visit: impl FnMut(K) -> bool) {
        let mut carry_on = true;
        let mut visitor = BoundingVolumeIntersectionsVisitor::new(aabb, |key: &K| {
            carry_on = visit(*key);
            carry_on
        });
        self.tree.traverse_depth_first(&mut visitor);
        if !carry_on {
            return;
        }
        let probe = SimdAabb::splat(*aabb);
        for (chunk, packed) in self.loose.chunks(SIMD_WIDTH).zip(&self.packed) {
            let hits = packed.intersects(&probe).bitmask();
            for (lane, key) in chunk.iter().enumerate() {
                if hits & (1 << lane) != 0 && !visit(*key) {
                    return;
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn along_ray(&self, ray: &Ray, max_toi: f32, mut visit: impl FnMut(K)) {
        let mut collect = |key: &K| {
            visit(*key);
            true
        };
        self.tree
            .traverse_depth_first(&mut RayIntersectionsVisitor::new(
                ray,
                max_toi,
                &mut collect,
            ));
        let simd_ray = SimdRay::splat(*ray);
        let max_toi = SimdReal::splat(max_toi);
        for (chunk, packed) in self.loose.chunks(SIMD_WIDTH).zip(&self.packed) {
            let hits = packed.cast_local_ray(&simd_ray, max_toi).0.bitmask();
            for (lane, key) in chunk.iter().enumerate() {
                if hits & (1 << lane) != 0 {
                    visit(*key);
                }
            }
        }
    }
}

struct Stop<K> {
    entry: f32,
    what: Next<K>,
}

enum Next<K> {
    Node { tree: usize, node: u32 },
    Leaf(K),
}

impl<K> PartialEq for Stop<K> {
    fn eq(&self, other: &Self) -> bool {
        self.entry.total_cmp(&other.entry) == Ordering::Equal
    }
}

impl<K> Eq for Stop<K> {}

impl<K> PartialOrd for Stop<K> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<K> Ord for Stop<K> {
    fn cmp(&self, other: &Self) -> Ordering {
        other.entry.total_cmp(&self.entry)
    }
}

pub(crate) fn walk_along_ray(
    trees: &[&SettlingTree<u32>],
    ray: &Ray,
    max_toi: f32,
    visit: impl FnMut(u32, f32) -> f32,
) {
    thread_local! {
        static QUEUE: std::cell::Cell<Vec<Stop<u32>>> = const { std::cell::Cell::new(Vec::new()) };
    }
    let mut queue = BinaryHeap::from(QUEUE.take());
    walk_with(trees, ray, max_toi, visit, &mut queue);
    let mut spare = queue.into_vec();
    spare.clear();
    QUEUE.set(spare);
}

fn walk_with<K: IndexedData>(
    trees: &[&SettlingTree<K>],
    ray: &Ray,
    max_toi: f32,
    mut visit: impl FnMut(K, f32) -> f32,
    queue: &mut BinaryHeap<Stop<K>>,
) {
    let simd_ray = SimdRay::splat(*ray);
    let simd_max = SimdReal::splat(max_toi);
    for (index, tree) in trees.iter().enumerate() {
        if !tree.tree.raw_nodes().is_empty() {
            queue.push(Stop {
                entry: 0.0,
                what: Next::Node {
                    tree: index,
                    node: 0,
                },
            });
        }
        for (chunk, packed) in tree.loose.chunks(SIMD_WIDTH).zip(&tree.packed) {
            let (hits, entries) = packed.cast_local_ray(&simd_ray, simd_max);
            let hits = hits.bitmask();
            for (lane, key) in chunk.iter().enumerate() {
                if hits & (1 << lane) != 0 {
                    queue.push(Stop {
                        entry: entries.extract(lane),
                        what: Next::Leaf(*key),
                    });
                }
            }
        }
    }
    let mut bound = max_toi;
    while let Some(stop) = queue.pop() {
        if stop.entry > bound {
            break;
        }
        match stop.what {
            Next::Leaf(key) => bound = visit(key, stop.entry).min(bound),
            Next::Node { tree, node } => {
                let qbvh = &trees[tree].tree;
                let nodes = qbvh.raw_nodes();
                let node = &nodes[node as usize];
                let (hits, entries) = node.simd_aabb.cast_local_ray(&simd_ray, simd_max);
                let hits = hits.bitmask();
                for lane in 0..SIMD_WIDTH {
                    if hits & (1 << lane) == 0 {
                        continue;
                    }
                    let entry = entries.extract(lane);
                    if entry > bound {
                        continue;
                    }
                    let child = node.children[lane] as usize;
                    let what = if node.is_leaf() {
                        match qbvh.raw_proxies().get(child) {
                            Some(proxy) => Next::Leaf(proxy.data),
                            None => continue,
                        }
                    } else if child < nodes.len() {
                        Next::Node {
                            tree,
                            node: child as u32,
                        }
                    } else {
                        continue;
                    };
                    queue.push(Stop { entry, what });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use parry3d::bounding_volume::BoundingVolume;
    use parry3d::math::{Point, Vector};

    use super::*;

    fn cube(at: f32, half: f32) -> Aabb {
        Aabb::new(
            Point::new(at - half, -half, -half),
            Point::new(at + half, half, half),
        )
    }

    fn found(tree: &SettlingTree<usize>, aabb: &Aabb) -> Vec<usize> {
        let mut out = Vec::new();
        tree.intersecting(aabb, |key| {
            out.push(key);
            true
        });
        out.sort_unstable();
        out
    }

    fn brute(bounds: &[Option<Aabb>], aabb: &Aabb) -> Vec<usize> {
        bounds
            .iter()
            .enumerate()
            .filter(|(_, b)| b.is_some_and(|b| b.intersects(aabb)))
            .map(|(i, _)| i)
            .collect()
    }

    #[test]
    fn settling_tree_matches_scan() {
        let mut tree = SettlingTree::<usize>::default();
        let mut bounds: Vec<Option<Aabb>> = vec![None; 600];
        let mut seed = 0x2545f491u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for step in 0..20_000 {
            let key = (next() % 600) as usize;
            if next() % 5 == 0 {
                assert_eq!(tree.remove(key), bounds[key].is_some());
                bounds[key] = None;
            } else {
                let aabb = cube((next() % 4000) as f32 - 2000.0, 1.0 + (next() % 300) as f32);
                tree.set(key, aabb);
                bounds[key] = Some(aabb);
            }
            assert_eq!(tree.len(), bounds.iter().flatten().count());
            if step % 13 == 0 {
                tree.settle_if_crowded();
            }
            if step % 97 == 0 {
                let probe = cube((next() % 4000) as f32 - 2000.0, (next() % 200) as f32);
                assert_eq!(found(&tree, &probe), brute(&bounds, &probe), "step {step}");
                let ray = Ray::new(
                    Point::new(-3000.0, (next() % 200) as f32, 0.0),
                    Vector::new(1.0, 0.0, 0.0),
                );
                let mut hit = Vec::new();
                tree.along_ray(&ray, 6000.0, |key| hit.push(key));
                hit.sort_unstable();
                let expected: Vec<usize> = bounds
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        b.is_some_and(|b| {
                            SimdAabb::splat(b)
                                .cast_local_ray(&SimdRay::splat(ray), SimdReal::splat(6000.0))
                                .0
                                .extract(0)
                        })
                    })
                    .map(|(i, _)| i)
                    .collect();
                assert_eq!(hit, expected, "step {step}");
                let mut walked = Vec::new();
                walk_with(
                    &[&tree],
                    &ray,
                    6000.0,
                    |key, entry| {
                        walked.push((entry, key));
                        6000.0
                    },
                    &mut BinaryHeap::new(),
                );
                assert!(walked.is_sorted_by(|a, b| a.0 <= b.0), "step {step}");
                let mut walked: Vec<usize> = walked.into_iter().map(|(_, key)| key).collect();
                walked.sort_unstable();
                assert_eq!(walked, expected, "step {step}");
                let mut near = Vec::new();
                walk_with(
                    &[&tree],
                    &ray,
                    6000.0,
                    |key, entry| {
                        near.push((entry, key));
                        3000.0
                    },
                    &mut BinaryHeap::new(),
                );
                assert!(
                    near.iter().all(|(entry, _)| *entry <= 3000.0),
                    "step {step}"
                );
                assert_eq!(
                    near.len(),
                    expected
                        .iter()
                        .filter(|key| {
                            bounds[**key].is_some_and(|b| {
                                SimdAabb::splat(b)
                                    .cast_local_ray(&SimdRay::splat(ray), SimdReal::splat(6000.0))
                                    .1
                                    .extract(0)
                                    <= 3000.0
                            })
                        })
                        .count(),
                    "step {step}"
                );
            }
        }
    }

    #[test]
    fn moving_leaves_settle_after_motion_stops() {
        let mut tree = SettlingTree::<usize>::default();
        let mut bounds: Vec<Option<Aabb>> = vec![None; 2000];
        for (key, slot) in bounds.iter_mut().enumerate() {
            let aabb = cube(key as f32 * 3.0, 1.0);
            tree.set(key, aabb);
            *slot = Some(aabb);
        }
        tree.settle();
        for frame in 0..10 {
            for key in 0..300 {
                let aabb = cube(key as f32 * 3.0 + frame as f32 * 0.1, 1.0);
                tree.set(key, aabb);
                bounds[key] = Some(aabb);
            }
            tree.settle_if_crowded();
            let probe = cube(450.0, 400.0);
            assert_eq!(
                found(&tree, &probe),
                brute(&bounds, &probe),
                "frame {frame}"
            );
        }
        assert_eq!(tree.restless, 300);
        assert_eq!(tree.loose.len(), 300);
        for _ in 0..RESTLESS_REVIEW * 2 {
            tree.settle_if_crowded();
        }
        assert_eq!(tree.restless, 0);
        assert!(tree.loose.is_empty());
        let probe = cube(450.0, 400.0);
        assert_eq!(found(&tree, &probe), brute(&bounds, &probe));
        for frame in 0..4 {
            for key in 0..200 {
                tree.set(key, cube(key as f32 * 3.0 - frame as f32, 1.0));
            }
            tree.settle_if_crowded();
        }
        assert_eq!(tree.restless, 200);
        for key in 0..200 {
            assert!(tree.remove(key));
        }
        assert_eq!(tree.restless, 0);
    }

    #[test]
    fn repeated_settles_keep_memory_constant() {
        let mut tree = SettlingTree::<usize>::default();
        let mut churn = |rounds: usize| {
            for round in 0..rounds {
                for key in 0..500 {
                    tree.set(key, cube(key as f32 * 3.0 + (round % 2) as f32, 1.0));
                }
                tree.settle();
            }
            tree.tree.heap_memory_size()
        };
        let settled = churn(8);
        assert_eq!(churn(200), settled);
    }
}
