use asterune_game_core::animation::{
    BuiltRig, Clip, MAX_POSE_EASING_DIRECTION, MAX_POSE_EASING_STYLE, ROOT_POSE_PARENT, RigOptions,
    build_rig,
};
use asterune_game_core::enums::ANIMATION_PRIORITIES;
use asterune_game_core::instance::{
    ClassId, InstanceArena, InstanceComponent, InstanceId, KeyframeComponent,
    KeyframeMarkerComponent, KeyframeSequenceComponent, PoseComponent,
};

use super::*;
use crate::text::{Policy, tr};

pub const TIME_EPSILON: f32 = 1.0e-4;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RigTemplate {
    #[default]
    Body,
}

impl RigTemplate {
    pub const ALL: &'static [Self] = &[Self::Body];

    pub fn name(self) -> &'static str {
        match self {
            Self::Body => "Body",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|template| template.name().eq_ignore_ascii_case(name))
    }

    pub fn at(self, origin: glam::Vec3) -> RigOptions {
        RigOptions {
            scene: match self {
                Self::Body => asterune_core_scripts::native::character_spawn::BODY_SCENE,
            },
            origin,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PosePath(pub Vec<String>);

impl PosePath {
    pub fn track(&self) -> Option<&str> {
        self.0.last().map(String::as_str)
    }

    fn validate<P: Policy>(&self) -> Result<()> {
        if self.0.is_empty() {
            return Err(anyhow!(
                "{}",
                tr!(P, "animation.labels.pose_track_name_required")
            ));
        }
        if self.0.iter().any(|name| name.trim().is_empty()) {
            return Err(anyhow!(
                "{}",
                tr!(P, "animation.errors.pose_path_cannot_contain_empty_names")
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseValue {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnimationEdit<'a> {
    SetLoop(bool),
    SetPriority(u32),
    AddKeyframe {
        time: f32,
        name: Option<&'a str>,
    },
    RenameKeyframe {
        id: InstanceId,
        name: &'a str,
    },
    RemoveKeyframes(&'a [InstanceId]),
    DuplicateKeyframes {
        ids: &'a [InstanceId],
        at: f32,
    },
    MoveKeyframes(&'a [(InstanceId, f32)]),
    ShiftFrom {
        from: f32,
        delta: f32,
    },
    ScaleTime(f32),
    Reverse,
    SnapToFrames(f32),
    SetPoseEasing {
        poses: &'a [InstanceId],
        style: Option<u8>,
        direction: Option<u8>,
    },
    SetPoseWeights {
        poses: &'a [InstanceId],
        weight: Option<f32>,
        mask_weight: Option<f32>,
    },
}

const DEFAULT_KEYFRAME_NAME: &str = "Keyframe";

impl<P: Policy> Document<P> {
    pub fn set_animation_pose(
        &mut self,
        sequence: InstanceId,
        time: f32,
        path: &PosePath,
        value: PoseValue,
    ) -> Result<InstanceId> {
        path.validate::<P>()?;
        let time = validated_time::<P>(time)?;
        let rotation = validated_rotation::<P>(value.rotation)?;
        validate_vec3::<P>(value.position, "Pose Position")?;
        let path = path.clone();
        let label = format!("Key {}", path.track().unwrap_or("Pose"));
        self.edit_coalesced(
            format!("{sequence}:{}:{label}", path.track().unwrap_or_default()),
            move |arena| {
                require_sequence::<P>(arena, sequence)?;
                let keyframe = ensure_keyframe::<P>(arena, sequence, time, None)?;
                let pose =
                    ensure_pose_chain::<P>(arena, sequence, keyframe, time, &path, &mut None)?;
                let node = arena.get_mut(pose).ok_or_else(|| {
                    anyhow!("{}", tr!(P, "animation.labels.pose_removed_during_write"))
                })?;
                let InstanceComponent::Pose(component) = &mut node.component else {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.errors.name_not_pose", name = node.name)
                    ));
                };
                component.position = value.position.into();
                component.rotation = rotation;
                Ok(pose)
            },
        )
        .inspect(|_| {
            self.relabel_last(&label);
        })
    }

    pub fn set_animation_poses(
        &mut self,
        sequence: InstanceId,
        time: f32,
        poses: &[(PosePath, PoseValue)],
        label: &str,
    ) -> Result<Vec<InstanceId>> {
        let time = validated_time::<P>(time)?;
        let poses = poses
            .iter()
            .map(|(path, value)| {
                path.validate::<P>()?;
                validate_vec3::<P>(value.position, "Pose Position")?;
                let rotation = validated_rotation::<P>(value.rotation)?;
                Ok((path.clone(), value.position, rotation))
            })
            .collect::<Result<Vec<_>>>()?;
        if poses.is_empty() {
            return Ok(Vec::new());
        }
        self.edit(label, move |arena| {
            require_sequence::<P>(arena, sequence)?;
            let keyframe = ensure_keyframe::<P>(arena, sequence, time, None)?;
            let mut clip = None;
            let mut written = Vec::with_capacity(poses.len());
            for (path, position, rotation) in poses {
                let pose =
                    ensure_pose_chain::<P>(arena, sequence, keyframe, time, &path, &mut clip)?;
                let node = arena.get_mut(pose).expect("the pose was just ensured");
                let InstanceComponent::Pose(component) = &mut node.component else {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.errors.name_not_pose", name = node.name)
                    ));
                };
                component.position = position.into();
                component.rotation = rotation;
                written.push(pose);
            }
            Ok(written)
        })
    }

    pub fn clear_animation_pose(
        &mut self,
        sequence: InstanceId,
        time: f32,
        track: &str,
    ) -> Result<()> {
        let time = validated_time::<P>(time)?;
        let track = track.to_owned();
        self.edit(format!("Clear {track} Key"), move |arena| {
            require_sequence::<P>(arena, sequence)?;
            let clip = Clip::from_arena(arena, sequence)
                .ok_or_else(|| anyhow!("{}", tr!(P, "animation.errors.unable_read_sequence")))?;
            let Some(clip_track) = clip.track(&track) else {
                return Err(anyhow!(
                    "{}",
                    tr!(P, "animation.messages.track_no_keys", track = track)
                ));
            };
            let Some(key) = clip_track.key_at(time, TIME_EPSILON) else {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "animation.messages.track_no_key_time_s",
                        track = track,
                        time = format!("{:.3}", time)
                    )
                ));
            };
            let pose = key.pose;
            let has_children = arena.children(pose).into_iter().any(|child| {
                arena
                    .get(child)
                    .is_some_and(|node| matches!(node.component, InstanceComponent::Pose(_)))
            });
            if has_children {
                let mut thinned = clip_track.clone();
                thinned.keys.retain(|candidate| candidate.pose != pose);
                let sample = thinned.sample(time).unwrap_or_default();
                let node = arena.get_mut(pose).expect("the pose was just read");
                let InstanceComponent::Pose(component) = &mut node.component else {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.errors.track_not_pose", track = track)
                    ));
                };
                component.position = sample.position;
                component.rotation = sample.rotation;
                component.weight = sample.weight;
                component.mask_weight = sample.mask_weight;
                return Ok(());
            }
            arena.destroy(pose).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "animation.errors.failed_remove_pose_error_with_error",
                        error = format!("{:?}", error)
                    )
                )
            })?;
            prune_empty_keyframe(arena, key.keyframe);
            Ok(())
        })
    }

    pub fn remove_animation_track(&mut self, sequence: InstanceId, track: &str) -> Result<usize> {
        let track = track.to_owned();
        self.edit(format!("Remove {track} Track"), move |arena| {
            require_sequence::<P>(arena, sequence)?;
            let clip = Clip::from_arena(arena, sequence)
                .ok_or_else(|| anyhow!("{}", tr!(P, "animation.errors.unable_read_sequence")))?;
            let clip_track = clip.track(&track).ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!(P, "animation.messages.track_no_keys", track = track)
                )
            })?;
            let keyframes: Vec<InstanceId> =
                clip_track.keys.iter().map(|key| key.keyframe).collect();
            let mut removed = 0usize;
            for key in &clip_track.keys {
                if arena.get(key.pose).is_some() {
                    arena.destroy(key.pose).map_err(|error| {
                        anyhow!(
                            "{}",
                            tr!(
                                P,
                                "animation.errors.failed_remove_pose_error",
                                error = format!("{:?}", error)
                            )
                        )
                    })?;
                    removed += 1;
                }
            }
            for keyframe in keyframes {
                prune_empty_keyframe(arena, keyframe);
            }
            Ok(removed)
        })
    }

    pub fn mirror_animation(&mut self, sequence: InstanceId, time: Option<f32>) -> Result<usize> {
        let time = time.map(validated_time::<P>).transpose()?;
        self.edit("Mirror Animation", move |arena| {
            require_sequence::<P>(arena, sequence)?;
            let clip = Clip::from_arena(arena, sequence)
                .ok_or_else(|| anyhow!("{}", tr!(P, "animation.errors.unable_read_sequence")))?;
            let mut writes: Vec<(InstanceId, glam::Vec3, glam::Quat)> = Vec::new();
            for track in &clip.tracks {
                let partner = mirrored_name(&track.name);
                let source = clip.track(&partner).unwrap_or(track);
                for key in &track.keys {
                    if time.is_some_and(|at| (key.time - at).abs() > TIME_EPSILON) {
                        continue;
                    }
                    let sample = source.sample(key.time).unwrap_or_default();
                    let position =
                        glam::Vec3::new(-sample.position.x, sample.position.y, sample.position.z);
                    let rotation = glam::Quat::from_xyzw(
                        sample.rotation.x,
                        -sample.rotation.y,
                        -sample.rotation.z,
                        sample.rotation.w,
                    )
                    .normalize();
                    writes.push((key.pose, position, rotation));
                }
            }
            let count = writes.len();
            for (pose, position, rotation) in writes {
                if let Some(node) = arena.get_mut(pose)
                    && let InstanceComponent::Pose(component) = &mut node.component
                {
                    component.position = position;
                    component.rotation = rotation;
                }
            }
            Ok(count)
        })
    }

    pub fn edit_animation(&mut self, sequence: InstanceId, edit: AnimationEdit<'_>) -> Result<()> {
        let label = animation_edit_label(&edit);
        let owned = OwnedEdit::from::<P>(edit)?;
        self.batched(label, |document| {
            document.edit(label, move |arena| {
                require_sequence::<P>(arena, sequence)?;
                owned.apply::<P>(arena, sequence)
            })
        })
    }

    pub fn build_rig(
        &mut self,
        template: RigTemplate,
        origin: glam::Vec3,
        parent: Option<InstanceId>,
    ) -> Result<BuiltRig> {
        if let Some(parent) = parent
            && self.arena().get(parent).is_none()
        {
            return Err(anyhow!(
                "{}",
                tr!(P, "animation.messages.no_valid_parent_rig")
            ));
        }
        let label = format!("Build {} Rig", template.name());
        let built = self.edit(label, move |arena| {
            let instances = std::mem::take(arena);
            let mut world = World::from_instance_arena(RuntimeContext::Studio, instances)
                .with_context(|| tr!(P, "common.labels.failed_open_edit_world"))?;
            let parent = parent.unwrap_or_else(|| world.world_root_id());
            let built = build_rig(&mut world, parent, &template.at(origin))
                .ok_or_else(|| anyhow!("{}", tr!(P, "animation.errors.failed_build_rig_location")));
            *arena = world.data_model.instances;
            built
        })?;
        self.set_selection([built.model]);
        Ok(built)
    }

    pub fn add_animation_event(
        &mut self,
        sequence: InstanceId,
        time: f32,
        name: &str,
        value: &str,
    ) -> Result<InstanceId> {
        let time = validated_time::<P>(time)?;
        let name = event_name::<P>(name)?;
        let value = value.to_owned();
        self.edit("Add Event", move |arena| {
            require_sequence::<P>(arena, sequence)?;
            let keyframe = ensure_keyframe::<P>(arena, sequence, time, None)?;
            let marker = arena.allocate(
                ClassId::KeyframeMarker,
                name,
                InstanceComponent::KeyframeMarker(KeyframeMarkerComponent { value }),
            );
            arena.set_parent(marker, Some(keyframe)).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "animation.errors.failed_add_event_error",
                        error = format!("{:?}", error)
                    )
                )
            })?;
            Ok(marker)
        })
    }

    pub fn set_animation_event(
        &mut self,
        sequence: InstanceId,
        id: InstanceId,
        name: Option<&str>,
        value: Option<&str>,
    ) -> Result<()> {
        let name = name.map(event_name::<P>).transpose()?;
        let value = value.map(str::to_owned);
        self.edit("Edit Event", move |arena| {
            require_event::<P>(arena, sequence, id)?;
            if let Some(name) = name {
                arena.set_name(id, name).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.actions.rename_failed_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
            }
            if let Some(value) = value
                && let Some(InstanceComponent::KeyframeMarker(marker)) =
                    arena.get_mut(id).map(|node| &mut node.component)
            {
                marker.value = value;
            }
            Ok(())
        })
    }

    pub fn move_animation_events(
        &mut self,
        sequence: InstanceId,
        moves: &[(InstanceId, f32)],
    ) -> Result<()> {
        let moves = moves
            .iter()
            .map(|(id, time)| validated_time::<P>(*time).map(|time| (*id, time)))
            .collect::<Result<Vec<_>>>()?;
        self.edit_coalesced("Move Events", move |arena| {
            require_sequence::<P>(arena, sequence)?;
            for (id, time) in moves {
                require_event::<P>(arena, sequence, id)?;
                let from = arena.get(id).and_then(|node| node.parent);
                let keyframe = ensure_keyframe::<P>(arena, sequence, time, None)?;
                if from == Some(keyframe) {
                    continue;
                }
                arena.set_parent(id, Some(keyframe)).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.failed_move_event_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
                if let Some(from) = from {
                    prune_empty_keyframe(arena, from);
                }
            }
            Ok(())
        })
    }

    pub fn remove_animation_events(
        &mut self,
        sequence: InstanceId,
        ids: &[InstanceId],
    ) -> Result<usize> {
        let ids = ids.to_vec();
        self.edit("Remove Events", move |arena| {
            require_sequence::<P>(arena, sequence)?;
            for id in &ids {
                require_event::<P>(arena, sequence, *id)?;
                let from = arena.get(*id).and_then(|node| node.parent);
                arena.destroy(*id).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.failed_remove_event_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
                if let Some(from) = from {
                    prune_empty_keyframe(arena, from);
                }
            }
            Ok(ids.len())
        })
    }

    fn relabel_last(&mut self, label: &str) {
        if let Some(entry) = self.history.last_mut() {
            entry.label = label.to_owned();
        }
    }
}

