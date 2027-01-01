mod box_mesh;

use glam::{Mat3, Quat, Vec3};
use parry3d::math::{Isometry, Point, Translation, Vector};
use parry3d::na::{Quaternion, UnitQuaternion};
use parry3d::query::{
    Ray, RayIntersection, ShapeCastOptions, cast_shapes, contact, intersection_test,
};
use parry3d::shape::SharedShape;
use parry3d::shape::{Ball, Cuboid, FeatureId, Shape as ParryShape, TriMesh};

use crate::instance::InstanceId;
use crate::instance::object::{Pose, Shape};
use crate::physics;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub fn from_center_size(center: Vec3, size: Vec3) -> Self {
        let half = size * 0.5;
        Self {
            min: center - half,
            max: center + half,
        }
    }

    pub fn gap(&self, other: &Aabb) -> f32 {
        (self.min - other.max)
            .max(other.min - self.max)
            .max(Vec3::ZERO)
            .length()
    }

    pub fn overlaps(&self, other: &Aabb) -> bool {
        self.min.x < other.max.x
            && self.max.x > other.min.x
            && self.min.y < other.max.y
            && self.max.y > other.min.y
            && self.min.z < other.max.z
            && self.max.z > other.min.z
    }

    pub fn intersects_segment(&self, origin: Vec3, target: Vec3) -> bool {
        let direction = target - origin;
        let (mut enter, mut exit) = (0.0_f32, 1.0_f32);
        for axis in 0..3 {
            let (start, delta) = (origin[axis], direction[axis]);
            let (low, high) = (self.min[axis], self.max[axis]);
            if delta.abs() < 1e-6 {
                if start < low || start > high {
                    return false;
                }
                continue;
            }
            let (mut near, mut far) = ((low - start) / delta, (high - start) / delta);
            if near > far {
                std::mem::swap(&mut near, &mut far);
            }
            enter = enter.max(near);
            exit = exit.min(far);
            if enter > exit {
                return false;
            }
        }
        true
    }

    pub fn overlaps_or_touches(&self, other: &Aabb) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }
}

#[derive(Clone, Debug)]
pub struct PrimitiveCollider {
    pub object: Option<InstanceId>,
    pub body: Option<InstanceId>,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
    pub shape: Shape,
    pub bounds: Aabb,
    pub mesh: Option<SharedShape>,
    pub climbable: bool,
}

impl PartialEq for PrimitiveCollider {
    fn eq(&self, other: &Self) -> bool {
        self.object == other.object
            && self.body == other.body
            && self.position == other.position
            && self.rotation == other.rotation
            && self.size == other.size
            && self.shape == other.shape
            && self.bounds == other.bounds
            && self.climbable == other.climbable
            && match (&self.mesh, &other.mesh) {
                (None, None) => true,
                (Some(a), Some(b)) => crate::physics::mesh::same_exact(a, b),
                _ => false,
            }
    }
}

impl PrimitiveCollider {
    pub fn of_object(
        object: InstanceId,
        body: Option<InstanceId>,
        world: Pose,
        resolved: physics::ResolvedShape,
    ) -> Self {
        let mut collider = Self::new(
            Some(object),
            world.position,
            world.rotation,
            resolved.size,
            resolved.shape,
            resolved.exact,
        );
        collider.body = body;
        collider
    }

    pub fn compute_bounds(
        position: Vec3,
        rotation: Quat,
        size: Vec3,
        shape: Shape,
        mesh: Option<&SharedShape>,
    ) -> Aabb {
        match mesh {
            Some(mesh) => {
                let aabb = mesh.compute_aabb(&primitive_isometry(position, rotation));
                Aabb {
                    min: Vec3::new(aabb.mins.x, aabb.mins.y, aabb.mins.z),
                    max: Vec3::new(aabb.maxs.x, aabb.maxs.y, aabb.maxs.z),
                }
            }
            None => collision_bounds(position, rotation, size, shape),
        }
    }

    pub fn new(
        object: Option<InstanceId>,
        position: Vec3,
        rotation: Quat,
        size: Vec3,
        shape: Shape,
        mesh: Option<SharedShape>,
    ) -> Self {
        let bounds = Self::compute_bounds(position, rotation, size, shape, mesh.as_ref());
        Self {
            object,
            body: None,
            position,
            rotation,
            size,
            shape,
            bounds,
            mesh,
            climbable: false,
        }
    }

    pub fn primitive(
        object: Option<InstanceId>,
        position: Vec3,
        rotation: Quat,
        size: Vec3,
        shape: Shape,
    ) -> Self {
        Self::new(object, position, rotation, size, shape, None)
    }
}

fn hull_shape(shape: Shape, size: Vec3) -> SharedShape {
    thread_local! {
        static HULLS: std::cell::RefCell<std::collections::HashMap<(u8, [u32; 3]), SharedShape>> =
            std::cell::RefCell::default();
    }
    const KEPT: usize = 4096;
    let key = (shape as u8, size.to_array().map(f32::to_bits));
    HULLS.with(|hulls| {
        if let Some(hull) = hulls.borrow().get(&key) {
            return hull.clone();
        }
        let points: Vec<Point<f32>> = convex_vertices(shape, size)
            .into_iter()
            .map(|point| Point::new(point.x, point.y, point.z))
            .collect();
        let hull = SharedShape::convex_hull(&points).expect("wedge vertices form a convex hull");
        let mut hulls = hulls.borrow_mut();
        if hulls.len() >= KEPT {
            hulls.clear();
        }
        hulls.insert(key, hull.clone());
        hull
    })
}

