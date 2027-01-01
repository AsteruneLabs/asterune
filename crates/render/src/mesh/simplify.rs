use rustc_hash::FxHashMap;

use crate::mesh::data::Vertex;

#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn plane(normal: glam::DVec3, d: f64, weight: f64) -> Self {
        let [a, b, c] = normal.to_array();
        Self([
            a * a * weight,
            a * b * weight,
            a * c * weight,
            a * d * weight,
            b * b * weight,
            b * c * weight,
            b * d * weight,
            c * c * weight,
            c * d * weight,
            d * d * weight,
        ])
    }

    fn add(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a += b;
        }
    }

    fn error(&self, p: glam::DVec3) -> f64 {
        let q = &self.0;
        let [x, y, z] = p.to_array();
        q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9]
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Candidate {
    cost: f64,
    from: u32,
    to: u32,
}

impl Eq for Candidate {}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.from.cmp(&self.from))
            .then_with(|| other.to.cmp(&self.to))
    }
}

fn neighbours(
    vertex: u32,
    around: &[Vec<u32>],
    triangles: &[[u32; 3]],
    alive: &[bool],
    out: &mut Vec<u32>,
) {
    out.clear();
    for &triangle in &around[vertex as usize] {
        if alive[triangle as usize] {
            out.extend(
                triangles[triangle as usize]
                    .iter()
                    .copied()
                    .filter(|&other| other != vertex),
            );
        }
    }
    out.sort_unstable();
    out.dedup();
}

pub fn simplify(vertices: &[Vertex], indices: &[u32], target: usize, max_error: f32) -> Vec<u32> {
    collapse(vertices, indices, target, max_error, Outline::Whole)
}

pub fn simplify_sheets(
    vertices: &[Vertex],
    indices: &[u32],
    target: usize,
    max_error: f32,
) -> Vec<u32> {
    collapse(vertices, indices, target, max_error, Outline::Corners)
}

