use glam::Vec3;
use rapier3d::prelude::*;

use crate::physics::ContactGeometry;
use crate::physics::types::PhysicsWorld;
use asterune_runtime::physics::data::QueuedImpulse;

fn vector(value: Vec3) -> Vector<f32> {
    vector![value.x, value.y, value.z]
}

impl PhysicsWorld {
    pub(crate) fn queue_impulse(&mut self, impulse: QueuedImpulse) {
        if impulse.linear.is_finite()
            && impulse.angular.is_finite()
            && impulse.at.is_none_or(Vec3::is_finite)
        {
            self.queued_impulses.push(impulse);
        }
    }

    pub(super) fn apply_queued_impulses(&mut self) {
        for impulse in std::mem::take(&mut self.queued_impulses) {
            let Some(entry) = self.entries.get(&impulse.part) else {
                continue;
            };
            if entry.synced.remote || entry.synced.anchored() {
                continue;
            }
            let Some(body) = entry.body.and_then(|body| self.bodies.get_mut(body)) else {
                continue;
            };
            if !body.is_dynamic() {
                continue;
            }
            if impulse.linear != Vec3::ZERO {
                match impulse.at {
                    Some(at) => body.apply_impulse_at_point(
                        vector(impulse.linear),
                        point![at.x, at.y, at.z],
                        true,
                    ),
                    None => body.apply_impulse(vector(impulse.linear), true),
                }
            }
            if impulse.angular != Vec3::ZERO {
                body.apply_torque_impulse(vector(impulse.angular), true);
            }
        }
    }

    pub(crate) fn velocity_at_point(&self, part: u64, point: Vec3) -> Option<Vec3> {
        let entry = self.entries.get(&part)?;
        let body = self.bodies.get(entry.body?)?;
        let velocity = body.velocity_at_point(&point![point.x, point.y, point.z]);
        Some(Vec3::new(velocity.x, velocity.y, velocity.z))
    }

    pub(crate) fn contacts_of(&self, part: u64) -> Vec<ContactGeometry> {
        self.active_contacts
            .iter()
            .map(|(_, contact)| contact)
            .filter(|contact| contact.object0 == part || contact.object1 == part)
            .map(|contact| contact.seen_from(part))
            .collect()
    }
}
