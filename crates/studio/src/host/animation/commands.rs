use anyhow::{Result, anyhow};

use asterune_game_core::animation::{Clip, ROOT_POSE_PARENT, RigSkeleton};
use asterune_game_core::instance::{ClassId, InstanceId};

use serde_json::{Value, json};

use super::preview::solved;
use super::request::{ClipCommand, Command, ToolCommand};
use super::{Binding, Session};

use crate::document::StudioDocument;
use crate::document::animation::{AnimationEdit, PosePath, PoseValue, RigTemplate};
use crate::i18n::tr;

pub(super) fn apply(
    document: &mut StudioDocument,
    session: &Session,
    command: Command,
) -> Result<Value> {
    session.settle(document);
    let binding = session.binding();
    match command {
        Command::Create { name, parent } => create(document, &name, parent),
        Command::BuildRig {
            template,
            origin,
            parent,
        } => build_rig(document, session, template, origin, parent),
        Command::Tool(command) => apply_tool(document, session, binding, command),
        Command::Clip(command) => apply_clip(document, session, binding, command),
        Command::PathToCurve => {
            let path = session
                .paths()
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("Show the motion path for an Object first"))?;
            let name = format!(
                "{} path",
                document
                    .arena()
                    .get(path.id)
                    .map_or("Motion", |node| node.name.as_str())
            );
            let curve = document.curve_through(&name, &path.points)?;
            Ok(json!({ "curve": curve }))
        }
    }
}

fn apply_tool(
    document: &StudioDocument,
    session: &Session,
    binding: Binding,
    command: ToolCommand,
) -> Result<Value> {
    match command {
        ToolCommand::Ik { enabled, length } => {
            session.set_ik(enabled, length);
            Ok(json!({ "ik": session.ik(), "length": session.ik_length() }))
        }
        ToolCommand::Mute { track, value } => {
            session.set_muted(&track, value);
            Ok(Value::Null)
        }
        ToolCommand::Lock { track, value } => {
            session.set_locked(&track, value);
            Ok(Value::Null)
        }
        ToolCommand::Solo { track } => {
            let skeleton = binding
                .rig
                .map(|model| RigSkeleton::from_arena(document.arena(), model));
            let mut every = Vec::new();
            if let Some(skeleton) = skeleton.as_ref() {
                if !skeleton.root_name.is_empty() {
                    every.push(skeleton.root_name.as_str());
                }
                every.extend(skeleton.tracks());
            }
            session.solo(&track, &every);
            Ok(Value::Null)
        }
        ToolCommand::Paths { shown } => {
            session.show_paths(shown);
            Ok(Value::Null)
        }
        ToolCommand::ReleaseHolds => {
            session.release_holds();
            Ok(Value::Null)
        }
        ToolCommand::Onion { frames, step } => {
            session.set_onion(frames, step);
            let (frames, step) = session.onion();
            Ok(json!({ "onion": frames, "step": step }))
        }
    }
}

