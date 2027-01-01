use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, bail};
use glam::{DMat3, DMat4, DVec3, Vec2, Vec3};

use super::material::srgb_to_linear;
use super::tree::{Node, Prop};

pub(crate) struct Surface {
    pub slot: usize,
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub points: Vec<u32>,
}

pub(crate) struct Read {
    pub surfaces: Vec<Surface>,
    pub skipped_lines: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Mapping {
    PolygonVertex,
    Vertex,
    Polygon,
    AllSame,
}

struct Layer {
    mapping: Mapping,
    index: Vec<i64>,
}

impl Layer {
    fn read(node: &Node<'_>, index_name: &str) -> Result<Self> {
        let mapping = match node.value("MappingInformationType").and_then(Prop::as_str) {
            Some("ByPolygonVertex") => Mapping::PolygonVertex,
            Some("ByVertice" | "ByVertex" | "ByControlPoint") => Mapping::Vertex,
            Some("ByPolygon") => Mapping::Polygon,
            Some("AllSame") => Mapping::AllSame,
            Some(other) => bail!("FBX layer mapping {other:?} is not supported"),
            None => Mapping::PolygonVertex,
        };
        let indexed = matches!(
            node.value("ReferenceInformationType")
                .and_then(Prop::as_str),
            Some("IndexToDirect" | "Index")
        );
        Ok(Self {
            mapping,
            index: if indexed {
                node.array_i64(index_name)?
            } else {
                Vec::new()
            },
        })
    }

    fn element(&self, corner: usize, point: usize, polygon: usize) -> Option<usize> {
        let at = match self.mapping {
            Mapping::PolygonVertex => corner,
            Mapping::Vertex => point,
            Mapping::Polygon => polygon,
            Mapping::AllSame => 0,
        };
        if self.index.is_empty() {
            Some(at)
        } else {
            usize::try_from(*self.index.get(at)?).ok()
        }
    }
}

pub(crate) fn read(geometry: &Node<'_>, bake: DMat4, uv_sets: &[Option<String>]) -> Result<Read> {
    let raw_points = geometry.array_f64("Vertices")?;
    let polygon_index = geometry.array_i64("PolygonVertexIndex")?;
    let normal_matrix = DMat3::from_mat4(bake).inverse().transpose();
    let points: Vec<Vec3> = raw_points
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| {
            bake.transform_point3(DVec3::new(p[0], p[1], p[2]))
                .as_vec3()
        })
        .collect();

    let first = |name: &str| geometry.children_named(name).next();
    let normal_layer = first("LayerElementNormal");
    let normals_data: Vec<f64> = match normal_layer {
        Some(layer) => layer.array_f64("Normals")?,
        None => Vec::new(),
    };
    let normal_map = match normal_layer {
        Some(layer) if !normals_data.is_empty() => Some(Layer::read(layer, "NormalsIndex")?),
        _ => None,
    };
    let uv_layers: Vec<_> = geometry
        .children_named("LayerElementUV")
        .map(|layer| -> Result<_> {
            let data = layer.array_f64("UV")?;
            let map = if data.is_empty() {
                None
            } else {
                Some(Layer::read(layer, "UVIndex")?)
            };
            Ok((layer.value("Name").and_then(Prop::as_str), map, data))
        })
        .collect::<Result<_>>()?;
    let material_layer = first("LayerElementMaterial");
    let (material_map, material_data) = match material_layer {
        Some(layer) => {
            let data = layer.array_i64("Materials")?;
            let mut map = Layer::read(layer, "")?;
            map.index.clear();
            (Some(map), data)
        }
        None => (None, Vec::new()),
    };
    let color_layer = first("LayerElementColor");
    let colors_data: Vec<f64> = match color_layer {
        Some(layer) => layer.array_f64("Colors")?,
        None => Vec::new(),
    };
    let color_map = match color_layer {
        Some(layer)
            if colors_data
                .as_chunks::<4>()
                .0
                .iter()
                .any(|c| *c != [1.0; 4]) =>
        {
            Some(Layer::read(layer, "ColorIndex")?)
        }
        _ => None,
    };
    let direct_normals = normal_map.as_ref().is_some_and(|map| map.index.is_empty());

