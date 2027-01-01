use glam::{Affine3A, Mat4, Quat, Vec3};

pub type Pose = (Vec3, Quat);

pub const JOINTS: usize = 26;

pub const NAMES: [&str; JOINTS] = [
    "palm",
    "wrist",
    "thumb-metacarpal",
    "thumb-phalanx-proximal",
    "thumb-phalanx-distal",
    "thumb-tip",
    "index-finger-metacarpal",
    "index-finger-phalanx-proximal",
    "index-finger-phalanx-intermediate",
    "index-finger-phalanx-distal",
    "index-finger-tip",
    "middle-finger-metacarpal",
    "middle-finger-phalanx-proximal",
    "middle-finger-phalanx-intermediate",
    "middle-finger-phalanx-distal",
    "middle-finger-tip",
    "ring-finger-metacarpal",
    "ring-finger-phalanx-proximal",
    "ring-finger-phalanx-intermediate",
    "ring-finger-phalanx-distal",
    "ring-finger-tip",
    "pinky-finger-metacarpal",
    "pinky-finger-phalanx-proximal",
    "pinky-finger-phalanx-intermediate",
    "pinky-finger-phalanx-distal",
    "pinky-finger-tip",
];

const WRIST: usize = 1;

#[derive(Clone, Copy, Debug, Default)]
pub struct SkinVertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}

pub struct HandModel {
    pub vertices: Vec<SkinVertex>,
    pub indices: Vec<u32>,
    rest: [Pose; JOINTS],
}

