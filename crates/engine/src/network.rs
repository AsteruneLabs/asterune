use std::collections::HashMap;
use std::sync::Mutex;

use anyhow::Result;
use asterune_game_protocol::{
    ClientMessage, ConnectAccept, RemoteQos, ServerMessage, decode, encode, pieces,
};
#[cfg(feature = "net-udp")]
use asterune_game_protocol::{
    ConnectRequest, HANDSHAKE_PUBLIC_KEY_BYTES, PROTOCOL_VERSION, ProtocolCapabilities,
};
use asterune_net::{ClientEvent, ClientTransport, Delivery, Lane, TransportKind};

const TAG_OWNED_PHYSICS: u32 = 2;

pub enum NetEvent {
    Connected { player_id: i64 },
    Message(ServerMessage),
    Disconnected { reason: String },
}

#[cfg(feature = "net")]
pub struct NetworkClient {
    transport: Box<dyn ClientTransport>,
    remote_qos: Mutex<HashMap<u64, RemoteQos>>,
    pieces: Mutex<pieces::Pieces>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NetworkStats {
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub invalid_integrity_drops: u64,
    pub packet_loss_percent: f32,
    pub retransmission_percent: f32,
    pub rtt_ms: f32,
    pub rtt_variance_ms: f32,
}

#[cfg(feature = "net-udp")]
pub(crate) use asterune_net_udp::Timing;

#[cfg(not(feature = "net-udp"))]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Timing;

#[cfg(not(feature = "net-udp"))]
impl Timing {
    pub(crate) fn sane(
        _timeout: asterune_platform::time::Duration,
        _keepalive: asterune_platform::time::Duration,
    ) -> Self {
        Self
    }
}

#[cfg(not(feature = "net"))]
pub enum NetworkClient {}

#[cfg(not(feature = "net"))]
impl NetworkClient {
    pub fn connect(
        server_addr: &str,
        _join: crate::JoinToken,
        _join_payload: asterune_game_protocol::RemoteValue,
        _timing: Timing,
    ) -> Result<Self> {
        anyhow::bail!(
            "cannot join {server_addr}: networking is not in this build (add the net and net-udp modules)"
        )
    }

    pub fn send(&self, _: ClientMessage) {
        match *self {}
    }

    pub fn send_batch(&self, _: ClientMessage, _: u32) {
        match *self {}
    }

    pub fn try_recv(&self) -> Option<NetEvent> {
        match *self {}
    }

    pub fn stats(&self) -> NetworkStats {
        match *self {}
    }

    pub fn transport_kind(&self) -> TransportKind {
        match *self {}
    }

    pub fn close(&self) {
        match *self {}
    }
}

#[cfg(feature = "net")]
impl NetworkClient {
    #[cfg(not(feature = "net-udp"))]
    pub fn connect(
        server_addr: &str,
        _join: crate::JoinToken,
        _join_payload: asterune_game_protocol::RemoteValue,
        _timing: Timing,
    ) -> Result<Self> {
        anyhow::bail!(
            "cannot join {server_addr}: networking is not in this build (add the net-udp module)"
        )
    }

    #[cfg(feature = "net-udp")]
    pub fn connect(
        server_addr: &str,
        join: crate::JoinToken,
        join_payload: asterune_game_protocol::RemoteValue,
        timing: Timing,
    ) -> Result<Self> {
        let local_blobs = asterune_env::PROJECT_DIR
            .os()
            .map(|dir| std::path::PathBuf::from(dir).to_string_lossy().into_owned());
        if local_blobs.is_none() {
            asterune_game_core::blobs::set_project_dir(Some(blob_cache_root()));
        }
        let request = ConnectRequest {
            protocol_version: PROTOCOL_VERSION,
            capabilities: ProtocolCapabilities::CURRENT,
            join_token: join.token.clone(),
            join_payload,
            client_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
            binding_session: None,
            binding_proof: None,
            local_blobs: local_blobs.clone(),
            blob_cache: local_blobs.is_none(),
        };
        Ok(Self::over(Box::new(asterune_net_udp::Client::connect(
            asterune_net_udp::Connect {
                endpoint: server_addr.to_owned(),
                request,
                binding: join
                    .binding
                    .as_ref()
                    .map(|value| asterune_net_udp::Binding {
                        session_id: value.session_id.clone(),
                        mac_key: value.mac_key,
                    }),
                timing,
            },
        )?)))
    }