fn apply_clip(
    document: &mut StudioDocument,
    session: &Session,
    binding: Binding,
    command: ClipCommand,
) -> Result<Value> {
    let sequence = binding
        .sequence
        .ok_or_else(|| anyhow!("{}", tr!("animation.labels.no_animation_open")))?;
    match command {
        ClipCommand::Key { time, track, value } => {
            let path = pose_path(document, binding, &track)?;
            document
                .set_animation_pose(sequence, time, &path, value)
                .map(|pose| json!({ "pose": pose }))
        }
        ClipCommand::Capture { time, all, track } => {
            let model = binding.rig.ok_or_else(|| {
                anyhow!("{}", tr!("animation.actions.bind_rig_before_keying_pose"))
            })?;
            capture(
                document,
                session,
                sequence,
                model,
                time,
                all,
                track.as_deref(),
            )
        }
        ClipCommand::KeyMany { time, keys } => {
            let writes = keys
                .into_iter()
                .map(|(track, value)| Ok((pose_path(document, binding, &track)?, value)))
                .collect::<Result<Vec<_>>>()?;
            let count = writes.len();
            document.set_animation_poses(sequence, time, &writes, "Paste Pose")?;
            Ok(json!({ "keyed": count, "time": time }))
        }
        ClipCommand::Rename { name } => document.rename(sequence, &name).map(|()| Value::Null),
        ClipCommand::Clear { time, track } => document
            .clear_animation_pose(sequence, time, &track)
            .map(|()| Value::Null),
        ClipCommand::RemoveTrack { track } => document
            .remove_animation_track(sequence, &track)
            .map(|removed| json!({ "removed": removed })),
        ClipCommand::Mirror { time } => document
            .mirror_animation(sequence, time)
            .map(|mirrored| json!({ "mirrored": mirrored })),
        ClipCommand::AddKeyframe { time, name } => document
            .edit_animation(
                sequence,
                AnimationEdit::AddKeyframe {
                    time,
                    name: name.as_deref(),
                },
            )
            .map(|()| Value::Null),
        ClipCommand::RenameKeyframe { id, name } => document
            .edit_animation(sequence, AnimationEdit::RenameKeyframe { id, name: &name })
            .map(|()| Value::Null),
        ClipCommand::AddEvent { time, name, value } => document
            .add_animation_event(sequence, time, &name, &value)
            .map(|id| json!({ "id": id })),
        ClipCommand::SetEvent { id, name, value } => document
            .set_animation_event(sequence, id, name.as_deref(), value.as_deref())
            .map(|()| Value::Null),
        ClipCommand::MoveEvents { moves } => document
            .move_animation_events(sequence, &moves)
            .map(|()| Value::Null),
        ClipCommand::RemoveEvents { ids } => document
            .remove_animation_events(sequence, &ids)
            .map(|removed| json!({ "removed": removed })),
        ClipCommand::RemoveKeyframes { ids } => document
            .edit_animation(sequence, AnimationEdit::RemoveKeyframes(&ids))
            .map(|()| json!({ "removed": ids.len() })),
        ClipCommand::DuplicateKeyframes { ids, at } => document
            .edit_animation(
                sequence,
                AnimationEdit::DuplicateKeyframes { ids: &ids, at },
            )
            .map(|()| json!({ "duplicated": ids.len() })),
        ClipCommand::MoveKeyframes { moves } => document
            .edit_animation(sequence, AnimationEdit::MoveKeyframes(&moves))
            .map(|()| Value::Null),
        ClipCommand::Shift { from, delta } => document
            .edit_animation(sequence, AnimationEdit::ShiftFrom { from, delta })
            .map(|()| Value::Null),
        ClipCommand::Scale { factor } => document
            .edit_animation(sequence, AnimationEdit::ScaleTime(factor))
            .map(|()| Value::Null),
        ClipCommand::Reverse => document
            .edit_animation(sequence, AnimationEdit::Reverse)
            .map(|()| Value::Null),
        ClipCommand::Snap { fps } => document
            .edit_animation(sequence, AnimationEdit::SnapToFrames(fps))
            .map(|()| Value::Null),
        ClipCommand::Easing {
            poses,
            style,
            direction,
        } => document
            .edit_animation(
                sequence,
                AnimationEdit::SetPoseEasing {
                    poses: &poses,
                    style,
                    direction,
                },
            )
            .map(|()| Value::Null),
        ClipCommand::Weights {
            poses,
            weight,
            mask_weight,
        } => document
            .edit_animation(
                sequence,
                AnimationEdit::SetPoseWeights {
                    poses: &poses,
                    weight,
                    mask_weight,
                },
            )
            .map(|()| Value::Null),
        ClipCommand::Loop { value } => document
            .edit_animation(sequence, AnimationEdit::SetLoop(value))
            .map(|()| Value::Null),
        ClipCommand::Priority { value } => document
            .edit_animation(sequence, AnimationEdit::SetPriority(value))
            .map(|()| Value::Null),
    }
}

fn create(document: &mut StudioDocument, name: &str, parent: Option<InstanceId>) -> Result<Value> {
    let parent = parent
        .filter(|id| document.arena().get(*id).is_some())
        .or_else(|| {
            document
                .arena()
                .iter()
                .find(|node| node.class == ClassId::World)
                .map(|node| node.id)
        });
    let id = document.batched("New Animation", |document| -> Result<InstanceId> {
        let id = document.insert_instance(ClassId::KeyframeSequence, parent)?;
        document.rename(id, name)?;
        Ok(id)
    })?;
    Ok(json!({ "sequence": id }))
}

fn build_rig(
    document: &mut StudioDocument,
    session: &Session,
    template: RigTemplate,
    origin: glam::Vec3,
    parent: Option<InstanceId>,
) -> Result<Value> {
    let parent = parent.filter(|id| document.arena().get(*id).is_some());
    let built = document.build_rig(template, origin, parent)?;
    let mut binding = session.binding();
    binding.rig = Some(built.model);
    session.set_binding(binding);
    Ok(
        json!({ "model": built.model, "root": built.root, "objects": built.parts, "joints": built.joints, "template": template.name() }),
    )
}

