use std::collections::BTreeMap;

use glam::{Quat, Vec3};

use super::rig::{ROOT_POSE_PARENT, RigSkeleton};
use crate::instance::{InstanceArena, InstanceComponent, InstanceId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };

    pub fn new(translation: Vec3, rotation: Quat) -> Self {
        Self {
            translation,
            rotation,
        }
    }

    pub fn from_pair((translation, rotation): (Vec3, Quat)) -> Self {
        Self::new(translation, rotation)
    }

    pub fn pair(self) -> (Vec3, Quat) {
        (self.translation, self.rotation)
    }

    pub fn inverse(self) -> Self {
        let rotation = self.rotation.inverse();
        Self {
            translation: rotation * -self.translation,
            rotation,
        }
    }

    pub fn point(self, local: Vec3) -> Vec3 {
        self.translation + self.rotation * local
    }

    pub fn lerp(self, other: Self, alpha: f32) -> Self {
        if alpha <= 0.0 {
            return self;
        }
        if alpha >= 1.0 {
            return other;
        }
        Self {
            translation: self.translation.lerp(other.translation, alpha),
            rotation: nlerp_short(self.rotation, other.rotation, alpha),
        }
    }

    pub fn is_finite(self) -> bool {
        self.translation.is_finite() && self.rotation.is_finite()
    }
}

impl std::ops::Mul for Transform {
    type Output = Self;

    #[inline]
    fn mul(self, other: Self) -> Self {
        Self {
            translation: self.translation + self.rotation * other.translation,
            rotation: (self.rotation * other.rotation).normalize(),
        }
    }
}