    #[cfg_attr(not(any(feature = "net-udp", test)), allow(dead_code))]
    pub fn over(transport: Box<dyn ClientTransport>) -> Self {
        Self {
            transport,
            remote_qos: Mutex::new(HashMap::new()),
            pieces: Mutex::new(pieces::Pieces::default()),
        }
    }

    pub fn send(&self, message: ClientMessage) {
        self.send_batch(message, 0);
    }

    pub fn send_batch(&self, message: ClientMessage, slot: u32) {
        let delivery = self.delivery_for(&message);
        let Ok(payload) = encode(&message) else {
            return;
        };
        let tag = match &message {
            ClientMessage::OwnedPhysics { .. } => Some(TAG_OWNED_PHYSICS.saturating_add(slot)),
            _ => None,
        };
        let _ = match tag {
            Some(tag) => self.transport.send_latest(tag, &payload, delivery),
            None => self.transport.send(&payload, delivery),
        };
    }

    fn delivery_for(&self, message: &ClientMessage) -> Delivery {
        match message {
            // A round goes in several batches that each stand alone; the
            // server orders them by their own `sequence`, so one batch must
            // not supersede another on the lane.
            ClientMessage::OwnedPhysics { .. } => Delivery::Unreliable(Lane::GAMEPLAY),
            ClientMessage::Inputs { .. } => Delivery::Unreliable(Lane::GAMEPLAY),
            ClientMessage::Animation(_) => Delivery::ReliableOrdered(Lane::STATE),
            ClientMessage::BlobRequest { .. } => Delivery::ReliableOrdered(Lane::CONTROL),
            ClientMessage::Ping(_) => Delivery::ReliableOrdered(Lane::CONTROL),
            ClientMessage::RemoteEvent(invocation) => self
                .remote_qos
                .lock()
                .ok()
                .and_then(|qos| qos.get(&invocation.instance_id).copied())
                .unwrap_or_default()
                .delivery(),
            ClientMessage::RemoteFunction(invocation) => self
                .remote_qos
                .lock()
                .ok()
                .and_then(|qos| qos.get(&invocation.instance_id).copied())
                .unwrap_or_default()
                .for_function(),
            _ => Delivery::ReliableOrdered(Lane::GAMEPLAY),
        }
    }

    pub fn try_recv(&self) -> Option<NetEvent> {
        loop {
            return Some(match self.transport.poll()? {
                ClientEvent::Connected { accept } => match decode::<ConnectAccept>(&accept) {
                    Ok(accept) => NetEvent::Connected {
                        player_id: accept.player_id,
                    },
                    Err(_) => NetEvent::Disconnected {
                        reason: "the game server sent an accept this client cannot read".into(),
                    },
                },
                ClientEvent::Disconnected { reason } => NetEvent::Disconnected { reason },
                ClientEvent::Payload(bytes) => match decode::<ServerMessage>(&bytes) {
                    Ok(ServerMessage::Piece {
                        lane,
                        index,
                        count,
                        bytes,
                    }) => match self.accept_piece(lane, index, count, bytes) {
                        Ok(Some(message)) => {
                            self.learn_remote_qos(&message);
                            NetEvent::Message(message)
                        }
                        Ok(None) => continue,
                        Err(reason) => {
                            self.transport.close();
                            NetEvent::Disconnected { reason }
                        }
                    },
                    Ok(message) => {
                        self.learn_remote_qos(&message);
                        NetEvent::Message(message)
                    }
                    Err(_) => continue,
                },
            });
        }
    }

    fn accept_piece(
        &self,
        lane: u8,
        index: u32,
        count: u32,
        bytes: Vec<u8>,
    ) -> Result<Option<ServerMessage>, String> {
        let mut pieces = self
            .pieces
            .lock()
            .map_err(|_| "the network client failed".to_owned())?;
        let Some(whole) = pieces
            .accept(lane, index, count, bytes)
            .map_err(|reason| format!("the game server's message was unreadable: {reason}"))?
        else {
            return Ok(None);
        };
        match decode::<ServerMessage>(&whole) {
            Ok(ServerMessage::Piece { .. }) | Err(_) => {
                Err("the game server sent a message this client cannot read".to_owned())
            }
            Ok(message) => Ok(Some(message)),
        }
    }

