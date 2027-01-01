use std::collections::{HashMap, VecDeque};

use anyhow::{Result, anyhow};

use asterune_game_core::animation::graph::{Condition, DirectChild, GraphEditError};
use asterune_game_core::animation::{
    Blend2DMode, ConditionOp, GraphDef, MaskDef, Motion, Point1D, Point2D, RigLayout, StateDef,
};

use serde_json::{Value, json};

use super::request::{Coordinate, Edit, MotionField, MotionKind, MotionPath, Patch};

use crate::i18n::tr;

pub(super) fn apply(
    graph: &mut GraphDef,
    edit: Edit,
    rig: Option<&RigLayout>,
) -> Result<(String, bool, Value)> {
    let mut answer = Value::Null;
    let mut coalesce = false;
    let label = match edit {
        Edit::AddParameter { kind, name } => {
            let name = edited(graph.add_parameter(&name, kind))?;
            answer = json!({ "name": name });
            format!("Add Parameter {name}")
        }
        Edit::RemoveParameter { name } => {
            edited(graph.remove_parameter(&name))?;
            format!("Remove Parameter {name}")
        }
        Edit::RenameParameter { name, to } => {
            let to = edited(graph.rename_parameter(&name, &to))?;
            answer = json!({ "name": to });
            format!("Rename Parameter {to}")
        }
        Edit::SetParameter { name, patch } => {
            if let Some(kind) = patch.kind {
                edited(graph.set_parameter_kind(&name, kind))?;
            }
            let param = graph
                .parameters
                .iter_mut()
                .find(|param| param.name == name)
                .ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!("animgraph.errors.parameter_name_not_found", name = name)
                    )
                })?;
            coalesce = patch.default.is_present();
            if let Patch::Set(value) = patch.default {
                param.default = param.coerce(value);
            }
            patch.min.apply(&mut param.min);
            patch.max.apply(&mut param.max);
            if let (Some(min), Some(max)) = (param.min, param.max)
                && min > max
            {
                param.max = Some(min);
            }
            param.default = param.coerce(param.default);
            format!("Edit Parameter {name}")
        }
        Edit::MoveParameter { name, to } => {
            edited(graph.move_parameter(&name, to))?;
            format!("Move Parameter {name}")
        }
        Edit::AddLayer { name } => {
            let name = edited(graph.add_layer(&name))?;
            answer = json!({ "name":name });
            format!("Add Layer {name}")
        }
        Edit::RemoveLayer { layer } => {
            edited(graph.remove_layer(&layer))?;
            format!("Remove Layer {layer}")
        }
        Edit::RenameLayer { layer, to } => {
            let to = edited(graph.rename_layer(&layer, &to))?;
            answer = json!({ "name":to });
            format!("Rename Layer {to}")
        }
        Edit::SetLayer { layer, patch } => {
            if let Patch::Set(mask) = &patch.mask
                && !graph.masks.iter().any(|candidate| candidate.name == *mask)
            {
                return Err(anyhow!(
                    "{}",
                    tr!("animgraph.errors.mask_name_not_found", name = mask)
                ));
            }
            let target = edited(graph.layer_mut(&layer))?;
            if let Some(weight) = patch.weight {
                target.weight = weight.clamp(0.0, 1.0);
                coalesce = true;
            }
            if let Some(blend) = patch.blend {
                target.blend = blend;
            }
            patch.mask.apply(&mut target.mask);
            format!("Edit Layer {layer}")
        }
        Edit::MoveLayer { layer, to } => {
            edited(graph.move_layer(&layer, to))?;
            format!("Move Layer {layer}")
        }
        Edit::SetRootMotion { mode } => {
            graph.root_motion = mode;
            "Root Motion".to_owned()
        }
        Edit::AddState {
            layer,
            name,
            motion,
            at,
        } => {
            let at = free_spot(graph, &layer, at);
            let base = name.unwrap_or_else(|| match &motion {
                Motion::Clip { clip } if !clip.is_empty() => clip.clone(),
                Motion::Blend1D { .. } => "Blend".into(),
                Motion::Blend2D { .. } => "Blend Space".into(),
                Motion::Direct { .. } => "Direct".into(),
                _ => "State".into(),
            });
            let name =
                edited(graph.add_state(&layer, StateDef::new(base, motion).at(at[0], at[1])))?;
            answer = json!({ "name":name });
            format!("Add State {name}")
        }
        Edit::DuplicateStates { layer, names } => {
            let mut made = Vec::new();
            for name in names {
                let Some(state) = graph
                    .layer(&layer)
                    .and_then(|layer| layer.machine.state(&name))
                    .cloned()
                else {
                    continue;
                };
                let copy = StateDef {
                    at: [state.at[0] + 40.0, state.at[1] + 40.0],
                    ..state
                };
                made.push(edited(graph.add_state(&layer, copy))?);
            }
            answer = json!({ "names":made });
            "Duplicate States".to_owned()
        }
        Edit::RemoveStates { layer, names } => {
            for name in &names {
                edited(graph.remove_state(&layer, name))?;
            }
            if names.len() == 1 {
                format!("Remove State {}", names[0])
            } else {
                format!("Remove {} States", names.len())
            }
        }
        Edit::RenameState { layer, name, to } => {
            let to = edited(graph.rename_state(&layer, &name, &to))?;
            answer = json!({ "name":to });
            format!("Rename State {to}")
        }
        Edit::MoveStates {
            layer,
            moves,
            entry_at,
            any_at,
        } => {
            let target = edited(graph.layer_mut(&layer))?;
            for (name, at) in moves {
                if let Some(state) = target.machine.state_mut(&name) {
                    state.at = at;
                }
            }
            if let Some(at) = entry_at {
                target.machine.entry_at = at;
            }
            if let Some(at) = any_at {
                target.machine.any_at = at;
            }
            coalesce = true;
            "Move States".to_owned()
        }
        Edit::AutoLayout { layer } => {
            auto_layout(graph, &layer)?;
            "Arrange States".to_owned()
        }
        Edit::SetState { layer, name, patch } => {
            if let Patch::Set(param) = &patch.speed_param
                && !graph
                    .parameters
                    .iter()
                    .any(|candidate| candidate.name == *param && candidate.kind.is_numeric())
            {
                return Err(anyhow!(
                    "{}",
                    tr!("animgraph.errors.name_not_number_parameter", name = param)
                ));
            }
            let state = edited(graph.state_mut(&layer, &name))?;
            if let Some(speed) = patch.speed {
                state.speed = speed.clamp(-10.0, 10.0);
                coalesce = true;
            }
            patch.speed_param.apply(&mut state.speed_param);
            patch.sync.apply(&mut state.sync);
            if let Some(playback) = patch.playback {
                state.playback = playback;
            }
            patch.color.apply(&mut state.color);
            patch.note.apply(&mut state.note);
            format!("Edit State {name}")
        }
        Edit::SetEntry { layer, name } => {
            edited(graph.set_entry(&layer, &name))?;
            format!("Start {layer} at {name}")
        }
        Edit::SetMotionKind { path, kind } => {
            let snapshot = graph.clone();
            let target = motion_at(graph, &path)?;
            *target = motion_of_kind(kind, target, &snapshot);
            "Change Motion".to_owned()
        }
        Edit::SetMotion { path, motion } => {
            *motion_at(graph, &path)? = motion;
            "Change Motion".to_owned()
        }
        Edit::SetMotionField { path, field } => {
            let field_name = match &field {
                MotionField::Clip(_) => "clip",
                MotionField::Param(_) => "param",
                MotionField::X(_) => "x",
                MotionField::Y(_) => "y",
                MotionField::Mode(_) => "mode",
            };
            match (motion_at(graph, &path)?, field) {
                (Motion::Clip { clip }, MotionField::Clip(value)) => *clip = value,
                (Motion::Blend1D { param, .. }, MotionField::Param(value)) => *param = value,
                (Motion::Blend2D { x, .. }, MotionField::X(value)) => *x = value,
                (Motion::Blend2D { y, .. }, MotionField::Y(value)) => *y = value,
                (Motion::Blend2D { mode, .. }, MotionField::Mode(value)) => *mode = value,
                _ => {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            "animgraph.messages.motion_missing_field",
                            field = field_name
                        )
                    ));
                }
            }
            "Edit Motion".to_owned()
        }
        Edit::AddPoint {
            path,
            clip,
            param,
            at,
        } => {
            let child = clip_motion(clip);
            let added = match motion_at(graph, &path)? {
                Motion::Blend1D { points, .. } => {
                    let at = match at {
                        None => points.iter().map(|point| point.at).fold(-1.0f32, f32::max) + 1.0,
                        Some(Coordinate::Scalar(value)) => value,
                        Some(Coordinate::Plane(_)) => {
                            return Err(anyhow!("A 1D blend point must be a number"));
                        }
                    };
                    points.push(Point1D {
                        at,
                        motion: child,
                        speed: 1.0,
                    });
                    points.len() - 1
                }
                Motion::Blend2D { points, .. } => {
                    let at = match at {
                        None => [points.len() as f32 * 0.5, 0.0],
                        Some(Coordinate::Plane(value)) => value,
                        Some(Coordinate::Scalar(_)) => {
                            return Err(anyhow!("A 2D blend point requires two coordinates"));
                        }
                    };
                    points.push(Point2D {
                        at,
                        motion: child,
                        speed: 1.0,
                    });
                    points.len() - 1
                }
                Motion::Direct { children } => {
                    children.push(DirectChild {
                        param,
                        motion: child,
                    });
                    children.len() - 1
                }
                _ => {
                    return Err(anyhow!(
                        "{}",
                        tr!("animgraph.messages.motions_added_only_blends")
                    ));
                }
            };
            answer = json!({ "index":added });
            "Add Motion".to_owned()
        }
        Edit::SetPoint { path, index, patch } => {
            match motion_at(graph, &path)? {
                Motion::Blend1D { points, .. } => {
                    let point = points.get_mut(index).ok_or_else(missing_motion)?;
                    match patch.at {
                        Some(Coordinate::Scalar(value)) => {
                            point.at = value;
                            coalesce = true;
                        }
                        Some(Coordinate::Plane(_)) => {
                            return Err(anyhow!("A 1D blend point must be a number"));
                        }
                        None => {}
                    }
                    if let Some(speed) = patch.speed {
                        point.speed = speed;
                    }
                    if let Some(clip) = patch.clip {
                        point.motion = clip_motion(clip);
                    }
                }
                Motion::Blend2D { points, .. } => {
                    let point = points.get_mut(index).ok_or_else(missing_motion)?;
                    match patch.at {
                        Some(Coordinate::Plane(value)) => {
                            point.at = value;
                            coalesce = true;
                        }
                        Some(Coordinate::Scalar(_)) => {
                            return Err(anyhow!("A 2D blend point requires two coordinates"));
                        }
                        None => {}
                    }
                    if let Some(speed) = patch.speed {
                        point.speed = speed;
                    }
                    if let Some(clip) = patch.clip {
                        point.motion = clip_motion(clip);
                    }
                }
                Motion::Direct { children } => {
                    let child = children.get_mut(index).ok_or_else(missing_motion)?;
                    if let Some(param) = patch.param {
                        child.param = param;
                    }
                    if let Some(clip) = patch.clip {
                        child.motion = clip_motion(clip);
                    }
                }
                _ => {
                    return Err(anyhow!(
                        "{}",
                        tr!("animgraph.messages.motions_added_only_blends")
                    ));
                }
            }
            "Edit Blend".to_owned()
        }
        Edit::RemovePoint { path, index } => {
            let removed = match motion_at(graph, &path)? {
                Motion::Blend1D { points, .. } if index < points.len() => {
                    points.remove(index);
                    true
                }
                Motion::Blend2D { points, .. } if index < points.len() => {
                    points.remove(index);
                    true
                }
                Motion::Direct { children } if index < children.len() => {
                    children.remove(index);
                    true
                }
                _ => false,
            };
            if !removed {
                return Err(missing_motion());
            }
            "Remove Motion".to_owned()
        }
        Edit::AddTransition { layer, from, to } => {
            let at = edited(graph.add_transition(&layer, from.as_deref(), &to))?;
            answer = json!({ "index":at });
            format!("Add Transition to {to}")
        }
        Edit::SetTransition {
            layer,
            index,
            patch,
        } => {
            let transition = edited(graph.transition_mut(&layer, index))?;
            if let Some(duration) = patch.duration {
                transition.duration = duration.clamp(0.0, 10.0);
                coalesce = true;
            }
            if patch.exit_time.is_present() {
                coalesce = patch.exit_time.is_set();
                match patch.exit_time {
                    Patch::Clear => transition.exit_time = None,
                    Patch::Set(value) => transition.exit_time = Some(value.clamp(0.0, 100.0)),
                    Patch::Keep => {}
                }
            }
            if let Some(offset) = patch.offset {
                transition.offset = offset.clamp(0.0, 1.0);
                coalesce = true;
            }
            if let Some(value) = patch.interruptible {
                transition.interruptible = value;
            }
            if let Some(value) = patch.restart {
                transition.restart = value;
            }
            if let Some(value) = patch.muted {
                transition.muted = value;
            }
            if let Some(ease) = patch.ease {
                transition.ease = ease;
            }
            "Edit Transition".to_owned()
        }
        Edit::RemoveTransitions { layer, mut indices } => {
            indices.sort_unstable();
            indices.dedup();
            for index in indices.iter().rev() {
                edited(graph.remove_transition(&layer, *index))?;
            }
            if indices.len() == 1 {
                "Remove Transition".to_owned()
            } else {
                format!("Remove {} Transitions", indices.len())
            }
        }
        Edit::MoveTransition { layer, index, to } => {
            edited(graph.move_transition(&layer, index, to))?;
            "Reorder Transitions".to_owned()
        }
        Edit::AddCondition {
            layer,
            index,
            param,
        } => {
            let param = param
                .or_else(|| graph.parameters.first().map(|param| param.name.clone()))
                .ok_or_else(|| {
                    anyhow!(
                        "{}",
                        tr!("animgraph.actions.add_parameter_before_creating_condition")
                    )
                })?;
            let kind = graph
                .parameter(&param)
                .map(|param| param.kind)
                .unwrap_or_default();
            edited(graph.transition_mut(&layer, index))?
                .conditions
                .push(Condition {
                    param,
                    op: ConditionOp::for_kind(kind)[0],
                    value: 0.0,
                });
            "Add Condition".to_owned()
        }
        Edit::SetCondition {
            layer,
            index,
            condition,
            patch,
        } => {
            let kind = patch
                .param
                .as_ref()
                .map(|param| {
                    graph
                        .parameter(param)
                        .map(|param| param.kind)
                        .ok_or_else(|| {
                            anyhow!(
                                "{}",
                                tr!("animgraph.errors.parameter_param_not_found", param = param)
                            )
                        })
                })
                .transpose()?;
            let condition = edited(graph.transition_mut(&layer, index))?
                .conditions
                .get_mut(condition)
                .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.condition_no_longer_exists")))?;
            if let (Some(param), Some(kind)) = (patch.param, kind) {
                condition.param = param;
                if !ConditionOp::for_kind(kind).contains(&condition.op) {
                    condition.op = ConditionOp::for_kind(kind)[0];
                }
            }
            if let Some(op) = patch.op {
                condition.op = op;
            }
            if let Some(value) = patch.value {
                condition.value = value;
                coalesce = true;
            }
            "Edit Condition".to_owned()
        }
        Edit::RemoveCondition {
            layer,
            index,
            condition,
        } => {
            let transition = edited(graph.transition_mut(&layer, index))?;
            if condition >= transition.conditions.len() {
                return Err(anyhow!(
                    "{}",
                    tr!("animgraph.labels.condition_no_longer_exists")
                ));
            }
            transition.conditions.remove(condition);
            "Remove Condition".to_owned()
        }
        Edit::AddMask {
            name,
            preset,
            layer,
        } => {
            let mask = match (preset, rig) {
                (Some(preset), Some(layout)) => preset.build(layout),
                (Some(preset), None) => MaskDef::new(preset.name()),
                (None, _) => MaskDef::new(name),
            };
            let name = edited(graph.add_mask(mask))?;
            if let Some(layer) = layer {
                edited(graph.layer_mut(&layer))?.mask = Some(name.clone());
            }
            answer = json!({ "name":name });
            format!("Add Mask {name}")
        }
        Edit::RemoveMask { name } => {
            edited(graph.remove_mask(&name))?;
            format!("Remove Mask {name}")
        }
        Edit::RenameMask { name, to } => {
            let to = edited(graph.rename_mask(&name, &to))?;
            answer = json!({ "name":to });
            format!("Rename Mask {to}")
        }
        Edit::ApplyMaskPreset { name, preset } => {
            let layout = rig.ok_or_else(|| {
                anyhow!(
                    "{}",
                    tr!("animgraph.messages.select_preview_rig_before_applying_joint_presets")
                )
            })?;
            edited(graph.mask_mut(&name))?.joints = preset.build(layout).joints;
            format!("Mask {name} to {}", preset.name())
        }
        Edit::SetMaskJoint {
            mask,
            joint,
            remove,
            weight,
            below,
        } => {
            let mask = edited(graph.mask_mut(&mask))?;
            if remove {
                mask.remove(&joint);
            } else {
                coalesce = weight.is_present();
                let current = mask.entry(&joint);
                let weight = match weight {
                    Patch::Set(value) => value,
                    Patch::Keep | Patch::Clear => current.map_or(1.0, |entry| entry.weight),
                };
                let below = below.unwrap_or_else(|| current.is_none_or(|entry| entry.below));
                mask.set(joint.clone(), weight, below);
            }
            format!("Mask {joint}")
        }
        Edit::ClearMask { name } => {
            edited(graph.mask_mut(&name))?.joints.clear();
            format!("Clear Mask {name}")
        }
    };
    Ok((label, coalesce, answer))
}

