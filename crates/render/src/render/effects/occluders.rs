use asterune_platform::time::{Duration, Instant};
use std::collections::HashMap;
use std::sync::Arc;

use asterune_core_types::enums::{MATERIAL_WATER, RENDER_LAYER_VIEWMODEL};
use asterune_runtime::instance::GeometryComponent;
use asterune_runtime::{Drawable, PrimitiveCollider, World};
use glam::Vec3;

use super::{LEGACY_LIGHT_GRID_CELL_SIZE, LightOccluder, SurfaceCells};

fn gather_light_occluders(
    world: &World,
    colliders: &[PrimitiveCollider],
    prioritize_lighting_quality: bool,
    surfaces: &mut SurfaceCellCache,
) -> Vec<LightOccluder> {
    surfaces.cells.retain(|id, _| {
        world.drawable(*id).is_some_and(|part| {
            blocks_light(world, &part, prioritize_lighting_quality)
                && SurfaceCellCache::traced(&part).is_some()
        })
    });
    let cells = &surfaces.cells;
    surfaces.moving.retain(|id, _| cells.contains_key(id));
    surfaces.retraced.retain(|id, _| cells.contains_key(id));
    surfaces.prepare(world, world.drawables(), prioritize_lighting_quality);
    let mut occluders: Vec<_> = colliders
        .iter()
        .take_while(|collider| collider.object.is_none())
        .map(|collider| LightOccluder {
            collider: collider.clone(),
            opacity: 1.0,
            surface: None,
        })
        .collect();
    occluders.extend(
        world.drawables().filter_map(|part| {
            light_occluder_of(world, &part, prioritize_lighting_quality, surfaces)
        }),
    );
    occluders
}

#[derive(Default)]
struct SurfaceCellCache {
    cells: HashMap<u64, (u64, Option<SurfaceCells>)>,
    moving: HashMap<u64, (u64, u32, Instant)>,
    retraced: HashMap<u64, u64>,
    updates: u64,
}

const STILL_UPDATES: u32 = 8;
const STILL_TIME: Duration = Duration::from_millis(100);
const TRACE_IN_PARALLEL: usize = 4;

impl SurfaceCellCache {
    fn traced<'a>(part: &Drawable<'a>) -> Option<&'a GeometryComponent> {
        let geometry = part.mesh()?;
        (part.size().max_element() > LEGACY_LIGHT_GRID_CELL_SIZE && geometry.triangle_count() > 0)
            .then_some(geometry)
    }

    fn key(part: &Drawable, geometry: &GeometryComponent) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        geometry.fingerprint().hash(&mut hasher);
        part.world
            .position
            .to_array()
            .map(f32::to_bits)
            .hash(&mut hasher);
        part.world
            .rotation
            .to_array()
            .map(f32::to_bits)
            .hash(&mut hasher);
        part.size().to_array().map(f32::to_bits).hash(&mut hasher);
        hasher.finish()
    }

    fn prepare<'a>(
        &mut self,
        world: &World,
        parts: impl Iterator<Item = Drawable<'a>>,
        prioritize: bool,
    ) {
        self.updates += 1;
        let update = self.updates;
        let wanted: Vec<(u64, u64, Drawable, &GeometryComponent)> = parts
            .filter_map(|part| {
                if !blocks_light(world, &part, prioritize) {
                    self.forget(part.id);
                    return None;
                }
                let Some(geometry) = Self::traced(&part) else {
                    self.forget(part.id);
                    return None;
                };
                let key = Self::key(&part, geometry);
                match self.cells.get(&part.id) {
                    Some((at, _)) if *at == key => None,
                    Some(_)
                        if self.moving.contains_key(&part.id)
                            || self.retraced.get(&part.id) == Some(&(update - 1)) =>
                    {
                        self.cells.insert(part.id, (key, None));
                        self.moving.insert(part.id, (key, 0, Instant::now()));
                        None
                    }
                    Some(_) => {
                        self.retraced.insert(part.id, update);
                        Some((part.id, key, part, geometry))
                    }
                    None => Some((part.id, key, part, geometry)),
                }
            })
            .collect();
        self.trace(wanted);
    }

    fn forget(&mut self, id: u64) {
        self.cells.remove(&id);
        self.moving.remove(&id);
        self.retraced.remove(&id);
    }

    fn trace(&mut self, wanted: Vec<(u64, u64, Drawable, &GeometryComponent)>) {
        use rayon::prelude::*;
        let made: Vec<_> = if wanted.len() < TRACE_IN_PARALLEL {
            wanted
                .into_iter()
                .map(|(id, key, part, geometry)| (id, key, surface_cells(&part, geometry)))
                .collect()
        } else {
            wanted
                .into_par_iter()
                .map(|(id, key, part, geometry)| (id, key, surface_cells(&part, geometry)))
                .collect()
        };
        for (id, key, cells) in made {
            self.cells.insert(id, (key, cells));
        }
    }

    fn settle(&mut self, world: &World) -> Vec<u64> {
        if self.moving.is_empty() {
            return Vec::new();
        }
        let mut ready = Vec::new();
        self.moving.retain(|id, (key, still, since)| {
            let Some(part) = world.drawable(*id) else {
                return false;
            };
            let Some(geometry) = Self::traced(&part) else {
                return false;
            };
            let now = Self::key(&part, geometry);
            if now == *key {
                *still += 1;
            } else {
                *key = now;
                *still = 0;
                *since = Instant::now();
            }
            if *still >= STILL_UPDATES || (*still > 0 && since.elapsed() >= STILL_TIME) {
                ready.push(*id);
                return false;
            }
            true
        });
        let wanted = ready
            .iter()
            .filter_map(|id| {
                let part = world.drawable(*id)?;
                let geometry = Self::traced(&part)?;
                Some((*id, Self::key(&part, geometry), part, geometry))
            })
            .collect();
        self.trace(wanted);
        ready
    }

    fn get(&self, part: &Drawable) -> Option<SurfaceCells> {
        let geometry = Self::traced(part)?;
        let key = Self::key(part, geometry);
        match self.cells.get(&part.id) {
            Some((at, cells)) if *at == key => cells.clone(),
            _ => None,
        }
    }
}

