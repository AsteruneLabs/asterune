use std::collections::HashSet;
use std::sync::Arc;

use glam::{Quat, Vec3};

use crate::instance::object::{BodyMode, ComponentKind, KinematicTarget, Pose, Shape};
use crate::instance::{
    BuildIdHasher, InstanceComponent, InstanceId, JointKind, MovementComponent, PartLinkKind,
};
use crate::world;
use crate::world::model::World;
use crate::world::motor::{CharacterColliderIndex, MOTOR_FIXED_DT, MotorTuning, MoveInput, Mover};
use crate::world::{CharacterStateType, PrimitiveCollider, SimulationAuthority};

#[derive(Debug)]
pub(super) struct Controlled {
    arena: u64,
    topology: u64,
    walked: Vec<(InstanceId, InstanceId)>,
    parts: Arc<HashSet<InstanceId, BuildIdHasher>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ControllerStep {
    pub controller: InstanceId,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ControllerEventKind {
    ModeChanged {
        from: String,
        to: String,
    },
    Corrected {
        reason: String,
        offset: glam::Vec3,
    },
    MoveEnded {
        id: u32,
        name: String,
        cancelled: bool,
    },
    GoalEnded {
        id: u32,
        reached: bool,
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ControllerEvent {
    pub controller: InstanceId,
    pub kind: ControllerEventKind,
}

const UNBODIED_GRACE: f32 = 0.5;

impl World {
    pub fn movement_in(&self, model: InstanceId) -> Option<InstanceId> {
        self.controller(model)
            .is_some_and(|controller| controller.enabled)
            .then_some(model)
    }

    pub(crate) fn controller(&self, id: InstanceId) -> Option<&MovementComponent> {
        self.object(id)?.movement()
    }

    pub(crate) fn controller_mut(&mut self, id: InstanceId) -> Option<&mut MovementComponent> {
        self.object_mut(id)?.movement_mut()
    }

    pub fn movement_profile(&self, object: InstanceId, base: MotorTuning) -> MovementProfile {
        let mut tuning = base;
        let modes = self.object(object);
        let walk = modes.and_then(|o| o.walk_mode());
        let fall = modes.and_then(|o| o.fall_mode());
        let swim = modes.and_then(|o| o.swim_mode());
        let climb = modes.and_then(|o| o.climb_mode());
        let fly = modes.and_then(|o| o.fly_mode()).filter(|fly| fly.active);
        if let Some(walk) = walk {
            tuning.acceleration = walk.acceleration;
            tuning.deceleration = walk.deceleration;
            tuning.responsiveness = walk.responsiveness;
            tuning.step_height = walk.step_height;
            tuning.floor_snap = walk.floor_snap;
            tuning.floor_grace = walk.coyote_time;
            tuning.auto_jump = walk.auto_jump;
        }
        if let Some(fall) = fall {
            tuning.air_acceleration = fall.air_acceleration;
            tuning.air_jumps = fall.air_jumps;
            tuning.jump_buffer = fall.jump_buffer;
            tuning.gravity_scale = fall.gravity_scale;
        }
        if let Some(swim) = swim {
            tuning.swim_speed = swim.speed;
            tuning.swim_acceleration = swim.acceleration;
            tuning.swim_vertical_acceleration = swim.vertical_acceleration;
            tuning.swim_responsiveness = swim.responsiveness;
            tuning.swim_depth = swim.depth;
        }
        if let Some(climb) = climb {
            tuning.climb_speed = climb.speed;
            tuning.climb_reach = climb.reach;
            tuning.climb_engage = climb.engage;
        }
        MovementProfile {
            tuning: tuning.sanitized(),
            walk_speed: walk.map_or(0.0, |walk| walk.walk_speed.max(0.0)),
            max_slope_angle: walk.map_or(89.0, |walk| walk.max_slope_angle.clamp(0.0, 89.9)),
            jump_height: fall.map_or(0.0, |fall| fall.jump_height.max(0.0)),
            can_jump: fall.is_some_and(|fall| fall.jump_height > 0.0),
            can_swim: swim.is_some(),
            can_climb: climb.is_some(),
            fly: fly.map(|fly| crate::world::motor::FlyTuning {
                speed: fly.speed.max(0.0),
                acceleration: fly.acceleration.max(0.0),
            }),
        }
    }

    pub fn movement_of(&self, player_id: i64) -> Option<InstanceId> {
        self.movement_in(self.controlled_by(player_id)?)
    }

    pub fn controller_custom_input(
        &self,
        controller: InstanceId,
    ) -> Vec<(String, asterune_game_protocol::RemoteValue)> {
        self.controller(controller)
            .map(|c| c.runtime.custom_input.clone())
            .unwrap_or_default()
    }

    pub fn controller_custom_state(
        &self,
        controller: InstanceId,
    ) -> Vec<(String, asterune_game_protocol::RemoteValue)> {
        self.controller(controller)
            .map(|c| c.runtime.custom_state.clone())
            .unwrap_or_default()
    }

    pub fn set_controller_custom_state(
        &mut self,
        controller: InstanceId,
        state: Vec<(String, asterune_game_protocol::RemoteValue)>,
    ) {
        if let Some(component) = self.controller_mut(controller) {
            component.runtime.custom_state = state;
        }
    }

    pub fn object_position(&self, id: InstanceId) -> Option<Vec3> {
        if self.controller(id).is_some()
            && let Some(root) = self.controller_root(id)
            && let Some(pose) = self.world_pose(root)
        {
            return Some(pose.position);
        }
        self.world_pose(id).map(|pose| pose.position)
    }

    pub fn controller_root(&self, controller: InstanceId) -> Option<InstanceId> {
        let component = self.controller(controller)?;
        if let Some(root) = component.root.filter(|id| self.object(*id).is_some()) {
            return Some(root);
        }
        let parent = controller;
        let skeleton = self
            .object(parent)
            .and_then(|object| object.animator())
            .and_then(|rig| rig.skeleton_root);
        skeleton
            .filter(|id| self.object(*id).is_some())
            .or_else(|| self.object(parent).map(|_| parent))
    }

    pub(crate) fn movement_box(&self, id: InstanceId) -> Option<PrimitiveCollider> {
        let tuning = self.controller(id)?.tuning.sanitized();
        let pose = self.world_pose(self.controller_root(id)?)?;
        let hips = Vec3::Y * tuning.hip_height;
        Some(PrimitiveCollider::new(
            None,
            pose.position - pose.rotation * hips * 0.5,
            pose.rotation,
            tuning.collision_size() + hips,
            Shape::Block,
            None,
        ))
    }

    fn walked_controllers(&self, authority: SimulationAuthority) -> Vec<(InstanceId, InstanceId)> {
        self.instances()
            .builtin_ids(crate::instance::object::ComponentKind::Movement)
            .iter()
            .copied()
            .filter(|id| {
                self.controller(*id)
                    .is_some_and(|controller| controller.enabled)
            })
            .filter_map(|id| {
                let root = self.controller_root(id)?;
                let object = self.world_object(root)?;
                let body = object.body.as_deref()?;
                (authority.simulates(body.network_owner) || self.predicted_movements.contains(&id))
                    .then_some((id, root))
            })
            .collect()
    }

    fn warn_unbodied_movements(&mut self, dt: f32) {
        let unbodied: Vec<InstanceId> = self
            .instances()
            .builtin_ids(ComponentKind::Movement)
            .iter()
            .copied()
            .filter(|id| {
                self.controller(*id)
                    .is_some_and(|controller| controller.enabled)
            })
            .filter(|id| !self.warned_unbodied_movements.contains(id))
            .filter(|id| {
                self.controller_root(*id)
                    .and_then(|root| self.world_object(root))
                    .is_some_and(|object| object.body.is_none())
            })
            .collect();
        let mut waited = std::mem::take(&mut self.unbodied_for);
        waited.retain(|id, _| unbodied.contains(id));
        for id in unbodied {
            let since = waited.entry(id).or_insert(0.0);
            *since += dt.max(0.0);
            if *since < UNBODIED_GRACE {
                continue;
            }
            waited.remove(&id);
            self.warned_unbodied_movements.insert(id);
            let root = self.controller_root(id).unwrap_or(id);
            tracing::warn!(
                "{}: its Movement does nothing: its root {} has no RigidBody to move (give it one, \
                 or set Movement.Root or the Animator's SkeletonRoot to an Object that has one)",
                self.instances().full_name(id).unwrap_or_default(),
                self.instances().full_name(root).unwrap_or_default()
            );
        }
        self.unbodied_for = waited;
    }

    fn controlled_parts(&self, controller: InstanceId, root: InstanceId) -> Vec<InstanceId> {
        let parent = controller;
        let scope = if parent == root { root } else { parent };
        let inside = self.instances().descendants(scope);
        let hung = self.welded_to_limbs(&inside);
        let mut parts: Vec<InstanceId> = inside
            .into_iter()
            .filter(|id| !hung.contains(id))
            .chain(std::iter::once(scope))
            .chain(std::iter::once(root))
            .filter(|id| {
                self.object(*id)
                    .is_some_and(|object| *id == scope || object.body.is_some())
            })
            .collect();
        parts.sort_unstable();
        parts.dedup();
        parts
    }

    fn welded_to_limbs(&self, inside: &[InstanceId]) -> HashSet<InstanceId> {
        let mut limbs = HashSet::new();
        let mut welds = Vec::new();
        for node in inside.iter().filter_map(|id| self.node(*id)) {
            match &node.component {
                InstanceComponent::Joint(joint) if joint.kind == JointKind::Motor6D => {
                    limbs.extend(joint.object0.into_iter().chain(joint.object1));
                }
                InstanceComponent::PartLink(link) if link.kind == PartLinkKind::Weld => {
                    welds.extend(link.object0.zip(link.object1));
                }
                _ => {}
            }
        }
        let mut hung = HashSet::new();
        let mut reached: Vec<InstanceId> = if welds.is_empty() {
            Vec::new()
        } else {
            limbs.iter().copied().collect()
        };
        while let Some(at) = reached.pop() {
            for &(first, second) in &welds {
                let other = match at {
                    _ if at == first => second,
                    _ if at == second => first,
                    _ => continue,
                };
                if !limbs.contains(&other) && hung.insert(other) {
                    reached.push(other);
                }
            }
        }
        hung
    }

    fn all_controlled_parts(
        &mut self,
        walked: &[(InstanceId, InstanceId)],
    ) -> Arc<HashSet<InstanceId, BuildIdHasher>> {
        let arena = self.instances().identity();
        let topology = self.instances().topology_revision();
        if let Some(held) = &self.controlled
            && (held.arena, held.topology) == (arena, topology)
            && held.walked == walked
        {
            return Arc::clone(&held.parts);
        }
        let parts: Arc<HashSet<_, _>> = Arc::new(
            walked
                .iter()
                .flat_map(|(controller, root)| self.controlled_parts(*controller, *root))
                .collect(),
        );
        self.controlled = Some(Controlled {
            arena,
            topology,
            walked: walked.to_vec(),
            parts: Arc::clone(&parts),
        });
        parts
    }

    pub fn step_movements(
        &mut self,
        dt: f32,
        authority: SimulationAuthority,
    ) -> Vec<ControllerStep> {
        let walked = self.walked_controllers(authority);
        self.walked_draws.clear();
        self.warn_unbodied_movements(dt);
        let active: HashSet<InstanceId> =
            walked.iter().map(|(controller, _)| *controller).collect();
        let controllers = self
            .instances()
            .builtin_ids(crate::instance::object::ComponentKind::Movement)
            .to_vec();
        for id in controllers {
            if !active.contains(&id)
                && let Some(controller) = self.controller_mut(id)
            {
                controller.runtime.motor = None;
                controller.runtime.root = None;
                controller.runtime.carried.clear();
                controller.runtime.custom_move = None;
                controller.runtime.custom_mode = None;
            }
        }
        let controlled = self.all_controlled_parts(&walked);
        let released: Vec<InstanceId> = self
            .controller_parts
            .keys()
            .copied()
            .filter(|id| !controlled.contains(id))
            .collect();
        for id in released {
            let (mode, target) = self.controller_parts.remove(&id).unwrap();
            let _ = self
                .instances_mut()
                .edit_builtin(id, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.mode = mode;
                        body.target = target;
                    }
                });
        }
        for &id in controlled.iter() {
            let Some(body) = self.object(id).and_then(|object| object.body.as_deref()) else {
                continue;
            };
            let (mode, target, driven) = (body.mode, body.target, body.rig_driven());
            self.controller_parts.entry(id).or_insert((mode, target));
            if !driven {
                let _ = self
                    .instances_mut()
                    .edit_builtin(id, ComponentKind::RigidBody, |object| {
                        if let Some(body) = object.body.as_deref_mut() {
                            body.mode = BodyMode::Kinematic;
                            body.target = KinematicTarget::Rig;
                        }
                    });
            }
        }
        if walked.is_empty() {
            return Vec::new();
        }
        self.refresh_movement_collider_index();
        let Some(index) = self.movement_collider_index.take() else {
            return Vec::new();
        };
        let slices = ((dt / MOTOR_FIXED_DT).ceil() as usize).clamp(1, 8);
        let slice_dt = dt.max(0.0) / slices as f32;
        let mut steps = Vec::new();
        for (controller, root) in walked {
            if self.predicted_movements.contains(&controller) {
                continue;
            }
            if self.movement_rests(controller, root) {
                continue;
            }
            let from = self.world_pose(root);
            if let Some(step) =
                self.step_controller(controller, root, &index, slices, slice_dt, true)
            {
                steps.push(step);
            }
            if let Some(from) = from {
                self.note_walked(controller, root, from, dt);
            }
        }
        self.movement_collider_index = Some(index);
        steps
    }

    fn movement_rests(&self, controller: InstanceId, root: InstanceId) -> bool {
        let Some(component) = self.controller(controller) else {
            return false;
        };
        let runtime = &component.runtime;
        let Some(motor) = runtime.motor.as_deref() else {
            return false;
        };
        let still = motor.grounded
            && motor.velocity.length_squared() < 1e-8
            && matches!(
                motor.state,
                CharacterStateType::Running | CharacterStateType::Landed
            );
        let told_nothing = component.input.direction.length_squared() < 1e-12
            && !component.input.jump
            && !component.input.face_camera
            && component.input.room_step == Vec3::ZERO;
        let nothing_pending = runtime.root == Some(root)
            && runtime.topology == self.instances().topology_revision()
            && runtime.goal.is_none()
            && runtime.moves.is_empty()
            && runtime.launch.is_none()
            && runtime.impulse == Vec3::ZERO
            && runtime.teleport.is_none()
            && !runtime.placed
            && runtime.custom_move.is_none()
            && runtime.custom_mode.is_none();
        if !(still && told_nothing && nothing_pending) {
            return false;
        }
        if self
            .object(controller)
            .and_then(|object| object.walk_mode())
            .is_some_and(|walk| walk.root_motion)
            || self
                .native
                .as_ref()
                .is_some_and(|native| !native.movement_modes().is_empty())
        {
            return false;
        }
        let floor_still = match motor.floor_part() {
            None => false,
            Some(floor) => {
                Some(floor) == self.terrain_id()
                    || (self
                        .physics_scene()
                        .body_of(self.instances(), floor)
                        .is_none()
                        && !motor.floor_moved(self)
                        && self.stands_on(floor))
            }
        };
        let in_place = self.world_pose(root).is_some_and(|pose| {
            pose.position
                .distance_squared(motor.body_center_world(motor.position))
                < 1e-8
        });
        floor_still && in_place
    }

    fn player_obstacles(&self, controller: InstanceId) -> Vec<PrimitiveCollider> {
        if !self.simulation_settings.player_collisions || self.controller_of(controller).is_none() {
            return Vec::new();
        }
        self.player_bodies()
            .into_iter()
            .filter_map(|(_, other)| {
                if other == controller {
                    return None;
                }
                let movement = self.controller(other).filter(|m| m.enabled)?;
                let root = self.controller_root(other)?;
                let pose = self.world_pose(root)?;
                let mut collider = PrimitiveCollider::new(
                    Some(root),
                    pose.position,
                    pose.rotation,
                    movement.tuning.sanitized().collision_size(),
                    crate::instance::object::Shape::Block,
                    None,
                );
                collider.body = Some(root);
                Some(collider)
            })
            .collect()
    }

    pub(super) fn step_controller(
        &mut self,
        controller: InstanceId,
        root: InstanceId,
        index: &CharacterColliderIndex,
        slices: usize,
        slice_dt: f32,
        apply_pushes: bool,
    ) -> Option<ControllerStep> {
        let topology = self.instances().topology_revision();
        let (root_position, root_rotation): (Vec3, Quat) = self.world_pose(root)?.into();
        if let Some(controller) = self.controller_mut(controller)
            && controller.runtime.root != Some(root)
        {
            controller.runtime.motor = None;
            controller.runtime.carried.clear();
            controller.runtime.root = Some(root);
        }
        let refresh = self
            .controller(controller)
            .is_none_or(|c| c.runtime.topology != topology || c.runtime.carried.is_empty());
        if refresh {
            let parts = self.controlled_parts(controller, root);
            let inverse = root_rotation.inverse();
            let carried: Vec<(InstanceId, Vec3, Quat)> = parts
                .into_iter()
                .filter(|id| *id != root)
                .filter_map(|id| {
                    let pose = self.world_pose(id)?;
                    Some((
                        id,
                        inverse * (pose.position - root_position),
                        inverse * pose.rotation,
                    ))
                })
                .collect();
            let component = self.controller_mut(controller)?;
            component.runtime.carried = carried;
            component.runtime.topology = topology;
        }

        if let Some(feet) = self
            .controller_motion(controller)
            .map(|motor| motor.position)
        {
            self.steer_movement_goal(controller, feet, slice_dt * slices as f32);
        }
        let base = self.controller(controller)?.tuning;
        let profile = self.movement_profile(controller, base);
        let previous_mode = self.movement_mode(controller).into_owned();
        let mut tuning = profile.tuning;
        tuning.collision_group = self
            .collision_groups()
            .index_of(self.collision_group_of(root));
        let component = self.controller_mut(controller)?;
        let input = component.input;
        let (walk_speed, jump_height, max_slope, auto_rotate) = (
            profile.walk_speed,
            profile.jump_height,
            profile.max_slope_angle,
            component.auto_rotate,
        );
        let up_override =
            Some(Vec3::from_array(component.up_direction)).filter(|up| up.length_squared() > 1e-6);
        let impulse = std::mem::take(&mut component.runtime.impulse);
        let teleport = component.runtime.teleport.take();
        let placed = std::mem::take(&mut component.runtime.placed);
        let mut room_step = std::mem::take(&mut component.input.room_step);
        if teleport.is_some() || placed || !room_step.is_finite() {
            room_step = Vec3::ZERO;
        }
        let mut motor = component.runtime.motor.take().unwrap_or_else(|| {
            let mut motor = Box::new(Mover::new(Vec3::ZERO));
            motor.tuning = tuning;
            let gravity = self.gravity_at(root_position);
            motor.up = up_override
                .filter(|up| up.is_finite())
                .map(|up| up.normalize())
                .unwrap_or_else(|| (-gravity).normalize_or(Vec3::Y));
            motor.position = root_position - motor.up * motor.body_center(Vec3::ZERO).y;
            motor.yaw = world::yaw_facing(root_rotation);
            motor
        });
        motor.tuning = tuning;
        motor.walk_speed = walk_speed;
        motor.max_slope_angle = max_slope;
        motor.policy.use_jump_power = false;
        motor.policy.jump_height = jump_height;
        motor.policy.auto_rotate = auto_rotate;
        motor.policy.requested_jump = false;
        motor.policy.can_jump = profile.can_jump;
        motor.policy.can_swim = profile.can_swim;
        motor.policy.can_climb = profile.can_climb;
        motor.policy.fly = profile.fly;
        motor.face_camera = input.face_camera;
        if let Some((feet, yaw)) = teleport {
            motor.respawn(feet);
            motor.yaw = yaw;
        } else if placed {
            motor.respawn(root_position - motor.up * motor.body_center(Vec3::ZERO).y);
            motor.yaw = world::yaw_facing(root_rotation);
        }
        motor.velocity += impulse;
        self.orient_motor(&mut motor, up_override);
        let intent = crate::world_api::MovementIntent {
            direction: input.direction,
            jump: input.jump,
            relative: input.camera_relative,
        };
        let custom = match self
            .controller_mut(controller)
            .and_then(|c| c.runtime.custom_move.take())
        {
            Some(chosen) => Some(chosen),
            None => self.native_custom_move(controller, &motor, intent, slice_dt * slices as f32),
        };
        let root_motion = self
            .object(controller)
            .and_then(|object| object.walk_mode())
            .filter(|walk| walk.root_motion)
            .and_then(|_| self.root_motion_velocity(controller));
        if custom.is_some() {
            motor.policy.can_jump = false;
            motor.policy.can_swim = false;
            motor.policy.can_climb = false;
            motor.policy.fly = None;
        }
        let previous_state = motor.state;
        let move_input = MoveInput {
            direction: input.direction,
            camera_relative: input.camera_relative,
            jump: input.jump,
            auto_jump: false,
        };
        let camera_yaw = if input.camera_relative || input.face_camera {
            input
                .camera_yaw
                .or_else(|| self.camera_look_yaw())
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let own: HashSet<InstanceId, BuildIdHasher> = self
            .controller(controller)
            .map(|c| c.runtime.carried.iter().map(|(id, _, _)| *id).collect())
            .unwrap_or_default();
        let players = self.player_obstacles(controller);
        let mut pushes = Vec::new();
        let (mut moves, mut launch) = self
            .controller_mut(controller)
            .map(|c| {
                (
                    std::mem::take(&mut c.runtime.moves),
                    c.runtime.launch.take(),
                )
            })
            .unwrap_or_default();
        let mut ended = Vec::new();
        let launched = launch.is_some();
        let mut jumped = false;
        let mut room_taken = Vec3::ZERO;
        let mut splashes = Vec::new();
        for _ in 0..slices {
            let falling =
                (motor.state != CharacterStateType::Swimming).then_some(-motor.velocity.y);
            let (mut layer, done) = crate::instance::layer_moves(&mut moves, slice_dt);
            layer.launch = launch.take();
            layer.root_motion = root_motion.map(|velocity| motor.orientation() * velocity);
            if let Some((_, velocity)) = &custom
                && layer.velocity.is_none()
            {
                layer.velocity = Some(*velocity);
            }
            motor.policy.layer = layer;
            ended.extend(done);
            let room = std::mem::take(&mut room_step);
            let bounds = motor.sweep_bounds(slice_dt, room);
            let events = index.nearby_around(bounds, |nearby| {
                let others: Vec<PrimitiveCollider> = nearby
                    .iter()
                    .filter(|collider| {
                        let own_body = |id: InstanceId| id == root || own.contains(&id);
                        !collider.object.is_some_and(own_body)
                            && !collider.body.is_some_and(own_body)
                    })
                    .chain(
                        players
                            .iter()
                            .filter(|peer| peer.bounds.overlaps_or_touches(&bounds)),
                    )
                    .cloned()
                    .collect();
                motor.step_with_room_scale(slice_dt, move_input, camera_yaw, self, &others, room)
            });
            if let Some(speed) = falling.filter(|speed| *speed > 1.0)
                && motor.state == CharacterStateType::Swimming
            {
                splashes.push((motor.position, speed));
            }
            room_taken += events.room_scale_translation;
            pushes.extend(events.pushes);
            jumped |= events.state == CharacterStateType::Jumping;
        }
        motor.policy.layer = Default::default();
        let headset = self.vr.enabled;
        if let Some(component) = self.controller_mut(controller) {
            moves.append(&mut component.runtime.moves);
            component.runtime.moves = moves;
            if headset {
                component.runtime.room_step_taken += room_taken;
            }
        }
        for done in ended {
            self.controller_events.push(ControllerEvent {
                controller,
                kind: ControllerEventKind::MoveEnded {
                    id: done.id,
                    name: done.name,
                    cancelled: false,
                },
            });
        }
        if apply_pushes {
            let room = crate::physics::constants::WATER_IMPACTS_KEPT
                .saturating_sub(self.water_entries.len());
            self.water_entries.extend(splashes.into_iter().take(room));
        }
        if apply_pushes && !pushes.is_empty() {
            let player = self.controller_of(controller);
            if self.simulation_settings.player_pushes || player.is_none() {
                for (part, delta) in pushes {
                    self.push_body(player, part, delta);
                }
            }
        }
        let rotation = motor.orientation();
        let position = motor.body_center_world(motor.position);
        let velocity = motor.velocity;
        let spin = motor.up * motor.yaw_velocity;
        let carried = self
            .controller(controller)
            .map(|c| c.runtime.carried.clone())
            .unwrap_or_default();
        self.carry_to(root, Pose::new(position, rotation), velocity, spin);
        for (id, offset, local) in carried {
            let at = position + rotation * offset;
            self.carry_to(
                id,
                Pose::new(at, rotation * local),
                velocity + spin.cross(at - position),
                spin,
            );
        }
        if let Some(parent) = Some(controller).filter(|parent| {
            self.object(*parent)
                .is_some_and(|object| object.animator().is_some())
        }) {
            self.pose_rig(parent);
        }
        let state = motor.state;
        let grounded = motor.grounded;
        if let Some(component) = self.controller_mut(controller) {
            component.runtime.custom_mode = custom.map(|(name, _)| name);
            component.runtime.motor = Some(motor);
            component.runtime.airtime = if grounded {
                0.0
            } else {
                component.runtime.airtime + slice_dt * slices as f32
            };
        }
        let _ = (previous_state, state);
        let mode = self.movement_mode(controller);
        if mode != previous_mode {
            let to = mode.clone();
            self.trace_transition(controller, &previous_mode, &to, launched, jumped);
        }
        (mode != previous_mode).then(|| ControllerStep {
            controller,
            from: previous_mode,
            to: mode.into_owned(),
        })
    }

    fn push_body(&mut self, player: Option<i64>, part: InstanceId, delta: Vec3) {
        let Some(body) = self.body_of(part).filter(|body| body.dynamic()) else {
            return;
        };
        let owner = body.network_owner;
        if self.networked {
            if !matches!(owner, world::NetworkOwner::Player(id) if Some(id) == self.local_player_id())
            {
                return;
            }
        } else if self.serving
            && let world::NetworkOwner::Player(id) = owner
        {
            if Some(id) != player {
                self.remote_impulses
                    .push(crate::world::authority::RemoteImpulse {
                        body: body.id,
                        owner,
                        delta_velocity: delta,
                        delta_rot_velocity: Vec3::ZERO,
                    });
            }
            return;
        }
        self.apply_impulse(part, delta, Vec3::ZERO);
    }

    fn carry_to(&mut self, id: InstanceId, pose: Pose, velocity: Vec3, spin: Vec3) {
        if self.object(id).is_some_and(|object| object.body.is_some()) {
            self.instances_mut()
                .set_body_motion(id, pose, velocity, spin);
        } else if self.world_pose(id) != Some(pose) {
            self.instances_mut().set_world_frame(id, pose);
        }
    }

    pub(super) fn note_controller_steps(&mut self, steps: Vec<ControllerStep>) {
        self.controller_steps
            .extend(steps.into_iter().filter(|step| step.from != step.to));
    }

    pub fn drain_controller_steps(&mut self) -> Vec<ControllerStep> {
        let steps = std::mem::take(&mut self.controller_steps);
        for step in &steps {
            self.controller_events.push(ControllerEvent {
                controller: step.controller,
                kind: ControllerEventKind::ModeChanged {
                    from: step.from.clone(),
                    to: step.to.clone(),
                },
            });
        }
        steps
    }

    pub fn note_controller_corrected(
        &mut self,
        controller: InstanceId,
        reason: &str,
        offset: glam::Vec3,
    ) {
        self.controller_events.push(ControllerEvent {
            controller,
            kind: ControllerEventKind::Corrected {
                reason: reason.to_owned(),
                offset,
            },
        });
    }

    pub fn controller_events(&self) -> &crate::world::EventLog<ControllerEvent> {
        &self.controller_events
    }

    pub fn set_controller_input(
        &mut self,
        controller: InstanceId,
        name: String,
        value: Option<asterune_game_protocol::RemoteValue>,
    ) -> bool {
        let Some(component) = self.controller_mut(controller) else {
            return false;
        };
        let inputs = &mut component.runtime.custom_input;
        inputs.retain(|(existing, _)| *existing != name);
        if let Some(value) = value {
            inputs.push((name, value));
            inputs.sort_by(|a, b| a.0.cmp(&b.0));
        }
        true
    }

    pub fn controller_motion(&self, controller: InstanceId) -> Option<&Mover> {
        self.controller(controller)?.runtime.motor.as_deref()
    }

    #[doc(hidden)]
    pub fn set_movement_motion(
        &mut self,
        controller: InstanceId,
        state: crate::world::CharacterStateType,
        velocity: Vec3,
    ) -> bool {
        let Some(component) = self.controller_mut(controller) else {
            return false;
        };
        let motor = component
            .runtime
            .motor
            .get_or_insert_with(|| Box::new(Mover::new(Vec3::ZERO)));
        motor.state = state;
        motor.velocity = velocity;
        motor.grounded = matches!(
            state,
            crate::world::CharacterStateType::Running
                | crate::world::CharacterStateType::RunningNoPhysics
                | crate::world::CharacterStateType::Landed
        );
        true
    }

    pub fn teleport_controller(&mut self, controller: InstanceId, feet: Vec3, yaw: f32) -> bool {
        match self.controller_mut(controller) {
            Some(component) => {
                component.runtime.teleport = Some((feet, yaw));
                component.runtime.placed = false;
                true
            }
            None => false,
        }
    }

    pub fn push_controller(&mut self, controller: InstanceId, delta: Vec3) -> bool {
        match self.controller_mut(controller) {
            Some(component) if delta.is_finite() => {
                component.runtime.impulse += delta;
                true
            }
            _ => false,
        }
    }
}

pub fn mode_name(state: CharacterStateType) -> &'static str {
    use CharacterStateType as S;
    match state {
        S::Running | S::Landed | S::RunningNoPhysics | S::StrafingNoPhysics => "Walk",
        S::Jumping | S::Freefall | S::FallingDown => "Fall",
        S::Swimming => "Swim",
        S::Climbing => "Climb",
        S::Flying => "Fly",
        S::Seated => "Seated",
        S::Ragdoll | S::GettingUp | S::PlatformStanding | S::Dead | S::Physics | S::None => "None",
    }
}

impl World {
    pub fn movement_mode(&self, id: InstanceId) -> std::borrow::Cow<'static, str> {
        if let Some(custom) = self
            .controller(id)
            .and_then(|c| c.runtime.custom_mode.as_ref())
        {
            return std::borrow::Cow::Owned(custom.to_string());
        }
        let state = self.controller_motion(id).map(|motor| motor.state);
        std::borrow::Cow::Borrowed(mode_name(state.unwrap_or(CharacterStateType::Freefall)))
    }

    pub fn movement_airtime(&self, id: InstanceId) -> f32 {
        self.controller(id)
            .map_or(0.0, |component| component.runtime.airtime)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovementProfile {
    pub tuning: MotorTuning,
    pub walk_speed: f32,
    pub max_slope_angle: f32,
    pub jump_height: f32,
    pub can_jump: bool,
    pub can_swim: bool,
    pub can_climb: bool,
    pub fly: Option<crate::world::motor::FlyTuning>,
}

impl World {
    pub fn add_layered_move(
        &mut self,
        controller: InstanceId,
        name: String,
        velocity: Vec3,
        mix: crate::instance::MoveMix,
        duration: f32,
        gravity: bool,
        control: f32,
    ) -> Option<u32> {
        let runtime = &mut self.controller_mut(controller)?.runtime;
        runtime.next_move = runtime.next_move.wrapping_add(1).max(1);
        let id = runtime.next_move;
        runtime.moves.push(crate::instance::LayeredMove {
            id,
            name,
            velocity,
            mix,
            duration: if duration.is_nan() {
                0.0
            } else {
                duration.max(0.0)
            },
            elapsed: 0.0,
            gravity,
            control: control.clamp(0.0, 1.0),
        });
        Some(id)
    }

    pub fn cancel_layered_move(&mut self, controller: InstanceId, id: u32) -> bool {
        let Some(component) = self.controller_mut(controller) else {
            return false;
        };
        let Some(at) = component.runtime.moves.iter().position(|m| m.id == id) else {
            return false;
        };
        let done = component.runtime.moves.remove(at);
        self.controller_events.push(ControllerEvent {
            controller,
            kind: ControllerEventKind::MoveEnded {
                id: done.id,
                name: done.name,
                cancelled: true,
            },
        });
        true
    }

    pub fn launch_movement(
        &mut self,
        controller: InstanceId,
        launch: crate::world::motor::MoveLaunch,
    ) -> bool {
        let Some(component) = self.controller_mut(controller) else {
            return false;
        };
        component.runtime.launch = Some(match component.runtime.launch.take() {
            Some(earlier) if !launch.horizontal && !launch.vertical => {
                crate::world::motor::MoveLaunch {
                    velocity: earlier.velocity + launch.velocity,
                    ..earlier
                }
            }
            _ => launch,
        });
        true
    }

    pub fn set_room_step(&mut self, controller: InstanceId, step: Vec3) -> bool {
        let Some(component) = self.controller_mut(controller) else {
            return false;
        };
        component.input.room_step = Vec3::new(step.x, 0.0, step.z);
        true
    }

    /// How far its room steps have moved `controller` since this was last
    /// asked: what the headset's origin must not follow again.
    pub fn take_room_step_taken(&mut self, controller: InstanceId) -> Vec3 {
        self.controller_mut(controller)
            .map(|component| std::mem::take(&mut component.runtime.room_step_taken))
            .unwrap_or_default()
    }

    pub fn layered_moves(&self, controller: InstanceId) -> &[crate::instance::LayeredMove] {
        self.controller(controller)
            .map_or(&[], |c| &c.runtime.moves)
    }
}

impl World {
    pub fn camera_look_yaw(&self) -> Option<f32> {
        if self.vr.enabled
            && let Some(head) = self.vr.frame.head
        {
            let look = self.vr.to_world(head).1 * Vec3::NEG_Z;
            if look.x.abs() + look.z.abs() > 1e-4 {
                return Some(look.x.atan2(look.z));
            }
        }
        self.camera_yaw_of(self.current_camera()?)
    }

    pub fn above_feet(&self, id: InstanceId) -> Option<Vec3> {
        let position = self.object_position(id)?;
        let mut cursor = Some(id);
        while let Some(at) = cursor {
            if let Some(motor) = self
                .movement_in(at)
                .and_then(|controller| self.controller_motion(controller))
            {
                let up = motor.up.normalize_or(Vec3::Y);
                return Some(up * (position - motor.position).dot(up));
            }
            cursor = self.node(at).and_then(|node| node.parent);
        }
        None
    }

    pub fn camera_yaw_of(&self, camera: InstanceId) -> Option<f32> {
        let rotation = self
            .instances()
            .component::<crate::instance::CameraComponent>(camera)?
            .rotation;
        let look = rotation * Vec3::NEG_Z;
        (look.x.abs() + look.z.abs() > 1e-4).then(|| look.x.atan2(look.z))
    }
}

#[cfg(test)]
mod rest_tests {
    use glam::Vec3;

    use crate::instance::object::{BuiltinComponent, ComponentKind};
    use crate::world::World;
    use crate::world_api::{Object, Transform};

    #[test]
    fn rest_ends_when_floor_stops_colliding() {
        let mut world = World::new();
        let floor = world.spawn(
            Object::block()
                .size(Vec3::new(20.0, 1.0, 20.0))
                .anchored()
                .transform(Transform::from_position(Vec3::new(0.0, -0.5, 0.0))),
        );
        let id = world.spawn(
            Object::block()
                .size(Vec3::new(1.0, 2.0, 1.0))
                .transform(Transform::from_position(Vec3::new(0.0, 1.5, 0.0))),
        );
        world
            .add_builtin(id, BuiltinComponent::default_of(ComponentKind::Movement))
            .unwrap();
        for _ in 0..120 {
            world.step(1.0 / 60.0);
        }
        let root = world.controller_root(id).unwrap();
        assert!(
            world.movement_rests(id, root),
            "standing on the floor, it rests"
        );
        let standing = world.world_pose(root).unwrap().position.y;
        world
            .edit_builtin(
                floor,
                ComponentKind::Collider,
                "Collider.Enabled",
                |object| {
                    object.collider.as_mut().unwrap().enabled = false;
                },
            )
            .unwrap();
        for _ in 0..60 {
            world.step(1.0 / 60.0);
        }
        let now = world.world_pose(root).unwrap().position.y;
        assert!(
            now < standing - 1.0,
            "it fell through: {standing} then {now}"
        );
    }

    #[test]
    fn look_yaw_matches_camera() {
        let mut world = World::new();
        let camera = world.current_camera().expect("a world has a Camera");
        for (look, yaw) in [
            (Vec3::NEG_Z, std::f32::consts::PI),
            (Vec3::Z, 0.0),
            (Vec3::X, std::f32::consts::FRAC_PI_2),
            (Vec3::NEG_X, -std::f32::consts::FRAC_PI_2),
        ] {
            world
                .instances_mut()
                .component_mut::<crate::instance::CameraComponent>(camera)
                .unwrap()
                .rotation = glam::Quat::from_rotation_arc(Vec3::NEG_Z, look);
            let got = world.camera_look_yaw().expect("the Camera looks somewhere");
            let off = (got - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            assert!(off.abs() < 1e-4, "looking {look}: yaw {got}, not {yaw}");
        }
    }

    #[test]
    fn predicted_tick_samples_current_camera_heading() {
        let mut world = World::new();
        let id = world.spawn(
            Object::block()
                .size(Vec3::new(1.0, 2.0, 1.0))
                .transform(Transform::from_position(Vec3::new(0.0, 1.5, 0.0))),
        );
        world
            .add_builtin(id, BuiltinComponent::default_of(ComponentKind::Movement))
            .unwrap();
        world.step(1.0 / 60.0);
        let camera = world.current_camera().unwrap();
        let look = |world: &mut World, toward: Vec3| {
            world
                .instances_mut()
                .component_mut::<crate::instance::CameraComponent>(camera)
                .unwrap()
                .rotation = glam::Quat::from_rotation_arc(Vec3::NEG_Z, toward);
        };
        look(&mut world, Vec3::Z);
        let first = world.sample_tick_input(id, 1).unwrap();
        assert!(world.step_predicted(id, &first, 1.0 / 60.0));
        look(&mut world, Vec3::X);
        let second = world.sample_tick_input(id, 2).unwrap();
        assert_ne!(
            first.camera_yaw, second.camera_yaw,
            "the camera turned a quarter between them"
        );
        assert_eq!(
            world.controller(id).unwrap().input.camera_yaw,
            None,
            "the scripts gave no yaw"
        );
    }
}

#[cfg(test)]
mod room_tests {
    use glam::{Quat, Vec3};

    use crate::instance::object::{BuiltinComponent, ComponentKind};
    use crate::vr::VrFrameInput;
    use crate::world::World;
    use crate::world_api::{Object, Transform};

    fn standing() -> (World, crate::instance::InstanceId) {
        let mut world = World::new();
        world.spawn(
            Object::block()
                .size(Vec3::new(40.0, 1.0, 40.0))
                .anchored()
                .transform(Transform::from_position(Vec3::new(0.0, -0.5, 0.0))),
        );
        world.spawn(
            Object::block()
                .size(Vec3::new(10.0, 6.0, 0.4))
                .anchored()
                .transform(Transform::from_position(Vec3::new(0.0, 3.0, 1.2))),
        );
        let id = world.spawn(
            Object::block()
                .size(Vec3::new(1.0, 2.0, 1.0))
                .transform(Transform::from_position(Vec3::new(0.0, 1.5, -2.0))),
        );
        world
            .add_builtin(id, BuiltinComponent::default_of(ComponentKind::Movement))
            .unwrap();
        for _ in 0..90 {
            world.step(1.0 / 60.0);
        }
        (world, id)
    }

    fn feet(world: &World, id: crate::instance::InstanceId) -> Vec3 {
        world
            .controller_motion(id)
            .expect("it has stepped")
            .position
    }

    #[test]
    fn room_step_stops_at_walls() {
        let (mut world, id) = standing();
        world.set_vr_device(Some("Test Headset"));
        let start = feet(&world, id);
        assert!(start.y.abs() < 0.05, "it stands on the floor: {start}");

        world.set_room_step(id, Vec3::new(0.3, 0.0, 0.0));
        world.step(1.0 / 60.0);
        let moved = feet(&world, id) - start;
        assert!(
            (moved - Vec3::new(0.3, 0.0, 0.0)).length() < 0.01,
            "it stepped 0.3 m across: {moved}"
        );
        let velocity = world.controller_motion(id).unwrap().velocity;
        assert!(
            Vec3::new(velocity.x, 0.0, velocity.z).length() < 1e-3,
            "no walking left: {velocity}"
        );
        let taken = world.take_room_step_taken(id);
        assert!(
            (taken - moved).length() < 1e-4,
            "it took {taken} of the step, moving {moved}"
        );
        assert_eq!(
            world.take_room_step_taken(id),
            Vec3::ZERO,
            "each step is heard once"
        );

        let at = feet(&world, id);
        world.step(1.0 / 60.0);
        assert!(
            feet(&world, id).distance(at) < 1e-3,
            "a step is taken once, not every tick"
        );

        world.set_room_step(id, Vec3::new(0.0, 0.0, 2.0));
        world.step(1.0 / 60.0);
        let now = feet(&world, id);
        assert!(now.z < 1.0 - 0.4, "the wall stopped it: {now}");
        assert!(
            now.z > at.z + 1.5,
            "it went up to the wall: {at} then {now}"
        );
        let taken = world.take_room_step_taken(id);
        assert!(
            (taken.z - (now.z - at.z)).abs() < 1e-4,
            "it took only what the wall let it: {taken}"
        );
    }

    #[test]
    fn predicted_tick_includes_room_step() {
        let (mut client, id) = standing();
        let (mut server, server_id) = standing();
        client.set_room_step(id, Vec3::new(-0.25, 0.0, 0.4));
        let input = client.sample_tick_input(id, 1).expect("it has a Movement");
        assert_eq!(input.room_step, [-250, 400]);
        let before = feet(&server, server_id);
        assert!(server.step_predicted(server_id, &input, 1.0 / 60.0));
        let moved = feet(&server, server_id) - before;
        assert!(
            (moved - Vec3::new(-0.25, 0.0, 0.4)).length() < 0.01,
            "the server took the step: {moved}"
        );
    }

    #[test]
    fn headset_heading_controls_walk_direction() {
        let mut world = World::new();
        let near = |got: f32, want: f32| {
            ((got - want + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI)
                .abs()
                < 1e-4
        };
        let camera_yaw = world.camera_look_yaw().unwrap();
        world.set_vr_device(Some("Test Headset"));
        for (origin, head, yaw) in [
            (
                Quat::IDENTITY,
                Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
                std::f32::consts::FRAC_PI_2,
            ),
            (
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                Quat::IDENTITY,
                -std::f32::consts::FRAC_PI_2,
            ),
        ] {
            world.set_vr_frame(VrFrameInput {
                head: Some((Vec3::new(0.0, 1.6, 0.0), head)),
                origin: (Vec3::ZERO, origin),
                world_scale: 1.0,
                ..VrFrameInput::default()
            });
            let got = world.camera_look_yaw().unwrap();
            assert!(near(got, yaw), "head yaw {got}, not {yaw}");
            assert!(!near(got, camera_yaw), "not the Camera's");
        }
    }

    #[test]
    fn foot_height_is_relative_to_floor() {
        let (world, id) = standing();
        let position = world.object_position(id).unwrap();
        assert!(position.y > 0.5, "its Object is up in its body: {position}");
        let feet = position - world.above_feet(id).expect("it has a Movement");
        assert!(feet.y.abs() < 0.05, "its feet are on the floor: {feet}");
        assert_eq!((feet.x, feet.z), (position.x, position.z));
    }
}
