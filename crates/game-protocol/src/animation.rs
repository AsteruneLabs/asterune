use serde::{Deserialize, Serialize};

use crate::InstanceId;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GraphSource {
    Instance(InstanceId),
    Scene(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct LayerChange {
    pub layer: u16,
    pub state: Option<u16>,
    pub progress: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GraphUpdate {
    pub target: InstanceId,
    pub slot: u8,
    pub source: Option<GraphSource>,
    pub params: Vec<(u16, f32)>,
    pub layers: Vec<LayerChange>,
    pub ended: bool,
}

impl GraphUpdate {
    pub fn ended(target: InstanceId, slot: u8) -> Self {
        Self {
            target,
            slot,
            source: None,
            params: Vec::new(),
            layers: Vec::new(),
            ended: true,
        }
    }

    pub fn merge(&mut self, later: GraphUpdate) {
        if later.ended || self.ended || later.source.is_some() {
            *self = later;
            return;
        }
        for (index, value) in later.params {
            match self.params.iter_mut().find(|(held, _)| *held == index) {
                Some(held) => held.1 = value,
                None => self.params.push((index, value)),
            }
        }
        for change in later.layers {
            match self
                .layers
                .iter_mut()
                .find(|held| held.layer == change.layer)
            {
                Some(held) => *held = change,
                None => self.layers.push(change),
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct GraphRelay {
    graphs: std::collections::BTreeMap<(InstanceId, u8), GraphUpdate>,
}

impl GraphRelay {
    pub fn hold(&mut self, update: &GraphUpdate) {
        let key = (update.target, update.slot);
        if update.ended {
            self.graphs.remove(&key);
            return;
        }
        match self.graphs.get_mut(&key) {
            Some(held) => held.merge(update.clone()),
            None => {
                self.graphs.insert(key, update.clone());
            }
        }
    }

    pub fn snapshot(&self) -> impl Iterator<Item = &GraphUpdate> {
        self.graphs.values()
    }

    pub fn retain(&mut self, mut keep: impl FnMut(InstanceId) -> bool) -> Vec<GraphUpdate> {
        let mut ended = Vec::new();
        self.graphs.retain(|&(target, slot), _| {
            let kept = keep(target);
            if !kept {
                ended.push(GraphUpdate::ended(target, slot));
            }
            kept
        });
        ended
    }

    pub fn len(&self) -> usize {
        self.graphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.graphs.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(source: bool, params: &[(u16, f32)], layers: &[(u16, u16)]) -> GraphUpdate {
        GraphUpdate {
            target: 7,
            slot: 0,
            source: source.then(|| GraphSource::Scene("@asterune/character:Animations".into())),
            params: params.to_vec(),
            layers: layers
                .iter()
                .map(|(layer, state)| LayerChange {
                    layer: *layer,
                    state: Some(*state),
                    progress: 0.0,
                })
                .collect(),
            ended: false,
        }
    }

    #[test]
    fn relay_accumulates_graph_updates_until_end() {
        let mut relay = GraphRelay::default();
        relay.hold(&update(true, &[(0, 0.0), (1, 0.0)], &[(0, 0), (1, 0)]));
        relay.hold(&update(false, &[(0, 4.0)], &[(0, 1)]));
        let held: Vec<&GraphUpdate> = relay.snapshot().collect();
        assert_eq!(held.len(), 1);
        assert!(
            held[0].source.is_some(),
            "it keeps the graph its first update named"
        );
        assert_eq!(held[0].params, vec![(0, 4.0), (1, 0.0)]);
        let states: Vec<_> = held[0]
            .layers
            .iter()
            .map(|layer| layer.state.unwrap())
            .collect();
        assert_eq!(states, [1, 0]);
        relay.hold(&update(true, &[(0, 2.0)], &[]));
        assert_eq!(relay.snapshot().next().unwrap().params, vec![(0, 2.0)]);
        relay.hold(&GraphUpdate::ended(7, 0));
        assert!(relay.is_empty());
    }

    #[test]
    fn parameter_change_is_small_on_wire() {
        let one = crate::encode(&crate::ServerMessage::Animation {
            delivery: 0,
            graphs: vec![update(false, &[(0, 1.0)], &[])],
        })
        .unwrap();
        assert!(one.len() <= 56, "{} bytes", one.len());
        let walking = update(false, &[(0, 4.0)], &[(0, 1)]);
        let each = crate::encoded_size(&walking);
        assert!(each <= 48, "each further graph in a message: {each} bytes");
    }
}
