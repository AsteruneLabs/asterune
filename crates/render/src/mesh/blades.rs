use glam::Vec3;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::mesh::data::Vertex;

const LEAST_BLADES: usize = 8;
const LEAST_SLENDER: f32 = 5.0;
const LEAST_WAYS: usize = 6;

struct Blade {
    middle: Vec3,
    side: Vec3,
    turn: f32,
    area: f32,
}

pub(crate) struct Blades<'v> {
    vertices: &'v [Vertex],
    indices: &'v [u32],
    owners: Vec<u32>,
    blades: Vec<Blade>,
    width: f32,
}

fn root(parent: &mut [u32], mut place: u32) -> u32 {
    while parent[place as usize] != place {
        parent[place as usize] = parent[parent[place as usize] as usize];
        place = parent[place as usize];
    }
    place
}

fn furthest(points: &[Vec3], from: Vec3) -> Vec3 {
    points.iter().copied().fold(from, |best, point| {
        if point.distance_squared(from) > best.distance_squared(from) {
            point
        } else {
            best
        }
    })
}

fn blade(triangles: &[[Vec3; 3]], turn: f32) -> Option<(Blade, Vec3, f32)> {
    let place = |point: Vec3| point.to_array().map(f32::to_bits);
    let mut edges: FxHashMap<[[u32; 3]; 2], u32> = FxHashMap::default();
    let (mut area, mut middle, mut face) = (0.0, Vec3::ZERO, Vec3::ZERO);
    for corners in triangles {
        for side in 0..3 {
            let (a, b) = (place(corners[side]), place(corners[(side + 1) % 3]));
            *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
        }
        let [a, b, c] = *corners;
        let out = (b - a).cross(c - a) * 0.5;
        area += out.length();
        middle += (a + b + c) / 3.0 * out.length();
        face += if face.dot(out) < 0.0 { -out } else { out };
    }
    if area <= 0.0 || !edges.values().any(|&uses| uses == 1) {
        return None;
    }
    let points = triangles.as_flattened();
    let end = furthest(points, points[0]);
    let along = furthest(points, end) - end;
    let side = along.cross(face).normalize_or_zero();
    let (low, high) = points
        .iter()
        .map(|point| point.dot(side))
        .fold((f32::MAX, f32::MIN), |(low, high), at| {
            (low.min(at), high.max(at))
        });
    if side == Vec3::ZERO || (high - low) * LEAST_SLENDER > along.length() {
        return None;
    }
    Some((
        Blade {
            middle: middle / area,
            side,
            turn,
            area,
        },
        face.normalize_or_zero(),
        high - low,
    ))
}

