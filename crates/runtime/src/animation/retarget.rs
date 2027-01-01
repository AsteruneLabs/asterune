use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use super::character::{HumanBone, Side, bone_of, classify, normalise};
use super::pose::{LayoutJoint, Pose, RigLayout, Transform};

pub const RETARGET_VERSION: u32 = 1;

fn version() -> u32 {
    RETARGET_VERSION
}

fn identity() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceJoint {
    pub name: String,
    pub parent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<usize>,
    pub rest: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bone: Option<[f32; 3]>,
    #[serde(default)]
    pub pivot: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSkeleton {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub joints: Vec<SourceJoint>,
    #[serde(default)]
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetargetEntry {
    pub source: String,
    pub target: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetargetProfileDef {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub source: SourceSkeleton,
    #[serde(default)]
    pub entries: Vec<RetargetEntry>,
    #[serde(default = "identity")]
    pub facing: [f32; 4],
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default = "yes")]
    pub match_rest: bool,
    #[serde(default = "yes")]
    pub translation: bool,
}

impl Default for RetargetProfileDef {
    fn default() -> Self {
        Self {
            version: RETARGET_VERSION,
            source: SourceSkeleton::default(),
            entries: Vec::new(),
            facing: identity(),
            scale: 1.0,
            match_rest: true,
            translation: true,
        }
    }
}

impl RetargetProfileDef {
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_json::from_str(text)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }

    pub fn facing(&self) -> Quat {
        let quat = Quat::from_array(self.facing);
        if quat.is_finite() && quat.length_squared() > 1.0e-6 {
            quat.normalize()
        } else {
            Quat::IDENTITY
        }
    }

    pub fn entry_for_target(&self, target: &str) -> Option<&RetargetEntry> {
        self.entries
            .iter()
            .find(|entry| entry.enabled && entry.target == target)
    }

    pub fn map(&mut self, source: &str, target: &str) {
        self.entries.retain(|entry| entry.target != target);
        if !source.is_empty() {
            self.entries.push(RetargetEntry {
                source: source.to_owned(),
                target: target.to_owned(),
                enabled: true,
            });
        }
    }

    pub fn applies_to(&self, tracks: &[&str], target: &RigLayout) -> bool {
        if self.source.joints.is_empty() || self.entries.is_empty() {
            return false;
        }
        let source = tracks
            .iter()
            .filter(|track| self.source.joints.iter().any(|joint| joint.name == **track))
            .count();
        let native = tracks
            .iter()
            .filter(|track| target.index_of(track).is_some())
            .count();
        source > native
    }
}

impl SourceSkeleton {
    pub fn capture(name: impl Into<String>, layout: &RigLayout) -> Self {
        let rest = Pose::rest(layout.len());
        let world = layout.world(&rest.local, Transform::IDENTITY);
        let mut joints = Vec::with_capacity(layout.len());
        let mut low = f32::INFINITY;
        let mut high = f32::NEG_INFINITY;
        for (index, joint) in layout.joints.iter().enumerate() {
            let frame = joint.frame(layout.parent_world(&world, index, Transform::IDENTITY));
            let pivot = frame.translation;
            for y in [pivot.y, world[index].translation.y] {
                low = low.min(y);
                high = high.max(y);
            }
            joints.push(SourceJoint {
                name: joint.child.clone(),
                parent: joint.parent.clone(),
                up: joint.up,
                rest: frame.rotation.normalize().to_array(),
                bone: bone_direction(layout, &world, index).map(|bone| bone.to_array()),
                pivot: pivot.to_array(),
            });
        }
        Self {
            name: name.into(),
            joints,
            height: if high > low { high - low } else { 0.0 },
        }
    }

    pub fn layout(&self) -> RigLayout {
        let mut joints: Vec<LayoutJoint> = Vec::with_capacity(self.joints.len());
        for (index, joint) in self.joints.iter().enumerate() {
            let depth = joint
                .up
                .and_then(|up| joints.get(up))
                .map_or(0, |up| up.depth + 1);
            joints.push(LayoutJoint {
                motor: index as u64 + 1,
                name: joint.name.clone(),
                parent: joint.parent.clone(),
                child: joint.name.clone(),
                object0: 0,
                object1: index as u64 + 1,
                up: joint.up.filter(|up| *up < index),
                c0: Transform::IDENTITY,
                c1: Transform::IDENTITY,
                depth,
            });
        }
        RigLayout::from_joints(joints)
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|joint| joint.name == name)
    }
}

