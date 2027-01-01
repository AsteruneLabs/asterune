use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use parry3d::bounding_volume::Aabb as QueryAabb;
use parry3d::query::Ray;

use crate::instance::InstanceId;
use crate::phase;
use crate::physics::PhysicsScene;
use crate::world::collision::Aabb;
use crate::world::model::World;
use crate::world::model::parallel::{read, write};
use crate::world::settling_tree::{SettlingTree, walk_along_ray};

const FREE: InstanceId = InstanceId::MAX;

#[derive(Default)]
pub(crate) struct QueryIndex {
    revision: Option<(u64, u64)>,
    log_revision: u64,
    ids: Vec<InstanceId>,
    slots: HashMap<InstanceId, u32, crate::instance::BuildIdHasher>,
    free: Vec<u32>,
    seen: Vec<u32>,
    sweep: u32,
    tree: SettlingTree<u32>,
    unqueried: SettlingTree<u32>,
    unbounded: Vec<InstanceId>,
}

fn query_bounds(bounds: &Aabb) -> QueryAabb {
    QueryAabb::new(bounds.min.to_array().into(), bounds.max.to_array().into())
}

impl QueryIndex {
    fn trees(&self, everything: bool) -> impl Iterator<Item = &SettlingTree<u32>> {
        std::iter::once(&self.tree).chain(everything.then_some(&self.unqueried))
    }

    fn every_part(&self) -> Vec<InstanceId> {
        let mut ids: Vec<InstanceId> = self.ids.iter().copied().filter(|id| *id != FREE).collect();
        ids.sort_unstable();
        ids
    }

