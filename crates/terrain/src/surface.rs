use std::cell::{Cell, RefCell};

use asterune_core_types::terrain::features::{FeatureKind, RibbonMode};
use asterune_core_types::terrain::field::TerrainField;
use asterune_core_types::terrain::tiles::{
    BRICK_BANDS, BRICK_CELLS, BRICK_SIDE, HEIGHT_CELL, KEEP_MATERIAL, OFFSET_CELL, RANGE_SIDE,
    STEPS_PER_METRE, TILE_SIDE,
};
use glam::{IVec2, IVec3, Vec2, Vec3};

use crate::compose::{
    Ground, Laid, Materials, QUARTER, Samples, compose, compose_with_plain, rugged_reach,
    stamped_range,
};

pub const CHUNK_CELLS: i32 = 32;
pub const LEVELS: u8 = 8;
pub const COLLISION_LEVEL: u8 = 1;

const FRACTION: f32 = 1024.0;
const BEFORE: i32 = 2;
const CELLS: usize = (CHUNK_CELLS + BEFORE) as usize;
const POINTS: usize = CELLS + 1;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ChunkId {
    pub level: u8,
    pub at: IVec3,
}

impl ChunkId {
    pub fn new(level: u8, at: IVec3) -> Self {
        Self { level, at }
    }

    pub fn cell(level: u8) -> f32 {
        QUARTER * (1 << level) as f32
    }

    pub fn size(level: u8) -> f32 {
        Self::cell(level) * CHUNK_CELLS as f32
    }

    pub fn origin(&self) -> Vec3 {
        self.at.as_vec3() * Self::size(self.level)
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let origin = self.origin();
        (origin, origin + Vec3::splat(Self::size(self.level)))
    }

    pub fn parent(&self) -> Self {
        Self::new(self.level + 1, self.at.div_euclid(IVec3::splat(2)))
    }

    pub fn children(&self) -> [Self; 8] {
        std::array::from_fn(|index| {
            let index = index as i32;
            let corner = IVec3::new(index & 1, (index >> 1) & 1, index >> 2);
            Self::new(self.level - 1, self.at * 2 + corner)
        })
    }
}

const FOLDS: u32 = 1 << 30;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct SurfaceVertex {
    pub position: [u16; 3],
    pub more_shares: u16,
    pub parent: u32,
    pub normal: [i16; 2],
    pub parent_normal: [i16; 2],
    pub materials: [u8; 4],
    pub shares: u32,
    pub traits: [u8; 4],
}

const _: () = assert!(size_of::<SurfaceVertex>() == 32);

impl SurfaceVertex {
    pub fn cells(&self) -> Vec3 {
        Vec3::from_array(self.position.map(f32::from)) / FRACTION - BEFORE as f32
    }

    pub fn parent_cells(&self) -> Vec3 {
        let cell = IVec3::from_array(self.position.map(|axis| i32::from(axis) >> 11)) * 2 - BEFORE;
        let part = |shift: u32| ((self.parent >> shift) & 1023) as f32;
        cell.as_vec3() + Vec3::new(part(0), part(10), part(20)) / FRACTION * 2.0
    }

    pub fn settled_cells(&self) -> Vec3 {
        if self.parent & FOLDS == 0 {
            return self.parent_cells();
        }
        let cell = IVec3::from_array(self.position.map(|axis| i32::from(axis) >> 11)) * 2 - BEFORE;
        let [low, high] = self.parent_normal.map(|word| word as u32);
        let word = low | high << 15;
        let part = |shift: u32| ((word >> shift) & 1023) as f32;
        let at = Vec3::new(part(0), part(10), part(20)) / 1023.0 * 3.0 - 1.0;
        cell.as_vec3() + at * 2.0
    }

