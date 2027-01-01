use glam::{Mat3, Quat, Vec3};
use parry3d::bounding_volume::Aabb as ParryAabb;
use parry3d::math::Isometry;
use parry3d::shape::TriMesh;

pub(super) struct BoxFrame {
    into_box: Mat3,
    center: Vec3,
    half: Vec3,
    to_world: Quat,
    into_mesh: Quat,
}

impl BoxFrame {
    pub(super) fn new(mesh: &Isometry<f32>, center: Vec3, half: Vec3, rotation: Quat) -> Self {
        let mesh_rotation = mesh.rotation;
        let mesh_rotation = Quat::from_xyzw(
            mesh_rotation.i,
            mesh_rotation.j,
            mesh_rotation.k,
            mesh_rotation.w,
        )
        .normalize();
        let mesh_position = Vec3::new(mesh.translation.x, mesh.translation.y, mesh.translation.z);
        let rotation = super::unit_rotation(rotation);
        let into_mesh = mesh_rotation.inverse();
        Self {
            into_box: Mat3::from_quat((into_mesh * rotation).inverse()),
            center: into_mesh * (center - mesh_position),
            half,
            to_world: rotation,
            into_mesh,
        }
    }

    pub(super) fn deepest_push(&self, mesh: &TriMesh) -> Option<Vec3> {
        let mut deepest = Vec3::ZERO;
        self.best_first(
            mesh,
            |shadows| {
                let mut most = f32::INFINITY;
                for (radius, low, high) in shadows {
                    if high <= -radius || low >= radius {
                        return None;
                    }
                    most = most.min((high + radius).min(radius - low));
                }
                Some(-most)
            },
            |triangle, cost| {
                let (depth, push) = penetration(&triangle, self.half, -cost)?;
                deepest = push;
                Some(-depth)
            },
        )?;
        Some(self.to_world * deepest)
    }

    pub(super) fn first_hit(&self, mesh: &TriMesh, translation: Vec3) -> Option<f32> {
        let moved = self.into_box * (self.into_mesh * translation);
        self.best_first(
            mesh,
            |shadows| {
                let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
                for ((radius, low, high), speed) in shadows.into_iter().zip(moved.to_array()) {
                    if speed.abs() <= 1.0e-12 {
                        if high <= -radius || low >= radius {
                            return None;
                        }
                        continue;
                    }
                    let (a, b) = ((low - radius) / speed, (high + radius) / speed);
                    enter = enter.max(a.min(b));
                    exit = exit.min(a.max(b));
                }
                (enter < exit && enter <= 1.0 && exit > 0.0).then(|| enter.max(0.0))
            },
            |triangle, cost| sweep(&triangle, self.half, moved, cost),
        )
    }

    pub(super) fn meets(&self, mesh: &TriMesh) -> bool {
        let meets = |(radius, low, high): (f32, f32, f32)| high >= -radius && low <= radius;
        self.best_first(
            mesh,
            |shadows| shadows.into_iter().all(meets).then_some(0.0),
            |triangle, _| {
                each_axis(&triangle, |axis| meets(shadows(&triangle, self.half, axis)))
                    .then_some(f32::NEG_INFINITY)
            },
        )
        .is_some()
    }

    fn best_first(
        &self,
        mesh: &TriMesh,
        bound: impl Fn([(f32, f32, f32); 3]) -> Option<f32>,
        mut leaf: impl FnMut([Vec3; 3], f32) -> Option<f32>,
    ) -> Option<f32> {
        let tree = mesh.qbvh();
        let (nodes, proxies) = (tree.raw_nodes(), tree.raw_proxies());
        let mut best: Option<f32> = None;
        let mut queue = std::collections::BinaryHeap::from([Queued {
            cost: f32::NEG_INFINITY,
            node: 0,
        }]);
        while let Some(Queued { cost, node }) = queue.pop() {
            if best.is_some_and(|best| cost >= best) {
                break;
            }
            let Some(node) = nodes.get(node as usize) else {
                continue;
            };
            for lane in 0..node.children.len() {
                let aabb = node.simd_aabb.extract(lane);
                if aabb.mins.x > aabb.maxs.x {
                    continue;
                }
                let Some(cost) = bound(self.shadows_of(&aabb)) else {
                    continue;
                };
                let to_beat = best.unwrap_or(f32::INFINITY);
                if cost >= to_beat {
                    continue;
                }
                let child = node.children[lane];
                if !node.is_leaf() {
                    queue.push(Queued { cost, node: child });
                } else if let Some(proxy) = proxies.get(child as usize) {
                    let triangle = mesh.triangle(proxy.data);
                    let triangle = [triangle.a, triangle.b, triangle.c].map(|point| {
                        self.into_box * (Vec3::new(point.x, point.y, point.z) - self.center)
                    });
                    if let Some(found) = leaf(triangle, to_beat)
                        && found < to_beat
                    {
                        best = Some(found);
                    }
                }
            }
        }
        best
    }