fn bone_direction(layout: &RigLayout, world: &[Transform], index: usize) -> Option<Vec3> {
    let pivot = layout.pivot(world, index, Transform::IDENTITY);
    let children: Vec<Vec3> = layout
        .children(index)
        .map(|child| layout.pivot(world, child, Transform::IDENTITY))
        .collect();
    let toward = if children.is_empty() {
        world[index].translation
    } else {
        children.iter().copied().sum::<Vec3>() / children.len() as f32
    };
    let direction = toward - pivot;
    (direction.length_squared() > 1.0e-6).then(|| direction.normalize())
}

pub fn auto_map(source: &SourceSkeleton, target: &RigLayout) -> Vec<RetargetEntry> {
    let source_layout = source.layout();
    let source_bones = classify(&source_layout);
    let target_bones = classify(target);
    let mut used = vec![false; source.joints.len()];
    let mut entries: Vec<RetargetEntry> = Vec::new();
    let mut pick = |target_index: usize, source_index: usize, used: &mut Vec<bool>| {
        used[source_index] = true;
        entries.push(RetargetEntry {
            source: source.joints[source_index].name.clone(),
            target: target.joints[target_index].child.clone(),
            enabled: true,
        });
    };
    let mut mapped = vec![false; target.len()];
    for (index, joint) in target.joints.iter().enumerate() {
        if let Some(found) = source.index_of(&joint.child).filter(|found| !used[*found]) {
            pick(index, found, &mut used);
            mapped[index] = true;
        }
    }
    for (index, bone) in target_bones.iter().enumerate() {
        if mapped[index] {
            continue;
        }
        let Some(bone) = bone else {
            continue;
        };
        if let Some(found) = source_bones
            .iter()
            .enumerate()
            .find(|(at, candidate)| !used[*at] && **candidate == Some(*bone))
            .map(|(at, _)| at)
        {
            pick(index, found, &mut used);
            mapped[index] = true;
        }
    }
    for (index, joint) in target.joints.iter().enumerate() {
        if mapped[index] {
            continue;
        }
        let wanted = normalise(&joint.child);
        if let Some(found) = source
            .joints
            .iter()
            .enumerate()
            .find(|(at, candidate)| !used[*at] && normalise(&candidate.name) == wanted)
            .map(|(at, _)| at)
        {
            pick(index, found, &mut used);
        }
    }
    entries.sort_by_key(|entry| target.index_of(&entry.target).unwrap_or(usize::MAX));
    entries
}

fn body_axes(layout: &RigLayout) -> Option<(Vec3, Vec3)> {
    let bones = classify(layout);
    let world = layout.world(&Pose::rest(layout.len()).local, Transform::IDENTITY);
    let pivot_of = |wanted: HumanBone| -> Option<Vec3> {
        let index = bones.iter().position(|bone| *bone == Some(wanted))?;
        Some(layout.pivot(&world, index, Transform::IDENTITY))
    };
    let right = [
        (
            HumanBone::UpperArm(Side::Right),
            HumanBone::UpperArm(Side::Left),
        ),
        (
            HumanBone::UpperLeg(Side::Right),
            HumanBone::UpperLeg(Side::Left),
        ),
        (
            HumanBone::Shoulder(Side::Right),
            HumanBone::Shoulder(Side::Left),
        ),
    ]
    .into_iter()
    .find_map(|(r, l)| Some(pivot_of(r)? - pivot_of(l)?))
    .filter(|right| right.length_squared() > 1.0e-6)?;
    let low = pivot_of(HumanBone::Hips)
        .or_else(|| pivot_of(HumanBone::Spine))
        .or_else(|| {
            let left = pivot_of(HumanBone::UpperLeg(Side::Left))?;
            let right = pivot_of(HumanBone::UpperLeg(Side::Right))?;
            Some((left + right) * 0.5)
        })?;
    let high = pivot_of(HumanBone::Head).or_else(|| pivot_of(HumanBone::Neck))?;
    let up = high - low;
    if up.length_squared() <= 1.0e-6 {
        return None;
    }
    let up = up.normalize();
    let right = (right - up * right.dot(up)).normalize();
    right.is_finite().then_some((right, up))
}

