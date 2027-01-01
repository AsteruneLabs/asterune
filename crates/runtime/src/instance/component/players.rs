use serde::{Deserialize, Serialize};

use crate::instance::InstanceId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayersServiceComponent {
    pub max_players: u32,
}

impl Default for PlayersServiceComponent {
    fn default() -> Self {
        Self { max_players: 50 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerComponent {
    pub display_name: String,
    pub locale_id: String,
    pub gameplay_paused: bool,
    pub controlled: Option<InstanceId>,
    pub viewed: Option<InstanceId>,
    pub focus: Option<InstanceId>,
}

impl PlayerComponent {
    pub fn new(username: &str) -> Self {
        Self {
            display_name: username.to_owned(),
            locale_id: "en-us".to_owned(),
            gameplay_paused: false,
            controlled: None,
            viewed: None,
            focus: None,
        }
    }
}
