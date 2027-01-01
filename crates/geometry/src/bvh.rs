use glam::Vec3;

const BINS: usize = 12;
const LEAF: usize = 4;
const MAX_DEPTH: usize = 60;

#[derive(Clone, Copy, Debug)]
struct Bounds {
    low: Vec3,
    high: Vec3,
}

impl Bounds {
    const EMPTY: Self = Self {
        low: Vec3::splat(f32::INFINITY),
        high: Vec3::splat(f32::NEG_INFINITY),
    };

    fn grow(&mut self, point: Vec3) {
        self.low = self.low.min(point);
        self.high = self.high.max(point);
    }

    fn join(&mut self, other: &Bounds) {
        self.low = self.low.min(other.low);
        self.high = self.high.max(other.high);
    }

    fn area(&self) -> f32 {
        let size = (self.high - self.low).max(Vec3::ZERO);
        2.0 * (size.x * size.y + size.y * size.z + size.z * size.x)
    }

    fn slab(&self, origin: Vec3, inverse: Vec3, far: f32) -> Option<f32> {
        let a = (self.low - origin) * inverse;
        let b = (self.high - origin) * inverse;
        let near = a.min(b).max_element().max(0.0);
        let exit = a.max(b).min_element().min(far);
        (near <= exit).then_some(near)
    }
}

#[derive(Clone, Copy, Debug)]
struct Node {
    bounds: Bounds,
    start: u32,
    count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub triangle: u32,
    pub distance: f32,
    pub u: f32,
    pub v: f32,
}

impl Hit {
    pub fn weights(&self) -> [f32; 3] {
        [1.0 - self.u - self.v, self.u, self.v]
    }
}

pub struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
    corners: Vec<[Vec3; 3]>,
}

impl Bvh {
    pub fn build(positions: &[Vec3], indices: &[u32]) -> Self {
        let corners: Vec<[Vec3; 3]> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                [
                    positions[t[0] as usize],
                    positions[t[1] as usize],
                    positions[t[2] as usize],
                ]
            })
            .collect();
        let centres: Vec<Vec3> = corners.iter().map(|c| (c[0] + c[1] + c[2]) / 3.0).collect();
        let boxes: Vec<Bounds> = corners
            .iter()
            .map(|c| {
                let mut bounds = Bounds::EMPTY;
                c.iter().for_each(|&p| bounds.grow(p));
                bounds
            })
            .collect();
        let mut order: Vec<u32> = (0..corners.len() as u32).collect();
        let mut nodes = Vec::with_capacity(corners.len().max(1) * 2);
        if !corners.is_empty() {
            split(
                &mut nodes,
                &mut order,
                0,
                corners.len(),
                &boxes,
                &centres,
                0,
            );
        }
        Self {
            nodes,
            order,
            corners,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.corners.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.corners.len()
    }

    pub fn closest(&self, origin: Vec3, direction: Vec3, far: f32) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        self.walk(origin, direction, far, |hit, far| {
            *far = hit.distance;
            best = Some(hit);
            false
        });
        best
    }

    pub fn occluded(&self, origin: Vec3, direction: Vec3, far: f32) -> bool {
        let mut met = false;
        self.walk(origin, direction, far, |_, _| {
            met = true;
            true
        });
        met
    }

    fn walk(
        &self,
        origin: Vec3,
        direction: Vec3,
        far: f32,
        mut found: impl FnMut(Hit, &mut f32) -> bool,
    ) {
        if self.nodes.is_empty() {
            return;
        }
        let inverse = direction.recip();
        let mut far = far;
        let mut stack = [0u32; MAX_DEPTH + 4];
        let mut depth = 1;
        while depth > 0 {
            depth -= 1;
            let node = &self.nodes[stack[depth] as usize];
            if node.bounds.slab(origin, inverse, far).is_none() {
                continue;
            }
            if node.count > 0 {
                let first = node.start as usize;
                for &triangle in &self.order[first..first + node.count as usize] {
                    if let Some((distance, u, v)) =
                        intersect(&self.corners[triangle as usize], origin, direction)
                        && distance < far
                    {
                        let hit = Hit {
                            triangle,
                            distance,
                            u,
                            v,
                        };
                        if found(hit, &mut far) {
                            return;
                        }
                    }
                }
                continue;
            }
            let index = stack[depth] as usize;
            let (left, right) = (index + 1, node.start as usize);
            let near_left = self.nodes[left]
                .bounds
                .slab(origin, inverse, far)
                .zip(self.nodes[right].bounds.slab(origin, inverse, far))
                .is_none_or(|(l, r)| l <= r);
            if depth + 2 > stack.len() {
                continue;
            }
            let (first, second) = if near_left {
                (right, left)
            } else {
                (left, right)
            };
            stack[depth] = first as u32;
            stack[depth + 1] = second as u32;
            depth += 2;
        }
    }
}