enum OwnedEdit {
    SetLoop(bool),
    SetPriority(u32),
    AddKeyframe {
        time: f32,
        name: Option<String>,
    },
    RenameKeyframe {
        id: InstanceId,
        name: String,
    },
    RemoveKeyframes(Vec<InstanceId>),
    DuplicateKeyframes {
        ids: Vec<InstanceId>,
        at: f32,
    },
    MoveKeyframes(Vec<(InstanceId, f32)>),
    ShiftFrom {
        from: f32,
        delta: f32,
    },
    ScaleTime(f32),
    Reverse,
    SnapToFrames(f32),
    SetPoseEasing {
        poses: Vec<InstanceId>,
        style: Option<u8>,
        direction: Option<u8>,
    },
    SetPoseWeights {
        poses: Vec<InstanceId>,
        weight: Option<f32>,
        mask_weight: Option<f32>,
    },
}

impl OwnedEdit {
    fn from<P: Policy>(edit: AnimationEdit<'_>) -> Result<Self> {
        Ok(match edit {
            AnimationEdit::SetLoop(value) => Self::SetLoop(value),
            AnimationEdit::SetPriority(value) => {
                if !ANIMATION_PRIORITIES
                    .iter()
                    .any(|(_, candidate)| *candidate == value)
                {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.invalid_animation_priority_value",
                            value = value
                        )
                    ));
                }
                Self::SetPriority(value)
            }
            AnimationEdit::AddKeyframe { time, name } => Self::AddKeyframe {
                time: validated_time::<P>(time)?,
                name: name.map(str::to_owned),
            },
            AnimationEdit::RenameKeyframe { id, name } => {
                if name.trim().is_empty() {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.labels.keyframe_name_required")
                    ));
                }
                Self::RenameKeyframe {
                    id,
                    name: name.to_owned(),
                }
            }
            AnimationEdit::RemoveKeyframes(ids) => Self::RemoveKeyframes(ids.to_vec()),
            AnimationEdit::DuplicateKeyframes { ids, at } => Self::DuplicateKeyframes {
                ids: ids.to_vec(),
                at: validated_time::<P>(at)?,
            },
            AnimationEdit::MoveKeyframes(moves) => {
                let mut owned = Vec::with_capacity(moves.len());
                for (id, time) in moves {
                    owned.push((*id, validated_time::<P>(*time)?));
                }
                Self::MoveKeyframes(owned)
            }
            AnimationEdit::ShiftFrom { from, delta } => Self::ShiftFrom {
                from: validated_time::<P>(from)?,
                delta: finite::<P>(delta, "Shift")?,
            },
            AnimationEdit::ScaleTime(factor) => {
                let factor = finite::<P>(factor, "Scale")?;
                if factor <= 0.0 {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.errors.time_scale_must_positive")
                    ));
                }
                Self::ScaleTime(factor)
            }
            AnimationEdit::Reverse => Self::Reverse,
            AnimationEdit::SnapToFrames(fps) => {
                let fps = finite::<P>(fps, "Frame rate")?;
                if !(1.0..=240.0).contains(&fps) {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.errors.frame_rate_must_between_1_240")
                    ));
                }
                Self::SnapToFrames(fps)
            }
            AnimationEdit::SetPoseEasing {
                poses,
                style,
                direction,
            } => {
                if let Some(style) = style
                    && style > MAX_POSE_EASING_STYLE
                {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.invalid_pose_easing_style_style",
                            style = style
                        )
                    ));
                }
                if let Some(direction) = direction
                    && direction > MAX_POSE_EASING_DIRECTION
                {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.invalid_pose_easing_direction_direction",
                            direction = direction
                        )
                    ));
                }
                Self::SetPoseEasing {
                    poses: poses.to_vec(),
                    style,
                    direction,
                }
            }
            AnimationEdit::SetPoseWeights {
                poses,
                weight,
                mask_weight,
            } => Self::SetPoseWeights {
                poses: poses.to_vec(),
                weight: weight
                    .map(|value| finite::<P>(value, "Weight"))
                    .transpose()?,
                mask_weight: mask_weight
                    .map(|value| finite::<P>(value, "MaskWeight"))
                    .transpose()?,
            },
        })
    }

    fn apply<P: Policy>(self, arena: &mut InstanceArena, sequence: InstanceId) -> Result<()> {
        match self {
            Self::SetLoop(value) => with_sequence::<P>(arena, sequence, |component| {
                component.looped = value;
            }),
            Self::SetPriority(value) => with_sequence::<P>(arena, sequence, |component| {
                component.priority = value;
            }),
            Self::AddKeyframe { time, name } => {
                ensure_keyframe::<P>(arena, sequence, time, name.as_deref()).map(|_| ())
            }
            Self::RenameKeyframe { id, name } => {
                require_keyframe::<P>(arena, sequence, id)?;
                arena.set_name(id, name).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "document.actions.rename_failed_error",
                            error = format!("{:?}", error)
                        )
                    )
                })
            }
            Self::RemoveKeyframes(ids) => {
                for id in ids {
                    require_keyframe::<P>(arena, sequence, id)?;
                    arena.destroy(id).map_err(|error| {
                        anyhow!(
                            "{}",
                            tr!(
                                P,
                                "animation.errors.failed_remove_keyframe_error",
                                error = format!("{:?}", error)
                            )
                        )
                    })?;
                }
                Ok(())
            }
            Self::DuplicateKeyframes { ids, at } => {
                let mut sources: Vec<(InstanceId, f32)> = Vec::with_capacity(ids.len());
                for id in &ids {
                    require_keyframe::<P>(arena, sequence, *id)?;
                    sources.push((*id, keyframe_time(arena, *id).unwrap_or_default()));
                }
                if sources.is_empty() {
                    return Err(anyhow!(
                        "{}",
                        tr!(P, "animation.labels.no_selection_duplicate")
                    ));
                }
                sources.sort_by(|left, right| left.1.total_cmp(&right.1));
                let first = sources[0].1;
                let mut made: Vec<InstanceId> = Vec::with_capacity(sources.len());
                for (id, time) in sources {
                    let clone = arena.clone_subtree(id).map_err(|error| {
                        anyhow!(
                            "{}",
                            tr!(
                                P,
                                "animation.errors.failed_copy_keyframe_error",
                                error = format!("{:?}", error)
                            )
                        )
                    })?;
                    arena.set_parent(clone, Some(sequence)).map_err(|error| {
                        anyhow!(
                            "{}",
                            tr!(
                                P,
                                "animation.errors.failed_copy_keyframe_error",
                                error = format!("{:?}", error)
                            )
                        )
                    })?;
                    set_keyframe_time::<P>(arena, clone, at + (time - first))?;
                    made.push(clone);
                }
                merge_colliding_keyframes::<P>(arena, sequence, &made)
            }
            Self::MoveKeyframes(moves) => {
                for (id, time) in &moves {
                    require_keyframe::<P>(arena, sequence, *id)?;
                    set_keyframe_time::<P>(arena, *id, *time)?;
                }
                merge_colliding_keyframes::<P>(
                    arena,
                    sequence,
                    &moves.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                )
            }
            Self::ShiftFrom { from, delta } => {
                let moves: Vec<(InstanceId, f32)> = keyframe_times(arena, sequence)
                    .into_iter()
                    .filter(|(_, time)| *time >= from - TIME_EPSILON)
                    .map(|(id, time)| (id, (time + delta).max(0.0)))
                    .collect();
                for (id, time) in &moves {
                    set_keyframe_time::<P>(arena, *id, *time)?;
                }
                merge_colliding_keyframes::<P>(
                    arena,
                    sequence,
                    &moves.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                )
            }
            Self::ScaleTime(factor) => {
                for (id, time) in keyframe_times(arena, sequence) {
                    set_keyframe_time::<P>(arena, id, time * factor)?;
                }
                Ok(())
            }
            Self::Reverse => {
                let times = keyframe_times(arena, sequence);
                let length = times.iter().map(|(_, time)| *time).fold(0.0_f32, f32::max);
                for (id, time) in times {
                    set_keyframe_time::<P>(arena, id, length - time)?;
                }
                Ok(())
            }
            Self::SnapToFrames(fps) => {
                let step = 1.0 / fps;
                let moves: Vec<(InstanceId, f32)> = keyframe_times(arena, sequence)
                    .into_iter()
                    .map(|(id, time)| (id, (time / step).round() * step))
                    .collect();
                for (id, time) in &moves {
                    set_keyframe_time::<P>(arena, *id, *time)?;
                }
                merge_colliding_keyframes::<P>(
                    arena,
                    sequence,
                    &moves.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
                )
            }
            Self::SetPoseEasing {
                poses,
                style,
                direction,
            } => {
                for id in poses {
                    require_pose::<P>(arena, sequence, id)?;
                    let node = arena.get_mut(id).expect("just checked");
                    let InstanceComponent::Pose(component) = &mut node.component else {
                        continue;
                    };
                    if let Some(style) = style {
                        component.easing_style = style;
                    }
                    if let Some(direction) = direction {
                        component.easing_direction = direction;
                    }
                }
                Ok(())
            }
            Self::SetPoseWeights {
                poses,
                weight,
                mask_weight,
            } => {
                for id in poses {
                    require_pose::<P>(arena, sequence, id)?;
                    let node = arena.get_mut(id).expect("just checked");
                    let InstanceComponent::Pose(component) = &mut node.component else {
                        continue;
                    };
                    if let Some(weight) = weight {
                        component.weight = weight.clamp(0.0, 1.0);
                    }
                    if let Some(mask_weight) = mask_weight {
                        component.mask_weight = mask_weight.clamp(0.0, 1.0);
                    }
                }
                Ok(())
            }
        }
    }
}