impl<'v> Blades<'v> {
    pub(crate) fn of(vertices: &'v [Vertex], indices: &'v [u32]) -> Option<Self> {
        let mut places: FxHashMap<[u32; 3], u32> = FxHashMap::default();
        let corners: Vec<[u32; 3]> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                triangle.map(|index| {
                    let next = places.len() as u32;
                    let position = vertices[index as usize].position.map(f32::to_bits);
                    *places.entry(position).or_insert(next)
                })
            })
            .collect();
        let mut parent: Vec<u32> = (0..places.len() as u32).collect();
        for &[a, b, c] in &corners {
            for other in [b, c] {
                let (a, b) = (root(&mut parent, a), root(&mut parent, other));
                parent[b as usize] = a;
            }
        }
        let mut numbers: FxHashMap<u32, u32> = FxHashMap::default();
        let owners: Vec<u32> = corners
            .iter()
            .map(|own| {
                let next = numbers.len() as u32;
                *numbers.entry(root(&mut parent, own[0])).or_insert(next)
            })
            .collect();
        if numbers.len() < LEAST_BLADES {
            return None;
        }
        let mut seen: FxHashSet<[u32; 3]> = FxHashSet::default();
        let mut strips: Vec<Vec<[Vec3; 3]>> = vec![Vec::new(); numbers.len()];
        for ((own, triangle), &owner) in corners.iter().zip(indices.as_chunks::<3>().0).zip(&owners)
        {
            let mut sorted = *own;
            sorted.sort_unstable();
            if seen.insert(sorted) {
                strips[owner as usize].push(
                    triangle.map(|index| Vec3::from_array(vertices[index as usize].position)),
                );
            }
        }
        let mut ways: FxHashSet<[i32; 3]> = FxHashSet::default();
        let mut blades = Vec::with_capacity(strips.len());
        let mut width = 0.0;
        for (index, strip) in strips.iter().enumerate() {
            let turn = (index as f64 * 0.618_033_988_749_895).fract() as f32;
            let (blade, face, across) = blade(strip, turn)?;
            width += across / strips.len() as f32;
            let way = (face * 8.0).round().as_ivec3().to_array();
            ways.insert(way.max(way.map(|axis| -axis)));
            blades.push(blade);
        }
        (ways.len() >= LEAST_WAYS).then_some(Self {
            vertices,
            indices,
            owners,
            blades,
            width,
        })
    }

    pub(crate) fn width(&self) -> f32 {
        self.width
    }

    pub(crate) fn level(&self, share: f32) -> Option<(Vec<Vertex>, Vec<u32>)> {
        let area = |least: f32| -> f32 {
            let kept = self.blades.iter().filter(|blade| blade.turn < least);
            kept.map(|blade| blade.area).sum()
        };
        let kept = self.blades.iter().filter(|b| b.turn < share).count();
        if kept == 0 || kept == self.blades.len() {
            return None;
        }
        let growth = area(1.0) / area(share);
        let mut vertices = Vec::new();
        let mut made: FxHashMap<u32, u32> = FxHashMap::default();
        let mut indices = Vec::new();
        for (triangle, &owner) in self.indices.as_chunks::<3>().0.iter().zip(&self.owners) {
            let blade = &self.blades[owner as usize];
            if blade.turn >= share {
                continue;
            }
            indices.extend(triangle.map(|index| {
                *made.entry(index).or_insert_with(|| {
                    let vertex = self.vertices[index as usize];
                    let place = Vec3::from_array(vertex.position);
                    let across = (place - blade.middle).dot(blade.side);
                    vertices.push(Vertex {
                        position: (place + blade.side * across * (growth - 1.0)).to_array(),
                        ..vertex
                    });
                    vertices.len() as u32 - 1
                })
            }));
        }
        Some((vertices, indices))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn tuft(count: usize) -> (Vec<Vertex>, Vec<u32>) {
        strips(count, |blade| {
            glam::Quat::from_rotation_y(blade as f32 * 2.4)
        })
    }

    fn strips(count: usize, turn: impl Fn(usize) -> glam::Quat) -> (Vec<Vertex>, Vec<u32>) {
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for blade in 0..count {
            let turn = turn(blade);
            let base = Vec3::new(blade as f32 * 0.03, 0.0, 0.0);
            for facing in [1.0, -1.0] {
                let first = vertices.len() as u32;
                for step in 0..4 {
                    let part = step as f32 / 3.0;
                    for hand in [-0.005, 0.005] {
                        let place = Vec3::new(hand, part * 0.5, part * part * 0.1);
                        vertices.push(Vertex {
                            position: (base + turn * place).to_array(),
                            normal: (turn * Vec3::Z * facing).to_array(),
                            uv: [hand, part],
                            ..Vertex::PLAIN
                        });
                    }
                }
                for step in 0..3 {
                    let [a, b, c, d] = [0, 1, 3, 2].map(|corner| first + step * 2 + corner);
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
        triangles
            .map(|t| {
                let [a, b, c] = t.map(|i| Vec3::from_array(vertices[i as usize].position));
                (b - a).cross(c - a).length() * 0.5
            })
            .sum()
    }

    #[test]
    fn blade_level_covers_as_much_with_fewer_blades() {
        let (vertices, indices) = tuft(32);
        let whole = surface(&vertices, &indices);
        let grass = Blades::of(&vertices, &indices).expect("grass");
        for (share, blades) in [(0.5, 16), (0.25, 8), (0.125, 4)] {
            let (own, level) = grass.level(share).expect("a level");
            let kept = level.len() / 3 / 12;
            assert!(kept.abs_diff(blades) <= 1, "{share}: {kept} blades");
            let covered = surface(&own, &level) / whole;
            assert!((covered - 1.0).abs() < 0.03, "{share}: {covered}");
        }
    }

    #[test]
    fn blade_widens_without_lengthening() {
        let (vertices, indices) = tuft(32);
        let grass = Blades::of(&vertices, &indices).expect("grass");
        let (own, _) = grass.level(0.25).expect("a level");
        let mut steps: FxHashMap<[u32; 4], Vec<Vec3>> = FxHashMap::default();
        for vertex in &own {
            let [x, y, z] = vertex.normal.map(f32::to_bits);
            let step = steps.entry([x, y, z, vertex.uv[1].to_bits()]).or_default();
            step.push(Vec3::from_array(vertex.position));
        }
        for ([.., part], hands) in steps {
            let [a, b] = hands[..] else {
                panic!("{} hands", hands.len());
            };
            assert!((a.distance(b) - 0.04).abs() < 0.006, "{}", a.distance(b));
            let height = f32::from_bits(part) * 0.5;
            assert!((a.y - height).abs() < 1e-3, "{} for {height}", a.y);
        }
    }

    #[test]
    fn grass_detection_excludes_pickets_and_rods() {
        let (vertices, indices) = strips(32, |_| glam::Quat::IDENTITY);
        assert!(Blades::of(&vertices, &indices).is_none(), "pickets");

        let (rod, faces) = crate::mesh::cuboid(Vec3::new(0.01, 0.5, 0.01));
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for at in 0..32 {
            let turn = glam::Quat::from_euler(glam::EulerRot::YXZ, at as f32 * 2.4, 0.4, 0.0);
            let first = vertices.len() as u32;
            vertices.extend(rod.iter().map(|vertex| Vertex {
                position:
                    (turn * Vec3::from_array(vertex.position) + Vec3::X * at as f32).to_array(),
                ..*vertex
            }));
            indices.extend(faces.iter().map(|index| first + index));
        }
        assert!(Blades::of(&vertices, &indices).is_none(), "rods");
    }
}
