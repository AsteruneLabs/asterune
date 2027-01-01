use std::rc::Rc;

use crate::mesh::blades::Blades;
use crate::mesh::crown::Crown;
use crate::mesh::{Vertex, simplify};
use crate::render::geometry::mesh::Geometry;
use crate::render::gfx::Gfx;

const LOD_STEPS: [(f32, f32); 3] = [(0.5, 0.004), (0.25, 0.012), (0.12, 0.03)];
const CROWN_ERROR: f32 = 3.0;
const LOD_MIN_TRIANGLES: usize = 256;
const LOD_MIN_SAVING: f32 = 0.2;
const LOD_SCREEN_SIZES: [f32; 3] = [0.2, 0.08, 0.03];
const LOD_WELD_COS: f32 = 0.9;
pub(crate) const LOD_FADE_SECONDS: f32 = 0.35;

const BLADE_STEPS: [f32; 4] = [0.5, 0.25, 0.125, 0.0625];

const FAR_SHADOW_SURFACE: f32 = 0.5;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodIndices {
    pub levels: Vec<LodLevel>,
    pub far_shadow: Option<LodLevel>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodLevel {
    pub indices: Vec<u32>,
    pub vertices: Vec<Vertex>,
}

impl From<Vec<u32>> for LodLevel {
    fn from(indices: Vec<u32>) -> Self {
        Self {
            indices,
            vertices: Vec::new(),
        }
    }
}

impl LodLevel {
    fn upload(
        &self,
        gfx: &Gfx,
        full: &Rc<Geometry>,
        vertices: &[Vertex],
        error: f32,
    ) -> Rc<Geometry> {
        if self.vertices.is_empty() {
            Geometry::with_indices(gfx, full, vertices, &self.indices, error)
        } else {
            Geometry::instead_of(gfx, full, &self.vertices, &self.indices, error)
        }
    }
}

impl LodIndices {
    pub fn is_empty(&self) -> bool {
        self.levels.is_empty() && self.far_shadow.is_none()
    }

    pub fn bytes(&self) -> usize {
        self.levels
            .iter()
            .chain(&self.far_shadow)
            .map(|level| size_of_val(&*level.indices) + size_of_val(&*level.vertices))
            .sum()
    }
}

impl From<Vec<Vec<u32>>> for LodIndices {
    fn from(levels: Vec<Vec<u32>>) -> Self {
        Self {
            levels: levels.into_iter().map(LodLevel::from).collect(),
            far_shadow: None,
        }
    }
}

pub struct MeshLods {
    levels: Vec<Rc<Geometry>>,
    far_shadow: Option<Rc<Geometry>>,
}

impl MeshLods {
    pub fn build(
        gfx: &Gfx,
        full: Rc<Geometry>,
        vertices: &[Vertex],
        indices: &[u32],
        uv_seams: bool,
        drawn_from_behind: bool,
    ) -> Rc<Self> {
        let made = lod_indices(vertices, indices, uv_seams, drawn_from_behind);
        Self::upload(gfx, full, vertices, &made)
    }

    pub fn upload(
        gfx: &Gfx,
        full: Rc<Geometry>,
        vertices: &[Vertex],
        made: &LodIndices,
    ) -> Rc<Self> {
        let mut uploaded = vec![Rc::clone(&full)];
        for (step, level) in made.levels.iter().enumerate() {
            let error = LOD_STEPS[step.min(LOD_STEPS.len() - 1)].1;
            uploaded.push(if level.indices.is_empty() {
                Rc::clone(&uploaded[step])
            } else {
                level.upload(gfx, &full, vertices, error)
            });
        }
        let last_error = LOD_STEPS[LOD_STEPS.len() - 1].1;
        Rc::new(Self {
            levels: uploaded,
            far_shadow: made
                .far_shadow
                .as_ref()
                .map(|level| level.upload(gfx, &full, vertices, last_error)),
        })
    }

    pub fn far_shadow(&self) -> Option<&Rc<Geometry>> {
        self.far_shadow.as_ref()
    }

    #[cfg(feature = "render-shadows")]
    pub(super) fn caster(&self, error: f32, pictured: bool) -> Option<&Rc<Geometry>> {
        self.far_shadow
            .iter()
            .filter(|_| pictured)
            .chain(self.levels.iter().rev())
            .find(|level| level.lod_error <= error)
    }

    pub fn level(&self, index: usize) -> &Rc<Geometry> {
        &self.levels[index.min(self.levels.len() - 1)]
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }
}

pub fn lod_indices(
    vertices: &[Vertex],
    indices: &[u32],
    uv_seams: bool,
    drawn_from_behind: bool,
) -> LodIndices {
    if let Some(crown) = Crown::of(vertices, indices, drawn_from_behind) {
        return crown_levels(&crown, indices.len() / 3, mesh_radius(vertices));
    }
    let levels = simplified_levels(vertices, indices, uv_seams);
    let simplest = levels.last().map_or(indices, Vec::as_slice);
    let far_shadow = (simplest.len() / 3 >= LOD_MIN_TRIANGLES)
        .then(|| largest_pieces(vertices, simplest, FAR_SHADOW_SURFACE))
        .filter(|kept| (kept.len() as f32) < simplest.len() as f32 * (1.0 - LOD_MIN_SAVING));
    LodIndices {
        far_shadow: far_shadow.map(LodLevel::from),
        ..levels.into()
    }
}

fn crown_levels(crown: &Crown<'_>, triangles: usize, radius: f32) -> LodIndices {
    let level = |share: f32, error: f32| {
        let target = (triangles as f32 * share) as usize;
        let (vertices, indices) = crown.level(target, radius * error * CROWN_ERROR);
        LodLevel { indices, vertices }
    };
    if triangles < LOD_MIN_TRIANGLES {
        return LodIndices::default();
    }
    let (simplest, error) = LOD_STEPS[LOD_STEPS.len() - 1];
    LodIndices {
        levels: LOD_STEPS
            .iter()
            .map(|(share, error)| level(*share, *error))
            .collect(),
        far_shadow: Some(level(simplest * FAR_SHADOW_SURFACE, error)),
    }
}

fn mesh_radius(vertices: &[Vertex]) -> f32 {
    let (low, high) = vertices.iter().fold(
        (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN)),
        |(low, high), vertex| {
            let position = glam::Vec3::from_array(vertex.position);
            (low.min(position), high.max(position))
        },
    );
    ((high - low).length() * 0.5).max(1e-3)
}

