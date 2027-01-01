use std::collections::HashMap;

use asterune_game_protocol::{GraphSource, GraphUpdate, LayerChange};

use crate::animation::graph::ParameterKind;
use crate::animation::graph_eval::GraphRuntime;
use crate::animation::player::{AnimationTarget, GraphId};
use crate::instance::{ClassId, InstanceId};
use crate::world::World;

pub const PARAM_STEP: f32 = 0.01;

pub const FOLLOW_FADE: f32 = 0.15;

const MAX_WAITING: usize = 4096;

#[derive(Debug, Default)]
pub(crate) struct Replica {
    sent: HashMap<GraphId, Sent>,
    followed: HashMap<(InstanceId, u8), (GraphSource, GraphId)>,
    scenes: HashMap<String, InstanceId>,
    waiting: HashMap<(InstanceId, u8), GraphUpdate>,
}

#[derive(Debug)]
struct Sent {
    target: InstanceId,
    slot: u8,
    source: GraphSource,
    params: Vec<f32>,
    layers: Vec<Option<usize>>,
}

impl Replica {
    pub(crate) fn follows(&self, target: InstanceId) -> bool {
        self.followed
            .keys()
            .any(|(followed, _)| *followed == target)
    }

    fn is_followed(&self, id: GraphId) -> bool {
        self.followed.values().any(|(_, followed)| *followed == id)
    }

    fn free_slot(&self, target: InstanceId) -> Option<u8> {
        (0..=u8::MAX).find(|slot| {
            !self
                .sent
                .values()
                .any(|sent| sent.target == target && sent.slot == *slot)
        })
    }
}

fn moved(sent: f32, now: f32) -> bool {
    (now - sent).abs() > PARAM_STEP * sent.abs().max(1.0)
}

impl World {
    fn graph_source(&self, graph: InstanceId) -> Option<GraphSource> {
        let node = self.node(graph)?;
        if node.parent.is_some() {
            return Some(GraphSource::Instance(graph));
        }
        self.scene_origin(graph)
            .map(|key| GraphSource::Scene(key.to_owned()))
    }

    pub fn graph_changes(&mut self) -> Vec<GraphUpdate> {
        self.forget_followed_gone();
        if !self.sends_any_animation() {
            return Vec::new();
        }
        let senders = self.animation_senders();
        let mut ids: Vec<GraphId> = self.animations.graph_ids().collect();
        ids.sort();
        let mut replica = std::mem::take(&mut self.animations.replica);
        let mut out = Vec::new();
        let mut seen = Vec::with_capacity(ids.len());
        for id in ids {
            if replica.is_followed(id) {
                continue;
            }
            let Some(graph) = self.animations.graph(id) else {
                continue;
            };
            if !graph.playing && !graph.active {
                continue;
            }
            let AnimationTarget::Model(target) = graph.target;
            if !senders.sends(target) {
                continue;
            }
            let Some(source) = self.graph_source(graph.graph) else {
                continue;
            };
            let runtime = &graph.runtime;
            let current = replica
                .sent
                .get(&id)
                .is_some_and(|sent| sent.target == target && sent.source == source);
            if !current {
                if let Some(old) = replica.sent.remove(&id) {
                    out.push(GraphUpdate::ended(old.target, old.slot));
                }
                let Some(slot) = replica.free_slot(target) else {
                    continue;
                };
                seen.push(id);
                let update = full_update(target, slot, source.clone(), runtime);
                replica.sent.insert(
                    id,
                    Sent {
                        target,
                        slot,
                        source,
                        params: runtime.parameters().map(|(_, _, value)| value).collect(),
                        layers: (0..runtime.layer_count())
                            .map(|layer| runtime.state_at(layer))
                            .collect(),
                    },
                );
                out.push(update);
                continue;
            }
            seen.push(id);
            let Some(sent) = replica.sent.get_mut(&id) else {
                continue;
            };
            let mut update = GraphUpdate {
                target,
                slot: sent.slot,
                source: None,
                params: Vec::new(),
                layers: Vec::new(),
                ended: false,
            };
            sent.params.resize(runtime.parameters().count(), f32::NAN);
            for (index, (_, kind, value)) in runtime.parameters().enumerate() {
                if kind == ParameterKind::Trigger || !moved(sent.params[index], value) {
                    continue;
                }
                sent.params[index] = value;
                update.params.push((index as u16, value));
            }
            sent.layers.resize(runtime.layer_count(), None);
            for layer in 0..runtime.layer_count() {
                let state = runtime.state_at(layer);
                if sent.layers[layer] != state {
                    sent.layers[layer] = state;
                    update.layers.push(LayerChange {
                        layer: layer as u16,
                        state: state.map(|state| state as u16),
                        progress: runtime.progress(layer).unwrap_or(0.0),
                    });
                }
            }
            if !update.params.is_empty() || !update.layers.is_empty() {
                out.push(update);
            }
        }
        let gone: Vec<GraphId> = replica
            .sent
            .keys()
            .copied()
            .filter(|id| !seen.contains(id))
            .collect();
        for id in gone {
            if let Some(old) = replica.sent.remove(&id) {
                out.push(GraphUpdate::ended(old.target, old.slot));
            }
        }
        self.animations.replica = replica;
        out
    }

