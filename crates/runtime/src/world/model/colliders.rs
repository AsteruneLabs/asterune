use std::collections::HashMap;

use crate::instance::InstanceId;
use crate::phase;
use crate::physics::{ColliderDesc, PhysicsScene};
use crate::world::collision::{Aabb, PrimitiveCollider};
use crate::world::model::World;
use crate::world::model::parallel::{read, write};

pub(crate) struct ColliderCache {
    revision: Option<(u64, u64)>,
    colliders: std::sync::Arc<Vec<PrimitiveCollider>>,
    slots: HashMap<InstanceId, usize, crate::instance::BuildIdHasher>,
    log_revision: u64,
    version: u64,
    rebuilt: u64,
    changes: Vec<(u64, usize)>,
    changes_floor: u64,
    written_scratch: Vec<InstanceId>,
    changed_scratch: Vec<(usize, PrimitiveCollider)>,
}

impl Default for ColliderCache {
    fn default() -> Self {
        Self {
            revision: None,
            colliders: std::sync::Arc::new(Vec::new()),
            slots: HashMap::default(),
            log_revision: 0,
            version: 0,
            rebuilt: 0,
            changes: Vec::new(),
            changes_floor: 0,
            written_scratch: Vec::new(),
            changed_scratch: Vec::new(),
        }
    }
}

pub(crate) const COLLIDER_CHANGE_LIMIT: usize = 4096;

impl World {
    pub fn colliders(&self) -> Vec<(Aabb, Option<u64>)> {
        let scene = self.physics_scene();
        scene
            .colliders()
            .filter(|collider| collider.solid)
            .map(|collider| (collider.bounds, Some(collider.id)))
            .collect()
    }

    pub fn primitive_colliders(&self) -> std::sync::Arc<Vec<PrimitiveCollider>> {
        let scene = self.physics_scene();
        let key = (scene.binding_revision(), scene.revision());
        {
            let cache = read(&self.primitive_colliders);
            if cache.revision == Some(key) {
                return std::sync::Arc::clone(&cache.colliders);
            }
        }
        phase::note_cache_rebuild("the collider array");
        {
            let mut cache = write(&self.primitive_colliders);
            let same_shape = cache
                .revision
                .is_some_and(|(topology, _)| topology == key.0);
            if same_shape && let Some(written) = scene.colliders_changed_since(cache.log_revision) {
                let ColliderCache {
                    colliders,
                    slots,
                    version,
                    changes,
                    changes_floor,
                    written_scratch,
                    changed_scratch,
                    ..
                } = &mut *cache;
                written_scratch.clear();
                written_scratch.extend(written);
                changed_scratch.clear();
                let mut consistent = true;
                for &id in written_scratch.iter() {
                    let desc = scene
                        .collider(id)
                        .filter(|desc| Self::is_scene_collider(&scene, desc));
                    match (desc, slots.get(&id)) {
                        (Some(desc), Some(&slot)) => {
                            let collider = desc.primitive();
                            if colliders[slot] != collider {
                                changed_scratch.push((slot, collider));
                            }
                        }
                        (None, None) => {}
                        _ => {
                            consistent = false;
                            break;
                        }
                    }
                }
                if consistent {
                    if !changed_scratch.is_empty() {
                        *version += 1;
                        let next_version = *version;
                        let colliders = std::sync::Arc::make_mut(colliders);
                        for (slot, collider) in changed_scratch.drain(..) {
                            colliders[slot] = collider;
                            changes.push((next_version, slot));
                        }
                        if changes.len() > COLLIDER_CHANGE_LIMIT {
                            let cut = changes.len() - COLLIDER_CHANGE_LIMIT / 2;
                            *changes_floor = changes[cut - 1].0;
                            changes.drain(..cut);
                        }
                    }
                    cache.revision = Some(key);
                    cache.log_revision = scene.revision();
                    return std::sync::Arc::clone(&cache.colliders);
                }
            }
        }
        let log_revision = scene.revision();
        let built = std::sync::Arc::new(self.build_primitive_colliders(&scene));
        let slots = built
            .iter()
            .enumerate()
            .filter_map(|(slot, collider)| Some((collider.object?, slot)))
            .collect();
        let mut cache = write(&self.primitive_colliders);
        cache.revision = Some(key);
        cache.colliders = std::sync::Arc::clone(&built);
        cache.slots = slots;
        cache.log_revision = log_revision;
        cache.version += 1;
        cache.rebuilt = cache.version;
        cache.changes.clear();
        cache.changes_floor = cache.version;
        built
    }

    pub fn primitive_collider_version(&self) -> u64 {
        read(&self.primitive_colliders).version
    }

    pub fn primitive_collider_changes_since(&self, version: u64) -> Option<Vec<usize>> {
        let cache = read(&self.primitive_colliders);
        if version < cache.rebuilt || version < cache.changes_floor || version > cache.version {
            return None;
        }
        if version == cache.version {
            return Some(Vec::new());
        }
        let start = cache
            .changes
            .partition_point(|(changed, _)| *changed <= version);
        let mut slots: Vec<usize> = cache.changes[start..]
            .iter()
            .map(|(_, slot)| *slot)
            .collect();
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }

    pub(crate) fn stands_on(&self, id: InstanceId) -> bool {
        let scene = self.physics_scene();
        scene
            .collider(id)
            .is_some_and(|desc| Self::is_scene_collider(&scene, desc))
    }

    fn is_scene_collider(scene: &PhysicsScene, collider: &ColliderDesc) -> bool {
        collider.solid
            && !collider
                .body
                .and_then(|body| scene.body(body))
                .is_some_and(|body| {
                    body.target == crate::instance::object::KinematicTarget::Rig && !body.dynamic()
                })
    }

    fn build_primitive_colliders(&self, scene: &PhysicsScene) -> Vec<PrimitiveCollider> {
        let mut colliders: Vec<&ColliderDesc> = scene
            .colliders()
            .filter(|collider| Self::is_scene_collider(scene, collider))
            .collect();
        colliders.sort_unstable_by_key(|collider| collider.id);
        colliders.into_iter().map(ColliderDesc::primitive).collect()
    }
}
