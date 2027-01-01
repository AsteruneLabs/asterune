use glam::{Vec2, Vec3};

use crate::mesh::{Corner, EditableMesh, Face};

pub const SEGMENTS: u32 = 24;

pub const RINGS: u32 = 12;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Shape {
    #[default]
    Block,
    Ball,
    Cylinder,
    Wedge,
    InvertedWedge,
    CornerWedge,
    Prism,
    Pyramid,
}

pub const UV_TILE: f32 = 0.28;

pub fn part_mesh(shape: Shape, size: Vec3) -> EditableMesh {
    let size = Vec3::new(
        size.x.abs().max(crate::EPSILON),
        size.y.abs().max(crate::EPSILON),
        size.z.abs().max(crate::EPSILON),
    );
    let mut mesh = match shape {
        Shape::Block => block(size),
        Shape::Ball => ball(size),
        Shape::Cylinder => cylinder(size),
        Shape::Wedge => wedge(size, false),
        Shape::InvertedWedge => wedge(size, true),
        Shape::CornerWedge => corner_wedge(size),
        Shape::Prism => prism(size),
        Shape::Pyramid => pyramid(size),
    };
    mesh.weld(crate::EPSILON);
    mesh
}

pub fn block(size: Vec3) -> EditableMesh {
    let h = size * 0.5;
    let mut mesh = EditableMesh::with_capacity(8, 6);
    for corner in [
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, h.z),
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::new(-h.x, h.y, -h.z),
        Vec3::new(h.x, h.y, -h.z),
        Vec3::new(h.x, h.y, h.z),
        Vec3::new(-h.x, h.y, h.z),
    ] {
        mesh.add_vertex(corner);
    }
    for quad in [
        [1u32, 5, 6, 2],
        [4, 0, 3, 7],
        [7, 6, 5, 4],
        [0, 1, 2, 3],
        [3, 2, 6, 7],
        [1, 0, 4, 5],
    ] {
        mesh.push_face(smooth(quad.to_vec()));
    }
    mesh.project_box_uvs(UV_TILE);
    mesh
}

pub fn ball(size: Vec3) -> EditableMesh {
    let radius = size * 0.5;
    let mut mesh = EditableMesh::with_capacity((SEGMENTS * RINGS) as usize, 0);

    let top = mesh.add_vertex(Vec3::new(0.0, radius.y, 0.0));
    let bottom = mesh.add_vertex(Vec3::new(0.0, -radius.y, 0.0));
    let mut rings: Vec<Vec<u32>> = Vec::with_capacity(RINGS as usize - 1);
    for ring in 1..RINGS {
        let theta = std::f32::consts::PI * ring as f32 / RINGS as f32;
        let (sin, cos) = theta.sin_cos();
        let mut row = Vec::with_capacity(SEGMENTS as usize);
        for segment in 0..SEGMENTS {
            let phi = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
            let (sin_phi, cos_phi) = phi.sin_cos();
            row.push(mesh.add_vertex(Vec3::new(
                radius.x * sin * cos_phi,
                radius.y * cos,
                radius.z * sin * sin_phi,
            )));
        }
        rings.push(row);
    }

    let uv = |segment: u32, ring: u32| {
        Vec2::new(segment as f32 / SEGMENTS as f32, ring as f32 / RINGS as f32)
    };
    for segment in 0..SEGMENTS {
        let next = (segment + 1) % SEGMENTS;
        mesh.push_face(smooth_uv(
            vec![top, rings[0][next as usize], rings[0][segment as usize]],
            vec![
                Vec2::new((segment as f32 + 0.5) / SEGMENTS as f32, 0.0),
                uv(segment + 1, 1),
                uv(segment, 1),
            ],
        ));
        let last = rings.len() - 1;
        mesh.push_face(smooth_uv(
            vec![
                bottom,
                rings[last][segment as usize],
                rings[last][next as usize],
            ],
            vec![
                Vec2::new((segment as f32 + 0.5) / SEGMENTS as f32, 1.0),
                uv(segment, RINGS - 1),
                uv(segment + 1, RINGS - 1),
            ],
        ));
    }
    for ring in 0..rings.len().saturating_sub(1) {
        for segment in 0..SEGMENTS {
            let next = (segment + 1) % SEGMENTS;
            mesh.push_face(smooth_uv(
                vec![
                    rings[ring][segment as usize],
                    rings[ring][next as usize],
                    rings[ring + 1][next as usize],
                    rings[ring + 1][segment as usize],
                ],
                vec![
                    uv(segment, ring as u32 + 1),
                    uv(segment + 1, ring as u32 + 1),
                    uv(segment + 1, ring as u32 + 2),
                    uv(segment, ring as u32 + 2),
                ],
            ));
        }
    }
    mesh
}