impl HandModel {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut model = Self::load(bytes)?;
        model.subdivide();
        Ok(model)
    }

    fn load(bytes: &[u8]) -> Result<Self, String> {
        let (document, buffers, _) =
            gltf::import_slice(bytes).map_err(|error| error.to_string())?;
        let skin = document.skins().next().ok_or("no skin")?;
        let reader = skin.reader(|buffer| Some(&buffers[buffer.index()]));
        let inverse: Vec<Mat4> = reader
            .read_inverse_bind_matrices()
            .ok_or("no inverse bind matrices")?
            .map(|matrix| Mat4::from_cols_array_2d(&matrix))
            .collect();
        let mut slot_joint: Vec<u8> = Vec::new();
        let mut inverse_bind = [Affine3A::IDENTITY; JOINTS];
        let mut found = [false; JOINTS];
        for (slot, node) in skin.joints().enumerate() {
            let name = node.name().unwrap_or_default();
            let joint = NAMES
                .iter()
                .position(|known| *known == name)
                .ok_or_else(|| format!("unknown joint {name}"))?;
            slot_joint.push(joint as u8);
            inverse_bind[joint] = Affine3A::from_mat4(*inverse.get(slot).ok_or("short skin")?);
            found[joint] = true;
        }
        if let Some(missing) = (1..JOINTS).find(|joint| !found[*joint]) {
            return Err(format!("no {} bone", NAMES[missing]));
        }
        let mut rest = [(Vec3::ZERO, Quat::IDENTITY); JOINTS];
        for joint in 1..JOINTS {
            let (_, rotation, position) = inverse_bind[joint]
                .inverse()
                .to_scale_rotation_translation();
            rest[joint] = (position, rotation.normalize());
        }
        rest[0] = ((rest[11].0 + rest[12].0) * 0.5, rest[11].1);

        let mesh = document.meshes().next().ok_or("no mesh")?;
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for primitive in mesh.primitives() {
            let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
            let base = vertices.len() as u32;
            let positions: Vec<[f32; 3]> = reader.read_positions().ok_or("no positions")?.collect();
            let joints: Vec<[u16; 4]> = reader
                .read_joints(0)
                .ok_or("no joints")?
                .into_u16()
                .collect();
            let weights: Vec<[f32; 4]> = reader
                .read_weights(0)
                .ok_or("no weights")?
                .into_f32()
                .collect();
            for (index, position) in positions.iter().enumerate() {
                let slots = joints.get(index).copied().unwrap_or_default();
                let mut vertex = SkinVertex {
                    position: Vec3::from(*position),
                    ..SkinVertex::default()
                };
                let weight = weights.get(index).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
                for corner in 0..4 {
                    vertex.joints[corner] = slot_joint
                        .get(usize::from(slots[corner]))
                        .copied()
                        .unwrap_or(WRIST as u8);
                    vertex.weights[corner] = weight[corner];
                }
                vertices.push(vertex);
            }
            match reader.read_indices() {
                Some(read) => indices.extend(read.into_u32().map(|index| base + index)),
                None => indices.extend(base..base + positions.len() as u32),
            }
        }
        let mut model = Self {
            vertices,
            indices,
            rest,
        };
        model.weld();
        model.cap_openings();
        model.recompute_normals();
        Ok(model)
    }

    fn weld(&mut self) {
        let mut map = std::collections::HashMap::new();
        let mut welded: Vec<SkinVertex> = Vec::new();
        let mut remap = Vec::with_capacity(self.vertices.len());
        for vertex in &self.vertices {
            let key = vertex
                .position
                .to_array()
                .map(|value| (value * 1e5).round() as i64);
            let index = *map.entry(key).or_insert_with(|| {
                welded.push(*vertex);
                welded.len() as u32 - 1
            });
            remap.push(index);
        }
        for index in &mut self.indices {
            *index = remap[*index as usize];
        }
        self.vertices = welded;
    }

    fn cap_openings(&mut self) {
        use std::collections::HashMap;
        let mut faces_of: HashMap<(u32, u32), u32> = HashMap::new();
        for triangle in self.indices.as_chunks::<3>().0 {
            for corner in 0..3 {
                let (a, b) = (triangle[corner], triangle[(corner + 1) % 3]);
                *faces_of.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let mut next: HashMap<u32, u32> = HashMap::new();
        for triangle in self.indices.as_chunks::<3>().0 {
            for corner in 0..3 {
                let (a, b) = (triangle[corner], triangle[(corner + 1) % 3]);
                if faces_of[&(a.min(b), a.max(b))] == 1 {
                    next.insert(a, b);
                }
            }
        }
        while let Some(&start) = next.keys().next() {
            let mut ring = vec![start];
            let mut at = start;
            while let Some(following) = next.remove(&at) {
                if following == start {
                    break;
                }
                ring.push(following);
                at = following;
            }
            if ring.len() < 3 {
                continue;
            }
            let count = ring.len() as f32;
            let centre = ring
                .iter()
                .map(|index| self.vertices[*index as usize].position)
                .sum::<Vec3>()
                / count;
            let mut normal = Vec3::ZERO;
            for (index, a) in ring.iter().enumerate() {
                let b = ring[(index + 1) % ring.len()];
                normal += (self.vertices[*a as usize].position - centre)
                    .cross(self.vertices[b as usize].position - centre);
            }
            let radius = ring
                .iter()
                .map(|index| (self.vertices[*index as usize].position - centre).length())
                .sum::<f32>()
                / count;
            let outward = -normal.normalize_or_zero();
            let mut cap = self.vertices[ring[0] as usize];
            cap.position = centre + outward * radius * 0.35;
            let made = self.vertices.len() as u32;
            self.vertices.push(cap);
            for (index, a) in ring.iter().enumerate() {
                let b = ring[(index + 1) % ring.len()];
                self.indices.extend_from_slice(&[b, *a, made]);
            }
        }
    }

    fn subdivide(&mut self) {
        use std::collections::HashMap;
        let count = self.vertices.len();
        let dense = |vertex: &SkinVertex| {
            let mut weights = [0.0f32; JOINTS];
            for corner in 0..4 {
                weights[usize::from(vertex.joints[corner]).min(JOINTS - 1)] +=
                    vertex.weights[corner];
            }
            weights
        };
        let weights: Vec<[f32; JOINTS]> = self.vertices.iter().map(dense).collect();
        let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for triangle in self.indices.as_chunks::<3>().0 {
            for corner in 0..3 {
                let a = triangle[corner];
                let b = triangle[(corner + 1) % 3];
                let opposite = triangle[(corner + 2) % 3];
                edges
                    .entry((a.min(b), a.max(b)))
                    .or_default()
                    .push(opposite);
            }
        }
        let mut neighbours: Vec<Vec<u32>> = vec![Vec::new(); count];
        let mut boundary: Vec<Vec<u32>> = vec![Vec::new(); count];
        for (&(a, b), opposite) in &edges {
            neighbours[a as usize].push(b);
            neighbours[b as usize].push(a);
            if opposite.len() != 2 {
                boundary[a as usize].push(b);
                boundary[b as usize].push(a);
            }
        }

        let blend = |parts: &[(u32, f32)]| {
            let mut position = Vec3::ZERO;
            let mut weight = [0.0f32; JOINTS];
            for (index, share) in parts {
                position += self.vertices[*index as usize].position * *share;
                for (sum, own) in weight.iter_mut().zip(weights[*index as usize]) {
                    *sum += own * *share;
                }
            }
            (position, weight)
        };
        let mut out: Vec<(Vec3, [f32; JOINTS])> = Vec::with_capacity(count + edges.len());
        for vertex in 0..count {
            let ring = &neighbours[vertex];
            let edge = &boundary[vertex];
            let moved = if !edge.is_empty() {
                if edge.len() == 2 {
                    self.vertices[vertex].position * 0.75
                        + (self.vertices[edge[0] as usize].position
                            + self.vertices[edge[1] as usize].position)
                            * 0.125
                } else {
                    self.vertices[vertex].position
                }
            } else {
                let n = ring.len() as f32;
                let beta = if ring.len() == 3 {
                    3.0 / 16.0
                } else {
                    3.0 / (8.0 * n)
                };
                let mut position = self.vertices[vertex].position * (1.0 - n * beta);
                for other in ring {
                    position += self.vertices[*other as usize].position * beta;
                }
                position
            };
            out.push((moved, weights[vertex]));
        }
        let mut midpoint: HashMap<(u32, u32), u32> = HashMap::new();
        for (&(a, b), opposite) in &edges {
            let made = if opposite.len() == 2 {
                blend(&[
                    (a, 0.375),
                    (b, 0.375),
                    (opposite[0], 0.125),
                    (opposite[1], 0.125),
                ])
            } else {
                blend(&[(a, 0.5), (b, 0.5)])
            };
            midpoint.insert((a, b), out.len() as u32);
            out.push(made);
        }
        let mut indices = Vec::with_capacity(self.indices.len() * 4);
        for triangle in self.indices.as_chunks::<3>().0 {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
            let mid = |x: u32, y: u32| midpoint[&(x.min(y), x.max(y))];
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            indices.extend_from_slice(&[a, ab, ca, ab, b, bc, ca, bc, c, ab, bc, ca]);
        }
        self.vertices = out
            .into_iter()
            .map(|(position, weight)| {
                let mut vertex = SkinVertex {
                    position,
                    ..SkinVertex::default()
                };
                let mut order: Vec<usize> = (0..JOINTS).collect();
                order.sort_by(|x, y| weight[*y].total_cmp(&weight[*x]));
                let total: f32 = order[..4].iter().map(|joint| weight[*joint]).sum();
                for (corner, joint) in order[..4].iter().enumerate() {
                    vertex.joints[corner] = *joint as u8;
                    vertex.weights[corner] = if total > 0.0 {
                        weight[*joint] / total
                    } else if corner == 0 {
                        1.0
                    } else {
                        0.0
                    };
                }
                vertex
            })
            .collect();
        self.indices = indices;
        self.recompute_normals();
    }

    fn recompute_normals(&mut self) {
        let mut normals = vec![Vec3::ZERO; self.vertices.len()];
        for triangle in self.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|corner| triangle[corner] as usize);
            let (pa, pb, pc) = (
                self.vertices[a].position,
                self.vertices[b].position,
                self.vertices[c].position,
            );
            let face = (pb - pa).cross(pc - pa);
            normals[a] += face;
            normals[b] += face;
            normals[c] += face;
        }
        for (vertex, normal) in self.vertices.iter_mut().zip(normals) {
            vertex.normal = normal.normalize_or(Vec3::Y);
        }
    }

    pub fn rest(&self) -> &[Pose; JOINTS] {
        &self.rest
    }
}
