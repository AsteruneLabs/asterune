use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use glam::{Mat4, Vec2, Vec3};
use rayon::prelude::*;

use crate::bake_maps::{Progress, covered_texels, pad};
use crate::bvh::Bvh;

pub const MAX_PAGES: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub texels_per_metre: f32,
    pub page_size: u32,
    pub padding: u32,
    pub max_charts: u32,
    pub bounces: u32,
    pub samples: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            texels_per_metre: 4.0,
            page_size: 1024,
            padding: 2,
            max_charts: 256,
            bounces: 2,
            samples: 128,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub uv2: Vec2,
    pub color: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct Object {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub transform: Mat4,
    pub own_uvs: bool,
    pub albedo: Vec3,
    pub emissive: Vec3,
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Light {
    Sun { direction: Vec3, color: Vec3 },
    Lamp(Lamp),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lamp {
    pub position: Vec3,
    pub color: Vec3,
    pub range: f32,
    pub facing: Vec3,
    pub reference: Vec3,
    pub shape: LampShape,
    pub cookie: Option<std::sync::Arc<Picture>>,
    pub profile: Option<std::sync::Arc<Picture>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LampShape {
    Point,
    Spot { cos_outer: f32 },
    Surface { cos_outer: f32, u: Vec3, v: Vec3 },
    Area { u: Vec3, v: Vec3, two_sided: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<Vec3>,
}

impl Picture {
    pub fn sample(&self, uv: Vec2) -> Vec3 {
        if self.texels.is_empty() {
            return Vec3::ONE;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let x = (uv.x * self.width as f32 - 0.5).clamp(0.0, (w - 1) as f32);
        let y = (uv.y * self.height as f32 - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (ax, ay) = (x - x0 as f32, y - y0 as f32);
        let at = |x: usize, y: usize| self.texels[y * w + x];
        let top = at(x0, y0).lerp(at(x1, y0), ax);
        let bottom = at(x0, y1).lerp(at(x1, y1), ax);
        top.lerp(bottom, ay)
    }

    pub fn blurred(&self, factor: u32) -> Self {
        let factor = factor.max(1) as usize;
        let (w, h) = (self.width as usize, self.height as usize);
        let (out_w, out_h) = ((w / factor).max(1), (h / factor).max(1));
        let mut texels = Vec::with_capacity(out_w * out_h);
        for y in 0..out_h {
            for x in 0..out_w {
                let mut sum = Vec3::ZERO;
                let mut count = 0.0;
                for yy in y * h / out_h..((y + 1) * h / out_h).max(y * h / out_h + 1) {
                    for xx in x * w / out_w..((x + 1) * w / out_w).max(x * w / out_w + 1) {
                        sum += self.texels[yy.min(h - 1) * w + xx.min(w - 1)];
                        count += 1.0;
                    }
                }
                texels.push(sum / count);
            }
        }
        Self {
            width: out_w as u32,
            height: out_h as u32,
            texels,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkyMap(pub Picture);

impl SkyMap {
    pub fn from_fn(width: u32, radiance: impl Fn(Vec3) -> Vec3) -> Self {
        let height = (width / 2).max(1);
        let mut texels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let longitude = (x as f32 + 0.5) / width as f32 * std::f32::consts::TAU;
                let latitude = (y as f32 + 0.5) / height as f32 * std::f32::consts::PI;
                texels.push(radiance(Vec3::new(
                    latitude.sin() * longitude.cos(),
                    latitude.cos(),
                    latitude.sin() * longitude.sin(),
                )));
            }
        }
        Self(Picture {
            width,
            height,
            texels,
        })
    }

    pub fn radiance(&self, direction: Vec3) -> Vec3 {
        let d = direction.normalize_or_zero();
        let longitude = d.z.atan2(d.x).rem_euclid(std::f32::consts::TAU);
        let latitude = d.y.clamp(-1.0, 1.0).acos();
        self.0.sample(Vec2::new(
            longitude / std::f32::consts::TAU,
            latitude / std::f32::consts::PI,
        ))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub objects: Vec<Object>,
    pub lights: Vec<Light>,
    pub sky: Vec3,
    pub sky_map: Option<std::sync::Arc<SkyMap>>,
    pub indoor: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaidOut {
    pub page: u32,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub uv2: Vec<Vec2>,
    pub texels: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Skipped {
    TooManyCharts(u32),
    TooLarge,
    Nothing,
}

#[derive(Clone, Debug)]
pub struct Baked {
    pub page_size: u32,
    pub pages: Vec<Vec<[f32; 4]>>,
    pub objects: Vec<Result<LaidOut, Skipped>>,
    pub hidden_texels: usize,
}

struct Chart {
    object: usize,
    triangles: Vec<(usize, [Vec2; 3])>,
    size: [u32; 2],
    at: Option<(u32, [u32; 2])>,
}

const CHART_COSINE: f32 = std::f32::consts::FRAC_1_SQRT_2;

pub fn bake(scene: &Scene, settings: &Settings, progress: Progress) -> Result<Baked, String> {
    let settings = Settings {
        texels_per_metre: settings.texels_per_metre.clamp(0.01, 1024.0),
        page_size: settings.page_size.clamp(64, 8192),
        padding: settings.padding.min(16),
        max_charts: settings.max_charts.max(1),
        bounces: settings.bounces.clamp(1, 4),
        samples: settings.samples.clamp(1, 4096),
    };
    let (objects, pages) = lay_out(scene, &settings);
    if !progress(0.02) {
        return Err("stopped".into());
    }
    let world = World::build(scene, &objects, settings.page_size);
    let size = settings.page_size;
    let texels: Vec<Vec<Option<Texel>>> = (0..pages)
        .map(|page| rasterise(scene, &objects, page, size))
        .collect();
    let covered: usize = texels.iter().flatten().filter(|t| t.is_some()).count();
    let passes = settings.bounces as usize + 1;
    let done = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let total = (covered * passes).max(1);
    let step = |count: usize| -> bool {
        let count = done.fetch_add(count, Ordering::Relaxed) + count;
        if stopped.load(Ordering::Relaxed) {
            return false;
        }
        if !progress(0.02 + 0.96 * count as f32 / total as f32) {
            stopped.store(true, Ordering::Relaxed);
            return false;
        }
        true
    };
    let direct: Vec<Vec<Vec3>> = texels
        .iter()
        .map(|page| {
            page.par_chunks(size as usize)
                .map(|row| {
                    let lit: Vec<Vec3> = row
                        .iter()
                        .map(|texel| {
                            texel.map_or(Vec3::ZERO, |t| world.direct(t.position, t.normal))
                        })
                        .collect();
                    step(row.iter().filter(|t| t.is_some()).count());
                    lit
                })
                .flatten()
                .collect()
        })
        .collect();
    if stopped.load(Ordering::Relaxed) {
        return Err("stopped".into());
    }
    let mut light: Vec<Vec<[f32; 4]>> = texels
        .iter()
        .map(|page| vec![[0.0; 4]; page.len()])
        .collect();
    let mut sky: Vec<Vec<Vec3>> = texels
        .iter()
        .map(|page| vec![Vec3::ZERO; page.len()])
        .collect();
    let mut hidden = vec![vec![false; (size * size) as usize]; pages as usize];
    for bounce in 0..settings.bounces {
        let previous = &light;
        let previous_sky = &sky;
        let next: Vec<Vec<([f32; 4], Vec3, bool)>> = texels
            .iter()
            .enumerate()
            .map(|(page, page_texels)| {
                page_texels
                    .par_chunks(size as usize)
                    .enumerate()
                    .map(|(y, row)| {
                        let out: Vec<([f32; 4], Vec3, bool)> = row
                            .iter()
                            .enumerate()
                            .map(|(x, texel)| match texel {
                                Some(texel) => world.gather(
                                    texel,
                                    &direct,
                                    previous,
                                    previous_sky,
                                    settings.samples,
                                    bounce == 0,
                                    seed(page as u32, y as u32 * size + x as u32, bounce),
                                ),
                                None => ([0.0; 4], Vec3::ZERO, false),
                            })
                            .collect();
                        step(row.iter().filter(|t| t.is_some()).count());
                        out
                    })
                    .flatten()
                    .collect()
            })
            .collect();
        if stopped.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        for (page, values) in next.into_iter().enumerate() {
            for (index, (value, seen, inside)) in values.into_iter().enumerate() {
                light[page][index] = value;
                sky[page][index] = seen;
                hidden[page][index] = inside;
            }
        }
    }
    let mut hidden_texels = 0;
    for (page, values) in light.iter_mut().enumerate() {
        let mut filled: Vec<bool> = texels[page]
            .iter()
            .zip(&hidden[page])
            .map(|(texel, inside)| texel.is_some() && !inside)
            .collect();
        hidden_texels += hidden[page].iter().filter(|inside| **inside).count();
        for (index, inside) in hidden[page].iter().enumerate() {
            if *inside {
                values[index] = [0.0; 4];
            }
        }
        pad(values, &mut filled, size, size, settings.padding.max(1) + 2);
    }
    progress(1.0);
    Ok(Baked {
        page_size: size,
        pages: light,
        objects: objects
            .into_iter()
            .map(|laid| laid.map(|(laid, _)| laid))
            .collect(),
        hidden_texels,
    })
}

pub fn layout(scene: &Scene, settings: &Settings) -> (Vec<Result<LaidOut, Skipped>>, u32) {
    let (objects, pages) = lay_out(scene, settings);
    (
        objects
            .into_iter()
            .map(|laid| laid.map(|(laid, _)| laid))
            .collect(),
        pages,
    )
}

type Placed = (LaidOut, Vec<[Vec2; 3]>);

fn lay_out(scene: &Scene, settings: &Settings) -> (Vec<Result<Placed, Skipped>>, u32) {
    let size = settings.page_size;
    let padding = settings.padding;
    let mut density: Vec<f32> = scene
        .objects
        .iter()
        .map(|object| settings.texels_per_metre * object.scale.max(0.0))
        .collect();
    let mut result: Vec<Option<Skipped>> = vec![None; scene.objects.len()];
    let mut charts: Vec<Chart> = Vec::new();
    for (index, object) in scene.objects.iter().enumerate() {
        if object.scale <= 0.0 || object.indices.len() < 3 {
            result[index] = Some(Skipped::Nothing);
            continue;
        }
        let flat = flatten(object);
        if flat.len() as u32 > settings.max_charts {
            result[index] = Some(Skipped::TooManyCharts(flat.len() as u32));
            continue;
        }
        let largest = flat
            .iter()
            .map(|(_, low, high)| (*high - *low).max_element())
            .fold(0.0_f32, f32::max)
            .max(1e-6);
        let room = (size - 2 * padding - 2) as f32;
        if largest * density[index] > room {
            density[index] = room / largest;
        }
        for (triangles, low, high) in flat {
            let scale = density[index];
            let extent = ((high - low) * scale).ceil().max(Vec2::ONE);
            let offset = Vec2::splat(padding as f32 + 0.5);
            charts.push(Chart {
                object: index,
                triangles: triangles
                    .into_iter()
                    .map(|(triangle, corners)| {
                        (
                            triangle,
                            corners.map(|corner| (corner - low) * scale + offset),
                        )
                    })
                    .collect(),
                size: [
                    extent.x as u32 + 2 * padding + 1,
                    extent.y as u32 + 2 * padding + 1,
                ],
                at: None,
            });
        }
    }
    let pages = pack(&mut charts, size);
    let mut page_of: HashMap<usize, Option<u32>> = HashMap::new();
    for chart in &charts {
        let page = chart.at.map(|(page, _)| page);
        let entry = page_of.entry(chart.object).or_insert(page);
        if *entry != page {
            *entry = None;
        }
    }
    let mut laid: Vec<Result<Placed, Skipped>> = Vec::with_capacity(scene.objects.len());
    for (index, object) in scene.objects.iter().enumerate() {
        if let Some(skipped) = result[index].take() {
            laid.push(Err(skipped));
            continue;
        }
        let Some(Some(page)) = page_of.get(&index).copied() else {
            laid.push(Err(Skipped::TooLarge));
            continue;
        };
        let mut vertices: Vec<Vertex> = Vec::new();
        let mut uv2: Vec<Vec2> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut corners: Vec<[Vec2; 3]> = Vec::new();
        let mut texels = 0;
        for chart in charts.iter().filter(|chart| chart.object == index) {
            let (_, [x, y]) = chart.at.expect("placed");
            texels += chart.size[0] * chart.size[1];
            let origin = Vec2::new(x as f32, y as f32);
            let mut shared: HashMap<u32, u32> = HashMap::new();
            for (triangle, flat) in &chart.triangles {
                let mut placed = [Vec2::ZERO; 3];
                for corner in 0..3 {
                    let source = object.indices[triangle * 3 + corner];
                    let at = origin + flat[corner];
                    placed[corner] = at;
                    let vertex = *shared.entry(source).or_insert_with(|| {
                        vertices.push(object.vertices[source as usize]);
                        uv2.push(at / size as f32);
                        (vertices.len() - 1) as u32
                    });
                    indices.push(vertex);
                }
                corners.push(placed);
            }
        }
        laid.push(Ok((
            LaidOut {
                page,
                vertices,
                indices,
                uv2,
                texels,
            },
            corners,
        )));
    }
    (laid, pages)
}

#[allow(clippy::type_complexity)]
fn flatten(object: &Object) -> Vec<(Vec<(usize, [Vec2; 3])>, Vec2, Vec2)> {
    let triangles = object.indices.len() / 3;
    let world: Vec<Vec3> = object
        .vertices
        .iter()
        .map(|vertex| object.transform.transform_point3(vertex.position))
        .collect();
    let corner = |triangle: usize, at: usize| world[object.indices[triangle * 3 + at] as usize];
    let bounds = |points: &[[Vec2; 3]]| {
        let mut low = Vec2::splat(f32::INFINITY);
        let mut high = Vec2::splat(f32::NEG_INFINITY);
        for point in points.iter().flatten() {
            low = low.min(*point);
            high = high.max(*point);
        }
        (low, high)
    };
    if object.own_uvs {
        let (mut surface, mut flat_area) = (0.0, 0.0);
        let mut laid = Vec::with_capacity(triangles);
        for triangle in 0..triangles {
            let [a, b, c] = [0, 1, 2].map(|at| corner(triangle, at));
            surface += (b - a).cross(c - a).length() * 0.5;
            let uv =
                [0, 1, 2].map(|at| object.vertices[object.indices[triangle * 3 + at] as usize].uv2);
            flat_area += ((uv[1] - uv[0]).perp_dot(uv[2] - uv[0])).abs() * 0.5;
            laid.push((triangle, uv));
        }
        let metres = (surface / f32::max(flat_area, 1e-9)).sqrt();
        let laid: Vec<(usize, [Vec2; 3])> = laid
            .into_iter()
            .map(|(triangle, uv)| (triangle, uv.map(|uv| uv * metres)))
            .collect();
        let points: Vec<[Vec2; 3]> = laid.iter().map(|(_, uv)| *uv).collect();
        let (low, high) = bounds(&points);
        return vec![(laid, low, high)];
    }
    let normals: Vec<Vec3> = (0..triangles)
        .map(|triangle| {
            let [a, b, c] = [0, 1, 2].map(|at| corner(triangle, at));
            (b - a).cross(c - a).normalize_or_zero()
        })
        .collect();
    let key = |point: Vec3| (point * 1.0e4).round().as_ivec3();
    let mut edges: HashMap<([i32; 3], [i32; 3]), Vec<usize>> = HashMap::new();
    for triangle in 0..triangles {
        for at in 0..3 {
            let (a, b) = (
                key(corner(triangle, at)).to_array(),
                key(corner(triangle, (at + 1) % 3)).to_array(),
            );
            edges
                .entry(if a < b { (a, b) } else { (b, a) })
                .or_default()
                .push(triangle);
        }
    }
    let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); triangles];
    for sharing in edges.values() {
        for &one in sharing {
            for &other in sharing {
                if one != other {
                    neighbours[one].push(other);
                }
            }
        }
    }
    let mut chart_of = vec![usize::MAX; triangles];
    let mut charts = Vec::new();
    for seed in 0..triangles {
        if chart_of[seed] != usize::MAX || normals[seed] == Vec3::ZERO {
            continue;
        }
        let facing = normals[seed];
        let mut members = vec![seed];
        chart_of[seed] = charts.len();
        let mut next = 0;
        while next < members.len() {
            let triangle = members[next];
            next += 1;
            for &other in &neighbours[triangle] {
                if chart_of[other] == usize::MAX && normals[other].dot(facing) >= CHART_COSINE {
                    chart_of[other] = charts.len();
                    members.push(other);
                }
            }
        }
        let mean: Vec3 = members
            .iter()
            .map(|&t| normals[t])
            .sum::<Vec3>()
            .normalize_or(facing);
        let (tangent, bitangent) = mean.any_orthonormal_pair();
        let laid: Vec<(usize, [Vec2; 3])> = members
            .iter()
            .map(|&triangle| {
                (
                    triangle,
                    [0, 1, 2].map(|at| {
                        let point = corner(triangle, at);
                        Vec2::new(point.dot(tangent), point.dot(bitangent))
                    }),
                )
            })
            .collect();
        let points: Vec<[Vec2; 3]> = laid.iter().map(|(_, uv)| *uv).collect();
        let (low, high) = bounds(&points);
        charts.push((laid, low, high));
    }
    charts
}

fn pack(charts: &mut [Chart], size: u32) -> u32 {
    let mut order: Vec<usize> = (0..charts.len()).collect();
    order.sort_by(|a, b| {
        let (a_chart, b_chart) = (&charts[*a], &charts[*b]);
        a_chart
            .object
            .cmp(&b_chart.object)
            .then(b_chart.size[1].cmp(&a_chart.size[1]))
            .then(a.cmp(b))
    });
    let mut pages: Vec<Vec<(u32, u32, u32)>> = Vec::new();
    let fit = |shelves: &mut Vec<(u32, u32, u32)>, [width, height]: [u32; 2]| -> Option<[u32; 2]> {
        for shelf in shelves.iter_mut() {
            if height <= shelf.1 && shelf.2 + width <= size {
                let at = [shelf.2, shelf.0];
                shelf.2 += width;
                return Some(at);
            }
        }
        let top = shelves.last().map_or(0, |shelf| shelf.0 + shelf.1);
        (top + height <= size && width <= size).then(|| {
            shelves.push((top, height, width));
            [0, top]
        })
    };
    let mut start = 0;
    while start < order.len() {
        let object = charts[order[start]].object;
        let end = order[start..]
            .iter()
            .position(|&index| charts[index].object != object)
            .map_or(order.len(), |count| start + count);
        let group = &order[start..end];
        start = end;
        let candidates = pages.len() + usize::from((pages.len() as u32) < MAX_PAGES);
        for page in 0..candidates {
            let mut shelves = pages.get(page).cloned().unwrap_or_default();
            let places: Option<Vec<[u32; 2]>> = group
                .iter()
                .map(|&index| fit(&mut shelves, charts[index].size))
                .collect();
            if let Some(places) = places {
                for (&index, at) in group.iter().zip(places) {
                    charts[index].at = Some((page as u32, at));
                }
                if page == pages.len() {
                    pages.push(shelves);
                } else {
                    pages[page] = shelves;
                }
                break;
            }
        }
    }
    pages.len() as u32
}

#[derive(Clone, Copy, Debug)]
struct Texel {
    position: Vec3,
    normal: Vec3,
    footprint: f32,
}

fn rasterise(
    scene: &Scene,
    objects: &[Result<Placed, Skipped>],
    page: u32,
    size: u32,
) -> Vec<Option<Texel>> {
    let mut texels: Vec<Option<Texel>> = vec![None; (size * size) as usize];
    for (index, laid) in objects.iter().enumerate() {
        let Ok((laid, corners)) = laid else { continue };
        if laid.page != page {
            continue;
        }
        let object = &scene.objects[index];
        let normal_matrix = object.transform.inverse().transpose();
        for (triangle, uv) in corners.iter().enumerate() {
            let vertices =
                [0, 1, 2].map(|at| laid.vertices[laid.indices[triangle * 3 + at] as usize]);
            let positions = vertices.map(|v| object.transform.transform_point3(v.position));
            let normals = vertices.map(|v| {
                normal_matrix
                    .transform_vector3(v.normal)
                    .normalize_or_zero()
            });
            let face = (positions[1] - positions[0]).cross(positions[2] - positions[0]);
            let area = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]);
            if area.abs() < 1e-9 || face.length_squared() < 1e-14 {
                continue;
            }
            let face_normal = face.normalize();
            let footprint = (face.length() * 0.5 / (area.abs() * 0.5)).sqrt();
            for (x, y, [a, b, c], inside) in covered_texels(*uv, (size, size), 0.75) {
                let at = (y * size + x) as usize;
                if texels[at].is_some() && !inside {
                    continue;
                }
                let normal = (normals[0] * a + normals[1] * b + normals[2] * c)
                    .try_normalize()
                    .unwrap_or(face_normal);
                texels[at] = Some(Texel {
                    position: positions[0] * a + positions[1] * b + positions[2] * c,
                    normal,
                    footprint,
                });
            }
        }
    }
    texels
}

struct Surface {
    object: usize,
    lightmap: Option<(u32, [Vec2; 3])>,
}

struct World<'a> {
    scene: &'a Scene,
    bvh: Bvh,
    surfaces: Vec<Surface>,
    normals: Vec<Vec3>,
    size: u32,
}

impl<'a> World<'a> {
    fn build(scene: &'a Scene, objects: &[Result<Placed, Skipped>], size: u32) -> Self {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        let mut surfaces = Vec::new();
        let mut normals = Vec::new();
        for (index, object) in scene.objects.iter().enumerate() {
            let (vertices, triangles, corners, page) = match &objects[index] {
                Ok((laid, corners)) => (
                    &laid.vertices,
                    &laid.indices,
                    Some(corners),
                    Some(laid.page),
                ),
                Err(_) => (&object.vertices, &object.indices, None, None),
            };
            let base = positions.len() as u32;
            positions.extend(
                vertices
                    .iter()
                    .map(|v| object.transform.transform_point3(v.position)),
            );
            indices.extend(triangles.iter().map(|i| base + i));
            for triangle in 0..triangles.len() / 3 {
                let [a, b, c] =
                    [0, 1, 2].map(|at| positions[(base + triangles[triangle * 3 + at]) as usize]);
                normals.push((b - a).cross(c - a).normalize_or_zero());
                surfaces.push(Surface {
                    object: index,
                    lightmap: corners
                        .zip(page)
                        .map(|(corners, page)| (page, corners[triangle])),
                });
            }
        }
        Self {
            scene,
            bvh: Bvh::build(&positions, &indices),
            surfaces,
            normals,
            size,
        }
    }

    fn direct(&self, position: Vec3, normal: Vec3) -> Vec3 {
        let origin = position + normal * 1.0e-3;
        let mut total = Vec3::ZERO;
        for light in &self.scene.lights {
            match light {
                Light::Sun { direction, color } => {
                    let cosine = normal.dot(*direction);
                    if cosine > 0.0 && !self.bvh.occluded(origin, *direction, 1.0e4) {
                        total += *color * cosine;
                    }
                }
                Light::Lamp(lamp) => match lamp.shape {
                    LampShape::Point | LampShape::Spot { .. } => {
                        total += self.lamp(origin, normal, lamp);
                    }
                    LampShape::Surface { u, v, .. } | LampShape::Area { u, v, .. } => {
                        total += self.rectangle(origin, normal, lamp, u, v);
                    }
                },
            }
        }
        total
    }

    fn lamp(&self, origin: Vec3, normal: Vec3, lamp: &Lamp) -> Vec3 {
        let to_light = lamp.position - origin;
        let distance = to_light.length();
        let range = lamp.range;
        if distance >= range || distance <= 1e-6 {
            return Vec3::ZERO;
        }
        let direction = to_light / distance;
        let cosine = normal.dot(direction);
        if cosine <= 0.0 {
            return Vec3::ZERO;
        }
        let mut shape = 1.0;
        if let LampShape::Spot { cos_outer } = lamp.shape {
            shape = cone(lamp.facing, cos_outer, direction);
            if shape <= 0.0 {
                return Vec3::ZERO;
            }
        }
        let falloff = distance.max(0.14);
        let window = (1.0 - (distance / range).powi(4)).clamp(0.0, 1.0);
        if self.bvh.occluded(origin, direction, distance - 1e-3) {
            return Vec3::ZERO;
        }
        lamp.color
            * texture_factor(lamp, -direction)
            * (1.96 / (falloff * falloff))
            * window
            * window
            * shape
            * cosine
    }

    fn rectangle(&self, origin: Vec3, normal: Vec3, lamp: &Lamp, u: Vec3, v: Vec3) -> Vec3 {
        let extent_u = u.length();
        let unit_u = u / extent_u.max(0.001);
        let unit_v = lamp
            .facing
            .normalize_or_zero()
            .cross(unit_u)
            .normalize_or_zero();
        let extent_v = v.length();
        let from_centre = origin - lamp.position;
        let nearest = lamp.position
            + unit_u * from_centre.dot(unit_u).clamp(-extent_u, extent_u)
            + unit_v * from_centre.dot(unit_v).clamp(-extent_v, extent_v);
        let delta = nearest - origin;
        let distance = delta.length();
        if distance >= lamp.range {
            return Vec3::ZERO;
        }
        let direction = delta / distance.max(0.001);
        let facing_side = (-direction).dot(lamp.facing.normalize_or_zero());
        let (cone_factor, one_sided) = match lamp.shape {
            LampShape::Surface { cos_outer, .. } => (cone(lamp.facing, cos_outer, direction), true),
            LampShape::Area { two_sided, .. } => (1.0, !two_sided),
            _ => (1.0, true),
        };
        if cone_factor <= 0.0 || (one_sided && facing_side <= 0.0) {
            return Vec3::ZERO;
        }
        let window = (1.0 - (distance / lamp.range).powi(4)).clamp(0.0, 1.0);
        let side_v = unit_v * extent_v;
        let corners = [
            lamp.position + u - side_v,
            lamp.position - u - side_v,
            lamp.position - u + side_v,
            lamp.position + u + side_v,
        ];
        let solid = projected_solid_angle(origin, normal, &corners);
        if solid <= 0.0 {
            return Vec3::ZERO;
        }
        let mut seen = 0.0;
        for a in [-2.0 / 3.0, 0.0, 2.0 / 3.0] {
            for b in [-2.0 / 3.0, 0.0, 2.0 / 3.0] {
                let point = lamp.position + u * a + side_v * b;
                let to = point - origin;
                let length = to.length();
                if length > 1e-6
                    && to.dot(normal) > 0.0
                    && !self.bvh.occluded(origin, to / length, length - 1e-3)
                {
                    seen += 1.0 / 9.0;
                }
            }
        }
        let area = (4.0 * extent_u * extent_v).max(1e-5);
        let from_light = (origin - lamp.position).normalize_or_zero();
        lamp.color
            * texture_factor(lamp, from_light)
            * window
            * window
            * seen
            * cone_factor
            * solid
            * (0.98 / area)
    }

    #[allow(clippy::too_many_arguments)]
    fn gather(
        &self,
        texel: &Texel,
        direct: &[Vec<Vec3>],
        previous: &[Vec<[f32; 4]>],
        previous_sky: &[Vec<Vec3>],
        samples: u32,
        first: bool,
        mut state: u32,
    ) -> ([f32; 4], Vec3, bool) {
        let (tangent, bitangent) = texel.normal.any_orthonormal_pair();
        let origin = texel.position + texel.normal * (texel.footprint * 0.25).clamp(1.0e-3, 0.05);
        let mut light = Vec3::ZERO;
        let mut sky_seen = Vec3::ZERO;
        let (mut open, mut back) = (0u32, 0u32);
        for sample in 0..samples {
            let cells = (samples as f32).sqrt().ceil() as u32;
            let (cx, cy) = (sample % cells, sample / cells);
            let u = (cx as f32 + random(&mut state)) / cells as f32;
            let v = (cy as f32 + random(&mut state)) / cells as f32;
            let radius = u.sqrt();
            let angle = v * std::f32::consts::TAU;
            let local = Vec3::new(
                radius * angle.cos(),
                radius * angle.sin(),
                (1.0 - u).max(0.0).sqrt(),
            );
            let direction = tangent * local.x + bitangent * local.y + texel.normal * local.z;
            let Some(hit) = self.bvh.closest(origin, direction, 1.0e4) else {
                open += 1;
                sky_seen += self.sky_radiance(direction);
                continue;
            };
            let triangle = hit.triangle as usize;
            let facing = self.normals[triangle];
            let surface = &self.surfaces[triangle];
            let object = &self.scene.objects[surface.object];
            if facing.dot(direction) > 0.0 {
                back += 1;
                continue;
            }
            let point = origin + direction * hit.distance;
            let arriving = match surface.lightmap {
                Some((page, corners)) => {
                    let w = hit.weights();
                    let at = corners[0] * w[0] + corners[1] * w[1] + corners[2] * w[2];
                    let x = (at.x as u32).min(self.size - 1);
                    let y = (at.y as u32).min(self.size - 1);
                    let index = (y * self.size + x) as usize;
                    let before = previous[page as usize][index];
                    let lit = direct[page as usize][index];
                    let (share, sky) = if first {
                        (0.5, self.sky_radiance(facing) * 0.5)
                    } else {
                        (before[3], previous_sky[page as usize][index])
                    };
                    lit + Vec3::new(before[0], before[1], before[2])
                        + sky
                        + self.scene.indoor * (1.0 - share)
                }
                None => {
                    self.direct(point + facing * 1.0e-3, facing)
                        + (self.sky_radiance(facing) + self.scene.indoor) * 0.5
                }
            };
            light += object.albedo * arriving + object.emissive;
        }
        let count = samples.max(1) as f32;
        let inside = back as f32 > count * 0.25;
        (
            [
                light.x / count,
                light.y / count,
                light.z / count,
                open as f32 / count,
            ],
            sky_seen / count,
            inside,
        )
    }

    fn sky_radiance(&self, direction: Vec3) -> Vec3 {
        self.scene.sky
            + self
                .scene
                .sky_map
                .as_ref()
                .map_or(Vec3::ZERO, |map| map.radiance(direction))
    }
}

fn cone(axis: Vec3, cos_outer: f32, to_light: Vec3) -> f32 {
    let axis_cosine = (-to_light).dot(axis.normalize_or_zero());
    let inner = cos_outer + (1.0 - cos_outer) * 0.35;
    smoothstep(cos_outer, inner, axis_cosine)
}

fn projected_solid_angle(origin: Vec3, normal: Vec3, corners: &[Vec3; 4]) -> f32 {
    let mut clipped: Vec<Vec3> = Vec::with_capacity(5);
    for index in 0..4 {
        let a = corners[index] - origin;
        let b = corners[(index + 1) % 4] - origin;
        let (za, zb) = (a.dot(normal), b.dot(normal));
        if za >= 0.0 {
            clipped.push(a);
        }
        if (za >= 0.0) != (zb >= 0.0) {
            clipped.push(a.lerp(b, za / (za - zb)));
        }
    }
    if clipped.len() < 3 {
        return 0.0;
    }
    let points: Vec<Vec3> = clipped
        .iter()
        .map(|point| point.normalize_or_zero())
        .collect();
    let mut sum = 0.0;
    for index in 0..points.len() {
        let (a, b) = (points[index], points[(index + 1) % points.len()]);
        let cross = a.cross(b);
        let length = cross.length();
        if length > 1e-9 {
            sum += a.dot(b).clamp(-1.0, 1.0).acos() * cross.dot(normal) / length;
        }
    }
    sum.abs()
}

fn texture_factor(lamp: &Lamp, from_light: Vec3) -> Vec3 {
    if lamp.cookie.is_none() && lamp.profile.is_none() {
        return Vec3::ONE;
    }
    let axis = lamp.facing.normalize_or_zero();
    let reference = lamp.reference - axis * lamp.reference.dot(axis);
    let tangent = if reference.length_squared() < 1e-8 {
        let up = if axis.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
        up.cross(axis).normalize_or_zero()
    } else {
        reference.normalize()
    };
    let bitangent = axis.cross(tangent);
    let round = || {
        let down = from_light.dot(axis).clamp(-1.0, 1.0).acos() / std::f32::consts::PI;
        let across = (from_light.dot(bitangent).atan2(from_light.dot(tangent))
            / std::f32::consts::TAU)
            .rem_euclid(1.0);
        Vec2::new(across, down)
    };
    let mut factor = Vec3::ONE;
    if let Some(cookie) = &lamp.cookie {
        match lamp.shape {
            LampShape::Spot { cos_outer } | LampShape::Surface { cos_outer, .. } => {
                let along = from_light.dot(axis);
                let cosine = cos_outer.clamp(1e-3, 0.9999);
                let spread = (1.0 - cosine * cosine).sqrt() / cosine;
                let across = Vec2::new(from_light.dot(tangent), from_light.dot(bitangent))
                    / (along * spread).max(1e-4);
                let uv = Vec2::splat(0.5) + Vec2::new(0.5, -0.5) * across;
                if along <= 0.0 || uv.cmplt(Vec2::ZERO).any() || uv.cmpgt(Vec2::ONE).any() {
                    return Vec3::ZERO;
                }
                factor *= cookie.sample(uv);
            }
            LampShape::Area { .. } => {
                let across = Vec2::new(from_light.dot(tangent), from_light.dot(bitangent));
                let uv =
                    (Vec2::splat(0.5) + Vec2::new(0.5, -0.5) * across).clamp(Vec2::ZERO, Vec2::ONE);
                factor *= cookie.sample(uv);
            }
            LampShape::Point => factor *= cookie.sample(round()),
        }
    }
    if let Some(profile) = &lamp.profile {
        factor *= profile.sample(round()).x;
    }
    factor
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn seed(page: u32, texel: u32, bounce: u32) -> u32 {
    let mut state = page.wrapping_mul(0x9E37_79B9)
        ^ texel.wrapping_mul(0x85EB_CA6B)
        ^ bounce.wrapping_mul(0xC2B2_AE35);
    random(&mut state);
    state
}

fn random(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((*state >> ((*state >> 28) + 4)) ^ *state).wrapping_mul(277_803_737);
    ((word >> 22) ^ word) as f32 / 4_294_967_296.0
}

#[cfg(test)]
mod tests;
