use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::mesh::{Corner, EdgeKey, EdgeMap, EditableMesh};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UvChannel {
    #[default]
    Texture,
    Lightmap,
}

impl UvChannel {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "Texture" => Some(Self::Texture),
            "Lightmap" => Some(Self::Lightmap),
            _ => None,
        }
    }
}

impl Corner {
    pub fn uv_in(&self, channel: UvChannel) -> Vec2 {
        match channel {
            UvChannel::Texture => self.uv,
            UvChannel::Lightmap => self.uv2.unwrap_or(self.uv),
        }
    }

    pub fn set_uv_in(&mut self, channel: UvChannel, uv: Vec2) {
        match channel {
            UvChannel::Texture => self.uv = uv,
            UvChannel::Lightmap => self.uv2 = Some(uv),
        }
    }
}

pub type CornerRef = (usize, usize);

const WELD: f32 = 1.0e-5;

impl EditableMesh {
    pub fn has_lightmap_uvs(&self) -> bool {
        self.faces
            .iter()
            .flat_map(|face| &face.corners)
            .any(|corner| corner.uv2.is_some())
    }

    pub fn clear_lightmap_uvs(&mut self) {
        for corner in self.faces.iter_mut().flat_map(|face| &mut face.corners) {
            corner.uv2 = None;
        }
    }

    pub fn seams(&self) -> HashSet<EdgeKey> {
        let mut seams = HashSet::new();
        for (_, face) in self.live_faces() {
            let count = face.corners.len();
            for (index, corner) in face.corners.iter().enumerate() {
                if corner.seam {
                    seams.insert(EdgeKey::new(
                        corner.vertex,
                        face.corners[(index + 1) % count].vertex,
                    ));
                }
            }
        }
        seams
    }

    pub fn set_seams(&mut self, edges: &[EdgeKey], seam: bool) -> usize {
        let wanted: HashSet<EdgeKey> = edges.iter().copied().collect();
        let mut found = HashSet::new();
        for face in &mut self.faces {
            let count = face.corners.len();
            for index in 0..count {
                let edge = EdgeKey::new(
                    face.corners[index].vertex,
                    face.corners[(index + 1) % count].vertex,
                );
                if wanted.contains(&edge) {
                    face.corners[index].seam = seam;
                    found.insert(edge);
                }
            }
        }
        found.len()
    }

    pub fn uv_corners(
        &self,
        faces: &[usize],
        edges: &[EdgeKey],
        vertices: &[u32],
    ) -> Vec<CornerRef> {
        let mut out = Vec::new();
        let faces: HashSet<usize> = faces.iter().copied().collect();
        let vertices: HashSet<u32> = vertices.iter().copied().collect();
        let edges: HashSet<EdgeKey> = edges.iter().copied().collect();
        for (index, face) in self.live_faces() {
            let count = face.corners.len();
            for (at, corner) in face.corners.iter().enumerate() {
                let on_edge = !edges.is_empty()
                    && [(at + count - 1) % count, (at + 1) % count]
                        .iter()
                        .any(|other| {
                            edges
                                .contains(&EdgeKey::new(corner.vertex, face.corners[*other].vertex))
                        });
                if faces.contains(&index) || vertices.contains(&corner.vertex) || on_edge {
                    out.push((index, at));
                }
            }
        }
        out
    }

    pub fn map_uvs(
        &mut self,
        corners: &[CornerRef],
        channel: UvChannel,
        map: impl Fn(Vec2) -> Vec2,
    ) {
        for &(face, at) in corners {
            if let Some(corner) = self
                .faces
                .get_mut(face)
                .and_then(|face| face.corners.get_mut(at))
            {
                let uv = corner.uv_in(channel);
                corner.set_uv_in(channel, map(uv));
            }
        }
    }

    pub fn uv_islands(&self, faces: &[usize], channel: UvChannel) -> Vec<Vec<usize>> {
        self.uv_islands_in(faces, channel, &EdgeMap::build(self))
    }

    pub fn uv_islands_in(
        &self,
        faces: &[usize],
        channel: UvChannel,
        edges: &EdgeMap,
    ) -> Vec<Vec<usize>> {
        self.groups(
            faces,
            |a, b| {
                let (face_a, face_b) = (&self.faces[a.face as usize], &self.faces[b.face as usize]);
                let ends = |face: &crate::mesh::Face, start: u32| {
                    let count = face.corners.len();
                    let first = &face.corners[start as usize];
                    let next = &face.corners[(start as usize + 1) % count];
                    [
                        (first.vertex, first.uv_in(channel)),
                        (next.vertex, next.uv_in(channel)),
                    ]
                };
                let (one, other) = (ends(face_a, a.corner), ends(face_b, b.corner));
                one.iter().all(|(vertex, uv)| {
                    other
                        .iter()
                        .any(|(theirs, at)| theirs == vertex && at.distance(*uv) <= WELD)
                })
            },
            edges,
        )
    }

    pub fn seam_charts(&self, faces: &[usize]) -> Vec<Vec<usize>> {
        let edges = EdgeMap::build(self);
        let seams = self.seams();
        self.groups(
            faces,
            |a, _| {
                let face = &self.faces[a.face as usize];
                let count = face.corners.len();
                let edge = EdgeKey::new(
                    face.corners[a.corner as usize].vertex,
                    face.corners[(a.corner as usize + 1) % count].vertex,
                );
                !seams.contains(&edge)
            },
            &edges,
        )
    }