fn largest_pieces(vertices: &[Vertex], indices: &[u32], share: f32) -> Vec<u32> {
    let mut at_position: rustc_hash::FxHashMap<[u32; 3], u32> = Default::default();
    let places: Vec<u32> = indices
        .iter()
        .map(|&index| {
            let next = at_position.len() as u32;
            let position = vertices[index as usize].position.map(f32::to_bits);
            *at_position.entry(position).or_insert(next)
        })
        .collect();
    let mut parent: Vec<u32> = (0..at_position.len() as u32).collect();
    fn root(parent: &mut [u32], mut place: u32) -> u32 {
        while parent[place as usize] != place {
            parent[place as usize] = parent[parent[place as usize] as usize];
            place = parent[place as usize];
        }
        place
    }
    for corners in places.as_chunks::<3>().0 {
        let first = root(&mut parent, corners[0]);
        for &corner in &corners[1..] {
            let other = root(&mut parent, corner);
            parent[other as usize] = first;
        }
    }
    let mut seen: rustc_hash::FxHashSet<[u32; 3]> = Default::default();
    let mut pieces: rustc_hash::FxHashMap<u32, (f32, Vec<u32>)> = Default::default();
    for (corners, triangle) in places
        .as_chunks::<3>()
        .0
        .iter()
        .zip(indices.as_chunks::<3>().0)
    {
        let mut sorted = *corners;
        sorted.sort_unstable();
        if !seen.insert(sorted) {
            continue;
        }
        let [a, b, c] =
            triangle.map(|index| glam::Vec3::from_array(vertices[index as usize].position));
        let piece = pieces.entry(root(&mut parent, corners[0])).or_default();
        piece.0 += (b - a).cross(c - a).length() * 0.5;
        piece.1.extend_from_slice(triangle);
    }
    let whole: f32 = pieces.values().map(|(area, _)| area).sum();
    let mut pieces: Vec<(f32, Vec<u32>)> = pieces.into_values().collect();
    pieces.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut held = 0.0;
    let mut kept = Vec::new();
    for (area, triangles) in pieces {
        if held >= whole * share {
            break;
        }
        held += area;
        kept.extend(triangles);
    }
    kept
}

