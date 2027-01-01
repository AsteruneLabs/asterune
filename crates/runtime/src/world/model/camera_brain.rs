use std::collections::HashMap;

use glam::{EulerRot, Quat, Vec2, Vec3};

use crate::instance::object::{CameraRig, ComponentKind};
use crate::instance::{InstanceComponent, InstanceId};
use crate::world::model::World;

mod custom;
mod debug;
mod held;
pub(crate) use custom::NativeCameraBehaviour;
pub use custom::{CameraBehaviourLogic, CameraStage, RigContext};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub position: Vec3,
    pub rotation: Quat,
    pub field_of_view: f32,
}

impl Shot {
    fn blend(self, to: Shot, t: f32) -> Shot {
        Shot {
            position: self.position.lerp(to.position, t),
            rotation: self.rotation.slerp(to.rotation, t),
            field_of_view: self.field_of_view + (to.field_of_view - self.field_of_view) * t,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RigWrite {
    Number(f32),
    Vector(Vec3),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigSubject {
    pub target: Option<InstanceId>,
    pub position: Option<Vec3>,
    pub first_person: bool,
}

#[derive(Clone, Copy, Debug)]
struct Blend {
    from: Shot,
    from_rig: Option<InstanceId>,
    elapsed: f32,
    duration: f32,
    style: u8,
}

#[derive(Clone, Copy, Debug, Default)]
struct RigMemory {
    position: Option<Vec3>,
    rotation: Option<Quat>,
    clearance: Option<f32>,
    framed: Option<f32>,
    zoomed: Option<f32>,
    shot: Option<Shot>,
    aimed: Option<Shot>,
    extended: Option<Shot>,
    staged_builtin: Option<Shot>,
    aimed_builtin: Option<Shot>,
}

#[derive(Clone, Copy, Debug)]
struct StateChoice {
    child: InstanceId,
    last: Option<Shot>,
    blend: Option<Blend>,
}

#[derive(Clone, Copy, Debug)]
struct Impulse {
    source: InstanceId,
    origin: Vec3,
    down: Vec3,
    shape: u8,
    strength: f32,
    duration: f32,
    radius: f32,
    speed: f32,
    channels: u32,
    age: f32,
    lifetime: f32,
    seed: f32,
}

const SHAPE_EXPLOSION: u8 = 1;
const SHAPE_RUMBLE: u8 = 2;
const IMPULSE_REACH: f32 = 1000.0;
const MAX_IMPULSES: usize = 64;

#[derive(Debug, Default)]
struct View {
    live: Option<InstanceId>,
    enabled: HashMap<InstanceId, u64, crate::instance::BuildIdHasher>,
    clock: u64,
    memory: HashMap<InstanceId, RigMemory, crate::instance::BuildIdHasher>,
    blend: Option<Blend>,
    output: Option<Shot>,
    states: HashMap<InstanceId, StateChoice, crate::instance::BuildIdHasher>,
    default_blend: (f32, u8),
    settled: (u64, Vec<InstanceId>),
}

#[derive(Debug, Default)]
pub struct CameraBrain {
    view: View,
    view_camera: Option<InstanceId>,
    views: HashMap<InstanceId, View, crate::instance::BuildIdHasher>,
    drive: Vec<(InstanceId, Option<i64>, Option<InstanceId>)>,
    player_cameras: Vec<(i64, InstanceId)>,
    candidates: (Option<u64>, Vec<InstanceId>, Vec<InstanceId>),
    rigs: Vec<(InstanceId, CameraRig)>,
    other_rigs: Vec<(InstanceId, CameraRig)>,
    filter: Option<crate::world::WorldQueryFilter>,
    capture: Option<(Vec3, Quat, Vec3)>,
    impulses: Vec<Impulse>,
    time: f64,
    outbox: Vec<(InstanceId, f32)>,
    handed: Vec<custom::Handed>,
    solo: Option<InstanceId>,
    watch: Option<Box<debug::CameraWatch>>,
    held: Option<held::Held>,
}

const STYLE_CUT: u8 = 1;
const STYLE_EASE_IN_OUT: u8 = 2;
const STYLE_LINEAR: u8 = 3;

pub fn camera_blend_weight(style: u8, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match style {
        STYLE_CUT => 1.0,
        STYLE_LINEAR => t,
        _ => t * t * (3.0 - 2.0 * t),
    }
}

pub const CAMERA_BLEND_EASE_IN_OUT: u8 = STYLE_EASE_IN_OUT;

fn advance(blend: &mut Option<Blend>, target: Shot, dt: f32) -> Shot {
    let Some(progress) = blend else {
        return target;
    };
    progress.elapsed += dt;
    let t = if progress.duration > 0.0 {
        progress.elapsed / progress.duration
    } else {
        1.0
    };
    let shot = progress
        .from
        .blend(target, camera_blend_weight(progress.style, t));
    if t >= 1.0 {
        *blend = None;
    }
    shot
}

fn wobble(x: f32) -> f32 {
    use std::f32::consts::TAU;
    ((TAU * x).sin() + 0.5 * (TAU * 2.137 * x + 1.7).sin() + 0.25 * (TAU * 4.371 * x + 0.3).sin())
        / 1.75
}

fn noise_seed(rig: InstanceId) -> f32 {
    ((rig.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32) / (1u64 << 24) as f32 * 97.0
}

impl Impulse {
    fn push(&self, at: Vec3) -> Vec3 {
        let away = at - self.origin;
        let distance = away.length();
        let falloff = if self.radius > 0.0 {
            let near = (1.0 - distance / self.radius).clamp(0.0, 1.0);
            near * near
        } else {
            1.0
        };
        if falloff <= 0.0 {
            return Vec3::ZERO;
        }
        let arrived = if self.speed > 0.0 {
            distance / self.speed
        } else {
            0.0
        };
        let t = self.age - arrived;
        if t < 0.0 || t > self.duration || self.duration <= 0.0 {
            return Vec3::ZERO;
        }
        let u = t / self.duration;
        let strength = self.strength * falloff;
        match self.shape {
            SHAPE_EXPLOSION => {
                let out = if distance > 1e-3 {
                    away / distance
                } else {
                    -self.down
                };
                let ring = (1.0 - u) * (1.0 - u) * (std::f32::consts::TAU * 5.0 * u).cos();
                let jitter = Vec3::new(
                    wobble(t * 11.0 + self.seed),
                    wobble(t * 11.0 + self.seed + 31.0),
                    wobble(t * 11.0 + self.seed + 67.0),
                ) * 0.35;
                strength * (1.0 - u) * (out * ring + jitter)
            }
            SHAPE_RUMBLE => {
                let envelope = (std::f32::consts::PI * u).sin();
                strength
                    * envelope
                    * Vec3::new(
                        wobble(t * 13.0 + self.seed),
                        wobble(t * 13.0 + self.seed + 41.0),
                        wobble(t * 13.0 + self.seed + 83.0),
                    )
            }
            _ => strength * (std::f32::consts::PI * u).sin() * self.down,
        }
    }
}

fn approach(dt: f32, damping: f32) -> f32 {
    if damping <= 0.0 || !damping.is_finite() {
        1.0
    } else {
        1.0 - (-dt / damping).exp()
    }
}

fn look_along(direction: Vec3) -> Option<Quat> {
    let direction = direction.normalize_or_zero();
    if direction == Vec3::ZERO {
        return None;
    }
    let up = if direction.y.abs() > 0.999 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    Some(Quat::from_mat4(
        &glam::camera::rh::view::look_to_mat4(Vec3::ZERO, direction, up).inverse(),
    ))
}

fn yaw_pitch(yaw_degrees: f32, pitch_degrees: f32) -> Quat {
    Quat::from_rotation_y(yaw_degrees.to_radians())
        * Quat::from_rotation_x(pitch_degrees.to_radians())
}

fn yaw_of(rotation: Quat) -> f32 {
    let forward = rotation * -Vec3::Z;
    (-forward.x).atan2(-forward.z)
}

#[derive(Clone, Copy)]
pub struct Rail<'a> {
    pub pose: crate::instance::object::Pose,
    pub curve: &'a crate::instance::object::Curve,
}

impl Rail<'_> {
    pub fn at(&self, fraction: f32) -> Vec3 {
        let table = self.curve.table();
        let local = table
            .sample(fraction.clamp(0.0, 1.0) * table.length())
            .map_or(Vec3::ZERO, |sample| sample.position);
        self.pose.position + self.pose.rotation * local
    }

    pub fn nearest(&self, to: Vec3) -> f32 {
        let table = self.curve.table();
        let local = self.pose.rotation.inverse() * (to - self.pose.position);
        match table.nearest(local) {
            Some((distance, _)) if table.length() > 0.0 => distance / table.length(),
            _ => 0.0,
        }
    }
}

impl World {
    fn view_of(&self, camera: InstanceId) -> Option<&View> {
        let brain = &self.camera_brain;
        if brain.view_camera == Some(camera) {
            Some(&brain.view)
        } else {
            brain.views.get(&camera)
        }
    }

    pub fn camera_live_rig(&self, camera: InstanceId) -> Option<InstanceId> {
        self.view_of(camera)?.live
    }

    pub fn live_camera_rig(&self) -> Option<InstanceId> {
        self.camera_live_rig(self.current_camera()?)
    }

    pub fn camera_brain_shot(&self) -> Option<Shot> {
        let view = self.view_of(self.current_camera()?)?;
        view.live.and(view.output)
    }

    pub fn player_camera(&self, player: i64) -> Option<InstanceId> {
        if self.local_player_id() == Some(player) {
            return self.current_camera();
        }
        let camera = self
            .camera_brain
            .player_cameras
            .iter()
            .find(|(id, _)| *id == player)?
            .1;
        self.node(camera)
            .is_some_and(|node| node.class == crate::instance::ClassId::Camera)
            .then_some(camera)
    }

    pub(crate) fn set_player_camera(&mut self, player: i64, camera: Option<InstanceId>) {
        let cameras = &mut self.camera_brain.player_cameras;
        cameras.retain(|(id, _)| *id != player);
        if let Some(camera) = camera {
            cameras.push((player, camera));
        }
    }

    fn scene_frame_of(&self, id: InstanceId) -> Option<(InstanceId, Option<InstanceId>)> {
        let mut at = self.node(id)?.parent;
        while let Some(parent) = at {
            let node = self.node(parent)?;
            if let InstanceComponent::GuiObject(gui) = &node.component
                && let Some(scene) = gui.scene.as_ref()
            {
                return Some((parent, scene.current_camera));
            }
            at = node.parent;
        }
        None
    }

    pub fn live_rig_subject(&self) -> Option<RigSubject> {
        let view = self.view_of(self.current_camera()?)?;
        let object = self.world_object(self.shown_rig_in(view, view.live?))?;
        let (target, first_person) = if let Some(follow) = object.follow() {
            (follow.target, false)
        } else if let Some(orbit) = object.orbit() {
            let low = orbit.min_distance.min(orbit.max_distance);
            let high = orbit.max_distance.max(orbit.min_distance);
            (
                orbit.target,
                orbit.distance.clamp(low, high) < orbit.first_person_below,
            )
        } else if let Some(third) = object.third_person() {
            (third.target, false)
        } else if let Some(first) = object.first_person() {
            (first.target, true)
        } else {
            (None, false)
        };
        Some(RigSubject {
            target,
            position: self.camera_target(target).map(|(position, _)| position),
            first_person: first_person && target.is_some(),
        })
    }

    pub fn preview_rig_shot(&self, rig: InstanceId) -> Option<Shot> {
        let mut shown = rig;
        for _ in 0..8 {
            let Some(state) = self.object(shown)?.state_driven_rig() else {
                break;
            };
            shown = self.state_child(shown, state.target)?;
        }
        let mut filter = crate::world::WorldQueryFilter {
            respect_can_collide: true,
            ignore_water: true,
            ..Default::default()
        };
        let mut custom = custom::CustomPass::default();
        let (shot, _) = self.rig_shot_with(
            shown,
            self.object(shown)?,
            0.0,
            &RigMemory::default(),
            &mut filter,
            &mut custom,
        )?;
        Some(shot)
    }

    pub fn pilot_rig_writes(
        &self,
        rig: InstanceId,
        eye: Vec3,
        rotation: Quat,
    ) -> Vec<(&'static str, RigWrite)> {
        let mut writes = Vec::new();
        let Some(object) = self.object(rig) else {
            return writes;
        };
        let forward = rotation * -Vec3::Z;
        let look_yaw = yaw_of(rotation).to_degrees().rem_euclid(360.0);
        let look_pitch = forward.y.clamp(-1.0, 1.0).asin().to_degrees();
        let pan_tilt = object.pan_tilt().is_some();
        let mut turned = false;
        let mut aimed = object.look_at().is_some()
            || object.composer().is_some()
            || object.group_composer().is_some();
        if let Some(follow) = object.follow() {
            if let Some((at, facing)) = self.camera_target(follow.target) {
                let offset = eye - at;
                let offset = if follow.in_target_space {
                    Quat::from_rotation_y(-yaw_of(facing)) * offset
                } else {
                    offset
                };
                writes.push(("Follow.Offset", RigWrite::Vector(offset)));
            }
        } else if let Some(orbit) = object.orbit() {
            if let Some((at, _)) = self.camera_target(orbit.target) {
                let from = eye - (at + Vec3::Y * orbit.height);
                let distance = from.length();
                if distance > 1e-3 {
                    let direction = from / distance;
                    let yaw = direction
                        .x
                        .atan2(direction.z)
                        .to_degrees()
                        .rem_euclid(360.0);
                    let pitch = -direction.y.clamp(-1.0, 1.0).asin().to_degrees();
                    writes.push(("Orbit.Distance", RigWrite::Number(distance)));
                    if pan_tilt {
                        writes.push(("PanTilt.Yaw", RigWrite::Number(yaw)));
                        writes.push(("PanTilt.Pitch", RigWrite::Number(pitch)));
                    } else {
                        writes.push(("Orbit.Yaw", RigWrite::Number(yaw)));
                        writes.push(("Orbit.Pitch", RigWrite::Number(pitch)));
                    }
                    turned = true;
                }
            }
            aimed = true;
        } else if let Some(third) = object.third_person() {
            if let Some((at, _)) = self.camera_target(third.target) {
                let shoulder =
                    at + Quat::from_rotation_y(look_yaw.to_radians()) * third.shoulder_offset;
                writes.push((
                    "ThirdPerson.Distance",
                    RigWrite::Number(eye.distance(shoulder)),
                ));
            }
            aimed = true;
        } else if object.first_person().is_some() {
            aimed = true;
        } else if let Some(dolly) = object.dolly() {
            if dolly.track.is_none()
                && let Some(rail) = dolly.path.and_then(|path| self.rail(path))
            {
                writes.push(("Dolly.Position", RigWrite::Number(rail.nearest(eye))));
            }
        } else if object.state_driven_rig().is_none() {
            writes.push(("Position", RigWrite::Vector(eye)));
        }
        if pan_tilt && !turned {
            writes.push(("PanTilt.Yaw", RigWrite::Number(look_yaw)));
            writes.push(("PanTilt.Pitch", RigWrite::Number(look_pitch)));
            aimed = true;
        }
        if !aimed && object.state_driven_rig().is_none() {
            let (x, y, z) = rotation.normalize().to_euler(EulerRot::XYZ);
            writes.push((
                "Rotation",
                RigWrite::Vector(Vec3::new(x, y, z).map(f32::to_degrees)),
            ));
        }
        writes
    }

    pub fn dolly_rail(&self, rig: InstanceId, segments: usize) -> Option<(Vec<Vec3>, Vec<Vec3>)> {
        let path = self.object(rig)?.dolly()?.path?;
        let rail = self.rail(path)?;
        let shape = rail.curve.shape();
        let pieces = (shape.spans() * segments.max(1)).max(1);
        let line = (0..=pieces)
            .map(|piece| rail.at(piece as f32 / pieces as f32))
            .collect();
        let points = shape
            .points
            .iter()
            .map(|point| rail.pose.position + rail.pose.rotation * point.position)
            .collect();
        Some((line, points))
    }

    pub fn rail(&self, id: InstanceId) -> Option<Rail<'_>> {
        let curve = self.object(id)?.curve()?;
        (curve.shape().points.len() >= 2).then_some(Rail {
            pose: self.world_pose(id)?,
            curve,
        })
    }

    pub fn target_group_bounds(&self, group: InstanceId) -> Option<(Vec3, f32)> {
        self.group_frame(Some(group))
    }

    pub fn turn_live_rig(&mut self, radians: f32) -> bool {
        let Some(live) = self
            .current_camera()
            .and_then(|camera| self.view_of(camera))
            .and_then(|view| Some(self.shown_rig_in(view, view.live?)))
        else {
            return false;
        };
        self.instances_mut()
            .edit_builtin(live, ComponentKind::PanTilt, |object| {
                if let Some(pan_tilt) = object.pan_tilt_mut() {
                    pan_tilt.yaw = (pan_tilt.yaw + radians.to_degrees()).rem_euclid(360.0);
                }
            })
            .is_some()
    }

    fn shown_rig(&self, rig: InstanceId) -> InstanceId {
        self.shown_rig_in(&self.camera_brain.view, rig)
    }

    fn shown_rig_in(&self, view: &View, mut rig: InstanceId) -> InstanceId {
        if view.states.is_empty() {
            return rig;
        }
        for _ in 0..8 {
            match view.states.get(&rig) {
                Some(choice) => rig = choice.child,
                None => break,
            }
        }
        rig
    }

    pub fn generate_impulse(&mut self, source: InstanceId, force: f32) -> bool {
        let Some(impulse) = self
            .world_object(source)
            .and_then(|object| object.impulse_source())
            .cloned()
        else {
            return false;
        };
        let Some(pose) = self.world_pose(source) else {
            return false;
        };
        if !force.is_finite() {
            return false;
        }
        if self.serving {
            self.camera_brain.outbox.push((source, force));
            return true;
        }
        let reach = if impulse.radius > 0.0 {
            impulse.radius
        } else {
            IMPULSE_REACH
        };
        let travel = if impulse.propagation_speed > 0.0 {
            reach / impulse.propagation_speed
        } else {
            0.0
        };
        let brain = &mut self.camera_brain;
        let seed =
            (brain.impulses.len() as f32 * 17.31 + brain.time as f32 * 3.7).rem_euclid(1000.0);
        let impulse = Impulse {
            source,
            origin: pose.position,
            down: pose.rotation * -Vec3::Y,
            shape: impulse.shape,
            strength: impulse.strength * force,
            duration: impulse.duration.max(0.0),
            radius: impulse.radius.max(0.0),
            speed: impulse.propagation_speed.max(0.0),
            channels: impulse.channels as u32,
            age: 0.0,
            lifetime: impulse.duration.max(0.0) + travel,
            seed,
        };
        if brain.impulses.len() >= MAX_IMPULSES {
            brain.impulses.remove(0);
        }
        brain
            .impulses
            .reserve_exact(MAX_IMPULSES - brain.impulses.len());
        brain.impulses.push(impulse);
        true
    }

    pub fn drain_camera_impulses(&mut self) -> Vec<(InstanceId, f32)> {
        std::mem::take(&mut self.camera_brain.outbox)
    }

    fn mode_of(&self, id: InstanceId) -> &str {
        if let Some(custom) = self
            .controller(id)
            .and_then(|c| c.runtime.custom_mode.as_deref())
        {
            return custom;
        }
        let state = self.controller_motion(id).map(|motor| motor.state);
        super::controllers::mode_name(state.unwrap_or(crate::CharacterStateType::Freefall))
    }

    fn state_child(&self, rig: InstanceId, target: Option<InstanceId>) -> Option<InstanceId> {
        let mode = target
            .filter(|&target| self.object(target).is_some_and(|o| o.movement().is_some()))
            .map(|target| self.mode_of(target));
        let named = |name: &str| {
            self.instances()
                .child_ids(rig)
                .iter()
                .copied()
                .find(|&child| {
                    self.instances()
                        .get(child)
                        .is_some_and(|node| node.name == name)
                        && self
                            .object(child)
                            .is_some_and(|object| object.camera_rig().is_some())
                })
        };
        mode.and_then(named).or_else(|| named("Default"))
    }

    fn under_state_driven(&self, id: InstanceId) -> bool {
        self.instances()
            .get(id)
            .and_then(|node| node.parent)
            .and_then(|parent| self.object(parent))
            .is_some_and(|parent| parent.state_driven_rig().is_some())
    }

    fn group_members<'a>(
        &'a self,
        group: &'a crate::instance::object::TargetGroup,
    ) -> impl Iterator<Item = InstanceId> + 'a {
        self.instances()
            .each_tagged(&group.tag)
            .filter(move |&id| self.object(id).is_some())
    }

