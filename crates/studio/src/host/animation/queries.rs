use std::collections::BTreeMap;

use asterune_game_core::Payload;
use asterune_game_core::animation::rig_runtime::graph_clip_names;
use asterune_game_core::animation::{
    Clip, ClipTrack, POSE_EASING_DIRECTIONS, POSE_EASING_STYLES, ROOT_POSE_PARENT, RigSkeleton,
    pose_easing_direction_name, pose_easing_style_name,
};
use asterune_game_core::enums::ANIMATION_PRIORITIES;
use asterune_game_core::instance::{
    AncestorQuery, ClassId, InstanceArena, InstanceComponent, InstanceId,
};

use serde_json::{Value, json};

use super::session::{MAX_CHAIN, MAX_ONION};
use super::{Session, is_class};

use crate::document::StudioDocument;
use crate::document::animation::mirrored_name;

pub(in crate::host) fn state(document: &StudioDocument, session: &Session) -> Value {
    session.settle(document);
    let binding = session.binding();
    let sequences = sequences(document);
    let rigs = rigs(document);
    let (onion, onion_step) = session.onion();
    let tools = json!({
        "ik": session.ik(),
        "ikLength": session.ik_length(),
        "maxIkLength": MAX_CHAIN,
        "onion": onion,
        "onionStep": onion_step,
        "maxOnion": MAX_ONION,
        "paths": session.paths_shown(),
        "templates": crate::document::animation::RigTemplate::ALL
            .iter()
            .map(|template| json!({ "name": template.name() }))
            .collect::<Vec<Value>>(),
    });
    let Some(sequence) = binding.sequence else {
        return json!({
            "bound": false,
            "sequences": sequences,
            "rigs": rigs,
            "tools": tools,
            "easingStyles": enum_table(POSE_EASING_STYLES),
            "easingDirections": enum_table(POSE_EASING_DIRECTIONS),
            "priorities": enum_table(ANIMATION_PRIORITIES),
        });
    };
    let Some(clip) = session.clip(document, sequence) else {
        return json!({
            "bound": false,
            "sequences": sequences,
            "rigs": rigs,
            "tools": tools,
            "easingStyles": enum_table(POSE_EASING_STYLES),
            "easingDirections": enum_table(POSE_EASING_DIRECTIONS),
            "priorities": enum_table(ANIMATION_PRIORITIES),
        });
    };
    let skeleton = binding.rig.map(|model| session.skeleton(document, model));
    json!({
        "bound": true,
        "sequence": sequence,
        "name": clip.name,
        "looped": clip.looped,
        "priority": clip.priority,
        "priorityName": ANIMATION_PRIORITIES
            .iter()
            .find(|(_, value)| *value == clip.priority)
            .map_or("Unknown", |(name, _)| *name),
        "length": clip.length(),
        "path": document.arena().full_name(sequence),
        "adjusted": session.adjusted(),
        "rig": skeleton.as_ref().map(|skeleton| json!({
            "model": skeleton.model,
            "name": document.arena().get(skeleton.model).map(|node| node.name.clone()),
            "root": skeleton.root_name,
            "joints": skeleton.joints.len(),
        })),
        "tracks": tracks(&clip, skeleton.as_deref(), session),
        "markers": clip.markers.iter().map(|marker| json!({
            "id": marker.id,
            "name": marker.name,
            "time": marker.time,
            "poses": marker.poses,
        })).collect::<Vec<_>>(),
        "events": events(document.arena(), sequence),
        "plays": plays(document, sequence),
        "sequences": sequences,
        "rigs": rigs,
        "tools": tools,
        "easingStyles": enum_table(POSE_EASING_STYLES),
        "easingDirections": enum_table(POSE_EASING_DIRECTIONS),
        "priorities": enum_table(ANIMATION_PRIORITIES),
    })
}