    pub fn graph_snapshot(&self) -> Vec<GraphUpdate> {
        let mut sent: Vec<(&GraphId, &Sent)> = self.animations.replica.sent.iter().collect();
        sent.sort_by_key(|(id, _)| **id);
        sent.into_iter()
            .filter_map(|(id, sent)| {
                let graph = self.animations.graph(*id)?;
                Some(full_update(
                    sent.target,
                    sent.slot,
                    sent.source.clone(),
                    &graph.runtime,
                ))
            })
            .collect()
    }

    pub fn apply_graph_updates(&mut self, updates: Vec<GraphUpdate>) {
        self.forget_followed_gone();
        let waiting = std::mem::take(&mut self.animations.replica.waiting);
        for update in waiting.into_values().chain(updates) {
            self.apply_graph_update(update);
        }
    }

    fn apply_graph_update(&mut self, update: GraphUpdate) {
        let key = (update.target, update.slot);
        if update.ended {
            self.animations.replica.waiting.remove(&key);
            if let Some((_, id)) = self.animations.replica.followed.remove(&key) {
                self.destroy_graph(id);
            }
            return;
        }
        if self.node(update.target).is_none() {
            self.wait_for(key, update);
            return;
        }
        if self.sends_animation(update.target) {
            return;
        }
        let held = self.animations.replica.followed.get(&key).cloned();
        let held = held.filter(|(source, id)| {
            self.animations.graph(*id).is_some()
                && update.source.as_ref().is_none_or(|named| named == source)
        });
        let (id, fresh) = match held {
            Some((_, id)) => (id, false),
            None => {
                let Some(source) = update.source.clone() else {
                    return;
                };
                let Some(graph) = self.followed_graph_instance(&source) else {
                    if matches!(source, GraphSource::Instance(_)) {
                        self.wait_for(key, update);
                    }
                    return;
                };
                if let Some((_, old)) = self.animations.replica.followed.remove(&key) {
                    self.destroy_graph(old);
                }
                let Ok(id) = self.load_graph(AnimationTarget::Model(update.target), graph) else {
                    return;
                };
                self.animations.replica.followed.insert(key, (source, id));
                (id, true)
            }
        };
        let Some(graph) = self.animations.graph_mut(id) else {
            return;
        };
        let runtime = &mut graph.runtime;
        for (index, value) in &update.params {
            runtime.set_at(usize::from(*index), *value);
        }
        let fade = if fresh { 0.0 } else { FOLLOW_FADE };
        for change in &update.layers {
            runtime.follow(
                usize::from(change.layer),
                change.state.map(usize::from),
                change.progress,
                fade,
            );
        }
    }

    fn wait_for(&mut self, key: (InstanceId, u8), update: GraphUpdate) {
        let waiting = &mut self.animations.replica.waiting;
        if let Some(held) = waiting.get_mut(&key) {
            held.merge(update);
            return;
        }
        if waiting.len() >= MAX_WAITING {
            waiting.clear();
        }
        waiting.insert(key, update);
    }

    fn followed_graph_instance(&mut self, source: &GraphSource) -> Option<InstanceId> {
        let is_graph = |world: &World, id: InstanceId| {
            world
                .node(id)
                .is_some_and(|node| node.class == ClassId::AnimationGraph)
        };
        match source {
            GraphSource::Instance(id) => is_graph(self, *id).then_some(*id),
            GraphSource::Scene(key) => {
                if let Some(id) = self.animations.replica.scenes.get(key).copied()
                    && is_graph(self, id)
                {
                    return Some(id);
                }
                let id = self.instantiate_scene(key, None, None).ok()?;
                if !is_graph(self, id) {
                    let _ = self.instances_mut().destroy(id);
                    return None;
                }
                self.animations.replica.scenes.insert(key.clone(), id);
                Some(id)
            }
        }
    }

    fn forget_followed_gone(&mut self) {
        let gone: Vec<((InstanceId, u8), GraphId)> = self
            .animations
            .replica
            .followed
            .iter()
            .filter(|((target, _), (_, id))| {
                self.node(*target).is_none() || self.animations.graph(*id).is_none()
            })
            .map(|(key, (_, id))| (*key, *id))
            .collect();
        for (key, id) in gone {
            self.animations.replica.followed.remove(&key);
            self.destroy_graph(id);
        }
    }
}

fn full_update(
    target: InstanceId,
    slot: u8,
    source: GraphSource,
    runtime: &GraphRuntime,
) -> GraphUpdate {
    GraphUpdate {
        target,
        slot,
        source: Some(source),
        params: runtime
            .parameters()
            .enumerate()
            .filter(|(_, (_, kind, _))| *kind != ParameterKind::Trigger)
            .map(|(index, (_, _, value))| (index as u16, value))
            .collect(),
        layers: (0..runtime.layer_count())
            .map(|layer| LayerChange {
                layer: layer as u16,
                state: runtime.state_at(layer).map(|state| state as u16),
                progress: runtime.progress(layer).unwrap_or(0.0),
            })
            .collect(),
        ended: false,
    }
}
