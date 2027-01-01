use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};

use super::{Corner, EdgeKey, EdgeMap, EditableMesh, Face};

impl EditableMesh {
    pub fn face_edges(&self, face: usize) -> Vec<EdgeKey> {
        let Some(entry) = self.faces.get(face).filter(|face| face.len() >= 3) else {
            return Vec::new();
        };
        let count = entry.corners.len();
        (0..count)
            .map(|index| {
                EdgeKey::new(
                    entry.corners[index].vertex,
                    entry.corners[(index + 1) % count].vertex,
                )
            })
            .collect()
    }

    pub fn edges(&self) -> Vec<EdgeKey> {
        EdgeMap::build(self).keys().collect()
    }

    pub fn vertex_faces(&self, vertex: u32) -> Vec<usize> {
        self.live_faces()
            .filter(|(_, face)| face.vertices().any(|other| other == vertex))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn edge_faces(&self, edge: EdgeKey) -> Vec<usize> {
        EdgeMap::build(self)
            .uses(edge)
            .iter()
            .map(|entry| entry.face as usize)
            .collect()
    }

    pub fn faces_facing(&self, direction: Vec3, tolerance: f32) -> Vec<usize> {
        let direction = direction.normalize_or(Vec3::Y);
        let threshold = tolerance.clamp(0.0, 180.0).to_radians().cos();
        self.face_ids()
            .into_iter()
            .filter(|face| self.face_normal(*face).dot(direction) >= threshold)
            .collect()
    }

    pub fn sharp_edges(&self, angle: f32) -> Vec<EdgeKey> {
        let edges = EdgeMap::build(self);
        let threshold = angle.clamp(0.0, 180.0).to_radians().cos();
        edges
            .iter()
            .filter(|(_, uses)| uses.len() == 2)
            .filter(|(_, uses)| {
                self.face_normal(uses[0].face as usize)
                    .dot(self.face_normal(uses[1].face as usize))
                    < threshold
            })
            .map(|(key, _)| key)
            .collect()
    }

    pub fn delete_faces(&mut self, faces: &[usize]) -> usize {
        faces.iter().filter(|face| self.remove_face(**face)).count()
    }

    pub fn split_edge(&mut self, edge: EdgeKey, t: f32) -> Option<u32> {
        let t = t.clamp(0.0, 1.0);
        let from = self.positions.get(edge.0 as usize).copied()?;
        let to = self.positions.get(edge.1 as usize).copied()?;
        let uses = self.edge_faces(edge);
        if uses.is_empty() {
            return None;
        }
        let vertex = self.add_vertex(from.lerp(to, t));
        for face in uses {
            let corners = &self.faces[face].corners;
            let count = corners.len();
            let Some(slot) = (0..count).find(|slot| {
                EdgeKey::new(corners[*slot].vertex, corners[(*slot + 1) % count].vertex) == edge
            }) else {
                continue;
            };
            let next = (slot + 1) % count;
            let forward = corners[slot].vertex == edge.0;
            let along = if forward { t } else { 1.0 - t };
            let uv = corners[slot].uv.lerp(corners[next].uv, along);
            self.faces[face]
                .corners
                .insert(slot + 1, Corner::new(vertex, uv));
        }
        Some(vertex)
    }

    pub fn cut_face(&mut self, face: usize, from: u32, to: u32) -> Option<usize> {
        if !self.is_face(face) || from == to {
            return None;
        }
        let entry = self.faces[face].clone();
        let count = entry.corners.len();
        let first = entry
            .corners
            .iter()
            .position(|corner| corner.vertex == from)?;
        let second = entry
            .corners
            .iter()
            .position(|corner| corner.vertex == to)?;
        let (first, second) = if first < second {
            (first, second)
        } else {
            (second, first)
        };
        if second - first < 2 || (first == 0 && second == count - 1) {
            return None;
        }

        let mut near: Vec<Corner> = entry.corners[first..=second].to_vec();
        let mut far: Vec<Corner> = entry.corners[second..].to_vec();
        far.extend_from_slice(&entry.corners[..=first]);
        std::mem::swap(&mut self.faces[face].corners, &mut near);
        let mut other = Face::new(far);
        other.material = entry.material;
        other.smooth = entry.smooth;
        let added = self.push_face(other);
        (added != usize::MAX).then_some(added)
    }

    pub fn merge_vertices(&mut self, vertices: &[u32]) -> Option<u32> {
        let mut unique: Vec<u32> = vertices
            .iter()
            .copied()
            .filter(|vertex| (*vertex as usize) < self.positions.len())
            .collect();
        unique.sort_unstable();
        unique.dedup();
        let survivor = *unique.first()?;
        if unique.len() < 2 {
            return Some(survivor);
        }
        let centre: Vec3 = unique
            .iter()
            .map(|vertex| self.positions[*vertex as usize])
            .sum::<Vec3>()
            / unique.len() as f32;
        self.positions[survivor as usize] = centre;
        let mut remap: Vec<u32> = (0..self.positions.len() as u32).collect();
        for vertex in unique {
            remap[vertex as usize] = survivor;
        }
        self.remap_vertices(&remap);
        Some(survivor)
    }

    pub fn merge_by_distance(&mut self, distance: f32) {
        self.weld(distance.max(crate::EPSILON));
    }

    pub fn bevel_edges(&mut self, edges: &[EdgeKey], width: f32, segments: u32) {
        if width <= crate::EPSILON || edges.is_empty() {
            return;
        }
        let segments = segments.clamp(1, 16);
        let map = EdgeMap::build(self);
        let selected: HashSet<EdgeKey> = edges
            .iter()
            .copied()
            .filter(|edge| map.uses(*edge).len() == 2)
            .collect();
        if selected.is_empty() {
            return;
        }

        let mut result = EditableMesh::new();
        result.smooth_angle = self.smooth_angle;

        let mut shrunk: HashMap<(usize, u32), u32> = HashMap::new();
        let mut moved: HashSet<(usize, u32)> = HashSet::new();
        for (index, face) in self.live_faces() {
            let count = face.corners.len();
            for slot in 0..count {
                let vertex = face.corners[slot].vertex;
                let previous = face.corners[(slot + count - 1) % count].vertex;
                let next = face.corners[(slot + 1) % count].vertex;
                let position = self.pulled_in(index, vertex, previous, next, &selected, width);
                shrunk.insert((index, vertex), result.add_vertex(position));
                if selected.contains(&EdgeKey::new(vertex, next))
                    || selected.contains(&EdgeKey::new(vertex, previous))
                {
                    moved.insert((index, vertex));
                }
            }
        }

        let mut arcs: HashMap<(EdgeKey, u32), Vec<u32>> = HashMap::new();
        for edge in &selected {
            let uses = map.uses(*edge);
            let forward = if uses[0].forward { uses[0] } else { uses[1] };
            let backward = if uses[0].forward { uses[1] } else { uses[0] };
            let (first, second) = (forward.face as usize, backward.face as usize);
            let along = self.arc(
                &mut result,
                edge.0,
                shrunk[&(first, edge.0)],
                shrunk[&(second, edge.0)],
                segments,
            );
            let across = self.arc(
                &mut result,
                edge.1,
                shrunk[&(first, edge.1)],
                shrunk[&(second, edge.1)],
                segments,
            );
            let material = self.faces[first].material;
            for step in 0..segments as usize {
                let mut strip = Face::new(vec![
                    Corner::bare(across[step]),
                    Corner::bare(along[step]),
                    Corner::bare(along[step + 1]),
                    Corner::bare(across[step + 1]),
                ]);
                strip.material = material;
                strip.smooth = segments > 1;
                result.push_face(strip);
            }
            arcs.insert((*edge, edge.0), along);
            arcs.insert((*edge, edge.1), across);
        }

        for (index, face) in self.live_faces() {
            let count = face.corners.len();
            let mut corners: Vec<Corner> = Vec::with_capacity(count + 2);
            for slot in 0..count {
                let corner = face.corners[slot];
                let vertex = corner.vertex;
                if moved.contains(&(index, vertex)) {
                    corners.push(Corner::new(shrunk[&(index, vertex)], corner.uv));
                    continue;
                }
                let previous = face.corners[(slot + count - 1) % count];
                let next = face.corners[(slot + 1) % count];
                let incoming = across_from(&map, index, EdgeKey::new(vertex, previous.vertex))
                    .map_or(vertex, |other| shrunk[&(other, vertex)]);
                let outgoing = across_from(&map, index, EdgeKey::new(vertex, next.vertex))
                    .map_or(vertex, |other| shrunk[&(other, vertex)]);
                corners.push(self.trimmed(&result, incoming, corner, previous));
                if segments > 1 {
                    let mut reaching: Vec<&EdgeKey> = selected
                        .iter()
                        .filter(|edge| edge.contains(vertex))
                        .collect();
                    if reaching.len() == 1
                        && let Some(points) = arcs.get(&(*reaching.remove(0), vertex))
                    {
                        let interior: Vec<u32> = if points.first() == Some(&incoming) {
                            points[1..points.len() - 1].to_vec()
                        } else {
                            points[1..points.len() - 1].iter().rev().copied().collect()
                        };
                        for point in interior {
                            corners.push(Corner::new(point, corner.uv));
                        }
                    }
                }
                corners.push(self.trimmed(&result, outgoing, corner, next));
            }
            corners.dedup_by_key(|corner| corner.vertex);
            while corners.len() >= 2 && corners[0].vertex == corners[corners.len() - 1].vertex {
                corners.pop();
            }
            let mut shrunk_face = Face::new(corners);
            shrunk_face.material = face.material;
            shrunk_face.smooth = face.smooth;
            result.push_face(shrunk_face);
        }

        let touched: HashSet<u32> = selected.iter().flat_map(|edge| [edge.0, edge.1]).collect();
        for vertex in touched {
            let faces = self.vertex_faces(vertex);
            let mut ring: Vec<u32> = faces
                .iter()
                .filter(|face| moved.contains(&(**face, vertex)))
                .map(|face| shrunk[&(*face, vertex)])
                .collect();
            for edge in selected.iter().filter(|edge| edge.contains(vertex)) {
                if let Some(points) = arcs.get(&(*edge, vertex)) {
                    ring.extend(points[1..points.len() - 1].iter().copied());
                }
            }
            ring.sort_unstable();
            ring.dedup();
            if ring.len() < 3 {
                continue;
            }
            let axis = faces
                .iter()
                .map(|face| self.face_normal(*face))
                .sum::<Vec3>()
                .normalize_or(Vec3::Y);
            sort_around(&mut ring, &result, self.positions[vertex as usize], axis);
            let mut cap = Face::new(ring.iter().map(|vertex| Corner::bare(*vertex)).collect());
            cap.material = faces.first().map_or(0, |face| self.faces[*face].material);
            cap.smooth = segments > 1;
            let added = result.push_face(cap);
            if added != usize::MAX && result.face_normal(added).dot(axis) < 0.0 {
                result.faces[added].corners.reverse();
            }
        }

        result.weld(crate::EPSILON);
        result.drop_degenerate_faces();
        result.compact();
        *self = result;
    }

    fn trimmed(
        &self,
        result: &EditableMesh,
        moved: u32,
        corner: Corner,
        towards: Corner,
    ) -> Corner {
        let from = self.positions[corner.vertex as usize];
        let to = self.positions[towards.vertex as usize];
        let reach = (to - from).length();
        let travelled = (result.positions[moved as usize] - from).length();
        let along = if reach > crate::EPSILON {
            (travelled / reach).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Corner::new(moved, corner.uv.lerp(towards.uv, along))
    }

    fn pulled_in(
        &self,
        face: usize,
        vertex: u32,
        previous: u32,
        next: u32,
        selected: &HashSet<EdgeKey>,
        width: f32,
    ) -> Vec3 {
        let position = self.positions[vertex as usize];
        let normal = self.face_normal(face);
        let to_next = self.positions[next as usize] - position;
        let to_previous = self.positions[previous as usize] - position;
        let next_cut = selected.contains(&EdgeKey::new(vertex, next));
        let previous_cut = selected.contains(&EdgeKey::new(vertex, previous));

        let offset = match (next_cut, previous_cut) {
            (false, false) => return position,
            (true, true) => super::ops::corner_inset(
                normal,
                self.positions[previous as usize],
                position,
                self.positions[next as usize],
                width,
            ),
            (true, false) => slide(to_previous, to_next, width),
            (false, true) => slide(to_next, to_previous, width),
        };
        let limit = to_next.length().min(to_previous.length()) * 0.45;
        position
            + if offset.length() > limit {
                offset.normalize_or_zero() * limit
            } else {
                offset
            }
    }

    fn arc(
        &self,
        result: &mut EditableMesh,
        vertex: u32,
        from: u32,
        to: u32,
        segments: u32,
    ) -> Vec<u32> {
        let start = result.positions[from as usize];
        let end = result.positions[to as usize];
        let control = self.positions[vertex as usize];
        let mut points = Vec::with_capacity(segments as usize + 1);
        points.push(from);
        for step in 1..segments {
            let t = step as f32 / segments as f32;
            let inverse = 1.0 - t;
            let position =
                start * (inverse * inverse) + control * (2.0 * inverse * t) + end * (t * t);
            points.push(result.add_vertex(position));
        }
        points.push(to);
        points
    }

    pub fn set_vertex_position(&mut self, vertex: u32, position: Vec3) -> bool {
        match self.positions.get_mut(vertex as usize) {
            Some(slot) => {
                *slot = position;
                true
            }
            None => false,
        }
    }

    pub fn face_uvs(&self, face: usize) -> Vec<Vec2> {
        self.faces
            .get(face)
            .map(|face| face.corners.iter().map(|corner| corner.uv).collect())
            .unwrap_or_default()
    }

    pub fn face_normals(&self, face: usize) -> Vec<Vec3> {
        self.faces
            .get(face)
            .filter(|face| face.corners.iter().all(|corner| corner.normal.is_some()))
            .map(|face| {
                face.corners
                    .iter()
                    .filter_map(|corner| corner.normal)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_face_normals(&mut self, face: usize, normals: Option<&[Vec3]>) -> bool {
        let Some(entry) = self.faces.get_mut(face) else {
            return false;
        };
        match normals {
            None => entry
                .corners
                .iter_mut()
                .for_each(|corner| corner.normal = None),
            Some(normals) => {
                if entry.corners.len() != normals.len() {
                    return false;
                }
                for (corner, normal) in entry.corners.iter_mut().zip(normals) {
                    corner.normal = Some(*normal);
                }
            }
        }
        true
    }

    pub fn set_face_uvs(&mut self, face: usize, uvs: &[Vec2]) -> bool {
        let Some(entry) = self.faces.get_mut(face) else {
            return false;
        };
        if entry.corners.len() != uvs.len() {
            return false;
        }
        for (corner, uv) in entry.corners.iter_mut().zip(uvs) {
            corner.uv = *uv;
        }
        true
    }
}

fn across_from(map: &EdgeMap, face: usize, edge: EdgeKey) -> Option<usize> {
    map.across(edge, face as u32).map(|face| face as usize)
}

fn slide(along: Vec3, away: Vec3, width: f32) -> Vec3 {
    let direction = along.normalize_or_zero();
    let other = away.normalize_or_zero();
    let sine = direction.cross(other).length().max(0.05);
    direction * (width / sine)
}

fn sort_around(ring: &mut [u32], mesh: &EditableMesh, centre: Vec3, axis: Vec3) {
    let reference = {
        let candidate = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        axis.cross(candidate).normalize_or(Vec3::X)
    };
    let other = axis.cross(reference);
    ring.sort_by(|first, second| {
        let angle = |vertex: &u32| {
            let offset = mesh.positions[*vertex as usize] - centre;
            offset.dot(other).atan2(offset.dot(reference))
        };
        angle(first)
            .partial_cmp(&angle(second))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}
