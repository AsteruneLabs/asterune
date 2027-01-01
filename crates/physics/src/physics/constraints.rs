use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use rapier3d::prelude::*;

use crate::instance::{
    ActuatorType, AlignMode, ConstraintActuator, ConstraintBody, ConstraintComponent,
    ConstraintFrame, InstanceId, OrientationAlignType, PartLinkKind, VelocityMode,
};
use crate::physics::bodies::isometry;
use crate::physics::constants::PHYSICS_DT;
use crate::physics::types::PhysicsWorld;
pub(crate) use asterune_runtime::physics::data::{
    ConstraintBinding, ConstraintReading, PartLinkBinding,
};

fn is_rigid_align(component: &ConstraintComponent) -> bool {
    matches!(
        component.body,
        ConstraintBody::AlignPosition {
            rigidity_enabled: true,
            ..
        } | ConstraintBody::AlignOrientation {
            rigidity_enabled: true,
            ..
        }
    )
}

const GROUND_PART: InstanceId = 0;

pub(crate) struct ConstraintEntry {
    pub handle: ImpulseJointHandle,
    pub definition: ConstraintDefinition,
    pub winch_length: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ConstraintDefinition {
    Constraint {
        component: ConstraintComponent,
        object0: InstanceId,
        object1: InstanceId,
        frame0: (Vec3, Quat),
        frame1: (Vec3, Quat),
    },
    Link {
        kind: PartLinkKind,
        object0: InstanceId,
        object1: InstanceId,
        offset: (Vec3, Quat),
    },
}

fn radians(degrees: f32) -> f32 {
    degrees.to_radians()
}

fn finite_force(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        1.0e9
    }
}

fn cap(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        f32::INFINITY
    }
}

fn effective_linear_mass(body0: &RigidBody, body1: &RigidBody) -> f32 {
    let inverse = |body: &RigidBody| {
        if body.is_dynamic() {
            let inv = body.mass_properties().effective_inv_mass;
            inv.x.max(inv.y).max(inv.z)
        } else {
            0.0
        }
    };
    let total = inverse(body0) + inverse(body1);
    if total > 0.0 {
        1.0 / total
    } else {
        f32::INFINITY
    }
}

fn world_inverse_inertia(body: &RigidBody) -> rapier3d::na::Matrix3<f32> {
    let s = body.mass_properties().effective_world_inv_inertia_sqrt;
    let sqrt = rapier3d::na::Matrix3::new(
        s.m11, s.m12, s.m13, s.m12, s.m22, s.m23, s.m13, s.m23, s.m33,
    );
    sqrt * sqrt
}

fn effective_angular_mass(body0: &RigidBody, body1: &RigidBody, axis: Vec3) -> f32 {
    let axis = axis.normalize_or_zero();
    if axis == Vec3::ZERO {
        return f32::INFINITY;
    }
    let along = |body: &RigidBody| {
        if !body.is_dynamic() {
            return 0.0;
        }
        let a = vector![axis.x, axis.y, axis.z];
        let rotated = world_inverse_inertia(body) * a;
        a.dot(&rotated).max(0.0)
    };
    let total = along(body0) + along(body1);
    if total > 0.0 {
        1.0 / total
    } else {
        f32::INFINITY
    }
}

fn torque_for_angular_delta(body: &RigidBody, delta: Vec3, dt: f32) -> Vec3 {
    let inertia = body.mass_properties().effective_angular_inertia();
    let scaled = inertia * vector![delta.x, delta.y, delta.z];
    Vec3::new(scaled.x, scaled.y, scaled.z) / dt
}

fn is_driven(definition: &ConstraintDefinition) -> bool {
    let ConstraintDefinition::Constraint { component, .. } = definition else {
        return false;
    };
    let servo = |actuator: &ConstraintActuator| actuator.actuator_type == ActuatorType::Servo;
    match &component.body {
        ConstraintBody::Rope { winch_enabled, .. } => *winch_enabled,
        ConstraintBody::Hinge { actuator, .. } | ConstraintBody::Prismatic { actuator, .. } => {
            servo(actuator)
        }
        ConstraintBody::Cylindrical {
            slide_actuator,
            angular_actuator,
            ..
        } => servo(slide_actuator) || servo(angular_actuator),
        _ => false,
    }
}

