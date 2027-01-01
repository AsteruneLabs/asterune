use std::collections::HashSet;

use glam::{Quat, Vec3};
use parry3d::math::Isometry;
use parry3d::query::{ShapeCastOptions, cast_shapes};
use parry3d::shape::SharedShape;

use crate::enums::MATERIAL_WATER;
use crate::instance::InstanceId;
use crate::physics::ColliderDesc;
use crate::world::collision::{
    Aabb, PrimitiveCollider, PrimitiveRayHit, collision_radius_squared,
    distance_squared_to_segment, oriented_extent, part_collision_shape,
};
use crate::world::model::World;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QueryFilterType {
    #[default]
    Exclude,
    Include,
}

#[derive(Clone, Debug)]
pub struct WorldQueryFilter {
    pub filter_descendants: Vec<InstanceId>,
    pub filter_type: QueryFilterType,
    pub ignore_water: bool,
    pub collision_group: String,
    pub respect_can_collide: bool,
    pub bruteforce_all_slow: bool,
    pub max_results: usize,
}

impl Default for WorldQueryFilter {
    fn default() -> Self {
        Self {
            filter_descendants: Vec::new(),
            filter_type: QueryFilterType::Exclude,
            ignore_water: false,
            collision_group: "Default".to_owned(),
            respect_can_collide: false,
            bruteforce_all_slow: false,
            max_results: 0,
        }
    }
}

