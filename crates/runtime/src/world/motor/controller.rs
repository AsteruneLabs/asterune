use glam::{EulerRot, Quat, Vec3};

use crate::world::motor::floor::FloorContact;
use crate::world::motor::{
    DEPENETRATION_PASSES, FLOOR_EPSILON, FLOOR_PROBE_INSET, MAX_DEPENETRATION, Mover,
};
use crate::world::{Aabb, PrimitiveCollider, PrimitiveShapeHit, World};

const MESH_FLOOR_MIN_UP: f32 = 0.2;
const MESH_FLOOR_MAX_LIFT: f32 = 0.28;

impl Mover {
    pub(super) fn yaw_only(rotation: Quat) -> Quat {
        let (yaw, _, _) = rotation.to_euler(EulerRot::YZX);
        Quat::from_rotation_y(yaw)
    }

    pub(super) fn move_horizontal(
        &mut self,
        translation: Vec3,
        colliders: &[PrimitiveCollider],
        can_follow_floor: bool,
        world: &World,
        pushes: &mut Vec<(u64, Vec3)>,
    ) {
        if translation.length_squared() <= f32::EPSILON {
            return;
        }
        let min_floor_normal_y = self.max_slope_angle.to_radians().cos();

        let start = self.position;
        let obstruction = self.first_shape_hit(start, self.yaw, translation, colliders);
        let wall = obstruction
            .as_ref()
            .filter(|(_, hit)| hit.normal.y < min_floor_normal_y);
        if can_follow_floor {
            match wall {
                None => {
                    if self.try_follow_floor(start + translation, colliders, world, pushes) {
                        return;
                    }
                }
                Some((collider, hit)) => {
                    let collider = collider.clone();
                    let rise = match &collider.mesh {
                        Some(_) => self
                            .floor_at(
                                start + translation,
                                self.yaw,
                                std::slice::from_ref(&collider),
                                self.tuning.step_height,
                                0.0,
                                min_floor_normal_y,
                            )
                            .map_or(f32::INFINITY, |floor| floor.height - self.position.y),
                        None => collider.bounds.max.y - self.position.y,
                    };
                    if rise > 0.0 && rise <= self.tuning.step_height {
                        let lift = Vec3::Y * (rise + FLOOR_EPSILON);
                        let stepped = start + lift;
                        if self
                            .first_shape_hit(start, self.yaw, lift, colliders)
                            .is_none()
                            && self
                                .first_shape_hit(stepped, self.yaw, translation, colliders)
                                .is_none()
                            && !self.embedded_at(stepped + translation, self.yaw, colliders, None)
                        {
                            self.shove(collider.object, hit.normal, world, pushes);
                            self.position = stepped + translation;
                            self.velocity.y = self.velocity.y.max(0.0);
                            self.grounded = true;
                            self.floor_normal = Vec3::Y;
                            self.standing_on = collider.object;
                            self.standing_part_transform =
                                Some((collider.position, collider.rotation));
                            return;
                        }
                    }
                }
            }
        }

        let mut remaining = translation;
        let mut obstruction = Some(obstruction);
        for _ in 0..3 {
            let contact = match obstruction.take() {
                Some(first) => first,
                None => self.first_shape_hit(self.position, self.yaw, remaining, colliders),
            };
            let Some((collider, hit)) = contact else {
                self.position += remaining;
                break;
            };
            self.shove(collider.object, hit.normal, world, pushes);
            let safe_time = (hit.time_of_impact - FLOOR_EPSILON / remaining.length()).max(0.0);
            self.position += remaining * safe_time;
            remaining *= 1.0 - hit.time_of_impact;

            let normal = if hit.normal.y > 0.0 && hit.normal.y < min_floor_normal_y {
                Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize_or_zero()
            } else {
                hit.normal
            };
            let into_surface = remaining.dot(normal);
            if into_surface < 0.0 {
                remaining -= normal * into_surface;
            }
            let velocity_into_surface = self.velocity.dot(normal);
            if velocity_into_surface < 0.0 {
                self.velocity -= normal * velocity_into_surface;
            }
            if remaining.length_squared() <= FLOOR_EPSILON * FLOOR_EPSILON {
                break;
            }
        }

        if can_follow_floor && !self.grounded {
            self.try_follow_floor(self.position, colliders, world, pushes);
        }
    }