fn animation_edit_label(edit: &AnimationEdit<'_>) -> &'static str {
    match edit {
        AnimationEdit::SetLoop(_) => "Set Animation Loop",
        AnimationEdit::SetPriority(_) => "Set Animation Priority",
        AnimationEdit::AddKeyframe { .. } => "Add Keyframe",
        AnimationEdit::RenameKeyframe { .. } => "Rename Keyframe",
        AnimationEdit::RemoveKeyframes(_) => "Remove Keyframes",
        AnimationEdit::DuplicateKeyframes { .. } => "Duplicate Keyframes",
        AnimationEdit::MoveKeyframes(_) => "Move Keyframes",
        AnimationEdit::ShiftFrom { .. } => "Shift Keyframes",
        AnimationEdit::ScaleTime(_) => "Scale Animation Time",
        AnimationEdit::Reverse => "Reverse Animation",
        AnimationEdit::SnapToFrames(_) => "Snap Keyframes To Frames",
        AnimationEdit::SetPoseEasing { .. } => "Set Pose Easing",
        AnimationEdit::SetPoseWeights { .. } => "Set Pose Weight",
    }
}

fn finite<P: Policy>(value: f32, name: &str) -> Result<f32> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(anyhow!(
            "{}",
            tr!(P, "animation.errors.name_must_finite_number", name = name)
        ))
    }
}