    let normal_at = |element: usize| -> Option<Vec3> {
        let start = element.checked_mul(3)?;
        let n = normals_data.get(start..start.checked_add(3)?)?;
        Some(
            (normal_matrix * DVec3::new(n[0], n[1], n[2]))
                .normalize_or_zero()
                .as_vec3(),
        )
    };

    let color_at = |element: usize| -> Option<[f32; 4]> {
        let color = colors_data.as_chunks::<4>().0.get(element)?;
        let linear = |channel: f64| srgb_to_linear((channel as f32).clamp(0.0, 1.0));
        let [r, g, b, a] = *color;
        Some([linear(r), linear(g), linear(b), a as f32])
    };

    struct Builder {
        positions: Vec<Vec3>,
        normals: Vec<Vec3>,
        uvs: Vec<Vec2>,
        colors: Vec<[f32; 4]>,
        indices: Vec<u32>,
        points: Vec<u32>,
        seen: HashMap<(u32, u64, u32, [u32; 4]), u32>,
    }
    let mut slots: BTreeMap<usize, Builder> = BTreeMap::new();
    let mut skipped_lines = false;
    let mut corners: Vec<(usize, usize)> = Vec::with_capacity(8);
    let mut triangles: Vec<[usize; 3]> = Vec::with_capacity(8);
    let mut polygon = 0usize;
    let mut start = 0usize;
    for (corner, raw) in polygon_index.iter().enumerate() {
        let last = *raw < 0;
        let point = if last { !*raw } else { *raw } as usize;
        corners.push((corner, point));
        if !last {
            continue;
        }
        let count = corner + 1 - start;
        start = corner + 1;
        let this_polygon = polygon;
        polygon += 1;
        if corners.iter().any(|(_, point)| *point >= points.len()) {
            bail!("an FBX polygon references a missing control point");
        }
        if count < 3 {
            skipped_lines = true;
            corners.clear();
            continue;
        }
        let slot = material_map
            .as_ref()
            .and_then(|map| map.element(corner, 0, this_polygon))
            .and_then(|element| material_data.get(element))
            .map_or(0, |slot| (*slot).max(0) as usize);
        let uv_set = uv_sets.get(slot).and_then(Option::as_deref);
        let uv_layer = uv_set
            .and_then(|name| uv_layers.iter().find(|layer| layer.0 == Some(name)))
            .or_else(|| uv_layers.first());
        let uv_map = uv_layer.and_then(|layer| layer.1.as_ref());
        let uv_at = |element: usize| -> Option<Vec2> {
            let start = element.checked_mul(2)?;
            let uv = uv_layer?.2.get(start..start.checked_add(2)?)?;
            Some(Vec2::new(uv[0] as f32, 1.0 - uv[1] as f32))
        };
        let builder = slots.entry(slot).or_insert_with(|| Builder {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            indices: Vec::new(),
            points: Vec::new(),
            seen: HashMap::new(),
        });
        triangles.clear();
        triangulate(&corners, &points, &mut triangles);
        if bake.determinant() < 0.0 {
            for triangle in &mut triangles {
                triangle.swap(1, 2);
            }
        }
        let mut vertex = |(corner, point): (usize, usize)| -> u32 {
            let normal = normal_map
                .as_ref()
                .and_then(|map| map.element(corner, point, this_polygon));
            let uv = uv_map.and_then(|map| map.element(corner, point, this_polygon));
            let normal_value = normal.and_then(normal_at);
            let normal_key = match (normal_value, direct_normals) {
                (Some(value), true) => quantized(value),
                _ => normal.map_or(u64::MAX, |n| n as u64),
            };
            let color = color_map
                .as_ref()
                .and_then(|map| map.element(corner, point, this_polygon))
                .and_then(color_at)
                .unwrap_or([1.0; 4]);
            let key = (
                point as u32,
                normal_key,
                uv.map_or(u32::MAX, |n| n as u32),
                color.map(f32::to_bits),
            );
            if let Some(index) = builder.seen.get(&key) {
                return *index;
            }
            let index = builder.positions.len() as u32;
            builder.positions.push(points[point]);
            builder.points.push(point as u32);
            if normal_map.is_some() {
                builder.normals.push(normal_value.unwrap_or(Vec3::ZERO));
            }
            if uv_map.is_some() {
                builder.uvs.push(uv.and_then(uv_at).unwrap_or(Vec2::ZERO));
            }
            if color_map.is_some() {
                builder.colors.push(color);
            }
            builder.seen.insert(key, index);
            index
        };
        for triangle in &triangles {
            for &at in triangle {
                let index = vertex(corners[at]);
                builder.indices.push(index);
            }
        }
        corners.clear();
    }
    if !corners.is_empty() {
        bail!("the last FBX polygon has no terminating index");
    }
    let surfaces = slots
        .into_iter()
        .filter_map(|(slot, builder)| {
            (!builder.indices.is_empty()).then_some(Surface {
                slot,
                positions: builder.positions,
                normals: builder.normals,
                uvs: builder.uvs,
                colors: builder.colors,
                indices: builder.indices,
                points: builder.points,
            })
        })
        .collect();
    Ok(Read {
        surfaces,
        skipped_lines,
    })
}

