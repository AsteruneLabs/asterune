use glam::{Quat, Vec3};

pub use crate::enums::{GRAVITY_FALLOFFS, GRAVITY_FIELD_SHAPES};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GravityFieldSample {
    pub center: Vec3,
    pub rotation: Quat,
    pub half_extents: Vec3,
    pub field: GravityFieldSampleSettings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GravityFieldSampleSettings {
    pub shape: u8,
    pub strength: f32,
    pub radius: f32,
    pub direction: Vec3,
    pub falloff: u8,
    pub priority: i32,
    pub additive: bool,
}

impl GravityFieldSample {
    pub fn pull_at(&self, point: Vec3) -> Option<Vec3> {
        let settings = &self.field;
        match settings.shape {
            1 => {
                let local = self.rotation.inverse() * (point - self.center);
                let inside = local.abs().cmple(self.half_extents).all();
                inside.then(|| self.rotation * settings.direction * settings.strength)
            }
            _ => {
                let to_center = self.center - point;
                let distance = to_center.length();
                if distance > settings.radius {
                    return None;
                }
                if distance <= 1e-4 {
                    return Some(Vec3::ZERO);
                }
                let surface = self.half_extents.max_element().max(1e-3);
                let scale = match settings.falloff {
                    1 => 1.0 - distance / settings.radius.max(1e-3),
                    2 => (surface / distance).powi(2).min(1.0),
                    _ => 1.0,
                };
                Some(to_center / distance * settings.strength * scale)
            }
        }
    }
}

pub fn gravity_at(world_gravity: Vec3, fields: &[GravityFieldSample], point: Vec3) -> Vec3 {
    if fields.is_empty() {
        return world_gravity;
    }
    let mut base: Option<(i32, f32, Vec3)> = None;
    let mut extra = Vec3::ZERO;
    for sample in fields {
        let Some(pull) = sample.pull_at(point) else {
            continue;
        };
        if sample.field.additive {
            extra += pull;
            continue;
        }
        let distance = sample.center.distance_squared(point);
        let better = match base {
            None => true,
            Some((priority, nearest, _)) => {
                sample.field.priority > priority
                    || (sample.field.priority == priority && distance < nearest)
            }
        };
        if better {
            base = Some((sample.field.priority, distance, pull));
        }
    }
    base.map_or(world_gravity, |(_, _, pull)| pull) + extra
}

pub use crate::enums::{COLLIDER_SHAPES, COLLISION_FIDELITIES};