fn simplified_levels(vertices: &[Vertex], indices: &[u32], uv_seams: bool) -> Vec<Vec<u32>> {
    let mut levels = Vec::new();
    let triangles = indices.len() / 3;
    if triangles < LOD_MIN_TRIANGLES || vertices.is_empty() {
        return levels;
    }
    let mut at_position: rustc_hash::FxHashMap<[u32; 3], u32> =
        rustc_hash::FxHashMap::with_capacity_and_hasher(vertices.len(), Default::default());
    let mut next = vec![u32::MAX; vertices.len()];
    let welded: Vec<u32> = (0..vertices.len() as u32)
        .map(|index| {
            let vertex = &vertices[index as usize];
            let normal = glam::Vec3::from_array(vertex.normal);
            let head = at_position
                .entry(vertex.position.map(f32::to_bits))
                .or_insert(index);
            if *head == index {
                return index;
            }
            let mut copy = *head;
            loop {
                let other = &vertices[copy as usize];
                if glam::Vec3::from_array(other.normal).dot(normal) >= LOD_WELD_COS
                    && (!uv_seams || other.uv == vertex.uv)
                {
                    return copy;
                }
                if next[copy as usize] == u32::MAX {
                    next[copy as usize] = index;
                    return index;
                }
                copy = next[copy as usize];
            }
        })
        .collect();
    let indices: Vec<u32> = indices
        .iter()
        .map(|&index| welded[index as usize])
        .collect();
    let radius = mesh_radius(vertices);
    let mut previous = triangles;
    let mut source = indices;
    for (ratio, error) in LOD_STEPS {
        let target = ((triangles as f32) * ratio) as usize;
        let simplified = simplify::simplify(vertices, &source, target.max(4), radius * error);
        let count = simplified.len() / 3;
        if count == 0 || (count as f32) > previous as f32 * (1.0 - LOD_MIN_SAVING) {
            levels.push(Vec::new());
            continue;
        }
        previous = count;
        source = simplified.clone();
        levels.push(simplified);
    }
    levels.truncate(
        levels
            .iter()
            .rposition(|level| !level.is_empty())
            .map_or(0, |last| last + 1),
    );
    levels
}

pub fn lod_reach(radius: f32, level: usize, levels: usize) -> (f32, f32) {
    let until = |level: usize| (radius / LOD_SCREEN_SIZES[level]).powi(2);
    (
        if level == 0 { -1.0 } else { until(level - 1) },
        if level + 1 >= levels.min(LOD_SCREEN_SIZES.len() + 1) {
            f32::INFINITY
        } else {
            until(level)
        },
    )
}