fn validated_time<P: Policy>(time: f32) -> Result<f32> {
    Ok(finite::<P>(time, "Time")?.max(0.0))
}

fn validated_rotation<P: Policy>(rotation: [f32; 4]) -> Result<glam::Quat> {
    if !rotation.iter().all(|value| value.is_finite()) {
        return Err(anyhow!(
            "{}",
            tr!(P, "animation.errors.pose_rotation_must_finite")
        ));
    }
    let quat = glam::Quat::from_array(rotation);
    if quat.length_squared() <= f32::EPSILON {
        return Err(anyhow!(
            "{}",
            tr!(P, "animation.errors.pose_rotation_cannot_zero_quaternion")
        ));
    }
    Ok(quat.normalize())
}

fn require_sequence<P: Policy>(arena: &InstanceArena, id: InstanceId) -> Result<()> {
    let node = arena
        .get(id)
        .ok_or_else(|| anyhow!("{}", tr!(P, "animation.labels.animation_no_longer_exists")))?;
    if !matches!(node.component, InstanceComponent::KeyframeSequence(_)) {
        return Err(anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.class_not_keyframe_sequence",
                class = node.class.name()
            )
        ));
    }
    Ok(())
}

fn require_keyframe<P: Policy>(
    arena: &InstanceArena,
    sequence: InstanceId,
    id: InstanceId,
) -> Result<()> {
    let node = arena
        .get(id)
        .ok_or_else(|| anyhow!("{}", tr!(P, "animation.labels.keyframe_no_longer_exists")))?;
    if !matches!(node.component, InstanceComponent::Keyframe(_)) {
        return Err(anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.class_not_keyframe",
                class = node.class.name()
            )
        ));
    }
    if node.parent != Some(sequence) {
        return Err(anyhow!(
            "{}",
            tr!(P, "animation.labels.keyframe_belongs_another_animation")
        ));
    }
    Ok(())
}