fn surface_cells(part: &Drawable, geometry: &GeometryComponent) -> Option<SurfaceCells> {
    let baked = geometry.baked();
    let scale = geometry.scale_for(part.size());
    let place = |index: u32| -> Vec3 {
        let vertex = baked
            .vertices
            .get(index as usize)
            .map_or(Vec3::ZERO, |v| Vec3::from(v.position));
        part.world.position + part.world.rotation * (vertex * scale)
    };
    let mut cells: rustc_hash::FxHashSet<glam::IVec3> = Default::default();
    let mut budget = 4_000_000u64;
    for triangle in baked.indices.as_chunks::<3>().0 {
        if !rasterize_surface_triangle(
            triangle.map(|i| place(i) / LEGACY_LIGHT_GRID_CELL_SIZE),
            &mut cells,
            &mut budget,
        ) || cells.len() > 1_000_000
        {
            return None;
        }
    }
    let mut cells: Vec<glam::IVec3> = cells.into_iter().collect();
    cells.sort_unstable_by_key(|cell| (cell.y, cell.z, cell.x));
    Some(SurfaceCells(cells.into()))
}

fn rasterize_surface_triangle(
    triangle: [Vec3; 3],
    cells: &mut rustc_hash::FxHashSet<glam::IVec3>,
    budget: &mut u64,
) -> bool {
    let [a, b, c] = triangle;
    if triangle.iter().any(|point| !point.is_finite()) {
        return false;
    }
    let min = a.min(b).min(c).floor().as_ivec3();
    let max = a.max(b).max(c).floor().as_ivec3();
    if min == max {
        cells.insert(min);
        return true;
    }
    let normal = (b - a).cross(c - a).abs();
    if normal.max_element() <= 1e-20 {
        return true;
    }
    let depth = if normal.x >= normal.y && normal.x >= normal.z {
        0
    } else if normal.y >= normal.z {
        1
    } else {
        2
    };
    let (u, v) = ((depth + 1) % 3, (depth + 2) % 3);
    let work = (i64::from(max[u]) - i64::from(min[u]) + 1) as u64;
    let work = work.saturating_mul((i64::from(max[v]) - i64::from(min[v]) + 1) as u64);
    let Some(left) = budget.checked_sub(work) else {
        return false;
    };
    *budget = left;
    for x in min[u]..=max[u] {
        for y in min[v]..=max[v] {
            let mut polygon = [Vec3::ZERO; 8];
            polygon[..3].copy_from_slice(&triangle);
            let mut len = 3;
            for (axis, boundary, keep_above) in [
                (u, x as f32, true),
                (u, x as f32 + 1.0, false),
                (v, y as f32, true),
                (v, y as f32 + 1.0, false),
            ] {
                let input = polygon;
                let count = len;
                len = 0;
                for index in 0..count {
                    let p = input[index];
                    let q = input[(index + 1) % count];
                    let inside = |point: Vec3| {
                        if keep_above {
                            point[axis] >= boundary
                        } else {
                            point[axis] <= boundary
                        }
                    };
                    if inside(p) {
                        polygon[len] = p;
                        len += 1;
                    }
                    if inside(p) != inside(q) {
                        polygon[len] = p.lerp(q, (boundary - p[axis]) / (q[axis] - p[axis]));
                        len += 1;
                    }
                }
            }
            if len == 0 {
                continue;
            }
            let first = polygon[..len]
                .iter()
                .map(|p| p[depth])
                .fold(f32::INFINITY, f32::min)
                .floor() as i32;
            let last = polygon[..len]
                .iter()
                .map(|p| p[depth])
                .fold(f32::NEG_INFINITY, f32::max)
                .floor() as i32;
            let span = (i64::from(last) - i64::from(first) + 1) as u64;
            let Some(left) = budget.checked_sub(span) else {
                return false;
            };
            *budget = left;
            for z in first..=last {
                let mut cell = glam::IVec3::ZERO;
                cell[u] = x;
                cell[v] = y;
                cell[depth] = z;
                cells.insert(cell);
            }
        }
    }
    true
}