fn missing_motion() -> anyhow::Error {
    anyhow!("{}", tr!("animgraph.labels.motion_no_longer_exists"))
}
fn clip_motion(clip: String) -> Motion {
    if clip.is_empty() {
        Motion::Empty
    } else {
        Motion::clip(clip)
    }
}
fn motion_at<'a>(graph: &'a mut GraphDef, path: &MotionPath) -> Result<&'a mut Motion> {
    edited(graph.state_mut(&path.layer, &path.state))?
        .motion
        .at_path_mut(&path.steps)
        .ok_or_else(missing_motion)
}

fn motion_of_kind(kind: MotionKind, old: &Motion, graph: &GraphDef) -> Motion {
    let first_number = || {
        graph
            .parameters
            .iter()
            .find(|param| param.kind.is_numeric())
            .map(|param| param.name.clone())
            .unwrap_or_default()
    };
    let children: Vec<Motion> = match old {
        Motion::Clip { .. } => vec![old.clone()],
        Motion::Blend1D { points, .. } => points.iter().map(|point| point.motion.clone()).collect(),
        Motion::Blend2D { points, .. } => points.iter().map(|point| point.motion.clone()).collect(),
        Motion::Direct { children } => children.iter().map(|child| child.motion.clone()).collect(),
        Motion::Empty => Vec::new(),
    };
    match kind {
        MotionKind::Empty => Motion::Empty,
        MotionKind::Clip => match old {
            Motion::Clip { .. } => old.clone(),
            _ => children
                .into_iter()
                .find(|motion| matches!(motion, Motion::Clip { .. }))
                .unwrap_or(Motion::Clip {
                    clip: String::new(),
                }),
        },
        MotionKind::Blend1D => Motion::Blend1D {
            param: first_number(),
            points: children
                .into_iter()
                .enumerate()
                .map(|(index, motion)| Point1D {
                    at: index as f32,
                    motion,
                    speed: 1.0,
                })
                .collect(),
        },
        MotionKind::Blend2D => {
            let axes: Vec<String> = graph
                .parameters
                .iter()
                .filter(|param| param.kind.is_numeric())
                .map(|param| param.name.clone())
                .take(2)
                .collect();
            let spots = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]];
            Motion::Blend2D {
                x: axes.first().cloned().unwrap_or_default(),
                y: axes.get(1).cloned().unwrap_or_default(),
                mode: Blend2DMode::Cartesian,
                points: children
                    .into_iter()
                    .enumerate()
                    .map(|(index, motion)| Point2D {
                        at: spots.get(index).copied().unwrap_or([index as f32, 0.0]),
                        motion,
                        speed: 1.0,
                    })
                    .collect(),
            }
        }
        MotionKind::Direct => Motion::Direct {
            children: children
                .into_iter()
                .map(|motion| DirectChild {
                    param: first_number(),
                    motion,
                })
                .collect(),
        },
    }
}
fn edited<T>(result: std::result::Result<T, GraphEditError>) -> Result<T> {
    result.map_err(|error| anyhow!(error.0))
}