fn require_pose<P: Policy>(
    arena: &InstanceArena,
    sequence: InstanceId,
    id: InstanceId,
) -> Result<()> {
    let node = arena
        .get(id)
        .ok_or_else(|| anyhow!("{}", tr!(P, "animation.labels.pose_no_longer_exists")))?;
    if !matches!(node.component, InstanceComponent::Pose(_)) {
        return Err(anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.class_not_pose",
                class = node.class.name()
            )
        ));
    }
    if !arena.is_descendant_of(id, sequence) {
        return Err(anyhow!(
            "{}",
            tr!(P, "animation.labels.pose_belongs_another_animation")
        ));
    }
    Ok(())
}

fn require_event<P: Policy>(
    arena: &InstanceArena,
    sequence: InstanceId,
    id: InstanceId,
) -> Result<()> {
    let node = arena
        .get(id)
        .ok_or_else(|| anyhow!("{}", tr!(P, "animation.labels.event_no_longer_exists")))?;
    if !matches!(node.component, InstanceComponent::KeyframeMarker(_)) {
        return Err(anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.class_not_keyframe_marker",
                class = node.class.name()
            )
        ));
    }
    if !arena.is_descendant_of(id, sequence) {
        return Err(anyhow!(
            "{}",
            tr!(P, "animation.labels.event_belongs_another_animation")
        ));
    }
    Ok(())
}