    fn shadows_of(&self, aabb: &ParryAabb) -> [(f32, f32, f32); 3] {
        let center = Vec3::new(
            aabb.mins.x + aabb.maxs.x,
            aabb.mins.y + aabb.maxs.y,
            aabb.mins.z + aabb.maxs.z,
        ) * 0.5;
        let extent = Vec3::new(
            aabb.maxs.x - aabb.mins.x,
            aabb.maxs.y - aabb.mins.y,
            aabb.maxs.z - aabb.mins.z,
        ) * 0.5;
        let middle = self.into_box * (center - self.center);
        let half = self.half.to_array();
        std::array::from_fn(|axis| {
            // A little slack: rounding must not rule out a triangle inside.
            let reach = self.into_box.row(axis).abs().dot(extent) + 1.0e-5;
            (half[axis], middle[axis] - reach, middle[axis] + reach)
        })
    }
}

struct Queued {
    cost: f32,
    node: u32,
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Queued {}

impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Queued {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.cost.total_cmp(&self.cost)
    }
}

fn each_axis(triangle: &[Vec3; 3], mut visit: impl FnMut(Vec3) -> bool) -> bool {
    if ![Vec3::X, Vec3::Y, Vec3::Z].into_iter().all(&mut visit) {
        return false;
    }
    let mut unless_vanished = |axis: Vec3, scale: f32| {
        let length = axis.length_squared();
        !(length > scale * 1.0e-12 && length.is_finite()) || visit(axis)
    };
    let [a, b, c] = *triangle;
    let edges = [b - a, c - b, a - c];
    unless_vanished(
        edges[0].cross(edges[1]),
        edges[0].length_squared() * edges[1].length_squared(),
    ) && edges.into_iter().all(|edge| {
        let scale = edge.length_squared();
        unless_vanished(Vec3::new(0.0, edge.z, -edge.y), scale)
            && unless_vanished(Vec3::new(-edge.z, 0.0, edge.x), scale)
            && unless_vanished(Vec3::new(edge.y, -edge.x, 0.0), scale)
    })
}

fn shadows(triangle: &[Vec3; 3], half: Vec3, axis: Vec3) -> (f32, f32, f32) {
    let [a, b, c] = triangle.map(|point| point.dot(axis));
    (half.dot(axis.abs()), a.min(b).min(c), a.max(b).max(c))
}

fn penetration(triangle: &[Vec3; 3], half: Vec3, deeper_than: f32) -> Option<(f32, Vec3)> {
    let mut least = (f32::INFINITY, Vec3::ZERO);
    each_axis(triangle, |axis| {
        let (radius, low, high) = shadows(triangle, half, axis);
        let (up, down) = (high + radius, radius - low);
        if up <= 0.0 || down <= 0.0 {
            return false;
        }
        let unit = axis.length_squared().sqrt().recip();
        let depth = up.min(down) * unit;
        if depth <= deeper_than {
            return false;
        }
        if depth < least.0 {
            least = (depth, axis * unit * if up < down { depth } else { -depth });
        }
        true
    })
    .then_some(least)
}

fn sweep(triangle: &[Vec3; 3], half: Vec3, moved: Vec3, before: f32) -> Option<f32> {
    let moved_squared = moved.length_squared();
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    each_axis(triangle, |axis| {
        let (radius, low, high) = shadows(triangle, half, axis);
        let speed = moved.dot(axis);
        if speed * speed <= 1.0e-20 * axis.length_squared() * moved_squared {
            return high > -radius && low < radius;
        }
        let (a, b) = ((low - radius) / speed, (high + radius) / speed);
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
        enter < exit && enter <= 1.0 && exit > 0.0 && enter.max(0.0) < before
    })
    .then(|| enter.max(0.0))
}