    fn flattenable_charts(&self, faces: &[usize]) -> Vec<Vec<usize>> {
        let edges = EdgeMap::build(self);
        let seams = self.seams();
        let normals: HashMap<usize, Vec3> = faces
            .iter()
            .map(|&face| (face, self.face_normal(face)))
            .collect();
        let edge_of = |at: crate::mesh::EdgeUse| {
            let face = &self.faces[at.face as usize];
            EdgeKey::new(
                face.corners[at.corner as usize].vertex,
                face.corners[(at.corner as usize + 1) % face.corners.len()].vertex,
            )
        };
        let closed = |chart: &[usize]| {
            let inside: HashSet<usize> = chart.iter().copied().collect();
            chart.iter().all(|&face| {
                let corners = &self.faces[face].corners;
                (0..corners.len()).all(|at| {
                    let edge =
                        EdgeKey::new(corners[at].vertex, corners[(at + 1) % corners.len()].vertex);
                    let uses = edges.uses(edge);
                    uses.len() == 2
                        && !seams.contains(&edge)
                        && uses
                            .iter()
                            .all(|other| inside.contains(&(other.face as usize)))
                })
            })
        };
        let sharp = (45.0_f32).to_radians().cos();
        let mut out = Vec::new();
        for chart in self.seam_charts(faces) {
            if !closed(&chart) {
                out.push(chart);
                continue;
            }
            let smooth = |a: crate::mesh::EdgeUse, b: crate::mesh::EdgeUse| {
                !seams.contains(&edge_of(a))
                    && normals[&(a.face as usize)].dot(normals[&(b.face as usize)]) >= sharp
            };
            for part in self.groups(&chart, smooth, &edges) {
                if !closed(&part) {
                    out.push(part);
                    continue;
                }
                let facing = |normal: Vec3| {
                    let size = normal.abs();
                    let axis = if size.x >= size.y && size.x >= size.z {
                        0
                    } else if size.y >= size.z {
                        1
                    } else {
                        2
                    };
                    axis * 2 + usize::from(normal[axis] < 0.0)
                };
                out.extend(self.groups(
                    &part,
                    |a, b| {
                        smooth(a, b)
                            && facing(normals[&(a.face as usize)])
                                == facing(normals[&(b.face as usize)])
                    },
                    &edges,
                ));
            }
        }
        out
    }

    fn groups(
        &self,
        faces: &[usize],
        joined: impl Fn(crate::mesh::EdgeUse, crate::mesh::EdgeUse) -> bool,
        edges: &EdgeMap,
    ) -> Vec<Vec<usize>> {
        let chosen: Vec<usize> = if faces.is_empty() {
            self.live_faces().map(|(index, _)| index).collect()
        } else {
            faces
                .iter()
                .copied()
                .filter(|face| self.is_face(*face))
                .collect()
        };
        let mut parent: Vec<usize> = (0..self.faces.len()).collect();
        let mut inside = vec![false; self.faces.len()];
        for &face in &chosen {
            inside[face] = true;
        }
        fn root(parent: &mut [usize], mut at: usize) -> usize {
            while parent[at] != at {
                parent[at] = parent[parent[at]];
                at = parent[at];
            }
            at
        }
        let mut join = |uses: &[crate::mesh::EdgeUse]| {
            let [a, b] = uses else {
                return;
            };
            let (fa, fb) = (a.face as usize, b.face as usize);
            if !inside.get(fa).copied().unwrap_or(false)
                || !inside.get(fb).copied().unwrap_or(false)
                || fa == fb
            {
                return;
            }
            if joined(*a, *b) {
                let (ra, rb) = (root(&mut parent, fa), root(&mut parent, fb));
                parent[ra] = rb;
            }
        };
        if chosen.len() * 8 < self.faces.len() {
            for &face in &chosen {
                let corners = &self.faces[face].corners;
                for (index, corner) in corners.iter().enumerate() {
                    let next = corners[(index + 1) % corners.len()].vertex;
                    join(edges.uses(EdgeKey::new(corner.vertex, next)));
                }
            }
        } else {
            for (_, uses) in edges.iter() {
                join(uses);
            }
        }
        let mut grouped: HashMap<usize, Vec<usize>> = HashMap::new();
        for face in chosen {
            let top = root(&mut parent, face);
            grouped.entry(top).or_default().push(face);
        }
        let mut out: Vec<Vec<usize>> = grouped.into_values().collect();
        out.sort_by_key(|group| group[0]);
        out
    }

    pub fn uv_area(&self, faces: &[usize], channel: UvChannel) -> f32 {
        faces
            .iter()
            .filter(|face| self.is_face(**face))
            .map(|face| {
                polygon_area(
                    &self.faces[*face]
                        .corners
                        .iter()
                        .map(|corner| corner.uv_in(channel))
                        .collect::<Vec<_>>(),
                )
                .abs()
            })
            .sum()
    }

    pub fn texel_density(&self, faces: &[usize], channel: UvChannel, texture: u32) -> Option<f32> {
        let faces = self.chosen(faces);
        let surface: f32 = faces.iter().map(|face| self.face_area(*face)).sum();
        let uv = self.uv_area(&faces, channel);
        (surface > 1.0e-9 && uv > 1.0e-12).then(|| (uv / surface).sqrt() * texture as f32)
    }