    fn fold(&mut self, place: Vec3) {
        let cell = IVec3::from_array(self.position.map(|axis| i32::from(axis) >> 11)) * 2 - BEFORE;
        let at = ((place - cell.as_vec3()) * 0.5 + 1.0) / 3.0 * 1023.0;
        let at = at.round().as_uvec3().min(glam::UVec3::splat(1023));
        let word = at.x | at.y << 10 | at.z << 20;
        self.parent |= FOLDS;
        self.parent_normal = [word & 0x7fff, word >> 15].map(|word| word as i16);
    }

    pub fn normal(&self) -> Vec3 {
        from_octahedral(self.normal)
    }

    fn set_shares(&mut self, own: [u8; 4], parent: [u8; 4]) {
        self.shares = u32::from_le_bytes([own[0], own[1], own[2], parent[0]]);
        self.more_shares = u16::from_le_bytes([parent[1], parent[2]]);
    }

    pub fn own_shares(&self) -> [u8; 4] {
        let [a, b, c, _] = self.shares.to_le_bytes();
        [a, b, c, 255 - a - b - c]
    }

    pub fn parent_shares(&self) -> [u8; 4] {
        let [.., a] = self.shares.to_le_bytes();
        let [b, c] = self.more_shares.to_le_bytes();
        [a, b, c, 255 - a - b - c]
    }

    pub fn material(&self) -> u8 {
        heaviest(self.materials, self.own_shares())
    }

    pub fn parent_material(&self) -> u8 {
        heaviest(self.materials, self.parent_shares())
    }
}

fn heaviest(materials: [u8; 4], shares: [u8; 4]) -> u8 {
    (0..4)
        .rev()
        .max_by_key(|slot| shares[*slot])
        .map_or(KEEP_MATERIAL, |slot| materials[slot])
}

#[derive(Clone, Debug, Default)]
pub struct SurfaceMesh {
    pub vertices: Vec<SurfaceVertex>,
    pub indices: Vec<u16>,
    pub min: Vec3,
    pub max: Vec3,
}

impl SurfaceMesh {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

pub fn to_octahedral(normal: Vec3) -> [i16; 2] {
    let flat = normal / normal.abs().element_sum().max(1e-9);
    let mut at = Vec2::new(flat.x, flat.y);
    if flat.z < 0.0 {
        let sign = Vec2::new(1.0f32.copysign(at.x), 1.0f32.copysign(at.y));
        at = (Vec2::ONE - Vec2::new(at.y, at.x).abs()) * sign;
    }
    (at * 32767.0).round().to_array().map(|axis| axis as i16)
}

pub fn from_octahedral(at: [i16; 2]) -> Vec3 {
    let at = Vec2::new(f32::from(at[0]), f32::from(at[1])) / 32767.0;
    let z = 1.0 - at.x.abs() - at.y.abs();
    let fold = (-z).max(0.0);
    Vec3::new(at.x - fold.copysign(at.x), at.y - fold.copysign(at.y), z).normalize_or(Vec3::Y)
}

const CORNERS: [IVec3; 8] = [
    IVec3::new(0, 0, 0),
    IVec3::new(1, 0, 0),
    IVec3::new(0, 0, 1),
    IVec3::new(1, 0, 1),
    IVec3::new(0, 1, 0),
    IVec3::new(1, 1, 0),
    IVec3::new(0, 1, 1),
    IVec3::new(1, 1, 1),
];

const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

fn crossing(corners: &[f32; 8]) -> Option<(IVec3, Vec3)> {
    let mut sum = Vec3::ZERO;
    let mut count = 0.0;
    for (a, b) in EDGES {
        let (from, to) = (corners[a], corners[b]);
        if (from < 0.0) != (to < 0.0) {
            let t = from / (from - to);
            sum += CORNERS[a].as_vec3().lerp(CORNERS[b].as_vec3(), t);
            count += 1.0;
        }
    }
    if count == 0.0 {
        return None;
    }
    let at = sum / count;
    let step = (at * FRACTION)
        .round()
        .as_ivec3()
        .clamp(IVec3::ZERO, IVec3::splat(FRACTION as i32 - 1));
    Some((step, facing(corners, at)))
}

fn facing(corners: &[f32; 8], at: Vec3) -> Vec3 {
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let c = corners;
    let gradient = Vec3::new(
        mix(
            mix(c[1] - c[0], c[3] - c[2], at.z),
            mix(c[5] - c[4], c[7] - c[6], at.z),
            at.y,
        ),
        mix(
            mix(c[4] - c[0], c[5] - c[1], at.x),
            mix(c[6] - c[2], c[7] - c[3], at.x),
            at.z,
        ),
        mix(
            mix(c[2] - c[0], c[3] - c[1], at.x),
            mix(c[6] - c[4], c[7] - c[5], at.x),
            at.y,
        ),
    );
    gradient.normalize_or(Vec3::Y)
}

fn rock_lit(cell: f32) -> f32 {
    const BLOCK: f32 = 1.6;
    ((BLOCK / cell - 1.0) / 1.5).clamp(0.0, 1.0)
}

struct Plain<'s> {
    samples: &'s Samples,
    lit: [f32; 2],
}