pub fn detect_facing(source: &SourceSkeleton, target: &RigLayout) -> Option<Quat> {
    let source_layout = rest_layout(source);
    let (source_right, source_up) = body_axes(&source_layout)?;
    let (target_right, target_up) = body_axes(target)?;
    let basis = |right: Vec3, up: Vec3| glam::Mat3::from_cols(right, up, right.cross(up));
    let from = basis(source_right, source_up);
    let to = basis(target_right, target_up);
    let turn = Quat::from_mat3(&(to * from.transpose())).normalize();
    turn.is_finite().then_some(turn)
}

fn rest_layout(source: &SourceSkeleton) -> RigLayout {
    let mut layout = source.layout();
    for (index, joint) in source.joints.iter().enumerate() {
        let rest = Transform::new(Vec3::from(joint.pivot), Quat::from_array(joint.rest));
        let parent = joint
            .up
            .and_then(|up| source.joints.get(up))
            .map_or(Transform::IDENTITY, |up| {
                Transform::new(Vec3::from(up.pivot), Quat::from_array(up.rest))
            });
        layout.joints[index].c0 = parent.inverse() * rest;
    }
    layout
}

pub fn height_ratio(source: &SourceSkeleton, target: &RigLayout) -> f32 {
    let target_height = SourceSkeleton::capture("", target).height;
    if source.height > 1.0e-4 && target_height > 1.0e-4 {
        target_height / source.height
    } else {
        1.0
    }
}

pub fn build_profile(source: SourceSkeleton, target: &RigLayout) -> RetargetProfileDef {
    let entries = auto_map(&source, target);
    let facing = detect_facing(&source, target).unwrap_or(Quat::IDENTITY);
    let scale = height_ratio(&source, target);
    RetargetProfileDef {
        source,
        entries,
        facing: facing.to_array(),
        scale,
        ..RetargetProfileDef::default()
    }
}

#[derive(Clone, Debug)]
pub struct RetargetBinding {
    facing: Quat,
    scale: f32,
    translation: bool,
    source_rest_rel: Vec<Quat>,
    source_up: Vec<Option<usize>>,
    source_names: Vec<(String, String)>,
    target: Vec<TargetSlot>,
}

#[derive(Clone, Debug)]
struct TargetSlot {
    up: Option<usize>,
    rest_rel: Quat,
    source: Option<usize>,
    carry: Quat,
    scale_axes: Quat,
}

impl RetargetBinding {
    pub fn new(profile: &RetargetProfileDef, target: &RigLayout) -> Self {
        let facing = profile.facing();
        let source = &profile.source;
        let source_rest: Vec<Quat> = source
            .joints
            .iter()
            .map(|joint| unit(Quat::from_array(joint.rest)))
            .collect();
        let source_up: Vec<Option<usize>> = source
            .joints
            .iter()
            .enumerate()
            .map(|(index, joint)| joint.up.filter(|up| *up < index))
            .collect();
        let source_rest_rel = source_rest
            .iter()
            .enumerate()
            .map(|(index, rest)| {
                source_up[index].map_or(*rest, |up| (source_rest[up].inverse() * *rest).normalize())
            })
            .collect();

        let rest = Pose::rest(target.len());
        let world = target.world(&rest.local, Transform::IDENTITY);
        let target_rest: Vec<Quat> = (0..target.len())
            .map(|index| {
                target.joints[index]
                    .frame(target.parent_world(&world, index, Transform::IDENTITY))
                    .rotation
                    .normalize()
            })
            .collect();
        let slots = target
            .joints
            .iter()
            .enumerate()
            .map(|(index, joint)| {
                let up = joint.up;
                let rest_rel = up.map_or(target_rest[index], |up| {
                    (target_rest[up].inverse() * target_rest[index]).normalize()
                });
                let source_index = profile
                    .entry_for_target(&joint.child)
                    .and_then(|entry| source.index_of(&entry.source));
                let carry = source_index.map_or(Quat::IDENTITY, |at| {
                    let offset = if profile.match_rest {
                        match (
                            source.joints[at].bone.map(Vec3::from),
                            bone_direction(target, &world, index),
                        ) {
                            (Some(from), Some(to)) => {
                                let from = (facing * from).normalize();
                                if from.is_finite() && to.is_finite() {
                                    Quat::from_rotation_arc(to, from)
                                } else {
                                    Quat::IDENTITY
                                }
                            }
                            _ => Quat::IDENTITY,
                        }
                    } else {
                        Quat::IDENTITY
                    };
                    (source_rest[at].inverse() * facing.inverse() * offset * target_rest[index])
                        .normalize()
                });
                TargetSlot {
                    up,
                    rest_rel,
                    source: source_index,
                    carry,
                    scale_axes: Quat::IDENTITY,
                }
            })
            .collect();
        let mut binding = Self {
            facing,
            scale: if profile.scale.is_finite() && profile.scale > 0.0 {
                profile.scale
            } else {
                1.0
            },
            translation: profile.translation,
            source_rest_rel,
            source_up,
            source_names: source
                .joints
                .iter()
                .map(|joint| (joint.parent.clone(), joint.name.clone()))
                .collect(),
            target: slots,
        };
        let source_world = rest_layout(source).world(&[], Transform::IDENTITY);
        let mut rest = Pose::rest(binding.source_len());
        rest.cover.fill(1.0);
        let mut posed = Pose::default();
        binding.apply(&rest, &mut posed);
        let target_world = target.world(&posed.local, Transform::IDENTITY);
        for (index, slot) in binding.target.iter_mut().enumerate() {
            if let Some(from) = slot.source
                && let (Some(source), Some(target)) =
                    (source_world.get(from), target_world.get(index))
            {
                slot.scale_axes =
                    ((facing * source.rotation).inverse() * target.rotation).normalize();
            }
        }
        binding
    }