pub fn part_collision_shape(
    shape: Shape,
    size: Vec3,
    mesh: Option<&SharedShape>,
) -> (SharedShape, Quat) {
    if let Some(mesh) = mesh {
        return (mesh.clone(), Quat::IDENTITY);
    }
    let size = size.abs().max(Vec3::splat(0.0003));
    match shape {
        Shape::Block => (
            SharedShape::cuboid(size.x * 0.5, size.y * 0.5, size.z * 0.5),
            Quat::IDENTITY,
        ),
        Shape::Ball => (SharedShape::ball(size.max_element() * 0.5), Quat::IDENTITY),
        Shape::Cylinder => (
            SharedShape::cylinder(size.x * 0.5, size.y.max(size.z) * 0.5),
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        ),
        Shape::Wedge
        | Shape::CornerWedge
        | Shape::Prism
        | Shape::Pyramid
        | Shape::Ramp
        | Shape::InvertedRamp => (hull_shape(shape, size), Quat::IDENTITY),
        Shape::Truss => (
            SharedShape::cuboid(size.x * 0.5, size.y * 0.5, size.z * 0.5),
            Quat::IDENTITY,
        ),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PrimitiveRayHit {
    pub object: Option<InstanceId>,
    pub position: Vec3,
    pub normal: Vec3,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct PrimitiveShapeHit {
    pub object: Option<InstanceId>,
    pub time_of_impact: f32,
    pub normal: Vec3,
}

impl PrimitiveCollider {
    pub fn rapier_shape_and_transform(&self) -> (SharedShape, Isometry<f32>) {
        let (shape, local_rotation) =
            part_collision_shape(self.shape, self.size, self.mesh.as_ref());
        let transform = primitive_isometry(self.position, self.rotation * local_rotation);
        (shape, transform)
    }

    fn box_against_mesh(
        &self,
        center: Vec3,
        half: Vec3,
        rotation: Quat,
    ) -> Option<(&TriMesh, box_mesh::BoxFrame)> {
        let mesh = self.mesh.as_ref()?.as_trimesh()?;
        let transform = primitive_isometry(self.position, self.rotation);
        Some((
            mesh,
            box_mesh::BoxFrame::new(&transform, center, half, rotation),
        ))
    }

    pub(super) fn with_shape<R>(&self, f: impl FnOnce(&dyn ParryShape, &Isometry<f32>) -> R) -> R {
        self.with_shape_near(self.position, f32::INFINITY, f)
    }

    fn with_shape_near<R>(
        &self,
        center: Vec3,
        reach: f32,
        f: impl FnOnce(&dyn ParryShape, &Isometry<f32>) -> R,
    ) -> R {
        if self.mesh.is_none() {
            let size = self.size.abs().max(Vec3::splat(0.0003));
            match self.shape {
                Shape::Block | Shape::Truss => {
                    let half = size * 0.5;
                    let rotation = unit_rotation(self.rotation);
                    let (half, centre) = if half.max_element() <= reach {
                        (half, self.position)
                    } else {
                        let local = rotation.inverse() * (center - self.position);
                        let min = (local - Vec3::splat(reach)).max(-half);
                        let max = (local + Vec3::splat(reach)).min(half).max(min);
                        (
                            ((max - min) * 0.5).max(Vec3::splat(0.0003)),
                            self.position + rotation * ((min + max) * 0.5),
                        )
                    };
                    let cuboid = Cuboid::new(Vector::new(half.x, half.y, half.z));
                    return f(&cuboid, &primitive_isometry(centre, rotation));
                }
                Shape::Ball => {
                    let ball = Ball::new(size.max_element() * 0.5);
                    return f(&ball, &primitive_isometry(self.position, self.rotation));
                }
                _ => {}
            }
        }
        let (shape, transform) = self.rapier_shape_and_transform_near(center, reach);
        f(shape.as_ref(), &transform)
    }

    fn rapier_shape_and_transform_near(
        &self,
        center: Vec3,
        reach: f32,
    ) -> (SharedShape, Isometry<f32>) {
        let half = self.size.max(Vec3::splat(0.0003)) * 0.5;
        let boxed = self.mesh.is_none() && matches!(self.shape, Shape::Block | Shape::Truss);
        if !boxed || half.max_element() <= reach {
            return self.rapier_shape_and_transform();
        }
        let rotation = unit_rotation(self.rotation);
        let local = rotation.inverse() * (center - self.position);
        let min = (local - Vec3::splat(reach)).max(-half);
        let max = (local + Vec3::splat(reach)).min(half).max(min);
        let clipped = ((max - min) * 0.5).max(Vec3::splat(0.0003));
        (
            SharedShape::cuboid(clipped.x, clipped.y, clipped.z),
            primitive_isometry(self.position + rotation * ((min + max) * 0.5), rotation),
        )
    }

    pub fn intersects(&self, shape: &SharedShape, transform: &Isometry<f32>) -> bool {
        let (own, own_transform) = self.rapier_shape_and_transform();
        intersection_test(&own_transform, own.as_ref(), transform, shape.as_ref()).unwrap_or(false)
            || self.either_holds_the_other(shape, transform)
    }

    fn either_holds_the_other(&self, shape: &SharedShape, transform: &Isometry<f32>) -> bool {
        let (own, own_transform) = self.rapier_shape_and_transform();
        let centre_of = |shape: &SharedShape, transform: &Isometry<f32>| {
            transform * shape.compute_local_aabb().center()
        };
        own.contains_point(&own_transform, &centre_of(shape, transform))
            || shape.contains_point(transform, &centre_of(&own, &own_transform))
    }

    pub fn overlaps_aabb(&self, aabb: &Aabb) -> bool {
        if !self.bounds.overlaps(aabb) {
            return false;
        }
        if self.mesh.is_some() {
            let half = ((aabb.max - aabb.min) * 0.5).max(Vec3::splat(1.0e-4));
            let probe = SharedShape::cuboid(half.x, half.y, half.z);
            let center = (aabb.min + aabb.max) * 0.5;
            let transform = primitive_isometry(center, Quat::IDENTITY);
            if let Some((mesh, frame)) = self.box_against_mesh(center, half, Quat::IDENTITY) {
                return frame.meets(mesh) || self.either_holds_the_other(&probe, &transform);
            }
            return self.intersects(&probe, &transform);
        }
        match self.shape {
            Shape::Ball => sphere_overlaps_aabb(self.position, self.size.max_element() * 0.5, aabb),
            Shape::Block | Shape::Cylinder | Shape::Truss => {
                obb_overlaps_aabb(self.position, self.rotation, self.size * 0.5, aabb)
            }
            Shape::Wedge
            | Shape::CornerWedge
            | Shape::Prism
            | Shape::Pyramid
            | Shape::Ramp
            | Shape::InvertedRamp => {
                convex_overlaps_aabb(self.position, self.rotation, self.size, self.shape, aabb)
            }
        }
    }

    pub fn cast_ray_down(&self, origin: Vec3, max_distance: f32) -> Option<PrimitiveRayHit> {
        self.cast_rays_down(&[origin], max_distance)
            .into_iter()
            .next()
    }

    pub fn cast_segment(&self, origin: Vec3, target: Vec3) -> Option<PrimitiveRayHit> {
        let delta = target - origin;
        let distance = delta.length();
        if distance <= f32::EPSILON {
            return None;
        }
        let (shape, transform) = self.rapier_shape_and_transform();
        let direction = delta / distance;
        let ray = Ray::new(
            Point::new(origin.x, origin.y, origin.z),
            Vector::new(direction.x, direction.y, direction.z),
        );
        let hit = cast_ray_sealed(shape.as_ref(), &transform, &ray, distance, true)?;
        Some(PrimitiveRayHit {
            object: self.object,
            position: origin + direction * hit.time_of_impact,
            normal: Vec3::new(hit.normal.x, hit.normal.y, hit.normal.z).normalize_or_zero(),
            distance: hit.time_of_impact,
        })
    }

    pub fn cast_rays(
        &self,
        rays: &[(Vec3, Vec3)],
        max_distance: f32,
    ) -> Vec<Option<PrimitiveRayHit>> {
        self.with_shape(|shape, transform| {
            rays.iter()
                .map(|(origin, direction)| {
                    let direction = direction.normalize_or_zero();
                    if direction.length_squared() < 0.5 {
                        return None;
                    }
                    let ray = Ray::new(
                        Point::new(origin.x, origin.y, origin.z),
                        Vector::new(direction.x, direction.y, direction.z),
                    );
                    let hit = cast_ray_sealed(shape, transform, &ray, max_distance.max(0.0), true)?;
                    Some(PrimitiveRayHit {
                        object: self.object,
                        position: *origin + direction * hit.time_of_impact,
                        normal: Vec3::new(hit.normal.x, hit.normal.y, hit.normal.z)
                            .normalize_or_zero(),
                        distance: hit.time_of_impact,
                    })
                })
                .collect()
        })
    }

    pub fn cast_rays_down(&self, origins: &[Vec3], max_distance: f32) -> Vec<PrimitiveRayHit> {
        if self.mesh.is_none()
            && matches!(self.shape, Shape::Block | Shape::Truss)
            && is_level(self.rotation)
        {
            let half = self.size.abs().max(Vec3::splat(0.0003)) * 0.5;
            let rotation = unit_rotation(self.rotation);
            let inverse = rotation.inverse();
            let top = self.position.y + half.y;
            const EDGE: f32 = 1.0e-5;
            let decided = origins.iter().all(|origin| {
                let local = inverse * (*origin - self.position);
                let outside = local.x.abs() > half.x + EDGE || local.z.abs() > half.z + EDGE;
                let inside = local.x.abs() < half.x - EDGE && local.z.abs() < half.z - EDGE;
                outside || (inside && origin.y > top + EDGE)
            });
            if decided {
                return origins
                    .iter()
                    .filter_map(|origin| {
                        let local = inverse * (*origin - self.position);
                        if local.x.abs() > half.x || local.z.abs() > half.z {
                            return None;
                        }
                        let distance = origin.y - top;
                        (distance <= max_distance.max(0.0)).then(|| PrimitiveRayHit {
                            object: self.object,
                            position: Vec3::new(origin.x, top, origin.z),
                            normal: Vec3::Y,
                            distance,
                        })
                    })
                    .collect();
            }
        }
        self.cast_rays_down_by_shape(origins, max_distance)
    }

    fn cast_rays_down_by_shape(&self, origins: &[Vec3], max_distance: f32) -> Vec<PrimitiveRayHit> {
        self.with_shape(|shape, transform| {
            origins
                .iter()
                .filter_map(|origin| {
                    let ray = Ray::new(
                        Point::new(origin.x, origin.y, origin.z),
                        Vector::new(0.0, -1.0, 0.0),
                    );
                    let hit =
                        cast_ray_sealed(shape, transform, &ray, max_distance.max(0.0), false)?;
                    Some(PrimitiveRayHit {
                        object: self.object,
                        position: *origin - Vec3::Y * hit.time_of_impact,
                        normal: Vec3::new(hit.normal.x, hit.normal.y, hit.normal.z)
                            .normalize_or_zero(),
                        distance: hit.time_of_impact,
                    })
                })
                .collect()
        })
    }

    pub fn penetration_of_box(&self, center: Vec3, half: Vec3, rotation: Quat) -> Option<Vec3> {
        if !self.bounds.overlaps(&Aabb::from_center_size(
            center,
            oriented_extent(half, rotation) * 2.0,
        )) {
            return None;
        }
        let half = half.max(Vec3::splat(0.0003));
        if let Some((mesh, frame)) = self.box_against_mesh(center, half, rotation) {
            return frame.deepest_push(mesh);
        }
        let character = Cuboid::new(Vector::new(half.x, half.y, half.z));
        let character_transform = primitive_isometry(center, rotation);
        let hit = self
            .with_shape_near(
                center,
                half.length() + QUERY_CLIP_MARGIN,
                |part, part_transform| {
                    contact(&character_transform, &character, part_transform, part, 0.0)
                },
            )
            .ok()??;
        if hit.dist >= 0.0 {
            return None;
        }
        let normal = Vec3::new(hit.normal1.x, hit.normal1.y, hit.normal1.z).normalize_or_zero();
        (normal != Vec3::ZERO).then(|| normal * hit.dist)
    }

    fn contact_normal(&self, center: Vec3, half: Vec3, rotation: Quat) -> Option<Vec3> {
        let half = half.max(Vec3::splat(0.0003));
        if let Some(push) = self
            .box_against_mesh(center, half, rotation)
            .and_then(|(mesh, frame)| frame.deepest_push(mesh))
        {
            return Some(push.normalize_or_zero()).filter(|normal| *normal != Vec3::ZERO);
        }
        let box_shape = Cuboid::new(Vector::new(half.x, half.y, half.z));
        let box_transform = primitive_isometry(center, rotation);
        let hit = self
            .with_shape_near(
                center,
                half.length() + QUERY_CLIP_MARGIN,
                |part, part_transform| {
                    contact(
                        &box_transform,
                        &box_shape,
                        part_transform,
                        part,
                        CONTACT_PREDICTION,
                    )
                },
            )
            .ok()??;
        let normal = -Vec3::new(hit.normal1.x, hit.normal1.y, hit.normal1.z).normalize_or_zero();
        (normal != Vec3::ZERO).then_some(normal)
    }

    pub fn cast_box(
        &self,
        center: Vec3,
        half: Vec3,
        rotation: Quat,
        translation: Vec3,
    ) -> Option<PrimitiveShapeHit> {
        if translation.length_squared() <= f32::EPSILON {
            return None;
        }
        let half = half.max(Vec3::splat(0.0003));
        let extent = oriented_extent(half, rotation) + Vec3::splat(CONTACT_PREDICTION);
        let swept = Aabb {
            min: center.min(center + translation) - extent,
            max: center.max(center + translation) + extent,
        };
        let bounds = collision_bounds(self.position, self.rotation, self.size, self.shape);
        if !bounds.overlaps_or_touches(&swept) {
            return None;
        }
        if translation.y == 0.0
            && self.mesh.is_none()
            && matches!(self.shape, Shape::Block | Shape::Truss)
            && is_level(self.rotation)
            && is_level(rotation)
            && center.y - half.y >= bounds.max.y
        {
            return None;
        }
        self.cast_box_within(center, half, rotation, translation)
    }

    fn cast_box_within(
        &self,
        center: Vec3,
        half: Vec3,
        rotation: Quat,
        translation: Vec3,
    ) -> Option<PrimitiveShapeHit> {
        let time_of_impact = match self.box_against_mesh(center, half, rotation) {
            Some((mesh, frame)) => frame.first_hit(mesh, translation)?,
            None => self.cast_box_shape(center, half, rotation, translation)?,
        };
        let normal = self.contact_normal(
            center
                + translation * time_of_impact
                + translation.normalize_or_zero() * CONTACT_PREDICTION,
            half,
            rotation,
        )?;
        if translation.dot(normal) >= -1.0e-6 {
            return None;
        }
        Some(PrimitiveShapeHit {
            object: self.object,
            time_of_impact,
            normal,
        })
    }

    fn cast_box_shape(
        &self,
        center: Vec3,
        half: Vec3,
        rotation: Quat,
        translation: Vec3,
    ) -> Option<f32> {
        let character = Cuboid::new(Vector::new(half.x, half.y, half.z));
        let character_transform = primitive_isometry(center, rotation);
        let velocity = Vector::new(translation.x, translation.y, translation.z);
        let hit = self
            .with_shape_near(
                center + translation * 0.5,
                half.length() + translation.length() * 0.5 + QUERY_CLIP_MARGIN,
                |part, part_transform| {
                    cast_shapes(
                        &character_transform,
                        &velocity,
                        &character,
                        part_transform,
                        &Vector::zeros(),
                        part,
                        ShapeCastOptions {
                            max_time_of_impact: 1.0,
                            target_distance: 0.0,
                            stop_at_penetration: true,
                            compute_impact_geometry_on_penetration: true,
                        },
                    )
                },
            )
            .ok()??;
        Some(hit.time_of_impact.clamp(0.0, 1.0))
    }
}

const QUERY_CLIP_MARGIN: f32 = 1.12;

const CONTACT_PREDICTION: f32 = 0.0028;

fn collision_size(size: Vec3, shape: Shape) -> Vec3 {
    match shape {
        Shape::Ball => Vec3::splat(size.max_element()),
        Shape::Cylinder => {
            let across = size.y.max(size.z);
            Vec3::new(size.x, across, across)
        }
        _ => size,
    }
    .max(Vec3::splat(0.0003))
}

const RAY_EDGE_TOLERANCE: f32 = 2.8e-4;

pub(crate) fn cast_ray_sealed(
    shape: &dyn ParryShape,
    transform: &Isometry<f32>,
    ray: &Ray,
    max_distance: f32,
    solid: bool,
) -> Option<RayIntersection> {
    if let Some(hit) = shape.cast_ray_and_get_normal(transform, ray, max_distance, solid) {
        return Some(hit);
    }
    shape.as_trimesh()?;
    let probe = Ball::new(RAY_EDGE_TOLERANCE);
    let start = Isometry::translation(ray.origin.x, ray.origin.y, ray.origin.z);
    let hit = cast_shapes(
        &start,
        &ray.dir,
        &probe,
        transform,
        &Vector::zeros(),
        shape,
        ShapeCastOptions {
            max_time_of_impact: max_distance,
            stop_at_penetration: true,
            ..ShapeCastOptions::default()
        },
    )
    .ok()??;
    let length = ray.dir.norm();
    let normal = transform * hit.normal2;
    let along = (transform * hit.witness2 - ray.origin).dot(&ray.dir) / (length * length);
    Some(RayIntersection::new(
        along.clamp(0.0, max_distance),
        normal.into_inner(),
        FeatureId::Unknown,
    ))
}

pub fn collision_radius_squared(size: Vec3, shape: Shape) -> f32 {
    collision_size(size, shape).length_squared() * 0.25
}

pub fn collision_bounds_of(pose: crate::instance::object::Pose, size: Vec3) -> Aabb {
    collision_bounds(pose.position, pose.rotation, size, Shape::Block)
}

pub fn collision_bounds(position: Vec3, rotation: Quat, size: Vec3, shape: Shape) -> Aabb {
    Aabb::from_center_size(
        position,
        oriented_extent(collision_size(size, shape) * 0.5, rotation) * 2.0,
    )
}

pub fn distance_squared_to_segment(
    point: Vec3,
    origin: Vec3,
    delta: Vec3,
    inverse_delta_length_squared: f32,
) -> f32 {
    let along = ((point - origin).dot(delta) * inverse_delta_length_squared).clamp(0.0, 1.0);
    point.distance_squared(origin + delta * along)
}

pub(crate) fn unit_rotation(rotation: Quat) -> Quat {
    if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn is_level(rotation: Quat) -> bool {
    rotation.x.abs() <= 1.0e-6 && rotation.z.abs() <= 1.0e-6
}

pub fn oriented_extent(half: Vec3, rotation: Quat) -> Vec3 {
    let rotation = unit_rotation(rotation);
    (rotation * Vec3::new(half.x, 0.0, 0.0)).abs()
        + (rotation * Vec3::new(0.0, half.y, 0.0)).abs()
        + (rotation * Vec3::new(0.0, 0.0, half.z)).abs()
}

fn primitive_isometry(position: Vec3, rotation: Quat) -> Isometry<f32> {
    let rotation = unit_rotation(rotation);
    Isometry::from_parts(
        Translation::new(position.x, position.y, position.z),
        UnitQuaternion::from_quaternion(Quaternion::new(
            rotation.w, rotation.x, rotation.y, rotation.z,
        )),
    )
}

fn convex_overlaps_aabb(
    center: Vec3,
    rotation: Quat,
    size: Vec3,
    shape: Shape,
    aabb: &Aabb,
) -> bool {
    let mut vertices = [Vec3::ZERO; MAX_CONVEX_VERTICES];
    let count = convex_vertices_into(shape, size, &mut vertices);
    for vertex in &mut vertices[..count] {
        *vertex = center + rotation * *vertex;
    }
    let vertices = &vertices[..count];
    let (faces, edges) = convex_topology(shape);
    debug_assert!(!faces.is_empty(), "{shape:?} has no convex topology");
    let aabb_center = (aabb.min + aabb.max) * 0.5;
    let aabb_half = (aabb.max - aabb.min) * 0.5;
    let separated = |axis: Vec3| {
        let axis = axis.normalize_or_zero();
        if axis == Vec3::ZERO {
            return false;
        }
        let (mut poly_min, mut poly_max) = (f32::INFINITY, f32::NEG_INFINITY);
        for vertex in vertices {
            let projection = vertex.dot(axis);
            poly_min = poly_min.min(projection);
            poly_max = poly_max.max(projection);
        }
        let box_center = aabb_center.dot(axis);
        let box_radius = aabb_half.dot(axis.abs());
        poly_max <= box_center - box_radius || poly_min >= box_center + box_radius
    };

    let world_axes = [Vec3::X, Vec3::Y, Vec3::Z];
    if world_axes.into_iter().any(separated) {
        return false;
    }
    for face in faces {
        let normal =
            (vertices[face[1]] - vertices[face[0]]).cross(vertices[face[2]] - vertices[face[0]]);
        if separated(normal) {
            return false;
        }
    }
    for &(first, second) in edges {
        let edge = vertices[second] - vertices[first];
        if world_axes
            .into_iter()
            .any(|axis| separated(edge.cross(axis)))
        {
            return false;
        }
    }
    true
}

const MAX_CONVEX_VERTICES: usize = 6;

fn convex_vertices_into(shape: Shape, size: Vec3, out: &mut [Vec3; MAX_CONVEX_VERTICES]) -> usize {
    let h = size * 0.5;
    let write = |out: &mut [Vec3; MAX_CONVEX_VERTICES], vertices: &[Vec3]| {
        out[..vertices.len()].copy_from_slice(vertices);
        vertices.len()
    };
    match shape {
        Shape::Wedge | Shape::Ramp => write(
            out,
            &[
                Vec3::new(h.x, h.y, h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(-h.x, h.y, h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(-h.x, -h.y, -h.z),
            ],
        ),
        Shape::InvertedRamp => write(
            out,
            &[
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, h.y, h.z),
                Vec3::new(h.x, h.y, -h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(-h.x, h.y, h.z),
                Vec3::new(-h.x, h.y, -h.z),
            ],
        ),
        Shape::CornerWedge => write(
            out,
            &[
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(h.x, h.y, -h.z),
            ],
        ),
        Shape::Prism => write(
            out,
            &[
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(0.0, h.y, -h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(0.0, h.y, h.z),
            ],
        ),
        Shape::Pyramid => write(
            out,
            &[
                Vec3::new(-h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, -h.z),
                Vec3::new(h.x, -h.y, h.z),
                Vec3::new(-h.x, -h.y, h.z),
                Vec3::new(0.0, h.y, 0.0),
            ],
        ),
        _ => 0,
    }
}

pub(crate) fn convex_vertices(shape: Shape, size: Vec3) -> Vec<Vec3> {
    let mut storage = [Vec3::ZERO; MAX_CONVEX_VERTICES];
    let count = convex_vertices_into(shape, size, &mut storage);
    storage[..count].to_vec()
}

const WEDGE_FACES: [&[usize]; 5] = [
    &[0, 3, 4, 1],
    &[3, 0, 2, 5],
    &[0, 1, 2],
    &[3, 5, 4],
    &[5, 2, 1, 4],
];
const WEDGE_EDGES: [(usize, usize); 9] = [
    (0, 1),
    (1, 2),
    (2, 0),
    (3, 4),
    (4, 5),
    (5, 3),
    (0, 3),
    (1, 4),
    (2, 5),
];
const CORNER_WEDGE_FACES: [&[usize]; 5] = [
    &[0, 1, 4],
    &[0, 4, 3],
    &[2, 3, 4],
    &[1, 0, 3, 2],
    &[1, 2, 4],
];
const CORNER_WEDGE_EDGES: [(usize, usize); 8] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 0),
    (0, 4),
    (1, 4),
    (2, 4),
    (3, 4),
];
const PRISM_FACES: [&[usize]; 5] = [
    &[0, 1, 2],
    &[3, 5, 4],
    &[0, 3, 4, 1],
    &[0, 2, 5, 3],
    &[1, 4, 5, 2],
];
const PRISM_EDGES: [(usize, usize); 9] = [
    (0, 1),
    (1, 2),
    (2, 0),
    (3, 4),
    (4, 5),
    (5, 3),
    (0, 3),
    (1, 4),
    (2, 5),
];
const PYRAMID_FACES: [&[usize]; 5] = [
    &[0, 1, 2, 3],
    &[0, 1, 4],
    &[1, 2, 4],
    &[2, 3, 4],
    &[3, 0, 4],
];
const PYRAMID_EDGES: [(usize, usize); 8] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 0),
    (0, 4),
    (1, 4),
    (2, 4),
    (3, 4),
];

fn sphere_overlaps_aabb(center: Vec3, radius: f32, aabb: &Aabb) -> bool {
    let closest = center.clamp(aabb.min, aabb.max);
    center.distance_squared(closest) < radius * radius
}

fn obb_overlaps_aabb(center: Vec3, rotation: Quat, half: Vec3, aabb: &Aabb) -> bool {
    let a_center = (aabb.min + aabb.max) * 0.5;
    let a_half = (aabb.max - aabb.min) * 0.5;
    let basis = Mat3::from_quat(rotation);
    let b_axes = [basis.x_axis, basis.y_axis, basis.z_axis];
    let world_axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let delta = center - a_center;

    let separated = |axis: Vec3| {
        let length_squared = axis.length_squared();
        if length_squared < 1e-10 {
            return false;
        }
        let axis = axis / length_squared.sqrt();
        let a_radius = a_half.dot(axis.abs());
        let b_radius = half.x * axis.dot(b_axes[0]).abs()
            + half.y * axis.dot(b_axes[1]).abs()
            + half.z * axis.dot(b_axes[2]).abs();
        delta.dot(axis).abs() >= a_radius + b_radius
    };

    for axis in world_axes.into_iter().chain(b_axes) {
        if separated(axis) {
            return false;
        }
    }
    for a_axis in world_axes {
        for b_axis in b_axes {
            if separated(a_axis.cross(b_axis)) {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Copy, Debug)]
struct PreparedAxis {
    axis: Vec3,
    solid_min: f32,
    solid_max: f32,
    probe_radius: f32,
}

impl PreparedAxis {
    fn new(axis: Vec3, vertices: &[Vec3], probe_half: Vec3) -> Option<Self> {
        let axis = axis.normalize_or_zero();
        if axis == Vec3::ZERO {
            return None;
        }
        let (mut solid_min, mut solid_max) = (f32::INFINITY, f32::NEG_INFINITY);
        for vertex in vertices {
            let projection = vertex.dot(axis);
            solid_min = solid_min.min(projection);
            solid_max = solid_max.max(projection);
        }
        Some(Self {
            axis,
            solid_min,
            solid_max,
            probe_radius: probe_half.dot(axis.abs()),
        })
    }

    fn separates(&self, probe_center: Vec3) -> bool {
        let center = probe_center.dot(self.axis);
        self.solid_max <= center - self.probe_radius || self.solid_min >= center + self.probe_radius
    }
}

enum PreparedKind {
    Box(Aabb),
    Sphere { center: Vec3, radius: f32 },
    Convex(Vec<PreparedAxis>),
}

pub struct PreparedOverlap {
    bounds: Aabb,
    probe_half: Vec3,
    kind: PreparedKind,
}

impl PreparedOverlap {
    pub fn overlaps(&self, probe_center: Vec3) -> bool {
        let probe = Aabb {
            min: probe_center - self.probe_half,
            max: probe_center + self.probe_half,
        };
        if !self.bounds.overlaps(&probe) {
            return false;
        }
        match &self.kind {
            PreparedKind::Box(box_bounds) => box_bounds.overlaps(&probe),
            PreparedKind::Sphere { center, radius } => {
                sphere_overlaps_aabb(*center, *radius, &probe)
            }
            PreparedKind::Convex(axes) => !axes.iter().any(|axis| axis.separates(probe_center)),
        }
    }
}

impl PrimitiveCollider {
    pub fn axis_aligned_box(&self) -> Option<Aabb> {
        if !matches!(self.shape, Shape::Block | Shape::Cylinder) {
            return None;
        }
        let basis = Mat3::from_quat(self.rotation);
        let axes = [basis.x_axis, basis.y_axis, basis.z_axis];
        if !axes
            .into_iter()
            .all(|axis| axis.abs().max_element() > 1.0 - 1e-4)
        {
            return None;
        }
        let half = self.size * 0.5;
        let extent = axes[0].abs() * half.x + axes[1].abs() * half.y + axes[2].abs() * half.z;
        Some(Aabb {
            min: self.position - extent,
            max: self.position + extent,
        })
    }

    pub fn prepare_overlap(&self, probe_half: Vec3) -> PreparedOverlap {
        let kind = match self.shape {
            Shape::Ball => PreparedKind::Sphere {
                center: self.position,
                radius: self.size.max_element() * 0.5,
            },
            Shape::Block | Shape::Cylinder | Shape::Truss => match self.axis_aligned_box() {
                Some(bounds) => PreparedKind::Box(bounds),
                None => PreparedKind::Convex(box_axes(
                    self.position,
                    self.rotation,
                    self.size * 0.5,
                    probe_half,
                )),
            },
            Shape::Wedge
            | Shape::CornerWedge
            | Shape::Prism
            | Shape::Pyramid
            | Shape::Ramp
            | Shape::InvertedRamp => {
                let mut vertices = [Vec3::ZERO; MAX_CONVEX_VERTICES];
                let count = convex_vertices_into(self.shape, self.size, &mut vertices);
                for vertex in &mut vertices[..count] {
                    *vertex = self.position + self.rotation * *vertex;
                }
                let vertices = &vertices[..count];
                let (faces, edges) = convex_topology(self.shape);
                let world_axes = [Vec3::X, Vec3::Y, Vec3::Z];
                let candidates = world_axes
                    .into_iter()
                    .chain(faces.iter().map(|face| {
                        (vertices[face[1]] - vertices[face[0]])
                            .cross(vertices[face[2]] - vertices[face[0]])
                    }))
                    .chain(edges.iter().flat_map(|&(first, second)| {
                        let edge = vertices[second] - vertices[first];
                        world_axes.into_iter().map(move |axis| edge.cross(axis))
                    }));
                PreparedKind::Convex(
                    candidates
                        .filter_map(|axis| PreparedAxis::new(axis, vertices, probe_half))
                        .collect(),
                )
            }
        };
        PreparedOverlap {
            bounds: self.bounds,
            probe_half,
            kind,
        }
    }
}

fn box_axes(center: Vec3, rotation: Quat, half: Vec3, probe_half: Vec3) -> Vec<PreparedAxis> {
    let basis = Mat3::from_quat(rotation);
    let axes = [basis.x_axis, basis.y_axis, basis.z_axis];
    let corners: Vec<Vec3> = [-1.0_f32, 1.0]
        .into_iter()
        .flat_map(|x| {
            [-1.0_f32, 1.0]
                .into_iter()
                .flat_map(move |y| [-1.0_f32, 1.0].into_iter().map(move |z| Vec3::new(x, y, z)))
        })
        .map(|sign| center + basis * (sign * half))
        .collect();
    let world_axes = [Vec3::X, Vec3::Y, Vec3::Z];
    world_axes
        .into_iter()
        .chain(axes)
        .chain(
            world_axes
                .into_iter()
                .flat_map(|a| axes.into_iter().map(move |b| a.cross(b))),
        )
        .filter_map(|axis| PreparedAxis::new(axis, &corners, probe_half))
        .collect()
}

fn convex_topology(shape: Shape) -> (&'static [&'static [usize]], &'static [(usize, usize)]) {
    match shape {
        Shape::Wedge | Shape::Ramp | Shape::InvertedRamp => (&WEDGE_FACES, &WEDGE_EDGES),
        Shape::CornerWedge => (&CORNER_WEDGE_FACES, &CORNER_WEDGE_EDGES),
        Shape::Prism => (&PRISM_FACES, &PRISM_EDGES),
        Shape::Pyramid => (&PYRAMID_FACES, &PYRAMID_EDGES),
        _ => (&[], &[]),
    }
}

#[cfg(test)]
mod large_block_query_tests {
    use super::*;

    fn block(size: Vec3, position: Vec3) -> PrimitiveCollider {
        PrimitiveCollider {
            object: None,
            body: None,
            position,
            rotation: Quat::IDENTITY,
            size,
            shape: Shape::Block,
            bounds: Aabb::from_center_size(position, size),
            mesh: None,
            climbable: false,
        }
    }

    #[test]
    fn large_floor_collision_stable() {
        let half = Vec3::new(1.0, 2.5, 0.5);
        let center = Vec3::new(0.0, 2.5, 0.0);
        let step = Vec3::new(-0.00868, 0.0, 0.0);
        for size in [20.0_f32, 120.0, 512.0, 2048.0] {
            let floor = block(Vec3::new(size, 16.0, size), Vec3::new(0.0, -8.0, 0.0));
            assert!(
                floor.cast_box(center, half, Quat::IDENTITY, step).is_none(),
                "a {size}-metre floor blocked a character walking along it",
            );
            let sunk = floor.penetration_of_box(center - Vec3::Y * 0.2, half, Quat::IDENTITY);
            let push = sunk.expect("a character two tenths into the floor is in the floor");
            assert!(
                (push - Vec3::Y * 0.2).length() < 1.0e-3,
                "a {size}-metre floor pushed a sunk character out along {push:?}",
            );
        }
    }

    #[test]
    fn clipped_block_contact_normal() {
        let half = Vec3::new(1.0, 2.5, 0.5);
        let wall = block(Vec3::new(400.0, 20.0, 2.0), Vec3::new(0.0, 10.0, 0.0));
        let hit = wall
            .cast_box(
                Vec3::new(30.0, 2.5, -3.0),
                half,
                Quat::IDENTITY,
                Vec3::new(0.0, 0.0, 4.0),
            )
            .expect("walking into the wall hits it");
        assert!(
            (hit.normal - Vec3::new(0.0, 0.0, -1.0)).length() < 1.0e-3,
            "the wall's near face reported {:?}",
            hit.normal,
        );
        assert!(
            wall.penetration_of_box(Vec3::new(30.0, 2.5, -3.0), half, Quat::IDENTITY)
                .is_none(),
            "a character standing three metres off the wall was inside it",
        );
    }

    #[test]
    fn rejection_sphere_bounds_all_shapes() {
        let shapes = [
            Shape::Block,
            Shape::Ball,
            Shape::Cylinder,
            Shape::Wedge,
            Shape::CornerWedge,
            Shape::Prism,
            Shape::Pyramid,
            Shape::Ramp,
            Shape::InvertedRamp,
            Shape::Truss,
        ];
        let sizes = [
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(0.05, 12.0, 0.05),
            Vec3::new(9.0, 0.4, 3.0),
            Vec3::new(2.0, 6.0, 18.0),
            Vec3::splat(2048.0),
            Vec3::ZERO,
        ];
        let position = Vec3::new(-3.0, 7.5, 11.25);
        for shape in shapes {
            for size in sizes {
                let radius_squared = collision_radius_squared(size, shape);
                let half = collision_size(size, shape) * 0.5;
                for step in 0..64 {
                    let angle = step as f32 * 0.31;
                    let rotation =
                        Quat::from_euler(glam::EulerRot::XYZ, angle, angle * 1.7, angle * 0.4);
                    for signs in 0..8 {
                        let local = Vec3::new(
                            if signs & 1 == 0 { -half.x } else { half.x },
                            if signs & 2 == 0 { -half.y } else { half.y },
                            if signs & 4 == 0 { -half.z } else { half.z },
                        );
                        let reach = (position + rotation * local).distance_squared(position);
                        assert!(
                            reach <= radius_squared * (1.0 + 1e-4) + 1e-9,
                            "{shape:?} {size:?} corner {local:?} left the rejection sphere: \
                             {reach} against {radius_squared}",
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn sweep_bounds_cover_motion_and_rotation() {
        let half = Vec3::new(1.0, 2.5, 0.5);
        let wall = block(Vec3::new(20.0, 20.0, 1.0), Vec3::ZERO);
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        assert!(
            wall.cast_box(Vec3::new(0.0, 0.0, -20.0), half, turn, Vec3::Z * 40.0)
                .is_some()
        );
        assert!(
            wall.cast_box(Vec3::new(0.0, 0.0, -1.4), half, turn, Vec3::Z * 0.01)
                .is_some()
        );
        assert!(
            wall.cast_box(Vec3::new(40.0, 0.0, -20.0), half, turn, Vec3::Z * 40.0)
                .is_none()
        );
        for (shape, axis) in [(Shape::Ball, Vec3::X), (Shape::Cylinder, Vec3::Z)] {
            let mut round = block(Vec3::new(1.0, 4.0, 1.0), Vec3::ZERO);
            round.shape = shape;
            assert!(
                round
                    .cast_box(axis * 4.0, Vec3::splat(0.25), Quat::IDENTITY, -axis * 2.0)
                    .is_some(),
                "{shape:?} collision extends beyond its narrow authored bounds"
            );
        }
    }
}

#[cfg(test)]
mod overlap_tests {
    use super::*;

    fn rapier_overlaps(collider: &PrimitiveCollider, aabb: &Aabb) -> bool {
        let (shape, transform) = collider.rapier_shape_and_transform();
        let center = (aabb.min + aabb.max) * 0.5;
        let half = (aabb.max - aabb.min) * 0.5;
        let query = SharedShape::cuboid(half.x.max(1e-4), half.y.max(1e-4), half.z.max(1e-4));
        intersection_test(
            &transform,
            shape.as_ref(),
            &Isometry::translation(center.x, center.y, center.z),
            query.as_ref(),
        )
        .unwrap_or(false)
    }

    fn collider(shape: Shape, position: Vec3, rotation: Quat, size: Vec3) -> PrimitiveCollider {
        let half = size * 0.5;
        let basis = Mat3::from_quat(rotation);
        let extent =
            basis.x_axis.abs() * half.x + basis.y_axis.abs() * half.y + basis.z_axis.abs() * half.z;
        PrimitiveCollider {
            object: Some(1),
            body: None,
            position,
            rotation,
            size,
            shape,
            bounds: Aabb {
                min: position - extent,
                max: position + extent,
            },
            mesh: None,
            climbable: false,
        }
    }

    #[test]
    fn level_block_shortcuts_match_parry() {
        let mut seed = 0x9e37_79b9_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let mut rays = 0;
        let mut casts = 0;
        for turn in [0.0_f32, 0.4, 1.3, -2.2] {
            let rotation = Quat::from_rotation_y(turn);
            let size = Vec3::new(6.0, 1.0, 3.0);
            let floor = collider(Shape::Block, Vec3::new(1.0, -0.5, 2.0), rotation, size);
            for _ in 0..400 {
                let at = Vec3::new(
                    random() * 12.0 - 5.0,
                    random() * 3.0 - 1.5,
                    random() * 8.0 - 2.0,
                );
                let origins = [
                    at,
                    at + Vec3::new(0.3, 0.0, 0.0),
                    at + Vec3::new(0.0, 0.0, -0.3),
                ];
                let fast = floor.cast_rays_down(&origins, 2.0);
                let parry = floor.cast_rays_down_by_shape(&origins, 2.0);
                assert_eq!(fast.len(), parry.len(), "rays from {at} at turn {turn}");
                for (fast, parry) in fast.iter().zip(&parry) {
                    assert!(
                        (fast.distance - parry.distance).abs() < 1.0e-4,
                        "{fast:?} vs {parry:?}"
                    );
                    assert!(
                        fast.normal.distance(parry.normal) < 1.0e-4,
                        "{fast:?} vs {parry:?}"
                    );
                    assert!(
                        fast.position.distance(parry.position) < 1.0e-4,
                        "{fast:?} vs {parry:?}"
                    );
                }
                rays += fast.len();

                let half = Vec3::new(0.5, 1.0, 0.5);
                let drop = if random() < 0.5 { 0.0 } else { random() * 0.5 };
                let center = Vec3::new(at.x, half.y + 0.00056 - drop, at.z);
                let box_turn = Quat::from_rotation_y(random() * 6.0);
                let along = Vec3::new(random() * 2.0 - 1.0, 0.0, random() * 2.0 - 1.0);
                let fast = floor.cast_box(center, half, box_turn, along);
                let by_shape =
                    floor.cast_box_within(center, half.max(Vec3::splat(0.0003)), box_turn, along);
                // Parry, a hair above the top, sometimes grazes it: a "hit" with
                // the top's own normal, a little off level. The shortcut does
                // not report those; anything else must agree.
                let grazed = fast.is_none() && by_shape.is_some_and(|hit| hit.normal.y > 0.999);
                if !grazed {
                    assert_eq!(
                        fast.map(|hit| (hit.time_of_impact * 1.0e3).round()),
                        by_shape.map(|hit| (hit.time_of_impact * 1.0e3).round()),
                        "box at {center} along {along}"
                    );
                }
                casts += usize::from(center.y - half.y >= 0.0);
            }
        }
        assert!(
            rays > 100 && casts > 100,
            "{rays} rays and {casts} casts hit or were checked"
        );
    }

    #[test]
    fn analytic_overlap_matches_rapier() {
        let shapes = [
            Shape::Wedge,
            Shape::CornerWedge,
            Shape::Prism,
            Shape::Pyramid,
            Shape::Ramp,
            Shape::InvertedRamp,
            Shape::Truss,
        ];
        let rotations = [
            Quat::IDENTITY,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
            Quat::from_rotation_x(0.7) * Quat::from_rotation_z(0.3),
        ];
        let size = Vec3::new(4.0, 6.0, 8.0);
        let mut probed = 0_usize;
        let mut overlapping = 0_usize;
        for shape in shapes {
            for rotation in rotations {
                let collider = collider(shape, Vec3::new(1.0, 2.0, -3.0), rotation, size);
                for ix in -6..=6 {
                    for iy in -6..=6 {
                        for iz in -6..=6 {
                            let sample = collider.position
                                + Vec3::new(ix as f32, iy as f32, iz as f32) * 1.1;
                            let probe = Aabb {
                                min: sample - Vec3::splat(0.5),
                                max: sample + Vec3::splat(0.5),
                            };
                            let expected = collider.bounds.overlaps(&probe)
                                && rapier_overlaps(&collider, &probe);
                            probed += 1;
                            overlapping += usize::from(expected);
                            assert_eq!(
                                collider.overlaps_aabb(&probe),
                                expected,
                                "{shape:?} at {rotation:?} probe {sample:?}"
                            );
                        }
                    }
                }
            }
        }
        assert!(probed > 40_000);
        assert!(overlapping > 500, "only {overlapping} probes hit a solid");
    }

    #[test]
    fn truss_overlap_matches_block() {
        for size in [Vec3::new(2.0, 8.0, 2.0), Vec3::new(4.0, 8.0, 4.0)] {
            let truss = collider(Shape::Truss, Vec3::ZERO, Quat::IDENTITY, size);
            let block = collider(Shape::Block, Vec3::ZERO, Quat::IDENTITY, size);
            for probe in [
                Aabb::from_center_size(Vec3::ZERO, Vec3::splat(0.5)),
                Aabb::from_center_size(-size * 0.5, Vec3::splat(0.5)),
                Aabb::from_center_size(Vec3::new(0.0, size.y, 0.0), Vec3::splat(0.5)),
                Aabb::from_center_size(size, Vec3::splat(0.5)),
            ] {
                assert_eq!(
                    truss.overlaps_aabb(&probe),
                    block.overlaps_aabb(&probe),
                    "{size:?} truss and block disagreed about {probe:?}",
                );
            }
        }
    }

    #[test]
    fn prepared_overlap_matches_one_shot() {
        let probe_half = Vec3::splat(0.5);
        let mut agreed = 0_usize;
        let mut overlapping = 0_usize;
        for shape in [
            Shape::Block,
            Shape::Ball,
            Shape::Cylinder,
            Shape::Wedge,
            Shape::CornerWedge,
            Shape::Prism,
            Shape::Pyramid,
            Shape::Ramp,
            Shape::InvertedRamp,
            Shape::Truss,
        ] {
            for rotation in [
                Quat::IDENTITY,
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
                Quat::from_rotation_x(0.7) * Quat::from_rotation_z(0.3),
            ] {
                let collider = collider(
                    shape,
                    Vec3::new(1.0, 2.0, -3.0),
                    rotation,
                    Vec3::new(4.0, 6.0, 8.0),
                );
                let prepared = collider.prepare_overlap(probe_half);
                for ix in -6..=6 {
                    for iy in -6..=6 {
                        for iz in -6..=6 {
                            let center = collider.position
                                + Vec3::new(ix as f32, iy as f32, iz as f32) * 1.1;
                            let probe = Aabb {
                                min: center - probe_half,
                                max: center + probe_half,
                            };
                            let expected = collider.overlaps_aabb(&probe);
                            overlapping += usize::from(expected);
                            agreed += 1;
                            assert_eq!(
                                prepared.overlaps(center),
                                expected,
                                "{shape:?} at {rotation:?} probe {center:?}"
                            );
                        }
                    }
                }
            }
        }
        assert!(agreed > 80_000);
        assert!(overlapping > 1_000, "only {overlapping} probes hit a solid");
    }
}

pub(crate) fn convex_centroid(shape: Shape, size: Vec3) -> Vec3 {
    let points: Vec<parry3d::math::Point<f32>> =
        convex_vertices(shape, size.max(Vec3::splat(0.0003)))
            .into_iter()
            .map(|point| parry3d::math::Point::new(point.x, point.y, point.z))
            .collect();
    let Some(hull) = SharedShape::convex_hull(&points) else {
        return Vec3::ZERO;
    };
    let com = hull.mass_properties(1.0).local_com;
    Vec3::new(com.x, com.y, com.z)
}
