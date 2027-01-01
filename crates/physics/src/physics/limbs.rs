use std::collections::HashMap;
use std::sync::{Arc, Weak};

use rapier3d::parry::transformation::try_convex_hull;
use rapier3d::prelude::*;

const LEEWAY: f32 = 0.01;
const FEW: usize = 64;
const ROUNDS: usize = 12;

#[derive(Default)]
pub(super) struct LimbShapes(HashMap<usize, (Weak<dyn Shape>, SharedShape)>);

impl LimbShapes {
    pub(super) fn felt(&mut self, shape: SharedShape) -> SharedShape {
        let few = match (shape.as_trimesh(), shape.as_convex_polyhedron()) {
            (Some(mesh), _) => mesh.vertices().len() <= FEW,
            (_, Some(hull)) => hull.points().len() <= FEW,
            _ => true,
        };
        if few {
            return shape;
        }
        let key = Arc::as_ptr(&shape.0).cast::<()>() as usize;
        if let Some((from, felt)) = self.0.get(&key)
            && from.strong_count() > 0
        {
            return felt.clone();
        }
        self.0.retain(|_, (from, _)| from.strong_count() > 0);
        let felt = coarse_hull(&shape).unwrap_or_else(|| shape.clone());
        self.0.insert(key, (Arc::downgrade(&shape.0), felt.clone()));
        felt
    }
}

struct Plane {
    normal: Vector<f32>,
    offset: f32,
}

impl Plane {
    fn beyond(&self, point: &Point<f32>) -> f32 {
        self.normal.dot(&point.coords) - self.offset
    }
}

fn planes(points: &[Point<f32>], triangles: &[[u32; 3]]) -> Vec<Plane> {
    triangles
        .iter()
        .filter_map(|triangle| {
            let [a, b, c] = triangle.map(|index| points[index as usize]);
            let normal = (b - a).cross(&(c - a)).try_normalize(1.0e-12)?;
            Some(Plane {
                offset: normal.dot(&a.coords),
                normal,
            })
        })
        .collect()
}

fn coarse_hull(shape: &SharedShape) -> Option<SharedShape> {
    let mesh = shape.as_trimesh();
    let points = match mesh {
        Some(mesh) => mesh.vertices(),
        None => shape.as_convex_polyhedron()?.points(),
    };
    let leeway = shape.compute_local_aabb().half_extents().norm() * LEEWAY;
    let farthest = |along: &Vector<f32>| {
        let reach = |index: &usize| points[*index].coords.dot(along);
        (0..points.len()).max_by(|a, b| reach(a).total_cmp(&reach(b)))
    };
    let mut chosen: Vec<usize> = Vec::new();
    for x in [-1.0, 0.0, 1.0] {
        for y in [-1.0, 0.0, 1.0] {
            for z in [-1.0, 0.0, 1.0] {
                chosen.extend(farthest(&vector![x, y, z]));
            }
        }
    }
    let mut done = false;
    let mut sides = Vec::new();
    for _ in 0..ROUNDS {
        chosen.sort_unstable();
        chosen.dedup();
        let kept: Vec<Point<f32>> = chosen.iter().map(|index| points[*index]).collect();
        let (corners, triangles) = try_convex_hull(&kept).ok()?;
        sides = planes(&corners, &triangles);
        let before = chosen.len();
        for side in &sides {
            chosen.extend(
                farthest(&side.normal).filter(|index| side.beyond(&points[*index]) > leeway),
            );
        }
        done = chosen.len() == before;
        if done {
            break;
        }
    }
    if !done {
        return None;
    }
    let hollow = |mesh: &TriMesh| {
        mesh.triangles().any(|triangle| {
            let middle = triangle.center();
            sides.iter().all(|side| side.beyond(&middle) < -leeway)
        })
    };
    if mesh.is_some_and(hollow) {
        return None;
    }
    let kept: Vec<Point<f32>> = chosen.iter().map(|index| points[*index]).collect();
    SharedShape::convex_hull(&kept)
}

#[cfg(test)]
mod tests {
    use rapier3d::parry::query::intersection_test;

