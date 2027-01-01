use std::collections::HashMap;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use glam::{Mat3, Mat4, Vec2, Vec3};
use rayon::prelude::*;

use crate::bvh::{Bvh, Hit};

#[derive(Clone, Debug, Default)]
pub struct BakeMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    pub indices: Vec<u32>,
    pub ids: Vec<u32>,
    pub colors: Vec<[f32; 4]>,
}

impl BakeMesh {
    pub fn from_baked(mesh: &crate::BakedMesh, transform: Mat4) -> Self {
        let normal_matrix = Mat3::from_mat4(transform).inverse().transpose();
        let mut ids = vec![0; mesh.indices.len() / 3];
        for section in &mesh.sections {
            let first = section.start as usize / 3;
            let last = ((section.start + section.count) as usize / 3).min(ids.len());
            ids[first..last].fill(u32::from(section.material));
        }
        let colored = mesh.vertices.iter().any(|vertex| vertex.color != [1.0; 4]);
        Self {
            positions: mesh
                .vertices
                .iter()
                .map(|v| transform.transform_point3(Vec3::from(v.position)))
                .collect(),
            normals: mesh
                .vertices
                .iter()
                .map(|v| (normal_matrix * Vec3::from(v.normal)).normalize_or(Vec3::Y))
                .collect(),
            uvs: mesh.vertices.iter().map(|v| Vec2::from(v.uv)).collect(),
            indices: mesh.indices.clone(),
            ids,
            colors: if colored {
                mesh.vertices.iter().map(|v| v.color).collect()
            } else {
                Vec::new()
            },
        }
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    fn corner(&self, triangle: usize, corner: usize) -> usize {
        self.indices[triangle * 3 + corner] as usize
    }

    fn bounds(&self) -> (Vec3, Vec3) {
        self.positions.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(low, high), p| (low.min(*p), high.max(*p)),
        )
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum MapKind {
    Normal,
    Occlusion,
    Curvature,
    Thickness,
    Position,
    Id,
    UvMask,
    UvIslands,
}

type Values = [[f32; 4]; MapKind::ALL.len()];

impl MapKind {
    pub const ALL: [MapKind; 8] = [
        MapKind::Normal,
        MapKind::Occlusion,
        MapKind::Curvature,
        MapKind::Thickness,
        MapKind::Position,
        MapKind::Id,
        MapKind::UvMask,
        MapKind::UvIslands,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MapKind::Normal => "Normal",
            MapKind::Occlusion => "Occlusion",
            MapKind::Curvature => "Curvature",
            MapKind::Thickness => "Thickness",
            MapKind::Position => "Position",
            MapKind::Id => "Id",
            MapKind::UvMask => "UvMask",
            MapKind::UvIslands => "UvIslands",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(name))
    }

    pub fn is_data(self) -> bool {
        matches!(
            self,
            MapKind::Occlusion | MapKind::Curvature | MapKind::Thickness | MapKind::UvMask
        )
    }

    pub fn is_layout(self) -> bool {
        matches!(self, MapKind::UvMask | MapKind::UvIslands)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapSettings {
    pub width: u32,
    pub height: u32,
    pub maps: Vec<MapKind>,
    pub distance: f32,
    pub samples: u32,
    pub occlusion_distance: f32,
    pub padding: u32,
}

impl Default for MapSettings {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 1024,
            maps: vec![MapKind::Normal, MapKind::Occlusion, MapKind::Curvature],
            distance: 0.1,
            samples: 32,
            occlusion_distance: 1.0,
            padding: 8,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakedMap {
    pub kind: MapKind,
    pub texels: Vec<[f32; 4]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakedMaps {
    pub width: u32,
    pub height: u32,
    pub maps: Vec<BakedMap>,
    pub covered: usize,
    pub missed: usize,
}

impl BakedMaps {
    pub fn map(&self, kind: MapKind) -> Option<&BakedMap> {
        self.maps.iter().find(|map| map.kind == kind)
    }
}

#[derive(Clone, Copy)]
struct Texel {
    triangle: u32,
    weights: [f32; 3],
}

struct Frame {
    position: Vec3,
    normal: Vec3,
    tangent: Vec3,
    bitangent: Vec3,
}

pub type Progress<'a> = &'a (dyn Fn(f32) -> bool + Sync);

pub fn bake_maps(
    low: &BakeMesh,
    high: &BakeMesh,
    settings: &MapSettings,
) -> Result<BakedMaps, String> {
    bake_maps_with(low, high, settings, &|_| true)
}

pub fn bake_maps_with(
    low: &BakeMesh,
    high: &BakeMesh,
    settings: &MapSettings,
    progress: Progress,
) -> Result<BakedMaps, String> {
    let (width, height) = (settings.width.max(1), settings.height.max(1));
    if low.triangle_count() == 0 || high.triangle_count() == 0 {
        return Err("both meshes need triangles".into());
    }
    if low.uvs.len() != low.positions.len() || low.normals.len() != low.positions.len() {
        return Err("the low mesh needs a UV and a normal per vertex".into());
    }
    if high.normals.len() != high.positions.len() {
        return Err("the high mesh needs a normal per vertex".into());
    }
    let texels = rasterise(low, width, height);
    let covered = texels.iter().filter(|texel| texel.is_some()).count();
    if covered == 0 {
        return Err("the low mesh's UVs cover no texel".into());
    }
    let bvh = Bvh::build(&high.positions, &high.indices);
    let (bounds_low, bounds_high) = high.bounds();
    let diagonal = (bounds_high - bounds_low).length().max(1e-6);
    let curvature = settings
        .maps
        .contains(&MapKind::Curvature)
        .then(|| vertex_curvature(high));
    let frames: Vec<Option<Frame>> = (0..low.triangle_count())
        .map(|triangle| triangle_frame(low, triangle))
        .collect();
    let epsilon = diagonal * 1e-4;
    let distance = settings.distance.max(epsilon);
    let samples = settings.samples.max(1);

    let done = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let results: Vec<Option<(Values, bool)>> = texels
        .par_iter()
        .enumerate()
        .map(|(index, texel)| {
            let texel = (*texel)?;
            let count = done.fetch_add(1, Ordering::Relaxed);
            if count.is_multiple_of(4096) && !progress(count as f32 / covered as f32) {
                stopped.store(true, Ordering::Relaxed);
            }
            if stopped.load(Ordering::Relaxed) {
                return None;
            }
            let frame = frames[texel.triangle as usize].as_ref()?;
            let surface = interpolate(low, texel, frame);
            let basis = Mat3::from_cols(surface.tangent, surface.bitangent, surface.normal);
            let origin = surface.position + surface.normal * distance;
            let Some(hit) = bvh.closest(origin, -surface.normal, distance * 2.0) else {
                return Some((missed_values(), true));
            };
            let point = origin - surface.normal * hit.distance;
            let normal = high_normal(high, &hit);
            let mut values: Values = [[0.0f32; 4]; MapKind::ALL.len()];
            let mut seed = hash(index as u32 ^ 0x9e37_79b9);
            for kind in &settings.maps {
                let value = match kind {
                    MapKind::Normal => {
                        let local = basis.inverse() * normal;
                        let local = if local.is_finite() && local.length_squared() > 0.0 {
                            local.normalize()
                        } else {
                            Vec3::Z
                        };
                        let e = local * 0.5 + Vec3::splat(0.5);
                        [e.x, e.y, e.z, 1.0]
                    }
                    MapKind::Occlusion => {
                        let mut open = 0;
                        for _ in 0..samples {
                            let direction = cosine(normal, &mut seed);
                            if !bvh.occluded(
                                point + normal * epsilon,
                                direction,
                                settings.occlusion_distance,
                            ) {
                                open += 1;
                            }
                        }
                        let ao = open as f32 / samples as f32;
                        [ao, ao, ao, 1.0]
                    }
                    MapKind::Thickness => {
                        let mut total = 0.0;
                        for _ in 0..samples {
                            let direction = cosine(-normal, &mut seed);
                            total += bvh
                                .closest(point - normal * epsilon, direction, diagonal)
                                .map_or(diagonal, |hit| hit.distance);
                        }
                        let thick = (total / samples as f32 / (diagonal * 0.5)).clamp(0.0, 1.0);
                        [thick, thick, thick, 1.0]
                    }
                    MapKind::Curvature => {
                        let (per_vertex, scale) = curvature.as_ref().expect("computed when asked");
                        let corners = triangle_corners(high, hit.triangle as usize);
                        let k: f32 = hit
                            .weights()
                            .iter()
                            .zip(corners)
                            .map(|(w, c)| w * per_vertex[c])
                            .sum();
                        let value = 0.5 + 0.5 * (k * scale).tanh();
                        [value, value, value, 1.0]
                    }
                    MapKind::Position => {
                        let at = (point - bounds_low)
                            / (bounds_high - bounds_low).max(Vec3::splat(1e-6));
                        [at.x, at.y, at.z, 1.0]
                    }
                    MapKind::Id => {
                        let id = high.ids.get(hit.triangle as usize).copied().unwrap_or(0);
                        id_colour(id)
                    }
                    MapKind::UvMask | MapKind::UvIslands => continue,
                };
                values[slot(*kind)] = value;
            }
            Some((values, false))
        })
        .collect();

    if stopped.load(Ordering::Relaxed) {
        return Err("stopped".into());
    }
    let missed = results
        .iter()
        .flatten()
        .filter(|(_, missed)| *missed)
        .count();
    let islands = settings
        .maps
        .contains(&MapKind::UvIslands)
        .then(|| uv_islands(low));
    let mut maps = Vec::new();
    for kind in &settings.maps {
        let background = background(*kind);
        if kind.is_layout() {
            let texels = texels
                .iter()
                .map(|texel| match (texel, kind) {
                    (None, _) => background,
                    (Some(_), MapKind::UvMask) => [1.0, 1.0, 1.0, 1.0],
                    (Some(texel), _) => {
                        let islands = islands.as_ref().expect("found when asked");
                        id_colour(islands[texel.triangle as usize])
                    }
                })
                .collect();
            maps.push(BakedMap {
                kind: *kind,
                texels,
            });
            continue;
        }
        let mut texels: Vec<[f32; 4]> = results
            .iter()
            .map(|result| {
                result
                    .as_ref()
                    .map_or(background, |(values, _)| values[slot(*kind)])
            })
            .collect();
        let mut filled: Vec<bool> = results.iter().map(Option::is_some).collect();
        dilate(&mut texels, &mut filled, width, height, settings.padding);
        if *kind == MapKind::Normal {
            for texel in &mut texels {
                let n = Vec3::new(texel[0], texel[1], texel[2]) * 2.0 - Vec3::ONE;
                let n = n.try_normalize().unwrap_or(Vec3::Z) * 0.5 + Vec3::splat(0.5);
                *texel = [n.x, n.y, n.z, 1.0];
            }
        }
        maps.push(BakedMap {
            kind: *kind,
            texels,
        });
    }
    Ok(BakedMaps {
        width,
        height,
        maps,
        covered,
        missed,
    })
}

fn slot(kind: MapKind) -> usize {
    MapKind::ALL.iter().position(|k| *k == kind).unwrap_or(0)
}

fn background(kind: MapKind) -> [f32; 4] {
    match kind {
        MapKind::Normal => [0.5, 0.5, 1.0, 1.0],
        MapKind::Occlusion | MapKind::Thickness => [1.0, 1.0, 1.0, 1.0],
        MapKind::Curvature => [0.5, 0.5, 0.5, 1.0],
        MapKind::Position | MapKind::Id | MapKind::UvMask | MapKind::UvIslands => {
            [0.0, 0.0, 0.0, 1.0]
        }
    }
}

fn uv_islands(low: &BakeMesh) -> Vec<u32> {
    let key = |vertex: u32| {
        let uv = low.uvs[vertex as usize] * 65536.0;
        (uv.x.round() as i64, uv.y.round() as i64)
    };
    let count = low.triangle_count();
    let mut parent: Vec<u32> = (0..count as u32).collect();
    fn root(parent: &mut [u32], mut at: u32) -> u32 {
        while parent[at as usize] != at {
            parent[at as usize] = parent[parent[at as usize] as usize];
            at = parent[at as usize];
        }
        at
    }
    let mut edges: HashMap<((i64, i64), (i64, i64)), u32> = HashMap::new();
    for triangle in 0..count {
        let corners = &low.indices[triangle * 3..triangle * 3 + 3];
        for at in 0..3 {
            let (a, b) = (key(corners[at]), key(corners[(at + 1) % 3]));
            let edge = if a <= b { (a, b) } else { (b, a) };
            if let Some(&other) = edges.get(&edge) {
                let (x, y) = (root(&mut parent, other), root(&mut parent, triangle as u32));
                parent[x as usize] = y;
            } else {
                edges.insert(edge, triangle as u32);
            }
        }
    }
    (0..count as u32)
        .map(|triangle| root(&mut parent, triangle))
        .collect()
}

fn missed_values() -> Values {
    MapKind::ALL.map(background)
}

fn rasterise(low: &BakeMesh, width: u32, height: u32) -> Vec<Option<Texel>> {
    let mut texels = vec![None; (width * height) as usize];
    let size = Vec2::new(width as f32, height as f32);
    for triangle in 0..low.triangle_count() {
        let uv = [0, 1, 2].map(|c| low.uvs[low.corner(triangle, c)] * size);
        for (x, y, weights, _) in covered_texels(uv, (width, height), 0.5) {
            let texel = &mut texels[(y * width + x) as usize];
            if texel.is_none() {
                *texel = Some(Texel {
                    triangle: triangle as u32,
                    weights,
                });
            }
        }
    }
    texels
}

pub(crate) fn covered_texels(
    uv: [Vec2; 3],
    (width, height): (u32, u32),
    reach: f32,
) -> impl Iterator<Item = (u32, u32, [f32; 3], bool)> {
    let area = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]);
    let flat = area.abs() < 1e-12;
    let low = uv[0].min(uv[1]).min(uv[2]).floor().max(Vec2::ZERO);
    let high = uv[0].max(uv[1]).max(uv[2]).ceil();
    let (x0, y0) = (low.x as u32, low.y as u32);
    let (x1, y1) = if flat {
        (x0, y0)
    } else {
        ((high.x as u32).min(width), (high.y as u32).min(height))
    };
    let slack = reach / area.abs().sqrt().max(1.0);
    (y0..y1)
        .flat_map(move |y| (x0..x1).map(move |x| (x, y)))
        .filter_map(move |(x, y)| {
            let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let w1 = (p - uv[0]).perp_dot(uv[2] - uv[0]) / area;
            let w2 = (uv[1] - uv[0]).perp_dot(p - uv[0]) / area;
            let w0 = 1.0 - w1 - w2;
            if w0 < -slack || w1 < -slack || w2 < -slack {
                return None;
            }
            let inside = w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0;
            let clamped = [w0, w1, w2].map(|w| w.max(0.0));
            let sum = (clamped[0] + clamped[1] + clamped[2]).max(1e-12);
            Some((x, y, clamped.map(|w| w / sum), inside))
        })
}

fn triangle_frame(low: &BakeMesh, triangle: usize) -> Option<Frame> {
    let [a, b, c] = [0, 1, 2].map(|corner| low.corner(triangle, corner));
    let (p0, p1, p2) = (low.positions[a], low.positions[b], low.positions[c]);
    let (t0, t1, t2) = (low.uvs[a], low.uvs[b], low.uvs[c]);
    let (e1, e2) = (p1 - p0, p2 - p0);
    let (d1, d2) = (t1 - t0, t2 - t0);
    let det = d1.x * d2.y - d2.x * d1.y;
    let face = e1.cross(e2).try_normalize()?;
    let face = if face.dot(low.normals[a] + low.normals[b] + low.normals[c]) < 0.0 {
        -face
    } else {
        face
    };
    let (tangent, bitangent) = if det.abs() > 1e-14 {
        let r = 1.0 / det;
        let tangent = (e1 * d2.y - e2 * d1.y) * r;
        let bitangent = (e2 * d1.x - e1 * d2.x) * r;
        (tangent.try_normalize(), bitangent.try_normalize())
    } else {
        (None, None)
    };
    let fallback = face
        .cross(if face.y.abs() > 0.9 { Vec3::X } else { Vec3::Y })
        .normalize();
    let tangent = tangent.unwrap_or(fallback);
    let bitangent = bitangent.unwrap_or_else(|| face.cross(tangent));
    Some(Frame {
        position: p0,
        normal: face,
        tangent,
        bitangent,
    })
}

fn interpolate(low: &BakeMesh, texel: Texel, frame: &Frame) -> Frame {
    let corners = [0, 1, 2].map(|corner| low.corner(texel.triangle as usize, corner));
    let w = texel.weights;
    let position = corners
        .iter()
        .zip(w)
        .map(|(c, w)| low.positions[*c] * w)
        .sum::<Vec3>();
    let normal = corners
        .iter()
        .zip(w)
        .map(|(c, w)| low.normals[*c] * w)
        .sum::<Vec3>()
        .try_normalize()
        .unwrap_or(frame.normal);
    Frame {
        position,
        normal,
        tangent: frame.tangent,
        bitangent: frame.bitangent,
    }
}

fn triangle_corners(mesh: &BakeMesh, triangle: usize) -> [usize; 3] {
    [0, 1, 2].map(|corner| mesh.corner(triangle, corner))
}

fn high_normal(high: &BakeMesh, hit: &Hit) -> Vec3 {
    let corners = triangle_corners(high, hit.triangle as usize);
    let smooth: Vec3 = hit
        .weights()
        .iter()
        .zip(corners)
        .map(|(w, c)| high.normals[c] * *w)
        .sum();
    smooth.try_normalize().unwrap_or_else(|| {
        let [a, b, c] = corners.map(|c| high.positions[c]);
        (b - a).cross(c - a).normalize_or(Vec3::Z)
    })
}

fn vertex_curvature(high: &BakeMesh) -> (Vec<f32>, f32) {
    let key = |p: Vec3| {
        (
            (p.x * 1e4).round() as i64,
            (p.y * 1e4).round() as i64,
            (p.z * 1e4).round() as i64,
        )
    };
    let mut welded: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut place = Vec::with_capacity(high.positions.len());
    let mut points: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    for (vertex, p) in high.positions.iter().enumerate() {
        let id = *welded.entry(key(*p)).or_insert_with(|| {
            points.push(*p);
            normals.push(Vec3::ZERO);
            points.len() - 1
        });
        normals[id] += high.normals[vertex];
        place.push(id);
    }
    for normal in &mut normals {
        *normal = normal.normalize_or(Vec3::Z);
    }
    let mut sum = vec![0.0f32; points.len()];
    let mut count = vec![0u32; points.len()];
    let mut edge_total = 0.0f32;
    let mut edges = 0u32;
    for triangle in high.indices.as_chunks::<3>().0 {
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let (i, j) = (place[triangle[a] as usize], place[triangle[b] as usize]);
            if i == j {
                continue;
            }
            let d = points[j] - points[i];
            let length2 = d.length_squared().max(1e-12);
            let k = (normals[j] - normals[i]).dot(d) / length2;
            sum[i] += k;
            sum[j] += k;
            count[i] += 1;
            count[j] += 1;
            edge_total += length2.sqrt();
            edges += 1;
        }
    }
    let welded_k: Vec<f32> = sum
        .iter()
        .zip(&count)
        .map(|(s, n)| if *n > 0 { s / *n as f32 } else { 0.0 })
        .collect();
    let mean_edge = if edges > 0 {
        edge_total / edges as f32
    } else {
        1.0
    };
    (
        place.iter().map(|id| welded_k[*id]).collect(),
        mean_edge * 2.0,
    )
}

#[derive(Clone, Copy, Debug)]
pub struct SurfacePoint {
    pub triangle: u32,
    pub weights: [f32; 3],
    pub position: Vec3,
    pub normal: Vec3,
    pub tangent: Vec3,
    pub bitangent: Vec3,
    pub uv: Vec2,
    pub color: [f32; 4],
}

impl SurfacePoint {
    pub fn encode_normal(&self, normal: Vec3) -> [f32; 4] {
        let basis = Mat3::from_cols(self.tangent, self.bitangent, self.normal);
        let local = (basis.inverse() * normal)
            .try_normalize()
            .unwrap_or(Vec3::Z)
            * 0.5
            + Vec3::splat(0.5);
        [local.x, local.y, local.z, 1.0]
    }

    pub fn decode_normal(&self, encoded: [f32; 4]) -> Vec3 {
        let local = Vec3::new(encoded[0], encoded[1], encoded[2]) * 2.0 - Vec3::ONE;
        (Mat3::from_cols(self.tangent, self.bitangent, self.normal)
            * local.try_normalize().unwrap_or(Vec3::Z))
        .normalize_or(self.normal)
    }
}

pub fn surface_points(mesh: &BakeMesh, width: u32, height: u32) -> Vec<Option<SurfacePoint>> {
    let frames: Vec<Option<Frame>> = (0..mesh.triangle_count())
        .map(|t| triangle_frame(mesh, t))
        .collect();
    rasterise(mesh, width, height)
        .into_iter()
        .map(|texel| {
            let texel = texel?;
            let frame = frames[texel.triangle as usize].as_ref()?;
            let surface = interpolate(mesh, texel, frame);
            let corners = triangle_corners(mesh, texel.triangle as usize);
            let uv = corners
                .iter()
                .zip(texel.weights)
                .map(|(c, w)| mesh.uvs[*c] * w)
                .sum();
            let color = if mesh.colors.len() == mesh.positions.len() {
                let mut sum = [0.0f32; 4];
                for (c, w) in corners.iter().zip(texel.weights) {
                    for (s, v) in sum.iter_mut().zip(mesh.colors[*c]) {
                        *s += v * w;
                    }
                }
                sum
            } else {
                [1.0; 4]
            };
            Some(SurfacePoint {
                triangle: texel.triangle,
                weights: texel.weights,
                position: surface.position,
                normal: surface.normal,
                tangent: surface.tangent,
                bitangent: surface.bitangent,
                uv,
                color,
            })
        })
        .collect()
}

pub fn pad(texels: &mut [[f32; 4]], filled: &mut [bool], width: u32, height: u32, passes: u32) {
    dilate(texels, filled, width, height, passes);
}

fn dilate(texels: &mut [[f32; 4]], filled: &mut [bool], width: u32, height: u32, passes: u32) {
    let (w, h) = (width as i64, height as i64);
    for _ in 0..passes {
        let before = filled.to_vec();
        let source = texels.to_vec();
        let mut grew = false;
        for y in 0..h {
            for x in 0..w {
                let index = (y * w + x) as usize;
                if before[index] {
                    continue;
                }
                let mut total = [0.0f32; 4];
                let mut n = 0.0;
                for (dx, dy) in [
                    (-1, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                    (1, 1),
                ] {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h {
                        continue;
                    }
                    let other = (ny * w + nx) as usize;
                    if before[other] {
                        for (t, s) in total.iter_mut().zip(source[other]) {
                            *t += s;
                        }
                        n += 1.0;
                    }
                }
                if n > 0.0 {
                    texels[index] = total.map(|t| t / n);
                    filled[index] = true;
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
}

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn next(seed: &mut u32) -> f32 {
    *seed = hash(seed.wrapping_add(0x9e37_79b9));
    (*seed >> 8) as f32 / (1u32 << 24) as f32
}

fn cosine(normal: Vec3, seed: &mut u32) -> Vec3 {
    let (u, v) = (next(seed), next(seed));
    let r = u.sqrt();
    let phi = std::f32::consts::TAU * v;
    let (x, y, z) = (r * phi.cos(), r * phi.sin(), (1.0 - u).max(0.0).sqrt());
    let tangent = normal.any_orthonormal_vector();
    let bitangent = normal.cross(tangent);
    (tangent * x + bitangent * y + normal * z).normalize_or(normal)
}

fn id_colour(id: u32) -> [f32; 4] {
    let h = hash(id.wrapping_add(1));
    let hue = (h & 0xffff) as f32 / 65536.0;
    let (r, g, b) = hsv(hue, 0.65 + 0.35 * ((h >> 16) & 0xff) as f32 / 255.0, 0.95);
    [r, g, b, 1.0]
}

fn hsv(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(z: f32, normal: Vec3) -> BakeMesh {
        BakeMesh {
            positions: vec![
                Vec3::new(-1.0, 1.0, z),
                Vec3::new(1.0, 1.0, z),
                Vec3::new(1.0, -1.0, z),
                Vec3::new(-1.0, -1.0, z),
            ],
            normals: vec![normal; 4],
            uvs: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(0.0, 1.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            ids: vec![0, 0],
            colors: Vec::new(),
        }
    }

    fn texel(maps: &BakedMaps, kind: MapKind, x: u32, y: u32) -> [f32; 4] {
        maps.map(kind).unwrap().texels[(y * maps.width + x) as usize]
    }

    fn settings(maps: Vec<MapKind>) -> MapSettings {
        MapSettings {
            width: 16,
            height: 16,
            maps,
            distance: 0.5,
            samples: 64,
            occlusion_distance: 2.0,
            padding: 2,
        }
    }

    #[test]
    fn uv_maps_mark_islands_exactly_without_padding() {
        let mut low = quad(0.0, Vec3::Z);
        low.positions = vec![
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
        ];
        low.normals = vec![Vec3::Z; 8];
        low.uvs = [
            [0.0, 0.0],
            [0.25, 0.0],
            [0.25, 0.5],
            [0.0, 0.5],
            [0.5, 0.5],
            [0.75, 0.5],
            [0.75, 1.0],
            [0.5, 1.0],
        ]
        .map(Vec2::from_array)
        .to_vec();
        low.indices = vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
        low.ids = vec![0; 4];
        let maps = bake_maps(
            &low,
            &low,
            &settings(vec![MapKind::UvMask, MapKind::UvIslands]),
        )
        .unwrap();
        assert_eq!(texel(&maps, MapKind::UvMask, 1, 1), [1.0; 4]);
        assert_eq!(texel(&maps, MapKind::UvMask, 10, 12), [1.0; 4]);
        assert_eq!(
            texel(&maps, MapKind::UvMask, 5, 1),
            [0.0, 0.0, 0.0, 1.0],
            "padding leaves the mask alone"
        );
        assert_eq!(texel(&maps, MapKind::UvMask, 1, 12), [0.0, 0.0, 0.0, 1.0]);
        let (left, left_other_triangle, right) = (
            texel(&maps, MapKind::UvIslands, 3, 1),
            texel(&maps, MapKind::UvIslands, 1, 6),
            texel(&maps, MapKind::UvIslands, 10, 12),
        );
        assert_eq!(
            left, left_other_triangle,
            "an island's two triangles share a colour"
        );
        assert_ne!(left, right, "two islands, two colours");
    }

    #[test]
    fn flat_high_mesh_bakes_flat_normal_map() {
        let maps = bake_maps(
            &quad(0.0, Vec3::Z),
            &quad(0.05, Vec3::Z),
            &settings(vec![MapKind::Normal]),
        )
        .unwrap();
        assert_eq!(maps.covered, 256);
        assert_eq!(maps.missed, 0);
        let n = texel(&maps, MapKind::Normal, 8, 8);
        assert!(
            (n[0] - 0.5).abs() < 1e-3 && (n[1] - 0.5).abs() < 1e-3 && (n[2] - 1.0).abs() < 1e-3,
            "{n:?}"
        );
    }

    #[test]
    fn tilted_normal_maps_to_tangent_axis() {
        let lean = Vec3::new(0.6, 0.0, 0.8);
        let maps = bake_maps(
            &quad(0.0, Vec3::Z),
            &quad(0.0, lean),
            &settings(vec![MapKind::Normal]),
        )
        .unwrap();
        let n = texel(&maps, MapKind::Normal, 5, 9);
        assert!(
            (n[0] - 0.8).abs() < 1e-3 && (n[1] - 0.5).abs() < 1e-3 && (n[2] - 0.9).abs() < 1e-3,
            "{n:?}"
        );
        let down = Vec3::new(0.0, -0.6, 0.8);
        let maps = bake_maps(
            &quad(0.0, Vec3::Z),
            &quad(0.0, down),
            &settings(vec![MapKind::Normal]),
        )
        .unwrap();
        let n = texel(&maps, MapKind::Normal, 5, 9);
        assert!((n[1] - 0.8).abs() < 1e-3, "{n:?}");
    }

    #[test]
    fn nearby_wall_increases_occlusion() {
        let low = quad(0.0, Vec3::Z);
        let mut high = quad(0.0, Vec3::Z);
        let base = high.positions.len() as u32;
        high.positions.extend([
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(1.0, 1.0, 2.0),
            Vec3::new(1.0, -1.0, 2.0),
            Vec3::new(1.0, -1.0, 0.0),
        ]);
        high.normals.extend([Vec3::NEG_X; 4]);
        high.uvs.extend([Vec2::ZERO; 4]);
        high.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        high.ids.extend([1, 1]);
        let maps = bake_maps(
            &low,
            &high,
            &settings(vec![MapKind::Occlusion, MapKind::Id]),
        )
        .unwrap();
        let near = texel(&maps, MapKind::Occlusion, 15, 8)[0];
        let far = texel(&maps, MapKind::Occlusion, 0, 8)[0];
        assert!(near < 0.75, "next to the wall: {near}");
        assert!(
            far > near + 0.15,
            "away from it is lighter: {far} vs {near}"
        );
        assert_eq!(
            texel(&maps, MapKind::Id, 8, 8),
            id_colour(0),
            "the floor's id"
        );
    }

    #[test]
    fn bake_counts_missed_rays_and_pads_edges() {
        let low = quad(0.0, Vec3::Z);
        let far_away = quad(5.0, Vec3::Z);
        let maps = bake_maps(&low, &far_away, &settings(vec![MapKind::Normal])).unwrap();
        assert_eq!(maps.missed, maps.covered, "the high mesh is out of reach");

        let mut half = quad(0.0, Vec3::Z);
        half.uvs = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(0.5, 0.0),
            Vec2::new(0.5, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        let lean = quad(0.0, Vec3::new(0.6, 0.0, 0.8));
        let maps = bake_maps(&half, &lean, &settings(vec![MapKind::Normal])).unwrap();
        assert_eq!(maps.covered, 128);
        assert!(
            texel(&maps, MapKind::Normal, 9, 8)[0] > 0.7,
            "one texel past the island is padded"
        );
        assert!(
            (texel(&maps, MapKind::Normal, 14, 8)[0] - 0.5).abs() < 1e-3,
            "far past it is background"
        );
    }

    #[test]
    fn surface_points_carry_colour_and_round_trip_normals() {
        let mut low = quad(0.0, Vec3::Z);
        low.colors = vec![
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
        ];
        let points = surface_points(&low, 8, 8);
        let left = points[4 * 8].unwrap();
        let right = points[4 * 8 + 7].unwrap();
        assert!(
            left.color[0] > 0.85 && right.color[1] > 0.85,
            "{:?} {:?}",
            left.color,
            right.color
        );
        let lean = Vec3::new(0.3, -0.2, 0.93).normalize();
        let back = left.decode_normal(left.encode_normal(lean));
        assert!(back.distance(lean) < 1e-4, "{back} vs {lean}");
    }

    #[test]
    fn cancelled_bake_returns_error() {
        let result = bake_maps_with(
            &quad(0.0, Vec3::Z),
            &quad(0.0, Vec3::Z),
            &settings(vec![MapKind::Normal]),
            &|_| false,
        );
        assert_eq!(result.unwrap_err(), "stopped");
    }

    #[test]
    fn ridge_reads_convex_in_curvature_map() {
        let high = BakeMesh {
            positions: vec![
                Vec3::new(-1.0, 1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.3),
                Vec3::new(0.0, -1.0, 0.3),
                Vec3::new(-1.0, -1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.3),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(1.0, -1.0, 0.0),
                Vec3::new(0.0, -1.0, 0.3),
            ],
            normals: [Vec3::new(-0.29, 0.0, 0.96); 4]
                .into_iter()
                .chain([Vec3::new(0.29, 0.0, 0.96); 4])
                .collect(),
            uvs: vec![Vec2::ZERO; 8],
            indices: vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
            ids: vec![0; 4],
            colors: Vec::new(),
        };
        let maps = bake_maps(
            &quad(0.0, Vec3::Z),
            &high,
            &settings(vec![MapKind::Curvature]),
        )
        .unwrap();
        let ridge = texel(&maps, MapKind::Curvature, 8, 8)[0];
        assert!(ridge > 0.6, "the ridge is convex: {ridge}");
    }
}