fn plays(document: &StudioDocument, sequence: InstanceId) -> Vec<Value> {
    let arena = document.arena();
    let mut out = Vec::new();
    for node in arena
        .iter()
        .filter(|node| node.class == ClassId::AnimationGraph)
    {
        let Some((name, _)) = graph_clip_names(arena, node.id)
            .into_iter()
            .find(|(_, held)| *held == sequence)
        else {
            continue;
        };
        let Some(graph) = document.graph(node.id) else {
            continue;
        };
        for layer in &graph.layers {
            for state in &layer.machine.states {
                let mut clips = Vec::new();
                state.motion.clips(&mut clips);
                if clips.contains(&name) {
                    out.push(json!({
                        "graph": node.id,
                        "graphName": node.name,
                        "layer": layer.name,
                        "state": state.name,
                    }));
                }
            }
        }
    }
    out
}

fn events(arena: &InstanceArena, sequence: InstanceId) -> Vec<Value> {
    let mut out: Vec<(f32, String, Value)> = Vec::new();
    for keyframe in arena.children(sequence) {
        let Some(InstanceComponent::Keyframe(frame)) =
            arena.get(keyframe).map(|node| &node.component)
        else {
            continue;
        };
        for marker in arena.children(keyframe) {
            let Some(node) = arena.get(marker) else {
                continue;
            };
            let InstanceComponent::KeyframeMarker(component) = &node.component else {
                continue;
            };
            out.push((
                frame.time,
                node.name.clone(),
                json!({
                    "id": marker,
                    "name": node.name,
                    "value": component.value,
                    "time": frame.time,
                    "keyframe": keyframe,
                }),
            ));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out.into_iter().map(|(_, _, entry)| entry).collect()
}

fn tracks(clip: &Clip, skeleton: Option<&RigSkeleton>, session: &Session) -> Vec<Value> {
    let mut rows: Vec<Value> = Vec::new();
    let mut listed: Vec<&str> = Vec::new();
    if let Some(skeleton) = skeleton {
        let mut depths: BTreeMap<&str, usize> = BTreeMap::new();
        if let Some(root) = skeleton.root
            && !skeleton.root_name.is_empty()
        {
            depths.insert(skeleton.root_name.as_str(), 0);
            rows.push(track_row(
                &skeleton.root_name,
                ROOT_POSE_PARENT,
                0,
                clip.track(&skeleton.root_name),
                Some(root),
                session,
            ));
            listed.push(skeleton.root_name.as_str());
        }
        for joint in &skeleton.joints {
            let parent = skeleton.track_parent(joint);
            let depth = depths.get(parent).map_or(0, |depth| depth + 1);
            depths.insert(joint.track(), depth);
            let track = clip.track(joint.track());
            rows.push(track_row(
                joint.track(),
                parent,
                depth,
                track,
                Some(joint.object1),
                session,
            ));
            listed.push(joint.track());
        }
    }
    for track in &clip.tracks {
        if listed.contains(&track.name.as_str()) {
            continue;
        }
        rows.push(track_row(
            &track.name,
            &track.parent,
            0,
            Some(track),
            None,
            session,
        ));
    }
    rows
}

fn track_row(
    name: &str,
    parent: &str,
    depth: usize,
    track: Option<&ClipTrack>,
    part: Option<InstanceId>,
    session: &Session,
) -> Value {
    json!({
        "name": name,
        "parent": parent,
        "depth": depth,
        "inRig": part.is_some(),
        "part": part,
        "muted": session.is_muted(name),
        "locked": session.is_locked(name),
        "mirror": mirrored_name(name),
        "keys": track.map(|track| track.keys.iter().map(|key| json!({
            "pose": key.pose,
            "keyframe": key.keyframe,
            "time": key.time,
            "weight": key.sample.weight,
            "maskWeight": key.sample.mask_weight,
            "easingStyle": key.easing_style,
            "easingStyleName": pose_easing_style_name(key.easing_style),
            "easingDirection": key.easing_direction,
            "easingDirectionName": pose_easing_direction_name(key.easing_direction),
            "position": key.sample.position.to_array(),
            "rotation": key.sample.rotation.to_array(),
        })).collect::<Vec<_>>()).unwrap_or_default(),
    })
}

fn sequences(document: &StudioDocument) -> Vec<Value> {
    document
        .arena()
        .iter()
        .filter(|node| node.class == ClassId::KeyframeSequence)
        .map(|node| {
            let arena = document.arena();
            let frames: Vec<InstanceId> = arena
                .children(node.id)
                .into_iter()
                .filter(|id| is_class(document, *id, ClassId::Keyframe))
                .collect();
            let keyframes = frames.len();
            let length = frames
                .iter()
                .filter_map(|id| match &arena.get(*id)?.component {
                    InstanceComponent::Keyframe(frame) => Some(frame.time),
                    _ => None,
                })
                .max_by(f32::total_cmp)
                .unwrap_or(0.0)
                .max(0.0);
            let mut times: Vec<f32> = frames
                .iter()
                .filter_map(|id| match arena.get(*id).map(|frame| &frame.component) {
                    Some(InstanceComponent::Keyframe(frame)) => Some(frame.time),
                    _ => None,
                })
                .collect();
            times.sort_by(f32::total_cmp);
            times.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
            if times.len() > 96 {
                let step = times.len() as f32 / 96.0;
                times = (0..96)
                    .map(|index| times[(index as f32 * step) as usize])
                    .collect();
            }
            let event_times: Vec<f32> = events(arena, node.id)
                .iter()
                .filter_map(|event| event.number("time").map(|time| time as f32))
                .collect();
            let mut owner: Option<(String, &'static str, InstanceId)> = None;
            let mut up = node.parent;
            while let Some(id) = up {
                let Some(parent) = arena.get(id) else {
                    break;
                };
                if parent.class == ClassId::AnimationGraph {
                    owner = Some((parent.name.clone(), "graph", id));
                    break;
                }
                if arena
                    .object(id)
                    .is_some_and(|object| object.animator().is_some())
                    && owner.is_none()
                {
                    owner = Some((parent.name.clone(), "rig", id));
                }
                up = parent.parent;
            }
            let folder = node
                .parent
                .and_then(|id| arena.get(id))
                .map(|parent| parent.name.clone())
                .unwrap_or_default();
            let (looped, priority) = match &node.component {
                InstanceComponent::KeyframeSequence(sequence) => {
                    (sequence.looped, sequence.priority)
                }
                _ => (false, 0),
            };
            json!({
                "id": node.id,
                "name": node.name,
                "path": document.arena().full_name(node.id),
                "keyframes": keyframes,
                "looped": looped,
                "priority": priority,
                "priorityName": ANIMATION_PRIORITIES
                    .iter()
                    .find(|(_, value)| *value == priority)
                    .map_or("Unknown", |(name, _)| *name),
                "length": length,
                "times": times,
                "events": event_times,
                "folder": folder,
                "owner": owner.as_ref().map(|(name, _, _)| name.clone()),
                "ownerKind": owner.as_ref().map(|(_, kind, _)| *kind),
                "ownerId": owner.as_ref().map(|(_, _, id)| *id),
            })
        })
        .collect()
}

fn rigs(document: &StudioDocument) -> Vec<Value> {
    document
        .arena()
        .iter()
        .filter(|node| {
            document
                .arena()
                .object(node.id)
                .is_some_and(|object| object.animator().is_some())
        })
        .filter_map(|node| {
            let skeleton = RigSkeleton::from_arena(document.arena(), node.id);
            if skeleton.is_empty() {
                return None;
            }
            Some(json!({
                "id": node.id,
                "name": node.name,
                "path": document.arena().full_name(node.id),
                "root": skeleton.root_name,
                "joints": skeleton.joints.len(),
                "tracks": skeleton.tracks(),
            }))
        })
        .collect()
}

fn enum_table(values: &'static [(&'static str, u32)]) -> Vec<Value> {
    values
        .iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect()
}

pub(in crate::host) fn sequence_of(
    document: &StudioDocument,
    id: InstanceId,
) -> Option<InstanceId> {
    let arena = document.arena();
    let node = arena.get(id)?;
    if node.class == ClassId::KeyframeSequence {
        return Some(id);
    }
    if matches!(
        node.component,
        InstanceComponent::Keyframe(_) | InstanceComponent::Pose(_)
    ) && let Some(found) =
        arena.find_first_ancestor(id, AncestorQuery::OfClass(ClassId::KeyframeSequence.name()))
    {
        return Some(found);
    }
    arena
        .children(id)
        .into_iter()
        .find(|child| is_class(document, *child, ClassId::KeyframeSequence))
}