fn event_name<P: Policy>(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!(
            "{}",
            tr!(P, "animation.labels.event_name_required")
        ));
    }
    Ok(name.to_owned())
}

fn with_sequence<P: Policy>(
    arena: &mut InstanceArena,
    sequence: InstanceId,
    write: impl FnOnce(&mut KeyframeSequenceComponent),
) -> Result<()> {
    let node = arena
        .get_mut(sequence)
        .ok_or_else(|| anyhow!("{}", tr!(P, "animation.labels.animation_no_longer_exists")))?;
    let InstanceComponent::KeyframeSequence(component) = &mut node.component else {
        return Err(anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.class_not_keyframe_sequence",
                class = node.class.name()
            )
        ));
    };
    write(component);
    Ok(())
}

fn keyframe_times(arena: &InstanceArena, sequence: InstanceId) -> Vec<(InstanceId, f32)> {
    arena
        .children(sequence)
        .into_iter()
        .filter_map(|id| match &arena.get(id)?.component {
            InstanceComponent::Keyframe(keyframe) => Some((id, keyframe.time)),
            _ => None,
        })
        .collect()
}

fn keyframe_time(arena: &InstanceArena, id: InstanceId) -> Option<f32> {
    match &arena.get(id)?.component {
        InstanceComponent::Keyframe(keyframe) => Some(keyframe.time),
        _ => None,
    }
}

