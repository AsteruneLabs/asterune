use glam::{Vec2, Vec3};

use crate::mesh::{BakedMesh, Corner, EditableMesh, Face, RenderVertex, Section};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BakedGeometry {
    pub key: u64,
    pub vertices: Vec<RenderVertex>,
    pub indices: Vec<u32>,
    pub sections: Vec<Section>,
    pub bounds: (Vec3, Vec3),
    pub hull: Vec<Vec3>,
    pub sources: Vec<u32>,
}

impl BakedGeometry {
    pub fn from_mesh(mesh: &EditableMesh) -> Self {
        let BakedMesh {
            vertices,
            indices,
            sections,
            sources,
        } = mesh.bake();
        Self {
            key: mesh_key(mesh),
            vertices,
            indices,
            sections,
            bounds: mesh.bounds().unwrap_or((Vec3::ZERO, Vec3::ZERO)),
            hull: Vec::new(),
            sources,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    pub fn extent(&self) -> Vec3 {
        self.bounds.1 - self.bounds.0
    }

    pub fn volume(&self) -> f32 {
        let position = |index: u32| {
            self.vertices
                .get(index as usize)
                .map(|vertex| Vec3::from_array(vertex.position))
        };
        let mut six_volumes = 0.0_f64;
        for triangle in self.indices.as_chunks::<3>().0 {
            let (Some(a), Some(b), Some(c)) = (
                position(triangle[0]),
                position(triangle[1]),
                position(triangle[2]),
            ) else {
                return f32::NAN;
            };
            six_volumes += f64::from(a.dot(b.cross(c)));
        }
        (six_volumes / 6.0).abs() as f32
    }
}

mod packed;

pub fn mesh_key(mesh: &EditableMesh) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x1000_0000_01b3;
    let mut mesh = mesh.clone();
    mesh.compact();
    let (counts, body) = packed::encode_body(&mesh);
    let mut hash = OFFSET;
    let smooth = mesh.smooth_angle.to_bits();
    for byte in counts
        .iter()
        .chain(std::iter::once(&smooth))
        .flat_map(|count| count.to_le_bytes())
        .chain(body)
    {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

const MAGIC: &[u8; 6] = b"ASTMSH";
const VERSION: u16 = 2;

pub fn encode_mesh(mesh: &EditableMesh) -> Vec<u8> {
    let mut mesh = mesh.clone();
    mesh.compact();
    packed::encode(&mesh, MAGIC)
}

pub fn is_current_encoding(bytes: &[u8]) -> bool {
    bytes.len() >= MAGIC.len() + 2
        && &bytes[..MAGIC.len()] == MAGIC
        && u16::from_le_bytes([bytes[MAGIC.len()], bytes[MAGIC.len() + 1]])
            == packed::PACKED_VERSION
}

#[cfg(test)]
pub(crate) fn encode_mesh_plain(mesh: &EditableMesh) -> Vec<u8> {
    let mut mesh = mesh.clone();
    mesh.compact();

    let corners: usize = mesh.faces.iter().map(Face::len).sum();
    let mut bytes = Vec::with_capacity(24 + mesh.positions.len() * 12 + corners * 12);
    bytes.extend_from_slice(MAGIC);
    let version = if mesh
        .faces
        .iter()
        .flat_map(|f| &f.corners)
        .any(|c| c.normal.is_some())
    {
        VERSION
    } else {
        1
    };
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&mesh.smooth_angle.to_le_bytes());
    bytes.extend_from_slice(&(mesh.positions.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&(mesh.faces.len() as u32).to_le_bytes());
    for position in &mesh.positions {
        for value in position.to_array() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    for face in &mesh.faces {
        bytes.extend_from_slice(&(face.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&face.material.to_le_bytes());
        bytes.push(u8::from(face.smooth));
        for corner in &face.corners {
            bytes.extend_from_slice(&corner.vertex.to_le_bytes());
            bytes.extend_from_slice(&corner.uv.x.to_le_bytes());
            bytes.extend_from_slice(&corner.uv.y.to_le_bytes());
            if version >= 2 {
                bytes.push(u8::from(corner.normal.is_some()));
                if let Some(normal) = corner.normal {
                    for value in normal.to_array() {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                }
            }
        }
    }
    bytes
}

pub fn decode_mesh(bytes: &[u8]) -> Option<EditableMesh> {
    let mut reader = Reader { bytes, offset: 0 };
    if reader.take(MAGIC.len())? != MAGIC {
        return None;
    }
    let version = reader.u16()?;
    if version == packed::PACKED_VERSION {
        return packed::decode(&bytes[MAGIC.len() + 2..]);
    }
    if version != 1 && version != VERSION {
        return None;
    }
    let smooth_angle = reader.f32()?;
    let vertex_count = reader.u32()? as usize;
    let face_count = reader.u32()? as usize;
    if reader.remaining() < vertex_count * 12 + face_count * 7 {
        return None;
    }

    if !smooth_angle.is_finite() {
        return None;
    }

    let mut mesh = EditableMesh::with_capacity(vertex_count, face_count);
    mesh.smooth_angle = smooth_angle;
    for _ in 0..vertex_count {
        let position = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
        if !position.is_finite() {
            return None;
        }
        mesh.positions.push(position);
    }
    for _ in 0..face_count {
        let corner_count = reader.u32()? as usize;
        let material = reader.u16()?;
        let smooth = reader.u8()? != 0;
        if reader.remaining() < corner_count * 12 {
            return None;
        }
        let mut corners = Vec::with_capacity(corner_count);
        for _ in 0..corner_count {
            let vertex = reader.u32()?;
            if vertex as usize >= vertex_count {
                return None;
            }
            let uv = Vec2::new(reader.f32()?, reader.f32()?);
            if !uv.is_finite() {
                return None;
            }
            let normal = if version >= 2 {
                match reader.u8()? {
                    0 => None,
                    1 => {
                        let normal = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
                        if !normal.is_finite() {
                            return None;
                        }
                        Some(normal)
                    }
                    _ => return None,
                }
            } else {
                None
            };
            corners.push(Corner {
                vertex,
                uv,
                normal,
                uv2: None,
                seam: false,
                color: None,
            });
        }
        if mesh.push_face(Face {
            corners,
            material,
            smooth,
        }) == usize::MAX
        {
            return None;
        }
    }
    Some(mesh)
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.offset)
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let slice = self
            .bytes
            .get(self.offset..self.offset.checked_add(count)?)?;
        self.offset += count;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}
