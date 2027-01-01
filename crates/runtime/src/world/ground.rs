use std::borrow::Cow;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use asterune_core_types::terrain::features::{FeatureKind, Features};
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::mesh::{COLLIDER_SIZE, CollisionMesh};
use asterune_core_types::terrain::query::{Floor, GroundHit, GroundSample};
use asterune_core_types::terrain::{TerrainAlgorithms, TerrainMaterial, algorithms};
use glam::{IVec2, IVec3, Quat, Vec2, Vec3, Vec3Swizzles};
use parking_lot::{Mutex, RwLock};
use parry3d::math::Point;
use parry3d::shape::TriMeshFlags;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::instance::InstanceId;
use crate::instance::object::Shape;
use crate::instance::object::river_bed::BED_ORDER;
use crate::world::collision::{Aabb, PrimitiveCollider};

const IDLE_CUBES: usize = 256;

struct Cube {
    collider: Option<PrimitiveCollider>,
    used: AtomicU32,
}

type Heights = Arc<[(f32, f32)]>;

#[derive(Default)]
struct Cubes {
    meshes: RwLock<FxHashMap<IVec3, Arc<Cube>>>,
    columns: RwLock<FxHashMap<IVec2, Heights>>,
    awaited: Mutex<FxHashSet<IVec3>>,
    clock: AtomicU32,
}

#[derive(Clone)]
pub struct Ground {
    terrain: InstanceId,
    source: (u64, u64),
    field: Arc<TerrainField>,
    extent: Arc<OnceLock<(IVec2, IVec2)>>,
    cubes: Arc<Cubes>,
    unbedded: Arc<Unbedded>,
    algorithms: &'static TerrainAlgorithms,
}

#[derive(Default)]
struct Unbedded {
    features: OnceLock<Option<Arc<Features>>>,
    field: OnceLock<TerrainField>,
}

impl std::fmt::Debug for Ground {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ground")
            .field("terrain", &self.terrain)
            .field("field", &self.field)
            .finish()
    }
}

fn but_beds(field: &TerrainField) -> Option<Arc<Features>> {
    let all = field.features();
    let kept = all.iter().filter(|feature| feature.order != BED_ORDER);
    let kept: Vec<_> = kept.cloned().collect();
    (kept.len() < all.len()).then(|| Arc::new(Features::new(kept)))
}

pub fn without_beds(field: &TerrainField) -> Cow<'_, TerrainField> {
    let Some(features) = but_beds(field) else {
        return Cow::Borrowed(field);
    };
    let mut field = field.clone();
    field.lay_features(features);
    Cow::Owned(field)
}

fn cube_of(point: Vec3) -> IVec3 {
    (point / COLLIDER_SIZE).floor().as_ivec3()
}

fn collider(terrain: InstanceId, mesh: CollisionMesh) -> Option<PrimitiveCollider> {
    if mesh.is_empty() {
        return None;
    }
    let (min, max) = mesh.positions.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(min, max), p| (min.min(*p), max.max(*p)),
    );
    let center = (min + max) * 0.5;
    let points: Vec<Point<f32>> = mesh
        .positions
        .iter()
        .map(|p| {
            let local = *p - center;
            Point::new(local.x, local.y, local.z)
        })
        .collect();
    let shape = crate::physics::mesh::trimesh(
        points,
        mesh.triangles,
        TriMeshFlags::FIX_INTERNAL_EDGES | TriMeshFlags::MERGE_DUPLICATE_VERTICES,
    )?;
    Some(PrimitiveCollider::new(
        Some(terrain),
        center,
        Quat::IDENTITY,
        (max - min).max(Vec3::splat(0.0028)),
        Shape::Block,
        Some(shape),
    ))
}

impl Ground {
    pub fn of(terrain: InstanceId, field: &TerrainField) -> Option<Self> {
        if field.is_empty() && field.features().is_empty() {
            return None;
        }
        Some(Self {
            terrain,
            source: (field.generation(), field.revision()),
            field: Arc::new(field.clone()),
            extent: Arc::default(),
            cubes: Arc::default(),
            unbedded: Arc::default(),
            algorithms: algorithms()?,
        })
    }

