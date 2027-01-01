use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};

use asterune_game_core::Payload;
use asterune_game_core::animation::graph_eval::{GraphDebug, GraphEvent, PlayDebug};
use asterune_game_core::animation::rig_runtime::{graph_clip_names, graph_clip_sequence};
use asterune_game_core::animation::{
    Clip, ConditionOp, GraphDef, GraphTemplate, HumanBone, MaskPreset, Motion, RigLayout,
    character, weights_1d, weights_2d,
};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId};

use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::is_class;
use super::request::MotionPath;
use super::session::clip_of;

use crate::host::StudioHost;
use crate::i18n::tr;

/// A model in the place that reads as a rig.
#[derive(Clone, Serialize, Deserialize, AstraType)]
pub(crate) struct RigSummary {
    #[astra(id = "InstanceId")]
    pub id: InstanceId,
    pub name: String,
    pub path: String,
    /// Number of animated joints.
    pub joints: usize,
    /// Retargeting requires at least four recognized humanoid bones.
    pub human: bool,
}

/// One joint of a rig, for masks and the Rig pane.
#[derive(Clone, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Joint {
    /// Zero-based joint index in the rig.
    pub index: usize,
    /// The part it moves (`Right Arm`): the name a clip track uses.
    pub name: String,
    /// The motor's own name (`Right Shoulder`).
    pub motor: String,
    #[astra(id = "InstanceId")]
    pub motor_id: InstanceId,
    #[astra(id = "InstanceId")]
    pub part: InstanceId,
    /// The part it hangs from.
    pub parent: String,
    /// The joint that places its parent part (none: the rig's root).
    pub up: Option<usize>,
    /// Joint depth relative to the root.
    pub depth: usize,
    /// The human bone it reads as.
    pub bone: Option<String>,
}

pub(in crate::host) fn rigs(arena: &InstanceArena) -> Vec<RigSummary> {
    arena
        .iter()
        .filter(|node| {
            arena
                .object(node.id)
                .is_some_and(|object| object.animator().is_some())
        })
        .filter_map(|node| {
            let layout = RigLayout::from_arena(arena, node.id);
            if layout.is_empty() {
                return None;
            }
            let bones = character::classify(&layout);
            Some(RigSummary {
                id: node.id,
                name: node.name.clone(),
                path: arena.full_name(node.id).unwrap_or_default(),
                joints: layout.len(),
                human: bones.iter().flatten().count() >= 4,
            })
        })
        .collect()
}

pub(in crate::host) fn joints(arena: &InstanceArena, rig: InstanceId) -> Vec<Joint> {
    let layout = RigLayout::from_arena(arena, rig);
    let bones = character::classify(&layout);
    layout
        .joints
        .iter()
        .enumerate()
        .map(|(index, joint)| Joint {
            index,
            name: joint.child.clone(),
            motor: joint.name.clone(),
            motor_id: joint.motor,
            part: joint.object1,
            parent: joint.parent.clone(),
            up: joint.up,
            depth: joint.depth,
            bone: bones[index].map(HumanBone::name),
        })
        .collect()
}

fn graph_summaries(arena: &InstanceArena) -> Vec<Value> {
    arena
        .iter()
        .filter(|node| node.class == ClassId::AnimationGraph)
        .filter_map(|node| {
            let InstanceComponent::AnimationGraph(graph) = &node.component else {
                return None;
            };
            let graph = &graph.graph;
            let names: Vec<String> = graph_clip_names(arena, node.id).into_iter().map(|(name, _)| name).collect();
            let issues = graph.validate(&|clip| {
                names.iter().any(|name| name == clip) || graph_clip_sequence(arena, node.id, clip).is_some()
            });
            Some(json!({
                "id": node.id,
                "name": node.name,
                "path": arena.full_name(node.id),
                "layers": graph.layers.len(),
                "states": graph.layers.iter().map(|layer| layer.machine.states.len()).sum::<usize>(),
                "parameters": graph.parameters.len(),
                "errors": issues.iter().filter(|issue| issue.error).count(),
                "warnings": issues.iter().filter(|issue| !issue.error).count(),
            }))
        })
        .collect()
}

