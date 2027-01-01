//! ```text
//! magic | version u16 | smooth angle f32 | vertices u32 | faces u32
//!       | corners u32 | wedges u32 | packed length u32 | zstd(body)
//! body: positions (planes) | per face: corner count, material (varints)
//!       | per face: smooth (u8) | per corner: vertex delta, wedge delta
//!       | wedge UVs (planes) | wedge has-normal (u8) | normals (planes)
//!       [| extras (u8: 1 lightmap UVs, 2 seams, 4 colours)
//!        | per corner: lightmap UV (planes) | per corner: seam (bits)
//!        | per corner: colour (RGBA, 8 bits a channel, linear)]
//! ```
//!
//! The extras are left out when no corner has either.

use std::collections::HashMap;

use glam::{Vec2, Vec3};

use crate::mesh::{Corner, EditableMesh, Face};

pub(super) const PACKED_VERSION: u16 = 3;

const LEVEL: i32 = 3;

const MOST_BODY_BYTES: usize = 1 << 30;

type Wedge = (u32, u32, Option<[u32; 3]>);

fn wedge_of(corner: &Corner) -> Wedge {
    (
        corner.uv.x.to_bits(),
        corner.uv.y.to_bits(),
        corner
            .normal
            .map(|n| [n.x.to_bits(), n.y.to_bits(), n.z.to_bits()]),
    )
}

pub(super) fn encode_body(mesh: &EditableMesh) -> ([u32; 4], Vec<u8>) {
    let corner_count: usize = mesh.faces.iter().map(Face::len).sum();
    let mut wedges: HashMap<Wedge, u32> = HashMap::new();
    let mut table: Vec<Wedge> = Vec::new();
    let mut corner_wedges = Vec::with_capacity(corner_count);
    for corner in mesh.faces.iter().flat_map(|face| &face.corners) {
        let wedge = wedge_of(corner);
        let index = *wedges.entry(wedge).or_insert_with(|| {
            table.push(wedge);
            (table.len() - 1) as u32
        });
        corner_wedges.push(index);
    }

    let mut body =
        Vec::with_capacity(mesh.positions.len() * 12 + corner_count * 4 + table.len() * 20);
    let mut floats = Vec::with_capacity(mesh.positions.len() * 3);
    for axis in 0..3 {
        floats.extend(mesh.positions.iter().map(|p| p.to_array()[axis].to_bits()));
    }
    planes(&mut body, &floats);
    for face in &mesh.faces {
        varint(&mut body, face.len() as u32);
        varint(&mut body, u32::from(face.material));
    }
    body.extend(mesh.faces.iter().map(|face| u8::from(face.smooth)));
    let (mut last_vertex, mut last_wedge) = (0u32, 0u32);
    for (corner, &wedge) in mesh
        .faces
        .iter()
        .flat_map(|face| &face.corners)
        .zip(&corner_wedges)
    {
        varint(
            &mut body,
            zigzag(corner.vertex.wrapping_sub(last_vertex) as i32),
        );
        varint(&mut body, zigzag(wedge.wrapping_sub(last_wedge) as i32));
        last_vertex = corner.vertex;
        last_wedge = wedge;
    }
    floats.clear();
    floats.extend(table.iter().map(|wedge| wedge.0));
    floats.extend(table.iter().map(|wedge| wedge.1));
    planes(&mut body, &floats);
    body.extend(table.iter().map(|wedge| u8::from(wedge.2.is_some())));
    floats.clear();
    for axis in 0..3 {
        floats.extend(table.iter().filter_map(|wedge| wedge.2.map(|n| n[axis])));
    }
    planes(&mut body, &floats);
    let corners = || mesh.faces.iter().flat_map(|face| &face.corners);
    let lightmap = corners().any(|corner| corner.uv2.is_some());
    let seams = corners().any(|corner| corner.seam);
    let colours = corners().any(|corner| corner.color.is_some());
    if lightmap || seams || colours {
        body.push(u8::from(lightmap) | (u8::from(seams) << 1) | (u8::from(colours) << 2));
        if lightmap {
            floats.clear();
            floats.extend(corners().map(|corner| corner.uv2.unwrap_or(corner.uv).x.to_bits()));
            floats.extend(corners().map(|corner| corner.uv2.unwrap_or(corner.uv).y.to_bits()));
            planes(&mut body, &floats);
        }
        if seams {
            let mut bits = vec![0u8; corner_count.div_ceil(8)];
            for (index, corner) in corners().enumerate() {
                if corner.seam {
                    bits[index / 8] |= 1 << (index % 8);
                }
            }
            body.extend(bits);
        }
        if colours {
            for corner in corners() {
                let colour = corner.color.unwrap_or([1.0; 4]);
                body.extend(colour.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8));
            }
        }
    }
    let counts = [
        mesh.positions.len() as u32,
        mesh.faces.len() as u32,
        corner_count as u32,
        table.len() as u32,
    ];
    (counts, body)
}