fn quantized(normal: Vec3) -> u64 {
    let lane = |value: f32| ((value.clamp(-1.0, 1.0) * 0.5 + 0.5) * 2_097_151.0).round() as u64;
    lane(normal.x) | (lane(normal.y) << 21) | (lane(normal.z) << 42)
}

fn triangulate(corners: &[(usize, usize)], points: &[Vec3], out: &mut Vec<[usize; 3]>) {
    let count = corners.len();
    let at = |i: usize| points[corners[i].1];
    if count == 3 {
        out.push([0, 1, 2]);
        return;
    }
    if count == 4 {
        let (a, b, c, d) = (at(0), at(1), at(2), at(3));
        let first = (b - a).cross(c - a).dot((c - a).cross(d - a));
        if first >= 0.0 {
            out.extend([[0, 1, 2], [0, 2, 3]]);
        } else {
            out.extend([[0, 1, 3], [1, 2, 3]]);
        }
        return;
    }
    let mut normal = Vec3::ZERO;
    for i in 0..count {
        let (p, q) = (at(i), at((i + 1) % count));
        normal += Vec3::new(
            (p.y - q.y) * (p.z + q.z),
            (p.z - q.z) * (p.x + q.x),
            (p.x - q.x) * (p.y + q.y),
        );
    }
    let normal = normal.normalize_or(Vec3::Z);
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    let flat: Vec<Vec2> = (0..count)
        .map(|i| Vec2::new(at(i).dot(u), at(i).dot(v)))
        .collect();
    let mut remaining: Vec<usize> = (0..count).collect();
    let cross = |a: Vec2, b: Vec2, c: Vec2| (b - a).perp_dot(c - a);
    let mut guard = 0;
    while remaining.len() > 3 && guard < count * count {
        guard += 1;
        let n = remaining.len();
        let mut clipped = false;
        for i in 0..n {
            let (ia, ib, ic) = (
                remaining[(i + n - 1) % n],
                remaining[i],
                remaining[(i + 1) % n],
            );
            let (a, b, c) = (flat[ia], flat[ib], flat[ic]);
            if cross(a, b, c) <= 0.0 {
                continue;
            }
            let inside = remaining.iter().any(|&other| {
                if other == ia || other == ib || other == ic {
                    return false;
                }
                let p = flat[other];
                cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
            });
            if inside {
                continue;
            }
            out.push([ia, ib, ic]);
            remaining.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    for i in 1..remaining.len().saturating_sub(1) {
        out.push([remaining[0], remaining[i], remaining[i + 1]]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_slots_choose_own_uv_layers() {
        let nodes = super::super::tree::parse_ascii(
            r#"Geometry: 1, "Mesh", "Mesh" {
            Vertices: *9 { a: 0,0,0,1,0,0,0,1,0 }
            PolygonVertexIndex: *6 { a: 0,1,-3,0,1,-3 }
            LayerElementMaterial: 0 {
                MappingInformationType: "ByPolygon"
                Materials: *2 { a: 0,1 }
            }
            LayerElementUV: 0 {
                Name: "First"
                MappingInformationType: "AllSame"
                UV: *2 { a: 0,0 }
            }
            LayerElementUV: 1 {
                Name: "Second"
                MappingInformationType: "AllSame"
                UV: *2 { a: 0.5,0.25 }
            }
        }"#,
        )
        .unwrap();
        let mesh = read(
            &nodes[0],
            DMat4::IDENTITY,
            &[Some("First".into()), Some("Second".into())],
        )
        .unwrap();
        assert!(
            mesh.surfaces[0]
                .uvs
                .iter()
                .all(|uv| *uv == Vec2::new(0.0, 1.0))
        );
        assert!(
            mesh.surfaces[1]
                .uvs
                .iter()
                .all(|uv| *uv == Vec2::new(0.5, 0.75))
        );
    }

    #[test]
    fn mirrored_geometric_transforms_keep_front_faces_and_sparse_slots() {
        let nodes = super::super::tree::parse_ascii(
            r#"Geometry: 1, "Triangle", "Mesh" {
            Vertices: *9 { a: 0,0,0,1,0,0,0,1,0 }
            PolygonVertexIndex: *3 { a: 0,1,-3 }
            LayerElementNormal: 0 {
                MappingInformationType: "AllSame"
                ReferenceInformationType: "Direct"
                Normals: *3 { a: 0,0,1 }
            }
            LayerElementMaterial: 0 {
                MappingInformationType: "AllSame"
                ReferenceInformationType: "IndexToDirect"
                Materials: *1 { a: 2147483647 }
            }
        }"#,
        )
        .unwrap();
        let read = read(
            &nodes[0],
            DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0)),
            &[],
        )
        .unwrap();
        assert_eq!(read.surfaces.len(), 1);
        assert_eq!(read.surfaces[0].slot, 2147483647);
        let surface = &read.surfaces[0];
        let indices: [u32; 3] = surface.indices[..3].try_into().unwrap();
        let [a, b, c] = indices.map(|i| surface.positions[i as usize]);
        assert!((b - a).cross(c - a).dot(surface.normals[0]) > 0.0);
    }

    #[test]
    fn concave_triangulation_preserves_notch() {
        let points = [
            Vec3::new(0., 0., 0.),
            Vec3::new(2., 0., 0.),
            Vec3::new(2., 1., 0.),
            Vec3::new(1., 1., 0.),
            Vec3::new(1., 2., 0.),
            Vec3::new(0., 2., 0.),
        ];
        let corners: Vec<(usize, usize)> = (0..6).map(|i| (i, i)).collect();
        let mut out = Vec::new();
        triangulate(&corners, &points, &mut out);
        assert_eq!(out.len(), 4);
        let area: f32 = out
            .iter()
            .map(|t| {
                let (a, b, c) = (points[t[0]], points[t[1]], points[t[2]]);
                (b - a).cross(c - a).z * 0.5
            })
            .sum();
        assert!((area - 3.0).abs() < 1e-5, "{area}");
        assert!(out.iter().all(|t| {
            let (a, b, c) = (points[t[0]], points[t[1]], points[t[2]]);
            (b - a).cross(c - a).z > 0.0
        }));
    }
}