    pub fn set_texel_density(
        &mut self,
        faces: &[usize],
        channel: UvChannel,
        texture: u32,
        density: f32,
    ) -> usize {
        let faces = self.chosen(faces);
        let islands = self.uv_islands(&faces, channel);
        let mut scaled = 0;
        for island in islands {
            let Some(now) = self.texel_density(&island, channel, texture) else {
                continue;
            };
            let factor = density / now;
            let corners = self.uv_corners(&island, &[], &[]);
            let middle = self.uv_middle(&corners, channel);
            self.map_uvs(&corners, channel, |uv| middle + (uv - middle) * factor);
            scaled += 1;
        }
        scaled
    }

    fn chosen(&self, faces: &[usize]) -> Vec<usize> {
        if faces.is_empty() {
            self.live_faces().map(|(index, _)| index).collect()
        } else {
            faces
                .iter()
                .copied()
                .filter(|face| self.is_face(*face))
                .collect()
        }
    }

    pub fn uv_middle(&self, corners: &[CornerRef], channel: UvChannel) -> Vec2 {
        let (low, high) = self.uv_bounds(corners, channel);
        (low + high) * 0.5
    }

    pub fn uv_bounds(&self, corners: &[CornerRef], channel: UvChannel) -> (Vec2, Vec2) {
        corners.iter().fold(
            (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)),
            |(low, high), &(face, at)| {
                let uv = self.faces[face].corners[at].uv_in(channel);
                (low.min(uv), high.max(uv))
            },
        )
    }

    pub fn unwrap_uvs(&mut self, faces: &[usize], channel: UvChannel, margin: f32) -> usize {
        let faces = self.chosen(faces);
        let charts = self.flattenable_charts(&faces);
        for chart in &charts {
            self.flatten_chart(chart, channel);
        }
        self.pack_islands(charts.clone(), channel, margin, true);
        charts.len()
    }

    pub fn pack_uvs(
        &mut self,
        faces: &[usize],
        channel: UvChannel,
        margin: f32,
        rotate: bool,
    ) -> usize {
        let faces = self.chosen(faces);
        let islands = self.uv_islands(&faces, channel);
        let count = islands.len();
        self.pack_islands(islands, channel, margin, rotate);
        count
    }

    fn pack_islands(
        &mut self,
        islands: Vec<Vec<usize>>,
        channel: UvChannel,
        margin: f32,
        rotate: bool,
    ) {
        let margin = margin.clamp(0.0, 0.25);
        let mut boxes = Vec::with_capacity(islands.len());
        for island in &islands {
            let corners = self.uv_corners(island, &[], &[]);
            if rotate {
                let points: Vec<Vec2> = corners
                    .iter()
                    .map(|&(face, at)| self.faces[face].corners[at].uv_in(channel))
                    .collect();
                let angle = tightest_turn(&points);
                if angle != 0.0 {
                    let (sin, cos) = angle.sin_cos();
                    self.map_uvs(&corners, channel, |uv| {
                        Vec2::new(uv.x * cos - uv.y * sin, uv.x * sin + uv.y * cos)
                    });
                }
            }
            let (low, high) = self.uv_bounds(&corners, channel);
            boxes.push((corners, low, (high - low).max(Vec2::splat(1.0e-6))));
        }
        if boxes.is_empty() {
            return;
        }
        let sizes: Vec<Vec2> = boxes.iter().map(|(_, _, size)| *size).collect();
        let places = shelf_pack(&sizes, margin);
        for ((corners, low, _), (at, scale)) in boxes.iter().zip(places) {
            let (low, at) = (*low, at);
            self.map_uvs(corners, channel, |uv| at + (uv - low) * scale);
        }
    }

    fn flatten_chart(&mut self, chart: &[usize], channel: UvChannel) {
        let flat = lscm(self, chart);
        for (corner, uv) in flat {
            self.faces[corner.0].corners[corner.1].set_uv_in(channel, uv);
        }
    }

    pub fn straighten_uvs(&mut self, corners: &[CornerRef], channel: UvChannel) -> bool {
        let points: Vec<Vec2> = corners
            .iter()
            .map(|&(face, at)| self.faces[face].corners[at].uv_in(channel))
            .collect();
        let mut best = (0.0, Vec2::ZERO, Vec2::ZERO);
        for (index, a) in points.iter().enumerate() {
            for b in &points[index + 1..] {
                let distance = a.distance_squared(*b);
                if distance > best.0 {
                    best = (distance, *a, *b);
                }
            }
        }
        if best.0 <= WELD * WELD {
            return false;
        }
        let (from, along) = (best.1, (best.2 - best.1).normalize());
        self.map_uvs(corners, channel, |uv| from + along * (uv - from).dot(along));
        true
    }

    pub fn align_uvs(&mut self, corners: &[CornerRef], channel: UvChannel, axis: usize, to: Align) {
        if corners.is_empty() {
            return;
        }
        let (low, high) = self.uv_bounds(corners, channel);
        let value = match to {
            Align::Least => low[axis],
            Align::Most => high[axis],
            Align::Middle => (low[axis] + high[axis]) * 0.5,
        };
        self.map_uvs(corners, channel, |mut uv| {
            uv[axis] = value;
            uv
        });
    }

    pub fn stitch_uvs(&mut self, edges: &[EdgeKey], channel: UvChannel) -> usize {
        let mut stitched = 0;
        for edge in edges {
            let map = EdgeMap::build(self);
            let [a, b] = map.uses(*edge) else {
                continue;
            };
            let at = |mesh: &EditableMesh, face: u32, vertex: u32| {
                mesh.faces[face as usize]
                    .corners
                    .iter()
                    .find(|corner| corner.vertex == vertex)
                    .map(|corner| corner.uv_in(channel))
            };
            let (Some(ta), Some(tb), Some(sa), Some(sb)) = (
                at(self, a.face, edge.0),
                at(self, a.face, edge.1),
                at(self, b.face, edge.0),
                at(self, b.face, edge.1),
            ) else {
                continue;
            };
            if ta.distance(sa) <= WELD && tb.distance(sb) <= WELD {
                continue;
            }
            let islands = self.uv_islands(&[], channel);
            let island_of = |face: u32| {
                islands
                    .iter()
                    .position(|island| island.contains(&(face as usize)))
            };
            let moving = island_of(b.face);
            let corners = if let Some(moving) = moving
                && Some(moving) != island_of(a.face)
            {
                self.uv_corners(&islands[moving], &[], &[])
            } else {
                self.faces[b.face as usize]
                    .corners
                    .iter()
                    .enumerate()
                    .filter(|(_, corner)| edge.contains(corner.vertex))
                    .map(|(index, _)| (b.face as usize, index))
                    .collect()
            };
            let span = sb - sa;
            if span.length_squared() <= WELD * WELD {
                continue;
            }
            let target = tb - ta;
            let ratio = Vec2::new(
                (target.x * span.x + target.y * span.y) / span.length_squared(),
                (target.y * span.x - target.x * span.y) / span.length_squared(),
            );
            self.map_uvs(&corners, channel, |uv| {
                let d = uv - sa;
                ta + Vec2::new(d.x * ratio.x - d.y * ratio.y, d.x * ratio.y + d.y * ratio.x)
            });
            stitched += 1;
        }
        stitched
    }

    pub fn copy_uvs(&mut self, from: UvChannel, to: UvChannel) {
        for corner in self.faces.iter_mut().flat_map(|face| &mut face.corners) {
            let uv = corner.uv_in(from);
            corner.set_uv_in(to, uv);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Least,
    Most,
    Middle,
}

fn polygon_area(points: &[Vec2]) -> f32 {
    let mut twice = 0.0;
    for (index, a) in points.iter().enumerate() {
        let b = points[(index + 1) % points.len()];
        twice += a.x * b.y - b.x * a.y;
    }
    twice * 0.5
}

fn tightest_turn(points: &[Vec2]) -> f32 {
    let hull = convex_hull(points);
    if hull.len() < 3 {
        return 0.0;
    }
    let size_at = |angle: f32| {
        let (sin, cos) = angle.sin_cos();
        let (low, high) = hull.iter().fold(
            (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)),
            |(low, high), p| {
                let turned = Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
                (low.min(turned), high.max(turned))
            },
        );
        high - low
    };
    let start = size_at(0.0);
    let mut best = (start.x * start.y, 0.0_f32);
    for (index, a) in hull.iter().enumerate() {
        let b = hull[(index + 1) % hull.len()];
        let direction = b - *a;
        let angle = -direction.y.atan2(direction.x);
        let size = size_at(angle);
        if size.x * size.y < best.0 * 0.999 {
            best = (size.x * size.y, angle);
        }
    }
    let size = size_at(best.1);
    if size.y > size.x {
        best.1 + std::f32::consts::FRAC_PI_2
    } else {
        best.1
    }
}

