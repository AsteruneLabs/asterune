#![allow(dead_code)]

use glam::{Mat4, Quat, Vec3};

pub const DT: f32 = 1.0 / 60.0;

#[inline(always)]
pub fn integrate(position: &mut Vec3, rotation: &mut Quat, linear: Vec3, angular: Vec3, dt: f32) {
    *position += linear * dt;
    let spin = Quat::from_xyzw(angular.x, angular.y, angular.z, 0.0);
    *rotation = (*rotation + spin * *rotation * (0.5 * dt)).normalize();
}

#[inline(always)]
pub fn heavy(matrix: &mut Mat4, position: &mut Vec3) {
    for _ in 0..crate::harness::sizes::HEAVY_COMPUTE_INVERSIONS {
        *matrix = matrix.inverse();
    }
    *position = matrix.transform_vector3(*position);
}

#[inline(always)]
pub fn steer(position: Vec3, velocity: Vec3, centre: Vec3, heading: Vec3, dt: f32) -> Vec3 {
    let cohesion = (centre - position) * 0.05;
    let alignment = (heading - velocity) * 0.1;
    let mut v = velocity + (cohesion + alignment) * dt;
    let speed = v.length();
    if speed > 12.0 {
        v *= 12.0 / speed;
    } else if speed < 2.0 && speed > 0.0 {
        v *= 2.0 / speed;
    }
    v
}

pub fn motion_state(i: usize) -> (Vec3, Quat, Vec3, Vec3) {
    let mut rng = crate::harness::Rng::new(i as u64 + 1);
    let position = Vec3::new(
        rng.range(-500.0, 500.0),
        rng.range(0.0, 50.0),
        rng.range(-500.0, 500.0),
    );
    let linear = Vec3::new(
        rng.range(-5.0, 5.0),
        rng.range(-1.0, 1.0),
        rng.range(-5.0, 5.0),
    );
    let angular = Vec3::new(
        rng.range(-1.0, 1.0),
        rng.range(-1.0, 1.0),
        rng.range(-1.0, 1.0),
    );
    (position, Quat::IDENTITY, linear, angular)
}