    pub(crate) fn is_of(&self, terrain: InstanceId, field: &TerrainField) -> bool {
        self.terrain == terrain && self.source == (field.generation(), field.revision())
    }

    pub(crate) fn brought_to(self, terrain: InstanceId, field: &TerrainField) -> Option<Self> {
        if self.terrain != terrain {
            return Self::of(terrain, field);
        }
        let changes = field.changes_since(self.source.0, self.source.1);
        let boxes: Vec<(Vec3, Vec3)> = if changes.full {
            field.differing_boxes(&self.field)
        } else {
            changes.boxes().collect()
        };
        let mut next = Self::of(terrain, field)?;
        if Arc::ptr_eq(self.field.features(), field.features()) {
            next.unbedded = Arc::new(Unbedded {
                features: self.unbedded.features.clone(),
                field: OnceLock::new(),
            });
        }
        let touched = |low: Vec3, high: Vec3| {
            boxes
                .iter()
                .any(|(min, max)| min.cmple(high).all() && max.cmpge(low).all())
        };
        let cube_touched = |at: &IVec3| {
            let low = at.as_vec3() * COLLIDER_SIZE;
            touched(low, low + COLLIDER_SIZE)
        };
        let column_touched = |at: &IVec2| {
            let low = at.as_vec2() * COLLIDER_SIZE;
            touched(
                Vec3::new(low.x, f32::NEG_INFINITY, low.y),
                Vec3::new(low.x + COLLIDER_SIZE, f32::INFINITY, low.y + COLLIDER_SIZE),
            )
        };
        match Arc::try_unwrap(self.cubes) {
            Ok(cubes) => {
                cubes.meshes.write().retain(|at, _| !cube_touched(at));
                cubes.columns.write().retain(|at, _| !column_touched(at));
                next.cubes = Arc::new(cubes);
            }
            Err(shared) => {
                let meshes = shared
                    .meshes
                    .read()
                    .iter()
                    .filter(|(at, _)| !cube_touched(at))
                    .map(|(at, cube)| (*at, Arc::clone(cube)))
                    .collect();
                let columns = shared
                    .columns
                    .read()
                    .iter()
                    .filter(|(at, _)| !column_touched(at))
                    .map(|(at, heights)| (*at, Arc::clone(heights)))
                    .collect();
                next.cubes = Arc::new(Cubes {
                    meshes: RwLock::new(meshes),
                    columns: RwLock::new(columns),
                    awaited: Mutex::default(),
                    clock: AtomicU32::new(shared.clock.load(Ordering::Relaxed)),
                });
            }
        }
        Some(next)
    }

    pub fn terrain(&self) -> InstanceId {
        self.terrain
    }

    pub fn version(&self) -> (u64, u64) {
        self.source
    }

    pub fn field(&self) -> &TerrainField {
        &self.field
    }

    pub(super) fn without_beds(&self) -> &TerrainField {
        let made = &self.unbedded;
        let features = made.features.get_or_init(|| but_beds(&self.field));
        let Some(features) = features else {
            return &self.field;
        };
        made.field.get_or_init(|| {
            let mut field = TerrainField::clone(&self.field);
            field.lay_features(Arc::clone(features));
            field
        })
    }

    fn heights(&self, column: IVec2) -> Heights {
        if let Some(heights) = self.cubes.columns.read().get(&column) {
            return Arc::clone(heights);
        }
        let low = column.as_vec2() * COLLIDER_SIZE;
        let heights: Heights =
            (self.algorithms.surface_spans)(&self.field, low, low + Vec2::splat(COLLIDER_SIZE))
                .into();
        self.cubes
            .columns
            .write()
            .insert(column, Arc::clone(&heights));
        heights
    }

    fn extent(&self) -> (IVec2, IVec2) {
        *self.extent.get_or_init(|| {
            let tiles = self.field.stored_bounds().into_iter();
            let features = self.field.features().iter();
            let features = features
                .filter(|feature| !matches!(feature.kind, FeatureKind::Stamp(_)))
                .map(|feature| feature.bounds());
            let none = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            let (min, max) = tiles.chain(features).fold(none, |(min, max), (low, high)| {
                (min.min(low), max.max(high))
            });
            let (low, high) = (cube_of(min), cube_of(max));
            (
                low.xz().saturating_sub(IVec2::ONE),
                high.xz().saturating_add(IVec2::ONE),
            )
        })
    }