pub fn lod_level(radius: f32, distance: f32, fov_y: f32, levels: usize) -> usize {
    let size = radius / (distance.max(1e-3) * (fov_y * 0.5).tan().max(1e-3));
    LOD_SCREEN_SIZES
        .iter()
        .take(levels.saturating_sub(1))
        .filter(|threshold| size < **threshold)
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RangeFade {
    Whole,
    Fading(f32),
    Gone,
}

pub fn range_fade(distance: f32, range: f32) -> RangeFade {
    if range <= 0.0 {
        return RangeFade::Whole;
    }
    let start = range * 0.9;
    if distance <= start {
        RangeFade::Whole
    } else if distance >= range {
        RangeFade::Gone
    } else {
        RangeFade::Fading((distance - start) / (range - start))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodState {
    pub level: usize,
    pub from: Option<usize>,
    pub elapsed: f32,
}

impl LodState {
    pub fn new(level: usize) -> Self {
        Self {
            level,
            from: None,
            elapsed: 0.0,
        }
    }

    pub fn step(&mut self, wanted: usize, seconds: f32) {
        if let Some(from) = self.from {
            if wanted == from {
                self.elapsed = (self.elapsed - seconds.max(0.0)).max(0.0);
                if self.elapsed == 0.0 {
                    *self = Self::new(from);
                }
            } else {
                self.elapsed += seconds.max(0.0);
                if self.elapsed >= LOD_FADE_SECONDS {
                    self.from = None;
                }
            }
            return;
        }
        if wanted != self.level {
            self.from = Some(self.level);
            self.level = wanted;
            self.elapsed = 0.0;
        }
    }

    pub fn share(&self) -> f32 {
        if self.from.is_none() {
            return 1.0;
        }
        let t = (self.elapsed / LOD_FADE_SECONDS).clamp(0.0, 1.0);
        (t * t * (3.0 - 2.0 * t)).max(0.001)
    }
}

#[derive(Clone)]
pub struct EntityLevel {
    pub geometry: Rc<Geometry>,
    pub finest: Option<f32>,
}

impl From<Rc<Geometry>> for EntityLevel {
    fn from(geometry: Rc<Geometry>) -> Self {
        Self {
            geometry,
            finest: None,
        }
    }
}

pub fn entity_mesh_levels(
    gfx: &Gfx,
    baked: &asterune_runtime::instance::BakedGeometry,
    pictured: bool,
) -> Vec<EntityLevel> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Weak;
    type Levels = HashMap<(usize, u64, bool), Vec<(Weak<Geometry>, Option<f32>)>>;
    thread_local! {
        static LEVELS: RefCell<Levels> = RefCell::new(HashMap::new());
    }
    let key = (std::ptr::from_ref(gfx) as usize, baked.key, pictured);
    if let Some(kept) = LEVELS.with(|levels| {
        let levels = levels.borrow();
        let kept = levels.get(&key)?.iter();
        kept.map(|(geometry, finest)| {
            Some(EntityLevel {
                geometry: geometry.upgrade()?,
                finest: *finest,
            })
        })
        .collect()
    }) {
        return kept;
    }
    let mut vertices: Vec<Vertex> = baked
        .vertices
        .iter()
        .map(|vertex| Vertex {
            position: vertex.position,
            normal: vertex.normal,
            uv: vertex.uv,
            color: Vertex::linear_color(vertex.color),
            ..Vertex::PLAIN
        })
        .collect();
    let mut indices = baked.indices.clone();
    crate::mesh::compact::compact(&mut vertices, &mut indices);
    let full = Geometry::new(gfx, &vertices, &indices);
    let made: Vec<EntityLevel> = if let Some(grass) = Blades::of(&vertices, &indices) {
        let far = BLADE_STEPS.iter().map_while(|share| {
            let (vertices, indices) = grass.level(*share)?;
            Some(EntityLevel {
                geometry: Geometry::new(gfx, &vertices, &indices),
                finest: Some(grass.width() / share),
            })
        });
        std::iter::once(full.into()).chain(far).collect()
    } else {
        let lods = MeshLods::build(gfx, full, &vertices, &indices, pictured, true);
        let coarse = lods.level(2);
        let mut made = vec![Rc::clone(lods.level(0)).into()];
        made.extend((!Rc::ptr_eq(coarse, lods.level(0))).then(|| Rc::clone(coarse).into()));
        made
    };
    LEVELS.with(|levels| {
        let mut levels = levels.borrow_mut();
        levels.retain(|_, kept| kept.iter().any(|(level, _)| level.strong_count() > 0));
        let kept = made.iter();
        levels.insert(
            key,
            kept.map(|level| (Rc::downgrade(&level.geometry), level.finest))
                .collect(),
        );
    });
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "render-shadows")]
    use crate::render::GpuMesh;

    #[test]
    fn uploaded_lods_share_vertex_storage_and_bounds() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let full = Geometry::new(&gfx, &vertices, &indices);
        let lods = MeshLods::upload(
            &gfx,
            full.clone(),
            &vertices,
            &vec![indices[..18].to_vec()].into(),
        );
        assert_eq!(lods.level_count(), 2);
        assert_eq!(lods.level(0).vbuf, lods.level(1).vbuf);
        assert_ne!(lods.level(0).ibuf, lods.level(1).ibuf);
        assert_eq!(lods.level(1).index_count, 18);
        assert_eq!(lods.level(0).local_sphere(), lods.level(1).local_sphere());
        drop(full);
        assert_eq!(lods.level(1).vertex_count as usize, vertices.len());
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn shadow_caster_uses_coarsest_subtexel_lod() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let made = vec![
            indices[..24].to_vec(),
            indices[..18].to_vec(),
            indices[..12].to_vec(),
        ];
        let full = Geometry::new(&gfx, &vertices, &indices);
        let lods = MeshLods::upload(&gfx, full, &vertices, &made.into());
        assert_eq!(lods.level_count(), 4);
        let mut mesh = GpuMesh::new(
            &gfx,
            Rc::clone(lods.level(0)),
            None,
            [1.0; 4],
            [1.0; 2],
            false,
            0,
        );
        mesh.write_model(&gfx, glam::Mat4::from_scale(glam::Vec3::splat(40.0)));
        assert_eq!(mesh.caster(10.0).index_count, 36, "no levels known");
        mesh.levels = Some(Rc::clone(&lods));
        let cast =
            |mesh: &GpuMesh| [0.3, 0.9, 2.3, 2.5].map(|texel| mesh.caster(texel).index_count);
        assert_eq!(cast(&mesh), [36, 24, 18, 12]);
        mesh.geometry = Rc::clone(lods.level(2));
        assert_eq!(cast(&mesh), [18, 18, 18, 12], "none finer than is drawn");
        mesh.pictured = true;
        mesh.set_surface_maps(&gfx, None, None, None, None, 2 << 6);
        let leaves = cast(&mesh);
        mesh.geometry = Rc::clone(lods.level(0));
        assert_eq!(
            cast(&mesh),
            leaves,
            "the crown stays in the same shadow map"
        );
    }

    #[cfg(feature = "render-shadows")]
    #[test]
    fn caster_revision_tracks_transform_not_appearance() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let geometry = Geometry::new(&gfx, &vertices, &indices);
        let mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        let place = glam::Mat4::from_translation(glam::Vec3::X);
        mesh.write_model(&gfx, place);
        mesh.write_model(&gfx, place);
        let (cast, seen) = (mesh.caster_revision.get(), mesh.shadow_revision.get());
        mesh.set_lod_fade(0.4);
        mesh.rewrite(&gfx);
        assert_ne!(mesh.shadow_revision.get(), seen);
        assert_eq!(mesh.caster_revision.get(), cast);
        mesh.write_model(&gfx, glam::Mat4::from_translation(glam::Vec3::Y));
        assert_ne!(mesh.caster_revision.get(), cast);
    }

    #[test]
    fn lod_level_increases_with_distance() {
        let fov = 70_f32.to_radians();
        assert_eq!(lod_level(2.0, 5.0, fov, 4), 0);
        assert_eq!(lod_level(2.0, 20.0, fov, 4), 1);
        assert_eq!(lod_level(2.0, 50.0, fov, 4), 2);
        assert_eq!(lod_level(2.0, 500.0, fov, 4), 3);
        assert_eq!(lod_level(2.0, 500.0, fov, 2), 1);
        assert_eq!(lod_level(2.0, 500.0, fov, 1), 0);
    }

    #[test]
    fn lod_reach_matches_lod_level() {
        let fov = 70_f32.to_radians();
        let spread = (fov * 0.5).tan();
        for levels in 1..=4 {
            for step in 1..400 {
                let distance = step as f32 * 0.37;
                let at = (distance * spread).powi(2);
                let within: Vec<usize> = (0..levels)
                    .filter(|level| {
                        let (above, until) = lod_reach(1.3, *level, levels);
                        above < at && at <= until
                    })
                    .collect();
                assert_eq!(within, [lod_level(1.3, distance, fov, levels)]);
            }
        }
    }

    #[test]
    fn single_side_preserves_largest_pieces() {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for leaf in 0..200 {
            let side = if leaf % 10 == 0 { 2.0 } else { 0.2 };
            for facing in [1.0, -1.0] {
                let first = vertices.len() as u32;
                for (x, z) in [(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)] {
                    vertices.push(Vertex {
                        position: [x + leaf as f32 * 3.0, 0.0, z],
                        normal: [0.0, facing, 0.0],
                        ..Vertex::PLAIN
                    });
                }
                let corners = if facing > 0.0 {
                    [0, 2, 1, 0, 3, 2]
                } else {
                    [0, 1, 2, 0, 2, 3]
                };
                indices.extend(corners.map(|corner| first + corner));
            }
        }
        let simplest = simplified_levels(&vertices, &indices, true);
        let kept = largest_pieces(&vertices, simplest.last().unwrap_or(&indices), 0.5);
        assert_eq!(kept.len(), 11 * 6);
        for triangle in kept.as_chunks::<3>().0 {
            let leaf = (vertices[triangle[0] as usize].position[0] / 3.0) as u32;
            assert_eq!(leaf % 10, 0, "leaf {leaf} is a small one");
        }
    }

    #[test]
    fn crown_lods_preserve_bounds_and_separate_vertices() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let (vertices, indices) = crate::mesh::crown::tests::cards(300);
        let made = lod_indices(&vertices, &indices, true, false);
        let counts: Vec<usize> = made.levels.iter().map(|l| l.indices.len()).collect();
        assert_eq!(counts.len(), LOD_STEPS.len());
        assert!(counts.is_sorted_by(|a, b| a > b), "{counts:?}");
        let full = Geometry::new(&gfx, &vertices, &indices);
        let lods = MeshLods::upload(&gfx, full, &[], &made);
        for level in 1..lods.level_count() {
            let geometry = lods.level(level);
            assert_ne!(geometry.vbuf, lods.level(0).vbuf);
            assert!(geometry.vertex_count < lods.level(0).vertex_count);
            assert_eq!(geometry.local_sphere(), lods.level(0).local_sphere());
        }
    }

    #[test]
    fn simplification_preserves_detached_panels() {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for pane in 0..400u32 {
            let turn =
                glam::Quat::from_rotation_y((pane / 100) as f32 * std::f32::consts::FRAC_PI_2);
            let first = vertices.len() as u32;
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let across = (pane % 10) as f32 * 2.0 - 10.0 + x;
                let up = (pane % 100 / 10) as f32 * 2.0 + y;
                vertices.push(Vertex {
                    position: (turn * glam::Vec3::new(across, up, 12.0)).to_array(),
                    normal: (turn * glam::Vec3::Z).to_array(),
                    uv: [x, y],
                    ..Vertex::PLAIN
                });
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|corner| first + corner));
        }
        let made = lod_indices(&vertices, &indices, true, true);
        assert!(made.levels.is_empty(), "{} levels", made.levels.len());
    }

    #[test]
    fn simplification_preserves_detached_studs() {
        let (vertices, indices) = crate::mesh::crown::tests::studs(400, 0.44);
        let made = lod_indices(&vertices, &indices, true, false);
        let first = made.levels.first().map(|level| &level.indices);
        let first = first.filter(|kept| !kept.is_empty()).unwrap_or(&indices);
        for (stud, corners) in vertices.as_chunks::<8>().0.iter().enumerate() {
            let own = (stud * 8 + 4) as u32..(stud * 8 + 8) as u32;
            assert!(
                first.iter().any(|index| own.contains(index)),
                "stud {stud} at {:?} is flat",
                corners[0].position
            );
        }
    }

    #[test]
    fn insufficient_savings_skip_lod_slot() {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for solid in 0..400u32 {
            let middle = glam::Vec3::new((solid % 20) as f32, 0.0, (solid / 20) as f32) * 2.0;
            let first = vertices.len() as u32;
            for axis in glam::Vec3::AXES {
                for out in [axis, -axis] {
                    vertices.push(Vertex {
                        position: (middle + out * 0.2).to_array(),
                        normal: out.to_array(),
                        ..Vertex::PLAIN
                    });
                }
            }
            for corner in 0..8u32 {
                let [x, y, z] = [corner & 1, 2 + (corner >> 1 & 1), 4 + (corner >> 2)];
                let mirrored = (corner.count_ones() & 1) == 1;
                let face = if mirrored { [x, z, y] } else { [x, y, z] };
                indices.extend(face.map(|index| first + index));
            }
        }
        let levels = lod_indices(&vertices, &indices, true, false).levels;
        let counts: Vec<usize> = levels.iter().map(|level| level.indices.len() / 3).collect();
        assert_eq!(counts, [0, 800]);
    }

    #[test]
    fn skipped_lod_falls_back_to_previous_level() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let full = Geometry::new(&gfx, &vertices, &indices);
        let made = vec![indices[..18].to_vec(), vec![], indices[..6].to_vec()];
        let lods = MeshLods::upload(&gfx, full, &vertices, &made.into());
        assert_eq!(lods.level_count(), 4);
        assert!(Rc::ptr_eq(lods.level(2), lods.level(1)));
        assert_eq!([1, 3].map(|level| lods.level(level).index_count), [18, 6]);
    }

    #[test]
    fn unwelded_mesh_lod_levels() {
        let n = 24;
        let point = |x: u32, z: u32| {
            let (x, z) = (x as f32, z as f32);
            [x, ((x * 0.3).sin() + (z * 0.2).cos()) * 0.4, z]
        };
        let mut vertices = Vec::new();
        for y in 0..n {
            for x in 0..n {
                for corner in [
                    (x, y),
                    (x, y + 1),
                    (x + 1, y),
                    (x + 1, y),
                    (x, y + 1),
                    (x + 1, y + 1),
                ] {
                    let lean = (vertices.len() % 7) as f32 * 0.01;
                    vertices.push(Vertex {
                        position: point(corner.0, corner.1),
                        normal: glam::Vec3::new(lean, 1.0, 0.0).normalize().to_array(),
                        uv: [corner.0 as f32, corner.1 as f32],
                        ..Vertex::PLAIN
                    });
                }
            }
        }
        let indices: Vec<u32> = (0..vertices.len() as u32).collect();
        let levels = lod_indices(&vertices, &indices, false, false).levels;
        assert!(!levels.is_empty(), "welded corners simplify");
        assert!(
            levels[0].indices.len() < indices.len() * 3 / 4,
            "{} of {}",
            levels[0].indices.len(),
            indices.len()
        );
    }

    #[test]
    fn pictured_entity_levels_keep_uv_seams() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let n = 24;
        let mut baked = asterune_runtime::instance::BakedGeometry {
            key: 0x5ea3,
            ..Default::default()
        };
        for square in 0..n * n {
            let (x, z) = ((square % n) as f32, (square / n) as f32);
            for (dx, dz) in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
                baked
                    .vertices
                    .push(asterune_runtime::instance::RenderVertex {
                        position: [x + dx, 0.0, z + dz],
                        normal: [0.0, 1.0, 0.0],
                        uv: [(x * 2.0 + dx) / 48.0, (z * 2.0 + dz) / 48.0],
                        uv2: [0.0; 2],
                        color: [1.0; 4],
                    });
            }
            let first = square as u32 * 4;
            let corners = [0, 1, 2, 2, 1, 3].map(|corner| first + corner);
            baked.indices.extend(corners);
        }
        let triangles = |pictured: bool| {
            let levels = entity_mesh_levels(&gfx, &baked, pictured);
            levels.last().unwrap().geometry.index_count / 3
        };
        let whole = 2 * n as u32 * n as u32;
        assert!(triangles(false) < whole / 2, "plain, it simplifies");
        assert_eq!(triangles(true), whole, "a square's picture was let go");
    }

    #[test]
    fn range_fade_over_last_tenth() {
        assert_eq!(range_fade(10.0, 0.0), RangeFade::Whole);
        assert_eq!(range_fade(80.0, 100.0), RangeFade::Whole);
        assert_eq!(range_fade(95.0, 100.0), RangeFade::Fading(0.5));
        assert_eq!(range_fade(100.0, 100.0), RangeFade::Gone);
    }

    #[test]
    fn lod_reversal_retraces_coverage() {
        let mut state = LodState::new(0);
        state.step(1, 0.0);
        state.step(1, 0.1);
        let first = state.share();
        state.step(1, 0.1);
        assert!(state.share() > first);
        state.step(0, 0.1);
        assert_eq!((state.level, state.from), (1, Some(0)));
        assert!((state.share() - first).abs() < 1e-5);
        state.step(0, 0.1);
        assert_eq!((state.level, state.from), (0, None));
    }

    #[test]
    fn lod_change_crossfades() {
        let mut state = LodState::new(0);
        state.step(1, 0.1);
        assert_eq!((state.level, state.from), (1, Some(0)));
        state.step(1, 0.1);
        assert_eq!(state.level, 1);
        assert!(state.share() > 0.0 && state.share() < 1.0);
        state.step(1, 1.0);
        assert_eq!(state.from, None);
        assert_eq!(state.share(), 1.0);
    }
}