    pub(super) fn candidates_in(&self, bounds: &Aabb, everything: bool) -> Vec<InstanceId> {
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return self.every_part();
        }
        let mut out = self.unbounded.clone();
        for tree in self.trees(everything) {
            tree.intersecting(&query_bounds(bounds), |slot| {
                out.push(self.ids[slot as usize]);
                true
            });
        }
        out.sort_unstable();
        out
    }

    pub(super) fn visit_in(
        &self,
        bounds: &Aabb,
        everything: bool,
        mut visit: impl FnMut(InstanceId),
    ) {
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            self.ids
                .iter()
                .copied()
                .filter(|id| *id != FREE)
                .for_each(visit);
            return;
        }
        for id in &self.unbounded {
            visit(*id);
        }
        let query = query_bounds(bounds);
        for tree in self.trees(everything) {
            tree.intersecting(&query, |slot| {
                visit(self.ids[slot as usize]);
                true
            });
        }
    }

    pub(super) fn walk_along(
        &self,
        origin: Vec3,
        delta: Vec3,
        everything: bool,
        mut visit: impl FnMut(InstanceId, f32) -> f32,
    ) {
        if !origin.is_finite() || !(origin + delta).is_finite() {
            for id in self.every_part() {
                visit(id, 0.0);
            }
            return;
        }
        let mut bound = 1.0f32;
        for id in &self.unbounded {
            bound = visit(*id, 0.0).min(bound);
        }
        let ray = Ray::new(origin.to_array().into(), delta.to_array().into());
        let trees: &[&SettlingTree<u32>] = if everything {
            &[&self.tree, &self.unqueried]
        } else {
            &[&self.tree]
        };
        walk_along_ray(trees, &ray, bound, |slot, entry| {
            visit(self.ids[slot as usize], entry)
        });
    }

    fn slot_for(&mut self, id: InstanceId) -> u32 {
        if let Some(&slot) = self.slots.get(&id) {
            return slot;
        }
        let slot = self.free.pop().unwrap_or_else(|| {
            self.ids.push(FREE);
            self.seen.push(0);
            (self.ids.len() - 1) as u32
        });
        self.ids[slot as usize] = id;
        self.slots.insert(id, slot);
        slot
    }

    fn release(&mut self, slot: u32) {
        let id = self.ids[slot as usize];
        self.slots.remove(&id);
        self.tree.remove(slot);
        self.unqueried.remove(slot);
        if !self.unbounded.is_empty() {
            self.unbounded.retain(|other| *other != id);
        }
        self.ids[slot as usize] = FREE;
        self.free.push(slot);
    }

    fn reconcile(&mut self, ids: &Arc<Vec<InstanceId>>, visit: &mut Vec<u32>) {
        self.sweep = self.sweep.wrapping_add(1);
        if self.sweep == 0 {
            self.seen.iter_mut().for_each(|seen| *seen = u32::MAX);
            self.sweep = 1;
        }
        for &id in ids.iter() {
            let known = self.slots.contains_key(&id);
            let slot = self.slot_for(id);
            if !known {
                visit.push(slot);
            }
            self.seen[slot as usize] = self.sweep;
        }
        for slot in 0..self.ids.len() as u32 {
            if self.ids[slot as usize] != FREE && self.seen[slot as usize] != self.sweep {
                self.release(slot);
            }
        }
    }

    fn refresh(&mut self, scene: &PhysicsScene) {
        let mut slots: Vec<u32> = Vec::new();
        let everything = self.revision.is_none();
        let changed = scene
            .colliders_changed_since(self.log_revision)
            .filter(|_| !everything);
        match changed {
            Some(changed) => {
                for id in changed {
                    if scene.collider(id).is_some() || self.slots.contains_key(&id) {
                        slots.push(self.slot_for(id));
                    }
                }
            }
            None => {
                let mut ids: Vec<InstanceId> = scene.colliders().map(|desc| desc.id).collect();
                ids.sort_unstable();
                self.reconcile(&Arc::new(ids), &mut slots);
                slots.clear();
                slots.extend(
                    (0..self.ids.len() as u32).filter(|slot| self.ids[*slot as usize] != FREE),
                );
            }
        }
        slots.sort_unstable();
        slots.dedup();
        self.log_revision = scene.revision();
        for slot in slots {
            let id = self.ids[slot as usize];
            let Some(desc) = scene.collider(id) else {
                self.release(slot);
                continue;
            };
            let bounds = desc.bounds;
            let unbounded = !bounds.min.is_finite() || !bounds.max.is_finite();
            if unbounded {
                if !self.unbounded.contains(&id) {
                    self.unbounded.push(id);
                }
            } else if !self.unbounded.is_empty() {
                self.unbounded.retain(|other| *other != id);
            }
            let (filed, other) = if desc.can_query {
                (&mut self.tree, &mut self.unqueried)
            } else {
                (&mut self.unqueried, &mut self.tree)
            };
            other.remove(slot);
            if unbounded {
                filed.remove(slot);
            } else {
                filed.set(slot, query_bounds(&bounds));
            }
        }
        self.tree.settle_if_crowded();
        self.unqueried.settle_if_crowded();
    }
}

impl QueryIndex {
    pub(crate) fn for_each_in(&self, bounds: &Aabb, mut visit: impl FnMut(InstanceId)) {
        for &id in &self.unbounded {
            visit(id);
        }
        self.tree.intersecting(&query_bounds(bounds), |slot| {
            visit(self.ids[slot as usize]);
            true
        });
    }
}