    fn shove(
        &self,
        part_id: Option<u64>,
        normal: Vec3,
        world: &World,
        pushes: &mut Vec<(u64, Vec3)>,
    ) {
        let Some(part_id) = part_id else {
            return;
        };
        let Some(motion) = world.collider_motion(part_id) else {
            return;
        };
        let Some(body_mass) = motion.pushable else {
            return;
        };
        let (_, _, part_velocity, _) = self.part_in_frame(&motion);
        let closing = (self.velocity - part_velocity).dot(-normal);
        if closing <= 0.0 {
            return;
        }
        let mass = self.tuning.mass();
        let share = mass / (mass + body_mass.max(1.0e-3));
        pushes.push((
            part_id,
            -normal * (closing * share * self.tuning.push_strength),
        ));
    }

    pub(super) fn jump_apex(&self, world: &World) -> f32 {
        let gravity = self.gravity_magnitude(world).max(1.0e-3);
        if self.policy.use_jump_power {
            self.jump_power * self.jump_power / (2.0 * gravity)
        } else {
            self.policy.jump_height.max(0.0)
        }
    }

    pub(super) fn ledge_ahead(
        &self,
        wish: Vec3,
        colliders: &[PrimitiveCollider],
        world: &World,
    ) -> bool {
        const PROBE: f32 = 0.28;
        let probe = Vec3::new(wish.x, 0.0, wish.z).normalize_or_zero() * PROBE;
        if probe == Vec3::ZERO {
            return false;
        }
        let min_floor_normal_y = self.max_slope_angle.to_radians().cos();
        let Some((collider, hit)) = self.first_shape_hit(self.position, self.yaw, probe, colliders)
        else {
            return false;
        };
        if hit.normal.y >= min_floor_normal_y {
            return false;
        }
        let apex = self.jump_apex(world);
        let rise = match &collider.mesh {
            Some(_) => self
                .floor_at(
                    self.position + probe,
                    self.yaw,
                    std::slice::from_ref(&collider),
                    apex,
                    0.0,
                    min_floor_normal_y,
                )
                .map_or(f32::INFINITY, |floor| floor.height - self.position.y),
            None => collider.bounds.max.y - self.position.y,
        };
        rise > self.tuning.step_height && rise <= apex
    }

    pub(super) fn find_ladder(&self, colliders: &[PrimitiveCollider]) -> Option<Vec3> {
        let center = self.body_center(self.position);
        let reach = self.tuning.climb_reach;
        let probe = Aabb::from_center_size(
            center,
            self.tuning.collision_size() + Vec3::new(2.0 * reach, 0.0, 2.0 * reach),
        );
        let mut best: Option<(f32, Vec3)> = None;
        for collider in colliders {
            if !collider.climbable || !collider.overlaps_aabb(&probe) {
                continue;
            }
            let nearest = center.clamp(collider.bounds.min, collider.bounds.max);
            let to = Vec3::new(nearest.x - center.x, 0.0, nearest.z - center.z);
            let dist = to.length();
            let dir = if dist > 1.0e-3 {
                to / dist
            } else {
                Vec3::new(
                    collider.position.x - center.x,
                    0.0,
                    collider.position.z - center.z,
                )
                .normalize_or_zero()
            };
            if best.is_none_or(|(closest, _)| dist < closest) {
                best = Some((dist, dir));
            }
        }
        best.and_then(|(_, dir)| (dir != Vec3::ZERO).then_some(dir))
    }

    pub(super) fn first_shape_hit(
        &self,
        position: Vec3,
        yaw: f32,
        translation: Vec3,
        colliders: &[PrimitiveCollider],
    ) -> Option<(PrimitiveCollider, PrimitiveShapeHit)> {
        let (center, half, rotation) = self.collision_box(position, yaw);
        colliders
            .iter()
            .filter_map(|collider| {
                collider
                    .cast_box(center, half, rotation, translation)
                    .map(|hit| (collider.clone(), hit))
            })
            .min_by(|(_, left), (_, right)| left.time_of_impact.total_cmp(&right.time_of_impact))
    }