    fn learn_remote_qos(&self, message: &ServerMessage) {
        let endpoints = match message {
            ServerMessage::JoinData { remotes, .. } => remotes.as_slice(),
            ServerMessage::JoinDataPage { remotes, .. } => remotes.as_slice(),
            ServerMessage::NewRemote(remote) => std::slice::from_ref(remote),
            ServerMessage::DeleteInstances(ids) => {
                if let Ok(mut qos) = self.remote_qos.lock() {
                    for id in ids {
                        qos.remove(id);
                    }
                }
                return;
            }
            _ => return,
        };
        if endpoints.is_empty() {
            return;
        }
        if let Ok(mut qos) = self.remote_qos.lock() {
            for endpoint in endpoints {
                qos.insert(endpoint.id, endpoint.qos);
            }
        }
    }

    pub fn stats(&self) -> NetworkStats {
        let link = self.transport.stats();
        NetworkStats {
            bytes_sent: link.bytes_sent,
            bytes_received: link.bytes_received,
            invalid_integrity_drops: link.rejected,
            packet_loss_percent: link.packet_loss_percent,
            retransmission_percent: link.retransmission_percent,
            rtt_ms: link.rtt.map_or(0.0, |rtt| rtt.as_secs_f32() * 1000.0),
            rtt_variance_ms: link.rtt_variance.as_secs_f32() * 1000.0,
        }
    }

    pub fn transport_kind(&self) -> TransportKind {
        self.transport.kind()
    }

    pub fn close(&self) {
        self.transport.close();
    }
}

#[cfg(all(test, feature = "net"))]
mod tests {
    use asterune_net::{ServerEvent, ServerTransport};

    use super::*;

    #[test]
    fn dynamic_remote_tracks_delivery_changes() {
        use asterune_game_protocol::{RemoteEndpointSnapshot, RemoteInvocation, SharedString};
        let transport = asterune_net_loopback::LoopbackServer::new();
        let client = transport.listener().connect(Vec::new(), Vec::new());
        let network = NetworkClient::over(Box::new(client));
        let mut endpoint = RemoteEndpointSnapshot {
            id: 42,
            name: SharedString {
                id: 0,
                value: Some("Aim".into()),
            },
            parent: None,
            ancestors: vec![],
            class: 0,
            qos: RemoteQos {
                mode: 2,
                lane: 6,
                ..Default::default()
            },
        };
        let event = ClientMessage::RemoteEvent(RemoteInvocation::event(42, 1, &[]).unwrap());
        network.learn_remote_qos(&ServerMessage::NewRemote(endpoint.clone()));
        assert_eq!(
            network.delivery_for(&event),
            Delivery::Unreliable(Lane::new(6).unwrap())
        );
        endpoint.qos.mode = 1;
        network.learn_remote_qos(&ServerMessage::NewRemote(endpoint));
        assert_eq!(
            network.delivery_for(&event),
            Delivery::UnreliableSequenced(Lane::new(6).unwrap())
        );
        network.learn_remote_qos(&ServerMessage::DeleteInstances(vec![42]));
        assert_eq!(
            network.delivery_for(&event),
            Delivery::ReliableOrdered(Lane::GAMEPLAY)
        );
    }

    #[test]
    fn physics_round_sends_all_batches() {
        let mut transport = asterune_net_loopback::LoopbackServer::new();
        let client = transport.listener().connect(Vec::new(), Vec::new());
        let network = NetworkClient::over(Box::new(client));
        for (slot, sequence) in [10, 11, 12].into_iter().enumerate() {
            network.send_batch(
                ClientMessage::OwnedPhysics {
                    delivery: 0,
                    sequence,
                    bodies: Vec::new(),
                },
                slot as u32,
            );
        }
        let _ = network.try_recv();
        let _ = network.try_recv();
        let mut sequences = Vec::new();
        while let Some(event) = transport.poll() {
            if let ServerEvent::Payload { bytes, .. } = event
                && let Ok(ClientMessage::OwnedPhysics { sequence, .. }) = decode(&bytes)
            {
                sequences.push(sequence);
            }
        }
        sequences.sort_unstable();
        assert_eq!(sequences, [10, 11, 12]);
    }
}

#[cfg(feature = "net-udp")]
fn blob_cache_root() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from))
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                let home = std::path::PathBuf::from(home);
                if cfg!(target_os = "macos") {
                    home.join("Library/Caches")
                } else {
                    home.join(".cache")
                }
            })
        })
        .unwrap_or_else(asterune_platform::fs::temp_dir);
    let root = base.join("asterune").join("remote");
    let _ = asterune_platform::fs::create_dir_all(root.join(".asterune"));
    root
}