impl WorldQueryFilter {
    pub fn ignoring(ids: impl IntoIterator<Item = InstanceId>) -> Self {
        Self {
            filter_descendants: ids.into_iter().collect(),
            bruteforce_all_slow: true,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldRaycastHit {
    pub instance: InstanceId,
    pub body: Option<InstanceId>,
    pub position: Vec3,
    pub normal: Vec3,
    pub distance: f32,
    pub material: u8,
}

#[derive(Clone, Debug)]
pub enum QueryShape {
    Box(Vec3),
    Sphere(f32),
    Part(PrimitiveCollider),
}

impl QueryShape {
    pub(super) fn shared_at(&self, position: Vec3, rotation: Quat) -> (SharedShape, Isometry<f32>) {
        match self {
            Self::Box(size) => {
                let half = (size.abs() * 0.5).max(Vec3::splat(0.0003));
                (
                    SharedShape::cuboid(half.x, half.y, half.z),
                    isometry(position, rotation),
                )
            }
            Self::Sphere(radius) => (
                SharedShape::ball(radius.abs().max(0.001)),
                isometry(position, rotation),
            ),
            Self::Part(collider) => {
                let (shape, local_rotation) =
                    part_collision_shape(collider.shape, collider.size, collider.mesh.as_ref());
                (shape, isometry(position, rotation * local_rotation))
            }
        }
    }

    fn bounds(&self, position: Vec3, rotation: Quat) -> Aabb {
        match self {
            Self::Box(size) => {
                Aabb::from_center_size(position, oriented_extent(size.abs() * 0.5, rotation) * 2.0)
            }
            Self::Sphere(radius) => Aabb {
                min: position - Vec3::splat(radius.abs()),
                max: position + Vec3::splat(radius.abs()),
            },
            Self::Part(collider) => {
                let shift = position - collider.position;
                Aabb {
                    min: collider.bounds.min + shift,
                    max: collider.bounds.max + shift,
                }
            }
        }
    }
}

fn isometry(position: Vec3, rotation: Quat) -> Isometry<f32> {
    let rotation = super::collision::unit_rotation(rotation);
    Isometry::from_parts(
        parry3d::na::Translation3::new(position.x, position.y, position.z),
        parry3d::na::UnitQuaternion::from_quaternion(parry3d::na::Quaternion::new(
            rotation.w, rotation.x, rotation.y, rotation.z,
        )),
    )
}

impl World {
    pub fn query_filter_admits(&self, filter: &WorldQueryFilter, id: InstanceId) -> bool {
        let scene = self.physics_scene();
        let Some(collider) = scene.collider(id) else {
            return false;
        };
        self.filter_admits_collider(filter, collider)
    }

    fn filter_admits_collider(&self, filter: &WorldQueryFilter, collider: &ColliderDesc) -> bool {
        let part_id = collider.id;
        if !filter.bruteforce_all_slow && !collider.can_query {
            return false;
        }
        if filter.respect_can_collide && !collider.solid {
            return false;
        }
        if !self
            .collision_groups
            .are_collidable(&filter.collision_group, collider.collision_group())
        {
            return false;
        }
        let listed = self.is_in_filter_list(filter, part_id);
        match filter.filter_type {
            QueryFilterType::Exclude => !listed,
            QueryFilterType::Include => listed,
        }
    }

    fn terrain_admitted(&self, filter: &WorldQueryFilter) -> Option<InstanceId> {
        let id = self.terrain_id()?;
        if !self
            .collision_groups
            .are_collidable(&filter.collision_group, "Default")
        {
            return None;
        }
        let listed = self.is_in_filter_list(filter, id);
        match filter.filter_type {
            QueryFilterType::Exclude => (!listed).then_some(id),
            QueryFilterType::Include => listed.then_some(id),
        }
    }

    fn raycast_terrain(
        &self,
        origin: Vec3,
        direction: Vec3,
        filter: &WorldQueryFilter,
        nearest: &mut Option<WorldRaycastHit>,
    ) {
        let Some(terrain) = self.terrain_admitted(filter) else {
            return;
        };
        let reach = nearest.map_or(direction.length(), |hit| hit.distance);
        let Some(ground) = self.ground() else { return };
        let Some(hit) = ground.raycast(origin, direction, reach) else {
            return;
        };
        *nearest = Some(WorldRaycastHit {
            instance: terrain,
            body: None,
            position: hit.point,
            normal: hit.normal,
            distance: hit.distance,
            material: ground.wire(hit.material),
        });
    }

    fn is_in_filter_list(&self, filter: &WorldQueryFilter, part_id: InstanceId) -> bool {
        if filter.filter_descendants.is_empty() {
            return false;
        }
        let mut cursor = Some(part_id);
        while let Some(id) = cursor {
            if filter.filter_descendants.contains(&id) {
                return true;
            }
            cursor = self.node(id).and_then(|node| node.parent);
        }
        false
    }

    pub(super) fn collider_for(&self, id: InstanceId) -> Option<PrimitiveCollider> {
        Some(self.physics_scene().collider(id)?.primitive())
    }

    fn hit_material(&self, collider: &ColliderDesc) -> u8 {
        self.object(collider.id)
            .and_then(|object| object.renderable.as_ref())
            .map_or(collider.material, |renderable| renderable.material)
    }

    fn queryable_ids_in(&self, bounds: &Aabb, filter: &WorldQueryFilter) -> Vec<InstanceId> {
        self.query_index()
            .candidates_in(bounds, filter.bruteforce_all_slow)
            .into_iter()
            .filter(|id| self.query_filter_admits(filter, *id))
            .collect()
    }

    pub fn raycast(
        &self,
        origin: Vec3,
        direction: Vec3,
        filter: &WorldQueryFilter,
    ) -> Option<WorldRaycastHit> {
        self.raycast_past(origin, direction, filter, |_| false)
    }

    pub(super) fn raycast_past(
        &self,
        origin: Vec3,
        direction: Vec3,
        filter: &WorldQueryFilter,
        passes: impl Fn(InstanceId) -> bool,
    ) -> Option<WorldRaycastHit> {
        if !origin.is_finite() || !direction.is_finite() || direction.length_squared() <= 1e-12 {
            return None;
        }
        let target = origin + direction;
        let inverse_length_squared = 1.0 / direction.length_squared();
        let length = direction.length();
        let mut nearest: Option<WorldRaycastHit> = None;
        self.query_index()
            .walk_along(origin, direction, filter.bruteforce_all_slow, |id, _| {
                if !passes(id) {
                    self.raycast_part(
                        id,
                        origin,
                        direction,
                        target,
                        inverse_length_squared,
                        filter,
                        &mut nearest,
                    );
                }
                nearest.map_or(1.0, |best| best.distance / length * (1.0 + 1e-5) + 1e-7)
            });
        self.raycast_terrain(origin, direction, filter, &mut nearest);
        self.raycast_waters(origin, direction, filter, &passes, &mut nearest);
        nearest
    }

    fn raycast_waters(
        &self,
        origin: Vec3,
        direction: Vec3,
        filter: &WorldQueryFilter,
        passes: &impl Fn(InstanceId) -> bool,
        nearest: &mut Option<WorldRaycastHit>,
    ) {
        let default = || {
            self.collision_groups
                .are_collidable(&filter.collision_group, "Default")
        };
        if filter.ignore_water || filter.respect_can_collide || !default() {
            return;
        }
        let length = direction.length();
        let reach = nearest.map_or(length, |hit| hit.distance);
        let along = direction / length;
        let admits = |id| {
            !passes(id)
                && match filter.filter_type {
                    QueryFilterType::Exclude => !self.is_in_filter_list(filter, id),
                    QueryFilterType::Include => self.is_in_filter_list(filter, id),
                }
        };
        if let Some((instance, distance)) = self.waters().raycast(origin, along, reach, admits) {
            *nearest = Some(WorldRaycastHit {
                instance,
                body: None,
                position: origin + along * distance,
                normal: Vec3::Y,
                distance,
                material: MATERIAL_WATER,
            });
        }
    }

    fn raycast_part(
        &self,
        id: InstanceId,
        origin: Vec3,
        direction: Vec3,
        target: Vec3,
        inverse_length_squared: f32,
        filter: &WorldQueryFilter,
        nearest: &mut Option<WorldRaycastHit>,
    ) {
        let scene = self.physics_scene();
        let Some(collider) = scene.collider(id) else {
            return;
        };
        if filter.ignore_water && collider.water {
            return;
        }
        if collider.shape.exact.is_none()
            && distance_squared_to_segment(
                collider.world.position,
                origin,
                direction,
                inverse_length_squared,
            ) > collision_radius_squared(collider.shape.size, collider.shape.shape)
        {
            return;
        }
        if !collider.bounds.intersects_segment(origin, target) {
            return;
        }
        if !self.filter_admits_collider(filter, collider) {
            return;
        }
        let Some(hit) = collider.primitive().cast_segment(origin, target) else {
            return;
        };
        let nearer = nearest.as_ref().is_none_or(|best| {
            hit.distance
                .total_cmp(&best.distance)
                .then(id.cmp(&best.instance))
                .is_lt()
        });
        if nearer {
            *nearest = Some(WorldRaycastHit {
                instance: id,
                body: collider.body,
                position: hit.position,
                normal: hit.normal,
                distance: hit.distance,
                material: self.hit_material(collider),
            });
        }
    }

    pub fn shapecast(
        &self,
        shape: QueryShape,
        position: Vec3,
        rotation: Quat,
        direction: Vec3,
        filter: &WorldQueryFilter,
    ) -> Option<WorldRaycastHit> {
        let travel = direction.length();
        if !position.is_finite() || !direction.is_finite() || travel <= 1e-12 {
            return None;
        }
        let (query, start) = shape.shared_at(position, rotation);
        let velocity = parry3d::na::Vector3::new(direction.x, direction.y, direction.z);
        let at_start = shape.bounds(position, rotation);
        let swept = {
            let at_end = shape.bounds(position + direction, rotation);
            Aabb {
                min: at_start.min.min(at_end.min),
                max: at_start.max.max(at_end.max),
            }
        };
        let mut nearest: Option<WorldRaycastHit> = None;
        let candidates = self
            .query_index()
            .candidates_in(&swept, filter.bruteforce_all_slow);
        let scene = self.physics_scene();
        for id in candidates {
            let Some(desc) = scene.collider(id) else {
                continue;
            };
            if filter.ignore_water && desc.water {
                continue;
            }
            if !desc.bounds.overlaps_or_touches(&swept) {
                continue;
            }
            if !self.filter_admits_collider(filter, desc) {
                continue;
            }
            let collider = desc.primitive();
            let (target, target_transform) = collider.rapier_shape_and_transform();
            let hit = cast_shapes(
                &start,
                &velocity,
                query.as_ref(),
                &target_transform,
                &parry3d::na::Vector3::zeros(),
                target.as_ref(),
                ShapeCastOptions {
                    max_time_of_impact: 1.0,
                    target_distance: 0.0,
                    stop_at_penetration: true,
                    compute_impact_geometry_on_penetration: true,
                },
            );
            let Ok(Some(hit)) = hit else { continue };
            let distance = hit.time_of_impact * travel;
            let nearer = nearest
                .as_ref()
                .is_none_or(|best| distance.total_cmp(&best.distance).is_lt());
            if !nearer {
                continue;
            }
            let contact = target_transform * hit.witness2;
            let normal = target_transform * hit.normal2;
            let contact = Vec3::new(contact.x, contact.y, contact.z);
            let normal = Vec3::new(normal.x, normal.y, normal.z).normalize_or_zero();
            nearest = Some(WorldRaycastHit {
                instance: id,
                body: desc.body,
                position: contact,
                normal,
                distance,
                material: self.hit_material(desc),
            });
        }
        drop(scene);
        if let Some(terrain) = self.terrain_admitted(filter)
            && let Some(ground) = self.ground()
        {
            let left = |nearest: &Option<WorldRaycastHit>| {
                nearest.map_or(1.0, |best| best.distance / travel)
            };
            ground.sweep(&at_start, direction, left(&nearest), |collider| {
                let (target, target_transform) = collider.rapier_shape_and_transform();
                let Ok(Some(hit)) = cast_shapes(
                    &start,
                    &velocity,
                    query.as_ref(),
                    &target_transform,
                    &parry3d::na::Vector3::zeros(),
                    target.as_ref(),
                    ShapeCastOptions {
                        max_time_of_impact: 1.0,
                        target_distance: 0.0,
                        stop_at_penetration: true,
                        compute_impact_geometry_on_penetration: true,
                    },
                ) else {
                    return left(&nearest);
                };
                let distance = hit.time_of_impact * travel;
                if nearest
                    .as_ref()
                    .is_some_and(|best| distance.total_cmp(&best.distance).is_ge())
                {
                    return left(&nearest);
                }
                let contact = target_transform * hit.witness2;
                let normal = target_transform * hit.normal2;
                let contact = Vec3::new(contact.x, contact.y, contact.z);
                let normal = Vec3::new(normal.x, normal.y, normal.z).normalize_or_zero();
                let material = ground.wire(ground.sample(contact).material);
                nearest = Some(WorldRaycastHit {
                    instance: terrain,
                    body: None,
                    position: contact,
                    normal,
                    distance,
                    material,
                });
                left(&nearest)
            });
        }
        nearest
    }

    pub fn sphere_sweep(
        &self,
        origin: Vec3,
        radius: f32,
        direction: Vec3,
        filter: &WorldQueryFilter,
    ) -> Option<WorldRaycastHit> {
        let travel = direction.length();
        if !origin.is_finite() || !direction.is_finite() || travel <= 1e-12 {
            return None;
        }
        let radius = radius.abs().max(0.001);
        let ball = parry3d::shape::Ball::new(radius);
        let start = Isometry::translation(origin.x, origin.y, origin.z);
        let velocity = parry3d::na::Vector3::new(direction.x, direction.y, direction.z);
        let swept = Aabb {
            min: origin.min(origin + direction) - Vec3::splat(radius),
            max: origin.max(origin + direction) + Vec3::splat(radius),
        };
        let options = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: true,
            compute_impact_geometry_on_penetration: true,
        };
        let cast = |collider: &PrimitiveCollider| {
            collider.with_shape(|target, transform| {
                let hit = cast_shapes(
                    &start,
                    &velocity,
                    &ball,
                    transform,
                    &parry3d::na::Vector3::zeros(),
                    target,
                    options,
                );
                let Ok(Some(hit)) = hit else { return None };
                let contact = transform * hit.witness2;
                let normal = transform * hit.normal2;
                Some((
                    hit.time_of_impact * travel,
                    Vec3::new(contact.x, contact.y, contact.z),
                    Vec3::new(normal.x, normal.y, normal.z).normalize_or_zero(),
                ))
            })
        };
        let mut nearest: Option<WorldRaycastHit> = None;
        let scene = self.physics_scene();
        self.query_index()
            .visit_in(&swept, filter.bruteforce_all_slow, |id| {
                let Some(desc) = scene.collider(id) else {
                    return;
                };
                if (filter.ignore_water && desc.water)
                    || !desc.bounds.overlaps_or_touches(&swept)
                    || !self.filter_admits_collider(filter, desc)
                {
                    return;
                }
                let Some((distance, position, normal)) = cast(&desc.primitive()) else {
                    return;
                };
                let nearer = nearest.as_ref().is_none_or(|best| {
                    distance
                        .total_cmp(&best.distance)
                        .then(id.cmp(&best.instance))
                        .is_lt()
                });
                if nearer {
                    nearest = Some(WorldRaycastHit {
                        instance: id,
                        body: desc.body,
                        position,
                        normal,
                        distance,
                        material: self.hit_material(desc),
                    });
                }
            });
        drop(scene);
        if let Some(terrain) = self.terrain_admitted(filter)
            && let Some(ground) = self.ground()
        {
            let left = |nearest: &Option<WorldRaycastHit>| {
                nearest.map_or(1.0, |best| best.distance / travel)
            };
            let start = Aabb {
                min: origin - Vec3::splat(radius),
                max: origin + Vec3::splat(radius),
            };
            ground.sweep(&start, direction, left(&nearest), |collider| {
                let Some((distance, position, normal)) = cast(collider) else {
                    return left(&nearest);
                };
                if nearest
                    .as_ref()
                    .is_some_and(|best| distance.total_cmp(&best.distance).is_ge())
                {
                    return left(&nearest);
                }
                let material = ground.wire(ground.sample(position).material);
                nearest = Some(WorldRaycastHit {
                    instance: terrain,
                    body: None,
                    position,
                    normal,
                    distance,
                    material,
                });
                left(&nearest)
            });
        }
        nearest
    }

    pub fn parts_bounds_in(
        &self,
        shape: QueryShape,
        position: Vec3,
        rotation: Quat,
        filter: &WorldQueryFilter,
    ) -> Vec<InstanceId> {
        let volume = shape.bounds(position, rotation);
        let limit = if filter.max_results == 0 {
            usize::MAX
        } else {
            filter.max_results
        };
        let scene = self.physics_scene();
        self.queryable_ids_in(&volume, filter)
            .into_iter()
            .filter(|id| {
                scene.collider(*id).is_some_and(|collider| {
                    let bounds = collider.bounds;
                    if !bounds.overlaps_or_touches(&volume) {
                        return false;
                    }
                    match &shape {
                        QueryShape::Sphere(radius) => {
                            let closest = position.clamp(bounds.min, bounds.max);
                            closest.distance_squared(position) <= radius * radius
                        }
                        QueryShape::Box(_) | QueryShape::Part(_) => true,
                    }
                })
            })
            .take(limit)
            .collect()
    }

    pub fn parts_in_part(&self, part_id: InstanceId, filter: &WorldQueryFilter) -> Vec<InstanceId> {
        let Some(subject) = self.collider_for(part_id) else {
            return Vec::new();
        };
        let (subject_shape, subject_transform) = subject.rapier_shape_and_transform();
        let limit = if filter.max_results == 0 {
            usize::MAX
        } else {
            filter.max_results
        };
        self.queryable_ids_in(&subject.bounds, filter)
            .into_iter()
            .filter(|id| *id != part_id)
            .filter(|id| {
                let Some(collider) = self.collider_for(*id) else {
                    return false;
                };
                if !collider.bounds.overlaps_or_touches(&subject.bounds) {
                    return false;
                }
                collider.intersects(&subject_shape, &subject_transform)
            })
            .take(limit)
            .collect()
    }

    pub fn are_touching_others(&self, parts: &[InstanceId], tolerance: f32) -> bool {
        let group: HashSet<InstanceId> = parts.iter().copied().collect();
        let tolerance = tolerance.max(0.0);
        let scene = self.physics_scene();
        for id in parts {
            let Some(subject) = scene.collider(*id) else {
                continue;
            };
            let subject = subject.primitive();
            let mut bounds = subject.bounds;
            bounds.min -= Vec3::splat(tolerance);
            bounds.max += Vec3::splat(tolerance);
            let (subject_shape, subject_transform) = subject.rapier_shape_and_transform();
            let candidates = self.query_index().candidates_in(&bounds, true);
            let touching = candidates
                .into_iter()
                .filter_map(|id| scene.collider(id))
                .any(|other| {
                    if group.contains(&other.id) {
                        return false;
                    }
                    let other = other.primitive();
                    if !other.bounds.overlaps_or_touches(&bounds) {
                        return false;
                    }
                    let (shape, transform) = other.rapier_shape_and_transform();
                    parry3d::query::distance(
                        &subject_transform,
                        subject_shape.as_ref(),
                        &transform,
                        shape.as_ref(),
                    )
                    .is_ok_and(|distance| distance <= tolerance)
                        || other.intersects(&subject_shape, &subject_transform)
                });
            if touching {
                return true;
            }
        }
        false
    }
}

pub fn query_shape_for_part(collider: &ColliderDesc) -> QueryShape {
    QueryShape::Part(collider.primitive())
}

impl World {
    pub fn find_part_on_ray(
        &self,
        origin: Vec3,
        direction: Vec3,
        ignored_parts: &HashSet<u64>,
    ) -> Option<PrimitiveRayHit> {
        if !origin.is_finite() || !direction.is_finite() || direction.length_squared() <= 1e-12 {
            return None;
        }
        let target = origin + direction;
        let length = direction.length();
        let mut nearest: Option<PrimitiveRayHit> = None;
        let scene = self.physics_scene();
        self.query_index()
            .walk_along(origin, direction, true, |id, _| {
                if let Some(collider) = scene
                    .collider(id)
                    .filter(|collider| !ignored_parts.contains(&collider.id))
                    && collider.bounds.intersects_segment(origin, target)
                    && let Some(hit) = collider.primitive().cast_segment(origin, target)
                    && nearest.is_none_or(|best| hit.distance < best.distance)
                {
                    nearest = Some(hit);
                }
                nearest.map_or(1.0, |best| best.distance / length * (1.0 + 1e-5) + 1e-7)
            });
        nearest
    }
}