fn convex_hull(points: &[Vec2]) -> Vec<Vec2> {
    let mut sorted: Vec<Vec2> = points.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    sorted.dedup_by(|a, b| a.distance(*b) <= WELD);
    if sorted.len() < 3 {
        return sorted;
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut hull: Vec<Vec2> = Vec::with_capacity(sorted.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 {
            Box::new(sorted.iter())
        } else {
            Box::new(sorted.iter().rev())
        };
        for point in iter {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], *point) <= 0.0
            {
                hull.pop();
            }
            hull.push(*point);
        }
        hull.pop();
    }
    hull
}

fn shelf_pack(sizes: &[Vec2], margin: f32) -> Vec<(Vec2, f32)> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|a, b| sizes[*b].y.total_cmp(&sizes[*a].y).then(a.cmp(b)));
    let place = |scale: f32| -> Option<Vec<Vec2>> {
        let mut at = vec![Vec2::ZERO; sizes.len()];
        let (mut x, mut y, mut shelf) = (margin, margin, 0.0_f32);
        for &index in &order {
            let size = sizes[index] * scale;
            if size.x + 2.0 * margin > 1.0 {
                return None;
            }
            if x + size.x + margin > 1.0 {
                x = margin;
                y += shelf + margin;
                shelf = 0.0;
            }
            at[index] = Vec2::new(x, y);
            x += size.x + margin;
            shelf = shelf.max(size.y);
        }
        (y + shelf + margin <= 1.0).then_some(at)
    };
    let largest = sizes
        .iter()
        .fold(0.0_f32, |most, size| most.max(size.x).max(size.y))
        .max(1.0e-6);
    let (mut low, mut high) = (0.0_f32, 1.0 / largest);
    for _ in 0..40 {
        let middle = (low + high) * 0.5;
        if place(middle).is_some() {
            low = middle;
        } else {
            high = middle;
        }
    }
    let at = place(low).unwrap_or_else(|| vec![Vec2::splat(margin); sizes.len()]);
    at.into_iter().map(|at| (at, low)).collect()
}