fn keyframe_at(arena: &InstanceArena, sequence: InstanceId, time: f32) -> Option<InstanceId> {
    keyframe_times(arena, sequence)
        .into_iter()
        .find(|(_, at)| (at - time).abs() <= TIME_EPSILON)
        .map(|(id, _)| id)
}

fn set_keyframe_time<P: Policy>(
    arena: &mut InstanceArena,
    id: InstanceId,
    time: f32,
) -> Result<()> {
    let node = arena
        .get_mut(id)
        .ok_or_else(|| anyhow!("{}", tr!(P, "animation.labels.keyframe_no_longer_exists")))?;
    let InstanceComponent::Keyframe(component) = &mut node.component else {
        return Err(anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.class_not_keyframe",
                class = node.class.name()
            )
        ));
    };
    component.time = time.max(0.0);
    Ok(())
}

fn ensure_keyframe<P: Policy>(
    arena: &mut InstanceArena,
    sequence: InstanceId,
    time: f32,
    name: Option<&str>,
) -> Result<InstanceId> {
    if let Some(existing) = keyframe_at(arena, sequence, time) {
        if let Some(name) = name {
            arena.set_name(existing, name.to_owned()).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.actions.rename_failed_error",
                        error = format!("{:?}", error)
                    )
                )
            })?;
        }
        return Ok(existing);
    }
    let id = arena.allocate(
        ClassId::Keyframe,
        name.unwrap_or(DEFAULT_KEYFRAME_NAME),
        InstanceComponent::Keyframe(KeyframeComponent { time }),
    );
    arena.set_parent(id, Some(sequence)).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                P,
                "animation.errors.failed_add_keyframe_error",
                error = format!("{:?}", error)
            )
        )
    })?;
    Ok(id)
}

