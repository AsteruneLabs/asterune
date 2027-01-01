use std::collections::HashSet;

use glam::Vec3;

use crate::instance::JointComponent;
use crate::instance::object::{ComponentKind, Pose};
use crate::instance::{ClassId, ComponentClass, InstanceComponent, InstanceId, PartLinkKind};
use crate::physics::{
    AssemblyInfo, ConstraintBinding, ContactGeometry, MovingAssemblyStage, PartContactEvent,
    PartLinkBinding, PhysicalLink, PhysicsTuning, QueuedImpulse, build_assemblies,
    update_network_owners,
};
use crate::schedule::{WorldStep, WorldSystem};
use crate::simulation_trace::{TraceFrame, TracePart};
use crate::world::authority::{RemoteImpulse, SimulationAuthority};
use crate::world::model::World;
use crate::world::{NetworkOwner, NetworkOwnershipRule};
use crate::{physics, schedule};

#[derive(Default)]
pub(crate) struct StepScratch {
    joints: Vec<(InstanceId, JointComponent)>,
    changed_joints: Vec<usize>,
    joints_rebuilt: bool,
    joints_binding: u64,
    constraints: Vec<ConstraintBinding>,
    links: Vec<PartLinkBinding>,
    physical_links: Vec<PhysicalLink>,
    inputs_moved: bool,
}

const GROUND_IDLE_SECONDS: f32 = 10.0;

impl World {
    pub fn simulation_settings(&self) -> crate::world::SimulationSettings {
        self.simulation_settings
    }

    pub fn set_physics_authority(&mut self, authority: crate::world::PhysicsAuthority) {
        self.simulation_settings.physics_authority = authority;
    }