    use super::*;

    fn limb(size: Vector<f32>, round: f32) -> SharedShape {
        let core = size * 0.5 - Vector::repeat(round);
        let (mut vertices, indices) = Ball::new(1.0).to_trimesh(32, 16);
        for vertex in &mut vertices {
            let side = vertex
                .coords
                .map(|axis| if axis < 0.0 { -1.0 } else { 1.0 });
            *vertex = Point::from(vertex.coords * round + core.component_mul(&side));
        }
        SharedShape::trimesh(vertices, indices).unwrap()
    }

    #[test]
    fn limb_collider_approximates_surface_with_reduced_hull() {
        let size = vector![0.28, 0.56, 0.28];
        let surface = limb(size, 0.06);
        assert!(surface.as_trimesh().unwrap().vertices().len() > 400);
        let felt = LimbShapes::default().felt(surface.clone());
        let hull = felt.as_convex_polyhedron().expect("a hull");
        assert!(hull.points().len() < 130, "{}", hull.points().len());
        let floor = SharedShape::trimesh(
            vec![
                point![-2.0, 0.0, -2.0],
                point![2.0, 0.0, -2.0],
                point![0.0, 0.0, 3.0],
            ],
            vec![[0, 1, 2]],
        )
        .unwrap();
        for step in 0..200 {
            let turn = step as f32 * 0.37;
            let pose = Rotation::from_euler_angles(turn, turn * 1.7, turn * 0.6);
            let vertices = surface.as_trimesh().unwrap().vertices().iter();
            let lowest = vertices.map(|vertex| (pose * vertex).y);
            let lowest = lowest.fold(f32::MAX, f32::min);
            let lands = |above: f32| {
                let place = Isometry::from_parts(point![0.0, above - lowest, 0.0].into(), pose);
                intersection_test(&Isometry::identity(), &*floor, &place, &*felt).unwrap()
            };
            assert!(lands(-0.005), "step {step}");
            assert!(!lands(0.001), "step {step}");
        }
    }

    #[test]
    fn hollow_part_uses_surface_collider() {
        let (vertices, indices) = {
            let (around, across) = (32u32, 12u32);
            let vertices: Vec<Point<f32>> = (0..around * across)
                .map(|index| {
                    let turn = (index / across) as f32 / around as f32 * std::f32::consts::TAU;
                    let bend = (index % across) as f32 / across as f32 * std::f32::consts::TAU;
                    let out = 0.4 + 0.1 * bend.cos();
                    point![out * turn.cos(), 0.1 * bend.sin(), out * turn.sin()]
                })
                .collect();
            let at = |a: u32, b: u32| (a % around) * across + b % across;
            let indices: Vec<[u32; 3]> = (0..around * across)
                .flat_map(|index| {
                    let (a, b) = (index / across, index % across);
                    let corner = [at(a, b), at(a, b + 1), at(a + 1, b + 1), at(a + 1, b)];
                    [
                        [corner[0], corner[1], corner[2]],
                        [corner[0], corner[2], corner[3]],
                    ]
                })
                .collect();
            (vertices, indices)
        };
        let hoop = SharedShape::trimesh(vertices, indices).unwrap();
        let felt = LimbShapes::default().felt(hoop);
        let ball = Ball::new(0.1);
        let touches = |x: f32| {
            let place = Isometry::translation(x, 0.0, 0.0);
            intersection_test(&Isometry::identity(), &*felt, &place, &ball).unwrap()
        };
        assert!(!touches(0.0), "through the hoop");
        assert!(touches(0.4));
    }

    #[test]
    fn part_instances_share_collision_shape() {
        let mut shapes = LimbShapes::default();
        let surface = limb(vector![0.3, 0.6, 0.3], 0.05);
        let (a, b) = (shapes.felt(surface.clone()), shapes.felt(surface.clone()));
        assert!(Arc::ptr_eq(&a.0, &b.0));
        drop(surface);
        shapes.felt(limb(vector![0.3, 0.7, 0.3], 0.05));
        assert_eq!(shapes.0.len(), 1, "the departed one is forgotten");
    }
}