impl PhysicsWorld {
    pub(crate) fn sync_constraints(
        &mut self,
        constraints: &[ConstraintBinding],
        links: &[PartLinkBinding],
    ) {
        if constraints.is_empty() && links.is_empty() && self.constraint_entries.is_empty() {
            return;
        }

        let mut wanted: Vec<(InstanceId, ConstraintDefinition)> =
            Vec::with_capacity(constraints.len() + links.len());
        for binding in constraints {
            if !binding.active() {
                continue;
            }
            let rigid_align = is_rigid_align(&binding.component);
            if binding.component.is_force() && !rigid_align {
                continue;
            }
            let Some(object0) = binding.object0 else {
                continue;
            };
            let one_attachment = matches!(
                binding.component.body,
                ConstraintBody::AlignPosition {
                    mode: AlignMode::OneAttachment,
                    ..
                } | ConstraintBody::AlignOrientation {
                    mode: AlignMode::OneAttachment,
                    ..
                }
            );
            let object1 = if rigid_align && one_attachment {
                GROUND_PART
            } else {
                match binding.object1 {
                    Some(object1) => object1,
                    None => continue,
                }
            };
            wanted.push((
                binding.id,
                ConstraintDefinition::Constraint {
                    component: binding.component,
                    object0,
                    object1,
                    frame0: binding.frame0,
                    frame1: binding.frame1,
                },
            ));
        }
        for link in links {
            wanted.push((
                link.id,
                ConstraintDefinition::Link {
                    kind: link.kind,
                    object0: link.object0,
                    object1: link.object1,
                    offset: link.offset,
                },
            ));
        }
        wanted.reverse();
        wanted.sort_by_key(|(id, _)| *id);
        wanted.dedup_by_key(|(id, _)| *id);
        let wanted_of = |id: &InstanceId| {
            wanted
                .binary_search_by_key(id, |(wanted, _)| *wanted)
                .ok()
                .map(|index| &wanted[index].1)
        };

        let mut stale: Vec<InstanceId> = self
            .constraint_entries
            .iter()
            .filter(|(id, entry)| {
                wanted_of(id) != Some(&entry.definition)
                    || self.impulse_joints.get(entry.handle).is_none()
            })
            .map(|(id, _)| *id)
            .collect();
        stale.sort_unstable();
        let mut changed = !stale.is_empty();
        let mut winch_lengths: BTreeMap<InstanceId, f32> = BTreeMap::new();
        for id in stale {
            if let Some(entry) = self.constraint_entries.remove(&id) {
                if let Some(length) = entry.winch_length {
                    winch_lengths.insert(id, length);
                }
                self.impulse_joints.remove(entry.handle, true);
            }
        }

        for (id, definition) in wanted {
            if self.constraint_entries.contains_key(&id) {
                continue;
            }
            let (object0, object1) = match &definition {
                ConstraintDefinition::Constraint {
                    object0, object1, ..
                } => (*object0, *object1),
                ConstraintDefinition::Link {
                    object0, object1, ..
                } => (*object0, *object1),
            };
            let mut body_of = |part: InstanceId| {
                if part == GROUND_PART {
                    Some(self.anchor)
                } else {
                    self.joint_body(part)
                }
            };
            let (Some(body0), Some(body1)) = (body_of(object0), body_of(object1)) else {
                continue;
            };
            let winch_length = match &definition {
                ConstraintDefinition::Constraint {
                    component:
                        ConstraintComponent {
                            body:
                                ConstraintBody::Rope {
                                    winch_enabled: true,
                                    length,
                                    ..
                                },
                            ..
                        },
                    ..
                } => Some(winch_lengths.get(&id).copied().unwrap_or(length.max(0.0))),
                _ => None,
            };
            let Some(data) = build_constraint_joint(
                &definition,
                &self.bodies[body0],
                &self.bodies[body1],
                winch_length,
            ) else {
                continue;
            };
            let handle = self.impulse_joints.insert(body0, body1, data, true);
            self.constraint_entries.insert(
                id,
                ConstraintEntry {
                    handle,
                    definition,
                    winch_length,
                },
            );
            changed = true;
        }
        if changed {
            self.disturb();
            self.driven_constraints = self
                .constraint_entries
                .iter()
                .filter(|(_, entry)| is_driven(&entry.definition))
                .map(|(id, _)| *id)
                .collect();
            self.driven_constraints.sort_unstable();
        }
    }