pub(super) fn encode(mesh: &EditableMesh, magic: &[u8]) -> Vec<u8> {
    let (counts, body) = encode_body(mesh);
    let packed = zstd::bulk::compress(&body, LEVEL).expect("zstd compression into Vec cannot fail");
    let mut bytes = Vec::with_capacity(magic.len() + 30 + packed.len());
    bytes.extend_from_slice(magic);
    bytes.extend_from_slice(&PACKED_VERSION.to_le_bytes());
    bytes.extend_from_slice(&mesh.smooth_angle.to_le_bytes());
    for count in counts {
        bytes.extend_from_slice(&count.to_le_bytes());
    }
    bytes.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&packed);
    bytes
}

pub(super) fn decode(rest: &[u8]) -> Option<EditableMesh> {
    let mut header = Cursor { bytes: rest, at: 0 };
    let smooth_angle = f32::from_bits(header.u32()?);
    if !smooth_angle.is_finite() {
        return None;
    }
    let vertex_count = header.u32()? as usize;
    let face_count = header.u32()? as usize;
    let corner_count = header.u32()? as usize;
    let wedge_count = header.u32()? as usize;
    let packed_len = header.u32()? as usize;
    let packed = header.take(packed_len)?;
    let least = vertex_count
        .checked_mul(12)?
        .checked_add(face_count.checked_mul(3)?)?
        .checked_add(corner_count.checked_mul(2)?)?
        .checked_add(wedge_count.checked_mul(9)?)?;
    let size = zstd::zstd_safe::get_frame_content_size(packed).ok()?? as usize;
    if size < least || size > MOST_BODY_BYTES || wedge_count > corner_count {
        return None;
    }
    let body = zstd::bulk::decompress(packed, size).ok()?;
    let mut body = Cursor {
        bytes: &body,
        at: 0,
    };

    let floats = body.planes(vertex_count * 3)?;
    let mut mesh = EditableMesh::with_capacity(vertex_count, face_count);
    mesh.smooth_angle = smooth_angle;
    for index in 0..vertex_count {
        let position = Vec3::new(
            f32::from_bits(floats[index]),
            f32::from_bits(floats[vertex_count + index]),
            f32::from_bits(floats[2 * vertex_count + index]),
        );
        if !position.is_finite() {
            return None;
        }
        mesh.positions.push(position);
    }
    let mut shapes = Vec::with_capacity(face_count);
    let mut corners_seen = 0usize;
    for _ in 0..face_count {
        let corners = body.varint()? as usize;
        let material = u16::try_from(body.varint()?).ok()?;
        corners_seen = corners_seen.checked_add(corners)?;
        shapes.push((corners, material));
    }
    if corners_seen != corner_count {
        return None;
    }
    let smooth = body.take(face_count)?.to_vec();
    let mut references = Vec::with_capacity(corner_count);
    let (mut vertex, mut wedge) = (0u32, 0u32);
    for _ in 0..corner_count {
        vertex = vertex.wrapping_add(unzigzag(body.varint()?) as u32);
        wedge = wedge.wrapping_add(unzigzag(body.varint()?) as u32);
        if vertex as usize >= vertex_count || wedge as usize >= wedge_count {
            return None;
        }
        references.push((vertex, wedge));
    }
    let uvs = body.planes(wedge_count * 2)?;
    let has_normal = body.take(wedge_count)?.to_vec();
    let normal_count = has_normal.iter().filter(|&&flag| flag == 1).count();
    if has_normal.iter().any(|&flag| flag > 1) {
        return None;
    }
    let normals = body.planes(normal_count * 3)?;
    let mut table = Vec::with_capacity(wedge_count);
    let mut next_normal = 0;
    for index in 0..wedge_count {
        let uv = Vec2::new(
            f32::from_bits(uvs[index]),
            f32::from_bits(uvs[wedge_count + index]),
        );
        if !uv.is_finite() {
            return None;
        }
        let normal = (has_normal[index] == 1).then(|| {
            let at = next_normal;
            next_normal += 1;
            Vec3::new(
                f32::from_bits(normals[at]),
                f32::from_bits(normals[normal_count + at]),
                f32::from_bits(normals[2 * normal_count + at]),
            )
        });
        if normal.is_some_and(|normal| !normal.is_finite()) {
            return None;
        }
        table.push((uv, normal));
    }
    let (mut lightmap, mut seams, mut colours) = (None, None, None);
    if body.at < body.bytes.len() {
        let extras = *body.take(1)?.first()?;
        if extras > 7 {
            return None;
        }
        if extras & 1 != 0 {
            let uvs = body.planes(corner_count * 2)?;
            let uvs: Vec<Vec2> = (0..corner_count)
                .map(|index| {
                    Vec2::new(
                        f32::from_bits(uvs[index]),
                        f32::from_bits(uvs[corner_count + index]),
                    )
                })
                .collect();
            if uvs.iter().any(|uv| !uv.is_finite()) {
                return None;
            }
            lightmap = Some(uvs);
        }
        if extras & 2 != 0 {
            seams = Some(body.take(corner_count.div_ceil(8))?.to_vec());
        }
        if extras & 4 != 0 {
            colours = Some(body.take(corner_count * 4)?.to_vec());
        }
    }
    let mut references = references.into_iter().enumerate();
    for ((corners, material), smooth) in shapes.into_iter().zip(smooth) {
        let corners = references
            .by_ref()
            .take(corners)
            .map(|(index, (vertex, wedge))| {
                let (uv, normal) = table[wedge as usize];
                Corner {
                    vertex,
                    uv,
                    normal,
                    uv2: lightmap.as_ref().map(|uvs| uvs[index]),
                    seam: seams
                        .as_ref()
                        .is_some_and(|bits| bits[index / 8] & (1 << (index % 8)) != 0),
                    color: colours.as_ref().map(|bytes| {
                        [0, 1, 2, 3].map(|channel| f32::from(bytes[index * 4 + channel]) / 255.0)
                    }),
                }
            })
            .collect();
        if mesh.push_face(Face {
            corners,
            material,
            smooth: smooth != 0,
        }) == usize::MAX
        {
            return None;
        }
    }
    Some(mesh)
}

fn planes(out: &mut Vec<u8>, values: &[u32]) {
    for shift in [24u32, 16, 8, 0] {
        out.extend(
            values
                .iter()
                .map(|value| (value.rotate_left(1) >> shift) as u8),
        );
    }
}

fn varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

fn unzigzag(value: u32) -> i32 {
    ((value >> 1) as i32) ^ -((value & 1) as i32)
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let slice = self.bytes.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn varint(&mut self) -> Option<u32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = *self.take(1)?.first()?;
            value |= u32::from(byte & 0x7f).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn planes(&mut self, count: usize) -> Option<Vec<u32>> {
        let raw = self.take(count.checked_mul(4)?)?;
        Some(
            (0..count)
                .map(|index| {
                    let packed = (u32::from(raw[index]) << 24)
                        | (u32::from(raw[count + index]) << 16)
                        | (u32::from(raw[2 * count + index]) << 8)
                        | u32::from(raw[3 * count + index]);
                    packed.rotate_right(1)
                })
                .collect(),
        )
    }
}
