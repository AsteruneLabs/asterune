use std::sync::mpsc;
use std::time::{Duration, Instant};

use asterune_net::Wake;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerInfo {
    pub player_id: i64,
    pub username: String,
    pub address: Option<String>,
    pub ip: Option<std::net::IpAddr>,
    pub connection_id: u64,
    pub connected_seconds: f64,
    pub ping_ms: Option<f32>,
    pub packet_loss_percent: f32,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub controlled: Option<u64>,
    pub position: Option<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub game_name: String,
    pub server_id: String,
    pub place_key: String,
    pub players: usize,
    pub max_players: usize,
    pub joinable: bool,
    pub game_joinable: bool,
    pub uptime_seconds: f64,
    pub tick: u64,
    pub tick_rate: u16,
    pub replication_rate: u16,
    pub simulation: crate::SimulationSettings,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ControlError {
    NoSuchPlayer(i64),
    UnknownCommand(String),
    Refused(String),
    Stopped,
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchPlayer(id) => write!(formatter, "no player {id} is in this server"),
            Self::UnknownCommand(name) => write!(formatter, "unknown command {name}"),
            Self::Refused(reason) => formatter.write_str(reason),
            Self::Stopped => formatter.write_str("the server stopped"),
        }
    }
}

impl std::error::Error for ControlError {}

pub(crate) type Responder<T> = tokio::sync::oneshot::Sender<Result<T, ControlError>>;

pub struct Reply<T>(tokio::sync::oneshot::Receiver<Result<T, ControlError>>);

impl<T> Reply<T> {
    fn pair() -> (Responder<T>, Self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        (tx, Self(rx))
    }

    pub fn try_take(&mut self) -> Option<Result<T, ControlError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty) => None,
            Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {
                Some(Err(ControlError::Stopped))
            }
        }
    }

    pub async fn wait(self) -> Result<T, ControlError> {
        self.0.await.unwrap_or(Err(ControlError::Stopped))
    }

    pub fn wait_blocking(mut self, patience: Duration) -> Result<T, ControlError> {
        let deadline = Instant::now() + patience;
        loop {
            if let Some(result) = self.try_take() {
                return result;
            }
            if Instant::now() >= deadline {
                return Err(ControlError::Refused(format!(
                    "no answer within {patience:?}"
                )));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

pub(crate) enum ControlRequest {
    Players(Responder<Vec<PlayerInfo>>),
    Info(Responder<ServerInfo>),
    PluginCommand {
        name: String,
        args: serde_json::Value,
        reply: Responder<serde_json::Value>,
    },
    Kick {
        player_id: i64,
        reason: String,
        reply: Responder<()>,
    },
    Message {
        to: Option<i64>,
        text: String,
        reply: Responder<()>,
    },
    Teleport {
        player_id: i64,
        position: [f32; 3],
        reply: Responder<()>,
    },
    SetJoinable {
        joinable: bool,
        reply: Responder<()>,
    },
    SetMaxPlayers {
        max_players: usize,
        reply: Responder<()>,
    },
    SetSimulationSettings {
        settings: crate::SimulationSettings,
        reply: Responder<()>,
    },
    Stop(Responder<()>),
}

#[derive(Clone)]
pub struct ServerControl {
    requests: mpsc::Sender<ControlRequest>,
    wake: Wake,
}

impl ServerControl {
    pub(crate) fn new(wake: Wake) -> (Self, mpsc::Receiver<ControlRequest>) {
        let (requests, receiver) = mpsc::channel();
        (Self { requests, wake }, receiver)
    }

    fn ask<T>(&self, request: impl FnOnce(Responder<T>) -> ControlRequest) -> Reply<T> {
        let (responder, reply) = Reply::pair();
        let _ = self.requests.send(request(responder));
        self.wake.notify();
        reply
    }

    pub fn players(&self) -> Reply<Vec<PlayerInfo>> {
        self.ask(ControlRequest::Players)
    }

    pub fn info(&self) -> Reply<ServerInfo> {
        self.ask(ControlRequest::Info)
    }

    pub fn command(
        &self,
        name: impl Into<String>,
        args: serde_json::Value,
    ) -> Reply<serde_json::Value> {
        self.ask(|reply| ControlRequest::PluginCommand {
            name: name.into(),
            args,
            reply,
        })
    }

    pub fn kick(&self, player_id: i64, reason: impl Into<String>) -> Reply<()> {
        let reason = reason.into();
        self.ask(|reply| ControlRequest::Kick {
            player_id,
            reason,
            reply,
        })
    }

    pub fn message(&self, to: Option<i64>, text: impl Into<String>) -> Reply<()> {
        let text = text.into();
        self.ask(|reply| ControlRequest::Message { to, text, reply })
    }

    pub fn teleport(&self, player_id: i64, position: [f32; 3]) -> Reply<()> {
        self.ask(|reply| ControlRequest::Teleport {
            player_id,
            position,
            reply,
        })
    }

    pub fn set_joinable(&self, joinable: bool) -> Reply<()> {
        self.ask(|reply| ControlRequest::SetJoinable { joinable, reply })
    }

    pub fn set_max_players(&self, max_players: usize) -> Reply<()> {
        self.ask(|reply| ControlRequest::SetMaxPlayers { max_players, reply })
    }

    pub fn set_simulation_settings(&self, settings: crate::SimulationSettings) -> Reply<()> {
        self.ask(|reply| ControlRequest::SetSimulationSettings { settings, reply })
    }

    pub fn stop(&self) -> Reply<()> {
        self.ask(ControlRequest::Stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_reports_stopped_server() {
        let (control, requests) = ServerControl::new(Wake::new());
        drop(requests);
        let mut reply = control.players();
        assert_eq!(reply.try_take(), Some(Err(ControlError::Stopped)));
    }
}
