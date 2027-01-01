use std::collections::HashMap;

use glam::{Vec2, Vec3};

use super::{Corner, EdgeMap, EditableMesh, Face};
use crate::{EPSILON, EPSILON_SQUARED};

impl EditableMesh {
    pub fn weld(&mut self, distance: f32) {
        if self.positions.is_empty() {
            return;
        }
        let distance = distance.max(f32::MIN_POSITIVE);
        let squared = distance * distance;
        let cell_of = |position: Vec3| {
            (
                (position.x / distance).floor() as i64,
                (position.y / distance).floor() as i64,
                (position.z / distance).floor() as i64,
            )
        };

        let mut cells: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
        let mut remap: Vec<u32> = (0..self.positions.len() as u32).collect();

        for index in 0..self.positions.len() {
            let position = self.positions[index];
            let (x, y, z) = cell_of(position);
            let mut found = None;
            'search: for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(bucket) = cells.get(&(x + dx, y + dy, z + dz)) else {
                            continue;
                        };
                        for candidate in bucket {
                            if self.positions[*candidate as usize].distance_squared(position)
                                <= squared
                            {
                                found = Some(*candidate);
                                break 'search;
                            }
                        }
                    }
                }
            }
            match found {
                Some(existing) => remap[index] = existing,
                None => cells.entry((x, y, z)).or_default().push(index as u32),
            }
        }

        self.remap_vertices(&remap);
    }

    pub(super) fn remap_vertices(&mut self, remap: &[u32]) {
        for face in self.faces.iter_mut() {
            if face.corners.is_empty() {
                continue;
            }
            for corner in face.corners.iter_mut() {
                corner.vertex = remap[corner.vertex as usize];
            }
            let mut kept: Vec<Corner> = Vec::with_capacity(face.corners.len());
            for corner in &face.corners {
                if kept.last().is_none_or(|last| last.vertex != corner.vertex) {
                    kept.push(*corner);
                }
            }
            while kept.len() >= 2 && kept[0].vertex == kept[kept.len() - 1].vertex {
                kept.pop();
            }
            face.corners = if kept.len() >= 3 { kept } else { Vec::new() };
        }
    }

    pub fn compact(&mut self) {
        self.faces.retain(|face| face.len() >= 3);
        // Survivors keep their order: scripts address vertices by slot
        // (`SetVertexPositions`), and skin weights and morph targets are kept
        // per slot, so a mesh with nothing to drop must come back unchanged.
        let mut used = vec![false; self.positions.len()];
        for face in &self.faces {
            for corner in &face.corners {
                used[corner.vertex as usize] = true;
            }
        }
        let mut remap = vec![u32::MAX; self.positions.len()];
        let mut kept = Vec::with_capacity(self.positions.len());
        for (old, position) in self.positions.iter().enumerate() {
            if used[old] {
                remap[old] = kept.len() as u32;
                kept.push(*position);
            }
        }
        for face in &mut self.faces {
            for corner in &mut face.corners {
                corner.vertex = remap[corner.vertex as usize];
            }
        }
        self.positions = kept;
    }

    pub fn drop_degenerate_faces(&mut self) {
        let areas: Vec<f32> = (0..self.faces.len())
            .map(|face| self.face_area(face))
            .collect();
        for (index, face) in self.faces.iter_mut().enumerate() {
            if areas[index] <= EPSILON_SQUARED {
                face.corners.clear();
            }
        }
    }

    pub fn triangulate(&mut self) {
        let mut extra: Vec<Face> = Vec::new();
        for index in 0..self.faces.len() {
            if self.faces[index].corners.len() <= 3 {
                continue;
            }
            let face = self.faces[index].clone();
            let normal = self.face_normal(index);
            let mut triangles = triangulate_face(&self.positions, &face, normal).into_iter();
            let Some([a, b, c]) = triangles.next() else {
                self.faces[index].corners.clear();
                continue;
            };
            self.faces[index].corners = triangle_corners(&face, [a, b, c]);
            for [a, b, c] in triangles {
                extra.push(Face {
                    corners: triangle_corners(&face, [a, b, c]),
                    material: face.material,
                    smooth: face.smooth,
                });
            }
        }
        self.faces.append(&mut extra);
    }

    /// For passes that need triangles but must not destroy the polygons.
    pub fn triangulated(&self) -> EditableMesh {
        let mut copy = self.clone();
        copy.triangulate();
        copy
    }

    pub fn extrude_faces(&mut self, faces: &[usize], distance: f32) -> Vec<usize> {
        if faces.is_empty() {
            return Vec::new();
        }
        let selected: std::collections::HashSet<usize> = faces
            .iter()
            .copied()
            .filter(|face| self.is_face(*face))
            .collect();
        if selected.is_empty() {
            return Vec::new();
        }
        let edges = EdgeMap::build(self);

        let mut offsets: HashMap<u32, (Vec3, f32)> = HashMap::new();
        for face in &selected {
            let normal = self.face_normal(*face);
            for corner in &self.faces[*face].corners {
                let entry = offsets.entry(corner.vertex).or_insert((Vec3::ZERO, 0.0));
                entry.0 += normal;
                entry.1 += 1.0;
            }
        }
        let mut lifted: HashMap<u32, u32> = HashMap::with_capacity(offsets.len());
        for (vertex, (sum, count)) in offsets {
            let direction = (sum / count).normalize_or_zero();
            let position = self.positions[vertex as usize] + direction * distance;
            lifted.insert(vertex, self.add_vertex(position));
        }

        let mut walls = Vec::new();
        for face in &selected {
            let corners = &self.faces[*face].corners;
            let count = corners.len();
            for index in 0..count {
                let from = corners[index].vertex;
                let to = corners[(index + 1) % count].vertex;
                let key = super::EdgeKey::new(from, to);
                let shared = edges.uses(key).iter().any(|entry| {
                    entry.face as usize != *face && selected.contains(&(entry.face as usize))
                });
                if shared {
                    continue;
                }
                let material = self.faces[*face].material;
                walls.push((from, to, lifted[&from], lifted[&to], material));
            }
        }
        for (from, to, lifted_from, lifted_to, material) in walls {
            let mut wall = Face::new(vec![
                Corner::bare(from),
                Corner::bare(to),
                Corner::bare(lifted_to),
                Corner::bare(lifted_from),
            ]);
            wall.material = material;
            self.push_face(wall);
        }

        for face in &selected {
            for corner in self.faces[*face].corners.iter_mut() {
                corner.vertex = lifted[&corner.vertex];
            }
        }
        let mut lifted_faces: Vec<usize> = selected.into_iter().collect();
        lifted_faces.sort_unstable();
        lifted_faces
    }

    pub fn inset_faces(&mut self, faces: &[usize], amount: f32) -> Vec<usize> {
        faces
            .iter()
            .filter_map(|face| self.inset_face(*face, amount))
            .collect()
    }

    pub fn inset_face(&mut self, face: usize, amount: f32) -> Option<usize> {
        if amount <= 0.0 {
            return Some(face);
        }
        if !self.is_face(face) {
            return None;
        }
        let entry = self.faces[face].clone();
        let centre = self.face_centroid(face);
        let normal = self.face_normal(face);
        let count = entry.corners.len();
        let inner: Vec<u32> = (0..count)
            .map(|slot| {
                let position = self.positions[entry.corners[slot].vertex as usize];
                let previous =
                    self.positions[entry.corners[(slot + count - 1) % count].vertex as usize];
                let next = self.positions[entry.corners[(slot + 1) % count].vertex as usize];
                let offset = corner_inset(normal, previous, position, next, amount);
                let reach = (centre - position).length();
                let offset = if offset.length() > reach {
                    (centre - position).normalize_or_zero() * reach
                } else {
                    offset
                };
                self.add_vertex(position + offset)
            })
            .collect();

        for index in 0..count {
            let next = (index + 1) % count;
            let mut ring = Face::new(vec![
                entry.corners[index],
                entry.corners[next],
                Corner::new(inner[next], entry.corners[next].uv),
                Corner::new(inner[index], entry.corners[index].uv),
            ]);
            ring.material = entry.material;
            ring.smooth = entry.smooth;
            self.push_face(ring);
        }
        for (index, corner) in self.faces[face].corners.iter_mut().enumerate() {
            corner.vertex = inner[index];
        }
        Some(face)
    }

    pub fn fill_holes(&mut self, material: u16) -> usize {
        let loops = EdgeMap::build(self).boundary_loops();
        let filled = loops.len();
        for ring in loops {
            let centre: Vec3 = ring
                .iter()
                .map(|vertex| self.positions[*vertex as usize])
                .sum::<Vec3>()
                / ring.len() as f32;
            let hub = self.add_vertex(centre);
            for index in 0..ring.len() {
                let next = (index + 1) % ring.len();
                let mut fan = Face::new(vec![
                    Corner::bare(ring[next]),
                    Corner::bare(ring[index]),
                    Corner::bare(hub),
                ]);
                fan.material = material;
                self.push_face(fan);
            }
        }
        filled
    }

    pub fn project_box_uvs(&mut self, scale: f32) {
        let scale = if scale.abs() < EPSILON { 1.0 } else { scale };
        for index in self.face_ids() {
            let normal = self.face_normal(index);
            let axis = normal.abs();
            for corner in self.faces[index].corners.iter_mut() {
                let position = self.positions[corner.vertex as usize] / scale;
                corner.uv = if axis.x >= axis.y && axis.x >= axis.z {
                    Vec2::new(position.z * normal.x.signum(), -position.y)
                } else if axis.y >= axis.z {
                    Vec2::new(position.x, position.z * normal.y.signum())
                } else {
                    Vec2::new(-position.x * normal.z.signum(), -position.y)
                };
            }
        }
    }
}