fn free_spot(graph: &GraphDef, layer: &str, wanted: Option<[f32; 2]>) -> [f32; 2] {
    let taken: Vec<[f32; 2]> = graph
        .layer(layer)
        .map(|layer| layer.machine.states.iter().map(|state| state.at).collect())
        .unwrap_or_default();
    let mut spot = wanted.unwrap_or_else(|| {
        let right = taken.iter().map(|at| at[0]).fold(-260.0f32, f32::max);
        [right + 260.0, 0.0]
    });
    for _ in 0..64 {
        if taken
            .iter()
            .all(|at| (at[0] - spot[0]).abs() > 150.0 || (at[1] - spot[1]).abs() > 70.0)
        {
            break;
        }
        spot[1] += 90.0;
    }
    spot
}

fn auto_layout(graph: &mut GraphDef, layer: &str) -> Result<()> {
    let layer = edited(graph.layer_mut(layer))?;
    let machine = &mut layer.machine;
    let names: Vec<String> = machine
        .states
        .iter()
        .map(|state| state.name.clone())
        .collect();
    let mut depth: HashMap<String, usize> = HashMap::new();
    let entry = machine.entry_state().map(|state| state.name.clone());
    let mut frontier: VecDeque<String> = VecDeque::new();
    if let Some(entry) = entry {
        depth.insert(entry.clone(), 0);
        frontier.push_back(entry);
    }
    while let Some(at) = frontier.pop_front() {
        let next = depth[&at] + 1;
        for transition in &machine.transitions {
            if transition.from.as_deref() == Some(at.as_str())
                && !depth.contains_key(&transition.to)
            {
                depth.insert(transition.to.clone(), next);
                frontier.push_back(transition.to.clone());
            }
        }
    }
    let deepest = depth.values().copied().max().unwrap_or(0);
    for name in &names {
        if !depth.contains_key(name) {
            depth.insert(name.clone(), deepest + 1);
        }
    }
    let mut rows: HashMap<usize, usize> = HashMap::new();
    for state in &mut machine.states {
        let column = depth[&state.name];
        let row = rows.entry(column).or_insert(0);
        state.at = [column as f32 * 320.0, *row as f32 * 150.0];
        *row += 1;
    }
    machine.entry_at = [-300.0, 0.0];
    machine.any_at = [-300.0, 150.0];
    Ok(())
}
