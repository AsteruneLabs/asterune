//! Octahedral maps: a sphere of directions folded onto a square, as each probe
//! keeps its light and its view distances. The GPU reads them bilinearly, so
//! each tile carries a one-texel border copied from the opposite edge of the
//! fold (DDGI's border rule), and the encoding here must match
//! `shaders/light_probes.wgsl`.

use glam::{Vec2, Vec3};

pub const IRRADIANCE_INTERIOR: u32 = 6;
pub const IRRADIANCE_TILE: u32 = IRRADIANCE_INTERIOR + 2;
pub const VISIBILITY_INTERIOR: u32 = 8;
pub const VISIBILITY_TILE: u32 = VISIBILITY_INTERIOR + 2;

fn sign_not_zero(value: Vec2) -> Vec2 {
    Vec2::new(
        if value.x >= 0.0 { 1.0 } else { -1.0 },
        if value.y >= 0.0 { 1.0 } else { -1.0 },
    )
}

pub fn oct_encode(direction: Vec3) -> Vec2 {
    let length = direction.x.abs() + direction.y.abs() + direction.z.abs();
    if length <= 0.0 {
        return Vec2::ZERO;
    }
    let mut point = Vec2::new(direction.x, direction.y) / length;
    if direction.z < 0.0 {
        point = (Vec2::ONE - Vec2::new(point.y.abs(), point.x.abs())) * sign_not_zero(point);
    }
    point
}

pub fn oct_decode(point: Vec2) -> Vec3 {
    let mut direction = Vec3::new(point.x, point.y, 1.0 - point.x.abs() - point.y.abs());
    if direction.z < 0.0 {
        let folded =
            (Vec2::ONE - Vec2::new(direction.y.abs(), direction.x.abs())) * sign_not_zero(point);
        direction.x = folded.x;
        direction.y = folded.y;
    }
    direction.normalize_or(Vec3::Z)
}

pub fn border_source(x: u32, y: u32, interior: u32) -> (u32, u32) {
    let inside = |value: u32| (1..=interior).contains(&value);
    let mirror = |value: u32| interior - value;
    match (inside(x), inside(y)) {
        (true, true) => (x - 1, y - 1),
        (true, false) => (mirror(x), if y == 0 { 0 } else { interior - 1 }),
        (false, true) => (if x == 0 { 0 } else { interior - 1 }, mirror(y)),
        (false, false) => match (x == 0, y == 0) {
            (true, true) => (interior - 1, interior - 1),
            (false, true) => (0, interior - 1),
            (true, false) => (interior - 1, 0),
            (false, false) => (0, 0),
        },
    }
}

pub fn texel_direction(x: u32, y: u32, interior: u32) -> Vec3 {
    let point = (Vec2::new(x as f32, y as f32) + 0.5) / interior as f32 * 2.0 - 1.0;
    oct_decode(point)
}
