use glam::Vec3;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::mesh::data::Vertex;
use crate::mesh::simplify::simplify_sheets;

const LEAST_LEAVES: usize = 64;
const LARGEST_LEAF: f32 = 0.05;
const LEAST_WAYS: usize = 24;
const LEAST_FLAT: f32 = 0.85;
const MOST_GROWTH: f32 = 2.0;

pub(crate) struct Crown<'v> {
    vertices: &'v [Vertex],
    sheets: Vec<u32>,
    once: f32,
    copies: FxHashMap<Spot, Vec<u32>>,
    leaves: FxHashMap<[u32; 3], u32>,
    middles: Vec<(Vec3, f32)>,
    both_sides: Vec<bool>,
    area: f32,
}

type Spot = ([u32; 3], [u32; 2]);

fn spot(vertex: &Vertex) -> Spot {
    (
        vertex.position.map(f32::to_bits),
        vertex.uv.map(f32::to_bits),
    )
}

fn corners(vertices: &[Vertex], triangle: &[u32; 3]) -> [Vec3; 3] {
    triangle.map(|index| Vec3::from_array(vertices[index as usize].position))
}

fn area([a, b, c]: [Vec3; 3]) -> f32 {
    (b - a).cross(c - a).length() * 0.5
}

fn root(parent: &mut [u32], mut place: u32) -> u32 {
    while parent[place as usize] != place {
        parent[place as usize] = parent[parent[place as usize] as usize];
        place = parent[place as usize];
    }
    place
}

impl<'v> Crown<'v> {
    pub(crate) fn of(
        vertices: &'v [Vertex],
        indices: &[u32],
        drawn_from_behind: bool,
    ) -> Option<Self> {
        let mut places: FxHashMap<[u32; 3], u32> = FxHashMap::default();
        let mut place_of = |index: u32| {
            let next = places.len() as u32;
            let position = vertices[index as usize].position.map(f32::to_bits);
            *places.entry(position).or_insert(next)
        };
        let mut copies: FxHashMap<Spot, Vec<u32>> = FxHashMap::default();
        let mut sheets = Vec::with_capacity(indices.len() / 2);
        let mut at = Vec::with_capacity(indices.len() / 6);
        let mut seen: FxHashSet<[u32; 3]> = FxHashSet::default();
        let mut twins = Vec::new();
        for triangle in indices.as_chunks::<3>().0 {
            let own = triangle.map(&mut place_of);
            let first = triangle.map(|index| {
                let copies = copies.entry(spot(&vertices[index as usize])).or_default();
                if !copies.contains(&index) {
                    copies.push(index);
                }
                copies[0]
            });
            let mut sorted = own;
            sorted.sort_unstable();
            if seen.insert(sorted) {
                sheets.extend(first);
                at.push(own);
            } else {
                twins.push(own[0]);
            }
        }
        let (whole, once) = (indices.len() / 3, at.len());
        let mut parent: Vec<u32> = (0..places.len() as u32).collect();
        let mut edges: FxHashMap<[u32; 2], u32> = FxHashMap::default();
        for own in &at {
            for side in 0..3 {
                let (a, b) = (own[side], own[(side + 1) % 3]);
                *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
                let (a, b) = (root(&mut parent, a), root(&mut parent, b));
                parent[b as usize] = a;
            }
        }
        let mut numbers: FxHashMap<u32, u32> = FxHashMap::default();
        let mut leaves: FxHashMap<[u32; 3], u32> = FxHashMap::default();
        let mut sizes: Vec<(u32, f32, Vec3)> = Vec::new();
        let mut faces: Vec<Vec3> = Vec::new();
        for (own, triangle) in at.iter().zip(sheets.as_chunks::<3>().0) {
            let next = numbers.len() as u32;
            let leaf = *numbers.entry(root(&mut parent, own[0])).or_insert(next);
            if leaf == next {
                sizes.push((0, 0.0, Vec3::ZERO));
                faces.push(Vec3::ZERO);
            }
            let points = corners(vertices, triangle);
            let (count, size, sum) = &mut sizes[leaf as usize];
            let part = area(points);
            *count += 1;
            *size += part;
            *sum += points.iter().sum::<Vec3>() / 3.0 * part;
            let [a, b, c] = points;
            let out = (b - a).cross(c - a);
            let face = &mut faces[leaf as usize];
            *face += if face.dot(out) < 0.0 { -out } else { out };
            for point in points {
                leaves.insert(point.to_array().map(f32::to_bits), leaf);
            }
        }
        let mut open = vec![false; sizes.len()];
        for own in &at {
            let rim = (0..3).any(|side| {
                let (a, b) = (own[side], own[(side + 1) % 3]);
                edges[&[a.min(b), a.max(b)]] == 1
            });
            open[numbers[&root(&mut parent, own[0])] as usize] |= rim;
        }
        let largest = sizes.iter().map(|(count, ..)| *count).max().unwrap_or(0);
        if sizes.len() < LEAST_LEAVES
            || largest as f32 > once as f32 * LARGEST_LEAF
            || open.contains(&false)
        {
            return None;
        }
        let ways: FxHashSet<[i32; 3]> = faces
            .iter()
            .map(|face| {
                let way = (face.normalize_or_zero() * 8.0)
                    .round()
                    .as_ivec3()
                    .to_array();
                way.max(way.map(|axis| -axis))
            })
            .collect();
        if ways.len() < LEAST_WAYS {
            return None;
        }
        let whole_area: f32 = sizes.iter().map(|(_, size, _)| size).sum();
        let shown: f32 = faces.iter().map(|face| face.length() * 0.5).sum();
        if shown < whole_area * LEAST_FLAT {
            return None;
        }
        let mut both_sides = vec![false; sizes.len()];
        for place in twins {
            both_sides[numbers[&root(&mut parent, place)] as usize] = true;
        }
        let one_sided = both_sides.iter().filter(|both| !**both).count();
        if !drawn_from_behind && one_sided * 2 > both_sides.len() {
            return None;
        }
        let turn = |leaf: usize| (leaf as f64 * 0.618_033_988_749_895).fract() as f32;
        Some(Self {
            vertices,
            sheets,
            once: once as f32 / whole as f32,
            both_sides,
            copies,
            leaves,
            area: whole_area,
            middles: sizes
                .iter()
                .enumerate()
                .map(|(leaf, (_, size, sum))| (*sum / size.max(f32::MIN_POSITIVE), turn(leaf)))
                .collect(),
        })
    }

