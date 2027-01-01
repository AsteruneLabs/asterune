use glam::{Vec3, Vec3Swizzles};

use crate::instance::InstanceId;
use crate::phase;
use crate::world::model::World;
use crate::world::model::parallel::{read, write};
use crate::world::water::WaterSample;

#[derive(Default)]
pub(crate) struct WaterCache {
    revision: Option<(u64, u64)>,
    ids: Vec<InstanceId>,
}

impl World {
    pub fn water_surface_at(&self, point: Vec3) -> Option<f32> {
        self.sample_water(point, 0.0).map(|water| water.height)
    }

    pub fn sample_water(&self, point: Vec3, over: f32) -> Option<WaterSample> {
        let pool = self.pool_at(point, over);
        let body = self.waters().at(point, over);
        match (pool, body) {
            (Some(pool), Some(body)) if body.height > pool.height => Some(body),
            (pool, body) => pool.or(body),
        }
    }

    fn pool_at(&self, point: Vec3, over: f32) -> Option<WaterSample> {
        self.refresh_water_ids();
        let water_ids = read(&self.water_ids);
        let scene = self.physics_scene();
        water_ids
            .ids
            .iter()
            .filter_map(|id| scene.collider(*id))
            .filter(|collider| collider.water)
            .filter_map(|collider| {
                let (position, rotation) = (collider.world.position, collider.world.rotation);
                let local = rotation.inverse() * (point - position);
                let half = collider.shape.size.abs() * 0.5;
                if local.x.abs() > half.x || local.z.abs() > half.z || local.y < -half.y {
                    return None;
                }
                let lift = self.waters().pool(collider.id).map_or(0.0, |waves| {
                    waves.lift_in(point.xz(), local.xz(), half.xz())
                });
                if local.y > half.y + lift + over {
                    return None;
                }
                let height = (position + rotation * Vec3::new(local.x, half.y, local.z)).y + lift;
                let bed = (position + rotation * Vec3::new(local.x, -half.y, local.z)).y;
                Some(WaterSample {
                    object: collider.id,
                    height,
                    depth: height - bed,
                    velocity: collider.surface_velocity,
                })
            })
            .max_by(|a, b| a.height.total_cmp(&b.height))
    }

    pub(super) fn refresh_water_ids(&self) {
        let scene = self.physics_scene();
        let key = (scene.revision(), 0);
        let cached = read(&self.water_ids).revision;
        if cached == Some(key) {
            return;
        }
        let is_water = |id: InstanceId| scene.collider(id).is_some_and(|collider| collider.water);
        if let Some((revision, _)) = cached
            && let Some(changed) = scene.colliders_changed_since(revision)
        {
            let changed: Vec<InstanceId> = changed.collect();
            let mut cache = write(&self.water_ids);
            for id in changed {
                let listed = cache.ids.contains(&id);
                match (is_water(id), listed) {
                    (true, false) => cache.ids.push(id),
                    (false, true) => cache.ids.retain(|other| *other != id),
                    _ => {}
                }
            }
            cache.revision = Some(key);
            return;
        }
        phase::note_cache_rebuild("the water list");
        let mut ids: Vec<InstanceId> = scene
            .colliders()
            .filter(|collider| collider.water)
            .map(|collider| collider.id)
            .collect();
        ids.sort_unstable();
        let mut cache = write(&self.water_ids);
        cache.ids = ids;
        cache.revision = Some(key);
    }

    pub fn drain_water_impacts(&mut self) -> Vec<(Vec3, f32)> {
        let mut impacts = self.physics.drain_water_impacts();
        impacts.append(&mut self.water_entries);
        for (at, _) in &mut impacts {
            if let Some(water) = self.sample_water(*at, 4.0) {
                at.y = water.height;
            }
        }
        impacts
    }
}
