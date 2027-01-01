use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::mesh::shapes::{polyhedron, wedge};

pub const TEX_SIZE: u32 = 1024;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Debug, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv2: [f32; 2],
    pub color: [u16; 4],
}

impl Vertex {
    pub const PLAIN: Self = Self {
        position: [0.0; 3],
        normal: [0.0; 3],
        uv: [0.0; 2],
        uv2: [0.0; 2],
        color: [u16::MAX; 4],
    };

    pub const ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 14 => Float32x2, 15 => Unorm16x4
    ];

    pub fn linear_color(color: [f32; 4]) -> [u16; 4] {
        color.map(|value| (value.clamp(0.0, 1.0) * 65535.0).round() as u16)
    }

    pub fn lightmap_uv(page: u32, uv: [f32; 2]) -> [f32; 2] {
        [
            uv[0].clamp(0.0, 1.0) + 2.0 * (page as f32 + 1.0),
            uv[1].clamp(0.0, 1.0),
        ]
    }
}

#[derive(Clone)]
pub struct MeshData {
    pub name: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub transform: Mat4,
    pub texture_rgba: Option<Arc<[u8]>>,
    pub texture_size: u32,
    pub base_color: [f32; 4],
}

impl MeshData {
    pub fn from_geometry(name: &str, vertices: Vec<Vertex>, indices: Vec<u32>) -> Self {
        Self {
            name: name.to_owned(),
            vertices,
            indices,
            transform: Mat4::IDENTITY,
            texture_rgba: None,
            texture_size: TEX_SIZE,
            base_color: [1.0; 4],
        }
    }
}

pub fn billboard_quad() -> (Vec<Vertex>, Vec<u32>) {
    let corners = [
        (Vec3::new(-0.5, -0.5, 0.0), [0.0, 1.0]),
        (Vec3::new(0.5, -0.5, 0.0), [1.0, 1.0]),
        (Vec3::new(0.5, 0.5, 0.0), [1.0, 0.0]),
        (Vec3::new(-0.5, 0.5, 0.0), [0.0, 0.0]),
    ];
    let mut vertices = Vec::with_capacity(8);
    for normal in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        for (corner, uv) in corners {
            vertices.push(Vertex {
                position: corner.to_array(),
                normal,
                uv,
                ..Vertex::PLAIN
            });
        }
    }
    let indices = vec![0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6];
    (vertices, indices)
}