fn blocks_light(world: &World, part: &Drawable, prioritize_lighting_quality: bool) -> bool {
    let look = part.renderable;
    look.transparency < 1.0
        && look.cast_shadow
        && look.render_layer != RENDER_LAYER_VIEWMODEL
        && look.material != MATERIAL_WATER
        && !world.is_rig_driven(part.id)
        && (prioritize_lighting_quality || world.is_fixed(part.id))
}

fn light_occluder_of(
    world: &World,
    part: &Drawable,
    prioritize_lighting_quality: bool,
    surfaces: &SurfaceCellCache,
) -> Option<LightOccluder> {
    let blocks = blocks_light(world, part, prioritize_lighting_quality);
    blocks.then(|| LightOccluder {
        collider: PrimitiveCollider {
            object: Some(part.id),
            body: None,
            position: part.world.position,
            rotation: part.world.rotation,
            size: part.size(),
            shape: part.shape(),
            bounds: part.bounds(),
            mesh: None,
            climbable: false,
        },
        surface: surfaces.get(part),
        opacity: (1.0 - part.renderable.transparency)
            * if part.shape() == asterune_runtime::instance::object::Shape::Truss {
                0.25
            } else {
                1.0
            },
    })
}

#[derive(Default)]
pub struct LightOccluderCache {
    snapshot: Option<OccluderSnapshot>,
    surfaces: SurfaceCellCache,
}

struct OccluderSnapshot {
    topology: u64,
    prioritize: bool,
    log_revision: u64,
    pose_revision: u64,
    slots: HashMap<u64, usize>,
    occluders: Arc<[LightOccluder]>,
    pending: rustc_hash::FxHashSet<u64>,
}

impl LightOccluderCache {
    pub fn carry_over(&mut self, previous: &World, next: &World, changed: &[(u64, bool)]) {
        let Some(held) = self.snapshot.as_mut() else {
            return;
        };
        let old = previous.instances();
        let unseen = (old.global_mutation_revision() >= held.log_revision)
            .then(|| {
                let written = old.objects_written_since(held.log_revision)?;
                let moved = old.poses_changed_since(held.pose_revision)?;
                Some(written.chain(moved).collect::<Vec<_>>())
            })
            .flatten();
        let Some(unseen) = unseen else {
            self.snapshot = None;
            return;
        };
        let arena = next.instances();
        held.pending.extend(unseen);
        for &(id, below) in changed {
            held.pending.insert(id);
            if below {
                held.pending.extend(arena.descendants(id));
            }
        }
        held.topology = arena.topology_revision();
        held.log_revision = arena.global_mutation_revision();
        held.pose_revision = arena.pose_revision();
    }