impl World {
    pub(crate) fn query_index(&self) -> std::sync::RwLockReadGuard<'_, QueryIndex> {
        let scene = self.physics_scene();
        let key = (scene.revision(), 0);
        {
            let index = read(&self.query_index);
            if index.revision == Some(key) {
                return index;
            }
        }
        phase::note_cache_rebuild("the query index");
        {
            let mut index = write(&self.query_index);
            if index.revision != Some(key) {
                index.refresh(&scene);
                index.revision = Some(key);
            }
        }
        read(&self.query_index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::WorldQueryFilter;

    #[test]
    fn ray_visits_intersected_bounds() {
        let mut world = World::new();
        for x in 0..100 {
            let _id = world.spawn(
                crate::world_api::Object::block()
                    .anchored()
                    .size(Vec3::splat(1000.0))
                    .at(Vec3::new(x as f32 * 2000.0, 0.0, 0.0)),
            );
        }
        let index = world.query_index();
        let mut visited = 0;
        index.walk_along(
            Vec3::new(0.0, 1e6, 0.0),
            Vec3::new(0.0, -2e6, 0.0),
            true,
            |_, _| {
                visited += 1;
                1.0
            },
        );
        assert_eq!(visited, 1);
        assert_eq!(
            index
                .candidates_in(&Aabb::from_center_size(Vec3::ZERO, Vec3::splat(10.0)), true)
                .len(),
            1
        );
    }

    #[test]
    fn can_query_false_excluded_by_default() {
        let mut world = World::new();
        let id = world.spawn(
            crate::world_api::Object::block()
                .anchored()
                .can_query(false)
                .at(Vec3::ZERO),
        );
        let probe = Aabb::from_center_size(Vec3::ZERO, Vec3::splat(10.0));
        let found =
            |world: &World, everything| world.query_index().candidates_in(&probe, everything);
        assert!(found(&world, false).is_empty());
        assert_eq!(found(&world, true), vec![id]);
        world
            .object_mut(id)
            .unwrap()
            .collider
            .as_mut()
            .unwrap()
            .can_query = true;
        assert_eq!(found(&world, false), vec![id]);
        assert_eq!(found(&world, true), vec![id], "in one tree, not both");
        world
            .object_mut(id)
            .unwrap()
            .collider
            .as_mut()
            .unwrap()
            .can_query = false;
        {
            let mut at = world.world_pose(id).unwrap();
            at.position.x = 3.0;
            world.set_object_world_frame(id, "Transform", at).unwrap();
        }
        assert!(found(&world, false).is_empty());
        assert_eq!(found(&world, true), vec![id]);
    }

    #[test]
    fn query_index_tracks_moves_resizes_and_lifetime() {
        let mut world = World::new();
        let id = world.spawn(
            crate::world_api::Object::block()
                .anchored()
                .size(Vec3::splat(2.0))
                .at(Vec3::ZERO),
        );
        let ray = |world: &World| {
            world
                .raycast(
                    Vec3::new(0.0, 10.0, 0.0),
                    Vec3::new(0.0, -20.0, 0.0),
                    &WorldQueryFilter::default(),
                )
                .map(|h| h.instance)
        };
        assert_eq!(ray(&world), Some(id));
        {
            let mut at = world.world_pose(id).unwrap();
            at.position.x = 100.0;
            world.set_object_world_frame(id, "Transform", at).unwrap();
        }
        assert_eq!(ray(&world), None);
        world
            .object_mut(id)
            .unwrap()
            .geometry
            .as_mut()
            .unwrap()
            .size
            .x = 220.0;
        assert_eq!(ray(&world), Some(id));
        world
            .object_mut(id)
            .unwrap()
            .renderable
            .as_mut()
            .unwrap()
            .transparency = 0.5;
        assert_eq!(ray(&world), Some(id));
        world
            .object_mut(id)
            .unwrap()
            .collider
            .as_mut()
            .unwrap()
            .enabled = false;
        assert_eq!(ray(&world), None);
        world
            .object_mut(id)
            .unwrap()
            .collider
            .as_mut()
            .unwrap()
            .enabled = true;
        assert_eq!(ray(&world), Some(id));
        let world_root = world.world_root_id();
        world.try_set_instance_parent(id, None).unwrap();
        assert_eq!(ray(&world), None);
        world.try_set_instance_parent(id, Some(world_root)).unwrap();
        let _ = world.add_builtin(
            id,
            crate::instance::object::BuiltinComponent::default_of(
                crate::instance::object::ComponentKind::RigidBody,
            ),
        );
        assert_eq!(ray(&world), Some(id));
        let _other = world.spawn(crate::world_api::Object::block().at(Vec3::splat(1000.0)));
        assert_eq!(ray(&world), Some(id));
    }
}