pub fn cylinder(size: Vec3) -> EditableMesh {
    let half = size.x * 0.5;
    let radius = Vec2::new(size.y * 0.5, size.z * 0.5);
    let mut mesh = EditableMesh::with_capacity((SEGMENTS * 2) as usize, 0);
    let mut right = Vec::with_capacity(SEGMENTS as usize);
    let mut left = Vec::with_capacity(SEGMENTS as usize);
    for segment in 0..SEGMENTS {
        let angle = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
        let (sin, cos) = angle.sin_cos();
        let y = radius.x * cos;
        let z = radius.y * sin;
        right.push(mesh.add_vertex(Vec3::new(half, y, z)));
        left.push(mesh.add_vertex(Vec3::new(-half, y, z)));
    }

    for segment in 0..SEGMENTS as usize {
        let next = (segment + 1) % SEGMENTS as usize;
        let u = segment as f32 / SEGMENTS as f32;
        let next_u = (segment + 1) as f32 / SEGMENTS as f32;
        mesh.push_face(smooth_uv(
            vec![right[segment], left[segment], left[next], right[next]],
            vec![
                Vec2::new(u, 0.0),
                Vec2::new(u, 1.0),
                Vec2::new(next_u, 1.0),
                Vec2::new(next_u, 0.0),
            ],
        ));
    }

    let cap = |mesh: &mut EditableMesh, ring: &[u32], sign: f32| {
        let corners: Vec<Corner> = ring
            .iter()
            .map(|vertex| {
                let position = mesh.positions[*vertex as usize];
                let u = 0.5 + sign * position.z / size.z;
                Corner::new(*vertex, Vec2::new(u, 0.5 - position.y / size.y))
            })
            .collect();
        mesh.push_face(Face::new(corners));
    };
    cap(&mut mesh, &right, 1.0);
    let mut reversed = left.clone();
    reversed.reverse();
    cap(&mut mesh, &reversed, -1.0);
    mesh
}

pub fn wedge(size: Vec3, inverted: bool) -> EditableMesh {
    let h = size * 0.5;
    let flip = if inverted { -1.0 } else { 1.0 };
    let mut mesh = EditableMesh::with_capacity(6, 5);
    for corner in [
        Vec3::new(h.x, flip * h.y, h.z),
        Vec3::new(h.x, flip * -h.y, h.z),
        Vec3::new(h.x, flip * -h.y, -h.z),
        Vec3::new(-h.x, flip * h.y, h.z),
        Vec3::new(-h.x, flip * -h.y, h.z),
        Vec3::new(-h.x, flip * -h.y, -h.z),
    ] {
        mesh.add_vertex(corner);
    }
    let faces: [Vec<u32>; 5] = [
        vec![0, 3, 4, 1],
        vec![3, 0, 2, 5],
        vec![0, 1, 2],
        vec![3, 5, 4],
        vec![5, 2, 1, 4],
    ];
    for mut face in faces {
        if inverted {
            face.reverse();
        }
        mesh.push_face(smooth(face));
    }
    mesh.project_box_uvs(UV_TILE);
    mesh
}

pub fn corner_wedge(size: Vec3) -> EditableMesh {
    let h = size * 0.5;
    let mut mesh = EditableMesh::with_capacity(5, 5);
    for corner in [
        Vec3::new(h.x, -h.y, h.z),
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::new(h.x, h.y, -h.z),
    ] {
        mesh.add_vertex(corner);
    }
    for face in [
        vec![0u32, 3, 2, 1],
        vec![0, 1, 4],
        vec![1, 2, 4],
        vec![0, 4, 3],
        vec![3, 4, 2],
    ] {
        mesh.push_face(smooth(face));
    }
    mesh.project_box_uvs(UV_TILE);
    mesh
}

pub fn prism(size: Vec3) -> EditableMesh {
    let h = size * 0.5;
    let mut mesh = EditableMesh::with_capacity(6, 5);
    for corner in [
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::new(0.0, h.y, -h.z),
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::new(h.x, -h.y, h.z),
        Vec3::new(0.0, h.y, h.z),
    ] {
        mesh.add_vertex(corner);
    }
    for face in [
        vec![0u32, 2, 1],
        vec![3, 4, 5],
        vec![0, 1, 4, 3],
        vec![1, 2, 5, 4],
        vec![0, 3, 5, 2],
    ] {
        mesh.push_face(smooth(face));
    }
    mesh.project_box_uvs(UV_TILE);
    mesh
}

pub fn pyramid(size: Vec3) -> EditableMesh {
    let h = size * 0.5;
    let mut mesh = EditableMesh::with_capacity(5, 5);
    for corner in [
        Vec3::new(-h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, -h.z),
        Vec3::new(h.x, -h.y, h.z),
        Vec3::new(-h.x, -h.y, h.z),
        Vec3::new(0.0, h.y, 0.0),
    ] {
        mesh.add_vertex(corner);
    }
    for face in [
        vec![0u32, 1, 2, 3],
        vec![0, 4, 1],
        vec![1, 4, 2],
        vec![2, 4, 3],
        vec![3, 4, 0],
    ] {
        mesh.push_face(smooth(face));
    }
    mesh.project_box_uvs(UV_TILE);
    mesh
}

fn smooth(vertices: Vec<u32>) -> Face {
    let mut face = Face::new(vertices.into_iter().map(Corner::bare).collect());
    face.smooth = true;
    face
}

fn smooth_uv(vertices: Vec<u32>, uvs: Vec<Vec2>) -> Face {
    let mut face = Face::new(
        vertices
            .into_iter()
            .zip(uvs)
            .map(|(vertex, uv)| Corner::new(vertex, uv))
            .collect(),
    );
    face.smooth = true;
    face
}
