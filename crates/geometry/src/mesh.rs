mod bake;
mod edges;
pub mod edit;
mod ops;

pub use bake::{BakedMesh, RenderVertex, Section};
pub use edges::{EdgeKey, EdgeMap, EdgeUse};
use glam::{Affine3A, Vec2, Vec3};
pub(crate) use ops::triangulate_face;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Corner {
    pub vertex: u32,
    pub uv: Vec2,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv2: Option<Vec2>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seam: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 4]>,
}

impl Corner {
    pub fn new(vertex: u32, uv: Vec2) -> Self {
        Self {
            vertex,
            uv,
            normal: None,
            uv2: None,
            seam: false,
            color: None,
        }
    }

    pub fn bare(vertex: u32) -> Self {
        Self::new(vertex, Vec2::ZERO)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub corners: Vec<Corner>,
    pub material: u16,
    pub smooth: bool,
}

impl Face {
    pub fn new(corners: Vec<Corner>) -> Self {
        Self {
            corners,
            material: 0,
            smooth: false,
        }
    }

    pub fn len(&self) -> usize {
        self.corners.len()
    }

    pub fn is_empty(&self) -> bool {
        self.corners.is_empty()
    }

    pub fn vertices(&self) -> impl Iterator<Item = u32> + '_ {
        self.corners.iter().map(|corner| corner.vertex)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditableMesh {
    pub positions: Vec<Vec3>,
    pub faces: Vec<Face>,
    pub smooth_angle: f32,
}

pub const DEFAULT_SMOOTH_ANGLE: f32 = 30.0;

impl Default for EditableMesh {
    fn default() -> Self {
        Self::new()
    }
}

impl EditableMesh {
    pub fn new() -> Self {
        Self {
            positions: Vec::new(),
            faces: Vec::new(),
            smooth_angle: DEFAULT_SMOOTH_ANGLE,
        }
    }

    pub fn with_capacity(vertices: usize, faces: usize) -> Self {
        Self {
            positions: Vec::with_capacity(vertices),
            faces: Vec::with_capacity(faces),
            smooth_angle: DEFAULT_SMOOTH_ANGLE,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.live_faces().next().is_none()
    }

    pub fn vertex_slots(&self) -> usize {
        self.positions.len()
    }

    pub fn face_slots(&self) -> usize {
        self.faces.len()
    }

    pub fn is_face(&self, face: usize) -> bool {
        self.faces.get(face).is_some_and(|face| face.len() >= 3)
    }

    pub fn live_faces(&self) -> impl Iterator<Item = (usize, &Face)> + '_ {
        self.faces
            .iter()
            .enumerate()
            .filter(|(_, face)| face.len() >= 3)
    }

    pub fn face_ids(&self) -> Vec<usize> {
        self.live_faces().map(|(index, _)| index).collect()
    }

    pub fn used_vertices(&self) -> Vec<u32> {
        let mut used = vec![false; self.positions.len()];
        for (_, face) in self.live_faces() {
            for vertex in face.vertices() {
                if let Some(slot) = used.get_mut(vertex as usize) {
                    *slot = true;
                }
            }
        }
        used.iter()
            .enumerate()
            .filter(|(_, used)| **used)
            .map(|(index, _)| index as u32)
            .collect()
    }

    pub fn vertex_count(&self) -> usize {
        self.used_vertices().len()
    }

    pub fn face_count(&self) -> usize {
        self.live_faces().count()
    }

    pub fn triangle_count(&self) -> usize {
        self.live_faces()
            .map(|(_, face)| face.len().saturating_sub(2))
            .sum()
    }

    pub fn remove_face(&mut self, face: usize) -> bool {
        match self.faces.get_mut(face) {
            Some(entry) if entry.len() >= 3 => {
                entry.corners.clear();
                true
            }
            _ => false,
        }
    }

    pub fn remove_vertex(&mut self, vertex: u32) -> usize {
        let doomed: Vec<usize> = self
            .live_faces()
            .filter(|(_, face)| face.vertices().any(|other| other == vertex))
            .map(|(index, _)| index)
            .collect();
        let count = doomed.len();
        for face in doomed {
            self.remove_face(face);
        }
        count
    }

    pub fn add_vertex(&mut self, position: Vec3) -> u32 {
        self.positions.push(position);
        (self.positions.len() - 1) as u32
    }

    pub fn add_face(&mut self, vertices: &[u32]) -> usize {
        self.push_face(Face::new(
            vertices.iter().copied().map(Corner::bare).collect(),
        ))
    }