fn lscm(mesh: &EditableMesh, chart: &[usize]) -> Vec<(CornerRef, Vec2)> {
    let seams = mesh.seams();
    let in_chart: HashSet<usize> = chart.iter().copied().collect();
    let mut ids: HashMap<CornerRef, usize> = HashMap::new();
    let mut corners: Vec<CornerRef> = Vec::new();
    for &face in chart {
        for at in 0..mesh.faces[face].corners.len() {
            ids.insert((face, at), corners.len());
            corners.push((face, at));
        }
    }
    let mut parent: Vec<usize> = (0..corners.len()).collect();
    fn root(parent: &mut [usize], mut at: usize) -> usize {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    }
    let edges = EdgeMap::build(mesh);
    for (edge, uses) in edges.iter() {
        let [a, b] = uses else {
            continue;
        };
        if seams.contains(&edge)
            || !in_chart.contains(&(a.face as usize))
            || !in_chart.contains(&(b.face as usize))
        {
            continue;
        }
        for vertex in [edge.0, edge.1] {
            let find = |face: u32| {
                mesh.faces[face as usize]
                    .corners
                    .iter()
                    .position(|corner| corner.vertex == vertex)
                    .map(|at| ids[&(face as usize, at)])
            };
            if let (Some(x), Some(y)) = (find(a.face), find(b.face)) {
                let (rx, ry) = (root(&mut parent, x), root(&mut parent, y));
                parent[rx] = ry;
            }
        }
    }
    let mut unknown_of: HashMap<usize, usize> = HashMap::new();
    let mut unknown = vec![0usize; corners.len()];
    let mut positions: Vec<Vec3> = Vec::new();
    for index in 0..corners.len() {
        let top = root(&mut parent, index);
        let next = unknown_of.len();
        let id = *unknown_of.entry(top).or_insert(next);
        if id == positions.len() {
            let (face, at) = corners[index];
            positions.push(mesh.positions[mesh.faces[face].corners[at].vertex as usize]);
        }
        unknown[index] = id;
    }
    let count = positions.len();

    let mut triangles: Vec<([usize; 3], [Vec2; 3])> = Vec::new();
    let mut normal_sum = Vec3::ZERO;
    for &face in chart {
        let normal = mesh.face_normal(face);
        normal_sum += normal * mesh.face_area(face);
        for [a, b, c] in crate::mesh::triangulate_face(&mesh.positions, &mesh.faces[face], normal) {
            let ids = [
                unknown[ids_of(&ids, face, a)],
                unknown[ids_of(&ids, face, b)],
                unknown[ids_of(&ids, face, c)],
            ];
            let (p0, p1, p2) = (positions[ids[0]], positions[ids[1]], positions[ids[2]]);
            let e1 = p1 - p0;
            let n = e1.cross(p2 - p0);
            if n.length_squared() <= 1.0e-20 {
                continue;
            }
            let x = e1.normalize();
            let y = n.normalize().cross(x);
            let local = [
                Vec2::ZERO,
                Vec2::new(e1.length(), 0.0),
                Vec2::new((p2 - p0).dot(x), (p2 - p0).dot(y)),
            ];
            triangles.push((ids, local));
        }
    }

    let normal = normal_sum.normalize_or(Vec3::Y);
    let tangent = if normal.y.abs() < 0.9 {
        Vec3::Y.cross(normal)
    } else {
        Vec3::X.cross(normal)
    }
    .normalize();
    let bitangent = normal.cross(tangent);
    let projected: Vec<Vec2> = positions
        .iter()
        .map(|p| Vec2::new(p.dot(tangent), p.dot(bitangent)))
        .collect();

    let mut solution = projected.clone();
    if count >= 3 && !triangles.is_empty() {
        let (mut first, mut second) = (0, 0);
        let mut best = -1.0;
        let axis = {
            let (low, high) = projected.iter().fold(
                (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)),
                |(l, h), p| (l.min(*p), h.max(*p)),
            );
            if high.x - low.x >= high.y - low.y {
                0
            } else {
                1
            }
        };
        let mut lowest = f32::MAX;
        for (index, point) in projected.iter().enumerate() {
            if point[axis] < lowest {
                lowest = point[axis];
                first = index;
            }
        }
        for (index, point) in projected.iter().enumerate() {
            let distance = point.distance(projected[first]);
            if distance > best {
                best = distance;
                second = index;
            }
        }
        if first != second {
            solution = solve_lscm(
                count,
                &triangles,
                [(first, projected[first]), (second, projected[second])],
                &projected,
            );
        }
    }

    let winding: f32 = triangles
        .iter()
        .map(|(ids, _)| {
            (solution[ids[1]] - solution[ids[0]]).perp_dot(solution[ids[2]] - solution[ids[0]])
        })
        .sum();
    if winding < 0.0 {
        for uv in &mut solution {
            uv.x = -uv.x;
        }
    }
    let surface: f32 = chart.iter().map(|face| mesh.face_area(*face)).sum();
    let flat: f32 = triangles
        .iter()
        .map(|(ids, _)| {
            (solution[ids[1]] - solution[ids[0]])
                .perp_dot(solution[ids[2]] - solution[ids[0]])
                .abs()
                * 0.5
        })
        .sum();
    let scale = if flat > 1.0e-12 {
        (surface / flat).sqrt()
    } else {
        1.0
    };
    let low = solution
        .iter()
        .fold(Vec2::splat(f32::MAX), |low, uv| low.min(*uv));
    corners
        .iter()
        .enumerate()
        .map(|(index, corner)| (*corner, (solution[unknown[index]] - low) * scale))
        .collect()
}