fn capture(
    document: &mut StudioDocument,
    session: &Session,
    sequence: InstanceId,
    model: InstanceId,
    time: f32,
    force: bool,
    only: Option<&str>,
) -> Result<Value> {
    let skeleton = RigSkeleton::from_arena(document.arena(), model);
    if skeleton.is_empty() {
        return Err(anyhow!(
            "{}",
            tr!("animation.messages.object_no_motor6_d_joints_animation")
        ));
    }
    const POSITION_EPSILON: f32 = 0.05;
    const ROTATION_EPSILON: f32 = 0.003;
    let clip = Clip::from_arena(document.arena(), sequence);
    let held = clip
        .as_ref()
        .map(|clip| asterune_game_core::animation::joint_transforms(clip, time))
        .unwrap_or_default();
    let standing = solved(session, &skeleton);
    let keyable = |track: &str| !session.is_locked(track) && only.is_none_or(|name| name == track);
    let mut moved: Vec<(PosePath, PoseValue)> = Vec::new();
    let mut unchanged: Vec<(PosePath, PoseValue)> = Vec::new();
    for joint in &skeleton.joints {
        if !keyable(joint.track()) {
            continue;
        }
        let (position, rotation) = standing
            .get(joint.track())
            .copied()
            .unwrap_or((glam::Vec3::ZERO, glam::Quat::IDENTITY));
        let (was_position, was_rotation) = held
            .get(joint.track())
            .copied()
            .unwrap_or((glam::Vec3::ZERO, glam::Quat::IDENTITY));
        let value = PoseValue {
            position: position.to_array(),
            rotation: rotation.to_array(),
        };
        let path = PosePath(path_to(&skeleton, joint.track()));
        let same = (position - was_position).length() < POSITION_EPSILON
            && rotation.angle_between(was_rotation).abs() < ROTATION_EPSILON;
        if same && !force {
            if clip
                .as_ref()
                .is_some_and(|clip| clip.track(joint.track()).is_some())
            {
                unchanged.push((path, value));
            }
            continue;
        }
        moved.push((path, value));
    }
    let held_pose = moved.is_empty();
    if held_pose {
        moved = if unchanged.is_empty() {
            skeleton
                .joints
                .iter()
                .filter(|joint| keyable(joint.track()))
                .map(|joint| {
                    let (position, rotation) = standing
                        .get(joint.track())
                        .copied()
                        .unwrap_or((glam::Vec3::ZERO, glam::Quat::IDENTITY));
                    (
                        PosePath(path_to(&skeleton, joint.track())),
                        PoseValue {
                            position: position.to_array(),
                            rotation: rotation.to_array(),
                        },
                    )
                })
                .collect()
        } else {
            unchanged
        };
    }
    if moved.is_empty() {
        if only.is_some() {
            return Err(anyhow!("{}", tr!("animation.labels.track_locked")));
        }
        if session.has_locked_tracks() {
            return Err(anyhow!("{}", tr!("animation.labels.all_rig_tracks_locked")));
        }
        return Err(anyhow!("{}", tr!("animation.messages.rig_no_joints_key")));
    }
    let count = moved.len();
    document.set_animation_poses(sequence, time, &moved, "Key Pose")?;
    Ok(json!({ "keyed": count, "time": time, "held": held_pose }))
}

fn path_to(skeleton: &RigSkeleton, track: &str) -> Vec<String> {
    let mut path = vec![track.to_owned()];
    let mut at = track;
    for _ in 0..64 {
        let Some(joint) = skeleton.joint_by_track(at) else {
            break;
        };
        let parent = skeleton.track_parent(joint);
        if parent == ROOT_POSE_PARENT {
            break;
        }
        path.push(parent.to_owned());
        at = parent;
    }
    path.reverse();
    path
}

fn pose_path(document: &StudioDocument, binding: Binding, track: &str) -> Result<PosePath> {
    if let Some(sequence) = binding.sequence
        && let Some(clip) = Clip::from_arena(document.arena(), sequence)
        && let Some(existing) = clip.track(track)
    {
        let mut path = vec![track.to_owned()];
        let mut at = existing.parent.clone();
        while at != ROOT_POSE_PARENT && !at.is_empty() {
            path.push(at.clone());
            let Some(next) = clip.track(&at) else {
                break;
            };
            at = next.parent.clone();
            if path.len() > 64 {
                break;
            }
        }
        path.reverse();
        return Ok(PosePath(path));
    }
    let model = binding.rig.ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "animation.messages.track_track_not_animation_bind_rig_add",
                track = track
            )
        )
    })?;
    let skeleton = RigSkeleton::from_arena(document.arena(), model);
    if skeleton.joint_by_track(track).is_none() {
        return Err(anyhow!(
            "{}",
            tr!(
                "animation.messages.no_joint_bound_rig_controls_track",
                track = track
            )
        ));
    }
    Ok(PosePath(path_to(&skeleton, track)))
}
