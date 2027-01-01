use std::collections::HashSet;
use std::num::NonZeroUsize;

use glam::{Quat, Vec3};
use rapier3d::prelude::*;

use crate::instance::{InstanceArena, InstanceId, JointComponent, JointKind};
use crate::physics::bodies::isometry;
use crate::physics::constants::{MAX_BODY_SPEED, MAX_BODY_SPIN, PHYSICS_DT, WORLD_BOUND};
use crate::physics::constraints::{ConstraintBinding, PartLinkBinding};
use crate::physics::contacts::{ContactHooks, ImpactCollector};
use crate::physics::types::{
    ContactGeometry, EntryKind, JointEntry, PartContactEvent, PhysicsWorld,
};
use crate::physics::workers;
use crate::world::{CollisionGroups, SimulationAuthority};

const STILL_STEPS: u32 = 2;

impl PhysicsWorld {
    pub(super) fn disturb(&mut self) {
        self.still_steps = 0;
    }

    pub(crate) fn has_body(&self, part_id: u64) -> bool {
        self.entries.contains_key(&part_id)
    }

    pub(crate) fn body_state(&self, part_id: u64) -> Option<asterune_runtime::physics::BodyState> {
        use asterune_runtime::physics::BodyState;
        let body = &self.bodies[self.entries.get(&part_id)?.body?];
        Some(if body.is_fixed() {
            BodyState::Fixed
        } else if body.is_kinematic() {
            BodyState::Kinematic
        } else if body.is_sleeping() {
            BodyState::Asleep
        } else {
            BodyState::Awake
        })
    }