    pub fn push_face(&mut self, face: Face) -> usize {
        if face.len() < 3 {
            return usize::MAX;
        }
        for (index, corner) in face.corners.iter().enumerate() {
            if face.corners[index + 1..]
                .iter()
                .any(|other| other.vertex == corner.vertex)
            {
                return usize::MAX;
            }
        }
        self.faces.push(face);
        self.faces.len() - 1
    }

    pub fn face_normal(&self, face: usize) -> Vec3 {
        let Some(face) = self.faces.get(face) else {
            return Vec3::Y;
        };
        let mut normal = Vec3::ZERO;
        let count = face.corners.len();
        for index in 0..count {
            let current = self.positions[face.corners[index].vertex as usize];
            let next = self.positions[face.corners[(index + 1) % count].vertex as usize];
            normal.x += (current.y - next.y) * (current.z + next.z);
            normal.y += (current.z - next.z) * (current.x + next.x);
            normal.z += (current.x - next.x) * (current.y + next.y);
        }
        normal.normalize_or(Vec3::Y)
    }

    pub fn face_centroid(&self, face: usize) -> Vec3 {
        let Some(face) = self.faces.get(face) else {
            return Vec3::ZERO;
        };
        let sum: Vec3 = face
            .corners
            .iter()
            .map(|corner| self.positions[corner.vertex as usize])
            .sum();
        sum / face.corners.len().max(1) as f32
    }

    pub fn face_area(&self, face: usize) -> f32 {
        let Some(entry) = self.faces.get(face) else {
            return 0.0;
        };
        let centre = self.face_centroid(face);
        let normal = self.face_normal(face);
        let count = entry.corners.len();
        let mut area = 0.0;
        for index in 0..count {
            let current = self.positions[entry.corners[index].vertex as usize] - centre;
            let next = self.positions[entry.corners[(index + 1) % count].vertex as usize] - centre;
            area += current.cross(next).dot(normal);
        }
        area.abs() * 0.5
    }

    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut bounds: Option<(Vec3, Vec3)> = None;
        for position in &self.positions {
            match &mut bounds {
                None => bounds = Some((*position, *position)),
                Some((min, max)) => {
                    *min = min.min(*position);
                    *max = max.max(*position);
                }
            }
        }
        bounds
    }

    pub fn volume(&self) -> f32 {
        let mut total = 0.0;
        for (_, face) in self.live_faces() {
            let first = self.positions[face.corners[0].vertex as usize];
            for window in face.corners[1..].windows(2) {
                let second = self.positions[window[0].vertex as usize];
                let third = self.positions[window[1].vertex as usize];
                total += first.dot(second.cross(third));
            }
        }
        total / 6.0
    }

    pub fn surface_area(&self) -> f32 {
        self.face_ids()
            .into_iter()
            .map(|face| self.face_area(face))
            .sum()
    }

    pub fn transform(&mut self, transform: Affine3A) {
        for position in &mut self.positions {
            *position = transform.transform_point3(*position);
        }
        let normal_matrix = transform.matrix3.inverse().transpose();
        for face in &mut self.faces {
            for corner in &mut face.corners {
                corner.normal = corner.normal.and_then(|normal| {
                    let normal = normal_matrix * normal;
                    normal.is_finite().then(|| normal.normalize_or(Vec3::Y))
                });
            }
            if transform.matrix3.determinant() < 0.0 {
                face.corners.reverse();
            }
        }
    }

    pub fn translate(&mut self, offset: Vec3) {
        for position in &mut self.positions {
            *position += offset;
        }
    }

    pub fn scale(&mut self, factor: Vec3) {
        self.transform(Affine3A::from_scale(factor));
    }

    pub fn flip(&mut self) {
        for face in &mut self.faces {
            face.corners.reverse();
            for corner in &mut face.corners {
                corner.normal = corner.normal.map(|n| -n);
            }
        }
    }

    pub fn append(&mut self, other: &EditableMesh) {
        let offset = self.positions.len() as u32;
        self.positions.extend_from_slice(&other.positions);
        self.faces.reserve(other.faces.len());
        for face in &other.faces {
            let corners = face
                .corners
                .iter()
                .map(|corner| Corner {
                    vertex: corner.vertex + offset,
                    ..*corner
                })
                .collect();
            self.faces.push(Face {
                corners,
                material: face.material,
                smooth: face.smooth,
            });
        }
    }

    pub fn set_smooth(&mut self, smooth: bool) {
        for face in &mut self.faces {
            face.smooth = smooth;
        }
    }

    pub fn set_material(&mut self, material: u16) {
        for face in &mut self.faces {
            face.material = material;
        }
    }

    pub fn material_slots(&self) -> u16 {
        self.live_faces()
            .map(|(_, face)| face.material)
            .max()
            .map_or(0, |slot| slot + 1)
    }
}