fn clips(
    arena: &InstanceArena,
    graph: InstanceId,
    cache: &RefCell<HashMap<InstanceId, (u64, Arc<Clip>)>>,
) -> Vec<Value> {
    graph_clip_names(arena, graph)
        .into_iter()
        .map(|(name, sequence)| {
            let clip = clip_of(arena, cache, sequence);
            json!({
                "name": name,
                "sequence": sequence,
                "length": clip.as_ref().map_or(0.0, |clip| clip.length()),
                "looped": clip.as_ref().is_some_and(|clip| clip.looped),
                "tracks": clip.as_ref().map_or(0, |clip| clip.tracks.len()),
                "events": clip.as_ref().map_or(Vec::new(), |clip| {
                    clip.events.iter().map(|event| json!({ "name": event.name, "value": event.value, "time": event.time })).collect()
                }),
            })
        })
        .collect()
}

fn issues_json(graph: &GraphDef, arena: &InstanceArena, id: InstanceId) -> Vec<Value> {
    graph
        .validate(&|clip| graph_clip_sequence(arena, id, clip).is_some())
        .into_iter()
        .map(|issue| {
            json!({
                "error": issue.error,
                "layer": issue.layer,
                "state": issue.state,
                "transition": issue.transition,
                "message": issue.message,
            })
        })
        .collect()
}

fn debug_json(debug: &GraphDebug) -> Value {
    let play = |play: &PlayDebug| {
        json!({
            "state": play.state,
            "progress": play.progress,
            "length": play.length,
            "looped": play.looped,
            "leaves": play.leaves.iter().map(|(clip, weight)| json!({ "clip": clip, "weight": weight })).collect::<Vec<_>>(),
        })
    };
    json!({
        "layers": debug.layers.iter().map(|layer| json!({
            "name": layer.name,
            "weight": layer.weight,
            "current": layer.current.as_ref().map(play),
            "source": layer.source.as_ref().map(play),
            "blend": layer.blend,
            "frozen": layer.frozen,
            "transition": layer.transition,
            "travel": layer.travel,
        })).collect::<Vec<_>>(),
        "params": debug.params.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>(),
        "rootMotion": {
            "position": debug.root_motion.translation.to_array(),
        },
    })
}

fn template_words(template: GraphTemplate) -> (String, String) {
    match template {
        GraphTemplate::Blank => (
            tr!("animgraph.labels.blank"),
            tr!("animgraph.labels.empty_layer"),
        ),
        GraphTemplate::Locomotion => (
            tr!("animgraph.labels.locomotion"),
            tr!("animgraph.messages.idle_speed_driven_walkrun_blend_jump_fall"),
        ),
    }
}

impl StudioHost {
    pub(super) fn graph_model(&self) -> Value {
        let project = self.project.borrow();
        let document = project.document();
        let arena = document.arena();
        let mut session = self.animgraph.borrow_mut();
        session.sync_document(document);
        let graphs = graph_summaries(arena);
        let rigs = rigs(arena);
        let templates: Vec<Value> = GraphTemplate::ALL
            .iter()
            .map(|template| {
                let (name, detail) = template_words(*template);
                json!({ "key": template.key(), "name": name, "detail": detail })
            })
            .collect();
        let stock: Vec<Value> = asterune_core_scripts::native::character_clips::shipped_names()
            .into_iter()
            .map(|name| json!(name))
            .collect();
        let preview = session.preview.as_ref().map(|preview| {
            json!({
                "rig": preview.rig,
                "rigName": arena.get(preview.rig).map(|node| node.name.clone()),
                "graph": preview.graph,
                "playing": preview.playing,
                "controls": preview.controls,
                "elapsed": preview.elapsed,
                "serial": preview.serial,
            })
        });
        let presets: Vec<Value> = MaskPreset::ALL
            .iter()
            .map(|preset| json!({ "key": preset.key(), "name": preset.name() }))
            .collect();
        let Some(open) = session
            .open
            .filter(|id| is_class(arena, *id, ClassId::AnimationGraph))
        else {
            return json!({
                "open": Value::Null,
                "graphs": graphs,
                "rigs": rigs,
                "templates": templates,
                "stock": stock,
                "presets": presets,
                "preview": preview,
            });
        };
        let graph = document.graph(open).unwrap_or_default();
        let preview_rig = session
            .preview
            .as_ref()
            .map(|preview| preview.rig)
            .or_else(|| self.default_rig(arena));
        json!({
            "open": open,
            "name": arena.get(open).map(|node| node.name.clone()),
            "path": arena.full_name(open),
            "graph": serde_json::to_value(graph.as_ref()).unwrap_or(Value::Null),
            "issues": issues_json(&graph, arena, open),
            "clips": clips(arena, open, &session.clips),
            "graphs": graphs,
            "rigs": rigs,
            "rig": preview_rig,
            "joints": preview_rig.map(|rig| joints(arena, rig)).unwrap_or_default(),
            "templates": templates,
            "stock": stock,
            "presets": presets,
            "preview": preview,
            "ops": ConditionOp::ALL.iter().map(|op| json!({ "key": op.key(), "symbol": op.symbol() })).collect::<Vec<_>>(),
        })
    }