    pub(crate) fn body_count(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn sleeping_body_count(&self) -> usize {
        self.dynamic_entries
            .iter()
            .filter(|(_, body)| self.bodies.get(*body).is_some_and(RigidBody::is_sleeping))
            .count()
    }

    pub(crate) fn drain_water_impacts(&mut self) -> Vec<(Vec3, f32)> {
        std::mem::take(&mut self.water_impacts)
    }

    pub(crate) fn drain_contact_events(&mut self) -> Vec<PartContactEvent> {
        std::mem::take(&mut self.contact_events)
    }

    pub(crate) fn contact_geometry(&self, first: u64, second: u64) -> Option<ContactGeometry> {
        let key = (first.min(second), first.max(second));
        self.active_contacts
            .binary_search_by_key(&key, |(key, _)| *key)
            .ok()
            .map(|index| self.active_contacts[index].1)
    }

    pub(crate) fn step(
        &mut self,
        scene: &asterune_runtime::physics::PhysicsScene,
        instances: &mut InstanceArena,
        gravity: f32,
        elapsed: f32,
        joints: &[(InstanceId, JointComponent)],
        changed_joints: &[usize],
        joints_rebuilt: bool,
        constraints: &[ConstraintBinding],
        links: &[PartLinkBinding],
        collision: &CollisionGroups,
        authority: SimulationAuthority,
    ) {
        if self.scene_revision != Some(scene.revision())
            || !self.queued_impulses.is_empty()
            || joints_rebuilt
            || !changed_joints.is_empty()
            || self.ground_changed()
        {
            self.disturb();
        }
        let track_impacts = !instances
            .builtin_ids(crate::instance::object::ComponentKind::Destructible)
            .is_empty();
        self.set_track_impacts(track_impacts);
        self.sync_scene(scene, collision, authority);
        self.refresh_entry_lists();
        self.sync_collision_groups(collision);
        self.sync_joints(joints, changed_joints, joints_rebuilt);
        self.sync_constraints(constraints, links);
        self.pin_remote_bodies();

        self.refresh_body_set();
        self.apply_queued_impulses();
        self.accumulator = (self.accumulator + elapsed.max(0.0)).min(0.25);
        let parameters = IntegrationParameters {
            dt: PHYSICS_DT,
            length_unit: 1.0,
            num_solver_iterations: NonZeroUsize::new(usize::from(self.tuning.solver_iterations))
                .unwrap_or(NonZeroUsize::MIN),
            num_additional_friction_iterations: 4,
            max_ccd_substeps: usize::from(self.tuning.max_ccd_substeps.max(1)),
            ..IntegrationParameters::default()
        };
        let gravity_vector = self.gravity_vector;
        let substeps = ((self.accumulator + f32::EPSILON) / PHYSICS_DT) as u32;
        let acted_on = !self.kinematic_targets.is_empty()
            || !self.driven_constraints.is_empty()
            || !self.gravity_fields.is_empty()
            || !self.field_bodies.is_empty()
            || !self.water_regions.is_empty()
            || !self.water_submersion.is_empty()
            || constraints
                .iter()
                .any(|constraint| constraint.component.is_force() && constraint.active());
        if substeps > 0 && (acted_on || self.still_steps < STILL_STEPS) {
            workers::run(|| {
                for remaining in (1..=substeps).rev() {
                    for &(handle, target) in self.kinematic_targets.values() {
                        let Some(body) = self.bodies.get_mut(handle) else {
                            continue;
                        };
                        let next = if remaining == 1 {
                            target
                        } else {
                            body.position()
                                .try_lerp_slerp(&target, 1.0 / remaining as f32, f32::EPSILON)
                                .unwrap_or(target)
                        };
                        body.set_next_kinematic_position(next);
                    }
                    self.clear_forces();
                    self.apply_gravity_fields();
                    self.apply_buoyancy(gravity);
                    self.apply_constraint_forces(constraints);
                    self.advance_winches(PHYSICS_DT);
                    self.advance_servos();
                    self.contain_runaway_bodies();
                    self.place_ground(PHYSICS_DT);
                    let hooks = ContactHooks;
                    if self.track_impacts {
                        let impacts =
                            ImpactCollector::with_buffer(std::mem::take(&mut self.impact_hits));
                        self.pipeline.step(
                            &vector![gravity_vector.x, gravity_vector.y, gravity_vector.z],
                            &parameters,
                            &mut self.islands,
                            &mut self.broad_phase,
                            &mut self.narrow_phase,
                            &mut self.bodies,
                            &mut self.colliders,
                            &mut self.impulse_joints,
                            &mut self.multibody_joints,
                            &mut self.ccd,
                            None,
                            &hooks,
                            &impacts,
                        );
                        self.record_impacts(impacts);
                    } else {
                        self.pipeline.step(
                            &vector![gravity_vector.x, gravity_vector.y, gravity_vector.z],
                            &parameters,
                            &mut self.islands,
                            &mut self.broad_phase,
                            &mut self.narrow_phase,
                            &mut self.bodies,
                            &mut self.colliders,
                            &mut self.impulse_joints,
                            &mut self.multibody_joints,
                            &mut self.ccd,
                            None,
                            &hooks,
                            &(),
                        );
                        self.fresh_parts.clear();
                    }
                    self.capture_contacts();
                }
            });
            let active = !self.islands.active_dynamic_bodies().is_empty()
                || !self.islands.active_kinematic_bodies().is_empty();
            self.still_steps = if active {
                0
            } else {
                self.still_steps.saturating_add(1)
            };
        }
        if substeps > 0 {
            self.accumulator -= substeps as f32 * PHYSICS_DT;
            self.kinematic_targets.clear();
            self.motion.from.clear();
            self.motion.substeps = substeps;
        }

        for index in 0..self.loose_entries.len() {
            let id = self.loose_entries[index];
            let Some(entry) = self.entries.get_mut(&id) else {
                continue;
            };
            if entry.synced.remote {
                continue;
            }
            if entry.synced.kind != EntryKind::Dynamic {
                continue;
            }
            let Some(body) = entry.body.map(|body| &self.bodies[body]) else {
                continue;
            };
            let translation = body.translation();
            let rotation = body.rotation().quaternion();
            let position = Vec3::new(translation.x, translation.y, translation.z);
            let orientation = Quat::from_xyzw(rotation.i, rotation.j, rotation.k, rotation.w);
            let velocity = body.linvel();
            let velocity = Vec3::new(velocity.x, velocity.y, velocity.z);
            let angular = body.angvel();
            let rot_velocity = Vec3::new(angular.x, angular.y, angular.z);
            if entry.synced.position == position
                && entry.synced.rotation == orientation
                && entry.synced.velocity == velocity
                && entry.synced.rot_velocity == rot_velocity
            {
                continue;
            }
            if substeps > 0 {
                self.motion
                    .from
                    .insert(id, (entry.synced.position, entry.synced.rotation));
            }
            instances.set_body_motion(
                id,
                crate::instance::object::Pose::new(position, orientation),
                velocity,
                rot_velocity,
            );
            entry.synced.position = position;
            entry.synced.rotation = orientation;
            entry.synced.velocity = velocity;
            entry.synced.rot_velocity = rot_velocity;
        }
    }

    fn contain_runaway_bodies(&mut self) {
        for &handle in self.islands.active_dynamic_bodies() {
            let Some(body) = self.bodies.get_mut(handle) else {
                continue;
            };
            let translation = *body.translation();
            let linvel = *body.linvel();
            let angvel = *body.angvel();
            let finite = translation
                .iter()
                .chain(linvel.iter())
                .chain(angvel.iter())
                .all(|v| v.is_finite());
            let escaped = !finite || translation.iter().any(|v| v.abs() > WORLD_BOUND);
            let too_fast =
                !finite || linvel.norm() > MAX_BODY_SPEED || angvel.norm() > MAX_BODY_SPIN;
            if !escaped && !too_fast {
                continue;
            }
            if escaped {
                let id = body.user_data as u64;
                body.set_linvel(vector![0.0, 0.0, 0.0], false);
                body.set_angvel(vector![0.0, 0.0, 0.0], false);
                let restored = self
                    .entries
                    .get(&id)
                    .map(|entry| entry.synced.position)
                    .filter(|position| {
                        position.is_finite() && position.abs().max_element() <= WORLD_BOUND
                    })
                    .unwrap_or(Vec3::ZERO);
                if let Some(body) = self.bodies.get_mut(handle) {
                    body.set_position(isometry(restored, Quat::IDENTITY), false);
                }
                continue;
            }
            let linear = linvel.norm();
            if linear > MAX_BODY_SPEED {
                body.set_linvel(linvel * (MAX_BODY_SPEED / linear), false);
            }
            let spin = angvel.norm();
            if spin > MAX_BODY_SPIN {
                body.set_angvel(angvel * (MAX_BODY_SPIN / spin), false);
            }
        }
    }

    fn sync_collision_groups(&mut self, collision: &CollisionGroups) {
        if self.collision_revision == collision.revision() {
            return;
        }
        self.disturb();
        for entry in self.entries.values() {
            for (_, collider, group) in &entry.colliders {
                let groups = crate::physics::interaction_for(collision, group);
                self.colliders[*collider].set_collision_groups(groups);
            }
        }
        self.collision_revision = collision.revision();
    }

    fn sync_joints(
        &mut self,
        joints: &[(InstanceId, JointComponent)],
        changed: &[usize],
        rebuilt: bool,
    ) {
        if joints.is_empty() && self.joint_entries.is_empty() {
            return;
        }
        let full = rebuilt || self.bodies_rebuilt;
        self.bodies_rebuilt = false;
        if !full && changed.is_empty() {
            return;
        }
        if full {
            let live: HashSet<_> = joints
                .iter()
                .filter(|(_, joint)| joint.enabled)
                .map(|(id, _)| *id)
                .collect();
            let stale: Vec<_> = self
                .joint_entries
                .keys()
                .filter(|id| !live.contains(id))
                .copied()
                .collect();
            for id in stale {
                if let Some(entry) = self.joint_entries.remove(&id) {
                    self.impulse_joints.remove(entry.handle, true);
                }
            }
        }
        let visit: Vec<usize> = if full {
            (0..joints.len()).collect()
        } else {
            changed.to_vec()
        };
        for index in visit {
            let (id, joint) = &joints[index];
            if self.joint_entries.get(id).is_some_and(|entry| {
                entry.state == *joint && self.impulse_joints.get(entry.handle).is_some()
            }) {
                continue;
            }
            if let Some(entry) = self.joint_entries.remove(id) {
                self.impulse_joints.remove(entry.handle, true);
            }
            let (Some(object0), Some(object1)) = (joint.object0, joint.object1) else {
                continue;
            };
            let (Some(body0), Some(body1)) = (self.joint_body(object0), self.joint_body(object1))
            else {
                continue;
            };
            let c0 = isometry(joint.c0_position, joint.c0_rotation);
            let c1 = isometry(joint.c1_position, joint.c1_rotation);
            let data: GenericJoint = match joint.kind {
                JointKind::Motor6D => {
                    let pose = isometry(joint.transform_position, joint.transform_rotation);
                    GenericJointBuilder::new(JointAxesMask::LOCKED_FIXED_AXES)
                        .local_frame1(c0)
                        .local_frame2(c1 * pose.inverse())
                        .contacts_enabled(false)
                        .build()
                }
                JointKind::Socket => GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES)
                    .local_frame1(c0)
                    .local_frame2(c1)
                    .contacts_enabled(false)
                    .build(),
            };
            let handle = self.impulse_joints.insert(body0, body1, data, true);
            self.joint_entries.insert(
                *id,
                JointEntry {
                    handle,
                    state: joint.clone(),
                },
            );
        }
    }
}