    fn embedded_at(
        &self,
        position: Vec3,
        yaw: f32,
        colliders: &[PrimitiveCollider],
        allowed: Option<u64>,
    ) -> bool {
        let (center, half, rotation) = self.collision_box(position, yaw);
        colliders.iter().any(|collider| {
            (allowed.is_none() || collider.object != allowed)
                && collider
                    .penetration_of_box(center, half, rotation)
                    .is_some()
        })
    }

    fn lift_off_mesh_floor(
        &self,
        position: Vec3,
        yaw: f32,
        colliders: &[PrimitiveCollider],
        floor: Option<u64>,
    ) -> Option<f32> {
        if floor.is_none() {
            return Some(0.0);
        }
        let meshes: Vec<&PrimitiveCollider> = colliders
            .iter()
            .filter(|collider| collider.object == floor && collider.mesh.is_some())
            .collect();
        let mut lift = 0.0;
        for _ in 0..DEPENETRATION_PASSES {
            let (center, half, rotation) = self.collision_box(position + Vec3::Y * lift, yaw);
            let deepest = meshes
                .iter()
                .filter_map(|collider| collider.penetration_of_box(center, half, rotation))
                .max_by(|left, right| left.length_squared().total_cmp(&right.length_squared()));
            let Some(push) = deepest else {
                return Some(lift);
            };
            let depth = push.length();
            if depth <= FLOOR_EPSILON {
                return Some(lift);
            }
            let up = push.y / depth;
            if up < MESH_FLOOR_MIN_UP {
                return None;
            }
            lift += depth / up + FLOOR_EPSILON;
            if lift > MESH_FLOOR_MAX_LIFT {
                return None;
            }
        }
        None
    }

    pub(super) fn resolve_penetration(&mut self, colliders: &[PrimitiveCollider]) {
        for _ in 0..DEPENETRATION_PASSES {
            let (center, half, rotation) = self.collision_box(self.position, self.yaw);
            let deepest = colliders
                .iter()
                .filter_map(|collider| collider.penetration_of_box(center, half, rotation))
                .max_by(|left, right| left.length_squared().total_cmp(&right.length_squared()));
            let Some(push) = deepest else {
                return;
            };
            let push = push.clamp_length_max(MAX_DEPENETRATION);
            if push.length_squared() <= FLOOR_EPSILON * FLOOR_EPSILON {
                return;
            }
            self.position += push;
            let normal = push.normalize_or_zero();
            let into_surface = self.velocity.dot(normal);
            if into_surface < 0.0 {
                self.velocity -= normal * into_surface;
            }
        }
    }

    fn try_follow_floor(
        &mut self,
        horizontal_target: Vec3,
        colliders: &[PrimitiveCollider],
        world: &World,
        pushes: &mut Vec<(u64, Vec3)>,
    ) -> bool {
        let min_normal_y = self.max_slope_angle.to_radians().cos();
        let Some(floor) = self.floor_at(
            horizontal_target,
            self.yaw,
            colliders,
            self.tuning.step_height,
            self.tuning.floor_snap,
            min_normal_y,
        ) else {
            return false;
        };
        let mut target = Vec3::new(
            horizontal_target.x,
            floor.height + FLOOR_EPSILON,
            horizontal_target.z,
        );
        match self.lift_off_mesh_floor(target, self.yaw, colliders, floor.object) {
            Some(lift) => target.y += lift,
            None => return false,
        }
        let lift = Vec3::Y * (target.y - self.position.y).max(0.0);
        if lift.y > FLOOR_EPSILON
            && self
                .first_shape_hit(self.position, self.yaw, lift, colliders)
                .is_some()
        {
            return false;
        }
        if self.embedded_at(target, self.yaw, colliders, floor.object) {
            return false;
        }

        self.shove(floor.object, floor.normal, world, pushes);
        self.position = target;
        self.velocity.y = 0.0;
        self.grounded = true;
        self.floor_normal = floor.normal;
        self.standing_on = floor.object;
        self.standing_part_transform = Some((floor.part_position, floor.part_rotation));
        true
    }