    pub(super) fn advance_servos(&mut self) {
        for id in &self.driven_constraints {
            let Some(entry) = self.constraint_entries.get(id) else {
                continue;
            };
            let ConstraintDefinition::Constraint {
                component,
                frame0,
                frame1,
                ..
            } = &entry.definition
            else {
                continue;
            };
            let servos: [(Option<&ConstraintActuator>, JointAxis, bool); 2] = match &component.body
            {
                ConstraintBody::Hinge { actuator, .. } => [
                    (Some(actuator), JointAxis::AngX, true),
                    (None, JointAxis::AngX, true),
                ],
                ConstraintBody::Prismatic { actuator, .. } => [
                    (Some(actuator), JointAxis::LinX, false),
                    (None, JointAxis::LinX, false),
                ],
                ConstraintBody::Cylindrical {
                    slide_actuator,
                    angular_actuator,
                    ..
                } => [
                    (Some(slide_actuator), JointAxis::LinX, false),
                    (Some(angular_actuator), JointAxis::AngX, true),
                ],
                _ => continue,
            };
            if !servos.iter().any(|(actuator, _, _)| {
                actuator.is_some_and(|actuator| actuator.actuator_type == ActuatorType::Servo)
            }) {
                continue;
            }
            let Some(joint) = self.impulse_joints.get(entry.handle) else {
                continue;
            };
            let (Some(body0), Some(body1)) =
                (self.bodies.get(joint.body1), self.bodies.get(joint.body2))
            else {
                continue;
            };
            let (position0, rotation0) = world_frame(body0.position(), *frame0);
            let (position1, rotation1) = world_frame(body1.position(), *frame1);
            let angle = twist_about_x((rotation0.inverse() * rotation1).normalize());
            let slide = (position1 - position0).dot(rotation0 * Vec3::X);
            let mut velocities = [None, None];
            for (index, (actuator, _, angular)) in servos.iter().enumerate() {
                let Some(actuator) = actuator.filter(|a| a.actuator_type == ActuatorType::Servo)
                else {
                    continue;
                };
                let (target, current) = if *angular {
                    (radians(actuator.target), angle)
                } else {
                    (actuator.target, slide)
                };
                let mut error = target - current;
                if *angular {
                    error = (error + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                        - std::f32::consts::PI;
                }
                let speed = actuator.speed.max(0.0);
                velocities[index] = Some((error * SERVO_GAIN).clamp(-speed, speed));
            }
            let Some(joint) = self.impulse_joints.get_mut(entry.handle, false) else {
                continue;
            };
            for ((_, axis, _), velocity) in servos.iter().zip(velocities) {
                if let Some(velocity) = velocity {
                    joint.data.set_motor_velocity(*axis, velocity, SERVO_DRIVE);
                }
            }
        }
    }

    pub(super) fn advance_winches(&mut self, dt: f32) {
        for id in &self.driven_constraints {
            let Some(entry) = self.constraint_entries.get_mut(id) else {
                continue;
            };
            let ConstraintDefinition::Constraint {
                component:
                    ConstraintComponent {
                        body:
                            ConstraintBody::Rope {
                                winch_enabled: true,
                                winch_target,
                                winch_speed,
                                winch_force,
                                ..
                            },
                        ..
                    },
                frame0,
                frame1,
                ..
            } = &entry.definition
            else {
                continue;
            };
            let Some(length) = entry.winch_length.as_mut() else {
                continue;
            };
            let Some(joint) = self.impulse_joints.get(entry.handle) else {
                continue;
            };
            let (Some(body0), Some(body1)) =
                (self.bodies.get(joint.body1), self.bodies.get(joint.body2))
            else {
                continue;
            };
            let distance = world_frame(body0.position(), *frame0)
                .0
                .distance(world_frame(body1.position(), *frame1).0);
            let target = winch_target.max(0.0);
            let speed = winch_speed.abs();
            let step = speed * dt;
            let previous = *length;
            let rate = if *length > target + 1.0e-4 {
                *length = (*length - step).max(target).max(distance.min(*length));
                -speed
            } else if *length < target - 1.0e-4 {
                *length = (*length + step).min(target);
                speed
            } else {
                0.0
            };
            let Some(joint) = self.impulse_joints.get_mut(entry.handle, false) else {
                continue;
            };
            if *length != previous {
                joint
                    .data
                    .set_limits(JointAxis::LinX, [0.0, length.max(0.001)]);
            }
            let force = finite_force(*winch_force);
            joint
                .data
                .set_motor_velocity(JointAxis::LinX, rate, force * 10.0)
                .set_motor_model(JointAxis::LinX, MotorModel::ForceBased)
                .set_motor_max_force(JointAxis::LinX, force);
        }
    }

    pub(crate) fn apply_constraint_forces(&mut self, constraints: &[ConstraintBinding]) {
        for binding in constraints {
            if !binding.component.is_force() || !binding.active() {
                continue;
            }
            let Some(object0) = binding.object0 else {
                continue;
            };
            let Some(entry) = self.entries.get(&object0) else {
                continue;
            };
            let Some(body_handle) = entry.body else {
                continue;
            };
            if !self.bodies[body_handle].is_dynamic() {
                continue;
            }
            let other_handle = binding
                .object1
                .and_then(|object1| self.entries.get(&object1))
                .and_then(|other| other.body)
                .filter(|handle| self.bodies[*handle].is_dynamic());
            let goal = binding.object1.and_then(|object1| {
                let other = self.entries.get(&object1)?;
                Some(world_frame(&self.entry_pose(other), binding.frame1))
            });
            let self_frame = world_frame(self.bodies[body_handle].position(), binding.frame0);
            match binding.component.body {
                ConstraintBody::VectorForce {
                    force,
                    relative_to,
                    apply_at_center_of_mass,
                } => {
                    let force = orient(force, relative_to, self_frame.1, goal.map(|g| g.1));
                    let body = &mut self.bodies[body_handle];
                    if apply_at_center_of_mass {
                        body.add_force(vector![force.x, force.y, force.z], true);
                    } else {
                        let point = point![self_frame.0.x, self_frame.0.y, self_frame.0.z];
                        body.add_force_at_point(vector![force.x, force.y, force.z], point, true);
                    }
                }
                ConstraintBody::Torque {
                    torque,
                    relative_to,
                } => {
                    let torque = orient(torque, relative_to, self_frame.1, goal.map(|g| g.1));
                    self.bodies[body_handle]
                        .add_torque(vector![torque.x, torque.y, torque.z], true);
                }
                ConstraintBody::LineForce {
                    magnitude,
                    max_force,
                    apply_at_center_of_mass,
                    inverse_square_law,
                } => {
                    let Some((target, _)) = goal else { continue };
                    let delta = target - self_frame.0;
                    let distance = delta.length();
                    if distance <= 1.0e-4 {
                        continue;
                    }
                    let scale = if inverse_square_law {
                        1.0 / (distance * distance)
                    } else {
                        1.0
                    };
                    let magnitude = (magnitude * scale)
                        .clamp(-finite_force(max_force), finite_force(max_force));
                    let force = delta / distance * magnitude;
                    let body = &mut self.bodies[body_handle];
                    if apply_at_center_of_mass {
                        body.add_force(vector![force.x, force.y, force.z], true);
                    } else {
                        let point = point![self_frame.0.x, self_frame.0.y, self_frame.0.z];
                        body.add_force_at_point(vector![force.x, force.y, force.z], point, true);
                    }
                }
                ConstraintBody::LinearVelocity {
                    vector,
                    relative_to,
                    max_force,
                    mode,
                    line_direction,
                    line_velocity,
                    plane_velocity,
                } => {
                    let body = &self.bodies[body_handle];
                    let mass = body.mass().max(1.0e-4);
                    let current = *body.linvel();
                    let current = Vec3::new(current.x, current.y, current.z);
                    let frame = self_frame.1;
                    let target = match mode {
                        VelocityMode::Vector => {
                            orient(vector, relative_to, frame, goal.map(|g| g.1))
                        }
                        VelocityMode::Line => {
                            let axis =
                                orient(line_direction, relative_to, frame, goal.map(|g| g.1))
                                    .normalize_or_zero();
                            current - axis * current.dot(axis) + axis * line_velocity
                        }
                        VelocityMode::Plane => {
                            let normal = orient(Vec3::X, relative_to, frame, goal.map(|g| g.1))
                                .normalize_or_zero();
                            let u = orient(Vec3::Y, relative_to, frame, goal.map(|g| g.1));
                            let v = orient(Vec3::Z, relative_to, frame, goal.map(|g| g.1));
                            normal * current.dot(normal)
                                + u * plane_velocity[0]
                                + v * plane_velocity[1]
                        }
                    };
                    let force = (target - current) * mass / PHYSICS_DT;
                    let force = clamp_magnitude(force, finite_force(max_force));
                    self.bodies[body_handle].add_force(vector![force.x, force.y, force.z], true);
                }
                ConstraintBody::AngularVelocity {
                    vector,
                    relative_to,
                    max_torque,
                    reaction_torque_enabled,
                } => {
                    let target = orient(vector, relative_to, self_frame.1, goal.map(|g| g.1));
                    let body = &self.bodies[body_handle];
                    let current = *body.angvel();
                    let current = Vec3::new(current.x, current.y, current.z);
                    let torque = torque_for_angular_delta(body, target - current, PHYSICS_DT);
                    let torque = clamp_magnitude(torque, finite_force(max_torque));
                    self.bodies[body_handle]
                        .add_torque(vector![torque.x, torque.y, torque.z], true);
                    if reaction_torque_enabled && let Some(other) = other_handle {
                        self.bodies[other].add_torque(-vector![torque.x, torque.y, torque.z], true);
                    }
                }
                ConstraintBody::AlignPosition {
                    mode,
                    position,
                    max_force,
                    max_velocity,
                    responsiveness,
                    rigidity_enabled,
                    apply_at_center_of_mass,
                    reaction_force_enabled,
                } => {
                    let target = match mode {
                        AlignMode::OneAttachment => position,
                        AlignMode::TwoAttachment => match goal {
                            Some((position, _)) => position,
                            None => continue,
                        },
                    };
                    if rigidity_enabled {
                        self.bodies[body_handle].enable_ccd(true);
                        continue;
                    }
                    let body = &self.bodies[body_handle];
                    let mass = body.mass().max(1.0e-4);
                    let velocity = *body.linvel();
                    let velocity = Vec3::new(velocity.x, velocity.y, velocity.z);
                    let error = target - self_frame.0;
                    let frequency = responsiveness.max(0.0);
                    let desired = clamp_magnitude(error * frequency, max_velocity.max(0.0));
                    let force = (desired - velocity) * mass * frequency;
                    let force = clamp_magnitude(force, finite_force(max_force));
                    let body = &mut self.bodies[body_handle];
                    let point = point![self_frame.0.x, self_frame.0.y, self_frame.0.z];
                    if apply_at_center_of_mass {
                        body.add_force(vector![force.x, force.y, force.z], true);
                    } else {
                        body.add_force_at_point(vector![force.x, force.y, force.z], point, true);
                    }
                    if reaction_force_enabled
                        && mode == AlignMode::TwoAttachment
                        && let Some(other) = other_handle
                        && let Some((at, _)) = goal
                    {
                        let other = &mut self.bodies[other];
                        let reaction = -vector![force.x, force.y, force.z];
                        if apply_at_center_of_mass {
                            other.add_force(reaction, true);
                        } else {
                            other.add_force_at_point(reaction, point![at.x, at.y, at.z], true);
                        }
                    }
                }
                ConstraintBody::AlignOrientation {
                    mode,
                    align_type,
                    primary_axis_only,
                    transform,
                    max_torque,
                    max_angular_velocity,
                    responsiveness,
                    rigidity_enabled,
                    reaction_torque_enabled,
                } => {
                    let (target_position, target_rotation) = match mode {
                        AlignMode::OneAttachment => transform,
                        AlignMode::TwoAttachment => match goal {
                            Some(goal) => goal,
                            None => continue,
                        },
                    };
                    let align_type =
                        if primary_axis_only && align_type == OrientationAlignType::AllAxes {
                            OrientationAlignType::PrimaryAxisParallel
                        } else {
                            align_type
                        };
                    if rigidity_enabled {
                        self.bodies[body_handle].enable_ccd(true);
                        continue;
                    }
                    let error =
                        align_error(self_frame, (target_position, target_rotation), align_type);
                    let body = &self.bodies[body_handle];
                    let angular = *body.angvel();
                    let angular = Vec3::new(angular.x, angular.y, angular.z);
                    let frequency = responsiveness.max(0.0);
                    let desired = clamp_magnitude(error * frequency, max_angular_velocity.max(0.0));
                    let torque =
                        torque_for_angular_delta(body, (desired - angular) * frequency, 1.0);
                    let torque = clamp_magnitude(torque, finite_force(max_torque));
                    self.bodies[body_handle]
                        .add_torque(vector![torque.x, torque.y, torque.z], true);
                    if reaction_torque_enabled
                        && mode == AlignMode::TwoAttachment
                        && let Some(other) = other_handle
                    {
                        self.bodies[other].add_torque(-vector![torque.x, torque.y, torque.z], true);
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn constraint_reading(
        &self,
        binding: &ConstraintBinding,
    ) -> Option<ConstraintReading> {
        let object0 = binding.object0?;
        let object1 = binding.object1?;
        let pose0 = self.entry_pose(self.entries.get(&object0)?);
        let pose1 = self.entry_pose(self.entries.get(&object1)?);
        let (position0, rotation0) = world_frame(&pose0, binding.frame0);
        let (position1, rotation1) = world_frame(&pose1, binding.frame1);
        let separation = position1 - position0;
        let axis = rotation0 * Vec3::X;
        let relative = (rotation0.inverse() * rotation1).normalize();
        Some(ConstraintReading {
            distance: separation.length(),
            position: separation.dot(axis),
            angle: twist_about_x(relative),
            separation,
        })
    }
}

fn twist_about_x(relative: Quat) -> f32 {
    let twist = glam::Vec2::new(relative.w, relative.x);
    if twist.length_squared() <= 1.0e-12 {
        return 0.0;
    }
    let twist = twist.normalize();
    let angle = 2.0 * twist.y.atan2(twist.x);
    if angle > std::f32::consts::PI {
        angle - std::f32::consts::TAU
    } else if angle <= -std::f32::consts::PI {
        angle + std::f32::consts::TAU
    } else {
        angle
    }
}

fn world_frame(pose: &Isometry<f32>, local: (Vec3, Quat)) -> (Vec3, Quat) {
    let translation = pose.translation.vector;
    let rotation = pose.rotation.quaternion();
    let body_position = Vec3::new(translation.x, translation.y, translation.z);
    let body_rotation = Quat::from_xyzw(rotation.i, rotation.j, rotation.k, rotation.w);
    (
        body_position + body_rotation * local.0,
        body_rotation * local.1,
    )
}

fn orient(vector: Vec3, frame: ConstraintFrame, rotation0: Quat, rotation1: Option<Quat>) -> Vec3 {
    match frame {
        ConstraintFrame::World => vector,
        ConstraintFrame::Attachment0 => rotation0 * vector,
        ConstraintFrame::Attachment1 => rotation1.unwrap_or(rotation0) * vector,
    }
}

fn clamp_magnitude(value: Vec3, max: f32) -> Vec3 {
    let length = value.length();
    if !value.is_finite() {
        return Vec3::ZERO;
    }
    if length > max && length > 0.0 {
        value / length * max
    } else {
        value
    }
}

fn align_error(
    current: (Vec3, Quat),
    target: (Vec3, Quat),
    align_type: OrientationAlignType,
) -> Vec3 {
    let (position, rotation) = current;
    let (target_position, target_rotation) = target;
    let from = (rotation * Vec3::X).normalize_or_zero();
    match align_type {
        OrientationAlignType::AllAxes => {
            let delta = (target_rotation * rotation.inverse()).normalize();
            let delta = if delta.w < 0.0 { -delta } else { delta };
            delta.to_scaled_axis()
        }
        OrientationAlignType::PrimaryAxis | OrientationAlignType::PrimaryAxisParallel => {
            rotation_between(from, (target_rotation * Vec3::X).normalize_or_zero())
        }
        OrientationAlignType::PrimaryAxisPerpendicular => {
            let normal = (target_rotation * Vec3::X).normalize_or_zero();
            let mut to = from - normal * from.dot(normal);
            if to.length_squared() <= 1.0e-8 {
                to = normal.any_orthonormal_vector();
            }
            rotation_between(from, to.normalize_or_zero())
        }
        OrientationAlignType::PrimaryAxisLookAt => {
            let to = (target_position - position).normalize_or_zero();
            if to == Vec3::ZERO {
                return Vec3::ZERO;
            }
            rotation_between(from, to)
        }
    }
}

fn rotation_between(from: Vec3, to: Vec3) -> Vec3 {
    if from == Vec3::ZERO || to == Vec3::ZERO {
        return Vec3::ZERO;
    }
    let axis = from.cross(to);
    let sine = axis.length();
    let cosine = from.dot(to).clamp(-1.0, 1.0);
    if sine <= 1.0e-6 {
        if cosine > 0.0 {
            return Vec3::ZERO;
        }
        return from.any_orthonormal_vector() * std::f32::consts::PI;
    }
    axis / sine * cosine.acos()
}

fn build_constraint_joint(
    definition: &ConstraintDefinition,
    body0: &RigidBody,
    body1: &RigidBody,
    winch_length: Option<f32>,
) -> Option<GenericJoint> {
    match definition {
        ConstraintDefinition::Link { kind, offset, .. } => Some(match kind {
            PartLinkKind::Weld => FixedJointBuilder::new()
                .local_frame1(isometry(offset.0, offset.1))
                .local_frame2(isometry(Vec3::ZERO, Quat::IDENTITY))
                .build()
                .into(),
            PartLinkKind::NoCollision => GenericJointBuilder::new(JointAxesMask::empty())
                .contacts_enabled(false)
                .build(),
        }),
        ConstraintDefinition::Constraint {
            component,
            frame0,
            frame1,
            ..
        } => {
            let c0 = isometry(frame0.0, frame0.1);
            let c1 = isometry(frame1.0, frame1.1);
            let axis = world_frame(body0.position(), *frame0).1 * Vec3::X;
            let linear_mass = effective_linear_mass(body0, body1);
            let angular_mass = effective_angular_mass(body0, body1, axis);
            Some(match component.body {
                ConstraintBody::AlignPosition {
                    rigidity_enabled: true,
                    mode,
                    position,
                    ..
                } => {
                    let goal = match mode {
                        AlignMode::OneAttachment => {
                            body1.position().inverse() * isometry(position, Quat::IDENTITY)
                        }
                        AlignMode::TwoAttachment => c1,
                    };
                    let builder = GenericJointBuilder::new(JointAxesMask::empty())
                        .coupled_axes(JointAxesMask::LIN_AXES)
                        .local_frame1(c0)
                        .local_frame2(goal);
                    rigid_drive(builder, JointAxis::LinX, linear_mass).build()
                }
                ConstraintBody::AlignOrientation {
                    rigidity_enabled: true,
                    mode,
                    transform,
                    ..
                } => {
                    let goal = match mode {
                        AlignMode::OneAttachment => {
                            body1.position().inverse() * isometry(Vec3::ZERO, transform.1)
                        }
                        AlignMode::TwoAttachment => c1,
                    };
                    let mut builder = GenericJointBuilder::new(JointAxesMask::empty())
                        .local_frame1(c0)
                        .local_frame2(goal);
                    for axis in [JointAxis::AngX, JointAxis::AngY, JointAxis::AngZ] {
                        builder = rigid_drive(builder, axis, angular_mass);
                    }
                    builder.build()
                }
                ConstraintBody::BallSocket {
                    limits_enabled,
                    upper_angle,
                    twist_limits_enabled,
                    twist_lower_angle,
                    twist_upper_angle,
                    ..
                } => {
                    let mut builder =
                        GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES)
                            .local_frame1(c0)
                            .local_frame2(c1)
                            .contacts_enabled(false);
                    if limits_enabled {
                        let cone = radians(upper_angle.abs());
                        builder = builder
                            .limits(JointAxis::AngY, [-cone, cone])
                            .limits(JointAxis::AngZ, [-cone, cone]);
                    }
                    if twist_limits_enabled {
                        builder = builder.limits(
                            JointAxis::AngX,
                            [radians(twist_lower_angle), radians(twist_upper_angle)],
                        );
                    }
                    builder.build()
                }
                ConstraintBody::Universal {
                    limits_enabled,
                    max_angle,
                    ..
                } => {
                    let mut builder = GenericJointBuilder::new(
                        JointAxesMask::LOCKED_SPHERICAL_AXES | JointAxesMask::ANG_X,
                    )
                    .local_frame1(c0)
                    .local_frame2(c1)
                    .contacts_enabled(false);
                    if limits_enabled {
                        let cone = radians(max_angle.abs());
                        builder = builder
                            .limits(JointAxis::AngY, [-cone, cone])
                            .limits(JointAxis::AngZ, [-cone, cone]);
                    }
                    builder.build()
                }
                ConstraintBody::Hinge {
                    limits, actuator, ..
                } => {
                    let mut builder = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .contacts_enabled(false);
                    if limits.enabled {
                        builder = builder.limits(
                            JointAxis::AngX,
                            [radians(limits.lower), radians(limits.upper)],
                        );
                    }
                    builder =
                        apply_actuator(builder, JointAxis::AngX, &actuator, true, angular_mass);
                    builder.build()
                }
                ConstraintBody::Prismatic {
                    limits, actuator, ..
                } => {
                    let mut builder =
                        GenericJointBuilder::new(JointAxesMask::LOCKED_PRISMATIC_AXES)
                            .local_frame1(c0)
                            .local_frame2(c1)
                            .contacts_enabled(false);
                    if limits.enabled {
                        builder = builder.limits(JointAxis::LinX, [limits.lower, limits.upper]);
                    }
                    builder =
                        apply_actuator(builder, JointAxis::LinX, &actuator, false, linear_mass);
                    builder.build()
                }
                ConstraintBody::Cylindrical {
                    slide_limits,
                    slide_actuator,
                    angular_limits,
                    angular_actuator,
                    ..
                } => {
                    let locked = JointAxesMask::LIN_Y
                        | JointAxesMask::LIN_Z
                        | JointAxesMask::ANG_Y
                        | JointAxesMask::ANG_Z;
                    let mut builder = GenericJointBuilder::new(locked)
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .contacts_enabled(false);
                    if slide_limits.enabled {
                        builder = builder
                            .limits(JointAxis::LinX, [slide_limits.lower, slide_limits.upper]);
                    }
                    if angular_limits.enabled {
                        builder = builder.limits(
                            JointAxis::AngX,
                            [radians(angular_limits.lower), radians(angular_limits.upper)],
                        );
                    }
                    builder = apply_actuator(
                        builder,
                        JointAxis::LinX,
                        &slide_actuator,
                        false,
                        linear_mass,
                    );
                    builder = apply_actuator(
                        builder,
                        JointAxis::AngX,
                        &angular_actuator,
                        true,
                        angular_mass,
                    );
                    builder.build()
                }
                ConstraintBody::Rod {
                    length,
                    limits_enabled,
                    limit_angle_0,
                    limit_angle_1,
                    ..
                } => {
                    let length = length.max(0.01);
                    let mut builder = GenericJointBuilder::new(JointAxesMask::empty())
                        .coupled_axes(JointAxesMask::LIN_AXES)
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .limits(JointAxis::LinX, [length, length])
                        .contacts_enabled(false);
                    if limits_enabled {
                        let a = radians(limit_angle_0.abs());
                        let b = radians(limit_angle_1.abs());
                        builder = builder
                            .limits(JointAxis::AngY, [-a, a])
                            .limits(JointAxis::AngZ, [-b, b]);
                    }
                    builder.build()
                }
                ConstraintBody::Rope {
                    length,
                    winch_enabled,
                    ..
                } => {
                    let length = winch_length.unwrap_or(length).max(0.0);
                    let mut builder = GenericJointBuilder::new(JointAxesMask::empty())
                        .coupled_axes(JointAxesMask::LIN_AXES)
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .limits(JointAxis::LinX, [0.0, length.max(0.001)])
                        .contacts_enabled(false);
                    if winch_enabled {
                        builder = builder
                            .motor_velocity(JointAxis::LinX, 0.0, 1.0)
                            .motor_model(JointAxis::LinX, MotorModel::ForceBased)
                            .motor_max_force(JointAxis::LinX, 0.0);
                    }
                    builder.build()
                }
                ConstraintBody::Spring {
                    free_length,
                    stiffness,
                    damping,
                    max_force,
                    limits_enabled,
                    min_length,
                    max_length,
                    ..
                } => {
                    let mut builder = GenericJointBuilder::new(JointAxesMask::empty())
                        .coupled_axes(JointAxesMask::LIN_AXES)
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .motor_position(
                            JointAxis::LinX,
                            free_length.max(0.0),
                            stiffness.max(0.0),
                            damping.max(0.0),
                        )
                        .motor_model(JointAxis::LinX, MotorModel::ForceBased)
                        .motor_max_force(JointAxis::LinX, finite_force(max_force))
                        .contacts_enabled(false);
                    if limits_enabled {
                        builder = builder.limits(
                            JointAxis::LinX,
                            [
                                min_length.max(0.0),
                                max_length.max(min_length.max(0.0) + 0.001),
                            ],
                        );
                    }
                    builder.build()
                }
                ConstraintBody::TorsionSpring {
                    stiffness,
                    damping,
                    max_torque,
                    max_angular_acceleration,
                    ..
                } => {
                    let torque = cap(max_torque).min(cap(max_angular_acceleration) * angular_mass);
                    GenericJointBuilder::new(JointAxesMask::empty())
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .motor_position(JointAxis::AngX, 0.0, stiffness.max(0.0), damping.max(0.0))
                        .motor_model(JointAxis::AngX, MotorModel::ForceBased)
                        .motor_max_force(JointAxis::AngX, finite_force(torque))
                        .contacts_enabled(false)
                        .build()
                }
                ConstraintBody::Plane => {
                    GenericJointBuilder::new(JointAxesMask::LIN_Z | JointAxesMask::ANG_X)
                        .local_frame1(c0)
                        .local_frame2(c1)
                        .contacts_enabled(false)
                        .build()
                }
                _ => return None,
            })
        }
    }
}

fn rigid_drive(
    builder: GenericJointBuilder,
    axis: JointAxis,
    effective_mass: f32,
) -> GenericJointBuilder {
    builder
        .motor_position(
            axis,
            0.0,
            RIGID_DRIVE_STIFFNESS,
            2.0 * RIGID_DRIVE_STIFFNESS.sqrt(),
        )
        .motor_model(axis, MotorModel::AccelerationBased)
        .motor_max_force(
            axis,
            finite_force(RIGID_DRIVE_MAX_ACCELERATION * effective_mass),
        )
}

const RIGID_DRIVE_MAX_ACCELERATION: f32 = 5.6e3;

const SERVO_DRIVE: f32 = 200.0;
const SERVO_GAIN: f32 = 15.0;
const RIGID_DRIVE_STIFFNESS: f32 = RIGID_DRIVE_MAX_ACCELERATION * 0.5;

fn apply_actuator(
    builder: GenericJointBuilder,
    axis: JointAxis,
    actuator: &ConstraintActuator,
    angular: bool,
    effective_mass: f32,
) -> GenericJointBuilder {
    let convert = |value: f32| if angular { radians(value) } else { value };
    match actuator.actuator_type {
        ActuatorType::None => builder,
        ActuatorType::Motor => {
            let by_acceleration = cap(actuator.max_acceleration) * effective_mass;
            let force = cap(actuator.max_force).min(by_acceleration);
            builder
                .motor_velocity(axis, actuator.velocity, 1.0)
                .motor_model(axis, MotorModel::AccelerationBased)
                .motor_max_force(axis, finite_force(force))
        }
        ActuatorType::Servo => {
            let _ = convert;
            builder
                .motor_velocity(axis, 0.0, SERVO_DRIVE)
                .motor_model(axis, MotorModel::AccelerationBased)
                .motor_max_force(axis, finite_force(actuator.servo_max_force))
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{Quat, Vec3};

    use super::{align_error, rotation_between, twist_about_x};
    use crate::instance::OrientationAlignType;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1.0e-4
    }

    #[test]
    fn twist_about_x_ignores_swing() {
        assert!((twist_about_x(Quat::from_rotation_x(0.7)) - 0.7).abs() < 1.0e-5);
        assert!((twist_about_x(Quat::from_rotation_x(-0.7)) + 0.7).abs() < 1.0e-5);
        assert!(twist_about_x(Quat::from_rotation_y(0.7)).abs() < 1.0e-5);
        assert!(twist_about_x(Quat::from_rotation_z(-1.2)).abs() < 1.0e-5);
        let mixed = Quat::from_rotation_y(0.4) * Quat::from_rotation_x(0.9);
        assert!(
            (twist_about_x(mixed) - 0.9).abs() < 1.0e-4,
            "{}",
            twist_about_x(mixed)
        );
        assert!(
            (twist_about_x(Quat::from_rotation_x(3.5)) - (3.5 - std::f32::consts::TAU)).abs()
                < 1.0e-4
        );
    }

    #[test]
    fn alignment_types_have_distinct_goals() {
        let current = (Vec3::ZERO, Quat::IDENTITY);
        let target = (
            Vec3::new(0.0, 0.0, 10.0),
            Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        );
        let apply = |error: Vec3| (Quat::from_scaled_axis(error) * Vec3::X).normalize();

        let all = align_error(current, target, OrientationAlignType::AllAxes);
        assert!(close(apply(all), Vec3::Z), "{all}");
        let parallel = align_error(current, target, OrientationAlignType::PrimaryAxisParallel);
        assert!(close(apply(parallel), Vec3::Z), "{parallel}");
        let look = align_error(current, target, OrientationAlignType::PrimaryAxisLookAt);
        assert!(close(apply(look), Vec3::Z), "{look}");
        let perpendicular = align_error(
            current,
            target,
            OrientationAlignType::PrimaryAxisPerpendicular,
        );
        assert!(perpendicular.length() < 1.0e-5, "{perpendicular}");

        let aside = (Vec3::new(0.0, 10.0, 0.0), target.1);
        let look = align_error(current, aside, OrientationAlignType::PrimaryAxisLookAt);
        assert!(
            close(apply(look), Vec3::Y),
            "look-at ignores the target's orientation: {look}"
        );
        let parallel = align_error(current, aside, OrientationAlignType::PrimaryAxisParallel);
        assert!(
            close(apply(parallel), Vec3::Z),
            "parallel ignores the target's position: {parallel}"
        );
        let along = (Vec3::ZERO, target.1);
        let perpendicular = align_error(
            along,
            target,
            OrientationAlignType::PrimaryAxisPerpendicular,
        );
        let turned = Quat::from_scaled_axis(perpendicular) * (target.1 * Vec3::X);
        assert!(turned.dot(Vec3::Z).abs() < 1.0e-4, "{turned}");
    }

    #[test]
    fn rotation_between_handles_parallel_and_opposite() {
        assert!(rotation_between(Vec3::X, Vec3::X).length() < 1.0e-6);
        let half_turn = rotation_between(Vec3::X, -Vec3::X);
        assert!((half_turn.length() - std::f32::consts::PI).abs() < 1.0e-4);
        assert!(
            half_turn.dot(Vec3::X).abs() < 1.0e-4,
            "the half turn is about a perpendicular"
        );
        assert!(close(Quat::from_scaled_axis(half_turn) * Vec3::X, -Vec3::X));
    }
}
