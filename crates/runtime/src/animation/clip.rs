use std::collections::BTreeMap;

use glam::{Quat, Vec3};

use super::easing::pose_alpha;
use super::rig::ROOT_POSE_PARENT;
use crate::instance::{InstanceArena, InstanceComponent, InstanceId};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseSample {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub weight: f32,
    pub mask_weight: f32,
}

impl Default for PoseSample {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            weight: 1.0,
            mask_weight: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipKey {
    pub pose: InstanceId,
    pub keyframe: InstanceId,
    pub time: f32,
    pub sample: PoseSample,
    pub easing_style: u8,
    pub easing_direction: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTrack {
    pub name: String,
    pub parent: String,
    pub keys: Vec<ClipKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipMarker {
    pub id: InstanceId,
    pub name: String,
    pub time: f32,
    pub poses: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipEvent {
    pub name: String,
    pub value: String,
    pub time: f32,
}

pub const DEFAULT_KEYFRAME_NAME: &str = "Keyframe";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub sequence: InstanceId,
    pub name: String,
    pub looped: bool,
    pub priority: u32,
    pub tracks: Vec<ClipTrack>,
    pub markers: Vec<ClipMarker>,
    pub events: Vec<ClipEvent>,
}

impl Clip {
    pub fn from_arena(arena: &InstanceArena, id: InstanceId) -> Option<Self> {
        let node = arena.get(id)?;
        let InstanceComponent::KeyframeSequence(sequence) = &node.component else {
            return None;
        };
        let mut clip = Self {
            sequence: id,
            name: node.name.clone(),
            looped: sequence.looped,
            priority: sequence.priority,
            tracks: Vec::new(),
            markers: Vec::new(),
            events: Vec::new(),
        };
        let mut index: BTreeMap<(String, String), usize> = BTreeMap::new();
        for keyframe_id in arena.children(id) {
            let Some(keyframe_node) = arena.get(keyframe_id) else {
                continue;
            };
            let InstanceComponent::Keyframe(keyframe) = &keyframe_node.component else {
                continue;
            };
            let mut poses = 0usize;
            clip.collect(
                arena,
                keyframe_id,
                keyframe_id,
                ROOT_POSE_PARENT,
                keyframe.time,
                &mut index,
                &mut poses,
            );
            clip.markers.push(ClipMarker {
                id: keyframe_id,
                name: keyframe_node.name.clone(),
                time: keyframe.time,
                poses,
            });
            if keyframe_node.name != DEFAULT_KEYFRAME_NAME && !keyframe_node.name.is_empty() {
                clip.events.push(ClipEvent {
                    name: keyframe_node.name.clone(),
                    value: String::new(),
                    time: keyframe.time,
                });
            }
            for marker_id in arena.children(keyframe_id) {
                if let Some(marker_node) = arena.get(marker_id)
                    && let InstanceComponent::KeyframeMarker(marker) = &marker_node.component
                {
                    clip.events.push(ClipEvent {
                        name: marker_node.name.clone(),
                        value: marker.value.clone(),
                        time: keyframe.time,
                    });
                }
            }
        }
        clip.markers
            .sort_by(|a, b| a.time.total_cmp(&b.time).then_with(|| a.name.cmp(&b.name)));
        for track in &mut clip.tracks {
            track.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
        clip.events
            .sort_by(|a, b| a.time.total_cmp(&b.time).then_with(|| a.name.cmp(&b.name)));
        Some(clip)
    }

    fn collect(
        &mut self,
        arena: &InstanceArena,
        parent_id: InstanceId,
        keyframe: InstanceId,
        parent_name: &str,
        time: f32,
        index: &mut BTreeMap<(String, String), usize>,
        poses: &mut usize,
    ) {
        for pose_id in arena.children(parent_id) {
            let Some(pose_node) = arena.get(pose_id) else {
                continue;
            };
            let InstanceComponent::Pose(pose) = &pose_node.component else {
                continue;
            };
            *poses += 1;
            let name = pose_node.name.clone();
            let slot = *index
                .entry((parent_name.to_owned(), name.clone()))
                .or_insert_with(|| {
                    self.tracks.push(ClipTrack {
                        name: name.clone(),
                        parent: parent_name.to_owned(),
                        keys: Vec::new(),
                    });
                    self.tracks.len() - 1
                });
            self.tracks[slot].keys.push(ClipKey {
                pose: pose_id,
                keyframe,
                time,
                sample: PoseSample {
                    position: pose.position,
                    rotation: pose.rotation,
                    scale: pose.scale,
                    weight: pose.weight,
                    mask_weight: pose.mask_weight,
                },
                easing_style: pose.easing_style,
                easing_direction: pose.easing_direction,
            });
            self.collect(arena, pose_id, keyframe, &name, time, index, poses);
        }
    }

    pub fn length(&self) -> f32 {
        self.markers
            .last()
            .map(|marker| marker.time)
            .unwrap_or(0.0)
            .max(0.0)
    }

    pub fn track(&self, name: &str) -> Option<&ClipTrack> {
        self.tracks.iter().find(|track| track.name == name)
    }

    pub fn track_under(&self, parent: &str, name: &str) -> Option<&ClipTrack> {
        self.tracks
            .iter()
            .find(|track| track.name == name && track.parent == parent)
    }

    pub fn ambiguous_track_names(&self) -> Vec<String> {
        let mut names: Vec<&str> = self
            .tracks
            .iter()
            .filter(|track| {
                self.tracks
                    .iter()
                    .any(|other| other.name == track.name && other.parent != track.parent)
            })
            .map(|track| track.name.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        names.into_iter().map(str::to_owned).collect()
    }
}

impl ClipTrack {
    pub fn sample(&self, time: f32) -> Option<PoseSample> {
        if self.keys.is_empty() {
            return None;
        }
        let after = self.keys.partition_point(|key| key.time < time);
        if after >= self.keys.len() {
            return Some(self.keys[self.keys.len() - 1].sample);
        }
        if after == 0 {
            return Some(self.keys[0].sample);
        }
        let before = &self.keys[after - 1];
        let after = &self.keys[after];
        let span = after.time - before.time;
        if span <= f32::EPSILON {
            return Some(after.sample);
        }
        let alpha = pose_alpha(
            after.easing_style,
            after.easing_direction,
            (time - before.time) / span,
        );
        Some(PoseSample {
            position: before.sample.position.lerp(after.sample.position, alpha),
            rotation: before
                .sample
                .rotation
                .slerp(after.sample.rotation, alpha)
                .normalize(),
            scale: before.sample.scale.lerp(after.sample.scale, alpha),
            weight: before.sample.weight + (after.sample.weight - before.sample.weight) * alpha,
            mask_weight: before.sample.mask_weight
                + (after.sample.mask_weight - before.sample.mask_weight) * alpha,
        })
    }

    pub fn key_at(&self, time: f32, tolerance: f32) -> Option<&ClipKey> {
        self.keys
            .iter()
            .find(|key| (key.time - time).abs() <= tolerance)
    }
}

pub fn joint_transforms(clip: &Clip, time: f32) -> BTreeMap<String, (Vec3, Quat)> {
    let mut transforms = BTreeMap::new();
    for track in &clip.tracks {
        let Some(sample) = track.sample(time) else {
            continue;
        };
        let alpha = (sample.weight * (1.0 - sample.mask_weight)).clamp(0.0, 1.0);
        transforms.insert(
            track.name.clone(),
            (
                Vec3::ZERO.lerp(sample.position, alpha),
                Quat::IDENTITY.slerp(sample.rotation, alpha).normalize(),
            ),
        );
    }
    transforms
}