    pub fn note(&mut self, world: &World) {
        let Some(held) = self.snapshot.as_mut() else {
            return;
        };
        let instances = world.instances();
        let log_revision = instances.global_mutation_revision();
        if log_revision >= held.log_revision
            && instances.topology_revision() >= held.topology
            && let Some(written) = instances.objects_written_since(held.log_revision)
            && let Some(moved) = instances.poses_changed_since(held.pose_revision)
        {
            held.pending.extend(written.chain(moved));
            held.log_revision = log_revision;
            held.pose_revision = instances.pose_revision();
        } else {
            self.snapshot = None;
        }
    }

    pub fn count(&self) -> usize {
        self.snapshot
            .as_ref()
            .map_or(0, |held| held.occluders.len())
    }

    pub fn update(
        &mut self,
        world: &World,
        colliders: &[PrimitiveCollider],
        prioritize: bool,
    ) -> Arc<[LightOccluder]> {
        let instances = world.instances();
        let topology = instances.topology_revision();
        if let Some(held) = self.snapshot.as_mut()
            && instances.global_mutation_revision() >= held.log_revision
            && topology >= held.topology
            && held.prioritize == prioritize
            && let Some(written) = instances.objects_written_since(held.log_revision)
            && let Some(moved) = instances.poses_changed_since(held.pose_revision)
        {
            let mut changes = Vec::new();
            let mut consistent = true;
            let mut written: Vec<u64> = written.chain(moved).chain(held.pending.drain()).collect();
            self.surfaces.prepare(
                world,
                written.iter().filter_map(|id| world.drawable(*id)),
                prioritize,
            );
            written.extend(self.surfaces.settle(world));
            written.sort_unstable();
            written.dedup();
            let mut added = Vec::new();
            let mut removed = Vec::new();
            for id in written {
                let now = world
                    .drawable(id)
                    .and_then(|part| light_occluder_of(world, &part, prioritize, &self.surfaces));
                match (now, held.slots.get(&id)) {
                    (Some(occluder), Some(&slot)) => {
                        if held.occluders[slot] != occluder {
                            changes.push((slot, occluder));
                        }
                    }
                    (None, None) => {}
                    (Some(occluder), None) => added.push((id, occluder)),
                    (None, Some(&slot)) => removed.push(slot),
                }
            }
            if held.topology != topology && added.is_empty() && removed.is_empty() {
                consistent = false;
            }
            if consistent {
                if !changes.is_empty() {
                    let occluders = Arc::make_mut(&mut held.occluders);
                    for (slot, occluder) in changes {
                        occluders[slot] = occluder;
                    }
                }
                if !added.is_empty() || !removed.is_empty() {
                    let mut occluders = held.occluders.to_vec();
                    removed.sort_unstable_by(|a, b| b.cmp(a));
                    for slot in removed {
                        if let Some(id) = occluders[slot].collider.object {
                            held.slots.remove(&id);
                            self.surfaces.forget(id);
                        }
                        occluders.swap_remove(slot);
                        if let Some(moved) = occluders
                            .get(slot)
                            .and_then(|occluder| occluder.collider.object)
                        {
                            held.slots.insert(moved, slot);
                        }
                    }
                    for (id, occluder) in added {
                        held.slots.insert(id, occluders.len());
                        occluders.push(occluder);
                    }
                    held.occluders = occluders.into();
                }
                held.topology = topology;
                held.log_revision = instances.global_mutation_revision();
                held.pose_revision = instances.pose_revision();
                return Arc::clone(&held.occluders);
            }
        }
        let log_revision = instances.global_mutation_revision();
        let pose_revision = instances.pose_revision();
        let occluders = gather_light_occluders(world, colliders, prioritize, &mut self.surfaces);
        let slots = occluders
            .iter()
            .enumerate()
            .filter_map(|(slot, occluder)| Some((occluder.collider.object?, slot)))
            .collect();
        let occluders: Arc<[_]> = occluders.into();
        self.snapshot = Some(OccluderSnapshot {
            topology,
            prioritize,
            log_revision,
            pose_revision,
            slots,
            occluders: Arc::clone(&occluders),
            pending: Default::default(),
        });
        occluders
    }
}

#[cfg(test)]
mod tests;