    pub(crate) fn level(&self, target: usize, max_error: f32) -> (Vec<Vertex>, Vec<u32>) {
        let target = (target as f32 * self.once) as usize;
        let flat = simplify_sheets(self.vertices, &self.sheets, target, max_error);
        let share = target as f32 / (flat.len() / 3).max(1) as f32;
        let leaf_of = |index: u32| {
            let place = self.vertices[index as usize].position.map(f32::to_bits);
            self.leaves[&place]
        };
        let kept: Vec<[u32; 3]> = flat
            .as_chunks::<3>()
            .0
            .iter()
            .copied()
            .filter(|triangle| share > 0.9 || self.middles[leaf_of(triangle[0]) as usize].1 < share)
            .collect();
        let left: f32 = kept
            .iter()
            .map(|triangle| area(corners(self.vertices, triangle)))
            .sum();
        let growth = (self.area / left.max(f32::MIN_POSITIVE))
            .sqrt()
            .clamp(1.0, MOST_GROWTH);
        let mut vertices = Vec::with_capacity(kept.len() * 4);
        let mut indices = Vec::with_capacity(kept.len() * 6);
        let mut made: FxHashMap<u32, u32> = FxHashMap::default();
        for triangle in &kept {
            let [a, b, c] = corners(self.vertices, triangle);
            let out = (b - a).cross(c - a);
            let sides: &[bool] = if self.both_sides[leaf_of(triangle[0]) as usize] {
                &[false, true]
            } else {
                &[false]
            };
            for &turned in sides {
                let faces = if turned { -out } else { out };
                let corner = |index: u32| {
                    let from = self.copy_facing(index, faces);
                    *made.entry(from).or_insert_with(|| {
                        let vertex = self.vertices[from as usize];
                        let middle = self.middles[leaf_of(from) as usize].0;
                        let place = Vec3::from_array(vertex.position);
                        vertices.push(Vertex {
                            position: (middle + (place - middle) * growth).to_array(),
                            ..vertex
                        });
                        vertices.len() as u32 - 1
                    })
                };
                let [a, b, c] = triangle.map(corner);
                indices.extend(if turned { [a, c, b] } else { [a, b, c] });
            }
        }
        (vertices, indices)
    }

