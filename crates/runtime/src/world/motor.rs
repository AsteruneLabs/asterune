mod controller;
mod floor;
mod tuning;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Mutex;

use glam::{EulerRot, Quat, Vec3};

pub use self::tuning::{COLLISION_INNER_BOX, COLLISION_OUTER_BOX, MotorTuning};
use crate::world;
use crate::world::environment::{DEFAULT_JUMP_POWER, DEFAULT_WALK_SPEED};
use crate::world::ground::Ground;
use crate::world::{Aabb, CharacterStateType, ColliderMotion, PrimitiveCollider, World};
pub const MOTOR_FIXED_DT: f32 = 1.0 / 240.0;
const GROUND_ACCELERATION: f32 = 140.0;
const AIR_ACCELERATION: f32 = 40.0;
const RUNNING_MOVE_P: f32 = 150.0;
const OFF_FLOOR_GRACE: f32 = 0.125;
const MAX_STEP_HEIGHT: f32 = 0.7;
const MAX_FLOOR_DROP: f32 = 0.4;
const FLOOR_EPSILON: f32 = 0.00056;
const DEPENETRATION_PASSES: usize = 4;
const FLOOR_PROBE_INSET: f32 = 0.028;
const MAX_DEPENETRATION: f32 = 0.28;
const DEFAULT_MAX_SLOPE_ANGLE: f32 = 89.0;
const TURN_SPEED: f32 = 8.0;
const SWIM_MOVE_P: f32 = 35.0;
const SWIM_HORIZONTAL_ACCELERATION: f32 = 28.0;
const SWIM_VERTICAL_ACCELERATION: f32 = 17.0;
const SWIM_ASCENT_SPEED_FACTOR: f32 = 0.7;
const SWIM_CENTER_DEPTH: f32 = 0.3;
const CLIMB_REACH: f32 = 0.21;
const CLIMB_SPEED_FACTOR: f32 = 0.7;
const CLIMB_ENGAGE_DOT: f32 = 0.5;

type CellMap = HashMap<(i32, i32, i32), Vec<usize>, rustc_hash::FxBuildHasher>;

pub struct CharacterColliderIndex {
    colliders: std::sync::Arc<Vec<PrimitiveCollider>>,
    bounds: Vec<Aabb>,
    cells: CellMap,
    large: Vec<usize>,
    scratch: Mutex<NearbyScratch>,
    version: u64,
    ground: Option<Ground>,
}

#[derive(Default)]
struct NearbyScratch {
    visited: Vec<u32>,
    stamp: u32,
    out: Vec<PrimitiveCollider>,
}

impl CharacterColliderIndex {
    const CELL_SIZE: f32 = 9.0;
    const MAX_CELLS_PER_COLLIDER: i64 = 64;

    pub fn new(colliders: std::sync::Arc<Vec<PrimitiveCollider>>) -> Self {
        Self::versioned(colliders, u64::MAX)
    }

    fn cell_range(bounds: &Aabb) -> Option<(glam::IVec3, glam::IVec3)> {
        let min = (bounds.min / Self::CELL_SIZE).floor().as_ivec3();
        let max = (bounds.max / Self::CELL_SIZE).floor().as_ivec3();
        let count = (i64::from(max.x) - i64::from(min.x) + 1)
            * (i64::from(max.y) - i64::from(min.y) + 1)
            * (i64::from(max.z) - i64::from(min.z) + 1);
        (count <= Self::MAX_CELLS_PER_COLLIDER).then_some((min, max))
    }