#[cfg(test)]
mod tests {
    use parry3d::math::{Point, Vector};
    use parry3d::query::{ShapeCastOptions, cast_shapes, contact, intersection_test};
    use parry3d::shape::Cuboid;
    use parry3d::shape::SharedShape;

    use super::*;
    use crate::world::collision::primitive_isometry;

    struct Lcg(u64);

    impl Lcg {
        fn unit(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn between(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        fn vector(&mut self, reach: f32) -> Vec3 {
            Vec3::new(
                self.between(-reach, reach),
                self.between(-reach, reach),
                self.between(-reach, reach),
            )
        }

        fn rotation(&mut self) -> Quat {
            Quat::from_euler(
                glam::EulerRot::YXZ,
                self.between(-3.1, 3.1),
                self.between(-1.5, 1.5),
                self.between(-3.1, 3.1),
            )
        }
    }

    fn bumpy_mesh(random: &mut Lcg) -> SharedShape {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let n = 12;
        for z in 0..=n {
            for x in 0..=n {
                let height = random.between(-0.3, 0.3);
                vertices.push(Point::new(
                    x as f32 * 0.5 - 3.0,
                    height,
                    z as f32 * 0.5 - 3.0,
                ));
            }
        }
        for z in 0..n {
            for x in 0..n {
                let i = z * (n + 1) + x;
                indices.push([i, i + n + 1, i + 1]);
                indices.push([i + 1, i + n + 1, i + n + 2]);
            }
        }
        SharedShape::trimesh(vertices, indices).unwrap()
    }

    #[test]
    fn matches_parry_on_random_boxes() {
        let mut random = Lcg(7);
        let (mut pushes, mut agreeing, mut hits) = (0, 0, 0);
        for _ in 0..40 {
            let mesh = bumpy_mesh(&mut random);
            let mesh_transform = primitive_isometry(random.vector(2.0), random.rotation());
            for _ in 0..50 {
                let half = Vec3::new(
                    random.between(0.05, 1.5),
                    random.between(0.05, 2.5),
                    random.between(0.05, 1.0),
                );
                let center = mesh_transform.translation.vector;
                let center = Vec3::new(center.x, center.y, center.z) + random.vector(3.0);
                let rotation = random.rotation();
                let frame = BoxFrame::new(&mesh_transform, center, half, rotation);
                let cuboid = Cuboid::new(Vector::new(half.x, half.y, half.z));
                let box_transform = primitive_isometry(center, rotation);

                let expected =
                    contact(&box_transform, &cuboid, &mesh_transform, mesh.as_ref(), 0.0)
                        .unwrap()
                        .filter(|hit| hit.dist < -1.0e-4);
                let actual = frame.deepest_push(mesh.as_trimesh().unwrap());
                match (expected, actual) {
                    (Some(hit), Some(push)) => {
                        pushes += 1;
                        let (depth, expected) = (push.length(), -hit.dist);
                        assert!(
                            depth >= expected - 1.0e-4 && depth <= expected * 1.03 + 1.0e-3,
                            "depth {depth} against parry's {expected}"
                        );
                        let normal = Vec3::new(hit.normal1.x, hit.normal1.y, hit.normal1.z);
                        if push.normalize().dot(-normal) > 0.999 {
                            agreeing += 1;
                        }
                    }
                    (None, None) => {}
                    (Some(hit), None) => panic!("parry found {} deep, the box test none", hit.dist),
                    (None, Some(push)) => assert!(push.length() < 1.0e-3, "a push of {push:?}"),
                }

                let expected =
                    intersection_test(&box_transform, &cuboid, &mesh_transform, mesh.as_ref())
                        .unwrap();
                if frame.meets(mesh.as_trimesh().unwrap()) != expected {
                    let gap = contact(&box_transform, &cuboid, &mesh_transform, mesh.as_ref(), 0.1)
                        .unwrap()
                        .map_or(f32::INFINITY, |hit| hit.dist);
                    assert!(gap.abs() < 1.0e-3, "parry says {expected}, {gap} apart");
                }

                let translation = random.vector(3.0);
                let expected = cast_shapes(
                    &box_transform,
                    &Vector::new(translation.x, translation.y, translation.z),
                    &cuboid,
                    &mesh_transform,
                    &Vector::zeros(),
                    mesh.as_ref(),
                    ShapeCastOptions {
                        max_time_of_impact: 1.0,
                        target_distance: 0.0,
                        stop_at_penetration: true,
                        compute_impact_geometry_on_penetration: false,
                    },
                )
                .unwrap()
                .map(|hit| hit.time_of_impact);
                let actual = frame.first_hit(mesh.as_trimesh().unwrap(), translation);
                match (expected, actual) {
                    (Some(expected), Some(actual)) => {
                        hits += 1;
                        let gap = |time: f32| {
                            let at = primitive_isometry(center + translation * time, rotation);
                            contact(&at, &cuboid, &mesh_transform, mesh.as_ref(), 0.1)
                                .unwrap()
                                .map_or(f32::INFINITY, |hit| hit.dist)
                        };
                        if actual > 0.0 {
                            assert!(
                                gap(actual).abs() < 1.0e-4,
                                "{} apart at {actual} (parry: {expected})",
                                gap(actual)
                            );
                            assert!((expected - actual).abs() * translation.length() < 0.01);
                        } else {
                            assert!(
                                expected * translation.length() < 1.0e-3,
                                "parry: {expected}"
                            );
                        }
                    }
                    (None, None) => {}
                    (expected, actual) => {
                        let time = expected.or(actual).unwrap();
                        let at = primitive_isometry(center + translation * time, rotation);
                        let gap = contact(&at, &cuboid, &mesh_transform, mesh.as_ref(), 0.1)
                            .unwrap()
                            .map_or(f32::INFINITY, |hit| hit.dist);
                        assert!(
                            gap.abs() < 2.0e-3,
                            "parry {expected:?}, box test {actual:?}, {gap} apart there"
                        );
                    }
                }
            }
        }
        assert!(pushes > 100 && hits > 300, "{pushes} pushes, {hits} hits");
        assert!(
            agreeing * 20 >= pushes * 19,
            "{agreeing} of {pushes} pushes along parry's normal"
        );
    }

    #[test]
    fn depth_is_least_overlap() {
        let mut random = Lcg(99);
        let mut checked = 0;
        for _ in 0..200 {
            let half = Vec3::new(
                random.between(0.1, 1.0),
                random.between(0.1, 2.0),
                random.between(0.1, 1.0),
            );
            let triangle = [random.vector(1.0), random.vector(1.0), random.vector(1.0)];
            let Some((depth, _)) = penetration(&triangle, half, 0.0) else {
                continue;
            };
            checked += 1;
            for _ in 0..5000 {
                let axis = random.vector(1.0).normalize_or_zero();
                if axis == Vec3::ZERO {
                    continue;
                }
                let (radius, low, high) = shadows(&triangle, half, axis);
                let overlap = (high + radius).min(radius - low);
                assert!(
                    depth <= overlap + 1.0e-5,
                    "{depth} deep, {overlap} along {axis}"
                );
            }
        }
        assert!(checked > 50);
    }

    #[test]
    fn box_touching_mesh_reports_no_hit() {
        let flat = SharedShape::trimesh(
            vec![
                Point::new(-5.0, 0.0, -5.0),
                Point::new(5.0, 0.0, -5.0),
                Point::new(0.0, 0.0, 5.0),
            ],
            vec![[0, 2, 1]],
        )
        .unwrap();
        let mesh = flat.as_trimesh().unwrap();
        let half = Vec3::new(1.0, 2.5, 0.5);
        let resting = BoxFrame::new(&Isometry::identity(), Vec3::Y * 2.5, half, Quat::IDENTITY);
        assert_eq!(resting.deepest_push(mesh), None);
        assert_eq!(resting.first_hit(mesh, Vec3::X), None, "sliding along it");
        assert_eq!(resting.first_hit(mesh, Vec3::Y), None, "lifting off it");
        assert_eq!(
            resting.first_hit(mesh, -Vec3::Y),
            Some(0.0),
            "pressing into it"
        );
        let sunk = BoxFrame::new(&Isometry::identity(), Vec3::Y * 2.3, half, Quat::IDENTITY);
        let push = sunk.deepest_push(mesh).unwrap();
        assert!((push - Vec3::Y * 0.2).length() < 1.0e-5, "{push:?}");
        let falling = BoxFrame::new(&Isometry::identity(), Vec3::Y * 3.5, half, Quat::IDENTITY);
        let time = falling.first_hit(mesh, -Vec3::Y * 4.0).unwrap();
        assert!((time - 0.25).abs() < 1.0e-5, "{time}");
    }
}