fn ids_of(ids: &HashMap<CornerRef, usize>, face: usize, at: usize) -> usize {
    ids[&(face, at)]
}

fn solve_lscm(
    count: usize,
    triangles: &[([usize; 3], [Vec2; 3])],
    pins: [(usize, Vec2); 2],
    start: &[Vec2],
) -> Vec<Vec2> {
    let pinned = |index: usize| {
        pins.iter()
            .find(|(pin, _)| *pin == index)
            .map(|(_, at)| *at)
    };
    let mut column = vec![usize::MAX; count];
    let mut free = 0;
    for (index, slot) in column.iter_mut().enumerate() {
        if pinned(index).is_none() {
            *slot = free;
            free += 1;
        }
    }
    let size = free * 2;
    let mut rows: Vec<(Vec<(usize, f64)>, f64)> = Vec::with_capacity(triangles.len() * 2);
    for (ids, local) in triangles {
        let [p1, p2, p3] = *local;
        let twice = f64::from((p2 - p1).perp_dot(p3 - p1));
        if twice.abs() <= 1.0e-18 {
            continue;
        }
        let root = twice.abs().sqrt();
        let w = [p3 - p2, p1 - p3, p2 - p1].map(|w| (f64::from(w.x) / root, f64::from(w.y) / root));
        let mut real: (Vec<(usize, f64)>, f64) = (Vec::with_capacity(6), 0.0);
        let mut imaginary: (Vec<(usize, f64)>, f64) = (Vec::with_capacity(6), 0.0);
        for (j, &vertex) in ids.iter().enumerate() {
            let (a, b) = w[j];
            match pinned(vertex) {
                Some(at) => {
                    let (u, v) = (f64::from(at.x), f64::from(at.y));
                    real.1 -= a * u - b * v;
                    imaginary.1 -= b * u + a * v;
                }
                None => {
                    let c = column[vertex];
                    real.0.push((2 * c, a));
                    real.0.push((2 * c + 1, -b));
                    imaginary.0.push((2 * c, b));
                    imaginary.0.push((2 * c + 1, a));
                }
            }
        }
        rows.push(real);
        rows.push(imaginary);
    }
    let mut x = vec![0.0f64; size];
    for index in 0..count {
        if column[index] != usize::MAX {
            x[2 * column[index]] = f64::from(start[index].x);
            x[2 * column[index] + 1] = f64::from(start[index].y);
        }
    }
    let apply = |x: &[f64]| -> Vec<f64> {
        let mut out = vec![0.0; size];
        for (entries, _) in &rows {
            let dot: f64 = entries.iter().map(|(c, v)| v * x[*c]).sum();
            for (c, v) in entries {
                out[*c] += v * dot;
            }
        }
        out
    };
    let mut rhs = vec![0.0; size];
    let mut diagonal = vec![0.0; size];
    for (entries, b) in &rows {
        for (c, v) in entries {
            rhs[*c] += v * b;
            diagonal[*c] += v * v;
        }
    }
    let ax = apply(&x);
    let mut r: Vec<f64> = rhs.iter().zip(&ax).map(|(b, a)| b - a).collect();
    let precondition = |r: &[f64]| -> Vec<f64> {
        r.iter()
            .zip(&diagonal)
            .map(|(r, d)| if *d > 1.0e-30 { r / d } else { *r })
            .collect()
    };
    let mut z = precondition(&r);
    let mut p = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
    let tolerance = rhs.iter().map(|v| v * v).sum::<f64>().max(1.0e-30) * 1.0e-16;
    for _ in 0..(size * 4).clamp(50, 5000) {
        if r.iter().map(|v| v * v).sum::<f64>() <= tolerance {
            break;
        }
        let ap = apply(&p);
        let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if pap.abs() <= 1.0e-300 {
            break;
        }
        let alpha = rz / pap;
        for i in 0..size {
            x[i] += alpha * p[i];
            r[i] -= alpha * ap[i];
        }
        z = precondition(&r);
        let next: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = next / rz;
        rz = next;
        for i in 0..size {
            p[i] = z[i] + beta * p[i];
        }
    }
    (0..count)
        .map(|index| match pinned(index) {
            Some(at) => at,
            None => Vec2::new(x[2 * column[index]] as f32, x[2 * column[index] + 1] as f32),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folded_strip(count: usize) -> EditableMesh {
        let mut mesh = EditableMesh::new();
        let mut rails = Vec::new();
        let mut at = Vec3::ZERO;
        let mut direction = Vec3::X;
        for step in 0..=count {
            rails.push((mesh.add_vertex(at), mesh.add_vertex(at + Vec3::Z)));
            if step % 2 == 1 {
                direction = if direction == Vec3::X {
                    Vec3::NEG_Y
                } else {
                    Vec3::X
                };
            }
            at += direction;
        }
        for pair in rails.windows(2) {
            mesh.add_face(&[pair[0].0, pair[0].1, pair[1].1, pair[1].0]);
        }
        mesh
    }

    fn uv(mesh: &EditableMesh, face: usize, at: usize) -> Vec2 {
        mesh.faces[face].corners[at].uv
    }

    fn stretch(mesh: &EditableMesh, channel: UvChannel) -> Vec<f32> {
        let mut out = Vec::new();
        for (_, face) in mesh.live_faces() {
            let count = face.corners.len();
            for (index, corner) in face.corners.iter().enumerate() {
                let next = &face.corners[(index + 1) % count];
                let space = mesh.positions[corner.vertex as usize]
                    .distance(mesh.positions[next.vertex as usize]);
                out.push(corner.uv_in(channel).distance(next.uv_in(channel)) / space);
            }
        }
        out
    }

    #[test]
    fn unwrap_cuts_closed_box_at_edges() {
        let mut mesh = crate::primitive::block(Vec3::new(3.0, 4.0, 1.2));
        assert!(mesh.seams().is_empty());
        assert_eq!(
            mesh.unwrap_uvs(&[], UvChannel::Texture, 0.01),
            6,
            "a chart a side"
        );
        let ratios = stretch(&mesh, UvChannel::Texture);
        let first = ratios[0];
        assert!(
            ratios
                .iter()
                .all(|ratio| (ratio - first).abs() < 1e-3 * first),
            "every side kept its shape and the same scale: {ratios:?}"
        );
    }

    #[test]
    fn unwrap_cuts_closed_smooth_ball_by_facing() {
        let mut mesh = crate::primitive::ball(Vec3::splat(2.0));
        let charts = mesh.unwrap_uvs(&[], UvChannel::Texture, 0.01);
        assert!(
            (6..=12).contains(&charts),
            "about one chart per axis direction: {charts}"
        );
        let ratios = stretch(&mesh, UvChannel::Texture);
        let mean = ratios.iter().sum::<f32>() / ratios.len() as f32;
        assert!(
            ratios
                .iter()
                .all(|ratio| *ratio > mean * 0.4 && *ratio < mean * 2.5),
            "no edge crushed or blown up: {ratios:?}"
        );
    }

    #[test]
    fn unwrap_lays_folded_strip_flat_without_stretch() {
        let mut mesh = folded_strip(4);
        assert_eq!(
            mesh.unwrap_uvs(&[], UvChannel::Texture, 0.0),
            1,
            "no seams: one chart"
        );
        let ratios = stretch(&mesh, UvChannel::Texture);
        let first = ratios[0];
        assert!(
            ratios
                .iter()
                .all(|ratio| (ratio - first).abs() < 1e-3 * first),
            "every edge scaled alike: {ratios:?}"
        );
        for (face, _) in mesh.live_faces() {
            let corners = &mesh.faces[face].corners;
            let (a, b, c) = (corners[0].uv, corners[1].uv, corners[2].uv);
            assert!(
                (b - a).dot(c - b).abs() < 1e-3 * first * first,
                "square corners stay square"
            );
        }
        let total: f32 = mesh.uv_area(&mesh.face_ids(), UvChannel::Texture);
        assert!(
            total > 0.1 && total <= 1.0,
            "packed into the square: {total}"
        );
        for corner in mesh.faces.iter().flat_map(|face| &face.corners) {
            assert!(
                corner.uv.cmpge(Vec2::ZERO).all() && corner.uv.cmple(Vec2::ONE).all(),
                "{}",
                corner.uv
            );
        }
    }

    #[test]
    fn seams_separate_packed_charts() {
        let mut mesh = crate::primitive::block(Vec3::new(2.0, 1.0, 1.0));
        let every: Vec<EdgeKey> = mesh.edges();
        assert_eq!(mesh.set_seams(&every, true), 12);
        assert_eq!(mesh.seams().len(), 12);
        assert_eq!(
            mesh.unwrap_uvs(&[], UvChannel::Lightmap, 0.02),
            6,
            "a chart a side"
        );
        assert!(
            mesh.faces
                .iter()
                .flat_map(|face| &face.corners)
                .all(|corner| corner.uv2.is_some()),
            "the lightmap channel is made"
        );
        let islands = mesh.uv_islands(&[], UvChannel::Lightmap);
        assert_eq!(islands.len(), 6);
        let boxes: Vec<(Vec2, Vec2)> = islands
            .iter()
            .map(|island| mesh.uv_bounds(&mesh.uv_corners(island, &[], &[]), UvChannel::Lightmap))
            .collect();
        for (index, a) in boxes.iter().enumerate() {
            assert!(
                a.0.cmpge(Vec2::splat(0.0199)).all() && a.1.cmple(Vec2::splat(0.9801)).all(),
                "inside the margin: {a:?}"
            );
            for b in &boxes[index + 1..] {
                let apart = a.1.x + 0.0199 <= b.0.x
                    || b.1.x + 0.0199 <= a.0.x
                    || a.1.y + 0.0199 <= b.0.y
                    || b.1.y + 0.0199 <= a.0.y;
                assert!(apart, "islands a margin apart: {a:?} {b:?}");
            }
        }
        let density = |face: usize| {
            (mesh.uv_area(&[face], UvChannel::Lightmap) / mesh.face_area(face)).sqrt()
        };
        let first = density(0);
        assert!(
            (0..6).all(|face| (density(face) - first).abs() < 1e-3 * first),
            "one texel density for every side"
        );
        assert_eq!(
            mesh.faces[0].corners[0].uv,
            crate::primitive::block(Vec3::new(2.0, 1.0, 1.0)).faces[0].corners[0].uv,
            "texture UVs untouched"
        );
    }

    #[test]
    fn texel_density_is_set_island_by_island() {
        let mut mesh = folded_strip(2);
        mesh.unwrap_uvs(&[], UvChannel::Texture, 0.0);
        assert_eq!(
            mesh.set_texel_density(&[], UvChannel::Texture, 1024, 256.0),
            1
        );
        let density = mesh.texel_density(&[], UvChannel::Texture, 1024).unwrap();
        assert!((density - 256.0).abs() < 0.01, "{density}");
        assert!((mesh.uv_area(&mesh.face_ids(), UvChannel::Texture) - 0.125).abs() < 1e-4);
    }

    #[test]
    fn uv_discontinuities_split_face_islands() {
        let mut mesh = folded_strip(40);
        for (index, face) in mesh.faces.iter_mut().enumerate() {
            let u = index as f32 + if index >= 3 { 100.0 } else { 0.0 };
            let at = [
                Vec2::new(u, 0.0),
                Vec2::new(u, 1.0),
                Vec2::new(u + 1.0, 1.0),
                Vec2::new(u + 1.0, 0.0),
            ];
            for (corner, uv) in face.corners.iter_mut().zip(at) {
                corner.uv = uv;
            }
        }
        assert_eq!(
            mesh.uv_islands(&[1, 2, 3, 4], UvChannel::Texture),
            vec![vec![1, 2], vec![3, 4]]
        );
        assert_eq!(
            mesh.uv_islands(&[0, 5, 30], UvChannel::Texture),
            vec![vec![0], vec![5], vec![30]],
            "faces apart are islands of their own"
        );
        assert_eq!(mesh.uv_islands(&[], UvChannel::Texture).len(), 2);
    }

    #[test]
    fn stitch_rejoins_adjacent_uv_islands() {
        let mut mesh = folded_strip(2);
        mesh.unwrap_uvs(&[], UvChannel::Texture, 0.0);
        let shared = EdgeKey::new(
            mesh.faces[0].corners[3].vertex,
            mesh.faces[0].corners[2].vertex,
        );
        let before: Vec<Vec2> = mesh.faces[1]
            .corners
            .iter()
            .map(|corner| corner.uv)
            .collect();
        let second = mesh.uv_corners(&[1], &[], &[]);
        mesh.map_uvs(&second, UvChannel::Texture, |uv| {
            Vec2::new(-uv.y, uv.x) + Vec2::new(3.0, 1.0)
        });
        assert_eq!(mesh.uv_islands(&[], UvChannel::Texture).len(), 2);
        assert_eq!(mesh.stitch_uvs(&[shared], UvChannel::Texture), 1);
        assert_eq!(
            mesh.uv_islands(&[], UvChannel::Texture).len(),
            1,
            "one island again"
        );
        for (corner, was) in mesh.faces[1].corners.iter().zip(before) {
            assert!(
                corner.uv.distance(was) < 1e-4,
                "back where it was: {} vs {was}",
                corner.uv
            );
        }
    }

    #[test]
    fn align_and_straighten_move_only_chosen_uvs() {
        let mut mesh = folded_strip(1);
        mesh.faces[0].corners[0].uv = Vec2::new(0.0, 0.0);
        mesh.faces[0].corners[1].uv = Vec2::new(0.1, 0.5);
        mesh.faces[0].corners[2].uv = Vec2::new(0.3, 1.0);
        mesh.faces[0].corners[3].uv = Vec2::new(0.9, 0.2);
        let three = [(0, 0), (0, 1), (0, 2)];
        mesh.align_uvs(&three, UvChannel::Texture, 0, Align::Most);
        assert_eq!(
            [uv(&mesh, 0, 0).x, uv(&mesh, 0, 1).x, uv(&mesh, 0, 2).x],
            [0.3, 0.3, 0.3]
        );
        assert_eq!(uv(&mesh, 0, 3), Vec2::new(0.9, 0.2), "the fourth stays");
        mesh.faces[0].corners[1].uv = Vec2::new(0.5, 0.5);
        assert!(mesh.straighten_uvs(&three, UvChannel::Texture));
        let line = |at: Vec2| {
            (at - uv(&mesh, 0, 0))
                .perp_dot(uv(&mesh, 0, 2) - uv(&mesh, 0, 0))
                .abs()
        };
        assert!(
            line(uv(&mesh, 0, 1)) < 1e-5,
            "the middle one is on the line through the ends"
        );
    }

    #[test]
    fn seams_survive_triangulating_and_saving() {
        let mut mesh = crate::primitive::block(Vec3::ONE);
        let edge = mesh.face_edges(0)[0];
        mesh.set_seams(&[edge], true);
        mesh.copy_uvs(UvChannel::Texture, UvChannel::Lightmap);
        mesh.faces[0].corners[0].uv2 = Some(Vec2::new(0.25, 0.75));
        let read = crate::decode_mesh(&crate::encode_mesh(&mesh)).expect("it reads back");
        assert_eq!(read.seams(), [edge].into_iter().collect());
        assert_eq!(read.faces[0].corners[0].uv2, Some(Vec2::new(0.25, 0.75)));
        let plain = crate::primitive::block(Vec3::ONE);
        let plain_read = crate::decode_mesh(&crate::encode_mesh(&plain)).unwrap();
        assert!(
            !plain_read.has_lightmap_uvs() && plain_read.seams().is_empty(),
            "nothing made up"
        );
        assert_eq!(
            read.triangulated().seams(),
            [edge].into_iter().collect(),
            "the cut-in diagonals are not seams"
        );
    }

    #[test]
    fn missing_corners_skip_uv_edits() {
        let mut mesh = folded_strip(2);
        mesh.remove_face(0);
        assert_eq!(mesh.unwrap_uvs(&[], UvChannel::Texture, 0.0), 1);
        assert!(mesh.faces[0].corners.is_empty());
    }
}