    fn file(cells: &mut CellMap, large: &mut Vec<usize>, index: usize, bounds: &Aabb) {
        let Some((min, max)) = Self::cell_range(bounds) else {
            large.push(index);
            return;
        };
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    cells.entry((x, y, z)).or_default().push(index);
                }
            }
        }
    }

    fn unfile(&mut self, index: usize, bounds: &Aabb) {
        let Some((min, max)) = Self::cell_range(bounds) else {
            self.large.retain(|other| *other != index);
            return;
        };
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    if let Some(indices) = self.cells.get_mut(&(x, y, z)) {
                        indices.retain(|other| *other != index);
                    }
                }
            }
        }
    }

    pub fn versioned(colliders: std::sync::Arc<Vec<PrimitiveCollider>>, version: u64) -> Self {
        let mut cells = CellMap::default();
        let mut large = Vec::new();
        let mut bounds = Vec::with_capacity(colliders.len());
        for (index, collider) in colliders.iter().enumerate() {
            Self::file(&mut cells, &mut large, index, &collider.bounds);
            bounds.push(collider.bounds);
        }
        let scratch = Mutex::new(NearbyScratch {
            visited: vec![0; colliders.len()],
            stamp: 0,
            out: Vec::new(),
        });
        Self {
            colliders,
            bounds,
            cells,
            large,
            scratch,
            version,
            ground: None,
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn detach(&mut self) {
        self.colliders = std::sync::Arc::default();
    }

    pub fn refresh(
        &mut self,
        colliders: std::sync::Arc<Vec<PrimitiveCollider>>,
        version: u64,
        changes: Option<Vec<usize>>,
    ) {
        if self.version == version && std::sync::Arc::ptr_eq(&self.colliders, &colliders) {
            return;
        }
        if let Some(slots) = changes.filter(|_| colliders.len() == self.bounds.len()) {
            for slot in slots {
                if slot >= colliders.len() {
                    continue;
                }
                let before = self.bounds[slot];
                let after = colliders[slot].bounds;
                if before != after {
                    if Self::cell_range(&before) != Self::cell_range(&after) {
                        self.unfile(slot, &before);
                        Self::file(&mut self.cells, &mut self.large, slot, &after);
                    }
                    self.bounds[slot] = after;
                }
            }
            self.colliders = colliders;
            self.version = version;
            return;
        }
        if colliders.len() == self.bounds.len()
            && colliders
                .iter()
                .zip(&self.bounds)
                .all(|(collider, bounds)| collider.bounds == *bounds)
        {
            self.colliders = colliders;
            self.version = version;
            return;
        }
        let ground = self.ground.take();
        *self = Self::versioned(colliders, version);
        self.ground = ground;
    }

    pub fn set_ground(&mut self, ground: Option<Ground>) {
        self.ground = ground;
    }

    pub fn matches(&self, colliders: &std::sync::Arc<Vec<PrimitiveCollider>>) -> bool {
        std::sync::Arc::ptr_eq(&self.colliders, colliders) || self.colliders == *colliders
    }

    pub fn nearby_around<R>(&self, bounds: Aabb, f: impl FnOnce(&[PrimitiveCollider]) -> R) -> R {
        let mut scratch = self
            .scratch
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.gather(bounds, &mut scratch);
        f(&scratch.out)
    }

    fn gather(&self, bounds: Aabb, scratch: &mut NearbyScratch) {
        let min = (bounds.min / Self::CELL_SIZE).floor().as_ivec3();
        let max = (bounds.max / Self::CELL_SIZE).floor().as_ivec3();
        scratch.out.clear();
        scratch.stamp = scratch.stamp.wrapping_add(1);
        if scratch.stamp == 0 {
            scratch.visited.iter_mut().for_each(|mark| *mark = 0);
            scratch.stamp = 1;
        }
        let stamp = scratch.stamp;
        let NearbyScratch { visited, out, .. } = scratch;
        let mut take = |index: usize| {
            if visited[index] == stamp {
                return;
            }
            visited[index] = stamp;
            let collider = &self.colliders[index];
            if collider.bounds.overlaps_or_touches(&bounds) {
                out.push(collider.clone());
            }
        };
        for x in min.x..=max.x {
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    if let Some(cell) = self.cells.get(&(x, y, z)) {
                        cell.iter().copied().for_each(&mut take);
                    }
                }
            }
        }
        self.large.iter().copied().for_each(&mut take);
        if let Some(ground) = &self.ground {
            ground.visit(&bounds, |_, collider| {
                if collider.bounds.overlaps_or_touches(&bounds) {
                    out.push(collider.clone());
                }
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotorPolicy {
    pub can_jump: bool,
    pub can_climb: bool,
    pub can_swim: bool,
    pub auto_rotate: bool,
    pub platform_stand: bool,
    pub passive: Option<CharacterStateType>,
    pub requested_jump: bool,
    pub use_jump_power: bool,
    pub jump_height: f32,
    pub fly: Option<FlyTuning>,
    pub layer: MoveLayer,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveLayer {
    pub control: f32,
    pub velocity: Option<Vec3>,
    pub add: Vec3,
    pub gravity: bool,
    pub launch: Option<MoveLaunch>,
    pub root_motion: Option<Vec3>,
}

impl Default for MoveLayer {
    fn default() -> Self {
        Self {
            control: 1.0,
            velocity: None,
            add: Vec3::ZERO,
            gravity: true,
            launch: None,
            root_motion: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveLaunch {
    pub velocity: Vec3,
    pub horizontal: bool,
    pub vertical: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlyTuning {
    pub speed: f32,
    pub acceleration: f32,
}

impl Default for MotorPolicy {
    fn default() -> Self {
        Self {
            can_jump: true,
            can_climb: true,
            can_swim: true,
            auto_rotate: true,
            platform_stand: false,
            passive: None,
            requested_jump: false,
            use_jump_power: true,
            jump_height: crate::world::DEFAULT_JUMP_HEIGHT,
            fly: None,
            layer: MoveLayer::default(),
        }
    }
}

impl MotorPolicy {
    pub fn is_passive(&self) -> bool {
        self.platform_stand || self.passive.is_some()
    }

    fn passive_state(&self) -> CharacterStateType {
        self.passive.unwrap_or(CharacterStateType::PlatformStanding)
    }
}

#[derive(Clone, Copy)]
pub struct MoveInput {
    pub direction: Vec3,
    pub camera_relative: bool,
    pub jump: bool,
    pub auto_jump: bool,
}

impl Default for MoveInput {
    fn default() -> Self {
        Self {
            direction: Vec3::ZERO,
            camera_relative: true,
            jump: false,
            auto_jump: false,
        }
    }
}

#[derive(Default)]
pub struct StepEvents {
    pub state: CharacterStateType,
    pub pushes: Vec<(u64, Vec3)>,
    pub room_scale_translation: Vec3,
}

#[derive(Clone, Debug)]
pub struct Mover {
    pub position: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
    pub yaw_velocity: f32,
    pub grounded: bool,
    pub walk_phase: f32,
    pub moving: bool,
    pub move_direction: Vec3,
    pub face_camera: bool,
    pub walk_speed: f32,
    pub jump_power: f32,
    pub max_slope_angle: f32,
    pub floor_normal: Vec3,
    pub state: CharacterStateType,
    pub policy: MotorPolicy,
    pub tuning: MotorTuning,
    pub up: Vec3,
    pub gravity: Option<f32>,
    frame: Option<(Quat, Vec3)>,
    floor_grace: f32,
    jump_buffered: f32,
    air_jumps_used: u32,
    jump_held: bool,
    standing_on: Option<u64>,
    standing_part_transform: Option<(Vec3, Quat)>,
    pub seat_up: Option<Vec3>,
}

impl Mover {
    pub fn new(spawn: Vec3) -> Self {
        Self {
            position: spawn,
            velocity: Vec3::ZERO,
            yaw: 0.0,
            yaw_velocity: 0.0,
            grounded: false,
            walk_phase: 0.0,
            moving: false,
            move_direction: Vec3::ZERO,
            face_camera: false,
            walk_speed: DEFAULT_WALK_SPEED,
            jump_power: DEFAULT_JUMP_POWER,
            max_slope_angle: DEFAULT_MAX_SLOPE_ANGLE,
            floor_normal: Vec3::Y,
            state: CharacterStateType::Freefall,
            policy: MotorPolicy::default(),
            tuning: MotorTuning::default(),
            up: Vec3::Y,
            gravity: None,
            frame: None,
            floor_grace: 0.0,
            jump_buffered: f32::INFINITY,
            air_jumps_used: 0,
            jump_held: false,
            standing_on: None,
            standing_part_transform: None,
            seat_up: None,
        }
    }

    pub fn body_center(&self, position: Vec3) -> Vec3 {
        let size = self.tuning.collision_size();
        position + Vec3::Y * (self.tuning.hip_height + size.y * 0.5)
    }

    fn collision_box(&self, position: Vec3, yaw: f32) -> (Vec3, Vec3, Quat) {
        (
            self.body_center(position),
            self.tuning.collision_size() * 0.5,
            Quat::from_rotation_y(yaw),
        )
    }

    pub fn sweep_bounds(&self, dt: f32, translation: Vec3) -> Aabb {
        let size = self.tuning.collision_size();
        let rotation = glam::Mat3::from_quat(self.orientation());
        let half = (rotation.x_axis.abs() * size.x
            + rotation.y_axis.abs() * size.y
            + rotation.z_axis.abs() * size.z)
            * 0.5;
        let up = self.up.normalize_or(Vec3::Y);
        let at = |feet: Vec3| {
            let center = self.body_center_world(feet);
            let bottom = center - up * self.tuning.hip_height;
            Aabb {
                min: center.min(bottom) - half,
                max: center.max(bottom) + half,
            }
        };
        let current = at(self.position);
        let displaced = at(self.position + translation);
        let next = at(self.position + translation + self.velocity * dt);
        let reach =
            Vec3::splat(1.12) + up.abs() * self.tuning.step_height.max(self.tuning.floor_snap);
        Aabb {
            min: current.min.min(displaced.min).min(next.min) - reach,
            max: current.max.max(displaced.max).max(next.max) + reach,
        }
    }

    pub fn respawn(&mut self, spawn: Vec3) {
        self.position = spawn;
        self.velocity = Vec3::ZERO;
        self.yaw_velocity = 0.0;
        self.walk_phase = 0.0;
        self.floor_grace = 0.0;
        self.jump_buffered = f32::INFINITY;
        self.air_jumps_used = 0;
        self.jump_held = false;
        self.floor_normal = Vec3::Y;
        self.state = CharacterStateType::Freefall;
        self.standing_on = None;
        self.standing_part_transform = None;
        self.seat_up = None;
    }

    pub fn floor_moved(&self, world: &World) -> bool {
        let (Some(part_id), Some((position, rotation))) =
            (self.floor_part(), self.standing_part_transform)
        else {
            return true;
        };
        let Some(part) = world.collider_motion(part_id) else {
            return true;
        };
        let (now_position, now_rotation, velocity, spin) = self.part_in_frame(&part);
        now_position.distance_squared(position) > 1e-10
            || now_rotation.dot(rotation).abs() < 1.0 - 1e-7
            || velocity != Vec3::ZERO
            || spin != Vec3::ZERO
    }

    pub fn floor_part(&self) -> Option<u64> {
        self.grounded.then_some(self.standing_on).flatten()
    }

    pub fn sit_at(&mut self, position: Vec3, rotation: Quat) {
        let (up, yaw) = world::up_and_yaw(rotation);
        self.position = position;
        self.yaw = yaw;
        self.seat_up = Some(up);
        self.velocity = Vec3::ZERO;
        self.yaw_velocity = 0.0;
        self.walk_phase = 0.0;
        self.moving = false;
        self.move_direction = Vec3::ZERO;
        self.grounded = true;
        self.floor_grace = 0.0;
        self.floor_normal = Vec3::Y;
        self.state = CharacterStateType::Seated;
        self.standing_on = None;
        self.standing_part_transform = None;
    }

    pub fn step(
        &mut self,
        dt: f32,
        input: MoveInput,
        camera_yaw: f32,
        world: &World,
    ) -> StepEvents {
        let bounds = self.sweep_bounds(dt, Vec3::ZERO);
        let colliders = world.colliders_near(&bounds);
        self.step_with_colliders(dt, input, camera_yaw, world, &colliders)
    }

    fn move_room_scale(
        &mut self,
        translation: Vec3,
        world: &World,
        colliders: &[PrimitiveCollider],
    ) -> Vec3 {
        let translation = Vec3::new(translation.x, 0.0, translation.z);
        if !translation.is_finite()
            || translation.length_squared() <= f32::EPSILON
            || self.policy.is_passive()
        {
            return Vec3::ZERO;
        }
        let start = self.position;
        let follow_floor = (self.grounded || self.floor_grace > 0.0) && self.velocity.y <= 0.0;
        self.grounded = false;
        self.move_horizontal(translation, colliders, follow_floor, world, &mut Vec::new());
        if self.grounded {
            self.floor_grace = self.tuning.floor_grace;
        }
        self.position - start
    }

    pub fn step_with_colliders(
        &mut self,
        dt: f32,
        input: MoveInput,
        camera_yaw: f32,
        world: &World,
        colliders: &[PrimitiveCollider],
    ) -> StepEvents {
        self.step_with_room_scale(dt, input, camera_yaw, world, colliders, Vec3::ZERO)
    }

    pub fn step_with_room_scale(
        &mut self,
        dt: f32,
        input: MoveInput,
        camera_yaw: f32,
        world: &World,
        colliders: &[PrimitiveCollider],
        room_scale_translation: Vec3,
    ) -> StepEvents {
        self.seat_up = None;
        let kept: Vec<PrimitiveCollider>;
        let colliders = if world.collision_groups().all_collide() {
            colliders
        } else {
            let group = self.tuning.collision_group;
            kept = colliders
                .iter()
                .filter(|collider| world.character_collides_with(group, collider))
                .cloned()
                .collect();
            &kept
        };
        let up = self.up.normalize_or(Vec3::Y);
        if up.dot(Vec3::Y) > 0.999_99 {
            self.frame = None;
            return self.step_upright(
                dt,
                input,
                camera_yaw,
                world,
                colliders,
                room_scale_translation,
            );
        }
        let rotation = Quat::from_rotation_arc(Vec3::Y, up);
        let inverse = rotation.inverse();
        let pivot = self.position;
        let into = |point: Vec3| pivot + inverse * (point - pivot);
        let local: Vec<PrimitiveCollider> = colliders
            .iter()
            .map(|collider| {
                let mut turned = PrimitiveCollider::new(
                    collider.object,
                    into(collider.position),
                    inverse * collider.rotation,
                    collider.size,
                    collider.shape,
                    collider.mesh.clone(),
                );
                turned.body = collider.body;
                turned.climbable = collider.climbable;
                turned
            })
            .collect();
        self.velocity = inverse * self.velocity;
        self.floor_normal = (inverse * self.floor_normal).normalize_or(Vec3::Y);
        self.standing_part_transform = self
            .standing_part_transform
            .map(|(position, part_rotation)| (into(position), inverse * part_rotation));
        let input = if input.camera_relative {
            input
        } else {
            MoveInput {
                direction: inverse * input.direction,
                ..input
            }
        };
        self.frame = Some((rotation, pivot));
        let mut events = self.step_upright(
            dt,
            input,
            camera_yaw,
            world,
            &local,
            inverse * room_scale_translation,
        );
        self.frame = None;
        let out = |point: Vec3| pivot + rotation * (point - pivot);
        self.position = out(self.position);
        self.velocity = rotation * self.velocity;
        self.floor_normal = (rotation * self.floor_normal).normalize_or(up);
        self.move_direction = rotation * self.move_direction;
        self.standing_part_transform = self
            .standing_part_transform
            .map(|(position, part_rotation)| (out(position), rotation * part_rotation));
        for (_, push) in &mut events.pushes {
            *push = rotation * *push;
        }
        events.room_scale_translation = rotation * events.room_scale_translation;
        events
    }

    pub fn body_center_world(&self, position: Vec3) -> Vec3 {
        let size = self.tuning.collision_size();
        position + self.up.normalize_or(Vec3::Y) * (self.tuning.hip_height + size.y * 0.5)
    }

    pub fn body_up(&self) -> Vec3 {
        self.seat_up.unwrap_or(self.up).normalize_or(Vec3::Y)
    }

    pub fn orientation(&self) -> Quat {
        Quat::from_rotation_arc(Vec3::Y, self.up.normalize_or(Vec3::Y)) * world::facing(self.yaw)
    }

    pub fn gravity_magnitude(&self, world: &World) -> f32 {
        self.gravity.unwrap_or(world.gravity) * self.tuning.gravity_scale
    }

    fn part_in_frame(&self, part: &ColliderMotion) -> (Vec3, Quat, Vec3, Vec3) {
        let (position, rotation) = (part.pose.position, part.pose.rotation);
        match self.frame {
            Some((frame, pivot)) => {
                let inverse = frame.inverse();
                (
                    pivot + inverse * (position - pivot),
                    inverse * rotation,
                    inverse * part.linear,
                    inverse * part.angular,
                )
            }
            None => (position, rotation, part.linear, part.angular),
        }
    }

    fn step_upright(
        &mut self,
        dt: f32,
        input: MoveInput,
        camera_yaw: f32,
        world: &World,
        colliders: &[PrimitiveCollider],
        room_scale_translation: Vec3,
    ) -> StepEvents {
        let mut events = StepEvents {
            state: self.state,
            ..StepEvents::default()
        };
        self.yaw_velocity = 0.0;

        let mut floor_point_velocity = Vec3::ZERO;
        if self.grounded
            && let Some(part_id) = self.standing_on
            && let Some(part) = world.collider_motion(part_id)
        {
            let (part_position, part_rotation, part_velocity, part_spin) =
                self.part_in_frame(&part);
            if let Some((previous_position, previous_rotation)) = self.standing_part_transform {
                let previous_character_position = self.position;
                let previous_yaw = Self::yaw_only(previous_rotation);
                let current_yaw = Self::yaw_only(part_rotation);
                let floor_local_position =
                    previous_yaw.inverse() * (self.position - previous_position);
                self.position = part_position + current_yaw * floor_local_position;
                floor_point_velocity = (self.position - previous_character_position) / dt;

                let delta_rotation = (current_yaw * previous_yaw.inverse()).normalize();
                let (delta_yaw, _, _) = delta_rotation.to_euler(EulerRot::YZX);
                self.yaw += delta_yaw;
                self.yaw_velocity += delta_yaw / dt.max(f32::EPSILON);
            } else {
                floor_point_velocity =
                    part_velocity + part_spin.cross(self.position - part_position);
            }
            self.standing_part_transform = Some((part_position, part_rotation));
        }

        events.room_scale_translation =
            self.move_room_scale(room_scale_translation, world, colliders);

        let policy = self.policy;
        let tuning = self.tuning;
        let layer = policy.layer;
        let control = layer.control.clamp(0.0, 1.0);
        let input = if policy.is_passive() || control <= 0.0 {
            MoveInput {
                direction: Vec3::ZERO,
                jump: false,
                ..input
            }
        } else {
            input
        };
        let jump_pressed = input.jump && !self.jump_held;
        self.jump_held = input.jump;
        if jump_pressed || policy.requested_jump {
            self.jump_buffered = 0.0;
        } else {
            self.jump_buffered += dt;
        }
        let jump_wanted = policy.can_jump
            && (input.jump || policy.requested_jump || self.jump_buffered <= tuning.jump_buffer);

        let local = Vec3::new(input.direction.x, 0.0, input.direction.z);
        let wish = if input.camera_relative {
            let forward = Vec3::new(camera_yaw.sin(), 0.0, camera_yaw.cos());
            let right = forward.cross(Vec3::Y);
            right * local.x + forward * local.z
        } else {
            local
        };
        self.moving = wish.length_squared() > 0.0;
        let wish = wish.normalize_or_zero();
        self.move_direction = wish;

        let was_grounded = self.grounded;
        let character_center = self.body_center(self.position);
        let water = world
            .sample_water(character_center, 0.0)
            .filter(|_| policy.can_swim && self.frame.is_none());
        let water_surface = water.map(|water| water.height);
        let current = water.map_or(Vec3::ZERO, |water| water.velocity.with_y(0.0));
        let flying = policy.fly.filter(|_| !policy.is_passive());
        let swimming = water_surface.is_some() && flying.is_none();
        let running_state = was_grounded || self.floor_grace > 0.0;
        if running_state {
            self.air_jumps_used = 0;
        }
        let surface_wish = if was_grounded {
            let tangent = wish - self.floor_normal * wish.dot(self.floor_normal);
            tangent.normalize_or_zero()
        } else {
            wish
        };
        let desired = Vec3::new(surface_wish.x, 0.0, surface_wish.z) * self.walk_speed;
        let horizontal = Vec3::new(self.velocity.x, 0.0, self.velocity.z);

        let ladder_dir = if swimming || flying.is_some() || !policy.can_climb {
            None
        } else {
            self.find_ladder(colliders)
        };
        let climbing = !jump_wanted
            && match ladder_dir {
                Some(dir) => {
                    self.state == CharacterStateType::Climbing
                        || (self.moving && wish.dot(dir) > tuning.climb_engage)
                }
                None => false,
            };

        if let Some(fly) = flying {
            let vertical = if input.jump || policy.requested_jump {
                fly.speed
            } else if input.direction.y < -0.1 {
                -fly.speed
            } else {
                0.0
            };
            let desired_velocity = Vec3::new(wish.x * fly.speed, vertical, wish.z * fly.speed);
            let change = desired_velocity - self.velocity;
            let most = fly.acceleration * dt;
            self.velocity += if change.length() > most {
                change.normalize() * most
            } else {
                change
            };
        } else if swimming {
            let size = tuning.collision_size();
            let target_feet_y =
                water_surface.unwrap() - tuning.hip_height - size.y * 0.5 - tuning.swim_depth;
            let desired_y = if jump_wanted {
                self.walk_speed * tuning.swim_speed * SWIM_ASCENT_SPEED_FACTOR
            } else {
                ((target_feet_y - self.position.y) * 4.0).clamp(-self.walk_speed, self.walk_speed)
            };
            let desired_velocity = Vec3::new(
                desired.x * tuning.swim_speed,
                desired_y,
                desired.z * tuning.swim_speed,
            ) + current;
            let limit = Vec3::new(
                tuning.swim_acceleration,
                tuning.swim_vertical_acceleration,
                tuning.swim_acceleration,
            );
            let acceleration = ((desired_velocity - self.velocity) * tuning.swim_responsiveness)
                .clamp(-limit, limit);
            self.velocity += acceleration * dt;
        } else if climbing {
            let dir = ladder_dir.unwrap_or(Vec3::ZERO);
            let move_dir = if self.moving && wish.dot(dir) < -0.2 {
                -1.0
            } else {
                1.0
            };
            let vertical = if self.moving {
                tuning.climb_speed * self.walk_speed * move_dir
            } else {
                0.0
            };
            self.velocity = Vec3::new(0.0, vertical, 0.0);
        } else if let Some(root_motion) = layer.root_motion.filter(|_| running_state) {
            self.velocity.x = root_motion.x;
            self.velocity.z = root_motion.z;
        } else {
            let acceleration_limit = if !running_state {
                tuning.air_acceleration
            } else if desired.length_squared() < horizontal.length_squared()
                || desired.dot(horizontal) < 0.0
            {
                tuning.deceleration
            } else {
                tuning.acceleration
            };
            let desired_acceleration = (desired - horizontal) * tuning.responsiveness;
            let acceleration = desired_acceleration.clamp_length_max(acceleration_limit) * control;
            let horizontal = horizontal + acceleration * dt;
            self.velocity.x = horizontal.x;
            self.velocity.z = horizontal.z;
        }
        let ground_jump = running_state || self.state == CharacterStateType::Climbing;
        let air_jump =
            !ground_jump && jump_pressed && self.air_jumps_used < tuning.air_jumps && !swimming;
        let auto_jump = input.auto_jump
            && tuning.auto_jump
            && policy.can_jump
            && was_grounded
            && self.moving
            && !swimming
            && self.ledge_ahead(wish, colliders, world);
        let jumped = ((jump_wanted || auto_jump) && ground_jump || air_jump)
            && !swimming
            && flying.is_none();
        if jumped {
            if air_jump {
                self.air_jumps_used += 1;
                self.velocity.y = self.velocity.y.max(0.0);
            } else {
                self.velocity += floor_point_velocity;
            }
            self.velocity.y += if policy.use_jump_power {
                self.jump_power
            } else {
                (2.0 * self.gravity_magnitude(world).max(0.0) * policy.jump_height.max(0.0)).sqrt()
            };
            self.floor_grace = 0.0;
            self.jump_buffered = f32::INFINITY;
            self.standing_on = None;
            self.standing_part_transform = None;
        }
        let mut lifted = false;
        if let Some(launch) = layer.launch {
            let v = launch.velocity;
            if launch.horizontal {
                self.velocity.x = v.x;
                self.velocity.z = v.z;
            } else {
                self.velocity.x += v.x;
                self.velocity.z += v.z;
            }
            if launch.vertical {
                self.velocity.y = v.y;
            } else {
                self.velocity.y += v.y;
            }
            lifted |= v.y > 0.0;
        }
        if let Some(velocity) = layer.velocity {
            self.velocity = velocity;
            lifted |= velocity.y > 0.0;
        }
        if lifted {
            self.floor_grace = 0.0;
            self.standing_on = None;
            self.standing_part_transform = None;
        }
        if !swimming && !climbing && flying.is_none() && layer.gravity && layer.velocity.is_none() {
            self.velocity.y -= self.gravity_magnitude(world) * dt;
        }

        if self.face_camera {
            let diff = (camera_yaw - self.yaw + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            self.yaw += diff;
            self.yaw_velocity += diff / dt.max(f32::EPSILON);
        } else if self.moving && policy.auto_rotate {
            let target = wish.x.atan2(wish.z);
            let diff = (target - self.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            let angular_velocity = if running_state {
                tuning.turn_speed * diff
            } else if diff.abs() > 0.2 {
                tuning.turn_speed * diff.signum()
            } else {
                0.25 * tuning.turn_speed * diff
            };
            self.yaw += angular_velocity * dt;
            self.yaw_velocity += angular_velocity;
        }
        if self.moving {
            self.walk_phase +=
                dt * Vec3::new(self.velocity.x, 0.0, self.velocity.z).length() * 2.857;
        } else {
            self.walk_phase = 0.0;
        }

        if !climbing {
            self.resolve_penetration(colliders);
        }

        self.grounded = false;
        self.floor_normal = Vec3::Y;
        self.standing_on = None;
        let delta = (self.velocity + layer.add) * dt;
        let can_follow_floor = !jumped
            && !lifted
            && (was_grounded || self.floor_grace > 0.0)
            && self.velocity.y <= self.walk_speed.max(0.28);
        self.move_horizontal(
            Vec3::new(delta.x, 0.0, delta.z),
            colliders,
            can_follow_floor,
            world,
            &mut events.pushes,
        );
        if self.grounded && delta.y <= 0.0 {
            self.velocity.y = 0.0;
        } else {
            self.move_vertical(delta.y, colliders);
        }
        if self.grounded {
            self.floor_grace = self.tuning.floor_grace;
        } else {
            self.floor_grace = (self.floor_grace - dt).max(0.0);
        }

        let next_state = if policy.is_passive() {
            policy.passive_state()
        } else if flying.is_some() {
            CharacterStateType::Flying
        } else if swimming {
            CharacterStateType::Swimming
        } else if jumped {
            CharacterStateType::Jumping
        } else if climbing && (!self.grounded || self.velocity.y > 0.0) {
            CharacterStateType::Climbing
        } else if self.grounded {
            if matches!(
                self.state,
                CharacterStateType::Freefall | CharacterStateType::Jumping
            ) {
                CharacterStateType::Landed
            } else {
                CharacterStateType::Running
            }
        } else if self.floor_grace > 0.0
            && matches!(
                self.state,
                CharacterStateType::Running | CharacterStateType::Landed
            )
        {
            CharacterStateType::Running
        } else {
            CharacterStateType::Freefall
        };
        self.state = next_state;
        events.state = self.state;

        events
    }
}
