use std::collections::HashMap;

use glam::Vec3;

use super::EditableMesh;
use super::ops::triangulate_face;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv2: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Section {
    pub material: u16,
    pub start: u32,
    pub count: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BakedMesh {
    pub vertices: Vec<RenderVertex>,
    pub indices: Vec<u32>,
    pub sections: Vec<Section>,
    pub sources: Vec<u32>,
}

impl BakedMesh {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut bounds: Option<(Vec3, Vec3)> = None;
        for vertex in &self.vertices {
            let position = Vec3::from_array(vertex.position);
            match &mut bounds {
                None => bounds = Some((position, position)),
                Some((min, max)) => {
                    *min = min.min(position);
                    *max = max.max(position);
                }
            }
        }
        bounds.map(|(min, max)| (min.to_array(), max.to_array()))
    }
}

impl EditableMesh {
    pub fn bake(&self) -> BakedMesh {
        if self.is_empty() {
            return BakedMesh::default();
        }
        let face_normals: Vec<Vec3> = (0..self.faces.len())
            .map(|index| self.face_normal(index))
            .collect();
        let face_areas: Vec<f32> = (0..self.faces.len())
            .map(|index| self.face_area(index).max(f32::MIN_POSITIVE))
            .collect();

        let mut incident: Vec<Vec<u32>> = vec![Vec::new(); self.positions.len()];
        for (index, face) in self.live_faces() {
            for corner in &face.corners {
                incident[corner.vertex as usize].push(index as u32);
            }
        }

        let threshold = self.smooth_angle.clamp(0.0, 180.0).to_radians().cos();
        let mut faces: Vec<usize> = self.face_ids();
        faces.sort_by_key(|index| self.faces[*index].material);

        let mut vertices: Vec<RenderVertex> = Vec::with_capacity(self.positions.len() * 2);
        let mut sources: Vec<u32> = Vec::with_capacity(self.positions.len() * 2);
        let mut indices: Vec<u32> = Vec::with_capacity(self.triangle_count() * 3);
        let mut sections: Vec<Section> = Vec::new();
        let mut lookup: HashMap<VertexKey, u32> = HashMap::new();

        for face_index in faces {
            let face = &self.faces[face_index];
            let material = face.material;
            match sections.last_mut() {
                Some(section) if section.material == material => {}
                _ => sections.push(Section {
                    material,
                    start: indices.len() as u32,
                    count: 0,
                }),
            }

            let normals: Vec<Vec3> = face
                .corners
                .iter()
                .map(|corner| {
                    if let Some(normal) = corner
                        .normal
                        .filter(|n| n.is_finite() && n.length_squared() > 1.0e-12)
                    {
                        return normal.normalize();
                    }
                    corner_normal(
                        face_index,
                        corner.vertex,
                        face.smooth,
                        threshold,
                        &incident,
                        &face_normals,
                        &face_areas,
                        self,
                    )
                })
                .collect();

            for triangle in triangulate_face(&self.positions, face, face_normals[face_index]) {
                for slot in triangle {
                    let corner = face.corners[slot];
                    let vertex = RenderVertex {
                        position: self.positions[corner.vertex as usize].to_array(),
                        normal: normals[slot].to_array(),
                        uv: corner.uv.to_array(),
                        uv2: corner.uv2.unwrap_or(corner.uv).to_array(),
                        color: corner.color.unwrap_or([1.0; 4]),
                    };
                    let key = VertexKey::new(&vertex);
                    let index = *lookup.entry(key).or_insert_with(|| {
                        vertices.push(vertex);
                        sources.push(corner.vertex);
                        (vertices.len() - 1) as u32
                    });
                    indices.push(index);
                }
            }
            if let Some(section) = sections.last_mut() {
                section.count = indices.len() as u32 - section.start;
            }
        }

        BakedMesh {
            vertices,
            indices,
            sections,
            sources,
        }
    }
}

fn corner_normal(
    face_index: usize,
    vertex: u32,
    smooth: bool,
    threshold: f32,
    incident: &[Vec<u32>],
    face_normals: &[Vec3],
    face_areas: &[f32],
    mesh: &EditableMesh,
) -> Vec3 {
    let own = face_normals[face_index];
    if !smooth {
        return own;
    }
    let mut sum = Vec3::ZERO;
    for other in &incident[vertex as usize] {
        let other = *other as usize;
        if other != face_index
            && (!mesh.faces[other].smooth || own.dot(face_normals[other]) < threshold)
        {
            continue;
        }
        sum += face_normals[other] * face_areas[other];
    }
    sum.normalize_or(own)
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct VertexKey([i32; 14]);

impl VertexKey {
    fn new(vertex: &RenderVertex) -> Self {
        const POSITION_SCALE: f32 = 1.0e4;
        const ANGLE_SCALE: f32 = 1.0e4;
        Self([
            (vertex.position[0] * POSITION_SCALE).round() as i32,
            (vertex.position[1] * POSITION_SCALE).round() as i32,
            (vertex.position[2] * POSITION_SCALE).round() as i32,
            (vertex.normal[0] * ANGLE_SCALE).round() as i32,
            (vertex.normal[1] * ANGLE_SCALE).round() as i32,
            (vertex.normal[2] * ANGLE_SCALE).round() as i32,
            (vertex.uv[0] * POSITION_SCALE).round() as i32,
            (vertex.uv[1] * POSITION_SCALE).round() as i32,
            (vertex.uv2[0] * POSITION_SCALE).round() as i32,
            (vertex.uv2[1] * POSITION_SCALE).round() as i32,
            (vertex.color[0] * 255.0).round() as i32,
            (vertex.color[1] * 255.0).round() as i32,
            (vertex.color[2] * 255.0).round() as i32,
            (vertex.color[3] * 255.0).round() as i32,
        ])
    }
}
