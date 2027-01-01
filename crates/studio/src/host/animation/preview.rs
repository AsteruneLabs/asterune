use std::collections::BTreeMap;

use asterune_game_core::animation::{Clip, IkGoal, RigSkeleton};
use asterune_game_core::instance::InstanceId;

use super::Session;

use crate::document::StudioDocument;

pub(in crate::host) fn pose(
    document: &StudioDocument,
    session: &Session,
    time: f32,
) -> Vec<asterune_game_core::DocumentTransform> {
    session.settle(document);
    let binding = session.binding();
    let (Some(sequence), Some(model)) = (binding.sequence, binding.rig) else {
        return Vec::new();
    };
    let Some(clip) = session.clip(document, sequence) else {
        return Vec::new();
    };
    let skeleton = session.skeleton(document, model);
    let transforms = session.unmuted(asterune_game_core::animation::joint_transforms(&clip, time));
    let placed = skeleton.pose(&transforms, None);
    session.set_stage(&placed);
    session.set_ghosts(ghosts(&clip, &skeleton, session, time));
    session.set_paths(paths(document, &clip, &skeleton, session, time));
    place(&skeleton, &placed)
}

pub(in crate::host) fn refresh_paths(document: &StudioDocument, session: &Session, time: f32) {
    let binding = session.binding();
    let (Some(sequence), Some(model)) = (binding.sequence, binding.rig) else {
        return;
    };
    let Some(clip) = session.clip(document, sequence) else {
        return;
    };
    let skeleton = session.skeleton(document, model);
    session.set_paths(paths(document, &clip, &skeleton, session, time));
}

const PATH_FRAMES: usize = 240;

fn paths(
    document: &StudioDocument,
    clip: &Clip,
    skeleton: &RigSkeleton,
    session: &Session,
    time: f32,
) -> Vec<asterune_game_core::DocumentPath> {
    if !session.paths_shown() {
        return Vec::new();
    }
    session.trace_paths_for(document.selection().collect(), time);
    let ids: Vec<InstanceId> = document
        .selection()
        .filter(|id| skeleton.parts.contains_key(id))
        .collect();
    if ids.is_empty() {
        return Vec::new();
    }
    let length = clip.length().max(0.0);
    let step = (1.0 / 30.0_f32).max(length / PATH_FRAMES as f32);
    let count = (length / step).floor() as usize + 1;
    let mut points = vec![Vec::with_capacity(count); ids.len()];
    for frame in 0..count {
        let transforms = session.unmuted(asterune_game_core::animation::joint_transforms(
            clip,
            frame as f32 * step,
        ));
        for (id, position, _) in skeleton.pose(&transforms, None) {
            if let Some(index) = ids.iter().position(|wanted| *wanted == id) {
                points[index].push(position);
            }
        }
    }
    let now = ((time / step).round().max(0.0) as usize).min(count - 1);
    ids.into_iter()
        .zip(points)
        .map(|(id, points)| asterune_game_core::DocumentPath { id, points, now })
        .collect()
}

fn ghosts(
    clip: &Clip,
    skeleton: &RigSkeleton,
    session: &Session,
    time: f32,
) -> Vec<asterune_game_core::DocumentGhost> {
    let (frames, step) = session.onion();
    if frames == 0 || skeleton.is_empty() {
        return Vec::new();
    }
    let length = clip.length();
    let mut out = Vec::with_capacity(frames * 2);
    for offset in (1..=frames as i32).flat_map(|frame| [-frame, frame]) {
        let at = time + offset as f32 * step;
        if at < 0.0 || at > length {
            continue;
        }
        let transforms = session.unmuted(asterune_game_core::animation::joint_transforms(clip, at));
        let parts = place(skeleton, &skeleton.pose(&transforms, None));
        if parts.is_empty() {
            continue;
        }
        out.push(asterune_game_core::DocumentGhost { offset, parts });
    }
    out
}

pub(in crate::host) fn rest(
    document: &StudioDocument,
    session: &Session,
) -> Vec<asterune_game_core::DocumentTransform> {
    session.settle(document);
    session.clear_stage();
    session.clear_ghosts();
    session.set_paths(Vec::new());
    let Some(model) = session.binding().rig else {
        return Vec::new();
    };
    let skeleton = session.skeleton(document, model);
    place(&skeleton, &skeleton.pose(&BTreeMap::new(), None))
}

pub(in crate::host) fn adjust(
    document: &StudioDocument,
    session: &Session,
    edits: &[(InstanceId, Option<glam::Vec3>, Option<glam::Quat>)],
) -> Vec<asterune_game_core::DocumentTransform> {
    session.settle(document);
    let Some(model) = session.binding().rig else {
        return Vec::new();
    };
    let skeleton = session.skeleton(document, model);
    if skeleton.is_empty() {
        return Vec::new();
    }
    let mut transforms = solved(session, &skeleton);
    let mut origin = skeleton.root.and_then(|id| session.staged(id));
    let mut touched = false;
    for (id, position, rotation) in edits {
        let Some(current) = session.staged(*id) else {
            continue;
        };
        let moved = (position.unwrap_or(current.0), rotation.unwrap_or(current.1));
        if Some(*id) == skeleton.root {
            if session.is_locked(&skeleton.root_name) {
                continue;
            }
            touched = true;
            origin = Some(moved);
            continue;
        }
        let Some(joint) = skeleton.joints.iter().find(|joint| joint.object1 == *id) else {
            continue;
        };
        if session.is_locked(joint.track()) {
            continue;
        }
        touched = true;
        if session.ik()
            && position.is_some()
            && let Some(solved) = asterune_game_core::animation::solve_ik(
                &skeleton,
                &transforms,
                origin,
                &IkGoal::new(joint.track(), moved.0).with_length(session.ik_length()),
            )
        {
            transforms.extend(solved);
            continue;
        }
        let parent = session
            .staged(joint.object0)
            .or_else(|| {
                skeleton
                    .parts
                    .get(&joint.object0)
                    .map(|part| (part.position, part.rotation))
            })
            .unwrap_or((glam::Vec3::ZERO, glam::Quat::IDENTITY));
        transforms.insert(
            joint.track().to_owned(),
            joint.local_transform(parent, moved),
        );
    }
    if !touched {
        return Vec::new();
    }
    let placed = skeleton.pose(&transforms, origin);
    session.restage(&placed);
    place(&skeleton, &placed)
}

pub(super) fn solved(
    session: &Session,
    skeleton: &RigSkeleton,
) -> BTreeMap<String, (glam::Vec3, glam::Quat)> {
    let at = |id: InstanceId| -> Option<(glam::Vec3, glam::Quat)> {
        session.staged(id).or_else(|| {
            skeleton
                .parts
                .get(&id)
                .map(|part| (part.position, part.rotation))
        })
    };
    let mut transforms = BTreeMap::new();
    for joint in &skeleton.joints {
        let (Some(parent), Some(child)) = (at(joint.object0), at(joint.object1)) else {
            continue;
        };
        transforms.insert(
            joint.track().to_owned(),
            joint.local_transform(parent, child),
        );
    }
    transforms
}

pub(in crate::host) fn place(
    skeleton: &RigSkeleton,
    placed: &[(InstanceId, glam::Vec3, glam::Quat)],
) -> Vec<asterune_game_core::DocumentTransform> {
    placed
        .iter()
        .filter_map(|(id, position, rotation)| {
            let part = skeleton.parts.get(id)?;
            Some(asterune_game_core::DocumentTransform {
                id: *id,
                position: *position,
                rotation: *rotation,
                size: part.size,
                component: None,
            })
        })
        .collect()
}
