use std::collections::{HashMap, HashSet};

use asterune_game_core::instance::{InstanceId, WorldRecord};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Streaming {
    pub enabled: bool,
    pub min_radius_sq: f32,
    pub target_radius_sq: f32,
}

impl Streaming {
    pub(crate) fn of(record: &WorldRecord) -> Self {
        let min = record.streaming_min_radius.max(0.0);
        let target = record.streaming_target_radius.max(min);
        Self {
            enabled: record.streaming_enabled,
            min_radius_sq: min * min,
            target_radius_sq: target * target,
        }
    }
}

pub(crate) struct Interest {
    pub origins: HashMap<i64, Vec<(Vec3, f32)>>,
    pub always: HashSet<InstanceId>,
    pub audiences: HashMap<u64, std::collections::BTreeSet<i64>>,
}

impl Interest {
    pub(crate) fn of(
        world: &asterune_game_core::World,
        streaming: Streaming,
        players: impl Iterator<Item = i64>,
        parts: impl Iterator<Item = u64>,
    ) -> Self {
        let default_sq = if streaming.enabled {
            streaming.target_radius_sq.max(streaming.min_radius_sq)
        } else {
            f32::INFINITY
        };
        let mut origins = HashMap::new();
        for player in players {
            let list: Vec<(Vec3, f32)> = world
                .interest_origins(player)
                .into_iter()
                .map(|(at, radius)| (at, radius.map_or(default_sq, |radius| radius * radius)))
                .collect();
            if !list.is_empty() {
                origins.insert(player, list);
            }
        }
        let audiences = if world.replication_rules().audiences.is_empty() {
            HashMap::new()
        } else {
            parts
                .filter_map(|id| Some((id, world.replication_audience(id)?.clone())))
                .collect()
        };
        Self {
            origins,
            always: world.always_relevant().clone(),
            audiences,
        }
    }

    fn sees(&self, player: i64, at: Vec3) -> bool {
        match self.origins.get(&player) {
            None => true,
            Some(origins) => origins
                .iter()
                .any(|(origin, radius_sq)| origin.distance_squared(at) <= *radius_sq),
        }
    }

    pub(crate) fn admits(&self, player: i64, id: u64) -> bool {
        self.audiences
            .get(&id)
            .is_none_or(|players| players.contains(&player))
    }

    pub(crate) fn part_reaches(&self, player: i64, id: u64, at: Vec3) -> bool {
        if !self.admits(player, id) {
            return false;
        }
        if self.always.contains(&id) {
            return true;
        }
        self.sees(player, at)
    }
}