    fn columns_in(&self, bounds: &Aabb, mut f: impl FnMut(&[(f32, f32)], IVec2)) {
        if !bounds.min.is_finite() || !bounds.max.is_finite() {
            return;
        }
        let (first, last) = self.extent();
        let low = cube_of(bounds.min).xz().max(first);
        let high = cube_of(bounds.max).xz().min(last);
        for z in low.y..=high.y {
            for x in low.x..=high.x {
                let column = IVec2::new(x, z);
                f(&self.heights(column), column);
            }
        }
    }

    fn cubes_in(&self, bounds: &Aabb, mut f: impl FnMut(IVec3)) {
        let (low, high) = (cube_of(bounds.min).y, cube_of(bounds.max).y);
        self.columns_in(bounds, |heights, column| {
            let mut above = low;
            for (bottom, top) in heights {
                let from = ((bottom / COLLIDER_SIZE).floor() as i32).max(above);
                let to = ((top / COLLIDER_SIZE).floor() as i32).min(high);
                for y in from..=to {
                    f(IVec3::new(column.x, y, column.y));
                }
                above = above.max(to.saturating_add(1));
            }
        });
    }

    fn build(&self, at: IVec3) -> Option<PrimitiveCollider> {
        collider(
            self.terrain,
            (self.algorithms.collision_mesh)(&self.field, at),
        )
    }

    fn keep(&self, at: IVec3, collider: Option<PrimitiveCollider>) -> Arc<Cube> {
        let used = AtomicU32::new(self.cubes.clock.load(Ordering::Relaxed));
        Arc::clone(
            self.cubes
                .meshes
                .write()
                .entry(at)
                .or_insert_with(|| Arc::new(Cube { collider, used })),
        )
    }

    fn made(&self, at: IVec3) -> Option<Arc<Cube>> {
        let cube = self.cubes.meshes.read().get(&at).cloned()?;
        cube.used
            .store(self.cubes.clock.load(Ordering::Relaxed), Ordering::Relaxed);
        Some(cube)
    }

    pub fn visit(&self, bounds: &Aabb, mut f: impl FnMut(IVec3, &PrimitiveCollider)) {
        let mut near = Vec::new();
        self.cubes_in(bounds, |at| near.push(at));
        self.visit_cubes(near, &mut f);
    }

    fn visit_cubes(&self, cubes: Vec<IVec3>, f: &mut impl FnMut(IVec3, &PrimitiveCollider)) {
        let mut missing = Vec::new();
        for at in cubes {
            match self.made(at) {
                Some(cube) => {
                    if let Some(collider) = &cube.collider {
                        f(at, collider);
                    }
                }
                None => missing.push(at),
            }
        }
        let built: Vec<(IVec3, Option<PrimitiveCollider>)> = if missing.len() > 2 {
            missing
                .into_par_iter()
                .map(|at| (at, self.build(at)))
                .collect()
        } else {
            missing.into_iter().map(|at| (at, self.build(at))).collect()
        };
        for (at, collider) in built {
            if let Some(collider) = &self.keep(at, collider).collider {
                f(at, collider);
            }
        }
    }

    pub fn colliders_in(&self, bounds: &Aabb) -> Vec<PrimitiveCollider> {
        let mut out = Vec::new();
        self.visit(bounds, |_, collider| {
            if collider.bounds.overlaps_or_touches(bounds) {
                out.push(collider.clone());
            }
        });
        out
    }

    pub fn sweep(
        &self,
        bounds: &Aabb,
        by: Vec3,
        mut most: f32,
        mut f: impl FnMut(&PrimitiveCollider) -> f32,
    ) {
        let Some((from, to)) = self.way_over(bounds, by) else {
            return;
        };
        most = most.min(to);
        let across = by.xz().abs().max_element();
        let step = (COLLIDER_SIZE / across.max(1e-6)).min(1.0);
        let mut seen = FxHashSet::default();
        let mut at = from;
        while at <= most {
            let next = (at + step).max(at.next_up()).min(1.0);
            let (start, end) = (by * at, by * next);
            let part = Aabb {
                min: bounds.min + start.min(end),
                max: bounds.max + start.max(end),
            };
            let mut near = Vec::new();
            self.cubes_in(&part, |cube| {
                if seen.insert(cube) {
                    near.push(cube);
                }
            });
            self.visit_cubes(near, &mut |_, collider| most = most.min(f(collider)));
            if next >= 1.0 {
                return;
            }
            at = next;
        }
    }