    pub(super) fn default_rig(&self, arena: &InstanceArena) -> Option<InstanceId> {
        if let Some(rig) = self.animation.binding().rig
            && arena.get(rig).is_some()
        {
            return Some(rig);
        }
        let rigs = rigs(arena);
        rigs.iter()
            .find(|rig| rig.human)
            .or_else(|| rigs.first())
            .map(|rig| rig.id)
    }

    pub(super) fn blend_field(&self, payload: &Value) -> Result<Value> {
        let project = self.project.borrow();
        let document = project.document();
        let open = self
            .animgraph
            .borrow()
            .open
            .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.no_graph_open")))?;
        let graph = document
            .graph(open)
            .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.graph_no_longer_exists")))?;
        let path = MotionPath::parse(payload)?;
        let motion = graph
            .layer(&path.layer)
            .and_then(|layer| layer.machine.state(&path.state))
            .and_then(|state| state.motion.at_path(&path.steps))
            .ok_or_else(|| anyhow!("{}", tr!("animgraph.labels.motion_no_longer_exists")))?;
        let cells = payload.uint("cells").unwrap_or(24).clamp(4, 64) as usize;
        match motion {
            Motion::Blend2D { points, mode, .. } => {
                let samples: Vec<glam::Vec2> = points
                    .iter()
                    .map(|point| glam::Vec2::from(point.at))
                    .collect();
                let (mut low, mut high) = (glam::Vec2::splat(-1.0), glam::Vec2::splat(1.0));
                for sample in &samples {
                    low = low.min(*sample);
                    high = high.max(*sample);
                }
                let pad = (high - low).max(glam::Vec2::splat(0.5)) * 0.15;
                low -= pad;
                high += pad;
                let mut grid = Vec::with_capacity(cells * cells);
                for row in 0..cells {
                    for column in 0..cells {
                        let at = glam::Vec2::new(
                            low.x + (high.x - low.x) * (column as f32 + 0.5) / cells as f32,
                            high.y - (high.y - low.y) * (row as f32 + 0.5) / cells as f32,
                        );
                        let weights = weights_2d(&samples, at, *mode);
                        let (top, weight) = weights
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                            .map_or((0, 0.0), |(index, weight)| (index, *weight));
                        grid.push(json!([top, weight]));
                    }
                }
                Ok(json!({
                    "kind": "blend2d",
                    "cells": cells,
                    "low": low.to_array(),
                    "high": high.to_array(),
                    "grid": grid,
                }))
            }
            Motion::Blend1D { points, .. } => {
                let at: Vec<f32> = points.iter().map(|point| point.at).collect();
                let low = at.iter().copied().fold(0.0f32, f32::min);
                let high = at.iter().copied().fold(1.0f32, f32::max);
                let pad = ((high - low) * 0.1).max(0.25);
                let (low, high) = (low - pad, high + pad);
                let lanes: Vec<Value> = (0..cells)
                    .map(|column| {
                        let x = low + (high - low) * (column as f32 + 0.5) / cells as f32;
                        json!(weights_1d(&at, x))
                    })
                    .collect();
                Ok(
                    json!({ "kind": "blend1d", "cells": cells, "low": low, "high": high, "lanes": lanes }),
                )
            }
            _ => Ok(json!({ "kind": motion.kind() })),
        }
    }
}

pub(super) fn preview_debug(frame: &super::preview::PreviewFrame) -> Value {
    let mut debug = debug_json(&frame.debug);
    let events: Vec<Value> = frame
        .events
        .iter()
        .map(|entry| match &entry.event {
            GraphEvent::StateChanged { layer, from, to } => json!({
                "kind": "state",
                "layer": layer,
                "from": from,
                "to": to,
                "at": entry.at,
                "serial": entry.serial,
            }),
            GraphEvent::Marker {
                layer,
                state,
                name,
                value,
            } => json!({
                "kind": "marker",
                "layer": layer,
                "state": state,
                "name": name,
                "value": value,
                "at": entry.at,
                "serial": entry.serial,
            }),
        })
        .collect();
    debug["events"] = json!(events);
    debug["playing"] = json!(frame.playing);
    debug["elapsed"] = json!(frame.elapsed);
    debug["serial"] = json!(frame.serial);
    debug
}