impl Plain<'_> {
    fn soften(&self, normal: Vec3, low: IVec3, step: i32, at: IVec3) -> Vec3 {
        let lit = self.lit[usize::from(step > 1)];
        if lit >= 1.0 {
            return normal;
        }
        let corners = CORNERS.map(|corner| self.samples.get(low + corner * step));
        let plain = facing(&corners, at.as_vec3() / FRACTION);
        plain.lerp(normal, lit).normalize_or(plain)
    }
}

#[derive(Default)]
struct Scratch {
    vertex: Vec<u16>,
    cells: Vec<IVec3>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

fn cell_index(cell: IVec3) -> usize {
    ((cell.y * CELLS as i32 + cell.z) * CELLS as i32 + cell.x) as usize
}

pub fn chunk_samples(field: &TerrainField, id: ChunkId) -> Samples {
    let (origin, stride) = lattice(id);
    compose(field, origin, IVec3::splat(POINTS as i32), stride)
}

fn lattice(id: ChunkId) -> (IVec3, i32) {
    let stride = 1 << id.level;
    ((id.at * CHUNK_CELLS - BEFORE) * stride, stride)
}

pub fn mesh_chunk(field: &TerrainField, id: ChunkId) -> SurfaceMesh {
    let cell = ChunkId::cell(id.level);
    let lit = [rock_lit(cell), rock_lit(cell * 2.0)];
    let (samples, plain) = if lit[1] < 1.0 {
        let (origin, stride) = lattice(id);
        compose_with_plain(field, origin, IVec3::splat(POINTS as i32), stride)
    } else {
        (chunk_samples(field, id), None)
    };
    let plain = plain.as_ref().map(|samples| Plain { samples, lit });
    let (min, max) = samples.bounds();
    let mut materials = None;
    let around = |origin, size, stride| compose(field, origin, size, stride);
    mesh_samples(&samples, plain.as_ref(), around, |point, coarser| {
        let across = if coarser { cell * 2.0 } else { cell };
        materials
            .get_or_insert_with(|| Materials::new(field, min, max))
            .at(point, across)
    })
}

fn mesh_samples(
    samples: &Samples,
    plain: Option<&Plain<'_>>,
    around: impl FnMut(IVec3, IVec3, i32) -> Samples,
    ground: impl FnMut(Vec3, bool) -> Ground,
) -> SurfaceMesh {
    let distance = &samples.distance;
    let solid = distance.iter().filter(|distance| **distance < 0.0).count();
    if solid == 0 || solid == distance.len() {
        return SurfaceMesh::default();
    }
    SCRATCH.with_borrow_mut(|scratch| {
        scratch.vertex.clear();
        scratch.vertex.resize(CELLS * CELLS * CELLS, 0);
        scratch.cells.clear();
        let mut mesh = SurfaceMesh::default();
        let mut normals = Vec::new();
        find_vertices(samples, plain, scratch, &mut mesh, &mut normals);
        if mesh.vertices.is_empty() {
            return mesh;
        }
        find_parents(samples, plain, scratch, &mut mesh, &normals);
        find_triangles(samples, scratch, &mut mesh, around);
        if mesh.indices.is_empty() {
            return SurfaceMesh::default();
        }
        finish(samples, &mut mesh, ground);
        mesh
    })
}

const ROW: usize = POINTS;
const LAYER: usize = POINTS * POINTS;
const CORNER_STEPS: [usize; 8] = [
    0,
    1,
    ROW,
    ROW + 1,
    LAYER,
    LAYER + 1,
    LAYER + ROW,
    LAYER + ROW + 1,
];

fn find_vertices(
    samples: &Samples,
    plain: Option<&Plain<'_>>,
    scratch: &mut Scratch,
    mesh: &mut SurfaceMesh,
    normals: &mut Vec<Vec3>,
) {
    let distance = &samples.distance;
    for y in 0..CELLS {
        for z in 0..CELLS {
            let base = y * LAYER + z * ROW;
            let rows = [
                &distance[base..base + POINTS],
                &distance[base + ROW..base + ROW + POINTS],
                &distance[base + LAYER..base + LAYER + POINTS],
                &distance[base + LAYER + ROW..base + LAYER + ROW + POINTS],
            ];
            let solid = |x: usize| rows.iter().filter(|row| row[x] < 0.0).count();
            let mut before = solid(0);
            for x in 0..CELLS {
                let after = solid(x + 1);
                let count = before + after;
                before = after;
                if count == 0 || count == 8 {
                    continue;
                }
                let corners = CORNER_STEPS.map(|step| distance[base + x + step]);
                let Some((step, normal)) = crossing(&corners) else {
                    continue;
                };
                let cell = IVec3::new(x as i32, y as i32, z as i32);
                let normal = plain.map_or(normal, |plain| plain.soften(normal, cell, 1, step));
                let position = cell * FRACTION as i32 + step;
                mesh.vertices.push(SurfaceVertex {
                    position: position.to_array().map(|axis| axis as u16),
                    normal: to_octahedral(normal),
                    ..SurfaceVertex::default()
                });
                normals.push(normal);
                scratch.cells.push(cell);
                scratch.vertex[cell_index(cell)] = mesh.vertices.len() as u16;
            }
        }
    }
}

fn find_parents(
    samples: &Samples,
    plain: Option<&Plain<'_>>,
    scratch: &Scratch,
    mesh: &mut SurfaceMesh,
    normals: &[Vec3],
) {
    for index in 0..mesh.vertices.len() {
        let low = scratch.cells[index] / 2 * 2;
        let first = CORNERS
            .iter()
            .map(|corner| scratch.vertex[cell_index(low + *corner)])
            .filter(|vertex| *vertex != 0)
            .min()
            .expect("the vertex itself") as usize
            - 1;
        if first < index {
            let known = mesh.vertices[first];
            let vertex = &mut mesh.vertices[index];
            vertex.parent = known.parent;
            vertex.parent_normal = known.parent_normal;
            continue;
        }
        let corners = CORNERS.map(|corner| samples.get(low + corner * 2));
        let coarser = crossing(&corners).map(|(step, normal)| {
            let normal = plain.map_or(normal, |plain| plain.soften(normal, low, 2, step));
            (step, normal)
        });
        let (step, normal) = coarser.unwrap_or_else(|| {
            let mut at = Vec3::ZERO;
            let mut normal = Vec3::ZERO;
            let mut count = 0.0;
            for corner in CORNERS {
                let vertex = scratch.vertex[cell_index(low + corner)];
                if vertex != 0 {
                    let vertex = vertex as usize - 1;
                    let position = mesh.vertices[vertex].position.map(f32::from);
                    at += Vec3::from_array(position) - low.as_vec3() * FRACTION;
                    normal += normals[vertex];
                    count += 1.0;
                }
            }
            (
                (at / count * 0.5).round().as_ivec3(),
                normal.normalize_or(Vec3::Y),
            )
        });
        let vertex = &mut mesh.vertices[index];
        vertex.parent = step.x as u32 | (step.y as u32) << 10 | (step.z as u32) << 20;
        vertex.parent_normal = to_octahedral(normal);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Settles {
    Away,
    Whole,
    Folded,
}

fn settles(samples: &Samples, cell: IVec3, along: IVec3) -> Settles {
    let coarser = cell / 2 * 2;
    let solid = |at: IVec3| samples.get(at) < 0.0;
    if (cell - coarser) * (IVec3::ONE - along) != IVec3::ZERO {
        Settles::Away
    } else if solid(coarser) == solid(coarser + along * 2) {
        Settles::Folded
    } else {
        Settles::Whole
    }
}

fn corners_up(
    samples: &Samples,
    around: &mut impl FnMut(IVec3, IVec3, i32) -> Samples,
    cell: IVec3,
    (along, b, d): (IVec3, IVec3, IVec3),
    up: u32,
) -> Option<[Vec3; 4]> {
    let step = 1 << up;
    let first = samples.origin / samples.stride;
    let low = ((first + cell).div_euclid(IVec3::splat(step)) - b - d) * step - first;
    let size = IVec3::splat(3) - along;
    let last = low + (size - 1) * step;
    let held = low.min_element() >= 0 && last.max_element() < POINTS as i32;
    let taken = (!held).then(|| {
        let origin = samples.origin + low * samples.stride;
        around(origin, size, samples.stride * step)
    });
    let at = |point: IVec3| match &taken {
        Some(taken) => taken.get(point),
        None => samples.get(low + point * step),
    };
    let corner = |cell: IVec3| {
        let (step, _) = crossing(&CORNERS.map(|corner| at(cell + corner)))?;
        Some(cell.as_vec3() + step.as_vec3() / FRACTION)
    };
    Some([corner(IVec3::ZERO)?, corner(b)?, corner(b + d)?, corner(d)?])
}

fn find_triangles(
    samples: &Samples,
    scratch: &Scratch,
    mesh: &mut SurfaceMesh,
    mut around: impl FnMut(IVec3, IVec3, i32) -> Samples,
) {
    let inside = BEFORE..CELLS as i32;
    let first = samples.origin / samples.stride;
    let highest = u32::from(LEVELS - 1).saturating_sub(samples.stride.trailing_zeros());
    let coarsest = |cell: IVec3, along: IVec3| {
        let at = (first + cell) * (IVec3::ONE - along);
        (at.x | at.y | at.z).trailing_zeros().min(highest)
    };
    const AXES: [(IVec3, IVec3, IVec3); 3] = [
        (IVec3::X, IVec3::Y, IVec3::Z),
        (IVec3::Y, IVec3::Z, IVec3::X),
        (IVec3::Z, IVec3::X, IVec3::Y),
    ];
    for cell in &scratch.cells {
        if ![cell.x, cell.y, cell.z]
            .iter()
            .all(|axis| inside.contains(axis))
        {
            continue;
        }
        let from = samples.get(*cell);
        for (along, u, v) in AXES {
            let to = samples.get(*cell + along);
            if (from < 0.0) == (to < 0.0) {
                continue;
            }
            let corner = |at: IVec3| scratch.vertex[cell_index(at)];
            let quad = [
                corner(*cell - u - v),
                corner(*cell - v),
                corner(*cell),
                corner(*cell - u),
            ];
            if quad.contains(&0) {
                continue;
            }
            let mut quad = quad.map(|vertex| vertex - 1);
            let settles = settles(samples, *cell, along);
            if settles == Settles::Folded && mesh.vertices.len() + 4 < usize::from(u16::MAX) {
                let place = quad
                    .map(|vertex| mesh.vertices[vertex as usize].parent_cells())
                    .iter()
                    .sum::<Vec3>()
                    * 0.25;
                quad = quad.map(|vertex| {
                    let mut own = mesh.vertices[vertex as usize];
                    own.fold(place);
                    mesh.vertices.push(own);
                    mesh.vertices.len() as u16 - 1
                });
            }
            let [a, b, c, d] = quad;
            let (b, d) = if from < 0.0 { (b, d) } else { (d, b) };
            let point = |vertex: u16| &mesh.vertices[vertex as usize];
            let corners = match (coarsest(*cell, along), settles) {
                (0, _) => Some([a, b, c, d].map(|v| point(v).cells())),
                (1, Settles::Whole) => Some([a, b, c, d].map(|v| point(v).parent_cells())),
                (up, _) => {
                    let (b, d) = if from < 0.0 { (u, v) } else { (v, u) };
                    corners_up(samples, &mut around, *cell, (along, b, d), up)
                }
            };
            let split =
                corners.is_none_or(|[a, b, c, d]| a.distance_squared(c) <= b.distance_squared(d));
            mesh.indices.extend(if split {
                [a, b, c, a, c, d]
            } else {
                [b, c, d, b, d, a]
            });
        }
    }
}

fn finish(samples: &Samples, mesh: &mut SurfaceMesh, mut ground: impl FnMut(Vec3, bool) -> Ground) {
    let mut place = vec![u16::MAX; mesh.vertices.len()];
    let mut kept = Vec::with_capacity(mesh.vertices.len());
    for index in &mut mesh.indices {
        let slot = &mut place[*index as usize];
        if *slot == u16::MAX {
            *slot = kept.len() as u16;
            kept.push(mesh.vertices[*index as usize]);
        }
        *index = *slot;
    }
    mesh.vertices = kept;
    let cell = samples.stride as f32 * QUARTER;
    let origin = samples.position(IVec3::splat(BEFORE));
    (mesh.min, mesh.max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    let mut made: Vec<[Ground; 2]> = Vec::with_capacity(mesh.vertices.len());
    let mut parents: Vec<(Vec3, Ground)> = Vec::new();
    for vertex in &mesh.vertices {
        let point = origin + vertex.cells() * cell;
        let parent = origin + vertex.parent_cells() * cell;
        mesh.min = mesh.min.min(point).min(parent);
        mesh.max = mesh.max.max(point).max(parent);
        let known = parents.iter().rev().take(64).find(|(at, _)| *at == parent);
        let coarser = match known {
            Some((_, ground)) => *ground,
            None => {
                let found = ground(parent, true);
                parents.push((parent, found));
                found
            }
        };
        made.push([ground(point, false), coarser]);
    }
    share_materials(mesh, &made);
}

const LEAST_SHARE: f32 = 0.02;

fn share_materials(mesh: &mut SurfaceMesh, ground: &[[Ground; 2]]) {
    const NONE: u16 = u16::MAX;
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    let vertices = std::mem::take(&mut mesh.vertices);
    let mut first = vec![NONE; vertices.len()];
    let mut next: Vec<u16> = Vec::with_capacity(vertices.len());
    let mut made: Vec<SurfaceVertex> = Vec::with_capacity(vertices.len());
    for triangle in mesh.indices.as_chunks_mut::<3>().0 {
        let mut found: [(u8, f32); 8] = [(KEEP_MATERIAL, 0.0); 8];
        for corner in *triangle {
            for ground in &ground[corner as usize] {
                for (material, share) in ground.mix.parts() {
                    if share < LEAST_SHARE {
                        continue;
                    }
                    let slot = found
                        .iter()
                        .position(|(known, held)| *known == material || *held == 0.0);
                    if let Some(slot) = slot {
                        found[slot] = (material, found[slot].1 + share);
                    }
                }
            }
        }
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut wanted = [KEEP_MATERIAL; 4];
        for (slot, (material, _)) in wanted.iter_mut().zip(found) {
            *slot = material;
        }
        wanted.sort_unstable();
        let mut list = None;
        for corner in *triangle {
            let mut copy = first[corner as usize];
            while list.is_none() && copy != NONE {
                let known = made[copy as usize].materials;
                if wanted
                    .iter()
                    .all(|material| *material == KEEP_MATERIAL || known.contains(material))
                {
                    list = Some(known);
                }
                copy = next[copy as usize];
            }
        }
        let list = list.unwrap_or(wanted);
        for corner in triangle {
            let vertex = *corner as usize;
            let mut copy = first[vertex];
            while copy != NONE && made[copy as usize].materials != list {
                copy = next[copy as usize];
            }
            if copy == NONE && made.len() >= usize::from(NONE) {
                copy = first[vertex].min(NONE - 1);
            } else if copy == NONE {
                copy = made.len() as u16;
                let [own, parent] = &ground[vertex];
                let mut new = SurfaceVertex {
                    materials: list,
                    traits: [own.flow, own.sediment, parent.flow, parent.sediment].map(byte),
                    ..vertices[vertex]
                };
                new.set_shares(shares(own, list), shares(parent, list));
                made.push(new);
                next.push(first[vertex]);
                first[vertex] = copy;
            }
            *corner = copy;
        }
    }
    mesh.vertices = made;
}

fn shares(ground: &Ground, list: [u8; 4]) -> [u8; 4] {
    let amounts = list.map(|material| {
        if material == KEEP_MATERIAL {
            0.0
        } else {
            ground.mix.amount(material)
        }
    });
    let total: f32 = amounts.iter().sum();
    if total <= 0.0 {
        return [255, 0, 0, 0];
    }
    let mut end = 0.0;
    let mut before = 0;
    amounts.map(|amount| {
        end += amount / total * 255.0;
        let upto = end.round() as u8;
        let share = upto - before;
        before = upto;
        share
    })
}

const WALL: f32 = 24.0;

pub fn surface_spans(field: &TerrainField, min: Vec2, max: Vec2) -> Vec<(f32, f32)> {
    let mut spans = Vec::new();
    let (low, high) = (
        Vec3::new(min.x, f32::NEG_INFINITY, min.y),
        Vec3::new(max.x, f32::INFINITY, max.y),
    );
    let lean = 2.0 * HEIGHT_CELL;
    let features = field.features().over(low - lean, high + lean);
    let stamps = features.iter().filter_map(|feature| match &feature.kind {
        FeatureKind::Stamp(stamp) => Some(Laid::new(stamp)),
        _ => None,
    });
    let mut ground = landscape_span(field, min, max, |range| {
        stamps.clone().fold(range, |range, stamp| {
            stamped_range(&stamp, min - lean, max + lean, range)
        })
    });
    for feature in &features {
        let (from, to) = feature.bounds();
        if from.x > high.x || to.x < low.x || from.z > high.z || to.z < low.z {
            continue;
        }
        match &feature.kind {
            FeatureKind::Ribbon(ribbon) => match ribbon.mode {
                RibbonMode::Paint => {}
                RibbonMode::Tunnel => spans.push((from.y, to.y)),
                _ => {
                    ribbon.stretches_in(low, high, |stretch| {
                        let (a, b) = (&stretch.from, &stretch.to);
                        let deep = if ribbon.mode == RibbonMode::Carve {
                            a.depth.max(b.depth)
                        } else {
                            0.0
                        };
                        let (a, b) = (a.position.y, b.position.y);
                        let span = (a.min(b) - deep, a.max(b));
                        ground = Some(ground.map_or(span, |g| (g.0.min(span.0), g.1.max(span.1))));
                    });
                }
            },
            FeatureKind::Stamp(_) => {}
            FeatureKind::Solid { .. } => spans.push((from.y, to.y)),
        }
    }
    spans.extend(ground);
    let coarsest = Vec3::splat(BRICK_CELLS[BRICK_CELLS.len() - 1]);
    for (_, level, at, brick) in field.bricks_in(low - coarsest, high + coarsest) {
        let cell = BRICK_CELLS[level];
        let side = BRICK_SIDE as f32 * cell;
        let corner = at.as_vec3() * side;
        if (corner - cell).cmpgt(high).any() || (corner + side).cmplt(low).any() {
            continue;
        }
        let bottom = corner.y;
        let settled = |offset: i16| {
            let offset = f32::from(offset).abs() / STEPS_PER_METRE;
            offset == 0.0 || offset >= BRICK_BANDS[level] * 2.0
        };
        if !brick.uniform().is_some_and(|(offset, _)| settled(offset)) {
            spans.push((bottom - cell, bottom + side));
        }
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(spans.len());
    for (low, high) in spans {
        match out.last_mut() {
            Some(last) if low <= last.1 => last.1 = last.1.max(high),
            _ => out.push((low, high)),
        }
    }
    out
}

fn landscape_span(
    field: &TerrainField,
    min: Vec2,
    max: Vec2,
    shape: impl Fn((f32, f32)) -> (f32, f32),
) -> Option<(f32, f32)> {
    fn cover(
        min: Vec2,
        max: Vec2,
        cell: f32,
        part: impl Fn(IVec2, IVec2) -> Option<(f32, f32)>,
        whole: impl Fn(IVec2) -> Option<(f32, f32)>,
        shape: impl Fn((f32, f32)) -> (f32, f32),
    ) -> Option<(f32, f32)> {
        let square = RANGE_SIDE as f32 * cell;
        let across = IVec2::splat(TILE_SIDE / RANGE_SIDE);
        let low = ((min - 2.0 * cell) / square).floor().as_ivec2();
        let high = ((max + 2.0 * cell) / square).floor().as_ivec2();
        let mut out: Option<(f32, f32)> = None;
        let mut add = |range: Option<(f32, f32)>| {
            if let Some((bottom, top)) = range {
                out = Some(out.map_or((bottom, top), |o| (o.0.min(bottom), o.1.max(top))));
            }
        };
        let (first, last) = (low.div_euclid(across), high.div_euclid(across));
        for z in first.y..=last.y {
            for x in first.x..=last.x {
                let tile = IVec2::new(x, z);
                let from = (low - tile * across).max(IVec2::ZERO);
                let to = (high - tile * across).min(across - 1);
                if from == IVec2::ZERO && to == across - 1 {
                    add(whole(tile));
                    continue;
                }
                for sz in from.y..=to.y {
                    for sx in from.x..=to.x {
                        add(part(tile, IVec2::new(sx, sz)));
                    }
                }
            }
        }
        out.map(shape).map(|(bottom, top)| {
            let swing = (top - bottom) * 0.15;
            (bottom - swing, top + swing)
        })
    }
    let ends = Cell::new(false);
    let (bottom, top) = cover(
        min,
        max,
        HEIGHT_CELL,
        |tile, square| {
            let tile = field.height_tile(tile.x, tile.y);
            ends.set(ends.get() || tile.is_none_or(|tile| tile.has_gap(square)));
            tile?.range(square)
        },
        |tile| {
            let tile = field.height_tile(tile.x, tile.y);
            ends.set(ends.get() || tile.is_none_or(|tile| tile.has_gaps()));
            tile?.whole_range()
        },
        shape,
    )?;
    let bottom = if ends.get() { bottom - WALL } else { bottom };
    let rugged = if top - bottom > 0.6 {
        rugged_reach(field)
    } else {
        0.0
    };
    let offsets = cover(
        min,
        max,
        OFFSET_CELL,
        |tile, square| Some(field.offset_tile(tile.x, tile.y)?.range(square)),
        |tile| Some(field.offset_tile(tile.x, tile.y)?.whole_range()),
        |range| range,
    )
    .unwrap_or((0.0, 0.0));
    Some((
        bottom + offsets.0.min(0.0) - rugged,
        top + offsets.1.max(0.0) + rugged,
    ))
}

pub fn triangles(id: ChunkId, mesh: &SurfaceMesh) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let (origin, cell) = (id.origin(), ChunkId::cell(id.level));
    (
        mesh.vertices
            .iter()
            .map(|vertex| origin + vertex.cells() * cell)
            .collect(),
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| triangle.map(u32::from))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