    fn way_over(&self, bounds: &Aabb, by: Vec3) -> Option<(f32, f32)> {
        if !(bounds.min.is_finite() && bounds.max.is_finite() && by.is_finite()) {
            return None;
        }
        let (first, last) = self.extent();
        let low = first.as_vec2() * COLLIDER_SIZE;
        let high = (last + 1).as_vec2() * COLLIDER_SIZE;
        let (mut from, mut to) = (0.0f32, 1.0f32);
        for (low, high, near, far, by) in [
            (low.x, high.x, bounds.min.x, bounds.max.x, by.x),
            (low.y, high.y, bounds.min.z, bounds.max.z, by.z),
        ] {
            let (enters, leaves) = (low - far, high - near);
            if by == 0.0 {
                if enters > 0.0 || leaves < 0.0 {
                    return None;
                }
                continue;
            }
            let (a, b) = (enters / by, leaves / by);
            from = from.max(a.min(b));
            to = to.min(a.max(b));
        }
        (from <= to).then_some((from, to))
    }

    pub fn prepare(&self, bounds: &Aabb) {
        let mut missing = Vec::new();
        self.cubes_in(bounds, |at| {
            if self.made(at).is_none() {
                missing.push(at);
            }
        });
        let mut awaited = self.cubes.awaited.lock();
        for at in missing {
            if !awaited.insert(at) {
                continue;
            }
            let ground = self.clone();
            rayon::spawn(move || {
                if ground.made(at).is_none() {
                    ground.keep(at, ground.build(at));
                }
                ground.cubes.awaited.lock().remove(&at);
            });
        }
    }

    pub fn forget_idle(&self) {
        let now = self.cubes.clock.fetch_add(1, Ordering::Relaxed);
        let mut meshes = self.cubes.meshes.write();
        if meshes.len() > IDLE_CUBES {
            meshes.retain(|_, cube| cube.used.load(Ordering::Relaxed).saturating_add(1) >= now);
        }
    }

    pub fn mesh_count(&self) -> usize {
        self.cubes
            .meshes
            .read()
            .values()
            .filter(|cube| cube.collider.is_some())
            .count()
    }

    pub fn may_touch(&self, bounds: &Aabb) -> bool {
        const LOOKED_AT: i32 = 16;
        let across = cube_of(bounds.max) - cube_of(bounds.min) + 1;
        if across.x.saturating_mul(across.z) > LOOKED_AT {
            return true;
        }
        let mut any = false;
        self.columns_in(bounds, |heights, _| {
            any |= heights
                .iter()
                .any(|(low, high)| *low <= bounds.max.y && *high >= bounds.min.y);
        });
        any
    }

    pub fn raycast(&self, origin: Vec3, direction: Vec3, reach: f32) -> Option<GroundHit> {
        let end = origin + direction.normalize_or_zero() * reach;
        if end.is_finite()
            && !self.may_touch(&Aabb {
                min: origin.min(end),
                max: origin.max(end),
            })
        {
            return None;
        }
        (self.algorithms.raycast)(&self.field, origin, direction, reach)
    }

    pub fn extents(&self) -> Option<(Vec3, Vec3)> {
        (self.algorithms.extents)(&self.field)
    }

    pub fn floors(&self, x: f32, z: f32, bottom: f32, top: f32) -> Vec<Floor> {
        (self.algorithms.floors)(&self.field, x, z, bottom, top)
    }

    pub fn fills(&self, bounds: &Aabb) -> bool {
        (self.algorithms.fills)(&self.field, bounds.min, bounds.max)
    }

    pub fn wire(&self, material: TerrainMaterial) -> u8 {
        self.field.palette().wire(material)
    }

    pub fn sample(&self, point: Vec3) -> GroundSample {
        (self.algorithms.sample)(&self.field, point)
    }
}