    fn group_frame(&self, id: Option<InstanceId>) -> Option<(Vec3, f32)> {
        let group = self.object(id?)?.target_group()?;
        let mut sum = Vec3::ZERO;
        let mut count = 0u32;
        for member in self.group_members(group) {
            if let Some((at, _)) = self.member_position(member) {
                sum += at;
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        let centre = sum / count as f32;
        let radius = self
            .group_members(group)
            .filter_map(|member| self.member_position(member))
            .map(|(at, _)| at.distance(centre))
            .fold(0.0f32, f32::max);
        Some((centre, radius + group.padding.max(0.0)))
    }

    fn member_position(&self, id: InstanceId) -> Option<(Vec3, Quat)> {
        self.member_position_of(id, self.object(id)?)
    }

    fn member_position_of(
        &self,
        id: InstanceId,
        object: &crate::instance::object::ObjectComponent,
    ) -> Option<(Vec3, Quat)> {
        let at = |id: InstanceId, object: &crate::instance::object::ObjectComponent| {
            if let Some(pose) = self.predicted_render_pose(id) {
                return Some((pose.position, pose.rotation));
            }
            if object.world_authoritative() {
                let now = object.frame;
                let pose = self
                    .body_render_pose_from(id, now)
                    .or_else(|| self.walked_render_pose(id))
                    .unwrap_or(now);
                return Some((pose.position, pose.rotation));
            }
            self.render_pose(id).or_else(|| {
                self.world_pose(id)
                    .map(|pose| (pose.position, pose.rotation))
            })
        };
        let Some(movement) = object.movement() else {
            return at(id, object);
        };
        let root = movement
            .root
            .and_then(|root| Some((root, self.object(root)?)))
            .or_else(|| {
                let root = object.animator()?.skeleton_root?;
                Some((root, self.object(root)?))
            });
        match root {
            Some((root, root_object)) if root != id => {
                at(root, root_object).or_else(|| at(id, object))
            }
            _ => at(id, object),
        }
    }

    fn camera_target(&self, id: Option<InstanceId>) -> Option<(Vec3, Quat)> {
        let id = id?;
        let object = self.object(id)?;
        if object.target_group().is_some()
            && let Some((centre, _)) = self.group_frame(Some(id))
        {
            let facing = self
                .world_pose(id)
                .map_or(Quat::IDENTITY, |pose| pose.rotation);
            return Some((centre, facing));
        }
        self.member_position_of(id, object)
    }

    pub fn set_capture_view(&mut self, view: Option<(Vec3, Vec3)>) {
        self.camera_brain.capture =
            view.and_then(|(eye, target)| Some((eye, look_along(target - eye)?, target)));
        self.write_capture_view();
    }

    pub fn capture_view(&self) -> Option<(Vec3, Vec3)> {
        self.camera_brain
            .capture
            .map(|(eye, _, target)| (eye, target))
    }

    fn write_capture_view(&mut self) -> bool {
        let Some((position, rotation, _)) = self.camera_brain.capture else {
            return false;
        };
        if let Some(camera) = self.current_camera()
            && let Some(node) = self.instances_mut().get_mut(camera)
            && let InstanceComponent::Camera(camera) = &mut node.component
        {
            camera.position = position;
            camera.rotation = rotation;
        }
        true
    }

    pub fn step_camera_brain(&mut self, dt: f32, player: Option<i64>) {
        let brain = &mut self.camera_brain;
        brain.time += f64::from(dt);
        brain.impulses.retain_mut(|impulse| {
            impulse.age += dt;
            impulse.age <= impulse.lifetime
        });
        let current = self
            .current_camera_node()
            .and_then(|(camera, node)| match &node.component {
                InstanceComponent::Camera(settings) => Some((
                    camera,
                    settings.channel_mask,
                    settings.default_blend_time,
                    settings.default_blend_style,
                )),
                _ => None,
            });
        let current_id = current.map(|(camera, ..)| camera);
        let mut rigs = std::mem::take(&mut self.camera_brain.rigs);
        rigs.clear();
        let mut drive = std::mem::take(&mut self.camera_brain.drive);
        drive.clear();
        for &(local, camera) in &self.camera_brain.player_cameras {
            if Some(camera) != current_id && self.node(camera).is_some() {
                drive.push((camera, Some(local), None));
            }
        }
        let mask = current.map_or(0, |(_, mask, ..)| mask);
        let topology = self.instances().topology_revision();
        let mut candidates = std::mem::take(&mut self.camera_brain.candidates);
        if candidates.0 != Some(topology) {
            candidates.1.clear();
            candidates.2.clear();
            for &id in self
                .instances()
                .builtin_ids(ComponentKind::CameraRig)
                .iter()
            {
                match self.object(id) {
                    Some(object) if object.in_world => {
                        if !self.under_state_driven(id) {
                            candidates.1.push(id);
                        }
                    }
                    Some(_) => candidates.2.push(id),
                    None => {}
                }
            }
            candidates.0 = Some(topology);
        }
        for &id in &candidates.1 {
            if let Some(rig) = self.object(id).and_then(|object| object.camera_rig())
                && rig.enabled
                && (rig.channels as u32) & mask != 0
            {
                rigs.push((id, rig.clone()));
            }
        }
        for &id in &candidates.2 {
            if let Some((frame, Some(camera))) = self.scene_frame_of(id)
                && Some(camera) != current_id
                && !drive.iter().any(|(known, _, _)| *known == camera)
            {
                drive.push((camera, player, Some(frame)));
            }
        }
        self.camera_brain.candidates = candidates;
        if let Some(solo) = self.camera_brain.solo
            && !rigs.iter().any(|(id, _)| *id == solo)
            && let Some(rig) = self
                .world_object(solo)
                .and_then(|object| object.camera_rig())
        {
            rigs.push((solo, rig.clone()));
        }
        for &(camera, player, frame) in &drive {
            self.step_view(camera, dt, player, frame);
        }
        self.camera_brain.drive = drive;
        if !self.camera_brain.views.is_empty() {
            let mut views = std::mem::take(&mut self.camera_brain.views);
            views.retain(|camera, _| {
                self.node(*camera)
                    .is_some_and(|node| node.class == crate::instance::ClassId::Camera)
            });
            self.camera_brain.views = views;
        }
        if !self.write_capture_view()
            && let Some((camera, _, default_time, default_style)) = current
        {
            self.load_view(camera);
            self.camera_brain.view.default_blend = (default_time, default_style);
            self.step_rigs(&rigs, dt, player, camera, default_time, default_style);
        }
        self.camera_brain.rigs = rigs;
        self.camera_brain.handed.clear();
        if self.camera_brain.watch.is_some() {
            self.record_camera_sample();
        }
    }

    fn load_view(&mut self, camera: InstanceId) {
        let brain = &mut self.camera_brain;
        if brain.view_camera == Some(camera) {
            return;
        }
        if let Some(last) = brain.view_camera {
            let parked = std::mem::take(&mut brain.view);
            brain.views.insert(last, parked);
        }
        brain.view = brain.views.remove(&camera).unwrap_or_default();
        brain.view_camera = Some(camera);
    }

    fn step_view(
        &mut self,
        camera: InstanceId,
        dt: f32,
        player: Option<i64>,
        frame: Option<InstanceId>,
    ) {
        let (mask, default_time, default_style) =
            match self.node(camera).map(|node| &node.component) {
                Some(InstanceComponent::Camera(camera)) => (
                    camera.channel_mask,
                    camera.default_blend_time,
                    camera.default_blend_style,
                ),
                _ => return,
            };
        self.load_view(camera);
        let mut rigs = std::mem::take(&mut self.camera_brain.other_rigs);
        rigs.clear();
        rigs.extend(
            self.instances()
                .builtin_ids(ComponentKind::CameraRig)
                .iter()
                .filter_map(|&id| {
                    let object = match frame {
                        None => self.world_object(id)?,
                        Some(frame) => {
                            let object = self.object(id).filter(|object| !object.in_world)?;
                            self.scene_frame_of(id).filter(|(of, _)| *of == frame)?;
                            object
                        }
                    };
                    let rig = object.camera_rig()?;
                    (rig.enabled
                        && (rig.channels as u32) & mask != 0
                        && !self.under_state_driven(id))
                    .then(|| (id, rig.clone()))
                }),
        );
        self.camera_brain.view.default_blend = (default_time, default_style);
        self.step_rigs(&rigs, dt, player, camera, default_time, default_style);
        self.camera_brain.other_rigs = rigs;
    }

    fn step_rigs(
        &mut self,
        rigs: &[(InstanceId, CameraRig)],
        dt: f32,
        player: Option<i64>,
        camera: InstanceId,
        default_time: f32,
        default_style: u8,
    ) {
        let topology = self.instances().topology_revision();
        let brain = &mut self.camera_brain.view;
        let settled = brain.settled.0 == topology
            && brain.settled.1.len() == rigs.len()
            && brain
                .settled
                .1
                .iter()
                .zip(rigs)
                .all(|(kept, (rig, _))| kept == rig);
        if !settled {
            brain
                .enabled
                .retain(|id, _| rigs.iter().any(|(rig, _)| rig == id));
            for (id, _) in rigs {
                if !brain.enabled.contains_key(id) {
                    brain.clock += 1;
                    brain.enabled.insert(*id, brain.clock);
                }
            }
            brain
                .states
                .retain(|id, _| rigs.iter().any(|(rig, _)| rig == id));
            let mut memory = std::mem::take(&mut brain.memory);
            memory.retain(|id, _| {
                rigs.iter().any(|(rig, _)| rig == id)
                    || self
                        .instances()
                        .get(*id)
                        .and_then(|node| node.parent)
                        .is_some_and(|parent| {
                            rigs.iter().any(|(rig, _)| *rig == parent)
                                && self.under_state_driven(*id)
                        })
            });
            let brain = &mut self.camera_brain.view;
            brain.memory = memory;
            brain.settled.0 = topology;
            brain.settled.1.clear();
            brain.settled.1.extend(rigs.iter().map(|(rig, _)| *rig));
        }
        let solo = self
            .camera_brain
            .solo
            .filter(|_| self.current_camera() == Some(camera));
        let brain = &mut self.camera_brain.view;
        let live = match rigs {
            [only] => Some(only),
            _ => rigs.iter().max_by_key(|(id, rig)| {
                (
                    Some(*id) == solo,
                    rig.priority,
                    brain.enabled.get(id).copied().unwrap_or(0),
                )
            }),
        }
        .map(|(id, rig)| (*id, rig.clone()));
        let Some((live, live_rig)) = live else {
            brain.live = None;
            brain.blend = None;
            brain.output = None;
            return;
        };
        if brain.live != Some(live) {
            let style = match live_rig.blend_style {
                0 => default_style,
                style => style,
            };
            let duration = if live_rig.blend_time >= 0.0 {
                live_rig.blend_time
            } else {
                default_time
            };
            brain.blend = match brain.output {
                Some(from) if brain.live.is_some() && style != STYLE_CUT && duration > 0.0 => {
                    Some(Blend {
                        from,
                        from_rig: brain.live,
                        elapsed: 0.0,
                        duration,
                        style,
                    })
                }
                _ => None,
            };
            brain.live = Some(live);
        }
        let shown = self.shown_rig(live);
        let zoom = self.steer_rig(shown, player);
        for (id, rig) in rigs {
            if *id != live && rig.update_always {
                let _ = self.rig_shot(*id, dt);
            }
        }
        let target = self.rig_shot(live, dt);
        self.zoom_rig(shown, zoom);
        let Some(target) = target else {
            return;
        };
        let brain = &mut self.camera_brain.view;
        let shot = advance(&mut brain.blend, target, dt);
        brain.output = Some(shot);
        let field_of_view = shot.field_of_view.clamp(1.0, 120.0);
        let unchanged = matches!(
            self.node(camera).map(|node| &node.component),
            Some(InstanceComponent::Camera(camera))
                if camera.position == shot.position
                    && camera.rotation == shot.rotation
                    && camera.field_of_view == field_of_view
        );
        if unchanged {
            return;
        }
        if let Some(node) = self.instances_mut().get_mut(camera)
            && let InstanceComponent::Camera(camera) = &mut node.component
        {
            camera.position = shot.position;
            camera.rotation = shot.rotation;
            camera.field_of_view = field_of_view;
        }
    }

    fn steer_rig(&mut self, rig: InstanceId, player: Option<i64>) -> f32 {
        let Some(object) = self.object(rig) else {
            return 0.0;
        };
        let read = |action: &str| match player {
            Some(player) => self.player_action(player, action),
            None => self.input.action(action),
        };
        let turn = object
            .pan_tilt()
            .filter(|pan_tilt| !pan_tilt.action.is_empty())
            .and_then(|pan_tilt| read(&pan_tilt.action))
            .map_or(Vec2::ZERO, |state| state.value.vector2());
        let zoom = object
            .orbit()
            .filter(|orbit| !orbit.zoom_action.is_empty())
            .and_then(|orbit| read(&orbit.zoom_action))
            .map_or(0.0, |state| state.value.axis1());
        if turn != Vec2::ZERO && turn.is_finite() {
            let _ = self
                .instances_mut()
                .edit_builtin(rig, ComponentKind::PanTilt, |object| {
                    if let Some(pan_tilt) = object.pan_tilt_mut() {
                        pan_tilt.yaw =
                            (pan_tilt.yaw - turn.x * pan_tilt.sensitivity).rem_euclid(360.0);
                        let (low, high) = (
                            pan_tilt.min_pitch.min(pan_tilt.max_pitch),
                            pan_tilt.max_pitch.max(pan_tilt.min_pitch),
                        );
                        pan_tilt.pitch =
                            (pan_tilt.pitch - turn.y * pan_tilt.sensitivity).clamp(low, high);
                    }
                });
        }
        zoom
    }

    fn zoom_rig(&mut self, rig: InstanceId, zoom: f32) {
        if zoom != 0.0 && zoom.is_finite() {
            let _ = self
                .instances_mut()
                .edit_builtin(rig, ComponentKind::Orbit, |object| {
                    if let Some(orbit) = object.orbit_mut() {
                        let (low, high) = (
                            orbit.min_distance.min(orbit.max_distance),
                            orbit.max_distance.max(orbit.min_distance),
                        );
                        let first_person = orbit.first_person_below;
                        let has_first_person = first_person > low;
                        let zoomed = if zoom > 0.0 {
                            orbit.distance / (1.0 + 0.25 * zoom)
                        } else {
                            orbit.distance * (1.0 - 0.25 * zoom)
                        };
                        let zoomed = if has_first_person && zoom > 0.0 && zoomed < first_person {
                            low
                        } else if has_first_person && zoom < 0.0 && orbit.distance < first_person {
                            zoomed.max(first_person)
                        } else {
                            zoomed
                        };
                        orbit.distance = zoomed.clamp(low, high);
                    }
                });
        }
    }

    fn rig_shot(&mut self, rig: InstanceId, dt: f32) -> Option<Shot> {
        let mut filter =
            self.camera_brain
                .filter
                .take()
                .unwrap_or_else(|| crate::world::WorldQueryFilter {
                    respect_can_collide: true,
                    ignore_water: true,
                    ..Default::default()
                });
        let mut custom = self.take_custom_pass();
        const FRESH: RigMemory = RigMemory {
            position: None,
            rotation: None,
            clearance: None,
            framed: None,
            zoomed: None,
            shot: None,
            aimed: None,
            extended: None,
            staged_builtin: None,
            aimed_builtin: None,
        };
        let shot = match self.object(rig) {
            Some(object) if object.state_driven_rig().is_some() => {
                Err(object.state_driven_rig().and_then(|state| state.target))
            }
            Some(object) => {
                let memory = self.camera_brain.view.memory.get(&rig).unwrap_or(&FRESH);
                Ok(self.rig_shot_with(rig, object, dt, memory, &mut filter, &mut custom))
            }
            None => Ok(None),
        };
        self.return_custom_pass(custom);
        self.camera_brain.filter = Some(filter);
        let (shot, memory) = match shot {
            Ok(shot) => shot?,
            Err(target) => return self.state_driven_shot(rig, target, dt),
        };
        match self.camera_brain.view.memory.get_mut(&rig) {
            Some(kept) => *kept = memory,
            None => {
                self.camera_brain.view.memory.insert(rig, memory);
            }
        }
        Some(shot)
    }

    fn state_driven_shot(
        &mut self,
        rig: InstanceId,
        target: Option<InstanceId>,
        dt: f32,
    ) -> Option<Shot> {
        let child = self.state_child(rig, target)?;
        let previous = self
            .camera_brain
            .view
            .states
            .get(&rig)
            .map(|choice| choice.child);
        if previous != Some(child) {
            self.camera_brain.view.memory.remove(&child);
        }
        let shot = self.rig_shot(child, dt)?;
        let (blend_time, blend_style) = self
            .object(child)
            .and_then(|object| object.camera_rig())
            .map_or((-1.0, 0), |rig| (rig.blend_time, rig.blend_style));
        let (default_time, default_style) = self.camera_brain.view.default_blend;
        let style = if blend_style == 0 {
            default_style
        } else {
            blend_style
        };
        let duration = if blend_time >= 0.0 {
            blend_time
        } else {
            default_time
        };
        let choice = self
            .camera_brain
            .view
            .states
            .entry(rig)
            .or_insert(StateChoice {
                child,
                last: None,
                blend: None,
            });
        if choice.child != child {
            choice.blend = match choice.last {
                Some(from) if style != STYLE_CUT && duration > 0.0 => Some(Blend {
                    from,
                    from_rig: Some(choice.child),
                    elapsed: 0.0,
                    duration,
                    style,
                }),
                _ => None,
            };
            choice.child = child;
        }
        let blended = advance(&mut choice.blend, shot, dt);
        choice.last = Some(blended);
        let object = self.object(rig)?;
        let mut finished = self.finish_shot(rig, object, blended);
        let mut custom = self.take_custom_pass();
        let extended =
            self.shape_custom(&mut custom, rig, CameraStage::Extension, dt, &mut finished);
        self.return_custom_pass(custom);
        let memory = self.camera_brain.view.memory.entry(rig).or_default();
        memory.shot = Some(finished);
        memory.aimed = Some(blended);
        memory.extended = Some(extended);
        Some(finished)
    }

    fn finish_shot(
        &self,
        rig: InstanceId,
        object: &crate::instance::object::ObjectComponent,
        mut shot: Shot,
    ) -> Shot {
        if let Some(confiner) = object.confiner()
            && let Some(bounds) = confiner.bounds
            && let Some(size) = self
                .object(bounds)
                .and_then(|bounds| bounds.geometry.as_ref())
                .map(|g| g.size)
            && let Some(pose) = self.world_pose(bounds)
        {
            let half = (size * 0.5 - Vec3::splat(confiner.padding)).max(Vec3::ZERO);
            let local = pose.rotation.inverse() * (shot.position - pose.position);
            shot.position = pose.position + pose.rotation * local.clamp(-half, half);
        }
        if let Some(noise) = object.camera_noise() {
            let seed = noise_seed(rig);
            let x = (self.camera_brain.time * f64::from(noise.frequency.max(0.0))).rem_euclid(1.0e6)
                as f32
                + seed;
            let turn = noise.amplitude.to_radians();
            shot.rotation = (shot.rotation
                * Quat::from_euler(
                    EulerRot::YXZ,
                    turn * wobble(x),
                    turn * wobble(x + 17.3),
                    0.5 * turn * wobble(x + 41.9),
                ))
            .normalize();
            if noise.position_amplitude != 0.0 {
                shot.position += shot.rotation
                    * Vec3::new(wobble(x + 5.1), wobble(x + 23.7), wobble(x + 59.3))
                    * noise.position_amplitude;
            }
        }
        if let Some(listener) = object.impulse_listener() {
            let channels = listener.channels as u32;
            let push: Vec3 = self
                .camera_brain
                .impulses
                .iter()
                .filter(|impulse| impulse.channels & channels != 0)
                .map(|impulse| impulse.push(shot.position))
                .sum();
            if push.is_finite() {
                shot.position += push * listener.gain;
            }
        }
        shot
    }

    fn rig_shot_with(
        &self,
        rig: InstanceId,
        object: &crate::instance::object::ObjectComponent,
        dt: f32,
        memory: &RigMemory,
        filter: &mut crate::world::WorldQueryFilter,
        custom: &mut custom::CustomPass,
    ) -> Option<(Shot, RigMemory)> {
        let field_of_view = object.camera_rig()?.field_of_view;
        let own_pose = std::cell::Cell::new(None::<crate::instance::object::Pose>);
        let own = || match own_pose.get() {
            Some(pose) => pose,
            None => {
                let pose = self
                    .render_pose(rig)
                    .map(Into::into)
                    .or_else(|| self.world_pose(rig))
                    .unwrap_or_default();
                own_pose.set(Some(pose));
                pose
            }
        };
        let pan_tilt = object.pan_tilt().map(|p| yaw_pitch(p.yaw, p.pitch));
        let mut implied: Option<Quat> = None;
        let mut pivot: Option<(Vec3, Option<InstanceId>)> = None;
        let mut zoomed = None;
        let (goal, damping) = if let Some(follow) = object.follow() {
            let (at, facing) = self
                .camera_target(follow.target)
                .unwrap_or_else(|| (own().position, own().rotation));
            let offset = if follow.in_target_space {
                Quat::from_rotation_y(yaw_of(facing)) * follow.offset
            } else {
                follow.offset
            };
            pivot = Some((at, follow.target));
            (at + offset, follow.damping)
        } else if let Some(orbit) = object.orbit() {
            let (at, _) = self
                .camera_target(orbit.target)
                .unwrap_or_else(|| (own().position, own().rotation));
            let turn = pan_tilt.unwrap_or_else(|| yaw_pitch(orbit.yaw, orbit.pitch));
            let wanted = orbit.distance.clamp(
                orbit.min_distance.min(orbit.max_distance),
                orbit.max_distance.max(orbit.min_distance),
            );
            let distance = match memory.zoomed {
                Some(shown)
                    if orbit.zoom_damping > 0.0
                        && orbit.zoom_damping.is_finite()
                        && wanted >= orbit.first_person_below =>
                {
                    let shown = shown.max(orbit.first_person_below);
                    shown + (wanted - shown) * approach(dt, orbit.zoom_damping)
                }
                _ => wanted,
            };
            zoomed = Some(distance);
            implied = Some(turn);
            let centre = at + Vec3::Y * orbit.height;
            if distance < orbit.first_person_below {
                (centre, 0.0)
            } else {
                pivot = Some((centre, orbit.target));
                (centre + turn * Vec3::Z * distance, orbit.damping)
            }
        } else if let Some(third) = object.third_person() {
            let (at, facing) = self
                .camera_target(third.target)
                .unwrap_or_else(|| (own().position, own().rotation));
            let turn = pan_tilt.unwrap_or_else(|| Quat::from_rotation_y(yaw_of(facing)));
            let shoulder = at + Quat::from_rotation_y(yaw_of(turn)) * third.shoulder_offset;
            implied = Some(turn);
            pivot = Some((shoulder, third.target));
            (shoulder + turn * Vec3::Z * third.distance, third.damping)
        } else if let Some(first) = object.first_person() {
            let (at, facing) = self
                .camera_target(first.target)
                .unwrap_or_else(|| (own().position, own().rotation));
            implied = Some(pan_tilt.unwrap_or(facing));
            (at + Vec3::Y * first.height, 0.0)
        } else if let Some(dolly) = object.dolly() {
            let rail = dolly.path.and_then(|path| self.rail(path));
            let at = match (self.camera_target(dolly.track), rail) {
                (Some((tracked, _)), Some(rail)) => rail.nearest(tracked),
                _ => dolly.position,
            };
            let on_rail = rail.map_or_else(|| own().position, |rail| rail.at(at));
            (on_rail, dolly.damping)
        } else {
            (own().position, 0.0)
        };
        let mut placed = match memory.position {
            Some(previous) if damping > 0.0 && damping.is_finite() => {
                previous.lerp(goal, approach(dt, damping))
            }
            _ => goal,
        };
        let mut field_of_view = field_of_view;
        let facing = implied.unwrap_or_else(|| own().rotation);
        let mut staged = Shot {
            position: placed,
            rotation: facing,
            field_of_view,
        };
        let staged_builtin = staged;
        self.shape_custom(custom, rig, CameraStage::Position, dt, &mut staged);
        if staged.rotation != facing {
            implied = Some(staged.rotation);
        }
        placed = staged.position;
        field_of_view = staged.field_of_view;
        let mut framed = None;
        let mut framing_from = placed;
        let group = object
            .group_composer()
            .and_then(|composer| Some((composer, self.group_frame(composer.target)?)));
        if let Some((composer, (centre, radius))) = group {
            let away = placed - centre;
            let direction = away
                .try_normalize()
                .unwrap_or_else(|| own().rotation * Vec3::Z);
            let share = composer.framing.clamp(0.05, 1.0);
            let reframe = |goal: f32| match memory.framed {
                Some(previous) => previous + (goal - previous) * approach(dt, composer.damping),
                None => goal,
            };
            if composer.adjust_field_of_view {
                let distance = away.length().max(1e-3);
                let (low, high) = (
                    composer.min_field_of_view.min(composer.max_field_of_view),
                    composer.max_field_of_view.max(composer.min_field_of_view),
                );
                let goal = (2.0 * (radius / (distance * share)).atan())
                    .to_degrees()
                    .clamp(low, high);
                let value = reframe(goal);
                field_of_view = value;
                framed = Some(value);
            } else {
                let half = (field_of_view.clamp(1.0, 120.0) * 0.5).to_radians();
                let (low, high) = (
                    composer.min_distance.min(composer.max_distance),
                    composer.max_distance.max(composer.min_distance),
                );
                let goal = (radius / (share * half.tan())).clamp(low, high);
                let value = reframe(goal);
                framing_from = centre + direction * value;
                framed = Some(value);
            }
            if pivot.is_none() {
                pivot = Some((centre, None));
            }
        }
        let placed_shot = framing_from;
        let (position, clearance) =
            match (object.camera_collision().filter(|_| object.in_world), pivot) {
                (Some(collision), Some((pivot, target))) => {
                    filter.filter_descendants.clear();
                    filter
                        .filter_descendants
                        .extend(target.into_iter().chain([rig]));
                    self.clear_of_walls(
                        filter,
                        collision.radius,
                        collision.damping,
                        pivot,
                        placed_shot,
                        memory.clearance,
                        dt,
                    )
                }
                _ => (placed_shot, None),
            };
        let (aimed, aim_damping) = if let Some((_, (centre, _))) = group {
            (look_along(centre - position), 0.0)
        } else if let Some(look) = object.look_at() {
            let goal = self
                .camera_target(look.target)
                .and_then(|(at, _)| look_along(at + look.offset - position));
            (goal, look.damping)
        } else if let Some(composer) = object.composer() {
            let current = memory
                .rotation
                .or(implied)
                .unwrap_or_else(|| own().rotation);
            let goal = self.camera_target(composer.target).map(|(at, _)| {
                self.compose(
                    composer,
                    position,
                    current,
                    at + composer.offset,
                    field_of_view,
                    dt,
                )
            });
            (goal, 0.0)
        } else if pan_tilt.is_some() && implied.is_none() {
            (pan_tilt, 0.0)
        } else {
            (implied, 0.0)
        };
        let goal_rotation = aimed.unwrap_or_else(|| own().rotation);
        let rotation = match memory.rotation {
            Some(previous) if aim_damping > 0.0 && aim_damping.is_finite() => {
                previous.slerp(goal_rotation, approach(dt, aim_damping))
            }
            _ => goal_rotation,
        }
        .normalize();
        let mut aimed = Shot {
            position,
            rotation,
            field_of_view,
        };
        let aimed_builtin = aimed;
        self.shape_custom(custom, rig, CameraStage::Aim, dt, &mut aimed);
        let mut shot = self.finish_shot(rig, object, aimed);
        let extended = self.shape_custom(custom, rig, CameraStage::Extension, dt, &mut shot);
        let memory = RigMemory {
            position: Some(placed),
            rotation: Some(aimed.rotation),
            clearance,
            framed,
            zoomed,
            shot: Some(shot),
            aimed: Some(aimed),
            extended: Some(extended),
            staged_builtin: Some(staged_builtin),
            aimed_builtin: Some(aimed_builtin),
        };
        Some((shot, memory))
    }

    #[allow(clippy::too_many_arguments)]
    fn clear_of_walls(
        &self,
        filter: &crate::world::WorldQueryFilter,
        radius: f32,
        damping: f32,
        pivot: Vec3,
        placed: Vec3,
        held: Option<f32>,
        dt: f32,
    ) -> (Vec3, Option<f32>) {
        let out = placed - pivot;
        let length = out.length();
        if length <= 1e-4 || !length.is_finite() {
            return (placed, None);
        }
        let direction = out / length;
        let allowed = self
            .sphere_sweep(pivot, radius.max(0.001), out, filter)
            .map_or(length, |hit| hit.distance.clamp(0.0, length));
        let clearance = match held {
            Some(held) if allowed > held => held + (allowed - held) * approach(dt, damping),
            _ => allowed,
        }
        .min(length);
        let held = (clearance < length - 1e-4).then_some(clearance);
        (pivot + direction * clearance, held)
    }

    fn compose(
        &self,
        composer: &crate::instance::object::Composer,
        position: Vec3,
        current: Quat,
        point: Vec3,
        field_of_view: f32,
        dt: f32,
    ) -> Quat {
        let local = current.inverse() * (point - position);
        if local.z >= -1e-4 {
            return look_along(point - position).unwrap_or(current);
        }
        let vertical = field_of_view.clamp(1.0, 120.0).to_radians();
        let ((width, height), _) = self.gui_viewport();
        let aspect = if height > 0 {
            width as f32 / height as f32
        } else {
            16.0 / 9.0
        };
        let horizontal = 2.0 * ((vertical * 0.5).tan() * aspect).atan();
        let across = local.x.atan2(-local.z) - (composer.screen_x - 0.5) * horizontal;
        let down = local.y.atan2(-local.z) + (composer.screen_y - 0.5) * vertical;
        let step = |error: f32, dead: f32, soft: f32| -> f32 {
            let dead = dead.clamp(0.0, 1.0) * 0.5;
            let soft = soft.max(dead * 2.0).clamp(0.0, 1.0) * 0.5;
            if error.abs() <= dead {
                return 0.0;
            }
            let wanted = error - dead * error.signum();
            let mut moved = wanted * approach(dt, composer.damping);
            if (error - moved).abs() > soft {
                moved = error - soft * error.signum();
            }
            moved
        };
        let turn_right = step(
            across,
            composer.dead_zone_width * horizontal,
            composer.soft_zone_width * horizontal,
        );
        let turn_up = step(
            down,
            composer.dead_zone_height * vertical,
            composer.soft_zone_height * vertical,
        );
        let forward = current * -Vec3::Z;
        let yaw = (-forward.x).atan2(-forward.z) - turn_right;
        let pitch = forward.y.clamp(-1.0, 1.0).asin() + turn_up;
        Quat::from_euler(EulerRot::YXZ, yaw, pitch.clamp(-1.55, 1.55), 0.0)
    }
}

#[cfg(test)]
mod tests;