fn distance(point: glam::DVec3, [a, b, c]: [glam::DVec3; 3]) -> f64 {
    let normal = (b - a).cross(c - a);
    let over =
        |from: glam::DVec3, to: glam::DVec3| normal.cross(to - from).dot(point - from) >= 0.0;
    if normal != glam::DVec3::ZERO && over(a, b) && over(b, c) && over(c, a) {
        return (point - a).dot(normal.normalize()).abs();
    }
    let to_side = |from: glam::DVec3, to: glam::DVec3| {
        let along = to - from;
        let length = along.length_squared().max(f64::MIN_POSITIVE);
        let share = ((point - from).dot(along) / length).clamp(0.0, 1.0);
        point.distance(from + along * share)
    };
    to_side(a, b).min(to_side(b, c)).min(to_side(c, a))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outline {
    Whole,
    Corners,
}

const CORNER_COS: f64 = 0.75;

fn collapse(
    vertices: &[Vertex],
    indices: &[u32],
    target: usize,
    max_error: f32,
    outline: Outline,
) -> Vec<u32> {
    let vertex_count = vertices.len();
    let mut triangles: Vec<[u32; 3]> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .copied()
        .filter(|[a, b, c]| a != b && b != c && a != c)
        .collect();
    if triangles.len() <= target || vertex_count == 0 {
        return triangles.concat();
    }
    let position =
        |index: u32| glam::Vec3::from_array(vertices[index as usize].position).as_dvec3();

    let mut used = vec![false; vertex_count];
    for &index in triangles.iter().flatten() {
        used[index as usize] = true;
    }
    let mut first: FxHashMap<[u32; 3], u32> =
        FxHashMap::with_capacity_and_hasher(vertex_count, Default::default());
    let mut welded = vec![0_u32; vertex_count];
    let mut seam = vec![false; vertex_count];
    for (index, vertex) in vertices
        .iter()
        .enumerate()
        .filter(|(index, _)| used[*index])
    {
        match first.entry(vertex.position.map(f32::to_bits)) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                let other = *entry.get();
                seam[index] = true;
                seam[other as usize] = true;
                welded[index] = other;
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(index as u32);
                welded[index] = index as u32;
            }
        }
    }
    drop(first);
    if !used
        .iter()
        .zip(&seam)
        .any(|(&used, &locked)| used && !locked)
    {
        return triangles.concat();
    }
    let edge = |a: u32, b: u32| {
        let (a, b) = (welded[a as usize], welded[b as usize]);
        (u64::from(a.min(b)) << 32) | u64::from(a.max(b))
    };
    let mut edge_uses: FxHashMap<u64, u32> =
        FxHashMap::with_capacity_and_hasher(triangles.len() * 2, Default::default());
    for triangle in &triangles {
        for side in 0..3 {
            *edge_uses
                .entry(edge(triangle[side], triangle[(side + 1) % 3]))
                .or_default() += 1;
        }
    }
    let mut locked = seam;
    let mut quadrics = vec![Quadric::default(); vertex_count];
    let mut rims: FxHashMap<u32, Option<glam::DVec3>> = FxHashMap::default();
    for triangle in &triangles {
        for side in 0..3 {
            let (a, b) = (triangle[side], triangle[(side + 1) % 3]);
            if edge_uses[&edge(a, b)] != 1 {
                continue;
            }
            if outline == Outline::Whole {
                locked[a as usize] = true;
                locked[b as usize] = true;
                continue;
            }
            let along = position(b) - position(a);
            for (vertex, way) in [(a, along), (b, -along)] {
                let way = way.normalize_or_zero();
                match rims.entry(vertex) {
                    std::collections::hash_map::Entry::Vacant(rim) => {
                        rim.insert(Some(way));
                    }
                    std::collections::hash_map::Entry::Occupied(mut rim) => {
                        let straight = rim.get().is_some_and(|other| other.dot(way) < -CORNER_COS);
                        locked[vertex as usize] |= !straight;
                        rim.insert(None);
                    }
                }
            }
            let [p, q, r] = triangle.map(position);
            let out = along.cross((q - p).cross(r - p)).normalize_or_zero();
            let plane = Quadric::plane(out, -out.dot(position(a)), along.length_squared());
            quadrics[a as usize].add(&plane);
            quadrics[b as usize].add(&plane);
        }
    }
    drop((edge_uses, rims));

    let mut around: Vec<Vec<u32>> = vec![Vec::new(); vertex_count];
    for (index, triangle) in triangles.iter().enumerate() {
        let [a, b, c] = triangle.map(position);
        let cross = (b - a).cross(c - a);
        let area = cross.length();
        if area <= 1e-12 {
            continue;
        }
        let normal = cross / area;
        let plane = Quadric::plane(normal, -normal.dot(a), area);
        for &vertex in triangle {
            quadrics[vertex as usize].add(&plane);
            around[vertex as usize].push(index as u32);
        }
    }

    let cost = |quadrics: &[Quadric], from: u32, to: u32| {
        let mut combined = quadrics[from as usize];
        combined.add(&quadrics[to as usize]);
        combined.error(position(to)).max(0.0)
    };
    let mut alive = vec![true; triangles.len()];
    let mut live_triangles = triangles.len();
    let mut removed = vec![false; vertex_count];
    let mut stood_for: Vec<Vec<u32>> = vec![Vec::new(); triangles.len()];
    let (mut moved, mut waiting, mut nearest) = (Vec::new(), Vec::new(), Vec::new());
    let mut beside = Vec::new();
    let mut blocked = vec![false; vertex_count];
    let mut near = Vec::new();
    let mut first_candidates = Vec::with_capacity(vertex_count * 6);
    for from in 0..vertex_count as u32 {
        if locked[from as usize] {
            continue;
        }
        neighbours(from, &around, &triangles, &alive, &mut near);
        for &to in &near {
            first_candidates.push(Candidate {
                cost: cost(&quadrics, from, to),
                from,
                to,
            });
        }
    }
    let mut heap = std::collections::BinaryHeap::from(first_candidates);
    let mut retry = Vec::new();
    let max_error = f64::from(max_error);
    while live_triangles > target {
        let Some(candidate) = heap.pop() else {
            break;
        };
        let (from, to) = (candidate.from as usize, candidate.to as usize);
        if removed[from] || removed[to] {
            continue;
        }
        let now = cost(&quadrics, candidate.from, candidate.to);
        if now > candidate.cost {
            heap.push(Candidate {
                cost: now,
                ..candidate
            });
            continue;
        }
        let destination = position(candidate.to);
        let mut flips = false;
        beside.clear();
        moved.clear();
        for &index in &around[from] {
            if !alive[index as usize] {
                continue;
            }
            let triangle = triangles[index as usize];
            if triangle.contains(&candidate.to) {
                beside.extend(triangle);
                continue;
            }
            let [a, b, c] = triangle.map(position);
            let before = (b - a).cross(c - a);
            let corners = triangle.map(|v| {
                if v == candidate.from {
                    destination
                } else {
                    position(v)
                }
            });
            let after = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
            if before.dot(after) <= 0.0 || after.length_squared() < before.length_squared() * 1e-6 {
                flips = true;
                break;
            }
            moved.push((index, corners));
        }
        if beside.is_empty() {
            continue;
        }
        let goes = |index: u32| {
            let triangle = triangles[index as usize];
            triangle.contains(&candidate.from) && triangle.contains(&candidate.to)
        };
        let loses = |vertex: u32| {
            let mut left = around[vertex as usize].iter();
            !left.any(|&index| alive[index as usize] && !goes(index))
        };
        let mut ends = beside
            .iter()
            .filter(|v| ![candidate.from, candidate.to].contains(v));
        if flips || ends.any(|&vertex| loses(vertex)) {
            blocked[from] = true;
            continue;
        }
        waiting.clear();
        waiting.push(candidate.from);
        for &index in &around[from] {
            waiting.extend(&stood_for[index as usize]);
        }
        nearest.clear();
        nearest.extend(waiting.iter().map_while(|&vertex| {
            let at = position(vertex);
            moved
                .iter()
                .map(|(index, corners)| (distance(at, *corners), *index))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|(out, _)| *out <= max_error)
                .map(|(_, index)| (vertex, index))
        }));
        if nearest.len() < waiting.len() {
            continue;
        }
        for &index in &around[from] {
            stood_for[index as usize].clear();
        }
        for &(vertex, index) in &nearest {
            stood_for[index as usize].push(vertex);
        }
        removed[from] = true;
        near.clear();
        let from_triangles = std::mem::take(&mut around[from]);
        for index in from_triangles {
            if !alive[index as usize] {
                continue;
            }
            let triangle = &mut triangles[index as usize];
            if triangle.contains(&candidate.to) {
                alive[index as usize] = false;
                live_triangles -= 1;
                continue;
            }
            for vertex in triangle.iter_mut() {
                if *vertex == candidate.from {
                    *vertex = candidate.to;
                }
            }
            near.extend(triangle.iter().copied().filter(|&v| v != candidate.to));
            around[to].push(index);
        }
        let merged = quadrics[from];
        quadrics[to].add(&merged);
        around[to].retain(|&index| alive[index as usize]);
        near.sort_unstable();
        near.dedup();
        for &other in &near {
            if !locked[other as usize] {
                heap.push(Candidate {
                    cost: cost(&quadrics, other, candidate.to),
                    from: other,
                    to: candidate.to,
                });
            }
            if !locked[to] {
                heap.push(Candidate {
                    cost: cost(&quadrics, candidate.to, other),
                    from: candidate.to,
                    to: other,
                });
            }
        }
        neighbours(candidate.to, &around, &triangles, &alive, &mut near);
        for &other in near.iter().chain(std::iter::once(&candidate.to)) {
            if std::mem::take(&mut blocked[other as usize]) {
                retry.push(other);
            }
        }
        for from in retry.drain(..) {
            neighbours(from, &around, &triangles, &alive, &mut near);
            for &to in &near {
                heap.push(Candidate {
                    cost: cost(&quadrics, from, to),
                    from,
                    to,
                });
            }
        }
    }
    triangles
        .iter()
        .zip(&alive)
        .filter(|(_, alive)| **alive)
        .flat_map(|(triangle, _)| *triangle)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(n: u32) -> (Vec<Vertex>, Vec<u32>) {
        let mut vertices = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                vertices.push(Vertex {
                    position: [x as f32, 0.0, y as f32],
                    normal: [0.0, 1.0, 0.0],
                    uv: [x as f32 / n as f32, y as f32 / n as f32],
                    ..Vertex::PLAIN
                });
            }
        }
        let mut indices = Vec::new();
        for y in 0..n {
            for x in 0..n {
                let i = y * (n + 1) + x;
                indices.extend([i, i + n + 1, i + 1, i + 1, i + n + 1, i + n + 2]);
            }
        }
        (vertices, indices)
    }

    #[test]
    fn simplify_flat_grid_preserves_border() {
        let (vertices, indices) = grid(16);
        let simplified = simplify(&vertices, &indices, 64, 0.01);
        assert!(
            simplified.len() / 3 <= 64 * 2,
            "{} triangles",
            simplified.len() / 3
        );
        assert!(simplified.len() / 3 < indices.len() / 3 / 2);
        let used: std::collections::HashSet<u32> = simplified.iter().copied().collect();
        for (index, vertex) in vertices.iter().enumerate() {
            let [x, _, z] = vertex.position;
            if x == 0.0 || z == 0.0 || x == 16.0 || z == 16.0 {
                assert!(
                    used.contains(&(index as u32)),
                    "border vertex {index} was collapsed"
                );
            }
        }
        let facing = |triangle: &[u32]| {
            let [a, b, c] =
                [0, 1, 2].map(|k| glam::Vec3::from_array(vertices[triangle[k] as usize].position));
            (b - a).cross(c - a).y.signum()
        };
        let original = facing(&indices[..3]);
        assert!(
            simplified
                .as_chunks::<3>()
                .0
                .iter()
                .all(|triangle| facing(triangle) == original)
        );
    }

    #[test]
    fn sheet_keeps_corners_and_area() {
        let (mut vertices, indices) = grid(4);
        for vertex in &mut vertices {
            vertex.position[1] = (vertex.position[0] - 2.0).powi(2) * -0.02;
        }
        let simplified = simplify_sheets(&vertices, &indices, 1, 0.5);
        assert_eq!(simplified.len() / 3, 2);
        let mut corners: Vec<[f32; 2]> = simplified
            .iter()
            .map(|index| vertices[*index as usize].position)
            .map(|[x, _, z]| [x, z])
            .collect();
        corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
        corners.dedup();
        assert_eq!(corners, [[0.0, 0.0], [0.0, 4.0], [4.0, 0.0], [4.0, 4.0]]);
    }

    fn stippled(height: f32) -> (Vec<Vertex>, Vec<u32>, Vec<u32>) {
        let (mut vertices, indices) = grid(40);
        let mut points = Vec::new();
        for (index, vertex) in vertices.iter_mut().enumerate() {
            let [x, _, z] = vertex.position;
            let point = x % 4.0 == 2.0 && z % 4.0 == 2.0;
            points.extend(point.then_some(index as u32));
            let height = if point { height } else { 0.0 };
            vertex.position = [x * 0.0025, height, z * 0.0025];
        }
        (vertices, indices, points)
    }

    #[test]
    fn simplify_keeps_detail_larger_than_error() {
        let (vertices, indices, points) = stippled(0.0004);
        assert_eq!(points.len(), 100);
        let left = |max_error: f32| {
            let simplified = simplify(&vertices, &indices, 1, max_error);
            let out = furthest(&vertices, points.iter().copied(), &simplified);
            (out, simplified.len() / 3)
        };
        let (out, triangles) = left(0.0002);
        assert!(out <= 0.0002, "a point is {out} from the surface");
        assert!(triangles < 1600, "the flat between them goes: {triangles}");
        let (_, triangles) = left(0.001);
        assert!(triangles < 400, "the points go too: {triangles}");
    }

    fn furthest(vertices: &[Vertex], these: impl Iterator<Item = u32>, surface: &[u32]) -> f64 {
        let at = |index: u32| glam::Vec3::from_array(vertices[index as usize].position).as_dvec3();
        these
            .map(|index| {
                let triangles = surface.as_chunks::<3>().0.iter();
                triangles
                    .map(|triangle| distance(at(index), triangle.map(at)))
                    .fold(f64::MAX, f64::min)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn simplification_is_scale_invariant() {
        let (vertices, indices, _) = stippled(0.0004);
        let mut large = vertices.clone();
        for vertex in &mut large {
            vertex.position = vertex.position.map(|at| at * 1024.0);
        }
        assert_eq!(
            simplify(&vertices, &indices, 1, 0.0002),
            simplify(&large, &indices, 1, 0.0002 * 1024.0)
        );
    }

    #[test]
    fn simplify_respects_error_bound() {
        let (mut vertices, indices) = grid(24);
        for vertex in &mut vertices {
            let [x, _, z] = vertex.position;
            let (dx, dz) = (x - 12.0, z - 12.0);
            vertex.position[1] = (144.0 - dx * dx - dz * dz).max(0.0).sqrt();
        }
        let tight = simplify(&vertices, &indices, 1, 0.001);
        let loose = simplify(&vertices, &indices, 1, 1.0);
        assert!(
            tight.len() > loose.len(),
            "a tighter bound keeps more ({} vs {})",
            tight.len(),
            loose.len()
        );
        for max_error in [0.05, 0.3] {
            let simplified = simplify(&vertices, &indices, 1, max_error);
            let out = furthest(&vertices, 0..vertices.len() as u32, &simplified);
            assert!(out <= f64::from(max_error), "{out} out at {max_error}");
        }
    }

    #[test]
    fn triangle_distance_uses_nearest_feature() {
        let at = glam::DVec3::new;
        let triangle = [at(0.0, 0.0, 0.0), at(4.0, 0.0, 0.0), at(0.0, 3.0, 0.0)];
        for (point, expected) in [
            (at(1.0, 1.0, 2.0), 2.0),
            (at(1.0, 1.0, -2.0), 2.0),
            (at(2.0, -3.0, 4.0), 5.0),
            (at(7.0, 0.0, 4.0), 5.0),
            (at(4.0, 3.0, 0.0), 2.4),
        ] {
            assert!(
                (distance(point, triangle) - expected).abs() < 1e-12,
                "{point}"
            );
        }
        let line = [at(0.0, 0.0, 0.0), at(2.0, 0.0, 0.0), at(4.0, 0.0, 0.0)];
        assert_eq!(distance(at(3.0, 2.0, 0.0), line), 2.0);
    }
}