fn triangle_corners(face: &Face, triangle: [usize; 3]) -> Vec<Corner> {
    let count = face.corners.len();
    (0..3)
        .map(|at| {
            let (from, to) = (triangle[at], triangle[(at + 1) % 3]);
            let mut corner = face.corners[from];
            corner.seam = corner.seam && to == (from + 1) % count;
            corner
        })
        .collect()
}

pub(crate) fn triangulate_face(positions: &[Vec3], face: &Face, normal: Vec3) -> Vec<[usize; 3]> {
    if face.corners.len() == 3 {
        return vec![[0, 1, 2]];
    }
    let flat: Vec<Vec2> = face
        .corners
        .iter()
        .map(|corner| flatten(positions[corner.vertex as usize], normal))
        .collect();
    ear_clip(&flat)
}

fn flatten(point: Vec3, normal: Vec3) -> Vec2 {
    let axis = normal.abs();
    if axis.x >= axis.y && axis.x >= axis.z {
        Vec2::new(point.y * normal.x.signum(), point.z)
    } else if axis.y >= axis.z {
        Vec2::new(point.z * normal.y.signum(), point.x)
    } else {
        Vec2::new(point.x * normal.z.signum(), point.y)
    }
}

fn ear_clip(points: &[Vec2]) -> Vec<[usize; 3]> {
    let count = points.len();
    if count < 3 {
        return Vec::new();
    }
    if count == 3 {
        return vec![[0, 1, 2]];
    }
    let clockwise = signed_area(points) < 0.0;
    let mut remaining: Vec<usize> = (0..count).collect();
    let mut triangles = Vec::with_capacity(count - 2);
    let mut guard = count * count;

    while remaining.len() > 3 {
        guard = guard.saturating_sub(1);
        if guard == 0 {
            break;
        }
        let mut clipped = false;
        for slot in 0..remaining.len() {
            let previous = remaining[(slot + remaining.len() - 1) % remaining.len()];
            let current = remaining[slot];
            let next = remaining[(slot + 1) % remaining.len()];
            let (a, b, c) = (points[previous], points[current], points[next]);
            let cross = (b - a).perp_dot(c - b);
            if (cross < 0.0) != clockwise || cross.abs() < f32::EPSILON {
                continue;
            }
            let contains = remaining.iter().any(|other| {
                *other != previous
                    && *other != current
                    && *other != next
                    && point_in_triangle(points[*other], a, b, c)
            });
            if contains {
                continue;
            }
            triangles.push([previous, current, next]);
            remaining.remove(slot);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }

    if remaining.len() == 3 {
        triangles.push([remaining[0], remaining[1], remaining[2]]);
    } else {
        triangles.clear();
        for index in 1..count - 1 {
            triangles.push([0, index, index + 1]);
        }
    }
    triangles
}

fn signed_area(points: &[Vec2]) -> f32 {
    let mut area = 0.0;
    for index in 0..points.len() {
        let current = points[index];
        let next = points[(index + 1) % points.len()];
        area += current.perp_dot(next);
    }
    area * 0.5
}

fn point_in_triangle(point: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let first = (b - a).perp_dot(point - a);
    let second = (c - b).perp_dot(point - b);
    let third = (a - c).perp_dot(point - c);
    let negative = first < 0.0 || second < 0.0 || third < 0.0;
    let positive = first > 0.0 || second > 0.0 || third > 0.0;
    !(negative && positive)
}

pub(crate) fn corner_inset(
    normal: Vec3,
    previous: Vec3,
    position: Vec3,
    next: Vec3,
    amount: f32,
) -> Vec3 {
    let into_face = |along: Vec3| normal.cross(along.normalize_or_zero()).normalize_or_zero();
    let first = into_face(next - position);
    let second = into_face(position - previous);
    if first == Vec3::ZERO {
        return second * amount;
    }
    if second == Vec3::ZERO {
        return first * amount;
    }
    let dot = first.dot(second).clamp(-0.999, 0.999);
    (first + second) * (amount / (1.0 + dot))
}
