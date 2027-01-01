use asterune_entities::glam::Vec3;
use asterune_entities::{Entity, OwnerId};
use rayon::prelude::*;

use crate::instance::InstanceId;
use crate::world::ground::Ground;
use crate::world::{Aabb, World, WorldQueryFilter};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectileHit {
    pub entity: Entity,
    pub instance: InstanceId,
    pub position: Vec3,
    pub normal: Vec3,
}

#[derive(Clone, Copy)]
struct Job {
    position: *const Vec3,
    velocity: *const Vec3,
    radius: *const f32,
    ignore_owner: *const bool,
    entities: *const Entity,
    len: usize,
    owner: Option<InstanceId>,
}

// SAFETY: the columns are read-only for the sweep, and the world's
// structure doesn't change until it ends.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

#[derive(Default)]
pub(crate) struct SweepScratch {
    jobs: Vec<Job>,
    hits: parking_lot::Mutex<Vec<ProjectileHit>>,
    filter: Option<WorldQueryFilter>,
}

thread_local! {
    static CANDIDATES: std::cell::RefCell<Vec<(InstanceId, bool, Aabb)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl super::Entities {
    fn projectile_jobs(&mut self, jobs: &mut Vec<Job>) {
        let f = self.fields();
        let (query, world) = self.projectiles_and_world();
        query.for_each_chunk_ref(world, |chunk| {
            if chunk.is_empty() {
                return;
            }
            jobs.push(Job {
                position: chunk.read(f.position).as_ptr(),
                velocity: chunk.read(f.linear).as_ptr(),
                radius: chunk.read(f.projectile_radius).as_ptr(),
                ignore_owner: chunk.read(f.projectile_ignore_owner).as_ptr(),
                entities: chunk.entities().as_ptr(),
                len: chunk.len(),
                owner: Some(u64::from(chunk.owner().0)),
            });
        });
        for job in jobs.iter_mut() {
            job.owner = job
                .owner
                .and_then(|owner| self.instance_of(OwnerId(owner as u32)));
        }
    }
}

impl World {
    pub(crate) fn sweep_projectiles(&mut self, dt: f32) {
        self.entities.projectile_hits.clear();
        if dt <= 0.0
            || !self
                .entities
                .engine_system_enabled(super::EngineSystem::Projectiles)
        {
            return;
        }
        let mut scratch = std::mem::take(&mut self.entities.sweep);
        scratch.jobs.clear();
        self.entities.projectile_jobs(&mut scratch.jobs);
        let root = self.world_root_id();
        for job in &mut scratch.jobs {
            if job.owner == Some(root) {
                job.owner = None;
            }
        }
        if scratch.jobs.is_empty() {
            self.entities.sweep = scratch;
            return;
        }
        {
            let world: &World = self;
            let _view = crate::world::ParallelWorld::open(world);
            let index = world.query_index();
            let ground = world.ground();
            let filter = scratch.filter.get_or_insert_with(WorldQueryFilter::default);
            let filter = &*filter;
            let (jobs, hits) = (&scratch.jobs, &scratch.hits);
            let index = &*index;
            super::pool().install(|| {
                jobs.par_iter().for_each(|job| {
                    sweep_job(world, index, filter, ground.as_ref(), job, dt, hits);
                });
            });
        }
        let mut hits = std::mem::take(&mut *scratch.hits.lock());
        hits.sort_unstable_by_key(|hit| hit.entity);
        let entities = self.entities.world_mut();
        for hit in &hits {
            entities.despawn(hit.entity);
        }
        self.entities.projectile_hits.extend_from_slice(&hits);
        hits.clear();
        *scratch.hits.lock() = hits;
        self.entities.sweep = scratch;
    }
}

#[allow(clippy::too_many_arguments)]
fn sweep_job(
    world: &World,
    index: &crate::world::QueryIndex,
    filter: &WorldQueryFilter,
    ground: Option<&Ground>,
    job: &Job,
    dt: f32,
    hits: &parking_lot::Mutex<Vec<ProjectileHit>>,
) {
    // SAFETY: each column holds `len` values (see `Job`).
    let (position, velocity, radius, ignore, entities) = unsafe {
        (
            std::slice::from_raw_parts(job.position, job.len),
            std::slice::from_raw_parts(job.velocity, job.len),
            std::slice::from_raw_parts(job.radius, job.len),
            std::slice::from_raw_parts(job.ignore_owner, job.len),
            std::slice::from_raw_parts(job.entities, job.len),
        )
    };
    let (mut low, mut high) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut pad = 0.0f32;
    let mut any = false;
    for i in 0..job.len {
        let (from, to) = (position[i], position[i] + velocity[i] * dt);
        if !from.is_finite() || !to.is_finite() {
            continue;
        }
        any = true;
        low = low.min(from.min(to));
        high = high.max(from.max(to));
        if radius[i].is_finite() {
            pad = pad.max(radius[i]);
        }
    }
    let bounds = Aabb {
        min: low - Vec3::splat(pad),
        max: high + Vec3::splat(pad),
    };
    if !any || !bounds.min.is_finite() || !bounds.max.is_finite() {
        return;
    }
    let arena = world.instances();
    let scene = world.physics_scene();
    let ground = ground.filter(|ground| ground.may_touch(&bounds));
    CANDIDATES.with(|candidates| {
        let mut candidates = candidates.borrow_mut();
        candidates.clear();
        index.for_each_in(&bounds, |id| {
            if candidates.iter().any(|(seen, _, _)| *seen == id)
                || !world.query_filter_admits(filter, id)
            {
                return;
            }
            let Some(collider) = scene.collider(id) else {
                return;
            };
            let bounds = collider.bounds;
            let owned = job
                .owner
                .is_some_and(|owner| id == owner || arena.is_descendant_of(id, owner));
            candidates.push((id, owned, bounds));
        });
        if candidates.is_empty() && ground.is_none() {
            return;
        }
        for i in 0..job.len {
            let origin = position[i];
            let target = origin + velocity[i] * dt;
            if !origin.is_finite() || !target.is_finite() {
                continue;
            }
            let mut nearest: Option<(f32, InstanceId, Vec3, Vec3)> = None;
            for &(id, owned, bounds) in candidates.iter() {
                if (owned && ignore[i]) || !bounds.intersects_segment(origin, target) {
                    continue;
                }
                let Some(collider) = scene.collider(id) else {
                    continue;
                };
                if let Some(hit) = collider.primitive().cast_segment(origin, target)
                    && nearest.is_none_or(|n| hit.distance < n.0)
                {
                    nearest = Some((hit.distance, id, hit.position, hit.normal));
                }
            }
            let path = target - origin;
            let reach = nearest.map_or(path.length(), |hit| hit.0);
            if let Some(ground) = ground
                && let Some(hit) = ground.raycast(origin, path, reach)
            {
                nearest = Some((hit.distance, ground.terrain(), hit.point, hit.normal));
            }
            if let Some((_, instance, position, normal)) = nearest {
                hits.lock().push(ProjectileHit {
                    entity: entities[i],
                    instance,
                    position,
                    normal,
                });
            }
        }
    });
}