pub(crate) fn nlerp_short(from: Quat, to: Quat, alpha: f32) -> Quat {
    let to = if from.dot(to) < 0.0 { -to } else { to };
    if from.dot(to) > 0.9995 {
        let mixed = from.lerp(to, alpha);
        if mixed.length_squared() <= f32::EPSILON {
            return from;
        }
        return mixed.normalize();
    }
    from.slerp(to, alpha).normalize()
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutJoint {
    pub motor: InstanceId,
    pub name: String,
    pub parent: String,
    /// The part it moves (`Right Arm`): the name a clip track uses.
    pub child: String,
    pub object0: InstanceId,
    pub object1: InstanceId,
    pub up: Option<usize>,
    pub c0: Transform,
    pub c1: Transform,
    /// How far from the root, counted in joints.
    pub depth: usize,
}

impl LayoutJoint {
    pub fn track(&self) -> &str {
        &self.child
    }

    pub fn place(&self, parent: Transform, transform: Transform) -> Transform {
        parent * self.c0 * transform * self.c1.inverse()
    }

    pub fn local(&self, parent: Transform, child: Transform) -> Transform {
        (parent * self.c0).inverse() * child * self.c1
    }

    pub fn frame(&self, parent: Transform) -> Transform {
        parent * self.c0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RigLayout {
    pub model: InstanceId,
    pub root: Option<InstanceId>,
    pub root_name: String,
    pub joints: Vec<LayoutJoint>,
    by_track: BTreeMap<String, usize>,
    ambiguous: Vec<String>,
}

impl RigLayout {
    pub fn from_arena(arena: &InstanceArena, model: InstanceId) -> Self {
        Self::from_skeleton(&RigSkeleton::from_arena(arena, model))
    }

    pub fn from_skeleton(skeleton: &RigSkeleton) -> Self {
        let mut joints: Vec<LayoutJoint> = Vec::with_capacity(skeleton.joints.len());
        let mut placing: BTreeMap<InstanceId, usize> = BTreeMap::new();
        let mut pending: Vec<&super::rig::RigJoint> = skeleton.joints.iter().collect();
        let mut placed_parts: std::collections::BTreeSet<InstanceId> =
            skeleton.root.into_iter().collect();
        loop {
            let before = pending.len();
            pending.retain(|joint| {
                if !placed_parts.contains(&joint.object0) {
                    return true;
                }
                let up = placing.get(&joint.object0).copied();
                let depth = up.map_or(0, |index| joints[index].depth + 1);
                placing.insert(joint.object1, joints.len());
                placed_parts.insert(joint.object1);
                joints.push(LayoutJoint {
                    motor: joint.id,
                    name: joint.name.clone(),
                    parent: joint.part0_name.clone(),
                    child: joint.part1_name.clone(),
                    object0: joint.object0,
                    object1: joint.object1,
                    up,
                    c0: Transform::from_pair(joint.c0),
                    c1: Transform::from_pair(joint.c1),
                    depth,
                });
                false
            });
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
        for joint in pending {
            placing.insert(joint.object1, joints.len());
            joints.push(LayoutJoint {
                motor: joint.id,
                name: joint.name.clone(),
                parent: joint.part0_name.clone(),
                child: joint.part1_name.clone(),
                object0: joint.object0,
                object1: joint.object1,
                up: None,
                c0: Transform::from_pair(joint.c0),
                c1: Transform::from_pair(joint.c1),
                depth: 0,
            });
        }
        let mut layout = Self {
            model: skeleton.model,
            root: skeleton.root,
            root_name: skeleton.root_name.clone(),
            joints,
            by_track: BTreeMap::new(),
            ambiguous: Vec::new(),
        };
        layout.index();
        layout
    }

    pub fn from_joints(joints: Vec<LayoutJoint>) -> Self {
        let mut layout = Self {
            joints,
            ..Self::default()
        };
        layout.index();
        layout
    }

    pub fn signature(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ self.model;
        for joint in &self.joints {
            hash = (hash ^ joint.motor).wrapping_mul(0x0000_0100_0000_01b3);
            for byte in joint.child.bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        hash
    }

    fn index(&mut self) {
        self.by_track.clear();
        self.ambiguous.clear();
        for (index, joint) in self.joints.iter().enumerate() {
            if self.by_track.insert(joint.child.clone(), index).is_some() {
                self.ambiguous.push(joint.child.clone());
            }
        }
        for name in &self.ambiguous {
            self.by_track.remove(name);
        }
    }

    pub fn len(&self) -> usize {
        self.joints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    pub fn index_of(&self, track: &str) -> Option<usize> {
        self.by_track.get(track).copied()
    }

    pub fn index_of_part(&self, part: InstanceId) -> Option<usize> {
        self.joints.iter().position(|joint| joint.object1 == part)
    }

    pub fn children(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        self.joints
            .iter()
            .enumerate()
            .filter(move |(_, joint)| joint.up == Some(index))
            .map(|(child, _)| child)
    }

    pub fn subtree(&self, index: usize) -> Vec<usize> {
        let mut inside = vec![false; self.joints.len()];
        let mut out = Vec::new();
        if index >= self.joints.len() {
            return out;
        }
        inside[index] = true;
        out.push(index);
        for (at, joint) in self.joints.iter().enumerate().skip(index + 1) {
            if joint.up.is_some_and(|up| inside[up]) {
                inside[at] = true;
                out.push(at);
            }
        }
        out
    }

    pub fn ancestry(&self, index: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut at = Some(index);
        while let Some(index) = at {
            if index >= self.joints.len() || out.contains(&index) {
                break;
            }
            out.push(index);
            at = self.joints[index].up;
        }
        out
    }

    pub fn refresh_frames(&mut self, arena: &InstanceArena) {
        for joint in &mut self.joints {
            if let Some(node) = arena.get(joint.motor)
                && let InstanceComponent::Joint(motor) = &node.component
            {
                joint.c0 = Transform::new(motor.c0_position, motor.c0_rotation);
                joint.c1 = Transform::new(motor.c1_position, motor.c1_rotation);
            }
        }
    }

    pub fn root_transform(&self, arena: &InstanceArena) -> Transform {
        self.root
            .and_then(|id| arena.world_pose(id))
            .map(|pose| Transform::new(pose.position, pose.rotation))
            .unwrap_or_default()
    }

    pub fn world(&self, pose: &[Transform], root: Transform) -> Vec<Transform> {
        let mut out: Vec<Transform> = Vec::with_capacity(self.joints.len());
        for (index, joint) in self.joints.iter().enumerate() {
            let parent = joint.up.map_or(root, |up| out[up]);
            let local = pose.get(index).copied().unwrap_or_default();
            out.push(joint.place(parent, local));
        }
        out
    }

    pub fn parent_world(&self, world: &[Transform], index: usize, root: Transform) -> Transform {
        self.joints[index].up.map_or(root, |up| world[up])
    }

    pub fn pivot(&self, world: &[Transform], index: usize, root: Transform) -> Vec3 {
        self.joints[index]
            .frame(self.parent_world(world, index, root))
            .translation
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pose {
    pub local: Vec<Transform>,
    pub cover: Vec<f32>,
    pub scale: Vec<Vec3>,
}

impl Pose {
    pub fn rest(joints: usize) -> Self {
        Self {
            local: vec![Transform::IDENTITY; joints],
            cover: vec![0.0; joints],
            scale: vec![Vec3::ONE; joints],
        }
    }

    pub fn len(&self) -> usize {
        self.local.len()
    }

    pub fn is_empty(&self) -> bool {
        self.local.is_empty()
    }

    pub fn reset(&mut self, joints: usize) {
        self.local.clear();
        self.local.resize(joints, Transform::IDENTITY);
        self.cover.clear();
        self.cover.resize(joints, 0.0);
        self.scale.clear();
        self.scale.resize(joints, Vec3::ONE);
    }

    pub fn scale_of(&self, index: usize) -> Vec3 {
        self.scale.get(index).copied().unwrap_or(Vec3::ONE)
    }

    fn scale_slot(&mut self, index: usize) -> &mut Vec3 {
        if self.scale.len() < self.local.len() {
            self.scale.resize(self.local.len(), Vec3::ONE);
        }
        &mut self.scale[index]
    }

    pub fn overlay(&mut self, top: &Pose, alpha: f32, mask: Option<&[f32]>) {
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        for index in 0..self.local.len().min(top.local.len()) {
            let weight = alpha
                * mask.map_or(1.0, |mask| mask.get(index).copied().unwrap_or(0.0))
                * top.cover[index];
            if weight <= 0.0 {
                continue;
            }
            self.local[index] = self.local[index].lerp(top.local[index], weight);
            let scale = self
                .scale_of(index)
                .lerp(top.scale_of(index), weight.min(1.0));
            *self.scale_slot(index) = scale;
            self.cover[index] += (1.0 - self.cover[index]) * weight;
        }
    }

    pub fn add(&mut self, delta: &Pose, alpha: f32, mask: Option<&[f32]>) {
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        for index in 0..self.local.len().min(delta.local.len()) {
            let weight = alpha
                * mask.map_or(1.0, |mask| mask.get(index).copied().unwrap_or(0.0))
                * delta.cover[index];
            if weight <= 0.0 {
                continue;
            }
            let step = Transform::IDENTITY.lerp(delta.local[index], weight);
            let base = self.local[index];
            self.local[index] = Transform {
                translation: base.translation + step.translation,
                rotation: (base.rotation * step.rotation).normalize(),
            };
            let scale =
                self.scale_of(index) * Vec3::ONE.lerp(delta.scale_of(index), weight.min(1.0));
            *self.scale_slot(index) = scale;
            self.cover[index] += (1.0 - self.cover[index]) * weight;
        }
    }

    pub fn subtract(&mut self, reference: &Pose) {
        for index in 0..self.local.len().min(reference.local.len()) {
            let base = reference.local[index];
            let pose = self.local[index];
            self.local[index] = Transform {
                translation: pose.translation - base.translation,
                rotation: (base.rotation.inverse() * pose.rotation).normalize(),
            };
            let scale = self.scale_of(index) / reference.scale_of(index).max(Vec3::splat(1.0e-6));
            *self.scale_slot(index) = scale;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PoseMix {
    translation: Vec<Vec3>,
    scale: Vec<Vec3>,
    rotation: Vec<glam::Vec4>,
    weight: Vec<f32>,
    total: f32,
}

impl PoseMix {
    pub fn new(joints: usize) -> Self {
        let mut mix = Self::default();
        mix.reset(joints);
        mix
    }

    pub fn reset(&mut self, joints: usize) {
        self.translation.clear();
        self.translation.resize(joints, Vec3::ZERO);
        self.scale.clear();
        self.scale.resize(joints, Vec3::ZERO);
        self.rotation.clear();
        self.rotation.resize(joints, glam::Vec4::ZERO);
        self.weight.clear();
        self.weight.resize(joints, 0.0);
        self.total = 0.0;
    }

    pub fn add(&mut self, pose: &Pose, weight: f32) {
        if weight <= 0.0 {
            return;
        }
        self.total += weight;
        for index in 0..self.weight.len().min(pose.local.len()) {
            let cover = pose.cover[index] * weight;
            if cover <= 0.0 {
                continue;
            }
            let mut rotation = glam::Vec4::from(pose.local[index].rotation);
            if self.weight[index] > 0.0 && rotation.dot(self.rotation[index]) < 0.0 {
                rotation = -rotation;
            }
            self.translation[index] += pose.local[index].translation * cover;
            self.scale[index] += pose.scale_of(index) * cover;
            self.rotation[index] += rotation * cover;
            self.weight[index] += cover;
        }
    }

    pub fn finish(&self, out: &mut Pose) {
        let joints = self.weight.len();
        out.reset(joints);
        if self.total <= 0.0 {
            return;
        }
        for index in 0..joints {
            let weight = self.weight[index];
            if weight <= 0.0 {
                continue;
            }
            let rotation = if self.rotation[index].length_squared() > 1.0e-12 {
                Quat::from_vec4(self.rotation[index]).normalize()
            } else {
                Quat::IDENTITY
            };
            out.local[index] = Transform::new(self.translation[index] / weight, rotation);
            out.scale[index] = self.scale[index] / weight;
            out.cover[index] = (weight / self.total).clamp(0.0, 1.0);
        }
    }
}

pub fn write_pose(arena: &mut InstanceArena, layout: &RigLayout, pose: &Pose) -> usize {
    let mut written = 0;
    for (index, joint) in layout.joints.iter().enumerate() {
        let Some(local) = pose.local.get(index).copied() else {
            continue;
        };
        if !local.is_finite() {
            continue;
        }
        let scale = inherited_scale(layout, pose, index);
        if scale.is_finite()
            && arena
                .object(joint.object1)
                .is_some_and(|part| part.pose_scale != scale)
            && let Some(part) = arena.object_mut(joint.object1)
        {
            part.pose_scale = scale;
            part.collision_scale = crate::instance::object::collision_scale_for(scale);
            written += 1;
        }
        if let Some(node) = arena.get(joint.motor)
            && let InstanceComponent::Joint(motor) = &node.component
            && motor.transform_position == local.translation
            && motor.transform_rotation == local.rotation
        {
            continue;
        }
        if let Some(node) = arena.get_mut(joint.motor)
            && let InstanceComponent::Joint(motor) = &mut node.component
        {
            motor.transform_position = local.translation;
            motor.transform_rotation = local.rotation;
            written += 1;
        }
    }
    written
}

fn inherited_scale(layout: &RigLayout, pose: &Pose, index: usize) -> Vec3 {
    let mut scale = pose.scale_of(index);
    let mut up = layout.joints[index].up;
    for _ in 0..layout.joints.len() {
        let Some(above) = up else {
            break;
        };
        scale *= pose.scale_of(above);
        up = layout.joints.get(above).and_then(|joint| joint.up);
    }
    scale
}

pub fn track_parent(joint: &LayoutJoint) -> &str {
    if joint.parent.is_empty() {
        ROOT_POSE_PARENT
    } else {
        &joint.parent
    }
}
