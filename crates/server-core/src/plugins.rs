use std::time::{Duration, Instant};

use crate::control::ServerControl;
use crate::session::Refusal;

pub const PLUGIN_TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub struct PlayerEntry {
    pub player_id: i64,
    pub username: String,
    pub address: Option<String>,
    pub ip: Option<std::net::IpAddr>,
    pub connection_id: u64,
    pub joined_at: Instant,
}

#[derive(Clone, Debug)]
pub struct JoinAttempt {
    pub player_id: i64,
    pub username: String,
    pub address: Option<String>,
    pub ip: Option<std::net::IpAddr>,
    pub join_payload: crate::RemoteValue,
}

pub trait ServerPlugin: Send + 'static {
    fn name(&self) -> &str {
        std::any::type_name::<Self>()
    }

    fn started(&mut self, server: &mut PluginContext<'_>) {
        let _ = server;
    }

    fn admit(
        &mut self,
        attempt: &JoinAttempt,
        server: &mut PluginContext<'_>,
    ) -> Result<(), Refusal> {
        let _ = (attempt, server);
        Ok(())
    }

    fn joined(&mut self, player: &PlayerEntry, server: &mut PluginContext<'_>) {
        let _ = (player, server);
    }

    fn left(&mut self, player: &PlayerEntry, reason: &str, server: &mut PluginContext<'_>) {
        let _ = (player, reason, server);
    }

    fn admin_command(
        &mut self,
        name: &str,
        args: &serde_json::Value,
        server: &mut PluginContext<'_>,
    ) -> Option<Result<serde_json::Value, String>> {
        let _ = (name, args, server);
        None
    }

    fn tick(&mut self, server: &mut PluginContext<'_>) {
        let _ = server;
    }

    fn stopping(&mut self, server: &mut PluginContext<'_>) {
        let _ = server;
    }
}

pub(crate) enum PluginAction {
    Kick { player_id: i64, reason: String },
    Message { to: Option<i64>, text: String },
    SetJoinable(bool),
}

pub struct PluginContext<'a> {
    pub(crate) sessions:
        &'a std::collections::HashMap<asterune_net::PeerId, crate::session::Session>,
    pub(crate) actions: &'a mut Vec<PluginAction>,
    pub(crate) control: &'a ServerControl,
    pub(crate) now: Instant,
    pub(crate) max_players: usize,
    pub(crate) joinable: bool,
}

impl<'a> PluginContext<'a> {
    pub fn players(&self) -> impl Iterator<Item = &'a PlayerEntry> + 'a {
        self.sessions.values().map(|session| &session.entry)
    }

    pub fn player(&self, player_id: i64) -> Option<&'a PlayerEntry> {
        self.players().find(|player| player.player_id == player_id)
    }

    pub fn player_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn max_players(&self) -> usize {
        self.max_players
    }

    pub fn is_joinable(&self) -> bool {
        self.joinable
    }

    pub fn now(&self) -> Instant {
        self.now
    }

    pub fn kick(&mut self, player_id: i64, reason: impl Into<String>) {
        self.actions.push(PluginAction::Kick {
            player_id,
            reason: reason.into(),
        });
    }

    pub fn message(&mut self, to: Option<i64>, text: impl Into<String>) {
        self.actions.push(PluginAction::Message {
            to,
            text: text.into(),
        });
    }

    pub fn set_joinable(&mut self, joinable: bool) {
        self.actions.push(PluginAction::SetJoinable(joinable));
    }

    pub fn control(&self) -> &ServerControl {
        self.control
    }
}