    pub fn set_simulation_settings(
        &mut self,
        settings: crate::world::SimulationSettings,
    ) -> Result<(), &'static str> {
        settings.validate()?;
        self.remote_timeline
            .set_delay_ms(settings.interpolation_delay_ms);
        for track in self.remote_motion.values_mut() {
            track.configure(settings);
        }
        self.simulation_settings = settings;
        Ok(())
    }

    pub fn step(&mut self, dt: f32) {
        self.step_as(dt, SimulationAuthority::Standalone);
    }

    pub fn step_owned(&mut self, dt: f32, player_id: i64) {
        self.step_as(dt, SimulationAuthority::Client(player_id));
    }

    pub fn step_server(&mut self, dt: f32) {
        self.step_as(dt, SimulationAuthority::Server);
    }

    pub fn step_as(&mut self, dt: f32, authority: SimulationAuthority) {
        self.sync_collision_groups();
        self.settle_lighting_record();
        self.settle_project_settings();
        let step = WorldStep { dt, authority };
        for &system in schedule::world_step_order() {
            self.run_world_system(system, step);
        }
    }

    pub(crate) fn run_world_system(&mut self, system: WorldSystem, step: WorldStep) {
        match system {
            WorldSystem::Bindings => {
                if !matches!(step.authority, SimulationAuthority::Client(_)) {
                    self.step_follow_curves(step.dt);
                    if !self
                        .instances()
                        .builtin_ids(crate::instance::object::ComponentKind::CurveScatter)
                        .is_empty()
                    {
                        let _ = crate::instance::object::curve_scatter::sync(self.instances_mut());
                    }
                }
                if !self
                    .instances()
                    .builtin_ids(crate::instance::object::ComponentKind::CurveMesh)
                    .is_empty()
                {
                    let _ = crate::instance::object::curve_mesh::sync(self.instances_mut());
                }
                self.sync_ground_features();
                let now = match step.authority {
                    SimulationAuthority::Client(_) => self.remote_playback(),
                    _ => self.clock(),
                };
                self.sync_waters(now, step.dt);
                self.follow_parent_targets(step.dt);
                self.physics_bindings.refresh(&self.data_model.instances);
                self.resolve_joints();
            }
            WorldSystem::Constraints => {
                let mut scratch = std::mem::take(&mut self.step_scratch);
                self.resolve_constraints_into(
                    self.physics_bindings.constraint_ids(),
                    &mut scratch.constraints,
                    &mut scratch.links,
                );
                self.step_scratch = scratch;
            }
            WorldSystem::Assemblies => self.update_assemblies(),
            WorldSystem::Ownership => self.update_ownership(step),
            WorldSystem::Controllers => {
                let steps = self.step_movements(step.dt, step.authority);
                self.note_controller_steps(steps);
            }
            WorldSystem::Physics => {
                if !physics::enabled() {
                    return;
                }
                self.physics.set_tuning(self.physics_tuning());
                let physics_started = asterune_platform::time::Instant::now();
                let ground = self.ground();
                if let Some(ground) = &ground {
                    self.prepare_ground(ground);
                    self.ground_age += step.dt;
                    if self.ground_age >= GROUND_IDLE_SECONDS {
                        self.ground_age = 0.0;
                        ground.forget_idle();
                    }
                }
                self.physics.sync_ground(ground);
                self.physics.sync_waters(&self.waters);
                self.physics.sync_entity_colliders(&self.entities);
                let fields = self.gravity_field_samples();
                self.physics.set_gravity(self.world_gravity(), fields);
                let scene = self.physics_scene.get_mut();
                scene.sync(&self.data_model.instances);
                let scratch = &self.step_scratch;
                self.physics.step(
                    scene,
                    &mut self.data_model.instances,
                    self.gravity,
                    step.dt,
                    &scratch.joints,
                    &scratch.changed_joints,
                    scratch.joints_rebuilt,
                    &self.step_scratch.constraints,
                    &self.step_scratch.links,
                    &self.collision_groups,
                    step.authority,
                );
                self.last_step_millis = physics_started.elapsed().as_secs_f32() * 1000.0;
            }
            WorldSystem::WeldOffsets => {
                let scratch = std::mem::take(&mut self.step_scratch);
                self.capture_weld_offsets(&scratch.links);
                self.step_scratch = scratch;
            }
            WorldSystem::Explosions => {
                self.step_destruction(step.authority);
                self.process_explosions(step.authority);
            }
        }
    }

    pub(crate) fn step_follow_curves(&mut self, dt: f32) {
        let riders = self.instances().builtin_ids(ComponentKind::FollowCurve);
        let mut moves = Vec::new();
        for &id in riders.iter() {
            let Some(follow) = self.object(id).and_then(|object| object.follow_curve()) else {
                continue;
            };
            let Some(curve_id) = follow.curve.filter(|&curve| curve != id) else {
                continue;
            };
            let (Some(curve), Some(curve_world)) = (
                self.object(curve_id).and_then(|object| object.curve()),
                self.world_pose(curve_id),
            ) else {
                continue;
            };
            let table = curve.table();
            let length = table.length();
            if length <= 0.0 {
                continue;
            }
            let (mut distance, mut reversed) = (follow.distance, follow.reversed);
            if follow.playing && dt > 0.0 {
                distance += follow.speed * dt * if reversed { -1.0 } else { 1.0 };
                if curve.shape().closed || follow.end == 1 {
                    distance = distance.rem_euclid(length);
                } else if follow.end == 2 {
                    if distance > length {
                        distance = 2.0 * length - distance;
                        reversed = !reversed;
                    } else if distance < 0.0 {
                        distance = -distance;
                        reversed = !reversed;
                    }
                    distance = distance.clamp(0.0, length);
                } else {
                    distance = distance.clamp(0.0, length);
                }
            }
            let Some(sample) = table.sample(distance) else {
                continue;
            };
            let along = curve_world.rotation * sample.rotation();
            let position = curve_world.position
                + curve_world.rotation * sample.position
                + along * follow.offset;
            let Some(now) = self.world_pose(id) else {
                continue;
            };
            let rotation = if follow.align {
                let backwards = (follow.speed < 0.0) != reversed;
                if backwards {
                    along * glam::Quat::from_rotation_y(std::f32::consts::PI)
                } else {
                    along
                }
            } else {
                now.rotation
            };
            let goal = Pose::new(position, rotation);
            let moved = (now.position - goal.position).length_squared() > 1.0e-12
                || now.rotation.dot(goal.rotation).abs() < 1.0 - 1.0e-9;
            let advanced = distance != follow.distance || reversed != follow.reversed;
            moves.push((id, goal, now, distance, reversed, moved, advanced));
        }
        let inv_dt = if dt > 0.0 { dt.recip() } else { 0.0 };
        for (id, goal, now, distance, reversed, moved, advanced) in moves {
            if advanced {
                let _ = self.edit_builtin(
                    id,
                    ComponentKind::FollowCurve,
                    "FollowCurve.Distance",
                    |object| {
                        if let Some(follow) = object.follow_curve_mut() {
                            follow.distance = distance;
                            follow.reversed = reversed;
                        }
                    },
                );
            }
            let body = self.object(id).and_then(|object| object.body.as_deref());
            let kinematic =
                body.is_some_and(|body| body.mode == crate::instance::object::BodyMode::Kinematic);
            let still = body.is_none_or(|body| {
                body.linear_velocity == Vec3::ZERO && body.angular_velocity == Vec3::ZERO
            });
            if !moved && (!kinematic || still) {
                continue;
            }
            if kinematic {
                let linear = (goal.position - now.position) * inv_dt;
                let (axis, angle) = (goal.rotation * now.rotation.inverse()).to_axis_angle();
                let angle = if angle > std::f32::consts::PI {
                    angle - std::f32::consts::TAU
                } else {
                    angle
                };
                self.instances_mut()
                    .set_body_motion(id, goal, linear, axis * angle * inv_dt);
            } else {
                self.instances_mut().set_world_frame(id, goal);
            }
        }
    }

    fn follow_parent_targets(&mut self, dt: f32) {
        use crate::instance::object::{BodyMode, KinematicTarget};
        let bodies = self.instances().builtin_ids(ComponentKind::RigidBody);
        let mut moves = Vec::new();
        for &id in bodies.iter() {
            let Some(body) = self.object(id).and_then(|object| object.body.as_deref()) else {
                continue;
            };
            if body.mode != BodyMode::Kinematic || body.target != KinematicTarget::Parent {
                continue;
            }
            let goal = self.instances().parent_world(id).mul(body.parent_offset);
            let moved = |now: Pose| {
                (now.position - goal.position).length_squared() > 1.0e-12
                    || now.rotation.dot(goal.rotation).abs() < 1.0 - 1.0e-9
            };
            let Some(now) = self.world_pose(id) else {
                continue;
            };
            if moved(now) {
                moves.push((id, goal, now));
            } else if body.linear_velocity != Vec3::ZERO || body.angular_velocity != Vec3::ZERO {
                moves.push((id, goal, goal));
            }
        }
        let inv_dt = if dt > 0.0 { dt.recip() } else { 0.0 };
        for (id, goal, now) in moves {
            let linear = (goal.position - now.position) * inv_dt;
            let (axis, angle) = (goal.rotation * now.rotation.inverse()).to_axis_angle();
            let angle = if angle > std::f32::consts::PI {
                angle - std::f32::consts::TAU
            } else {
                angle
            };
            let angular = axis * angle * inv_dt;
            self.instances_mut()
                .set_body_motion(id, goal, linear, angular);
        }
    }

    fn resolve_joints(&mut self) {
        let mut scratch = std::mem::take(&mut self.step_scratch);
        let scene = self.physics_scene();
        let instances = self.instances();
        let binding = scene.binding_revision();
        let rebuilt = self.physics_bindings.rebuilt() || binding != scratch.joints_binding;
        scratch.joints_binding = binding;
        let resolve = |joint: &JointComponent| -> Option<JointComponent> {
            let (body0, offset0) = scene.anchor(instances, joint.object0?)?;
            let (body1, offset1) = scene.anchor(instances, joint.object1?)?;
            if body0 == body1 {
                return None;
            }
            let c0 = offset0.mul(Pose::new(joint.c0_position, joint.c0_rotation));
            let c1 = offset1.mul(Pose::new(joint.c1_position, joint.c1_rotation));
            let mut resolved = joint.clone();
            resolved.object0 = Some(body0);
            resolved.object1 = Some(body1);
            (resolved.c0_position, resolved.c0_rotation) = c0.into();
            (resolved.c1_position, resolved.c1_rotation) = c1.into();
            Some(resolved)
        };
        let joints = self.physics_bindings.joints();
        let mut fresh: Vec<(InstanceId, JointComponent)> = Vec::with_capacity(joints.len());
        for (id, joint) in joints {
            if let Some(resolved) = resolve(joint) {
                fresh.push((*id, resolved));
            }
        }
        scratch.changed_joints.clear();
        let same_ids = fresh.len() == scratch.joints.len()
            && fresh
                .iter()
                .zip(&scratch.joints)
                .all(|(new, old)| new.0 == old.0);
        if same_ids && !rebuilt {
            for (index, (new, old)) in fresh.iter().zip(&scratch.joints).enumerate() {
                if new.1 != old.1 {
                    scratch.changed_joints.push(index);
                }
            }
            scratch.joints_rebuilt = false;
        } else {
            scratch.joints_rebuilt = true;
        }
        scratch.joints = fresh;
        drop(scene);
        self.step_scratch = scratch;
    }

    fn update_assemblies(&mut self) {
        let scene = self.physics_scene.get_mut();
        scene.sync(&self.data_model.instances);
        self.assembly_parts.refresh(scene);
        let joints = &self.step_scratch.joints;
        let constraints = &self.step_scratch.constraints;
        let mut physical_links = std::mem::take(&mut self.step_scratch.physical_links);
        physical_links.clear();
        physical_links.extend(
            joints
                .iter()
                .filter_map(|(_, joint)| PhysicalLink::of_joint(joint))
                .chain(self.step_scratch.links.iter().filter_map(|link| {
                    (link.kind == PartLinkKind::Weld).then_some(PhysicalLink {
                        object0: link.object0,
                        object1: link.object1,
                        rigid: true,
                    })
                }))
                .chain(constraints.iter().filter_map(|binding| {
                    if binding.component.is_force() || !binding.active() {
                        return None;
                    }
                    Some(PhysicalLink {
                        object0: binding.object0?,
                        object1: binding.object1?,
                        rigid: false,
                    })
                })),
        );
        let parts = &self.assembly_parts;
        let structure_moved = parts.grouping_dirty()
            || self.step_scratch.joints_rebuilt
            || self.assemblies.is_empty()
            || physical_links != self.physical_links;
        let mut patched = false;
        if structure_moved {
            let fingerprint = physics::assembly_fingerprint(parts, &physical_links);
            if fingerprint != self.assembly_fingerprint || self.assemblies.is_empty() {
                let unchanged_links =
                    !self.step_scratch.joints_rebuilt && physical_links == self.physical_links;
                match unchanged_links
                    .then(|| {
                        physics::patch_assemblies(
                            &mut self.assemblies,
                            parts,
                            &physical_links,
                            &self.moving_assembly_stage,
                        )
                    })
                    .flatten()
                {
                    Some(made) => {
                        patched = true;
                        self.assembly_parts.apply_assembly_roots(&made);
                    }
                    None => {
                        self.assemblies = build_assemblies(parts, &physical_links);
                        self.assembly_parts.apply_assembly_roots(&self.assemblies);
                    }
                }
                self.assembly_fingerprint = fingerprint;
            }
            std::mem::swap(&mut self.physical_links, &mut physical_links);
        }
        self.step_scratch.physical_links = physical_links;
        self.step_scratch.inputs_moved = structure_moved && !patched;
        self.moving_assembly_stage.update_patched(
            &self.assemblies,
            &self.assembly_parts,
            &self.step_scratch.joints,
            structure_moved,
            structure_moved && !patched,
        );
    }

    fn update_ownership(&mut self, step: WorldStep) {
        let mut parts = std::mem::take(&mut self.assembly_parts);
        if step.authority.assigns_ownership() {
            let mut players: Vec<_> = self
                .data_model
                .player_instances()
                .map(|(id, _)| (id, self.player_body_bounds(id)))
                .collect();
            players.sort_unstable_by_key(|(id, _)| *id);
            let full =
                self.step_scratch.inputs_moved || std::mem::take(&mut self.silent_players_changed);
            let visible = (!self.replication_rules.audiences.is_empty()).then(|| {
                let scene = self.physics_scene();
                let world = &*self;
                move |player, id| {
                    world.audience_admits(id, player)
                        && scene.body(id).is_none_or(|body| {
                            body.colliders.iter().all(|&collider| {
                                collider == id || world.audience_admits(collider, player)
                            })
                        })
                }
            });
            update_network_owners(
                &mut parts,
                &self.assemblies,
                &self.moving_assembly_stage,
                &players,
                &self.silent_players,
                visible,
                self.simulation_settings.physics_authority,
                step.dt,
                full,
            );
        }
        for slot in parts.take_dirty() {
            let id = parts.ids()[slot];
            let updated = parts.parts()[slot];
            let Some(body) = self.object(id).and_then(|object| object.body.as_deref()) else {
                continue;
            };
            let changed = body.network_owner != updated.network_owner
                || body.ownership_rule != updated.network_ownership_rule;
            if !changed && body.owner_cooldown != updated.network_owner_cooldown {
                self.instances_mut()
                    .set_owner_cooldown(id, updated.network_owner_cooldown);
            }
            if changed {
                let _ = self
                    .instances_mut()
                    .edit_builtin(id, ComponentKind::RigidBody, |object| {
                        if let Some(body) = object.body.as_deref_mut() {
                            body.network_owner = updated.network_owner;
                            body.ownership_rule = updated.network_ownership_rule;
                            body.owner_cooldown = updated.network_owner_cooldown;
                        }
                    });
            }
        }
        self.assembly_parts = parts;
    }

    pub fn entity_collider_cells(&self) -> usize {
        self.physics.entity_collider_cells()
    }

    pub fn last_step_millis(&self) -> f32 {
        self.last_step_millis
    }

    pub fn assemblies(&self) -> &[AssemblyInfo] {
        &self.assemblies
    }

    pub fn moving_assembly_stage(&self) -> &MovingAssemblyStage {
        &self.moving_assembly_stage
    }

    pub fn set_silent_players(&mut self, mut players: Vec<i64>) {
        players.sort_unstable();
        if players != self.silent_players {
            self.silent_players = players;
            self.silent_players_changed = true;
        }
    }

    pub fn set_network_owner(&mut self, id: InstanceId, owner: Option<i64>) -> bool {
        let owner = owner.map_or(NetworkOwner::Server, NetworkOwner::Player);
        let Some(body) = self.body_of(id) else {
            return false;
        };
        for member in self.mechanism_bodies(body.id) {
            let _ = self
                .instances_mut()
                .edit_builtin(member, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.network_owner = owner;
                        body.ownership_rule = NetworkOwnershipRule::Manual;
                        body.owner_cooldown = 0.1;
                    }
                });
        }
        true
    }

    pub fn set_network_ownership_auto(&mut self, id: InstanceId) -> bool {
        let Some(body) = self.body_of(id) else {
            return false;
        };
        for member in self.mechanism_bodies(body.id) {
            let _ = self
                .instances_mut()
                .edit_builtin(member, ComponentKind::RigidBody, |object| {
                    if let Some(body) = object.body.as_deref_mut() {
                        body.ownership_rule = NetworkOwnershipRule::Automatic;
                        body.owner_cooldown = 0.0;
                    }
                });
        }
        true
    }

    pub fn assembly_root(&self, id: InstanceId) -> Option<InstanceId> {
        let element = self
            .physics_scene()
            .element_of(id)
            .map(|element| element.id())
            .or_else(|| self.instances().owning_body(id))?;
        self.assembly_parts
            .get(element)
            .map(|part| part.assembly_root)
    }

    pub(crate) fn mechanism_bodies(&self, body: InstanceId) -> Vec<InstanceId> {
        let root = self
            .assembly_parts
            .get(body)
            .map_or(body, |part| part.assembly_root);
        let Some(mechanism) = self
            .assemblies
            .iter()
            .find(|assembly| assembly.root == root)
            .map(|assembly| assembly.mechanism)
        else {
            return vec![body];
        };
        let scene = self.physics_scene();
        self.assemblies
            .iter()
            .filter(|assembly| assembly.mechanism == mechanism)
            .flat_map(|assembly| assembly.parts.iter().copied())
            .filter(|id| scene.body(*id).is_some())
            .collect()
    }

    fn physics_tuning(&self) -> PhysicsTuning {
        let mut tuning = PhysicsTuning {
            solver_iterations: self.simulation_settings.solver_iterations,
            max_ccd_substeps: self.simulation_settings.max_ccd_substeps,
            ..Default::default()
        };
        if let Some(id) = self.data_model.get_service(ClassId::Physics)
            && let Some(node) = self.node(id)
            && let InstanceComponent::PhysicsSettings(settings) = &node.component
        {
            tuning.allow_sleep = settings.allow_sleep;
            tuning.water_viscosity = settings.water_viscosity;
        }
        tuning
    }

    pub fn sleeping_body_count(&self) -> usize {
        self.physics.sleeping_body_count()
    }

    pub fn body_motion_state(&self, part_id: u64) -> Option<crate::physics::BodyState> {
        self.physics.body_state(part_id)
    }

    pub fn has_physics_body(&self, part_id: u64) -> bool {
        self.physics.has_body(part_id)
    }

    #[doc(hidden)]
    pub fn terrain_physics_body_count(&self) -> usize {
        self.physics.terrain_collider_count()
    }

    #[doc(hidden)]
    pub fn physics_entry_lists_match_a_rebuild(&self) -> bool {
        self.physics.entry_lists_match_a_rebuild()
    }

    pub fn physics_body_count(&self) -> usize {
        self.physics.body_count()
    }

    pub fn colliders_of(&self, id: InstanceId) -> Vec<InstanceId> {
        let scene = self.physics_scene();
        let mut colliders: Vec<InstanceId> = scene
            .body(id)
            .map(|body| body.colliders.clone())
            .unwrap_or_default();
        if scene.collider(id).is_some() && !colliders.contains(&id) {
            colliders.push(id);
        }
        colliders
    }

    pub fn touching_objects(&self, id: InstanceId) -> Vec<InstanceId> {
        let own = self.colliders_of(id);
        let diagnostics = self.physics.diagnostics();
        let mut touching: Vec<InstanceId> = own
            .iter()
            .filter_map(|collider| diagnostics.get(collider))
            .flat_map(|entry| entry.contacts.iter().copied())
            .filter(|other| *other != 0 && !own.contains(other))
            .collect();
        touching.sort_unstable();
        touching.dedup();
        touching
    }

    pub fn object_contacts(&self, id: InstanceId) -> Vec<(InstanceId, ContactGeometry)> {
        self.colliders_of(id)
            .into_iter()
            .flat_map(|collider| {
                self.physics
                    .contacts_of(collider)
                    .into_iter()
                    .map(move |contact| (collider, contact))
            })
            .collect()
    }

    pub fn contact_geometry(&self, first: u64, second: u64) -> Option<ContactGeometry> {
        self.physics.contact_geometry(first, second)
    }

    pub fn drain_part_contact_events(&mut self) -> Vec<PartContactEvent> {
        self.physics.drain_contact_events()
    }

    pub fn break_joints(&mut self, id: InstanceId) -> usize {
        let scene = self.physics_scene();
        let instances = self.instances();
        let element =
            |object: InstanceId| scene.anchor(instances, object).map(|(element, _)| element);
        let target = element(id).unwrap_or(id);
        let holds = |object: Option<InstanceId>| {
            object.is_some_and(|object| object == id || element(object) == Some(target))
        };
        let joints: Vec<_> = instances
            .iter()
            .filter_map(|node| match &node.component {
                InstanceComponent::Joint(joint) if holds(joint.object0) || holds(joint.object1) => {
                    Some(node.id)
                }
                InstanceComponent::PartLink(link)
                    if link.kind == PartLinkKind::Weld
                        && (holds(link.object0) || holds(link.object1)) =>
                {
                    Some(node.id)
                }
                _ => None,
            })
            .collect();
        drop(scene);
        let count = joints.len();
        for id in joints {
            let _ = self.instances_mut().destroy(id);
        }
        count
    }

    pub fn drain_remote_impulses(&mut self) -> Vec<RemoteImpulse> {
        std::mem::take(&mut self.remote_impulses)
    }

    pub fn apply_impulse(
        &mut self,
        id: InstanceId,
        delta_velocity: Vec3,
        delta_rot_velocity: Vec3,
    ) -> bool {
        if !delta_velocity.is_finite() || !delta_rot_velocity.is_finite() {
            return false;
        }
        let Some(body) = self.body_of(id).filter(|body| body.dynamic()) else {
            return false;
        };
        self.instances_mut()
            .edit_builtin(body.id, ComponentKind::RigidBody, |object| {
                if let Some(body) = object.body.as_deref_mut() {
                    body.linear_velocity += delta_velocity;
                    body.angular_velocity += delta_rot_velocity;
                }
            })
            .is_some()
    }

    pub fn queue_part_impulse(
        &mut self,
        id: InstanceId,
        linear: Vec3,
        at: Option<Vec3>,
        angular: Vec3,
    ) -> bool {
        let Some(body) = self.body_of(id).filter(|body| body.dynamic()) else {
            return false;
        };
        self.physics.queue_impulse(QueuedImpulse {
            part: body.id,
            linear,
            at,
            angular,
        });
        true
    }

    pub fn part_velocity_at(&self, id: InstanceId, point: Vec3) -> Option<Vec3> {
        self.object(id)?;
        let Some(body) = self.body_of(id) else {
            return Some(Vec3::ZERO);
        };
        if let Some(velocity) = self.physics.velocity_at_point(body.id, point) {
            return Some(velocity);
        }
        let center = body.world.transform_point(body.center_of_mass);
        Some(body.linear_velocity + body.angular_velocity.cross(point - center))
    }

    pub fn explosions(&self) -> impl Iterator<Item = (u64, Vec3, bool)> + '_ {
        let ids = self.instances().component_ids(ComponentClass::Explosion);
        (0..ids.len()).filter_map(move |index| {
            let node = self.node(ids[index])?;
            match &node.component {
                InstanceComponent::Explosion(value) => Some((node.id, value.position, value.fired)),
                _ => None,
            }
        })
    }

    pub fn explosion_hits(&self) -> &crate::world::EventLog<crate::world_api::ExplosionHit> {
        &self.explosion_hits
    }

    fn process_explosions(&mut self, authority: SimulationAuthority) {
        let ids = self.instances().component_ids(ComponentClass::Explosion);
        if ids.is_empty() {
            return;
        }
        let explosions: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                let node = self.node(*id)?;
                match &node.component {
                    InstanceComponent::Explosion(value)
                        if !value.fired && node.parent.is_some() =>
                    {
                        Some((node.id, value.clone()))
                    }
                    _ => None,
                }
            })
            .collect();
        let scene = self.scene_id();
        for (explosion_id, explosion) in explosions {
            let remote = matches!(authority, SimulationAuthority::Client(_))
                && !self.instances().issued_here(explosion_id);
            if !matches!(authority, SimulationAuthority::Client(_)) {
                self.explode_destructibles(
                    explosion.position,
                    explosion.blast_radius,
                    explosion.blast_pressure,
                );
            }
            let reached: Vec<(InstanceId, Vec3, f32)> = self
                .objects()
                .filter_map(|(id, object)| {
                    let size = object.size();
                    if size == Vec3::ZERO {
                        return None;
                    }
                    let position = self.world_pose(id)?.position;
                    let radius = size.length() * 0.5;
                    let reach = (position.distance(explosion.position) - radius).max(0.0);
                    (reach <= explosion.blast_radius).then_some((id, position, radius))
                })
                .collect();
            let unlink =
                explosion.blast_radius * explosion.destroy_joint_radius_percent.clamp(0.0, 1.0);
            let mut hits = Vec::with_capacity(reached.len());
            let mut pushed: HashSet<InstanceId> = HashSet::new();
            for &(id, position, radius) in &reached {
                let delta = position - explosion.position;
                let distance = delta.length();
                hits.push(crate::world_api::ExplosionHit {
                    explosion: explosion_id,
                    part: crate::world_api::Handle::new(scene, id),
                    distance,
                });
                let reach = (distance - radius).max(0.0);
                let falloff = if explosion.blast_radius <= 1e-5 {
                    0.0
                } else {
                    1.0 - (reach / explosion.blast_radius).clamp(0.0, 1.0)
                };
                if remote {
                    continue;
                }
                if distance <= unlink {
                    self.break_joints(id);
                }
                let Some(body) = self.body_of(id).filter(|body| body.dynamic()) else {
                    continue;
                };
                if !pushed.insert(body.id) {
                    continue;
                }
                let mass = body.mass.max(0.022);
                let normal = if distance < 1e-5 {
                    Vec3::Y
                } else {
                    delta / distance
                };
                let impulse = normal * explosion.blast_pressure * radius * radius * falloff / 58.16;
                let spin_axis = normal.cross(Vec3::Y);
                let spin_axis = if spin_axis.length_squared() < 1e-6 {
                    normal.cross(Vec3::X)
                } else {
                    spin_axis
                }
                .normalize_or_zero();
                let delta_velocity = impulse / mass;
                let delta_rot_velocity = spin_axis
                    * (explosion.tumble * delta_velocity.length() / radius.max(0.07))
                        .min(explosion.max_spin);
                let owner = body.network_owner;
                let _ = self.instances_mut().edit_builtin(
                    body.id,
                    ComponentKind::RigidBody,
                    |object| {
                        if let Some(body) = object.body.as_deref_mut() {
                            body.linear_velocity += delta_velocity;
                            body.angular_velocity += delta_rot_velocity;
                        }
                    },
                );
                if authority == SimulationAuthority::Server && !authority.simulates(owner) {
                    self.remote_impulses.push(RemoteImpulse {
                        body: body.id,
                        owner,
                        delta_velocity,
                        delta_rot_velocity,
                    });
                }
            }
            for hit in hits {
                self.explosion_hits.push(hit);
            }
            if let Some(node) = self.node_mut(explosion_id)
                && let InstanceComponent::Explosion(value) = &mut node.component
            {
                value.fired = true;
            }
        }
    }

    #[doc(hidden)]
    pub fn capture_trace_frame(
        &self,
        tick: u32,
        tracked: &std::collections::BTreeSet<&str>,
    ) -> TraceFrame {
        let diagnostics = self.physics.diagnostics();
        let parts = self
            .objects()
            .filter_map(|(id, object)| {
                let name = &self.node(id)?.name;
                if !tracked.contains(name.as_str()) {
                    return None;
                }
                let pose = self.world_pose(id)?;
                let body = object.body.as_deref();
                let diagnosed = diagnostics.get(&id).cloned().unwrap_or_default();
                Some(TracePart {
                    id,
                    name: name.clone(),
                    position: pose.position.to_array(),
                    rotation: pose.rotation.to_array(),
                    linear_velocity: body
                        .map_or(Vec3::ZERO, |body| body.linear_velocity)
                        .to_array(),
                    angular_velocity: body
                        .map_or(Vec3::ZERO, |body| body.angular_velocity)
                        .to_array(),
                    contacts: diagnosed.contacts,
                    sleeping: diagnosed.sleeping,
                    network_owner: match body
                        .map_or(NetworkOwner::Server, |body| body.network_owner)
                    {
                        NetworkOwner::Server => None,
                        NetworkOwner::Player(id) => Some(id),
                    },
                })
            })
            .collect();
        TraceFrame { tick, parts }
    }
}

#[cfg(test)]
#[path = "follow_curve_tests.rs"]
mod follow_curve_tests;

#[cfg(test)]
mod simulation_settings_tests {
    use super::*;

    #[test]
    fn simulation_settings_reach_solver() {
        let mut world = World::new();
        let mut settings = world.simulation_settings();
        settings.solver_iterations = 12;
        settings.max_ccd_substeps = 6;
        world.set_simulation_settings(settings).unwrap();
        let tuning = world.physics_tuning();
        assert_eq!(tuning.solver_iterations, 12);
        assert_eq!(tuning.max_ccd_substeps, 6);
    }
}