    pub fn source_tracks(&self) -> &[(String, String)] {
        &self.source_names
    }

    pub fn source_len(&self) -> usize {
        self.source_up.len()
    }

    pub fn apply(&self, source: &Pose, out: &mut Pose) {
        out.reset(self.target.len());
        let count = self.source_up.len();
        let mut spun: Vec<Quat> = Vec::with_capacity(count);
        let mut frames: Vec<Quat> = Vec::with_capacity(count);
        for index in 0..count {
            let parent = self.source_up[index].map_or(Quat::IDENTITY, |up| spun[up]);
            let frame = (parent * self.source_rest_rel[index]).normalize();
            let local = source.local.get(index).copied().unwrap_or_default();
            frames.push(frame);
            spun.push((frame * local.rotation).normalize());
        }
        let mut placed: Vec<Quat> = Vec::with_capacity(self.target.len());
        for (index, slot) in self.target.iter().enumerate() {
            let parent = slot.up.map_or(Quat::IDENTITY, |up| placed[up]);
            let frame = (parent * slot.rest_rel).normalize();
            let Some(from) = slot.source.filter(|at| *at < count) else {
                placed.push(frame);
                continue;
            };
            let cover = source.cover.get(from).copied().unwrap_or(0.0);
            let turned = (self.facing * spun[from] * slot.carry).normalize();
            let rotation = (frame.inverse() * turned).normalize();
            let translation = if self.translation {
                let travel = source
                    .local
                    .get(from)
                    .map_or(Vec3::ZERO, |local| local.translation);
                frame.inverse() * (self.facing * (frames[from] * travel)) * self.scale
            } else {
                Vec3::ZERO
            };
            placed.push(turned);
            out.local[index] = Transform::new(translation, rotation);
            out.scale[index] = carried_scale(source.scale_of(from), slot.scale_axes);
            out.cover[index] = cover;
        }
    }
}

fn carried_scale(scale: Vec3, axes: Quat) -> Vec3 {
    let axes = glam::Mat3::from_quat(axes);
    Vec3::new(
        (axes.x_axis * axes.x_axis).dot(scale),
        (axes.y_axis * axes.y_axis).dot(scale),
        (axes.z_axis * axes.z_axis).dot(scale),
    )
}

fn unit(quat: Quat) -> Quat {
    if quat.is_finite() && quat.length_squared() > 1.0e-6 {
        quat.normalize()
    } else {
        Quat::IDENTITY
    }
}

pub fn bone_label(name: &str) -> Option<String> {
    bone_of(name).map(HumanBone::name)
}
