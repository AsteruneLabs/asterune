use glam::Vec3;

use crate::mesh::data::{Vertex, cuboid, pyramid, ramp, triangular_prism, truss};

pub fn decal_face(
    shape: asterune_runtime::instance::object::Shape,
    face: u8,
) -> (Vec<Vertex>, Vec<u32>) {
    let (source_vertices, source_indices) = match shape {
        asterune_runtime::instance::object::Shape::Block => cuboid(Vec3::ONE),
        asterune_runtime::instance::object::Shape::Ball => sphere(BALL_SEGMENTS, BALL_RINGS),
        asterune_runtime::instance::object::Shape::Cylinder => cylinder(CYLINDER_SEGMENTS),
        asterune_runtime::instance::object::Shape::Wedge => wedge(),
        asterune_runtime::instance::object::Shape::CornerWedge => corner_wedge(),
        asterune_runtime::instance::object::Shape::Truss => truss(),
        asterune_runtime::instance::object::Shape::Prism => triangular_prism(),
        asterune_runtime::instance::object::Shape::Pyramid => pyramid(),
        asterune_runtime::instance::object::Shape::Ramp => ramp(false),
        asterune_runtime::instance::object::Shape::InvertedRamp => ramp(true),
    };
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for triangle in source_indices.as_chunks::<3>().0 {
        let normal = triangle.iter().fold(Vec3::ZERO, |sum, index| {
            sum + Vec3::from_array(source_vertices[*index as usize].normal)
        });
        if dominant_face(normal) != face.min(5) {
            continue;
        }
        for index in triangle {
            let source = source_vertices[*index as usize];
            let base_position = Vec3::from_array(source.position);
            let position = base_position + Vec3::from_array(source.normal).normalize() * 0.006;
            indices.push(vertices.len() as u32);
            vertices.push(Vertex {
                position: position.to_array(),
                normal: source.normal,
                uv: decal_projection(base_position, face),
                ..Vertex::PLAIN
            });
        }
    }
    (vertices, indices)
}

fn dominant_face(normal: Vec3) -> u8 {
    let axis = normal.abs();
    if axis.x >= axis.y && axis.x >= axis.z {
        if normal.x >= 0.0 { 0 } else { 3 }
    } else if axis.y >= axis.z {
        if normal.y >= 0.0 { 1 } else { 4 }
    } else if normal.z >= 0.0 {
        2
    } else {
        5
    }
}

fn decal_projection(position: Vec3, face: u8) -> [f32; 2] {
    match face {
        0 => [0.5 - position.z, 0.5 - position.y],
        1 => [0.5 - position.x, 0.5 - position.z],
        2 => [0.5 + position.x, 0.5 - position.y],
        3 => [0.5 + position.z, 0.5 - position.y],
        4 => [0.5 + position.x, 0.5 + position.z],
        _ => [0.5 - position.x, 0.5 - position.y],
    }
}

pub const BALL_SEGMENTS: u32 = 48;
pub const BALL_RINGS: u32 = 24;
pub const BALL_LODS: [(u32, u32); 2] = [(24, 12), (12, 6)];
pub const CYLINDER_SEGMENTS: u32 = 48;

pub fn sphere(segments: u32, rings: u32) -> (Vec<Vertex>, Vec<u32>) {
    let segments = segments.max(8);
    let rings = rings.max(4);
    let mut vertices = Vec::with_capacity(((segments + 1) * (rings + 1)) as usize);
    for ring in 0..=rings {
        let v = ring as f32 / rings as f32;
        let latitude = std::f32::consts::PI * v;
        for segment in 0..=segments {
            let u = segment as f32 / segments as f32;
            let longitude = std::f32::consts::TAU * u;
            let normal = Vec3::new(
                latitude.sin() * longitude.cos(),
                latitude.cos(),
                latitude.sin() * longitude.sin(),
            );
            vertices.push(Vertex {
                position: (normal * 0.5).to_array(),
                normal: normal.to_array(),
                uv: [u, v],
                ..Vertex::PLAIN
            });
        }
    }
    let mut indices = Vec::with_capacity((segments * rings * 6) as usize);
    let stride = segments + 1;
    for ring in 0..rings {
        for segment in 0..segments {
            let a = ring * stride + segment;
            let b = a + stride;
            indices.extend_from_slice(&[a, a + 1, b, b, a + 1, b + 1]);
        }
    }
    (vertices, indices)
}

