use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::enums::PLASTIC_DENSITY;

pub const COLLISION_OUTER_BOX: u8 = 0;
pub const COLLISION_INNER_BOX: u8 = 1;
const INNER_BOX_WIDTH: f32 = 0.7;
pub(super) const DEFAULT_HITBOX: Vec3 = Vec3::new(0.56, 1.4, 0.28);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MotorTuning {
    pub hitbox: Vec3,
    pub hip_height: f32,
    pub collision_type: u8,
    pub acceleration: f32,
    pub deceleration: f32,
    pub air_acceleration: f32,
    pub responsiveness: f32,
    pub turn_speed: f32,
    pub step_height: f32,
    pub floor_snap: f32,
    pub floor_grace: f32,
    pub jump_buffer: f32,
    pub air_jumps: u32,
    pub swim_speed: f32,
    pub swim_acceleration: f32,
    pub swim_vertical_acceleration: f32,
    pub swim_responsiveness: f32,
    pub swim_depth: f32,
    pub climb_speed: f32,
    pub climb_reach: f32,
    pub climb_engage: f32,
    pub gravity_scale: f32,
    pub mass: f32,
    pub push_strength: f32,
    pub auto_jump: bool,
    #[serde(skip)]
    pub collision_group: u8,
}

impl Default for MotorTuning {
    fn default() -> Self {
        Self {
            hitbox: DEFAULT_HITBOX,
            hip_height: 0.0,
            collision_type: COLLISION_OUTER_BOX,
            acceleration: super::GROUND_ACCELERATION,
            deceleration: super::GROUND_ACCELERATION,
            air_acceleration: super::AIR_ACCELERATION,
            responsiveness: super::RUNNING_MOVE_P,
            turn_speed: super::TURN_SPEED,
            mass: 0.0,
            push_strength: 1.0,
            step_height: super::MAX_STEP_HEIGHT,
            floor_snap: super::MAX_FLOOR_DROP,
            floor_grace: super::OFF_FLOOR_GRACE,
            jump_buffer: 0.0,
            air_jumps: 0,
            swim_speed: 1.0,
            swim_acceleration: super::SWIM_HORIZONTAL_ACCELERATION,
            swim_vertical_acceleration: super::SWIM_VERTICAL_ACCELERATION,
            swim_responsiveness: super::SWIM_MOVE_P,
            swim_depth: super::SWIM_CENTER_DEPTH,
            climb_speed: super::CLIMB_SPEED_FACTOR,
            climb_reach: super::CLIMB_REACH,
            climb_engage: super::CLIMB_ENGAGE_DOT,
            gravity_scale: crate::world::CHARACTER_GRAVITY_SCALE,
            auto_jump: true,
            collision_group: 0,
        }
    }
}

impl MotorTuning {
    pub fn collision_size(&self) -> Vec3 {
        let size = self.hitbox.max(Vec3::splat(0.028));
        if self.collision_type == COLLISION_INNER_BOX {
            Vec3::new(size.x * INNER_BOX_WIDTH, size.y, size.z * INNER_BOX_WIDTH)
        } else {
            size
        }
    }

    pub fn mass(&self) -> f32 {
        if self.mass > 0.0 {
            return self.mass;
        }
        let size = self.collision_size();
        size.x * size.y * size.z * PLASTIC_DENSITY
    }

    pub fn sanitized(mut self) -> Self {
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        let base = Self::default();
        let hitbox = if self.hitbox.is_finite() {
            self.hitbox
        } else {
            base.hitbox
        };
        self.hitbox = hitbox.clamp(Vec3::splat(0.028), Vec3::splat(143.0));
        self.hip_height = finite(self.hip_height, 0.0).clamp(0.0, 72.0);
        self.collision_type = self.collision_type.min(COLLISION_INNER_BOX);
        self.acceleration = finite(self.acceleration, base.acceleration).clamp(0.0, 1.0e5);
        self.deceleration = finite(self.deceleration, base.deceleration).clamp(0.0, 1.0e5);
        self.air_acceleration =
            finite(self.air_acceleration, base.air_acceleration).clamp(0.0, 1.0e5);
        self.responsiveness = finite(self.responsiveness, base.responsiveness).clamp(0.0, 1.0e4);
        self.turn_speed = finite(self.turn_speed, base.turn_speed).clamp(0.0, 1.0e3);
        self.mass = finite(self.mass, base.mass).max(0.0);
        self.push_strength = finite(self.push_strength, base.push_strength).clamp(0.0, 100.0);
        self.step_height = finite(self.step_height, base.step_height).clamp(0.0, 18.0);
        self.floor_snap = finite(self.floor_snap, base.floor_snap).clamp(0.0, 18.0);
        self.floor_grace = finite(self.floor_grace, base.floor_grace).clamp(0.0, 5.0);
        self.jump_buffer = finite(self.jump_buffer, 0.0).clamp(0.0, 5.0);
        self.air_jumps = self.air_jumps.min(64);
        self.swim_speed = finite(self.swim_speed, base.swim_speed).clamp(0.0, 64.0);
        self.swim_acceleration =
            finite(self.swim_acceleration, base.swim_acceleration).clamp(0.0, 1.0e5);
        self.swim_vertical_acceleration = finite(
            self.swim_vertical_acceleration,
            base.swim_vertical_acceleration,
        )
        .clamp(0.0, 1.0e5);
        self.swim_responsiveness =
            finite(self.swim_responsiveness, base.swim_responsiveness).clamp(0.0, 1.0e4);
        self.swim_depth = finite(self.swim_depth, base.swim_depth).clamp(-18.0, 18.0);
        self.climb_speed = finite(self.climb_speed, base.climb_speed).clamp(0.0, 64.0);
        self.climb_reach = finite(self.climb_reach, base.climb_reach).clamp(0.0, 4.5);
        self.climb_engage = finite(self.climb_engage, base.climb_engage).clamp(-1.0, 1.0);
        self.gravity_scale = finite(self.gravity_scale, base.gravity_scale).clamp(-16.0, 16.0);
        self
    }
}