    fn floor_at(
        &self,
        position: Vec3,
        yaw: f32,
        colliders: &[PrimitiveCollider],
        max_rise: f32,
        max_drop: f32,
        min_normal_y: f32,
    ) -> Option<FloorContact> {
        let size = self.tuning.collision_size();
        let x = (size.x * 0.5 - FLOOR_PROBE_INSET).max(0.0);
        let z = (size.z * 0.5 - FLOOR_PROBE_INSET).max(0.0);
        let samples = [
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, z),
            Vec3::new(0.0, 0.0, -z),
            Vec3::new(x, 0.0, 0.0),
            Vec3::new(-x, 0.0, 0.0),
            Vec3::new(x, 0.0, z),
            Vec3::new(x, 0.0, -z),
            Vec3::new(-x, 0.0, z),
            Vec3::new(-x, 0.0, -z),
        ];
        let turn = Quat::from_rotation_y(yaw);
        let origin_y = position.y + max_rise + FLOOR_EPSILON;
        let distance = max_rise + max_drop + FLOOR_EPSILON * 2.0;
        let mut best: Option<FloorContact> = None;
        let origins = samples.map(|offset| {
            let offset = turn * offset;
            Vec3::new(position.x + offset.x, origin_y, position.z + offset.z)
        });
        let reach = origins.iter().fold(
            Aabb {
                min: origins[0] - Vec3::Y * distance - Vec3::splat(0.003),
                max: origins[0] + Vec3::splat(0.003),
            },
            |reach, origin| Aabb {
                min: reach
                    .min
                    .min(*origin - Vec3::Y * distance - Vec3::splat(0.003)),
                max: reach.max.max(*origin + Vec3::splat(0.003)),
            },
        );
        for collider in colliders
            .iter()
            .filter(|collider| collider.bounds.overlaps(&reach))
        {
            for hit in collider.cast_rays_down(&origins, distance) {
                if hit.normal.y <= min_normal_y
                    || hit.position.y > position.y + max_rise + FLOOR_EPSILON
                    || hit.position.y < position.y - max_drop - FLOOR_EPSILON
                {
                    continue;
                }
                if best.is_none_or(|current| hit.position.y > current.height) {
                    best = Some(FloorContact {
                        height: hit.position.y,
                        normal: hit.normal,
                        object: hit.object,
                        part_position: collider.position,
                        part_rotation: collider.rotation,
                    });
                }
            }
        }
        best
    }

    pub(super) fn move_vertical(&mut self, amount: f32, colliders: &[PrimitiveCollider]) {
        if amount == 0.0 {
            return;
        }
        if amount < 0.0 {
            let min_normal_y = self.max_slope_angle.to_radians().cos();
            if let Some(floor) = self.floor_at(
                self.position,
                self.yaw,
                colliders,
                FLOOR_EPSILON * 2.0,
                amount.abs() + FLOOR_EPSILON * 2.0,
                min_normal_y,
            ) && floor.height >= self.position.y + amount - FLOOR_EPSILON
            {
                self.position.y = floor.height + FLOOR_EPSILON;
                self.grounded = true;
                self.floor_normal = floor.normal;
                self.standing_on = floor.object;
                self.standing_part_transform = Some((floor.part_position, floor.part_rotation));
                self.velocity.y = 0.0;
                return;
            }
        }
        let translation = Vec3::Y * amount;
        let Some((collider, hit)) =
            self.first_shape_hit(self.position, self.yaw, translation, colliders)
        else {
            self.position += translation;
            return;
        };
        let safe_time = (hit.time_of_impact - FLOOR_EPSILON / amount.abs()).max(0.0);
        self.position += translation * safe_time;
        if amount < 0.0 && hit.normal.y >= self.max_slope_angle.to_radians().cos() {
            self.grounded = true;
            self.floor_normal = hit.normal;
            self.standing_on = collider.object;
            self.standing_part_transform = Some((collider.position, collider.rotation));
        }
        self.velocity.y = 0.0;
    }
}
