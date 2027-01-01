use glam::Vec3;

use crate::instance;
use crate::instance::{GravityFieldSample, GravityFieldSampleSettings, InstanceId};
use crate::world::model::World;
use crate::world::motor::Mover;

impl World {
    pub fn world_gravity(&self) -> Vec3 {
        self.gravity_direction.normalize_or(Vec3::NEG_Y) * self.gravity
    }

    pub fn gravity_field_samples(&self) -> Vec<GravityFieldSample> {
        self.instances()
            .builtin_ids(crate::instance::object::ComponentKind::GravityField)
            .iter()
            .filter_map(|id| self.gravity_field_sample(*id))
            .collect()
    }

    pub fn gravity_field_sample(&self, id: InstanceId) -> Option<GravityFieldSample> {
        let object = self.world_object(id)?;
        let field = object.gravity_field().filter(|field| field.enabled)?;
        let pose = self.world_pose(id)?;
        Some(GravityFieldSample {
            center: pose.position,
            rotation: pose.rotation,
            half_extents: object.size() * 0.5,
            field: GravityFieldSampleSettings {
                shape: field.shape,
                strength: field.strength,
                radius: field.radius,
                direction: Vec3::from_array(field.direction).normalize_or(Vec3::NEG_Y),
                falloff: field.falloff,
                priority: field.priority,
                additive: field.additive,
            },
        })
    }

    pub fn gravity_at(&self, point: Vec3) -> Vec3 {
        instance::gravity_at(self.world_gravity(), &self.gravity_field_samples(), point)
    }

    pub fn orient_motor(&self, motor: &mut Mover, up_override: Option<Vec3>) {
        let center = motor.body_center_world(motor.position);
        let gravity = self.gravity_at(center);
        let magnitude = gravity.length();
        motor.gravity = Some(magnitude);
        motor.up = match up_override.filter(|up| up.is_finite() && up.length_squared() > 1e-6) {
            Some(up) => up.normalize(),
            None if magnitude > 1e-4 => -gravity / magnitude,
            None => motor.up,
        };
    }
}
