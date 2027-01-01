use std::collections::{BTreeSet, HashMap};

use glam::Vec3;

use crate::instance::InstanceId;
use crate::world::model::World;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InterestAnchor {
    Position(Vec3),
    Instance(InstanceId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InterestVolume {
    pub id: u32,
    pub anchor: InterestAnchor,
    pub radius: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ReplicationRules {
    pub audiences: HashMap<InstanceId, BTreeSet<i64>>,
    pub volumes: HashMap<i64, Vec<InterestVolume>>,
    pub radius: HashMap<i64, f32>,
    next_volume: u32,
    revision: u64,
}

impl ReplicationRules {
    pub fn is_empty(&self) -> bool {
        self.audiences.is_empty() && self.volumes.is_empty() && self.radius.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
}

impl World {
    pub fn replication_rules(&self) -> &ReplicationRules {
        &self.replication_rules
    }

    pub fn set_replication_audience(&mut self, id: InstanceId, players: Option<BTreeSet<i64>>) {
        let rules = &mut self.replication_rules;
        match players {
            Some(players) => {
                rules.audiences.insert(id, players);
            }
            None => {
                rules.audiences.remove(&id);
            }
        }
        rules.revision += 1;
    }

    pub fn replication_audience(&self, id: InstanceId) -> Option<&BTreeSet<i64>> {
        let rules = &self.replication_rules;
        if rules.audiences.is_empty() {
            return None;
        }
        let instances = self.instances();
        let mut at = Some(id);
        while let Some(current) = at {
            if let Some(players) = rules.audiences.get(&current) {
                return Some(players);
            }
            at = instances.get(current).and_then(|node| node.parent);
        }
        None
    }

    pub fn audience_admits(&self, id: InstanceId, player: i64) -> bool {
        self.replication_audience(id)
            .is_none_or(|players| players.contains(&player))
    }

    pub(crate) fn interest_changed(&mut self) {
        self.replication_rules.revision += 1;
    }

    pub fn add_interest_volume(&mut self, player: i64, anchor: InterestAnchor, radius: f32) -> u32 {
        let rules = &mut self.replication_rules;
        rules.next_volume += 1;
        let id = rules.next_volume;
        rules
            .volumes
            .entry(player)
            .or_default()
            .push(InterestVolume {
                id,
                anchor,
                radius: radius.max(0.0),
            });
        rules.revision += 1;
        id
    }

    pub fn remove_interest_volume(&mut self, id: u32) -> bool {
        let rules = &mut self.replication_rules;
        let mut found = false;
        for volumes in rules.volumes.values_mut() {
            let before = volumes.len();
            volumes.retain(|volume| volume.id != id);
            found |= volumes.len() != before;
        }
        rules.volumes.retain(|_, volumes| !volumes.is_empty());
        rules.revision += 1;
        found
    }

    pub fn set_streaming_radius(&mut self, player: i64, radius: Option<f32>) {
        match radius {
            Some(radius) => {
                self.replication_rules
                    .radius
                    .insert(player, radius.max(0.0));
            }
            None => {
                self.replication_rules.radius.remove(&player);
            }
        }
        self.replication_rules.revision += 1;
    }

    pub fn anchor_position(&self, anchor: InterestAnchor) -> Option<Vec3> {
        match anchor {
            InterestAnchor::Position(position) => Some(position),
            InterestAnchor::Instance(id) => self.instance_position(id),
        }
    }

    pub fn instance_position(&self, id: InstanceId) -> Option<Vec3> {
        if let Some(position) = self.object_position(id) {
            return Some(position);
        }
        self.node(id)?;
        if let Some((player, _)) = self
            .data_model
            .player_instances()
            .find(|(_, instance)| *instance == id)
        {
            return self.focus_position(player);
        }
        self.instances()
            .descendants(id)
            .into_iter()
            .find_map(|below| self.world_pose(below))
            .map(|pose| pose.position)
    }

    pub fn focus_position(&self, player: i64) -> Option<Vec3> {
        self.focus_of(player)
            .and_then(|id| self.anchor_position(InterestAnchor::Instance(id)))
    }

    pub fn interest_origins(&self, player: i64) -> Vec<(Vec3, Option<f32>)> {
        let rules = &self.replication_rules;
        let own = rules.radius.get(&player).copied();
        let mut origins = Vec::new();
        if let Some(view) = self.focus_position(player) {
            origins.push((view, own));
        }
        for volume in rules.volumes.get(&player).into_iter().flatten() {
            if let Some(at) = self.anchor_position(volume.anchor) {
                origins.push((at, Some(volume.radius)));
            }
        }
        origins
    }
}