pub fn cuboid(size: Vec3) -> (Vec<Vertex>, Vec<u32>) {
    let h = size * 0.5;
    let faces: [([f32; 3], [Vec3; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, h.y, h.z),
                Vec3::new(-h.x, h.y, h.z),
            ],
        ),
        (
            [0.0, 0.0, -1.0],
            [
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(-h.x, h.y, -h.z),
                Vec3::new(h.x, h.y, -h.z),
            ],
        ),
        (
            [1.0, 0.0, 0.0],
            [
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(h.x, h.y, -h.z),
                Vec3::new(h.x, h.y, h.z),
            ],
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(-h.x, h.y, h.z),
                Vec3::new(-h.x, h.y, -h.z),
            ],
        ),
        (
            [0.0, 1.0, 0.0],
            [
                Vec3::new(-h.x, h.y, h.z),
                Vec3::new(h.x, h.y, h.z),
                Vec3::new(h.x, h.y, -h.z),
                Vec3::new(-h.x, h.y, -h.z),
            ],
        ),
        (
            [0.0, -1.0, 0.0],
            [
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(-h.x, -h.y, h.z),
            ],
        ),
    ];

    let uvs = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (normal, corners) in faces {
        let base = vertices.len() as u32;
        for (corner, uv) in corners.iter().zip(uvs.iter()) {
            vertices.push(Vertex {
                position: corner.to_array(),
                normal,
                uv: *uv,
                ..Vertex::PLAIN
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

pub fn cuboid_depth(size: Vec3) -> (Vec<Vertex>, Vec<u32>) {
    let h = size * 0.5;
    let corners = [
        [-h.x, -h.y, h.z],
        [h.x, -h.y, h.z],
        [h.x, h.y, h.z],
        [-h.x, h.y, h.z],
        [-h.x, -h.y, -h.z],
        [h.x, -h.y, -h.z],
        [h.x, h.y, -h.z],
        [-h.x, h.y, -h.z],
    ];
    let vertices = corners
        .into_iter()
        .map(|position| Vertex {
            position,
            ..Vertex::PLAIN
        })
        .collect();
    let indices = vec![
        0, 1, 2, 0, 2, 3, 5, 4, 7, 5, 7, 6, 1, 5, 6, 1, 6, 2, 4, 0, 3, 4, 3, 7, 3, 2, 6, 3, 6, 7,
        4, 5, 1, 4, 1, 0,
    ];
    (vertices, indices)
}

const MAX_BLOCK_QUAD_EDGE: f32 = 143.36;
const MAX_BLOCK_SUBDIVISIONS: u8 = 64;

pub fn block_subdivisions(size: Vec3) -> [u8; 3] {
    size.abs().to_array().map(|extent| {
        if !extent.is_finite() {
            return 1;
        }
        (extent / MAX_BLOCK_QUAD_EDGE)
            .ceil()
            .clamp(1.0, f32::from(MAX_BLOCK_SUBDIVISIONS)) as u8
    })
}

pub fn subdivided_cuboid(subdivisions: [u8; 3]) -> (Vec<Vertex>, Vec<u32>) {
    let h = Vec3::splat(0.5);
    let faces: [([f32; 3], [Vec3; 4], usize, usize); 6] = [
        (
            [0.0, 0.0, 1.0],
            [
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, h.y, h.z),
                Vec3::new(-h.x, h.y, h.z),
            ],
            0,
            1,
        ),
        (
            [0.0, 0.0, -1.0],
            [
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(-h.x, h.y, -h.z),
                Vec3::new(h.x, h.y, -h.z),
            ],
            0,
            1,
        ),
        (
            [1.0, 0.0, 0.0],
            [
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(h.x, h.y, -h.z),
                Vec3::new(h.x, h.y, h.z),
            ],
            2,
            1,
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(-h.x, h.y, h.z),
                Vec3::new(-h.x, h.y, -h.z),
            ],
            2,
            1,
        ),
        (
            [0.0, 1.0, 0.0],
            [
                Vec3::new(-h.x, h.y, h.z),
                Vec3::new(h.x, h.y, h.z),
                Vec3::new(h.x, h.y, -h.z),
                Vec3::new(-h.x, h.y, -h.z),
            ],
            0,
            2,
        ),
        (
            [0.0, -1.0, 0.0],
            [
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(-h.x, -h.y, h.z),
            ],
            0,
            2,
        ),
    ];

    let estimated_vertices = faces
        .iter()
        .map(|(_, _, u_axis, v_axis)| {
            (usize::from(subdivisions[*u_axis].max(1)) + 1)
                * (usize::from(subdivisions[*v_axis].max(1)) + 1)
        })
        .sum();
    let mut vertices = Vec::with_capacity(estimated_vertices);
    let mut indices = Vec::new();
    for (normal, corners, u_axis, v_axis) in faces {
        let u_steps = u32::from(subdivisions[u_axis].max(1));
        let v_steps = u32::from(subdivisions[v_axis].max(1));
        let base = vertices.len() as u32;
        for v_index in 0..=v_steps {
            let v = v_index as f32 / v_steps as f32;
            for u_index in 0..=u_steps {
                let u = u_index as f32 / u_steps as f32;
                let low = corners[0].lerp(corners[1], u);
                let high = corners[3].lerp(corners[2], u);
                vertices.push(Vertex {
                    position: low.lerp(high, v).to_array(),
                    normal,
                    uv: [u, 1.0 - v],
                    ..Vertex::PLAIN
                });
            }
        }
        let stride = u_steps + 1;
        for v in 0..v_steps {
            for u in 0..u_steps {
                let lower_left = base + v * stride + u;
                let lower_right = lower_left + 1;
                let upper_left = lower_left + stride;
                let upper_right = upper_left + 1;
                indices.extend_from_slice(&[
                    lower_left,
                    lower_right,
                    upper_right,
                    lower_left,
                    upper_right,
                    upper_left,
                ]);
            }
        }
    }
    (vertices, indices)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TrussStyle {
    #[default]
    Alternating,
    Bridge,
    NoCross,
}

pub(super) fn truss_axis(size: Vec3) -> usize {
    let n = size.abs();
    if n.x > n.y {
        if n.x > n.z { 0 } else { 2 }
    } else if n.y > n.z {
        1
    } else {
        2
    }
}

pub fn truss_mesh(size: Vec3, style: TrussStyle) -> (Vec<Vertex>, Vec<u32>) {
    let axis = truss_axis(size);
    let segments = ((size[axis] * 0.5 + 0.005).floor() as i32).max(1);
    let half = segments as f32;
    let (origin, axis_x, axis_y, axis_z) = match axis {
        0 => (
            Vec3::new(-half, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::X,
            Vec3::new(0.0, -1.0, 0.0),
        ),
        1 => (Vec3::new(0.0, -half, 0.0), Vec3::X, Vec3::Y, Vec3::Z),
        _ => (
            Vec3::new(0.0, 0.0, -half),
            Vec3::X,
            Vec3::Z,
            Vec3::new(0.0, -1.0, 0.0),
        ),
    };

    let mut authored = Vec3::splat(2.0);
    authored[axis] = 2.0 * segments as f32;
    let part = Vec3::new(
        size.x.abs().max(1.0e-3),
        size.y.abs().max(1.0e-3),
        size.z.abs().max(1.0e-3),
    );
    let mut builder = TrussBuilder {
        vertices: Vec::new(),
        indices: Vec::new(),
        position_scale: Vec3::ONE / authored,
        normal_scale: authored / (part * part),
    };
    let alternate = if style == TrussStyle::Bridge {
        TrussStyle::NoCross
    } else {
        style
    };
    builder.side(
        origin - axis_x - axis_z,
        axis_x,
        axis_y,
        axis_z,
        false,
        segments,
        alternate,
    );
    builder.side(
        origin - axis_x + axis_z,
        -axis_z,
        axis_y,
        axis_x,
        true,
        segments,
        style,
    );
    builder.side(
        origin + axis_x + axis_z,
        -axis_x,
        axis_y,
        -axis_z,
        false,
        segments,
        alternate,
    );
    builder.side(
        origin + axis_x - axis_z,
        axis_z,
        axis_y,
        -axis_x,
        false,
        segments,
        style,
    );
    (builder.vertices, builder.indices)
}

pub fn truss() -> (Vec<Vertex>, Vec<u32>) {
    truss_mesh(Vec3::new(2.0, 2.0, 2.0), TrussStyle::Alternating)
}

pub fn truss_size_key(size: Vec3) -> [i32; 3] {
    size.abs()
        .to_array()
        .map(|axis| (axis * 16.0).round() as i32)
}

struct TrussBuilder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    position_scale: Vec3,
    normal_scale: Vec3,
}

impl TrussBuilder {
    fn quad(&mut self, pos: Vec3, udir: Vec3, u_extent: f32, vdir: Vec3, v_extent: f32) {
        let corners = [
            pos + udir * u_extent.max(0.0) + vdir * v_extent.max(0.0),
            pos + udir * u_extent.min(0.0) + vdir * v_extent.max(0.0),
            pos + udir * u_extent.max(0.0) + vdir * v_extent.min(0.0),
            pos + udir * u_extent.min(0.0) + vdir * v_extent.min(0.0),
        ];
        let normal = udir.cross(vdir).normalize_or_zero() * self.normal_scale;
        let base = self.vertices.len() as u32;
        for corner in corners {
            self.vertices.push(Vertex {
                position: (corner * self.position_scale).to_array(),
                normal: normal.to_array(),
                uv: [corner.dot(udir), corner.dot(vdir)],
                ..Vertex::PLAIN
            });
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base + 2, base + 1, base + 3]);
    }

    fn side(
        &mut self,
        origin: Vec3,
        axis_x: Vec3,
        axis_y: Vec3,
        axis_z: Vec3,
        reverse_bridge: bool,
        segments: i32,
        style: TrussStyle,
    ) {
        let length = segments as f32 * 2.0;
        self.quad(origin, -axis_x, -0.25, axis_y, length);
        self.quad(origin, axis_z, 0.25, axis_y, length);
        self.quad(origin + axis_x * 0.25, -axis_z, -0.25, axis_y, length);
        self.quad(origin + axis_z * 0.25, axis_x, 0.25, axis_y, length);

        for index in 0..=segments {
            let frame_origin = origin
                + axis_y
                    * if index == 0 {
                        0.0
                    } else {
                        2.0 * index as f32 - 0.25
                    };
            let height = if index == 0 || index == segments {
                0.25
            } else {
                0.5
            };
            let bottom_start = if index == 0 { 0.0 } else { 0.25 };
            let top_start = if index == segments { 0.0 } else { 0.25 };
            self.quad(frame_origin + axis_x * 0.25, -axis_x, -1.5, axis_y, height);
            self.quad(
                frame_origin + axis_x * 0.25 + axis_z * 0.25,
                axis_x,
                1.5,
                axis_y,
                height,
            );
            self.quad(
                frame_origin + axis_x * bottom_start,
                axis_x,
                1.75 - bottom_start,
                axis_z,
                0.25,
            );
            self.quad(
                frame_origin + axis_x * top_start + axis_y * height,
                -axis_x,
                -(1.75 - top_start),
                axis_z,
                0.25,
            );
        }

        if style == TrussStyle::NoCross || segments <= 1 {
            return;
        }
        for index in 0..segments {
            let reverse = if style == TrussStyle::Alternating {
                index % 2 == 1
            } else if reverse_bridge {
                index >= segments / 2
            } else {
                index < segments / 2
            };
            let frame_axis_y = if reverse { -axis_y } else { axis_y };
            let frame_origin = origin
                + axis_y * 2.0 * index as f32
                + if reverse { axis_y * 2.0 } else { Vec3::ZERO };
            let support_u = (frame_axis_y - axis_x)
                * std::f32::consts::FRAC_1_SQRT_2
                * if reverse { -1.0 } else { 1.0 };
            let support_v = (axis_x + frame_axis_y) * std::f32::consts::FRAC_1_SQRT_2;
            let support_length = 2.474_873;
            let support_origin = frame_origin + (frame_axis_y + axis_x) * 0.125 + axis_z * 0.0625
                - support_u * 0.125;
            self.quad(support_origin, support_u, 0.25, support_v, support_length);
            self.quad(
                support_origin + axis_z * 0.125,
                -support_u,
                -0.25,
                support_v,
                support_length,
            );
            self.quad(support_origin, -axis_z, -0.125, support_v, support_length);
            self.quad(
                support_origin + axis_z * 0.125 + support_u * 0.25,
                axis_z,
                -0.125,
                support_v,
                support_length,
            );
        }
    }
}

pub fn triangular_prism() -> (Vec<Vertex>, Vec<u32>) {
    let p = [
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(0.0, 0.5, -0.5),
        Vec3::new(-0.5, -0.5, 0.5),
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(0.0, 0.5, 0.5),
    ];
    polyhedron(
        &p,
        &[
            &[0, 2, 1],
            &[3, 4, 5],
            &[0, 3, 5, 2],
            &[1, 2, 5, 4],
            &[0, 1, 4, 3],
        ],
    )
}

pub fn pyramid() -> (Vec<Vertex>, Vec<u32>) {
    let p = [
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(-0.5, -0.5, 0.5),
        Vec3::new(0.0, 0.5, 0.0),
    ];
    polyhedron(
        &p,
        &[
            &[0, 1, 2, 3],
            &[0, 4, 1],
            &[1, 4, 2],
            &[2, 4, 3],
            &[3, 4, 0],
        ],
    )
}

pub fn ramp(inverted: bool) -> (Vec<Vertex>, Vec<u32>) {
    let (mut vertices, mut indices) = wedge();
    if inverted {
        for vertex in &mut vertices {
            vertex.position[1] = -vertex.position[1];
            vertex.normal[1] = -vertex.normal[1];
        }
        for triangle in indices.as_chunks_mut::<3>().0 {
            triangle.swap(1, 2);
        }
    }
    (vertices, indices)
}

pub fn water_plane(subdivisions: u32) -> (Vec<Vertex>, Vec<u32>) {
    let subdivisions = subdivisions.max(1);
    let stride = subdivisions + 1;
    let cell = 1.0 / subdivisions as f32;
    let mut vertices = Vec::with_capacity((stride * stride) as usize);
    let mut indices = Vec::with_capacity((subdivisions * subdivisions * 6) as usize);
    for z in 0..=subdivisions {
        for x in 0..=subdivisions {
            let u = x as f32 / subdivisions as f32;
            let v = z as f32 / subdivisions as f32;
            vertices.push(Vertex {
                position: [u - 0.5, 0.5, v - 0.5],
                normal: [cell, 1.0, 0.0],
                uv: [u, v],
                ..Vertex::PLAIN
            });
        }
    }
    for z in 0..subdivisions {
        for x in 0..subdivisions {
            let a = z * stride + x;
            let b = a + stride;
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    (vertices, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuboid_depth_matches_cuboid_winding_and_volume() {
        let size = Vec3::new(2.0, 3.0, 4.0);
        let (full_v, full_i) = cuboid(size);
        let (depth_v, depth_i) = cuboid_depth(size);
        assert_eq!(depth_v.len(), 8);
        assert_eq!(depth_i.len(), full_i.len());
        let signed_volume = |verts: &[Vertex], idx: &[u32]| -> f32 {
            idx.as_chunks::<3>()
                .0
                .iter()
                .map(|tri| {
                    let a = Vec3::from_array(verts[tri[0] as usize].position);
                    let b = Vec3::from_array(verts[tri[1] as usize].position);
                    let c = Vec3::from_array(verts[tri[2] as usize].position);
                    a.dot(b.cross(c)) / 6.0
                })
                .sum()
        };
        let expected = size.x * size.y * size.z;
        assert!((signed_volume(&full_v, &full_i) - expected).abs() < 1e-4);
        assert!((signed_volume(&depth_v, &depth_i) - expected).abs() < 1e-4);
    }
}