pub fn cylinder(segments: u32) -> (Vec<Vertex>, Vec<u32>) {
    let segments = segments.max(8);
    let mut vertices = Vec::with_capacity((segments * 4 + 2) as usize);
    let mut indices = Vec::with_capacity((segments * 12) as usize);

    for segment in 0..=segments {
        let u = segment as f32 / segments as f32;
        let angle = u * std::f32::consts::TAU;
        let normal = Vec3::new(0.0, angle.cos(), angle.sin());
        for (x, v) in [(-0.5, 1.0), (0.5, 0.0)] {
            vertices.push(Vertex {
                position: [x, normal.y * 0.5, normal.z * 0.5],
                normal: normal.to_array(),
                uv: [u, v],
                ..Vertex::PLAIN
            });
        }
    }
    for segment in 0..segments {
        let base = segment * 2;
        indices.extend_from_slice(&[base, base + 2, base + 1, base + 1, base + 2, base + 3]);
    }

    for (x, normal_x, reverse) in [(-0.5, -1.0, true), (0.5, 1.0, false)] {
        let center = vertices.len() as u32;
        vertices.push(Vertex {
            position: [x, 0.0, 0.0],
            normal: [normal_x, 0.0, 0.0],
            uv: [0.5, 0.5],
            ..Vertex::PLAIN
        });
        for segment in 0..segments {
            let angle = segment as f32 / segments as f32 * std::f32::consts::TAU;
            vertices.push(Vertex {
                position: [x, angle.cos() * 0.5, angle.sin() * 0.5],
                normal: [normal_x, 0.0, 0.0],
                uv: [angle.cos() * 0.5 + 0.5, angle.sin() * 0.5 + 0.5],
                ..Vertex::PLAIN
            });
        }
        for segment in 0..segments {
            let a = center + 1 + segment;
            let b = center + 1 + (segment + 1) % segments;
            if reverse {
                indices.extend_from_slice(&[center, b, a]);
            } else {
                indices.extend_from_slice(&[center, a, b]);
            }
        }
    }
    (vertices, indices)
}

pub fn wedge() -> (Vec<Vertex>, Vec<u32>) {
    let vertices = [
        Vec3::new(0.5, 0.5, 0.5),
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(-0.5, 0.5, 0.5),
        Vec3::new(-0.5, -0.5, 0.5),
        Vec3::new(-0.5, -0.5, -0.5),
    ];
    polyhedron(
        &vertices,
        &[
            &[0, 3, 4, 1],
            &[3, 0, 2, 5],
            &[0, 1, 2],
            &[3, 5, 4],
            &[5, 2, 1, 4],
        ],
    )
}

pub fn corner_wedge() -> (Vec<Vertex>, Vec<u32>) {
    let vertices = [
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(-0.5, -0.5, 0.5),
        Vec3::new(0.5, 0.5, -0.5),
    ];
    polyhedron(
        &vertices,
        &[
            &[0, 1, 4],
            &[0, 4, 3],
            &[2, 3, 4],
            &[1, 0, 3, 2],
            &[1, 2, 4],
        ],
    )
}

pub(super) fn polyhedron(points: &[Vec3], faces: &[&[usize]]) -> (Vec<Vertex>, Vec<u32>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let quad_uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    for face in faces {
        let base = vertices.len() as u32;
        let normal = (points[face[1]] - points[face[0]])
            .cross(points[face[2]] - points[face[0]])
            .normalize();
        for (index, point) in face.iter().map(|index| points[*index]).enumerate() {
            vertices.push(Vertex {
                position: point.to_array(),
                normal: normal.to_array(),
                uv: quad_uvs[index],
                ..Vertex::PLAIN
            });
        }
        for index in 1..face.len() - 1 {
            indices.extend_from_slice(&[base, base + index as u32, base + index as u32 + 1]);
        }
    }
    (vertices, indices)
}