fn ensure_pose_chain<P: Policy>(
    arena: &mut InstanceArena,
    sequence: InstanceId,
    keyframe: InstanceId,
    time: f32,
    path: &PosePath,
    clip: &mut Option<Clip>,
) -> Result<InstanceId> {
    let mut parent = keyframe;
    let last = path.0.len() - 1;
    for (index, name) in path.0.iter().enumerate() {
        parent = match child_pose(arena, parent, name) {
            Some(existing) => existing,
            None => {
                let mut component = PoseComponent::default();
                if index < last && clip.is_none() {
                    *clip = Clip::from_arena(arena, sequence);
                }
                if index < last
                    && let Some(sample) = clip
                        .as_ref()
                        .and_then(|clip| clip.track(name))
                        .and_then(|track| track.sample(time))
                {
                    component.position = sample.position;
                    component.rotation = sample.rotation;
                    component.weight = sample.weight;
                    component.mask_weight = sample.mask_weight;
                }
                let id = arena.allocate(ClassId::Pose, name, InstanceComponent::Pose(component));
                arena.set_parent(id, Some(parent)).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.failed_add_pose_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
                id
            }
        };
    }
    Ok(parent)
}

fn child_pose(arena: &InstanceArena, parent: InstanceId, name: &str) -> Option<InstanceId> {
    arena.children(parent).into_iter().find(|id| {
        arena.get(*id).is_some_and(|node| {
            node.name == name && matches!(node.component, InstanceComponent::Pose(_))
        })
    })
}

fn prune_empty_keyframe(arena: &mut InstanceArena, keyframe: InstanceId) {
    let Some(node) = arena.get(keyframe) else {
        return;
    };
    if node.name != DEFAULT_KEYFRAME_NAME {
        return;
    }
    let empty = arena.children(keyframe).into_iter().all(|child| {
        arena.get(child).is_none_or(|child| {
            !matches!(
                child.component,
                InstanceComponent::Pose(_) | InstanceComponent::KeyframeMarker(_)
            )
        })
    });
    if empty {
        let _ = arena.destroy(keyframe);
    }
}

fn merge_colliding_keyframes<P: Policy>(
    arena: &mut InstanceArena,
    sequence: InstanceId,
    moved: &[InstanceId],
) -> Result<()> {
    for id in moved {
        let Some(time) = arena.get(*id).and_then(|node| match &node.component {
            InstanceComponent::Keyframe(keyframe) => Some(keyframe.time),
            _ => None,
        }) else {
            continue;
        };
        let collided: Vec<InstanceId> = keyframe_times(arena, sequence)
            .into_iter()
            .filter(|(other, at)| *other != *id && (at - time).abs() <= TIME_EPSILON)
            .map(|(other, _)| other)
            .collect();
        for other in collided {
            for pose in arena.children(other) {
                let Some(name) = arena.get(pose).map(|node| node.name.clone()) else {
                    continue;
                };
                let is_pose = arena
                    .get(pose)
                    .is_some_and(|node| matches!(node.component, InstanceComponent::Pose(_)));
                if is_pose && child_pose(arena, *id, &name).is_some() {
                    continue;
                }
                arena.set_parent(pose, Some(*id)).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            P,
                            "animation.errors.failed_merge_keyframes_error",
                            error = format!("{:?}", error)
                        )
                    )
                })?;
            }
            arena.destroy(other).map_err(|error| {
                anyhow!(
                    "{}",
                    tr!(
                        P,
                        "animation.errors.failed_merge_keyframes_error",
                        error = format!("{:?}", error)
                    )
                )
            })?;
        }
    }
    Ok(())
}

pub fn mirrored_name(name: &str) -> String {
    const PAIRS: [(&str, &str); 4] = [
        ("Right ", "Left "),
        ("Left ", "Right "),
        ("Right", "Left"),
        ("Left", "Right"),
    ];
    for (from, to) in PAIRS {
        if let Some(rest) = name.strip_prefix(from) {
            return format!("{to}{rest}");
        }
    }
    name.to_owned()
}

pub fn recorded_parent(clip: &Clip, track: &str) -> Option<String> {
    clip.track(track).map(|track| {
        if track.parent == ROOT_POSE_PARENT {
            String::new()
        } else {
            track.parent.clone()
        }
    })
}