    fn copy_facing(&self, index: u32, faces: Vec3) -> u32 {
        let toward = |copy: &u32| {
            let normal = Vec3::from_array(self.vertices[*copy as usize].normal);
            normal.dot(faces)
        };
        self.copies[&spot(&self.vertices[index as usize])]
            .iter()
            .copied()
            .max_by(|a, b| toward(a).total_cmp(&toward(b)))
            .unwrap_or(index)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn cards(count: usize) -> (Vec<Vertex>, Vec<u32>) {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for card in 0..count {
            let step = card as f32;
            let turn = glam::Quat::from_euler(glam::EulerRot::YXZ, step * 2.4, step * 1.1, 0.0);
            let middle = turn * Vec3::Z * 9.0 * ((step + 0.5) / count as f32).cbrt();
            for facing in [1.0, -1.0] {
                let first = vertices.len() as u32;
                for (x, y) in (0..9).map(|i| ((i % 3) as f32 * 0.5, (i / 3) as f32 * 0.5)) {
                    let bend = (x - 0.5).powi(2) * 0.2;
                    vertices.push(Vertex {
                        position: (middle + turn * Vec3::new(x - 0.5, y - 0.5, bend)).to_array(),
                        normal: (turn * Vec3::Z * facing).to_array(),
                        uv: [x, y],
                        ..Vertex::PLAIN
                    });
                }
                for corner in [0, 1, 3, 4] {
                    let [a, b, c, d] = [0, 1, 4, 3].map(|step| first + corner + step);
                    indices.extend(if facing > 0.0 {
                        [a, b, c, a, c, d]
                    } else {
                        [a, c, b, a, d, c]
                    });
                }
            }
        }
        (vertices, indices)
    }

    fn surface(vertices: &[Vertex], indices: &[u32]) -> f32 {
        let triangles = indices.as_chunks::<3>().0.iter();
        triangles.map(|t| area(corners(vertices, t))).sum()
    }

    #[test]
    fn crown_level_covers_as_much_with_fewer_triangles() {
        let (vertices, indices) = cards(400);
        let whole = surface(&vertices, &indices);
        let crown = Crown::of(&vertices, &indices, false).expect("a crown");
        for share in [0.5, 0.25, 0.12] {
            let target = (indices.len() as f32 / 3.0 * share) as usize;
            let (own, level) = crown.level(target, 0.05);
            let count = level.len() / 3;
            assert!(count as f32 <= target as f32 * 1.15, "{count} of {target}");
            let covered = surface(&own, &level) / whole;
            assert!((covered - 1.0).abs() < 0.04, "{share}: {covered}");
            for triangle in level.as_chunks::<3>().0 {
                let [a, b, c] = corners(&own, triangle);
                let out = (b - a).cross(c - a);
                for index in triangle {
                    let normal = Vec3::from_array(own[*index as usize].normal);
                    assert!(normal.dot(out) > 0.0);
                }
            }
        }
    }

    #[test]
    fn crown_lod_flattens_leaves_before_pruning() {
        let (vertices, indices) = cards(400);
        let crown = Crown::of(&vertices, &indices, false).expect("a crown");
        let (own, level) = crown.level(400 * 4, 0.1);
        assert_eq!(level.len() / 3, 400 * 4);
        let places: FxHashSet<[u32; 3]> = vertices
            .iter()
            .map(|vertex| vertex.position.map(f32::to_bits))
            .collect();
        let stayed = |vertex: &Vertex| {
            let place = Vec3::from_array(vertex.position);
            places
                .iter()
                .any(|at| Vec3::from_array(at.map(f32::from_bits)).distance(place) < 0.02)
        };
        assert!(own.iter().all(stayed));
    }

    #[test]
    fn crown_lod_preserves_mixed_sidedness() {
        let (vertices, mut indices) = cards(400);
        indices.truncate(indices.len() - 24);
        let crown = Crown::of(&vertices, &indices, false).expect("a crown");
        let (own, level) = crown.level(indices.len() / 6, 0.1);
        let covered = surface(&own, &level) / surface(&vertices, &indices);
        assert!((covered - 1.0).abs() < 0.04, "{covered}");
    }

    #[test]
    fn crown_detection_excludes_solids() {
        let (cube, faces) = crate::mesh::cuboid(Vec3::ONE);
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for at in 0..200 {
            let first = vertices.len() as u32;
            vertices.extend(cube.iter().map(|vertex| Vertex {
                position:
                    (Vec3::from_array(vertex.position) + Vec3::X * at as f32 * 2.0).to_array(),
                ..*vertex
            }));
            indices.extend(faces.iter().map(|index| first + index));
        }
        assert!(Crown::of(&vertices, &indices, true).is_none());
    }

    pub(crate) fn studs(count: usize, height: f32) -> (Vec<Vertex>, Vec<u32>) {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for stud in 0..count {
            let up = 1.0 - 2.0 * (stud as f32 + 0.5) / count as f32;
            let around = stud as f32 * 2.399_963;
            let out =
                Vec3::new(around.cos(), 0.0, around.sin()) * (1.0 - up * up).sqrt() + Vec3::Y * up;
            let turn = glam::Quat::from_rotation_arc(Vec3::Z, out);
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let foot = corners.map(|(x, y)| Vec3::new(x * 0.66, y * 0.66, 0.0));
            let top = corners.map(|(x, y)| Vec3::new(x * 0.42, y * 0.42, height));
            let first = vertices.len() as u32;
            vertices.extend(foot.iter().chain(&top).map(|corner| Vertex {
                position: (out * 50.0 + turn * *corner).to_array(),
                normal: out.to_array(),
                ..Vertex::PLAIN
            }));
            let sides = (0..4).flat_map(|side| {
                let next = (side + 1) % 4;
                [side, next, next + 4, side, next + 4, side + 4]
            });
            indices.extend(
                [4, 5, 6, 4, 6, 7]
                    .into_iter()
                    .chain(sides)
                    .map(|i| first + i),
            );
        }
        (vertices, indices)
    }

    #[test]
    fn crown_detection_excludes_studs() {
        let (vertices, indices) = studs(400, 0.44);
        assert!(Crown::of(&vertices, &indices, true).is_none(), "boxes");
        let (vertices, indices) = studs(400, 0.05);
        assert!(Crown::of(&vertices, &indices, true).is_some(), "flat ones");
        assert!(Crown::of(&vertices, &indices, false).is_none(), "one-sided");
    }
}
