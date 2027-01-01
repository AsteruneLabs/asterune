use serde::{Deserialize, Serialize};

use crate::{InstanceId, PlayerId};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlayerSnapshot {
    pub id: PlayerId,
    pub username: String,
    #[serde(default)]
    pub controlled: Option<InstanceId>,
    #[serde(default)]
    pub viewed: Option<InstanceId>,
}

pub fn player_state_unchanged(a: &PlayerSnapshot, b: &PlayerSnapshot) -> bool {
    a == b
}
