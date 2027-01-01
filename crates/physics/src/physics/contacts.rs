use rapier3d::prelude::*;

use crate::enums::PhysicalProperties;

pub(super) struct ContactHooks;

pub(super) fn rig_user_data(body: u64) -> u128 {
    RIG_MARK | u128::from(body)
}

const RIG_MARK: u128 = 1 << 127;

fn rig_of(collider: &Collider) -> Option<u128> {
    (collider
        .active_hooks()
        .contains(ActiveHooks::FILTER_INTERSECTION_PAIR)
        && collider.user_data & RIG_MARK != 0)
        .then_some(collider.user_data)
}

impl PhysicsHooks for ContactHooks {
    /// The parts of one body (a Movement's rig) do not touch each other.
    fn filter_intersection_pair(&self, context: &PairFilterContext) -> bool {
        let first = rig_of(&context.colliders[context.collider1]);
        first.is_none() || first != rig_of(&context.colliders[context.collider2])
    }

    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        let first = decode_contact_properties(context.colliders[context.collider1].user_data);
        let second = decode_contact_properties(context.colliders[context.collider2].user_data);
        let friction = weighted_average(
            first.friction_weight,
            first.friction,
            second.friction_weight,
            second.friction,
        );
        let restitution = weighted_average(
            first.elasticity_weight,
            first.elasticity,
            second.elasticity_weight,
            second.elasticity,
        );
        for contact in context.solver_contacts.iter_mut() {
            contact.friction = friction;
            contact.restitution = restitution;
        }
    }
}

pub(super) fn encode_contact_properties(properties: PhysicalProperties) -> u128 {
    u128::from(properties.friction.to_bits())
        | (u128::from(properties.elasticity.to_bits()) << 32)
        | (u128::from(properties.friction_weight.to_bits()) << 64)
        | (u128::from(properties.elasticity_weight.to_bits()) << 96)
}

struct ContactProperties {
    friction: f32,
    elasticity: f32,
    friction_weight: f32,
    elasticity_weight: f32,
}

fn decode_contact_properties(encoded: u128) -> ContactProperties {
    ContactProperties {
        friction: f32::from_bits(encoded as u32),
        elasticity: f32::from_bits((encoded >> 32) as u32),
        friction_weight: f32::from_bits((encoded >> 64) as u32),
        elasticity_weight: f32::from_bits((encoded >> 96) as u32),
    }
}

fn weighted_average(first_weight: f32, first: f32, second_weight: f32, second: f32) -> f32 {
    let total = first_weight + second_weight;
    if total > 0.0 {
        (first_weight * first + second_weight * second) / total
    } else {
        0.0
    }
}

#[derive(Default)]
pub(super) struct ImpactCollector {
    pub(super) hits: std::sync::Mutex<Vec<(ColliderHandle, ColliderHandle, f32, glam::Vec3)>>,
}

impl ImpactCollector {
    pub(super) fn with_buffer(
        mut buffer: Vec<(ColliderHandle, ColliderHandle, f32, glam::Vec3)>,
    ) -> Self {
        buffer.clear();
        Self {
            hits: std::sync::Mutex::new(buffer),
        }
    }
}

pub(super) fn impact_force_threshold() -> f32 {
    asterune_runtime::physics::IMPACT_FLOOR / crate::physics::constants::PHYSICS_DT
}

impl EventHandler for ImpactCollector {
    fn handle_collision_event(
        &self,
        _: &RigidBodySet,
        _: &ColliderSet,
        _: CollisionEvent,
        _: Option<&ContactPair>,
    ) {
    }

    fn handle_contact_force_event(
        &self,
        dt: Real,
        _: &RigidBodySet,
        _: &ColliderSet,
        pair: &ContactPair,
        total_force_magnitude: Real,
    ) {
        let mut position = glam::Vec3::ZERO;
        let mut points = 0.0;
        for manifold in &pair.manifolds {
            for contact in &manifold.data.solver_contacts {
                position += glam::Vec3::new(contact.point.x, contact.point.y, contact.point.z);
                points += 1.0;
            }
        }
        if points > 0.0 {
            position /= points;
        }
        if let Ok(mut hits) = self.hits.lock() {
            hits.push((
                pair.collider1,
                pair.collider2,
                total_force_magnitude * dt,
                position,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_contact_properties, encode_contact_properties, weighted_average};
    use crate::enums::material_physical_properties;

    #[test]
    fn contact_coefficients_weighted_average() {
        assert!((weighted_average(3.0, 0.02, 1.0, 0.7) - 0.19).abs() < 1e-6);
        assert_eq!(weighted_average(0.0, 1.0, 0.0, 1.0), 0.0);
    }

    #[test]
    fn collider_user_data_preserves_contact_properties() {
        for material in 0..20 {
            let expected = material_physical_properties(material);
            let actual = decode_contact_properties(encode_contact_properties(expected));
            assert_eq!(actual.friction, expected.friction);
            assert_eq!(actual.elasticity, expected.elasticity);
            assert_eq!(actual.friction_weight, expected.friction_weight);
            assert_eq!(actual.elasticity_weight, expected.elasticity_weight);
        }
    }
}