fn split(
    nodes: &mut Vec<Node>,
    order: &mut [u32],
    start: usize,
    end: usize,
    boxes: &[Bounds],
    centres: &[Vec3],
    depth: usize,
) {
    let at = nodes.len();
    let mut bounds = Bounds::EMPTY;
    let mut spread = Bounds::EMPTY;
    for &triangle in &order[start..end] {
        bounds.join(&boxes[triangle as usize]);
        spread.grow(centres[triangle as usize]);
    }
    nodes.push(Node {
        bounds,
        start: start as u32,
        count: (end - start) as u32,
    });
    let count = end - start;
    if count <= LEAF || depth >= MAX_DEPTH {
        return;
    }
    let extent = spread.high - spread.low;
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };
    if extent[axis] <= 1e-12 {
        return;
    }
    let bin_of = |centre: Vec3| -> usize {
        (((centre[axis] - spread.low[axis]) / extent[axis]) * BINS as f32)
            .clamp(0.0, BINS as f32 - 1.0) as usize
    };
    let mut bins = [(Bounds::EMPTY, 0usize); BINS];
    for &triangle in &order[start..end] {
        let bin = &mut bins[bin_of(centres[triangle as usize])];
        bin.0.join(&boxes[triangle as usize]);
        bin.1 += 1;
    }
    let mut best = (f32::INFINITY, 0);
    for cut in 1..BINS {
        let (mut left, mut right) = (Bounds::EMPTY, Bounds::EMPTY);
        let (mut left_count, mut right_count) = (0, 0);
        for (bin, (b, n)) in bins.iter().enumerate() {
            if *n == 0 {
                continue;
            }
            if bin < cut {
                left.join(b);
                left_count += n;
            } else {
                right.join(b);
                right_count += n;
            }
        }
        if left_count == 0 || right_count == 0 {
            continue;
        }
        let cost = left.area() * left_count as f32 + right.area() * right_count as f32;
        if cost < best.0 {
            best = (cost, cut);
        }
    }
    let middle = if best.1 == 0 {
        order[start..end]
            .sort_by(|a, b| centres[*a as usize][axis].total_cmp(&centres[*b as usize][axis]));
        start + count / 2
    } else {
        if best.0 >= bounds.area() * count as f32 && count <= LEAF * 4 {
            return;
        }
        let slice = &mut order[start..end];
        let mut left = 0;
        for i in 0..slice.len() {
            if bin_of(centres[slice[i] as usize]) < best.1 {
                slice.swap(i, left);
                left += 1;
            }
        }
        start + left
    };
    nodes[at].count = 0;
    split(nodes, order, start, middle, boxes, centres, depth + 1);
    nodes[at].start = nodes.len() as u32;
    split(nodes, order, middle, end, boxes, centres, depth + 1);
}

fn intersect(corners: &[Vec3; 3], origin: Vec3, direction: Vec3) -> Option<(f32, f32, f32)> {
    let e1 = corners[1] - corners[0];
    let e2 = corners[2] - corners[0];
    let p = direction.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inverse = 1.0 / det;
    let s = origin - corners[0];
    let u = s.dot(p) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = direction.dot(q) * inverse;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inverse;
    (t > 0.0).then_some((t, u, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> (Vec<Vec3>, Vec<u32>) {
        let mut positions = Vec::new();
        for i in 0..8 {
            positions.push(Vec3::new(
                if i & 1 == 0 { -0.5 } else { 0.5 },
                if i & 2 == 0 { -0.5 } else { 0.5 },
                if i & 4 == 0 { -0.5 } else { 0.5 },
            ));
        }
        let quads = [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ];
        let mut indices = Vec::new();
        for q in quads {
            indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        (positions, indices)
    }

    fn brute(positions: &[Vec3], indices: &[u32], origin: Vec3, direction: Vec3) -> Option<f32> {
        indices
            .as_chunks::<3>()
            .0
            .iter()
            .filter_map(|t| {
                intersect(
                    &[
                        positions[t[0] as usize],
                        positions[t[1] as usize],
                        positions[t[2] as usize],
                    ],
                    origin,
                    direction,
                )
            })
            .map(|(t, _, _)| t)
            .min_by(f32::total_cmp)
    }

    #[test]
    fn ray_hits_nearest_cube_face() {
        let (positions, indices) = cube();
        let bvh = Bvh::build(&positions, &indices);
        let hit = bvh
            .closest(Vec3::new(0.1, 0.2, 3.0), Vec3::NEG_Z, 100.0)
            .unwrap();
        assert!((hit.distance - 2.5).abs() < 1e-5, "{hit:?}");
        assert!(bvh.occluded(Vec3::new(0.1, 0.2, 3.0), Vec3::NEG_Z, 100.0));
        assert!(
            !bvh.occluded(Vec3::new(0.1, 0.2, 3.0), Vec3::NEG_Z, 2.0),
            "the cube is 2.5 away"
        );
        assert!(
            bvh.closest(Vec3::new(2.0, 0.0, 3.0), Vec3::NEG_Z, 100.0)
                .is_none()
        );
    }

    #[test]
    fn closest_hits_agree_with_trying_every_triangle() {
        let (cube_positions, cube_indices) = cube();
        let (mut positions, mut indices) = (Vec::new(), Vec::new());
        for i in 0..200u32 {
            let offset = Vec3::new(
                (i % 10) as f32 * 1.7,
                ((i / 10) % 5) as f32 * 1.3,
                (i / 50) as f32 * 2.1,
            );
            let base = positions.len() as u32;
            positions.extend(cube_positions.iter().map(|p| *p * 0.8 + offset));
            indices.extend(cube_indices.iter().map(|i| i + base));
        }
        let bvh = Bvh::build(&positions, &indices);
        let mut state = 12345u32;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        let mut hits = 0;
        for _ in 0..500 {
            let origin = Vec3::new(
                random() * 20.0 - 2.0,
                random() * 10.0 - 2.0,
                random() * 12.0 - 2.0,
            );
            let direction = Vec3::new(random() - 0.5, random() - 0.5, random() - 0.5).normalize();
            let expected = brute(&positions, &indices, origin, direction);
            let found = bvh
                .closest(origin, direction, f32::INFINITY)
                .map(|hit| hit.distance);
            assert_eq!(
                expected.is_some(),
                found.is_some(),
                "from {origin} along {direction}"
            );
            if let (Some(a), Some(b)) = (expected, found) {
                assert!((a - b).abs() < 1e-4, "{a} vs {b}");
                hits += 1;
            }
        }
        assert!(hits > 50, "only {hits} rays hit: the test aims poorly");
    }
}
