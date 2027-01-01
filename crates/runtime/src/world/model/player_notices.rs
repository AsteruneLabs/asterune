use crate::instance::InstanceId;
use crate::world::{EventLog, World};

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerNoticeKind {
    ControlChanged {
        object: Option<InstanceId>,
    },
    ViewChanged {
        object: Option<InstanceId>,
    },
    EmoteRequested {
        emote: String,
    },
    Idled {
        seconds: f64,
    },
    Teleport {
        state: crate::world_api::TeleportState,
        place_id: i64,
        spawn: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerNotice {
    pub player_id: i64,
    pub kind: PlayerNoticeKind,
}

impl World {
    pub fn note_player(&mut self, player_id: i64, kind: PlayerNoticeKind) {
        self.player_notices.push(PlayerNotice { player_id, kind });
    }

    pub fn player_notices(&self) -> &EventLog<PlayerNotice> {
        &self.player_notices
    }
}