pub fn append_cuboid(vertices: &mut Vec<Vertex>, indices: &mut Vec<u32>, size: Vec3, offset: Vec3) {
    let (verts, idx) = cuboid(size);
    let base = vertices.len() as u32;
    vertices.extend(verts.into_iter().map(|mut v| {
        v.position[0] += offset.x;
        v.position[1] += offset.y;
        v.position[2] += offset.z;
        v
    }));
    indices.extend(idx.into_iter().map(|i| i + base));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::data::{
        TrussStyle, block_subdivisions, subdivided_cuboid, truss_axis, truss_mesh, water_plane,
    };

    #[test]
    fn primitives_are_wound_outward() {
        let shapes: [(&str, (Vec<Vertex>, Vec<u32>)); 10] = [
            ("cuboid", cuboid(Vec3::ONE)),
            ("sphere", sphere(24, 12)),
            ("cylinder", cylinder(24)),
            ("wedge", wedge()),
            ("corner_wedge", corner_wedge()),
            ("truss", truss()),
            ("triangular_prism", triangular_prism()),
            ("pyramid", pyramid()),
            ("ramp", ramp(false)),
            ("inverted_ramp", ramp(true)),
        ];
        for (name, (vertices, indices)) in shapes {
            for (triangle_index, triangle) in indices.as_chunks::<3>().0.iter().enumerate() {
                let corners: Vec<Vec3> = triangle
                    .iter()
                    .map(|index| Vec3::from_array(vertices[*index as usize].position))
                    .collect();
                let face = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
                if face.length() < 1e-6 {
                    continue;
                }
                let vertex_normal = triangle.iter().fold(Vec3::ZERO, |sum, index| {
                    sum + Vec3::from_array(vertices[*index as usize].normal)
                });
                assert!(
                    face.dot(vertex_normal) > 0.0,
                    "{name} triangle {triangle_index} is wound against its normals"
                );
            }
        }
    }

    #[test]
    fn huge_blocks_split_into_bounded_quads() {
        assert_eq!(block_subdivisions(Vec3::splat(143.36)), [1, 1, 1]);
        assert_eq!(
            block_subdivisions(Vec3::new(6720.0, 44.31, 6720.0)),
            [47, 1, 47]
        );
        assert_eq!(block_subdivisions(Vec3::splat(f32::MAX)), [64; 3]);

        let subdivisions = [3, 2, 4];
        let (vertices, indices) = subdivided_cuboid(subdivisions);
        let expected_quads = 2 * (3 * 2 + 4 * 2 + 3 * 4);
        assert_eq!(indices.len(), expected_quads * 6);
        assert!(
            indices
                .iter()
                .all(|index| (*index as usize) < vertices.len())
        );
        assert!(vertices.iter().all(|vertex| {
            Vec3::from_array(vertex.position).abs().max_element() <= 0.5
                && (Vec3::from_array(vertex.normal).length() - 1.0).abs() < 1e-6
                && vertex.uv.iter().all(|value| (0.0..=1.0).contains(value))
        }));
        for triangle in indices.as_chunks::<3>().0 {
            let a = Vec3::from_array(vertices[triangle[0] as usize].position);
            let b = Vec3::from_array(vertices[triangle[1] as usize].position);
            let c = Vec3::from_array(vertices[triangle[2] as usize].position);
            let normal = Vec3::from_array(vertices[triangle[0] as usize].normal);
            assert!((b - a).cross(c - a).dot(normal) > 0.0);
        }
    }

    #[test]
    fn wedge_meshes_closed_with_unit_normals() {
        for (vertices, indices, expected_triangles) in [
            {
                let (vertices, indices) = wedge();
                (vertices, indices, 8)
            },
            {
                let (vertices, indices) = corner_wedge();
                (vertices, indices, 6)
            },
        ] {
            assert_eq!(indices.len(), expected_triangles * 3);
            assert!(
                indices
                    .iter()
                    .all(|index| (*index as usize) < vertices.len())
            );
            assert!(vertices.iter().all(|vertex| {
                (Vec3::from_array(vertex.normal).length() - 1.0).abs() < 1e-6
                    && Vec3::from_array(vertex.position).abs().max_element() <= 0.5
            }));
        }
    }

    #[test]
    fn truss_lattice_repeats_along_long_axis() {
        let short = truss_mesh(Vec3::new(2.0, 2.0, 4.0), TrussStyle::Alternating);
        let long = truss_mesh(Vec3::new(2.0, 2.0, 20.0), TrussStyle::Alternating);
        assert!(
            long.0.len() > short.0.len() * 3,
            "ten segments should carry several times the geometry of two: {} vs {}",
            long.0.len(),
            short.0.len()
        );

        let bare = truss_mesh(Vec3::new(2.0, 2.0, 20.0), TrussStyle::NoCross);
        assert!(bare.0.len() < long.0.len());
        assert!(!bare.1.is_empty());
    }

    #[test]
    fn truss_mesh_fills_bounds() {
        for size in [
            Vec3::new(2.0, 2.0, 20.0),
            Vec3::new(20.0, 2.0, 2.0),
            Vec3::new(2.0, 12.0, 2.0),
            Vec3::new(5.0, 5.0, 5.0),
            Vec3::new(3.0, 7.0, 4.0),
        ] {
            let (vertices, indices) = truss_mesh(size, TrussStyle::Alternating);
            assert_eq!(indices.len() % 3, 0);
            assert!(
                indices
                    .iter()
                    .all(|index| (*index as usize) < vertices.len())
            );
            for axis in 0..3 {
                let (near, far) = vertices.iter().fold(
                    (f32::INFINITY, f32::NEG_INFINITY),
                    |(near, far), vertex| {
                        let value = vertex.position[axis];
                        (near.min(value), far.max(value))
                    },
                );
                assert!(
                    (near + 0.5).abs() < 1e-3 && (far - 0.5).abs() < 1e-3,
                    "{size:?} axis {axis} spans {near}..{far} of the box it fills"
                );
            }
            assert!(vertices.iter().all(|vertex| {
                Vec3::from_array(vertex.position).is_finite()
                    && Vec3::from_array(vertex.normal).is_finite()
                    && Vec3::from_array(vertex.normal) != Vec3::ZERO
            }));
        }
    }

    #[test]
    fn truss_dimensions() {
        for size in [
            Vec3::new(2.0, 2.0, 20.0),
            Vec3::new(20.0, 2.0, 2.0),
            Vec3::new(2.0, 12.0, 2.0),
        ] {
            let (vertices, _) = truss_mesh(size, TrussStyle::Alternating);
            let axis = truss_axis(size);
            for cross in [0, 1, 2].into_iter().filter(|value| *value != axis) {
                let extent = vertices.iter().fold(0.0_f32, |widest, vertex| {
                    widest.max((vertex.position[cross] * size[cross]).abs())
                });
                assert!(
                    (extent - 1.0).abs() < 1e-3,
                    "{size:?} axis {cross} spans {extent} metres from the middle, not one",
                );
            }
            assert!(
                (size[axis] / 2.0 - (size[axis] / 2.0).round()).abs() < 1e-3,
                "{size:?} is not whole sections to begin with",
            );
        }
    }

    #[test]
    fn decal_faces_exist_for_curved_primitives() {
        for shape in [
            asterune_runtime::instance::object::Shape::Block,
            asterune_runtime::instance::object::Shape::Ball,
            asterune_runtime::instance::object::Shape::Cylinder,
        ] {
            for face in 0..6 {
                let (vertices, indices) = decal_face(shape, face);
                assert!(!indices.is_empty(), "missing {shape:?} face {face}");
                assert_eq!(indices.len() % 3, 0);
                assert!(
                    vertices
                        .iter()
                        .all(|vertex| Vec3::from_array(vertex.position).is_finite()
                            && vertex.uv.iter().all(|value| value.is_finite()))
                );
            }
        }
    }

    #[test]
    fn water_plane_tessellation() {
        let (vertices, indices) = water_plane(32);
        assert_eq!(vertices.len(), 33 * 33);
        assert_eq!(indices.len(), 32 * 32 * 6);
        assert!(vertices.iter().all(|vertex| {
            vertex.position[1] == 0.5
                && vertex.position[0].abs() <= 0.5
                && vertex.position[2].abs() <= 0.5
                && vertex.normal[0] == 1.0 / 32.0
        }));
    }

    #[test]
    fn generated_shapes_closed_and_bounded() {
        let shapes = [triangular_prism(), pyramid(), ramp(false), ramp(true)];
        for (vertices, indices) in shapes {
            assert!(!indices.is_empty());
            assert_eq!(indices.len() % 3, 0);
            assert!(indices.iter().all(|i| (*i as usize) < vertices.len()));
            assert!(
                vertices
                    .iter()
                    .all(|v| Vec3::from_array(v.position).abs().max_element() <= 0.5)
            );
        }
        for style in [
            TrussStyle::Alternating,
            TrussStyle::Bridge,
            TrussStyle::NoCross,
        ] {
            assert!(!truss_mesh(Vec3::new(2.0, 2.0, 8.0), style).1.is_empty());
        }
    }
}
