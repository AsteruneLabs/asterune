use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::Result;
use asterune_game_core::session::{NetworkConnectionStats, NetworkMode, NetworkRuntimeStats};
use asterune_game_protocol::{
    ClientMessage, ConnectAccept, ConnectRequest, HANDSHAKE_PUBLIC_KEY_BYTES, ProtocolCapabilities,
    RemoteValue, SERVER_TICK_RATE, ServerMessage, decode, encode, pieces,
};
use asterune_net::{Delivery, PeerId, ServerEvent, ServerTransport, Wake};

use crate::control::{ControlError, ControlRequest, ServerControl, ServerInfo};
use crate::metrics::ServerMetrics;
use crate::plugins::{
    JoinAttempt, PLUGIN_TICK, PlayerEntry, PluginAction, PluginContext, ServerPlugin,
};
use crate::runtime::{
    ClientRateLimiter, Command, JoinRequest, Outbound, OutboundTx, RateCategory, RateLimits,
    RuntimeControl, RuntimeHandle, RuntimeTuning, message_rate_category,
};
use crate::{MAX_PLAYERS, ServerOptions, runtime};

const NETWORK_STATS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct JoinedPlayer {
    pub player_id: i64,
    pub username: String,
    #[serde(default)]
    pub join_payload: RemoteValue,
    #[serde(default)]
    pub local_blobs: Option<String>,
    #[serde(default)]
    pub blob_cache: bool,
}

impl JoinedPlayer {
    pub fn open(name: &str, join_payload: RemoteValue) -> Self {
        let username = {
            let trimmed: String = name
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(32)
                .collect();
            if trimmed.is_empty() {
                "Player".to_owned()
            } else {
                trimmed
            }
        };
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in username.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self {
            player_id: (hash % 1_000_000_000) as i64 + 1,
            username,
            join_payload,
            local_blobs: None,
            blob_cache: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub message: String,
}

impl Refusal {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub trait TokenAuthority: Send + Sync + 'static {
    fn authorize(
        &self,
        token: String,
        binding_session: Option<String>,
        from: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = Result<Admission, Refusal>> + Send>>;
}

pub struct Admission {
    pub player: JoinedPlayer,
    pub accept_key: Option<[u8; 32]>,
}

#[derive(Clone, Default)]
pub enum JoinPolicy {
    #[default]
    Open,
    Token(Arc<dyn TokenAuthority>),
}

pub fn udp_authority(policy: JoinPolicy) -> Arc<dyn asterune_net_udp::JoinAuthority> {
    Arc::new(PolicyAuthority { policy })
}

struct PolicyAuthority {
    policy: JoinPolicy,
}

impl asterune_net_udp::JoinAuthority for PolicyAuthority {
    fn authorize(
        &self,
        request: ConnectRequest,
        from: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = asterune_net_udp::Authorization> + Send>> {
        let accept = |player: JoinedPlayer, accept_key: Option<[u8; 32]>| {
            asterune_net_udp::Authorization::Accept(Box::new(asterune_net_udp::Accepted {
                accept: ConnectAccept {
                    player_id: player.player_id,
                    tick_rate: SERVER_TICK_RATE as u16,
                    capabilities: ProtocolCapabilities::CURRENT,
                    server_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
                    accept_proof: None,
                },
                accept_key,
                identity: encode(&player).unwrap_or_default(),
            }))
        };
        let local_blobs = request
            .local_blobs
            .clone()
            .filter(|_| from.ip().to_canonical().is_loopback());
        match &self.policy {
            JoinPolicy::Open => {
                let mut player =
                    JoinedPlayer::open(&request.join_token, request.join_payload.clone());
                player.local_blobs = local_blobs;
                player.blob_cache = request.blob_cache;
                let outcome = accept(player, None);
                Box::pin(async move { outcome })
            }
            JoinPolicy::Token(authority) => {
                let authority = Arc::clone(authority);
                let token = request.join_token.clone();
                let binding = request.binding_session.clone();
                let join_payload = request.join_payload.clone();
                let blob_cache = request.blob_cache;
                Box::pin(async move {
                    match authority.authorize(token, binding, from).await {
                        Ok(mut admission) => {
                            admission.player.local_blobs = local_blobs;
                            admission.player.blob_cache = blob_cache;
                            if admission.player.join_payload == RemoteValue::Nil {
                                admission.player.join_payload = join_payload;
                            }
                            accept(admission.player, admission.accept_key)
                        }
                        Err(refusal) => asterune_net_udp::Authorization::Deny {
                            code: refusal.code,
                            message: refusal.message,
                        },
                    }
                })
            }
        }
    }
}

pub(crate) struct Session {
    peer: PeerId,
    pub(crate) entry: PlayerEntry,
    join_notices: Option<Vec<Vec<u8>>>,
    limiter: ClientRateLimiter,
    refused: u64,
}

pub struct Pump {
    transport: Box<dyn ServerTransport>,
    runtime: RuntimeHandle,
    outbound: tokio::sync::mpsc::UnboundedReceiver<Outbound>,
    metrics: Arc<ServerMetrics>,
    pending: HashMap<PeerId, PlayerEntry>,
    sessions: HashMap<PeerId, Session>,
    by_session: HashMap<u64, PeerId>,
    next_session: u64,
    max_players: usize,
    verified_players: bool,
    joinable: bool,
    project_joinable: bool,
    last_network_publish: Instant,
    running: bool,
    game_name: String,
    wake: Wake,
    control: ServerControl,
    control_rx: std::sync::mpsc::Receiver<ControlRequest>,
    plugins: Vec<Box<dyn ServerPlugin>>,
    plugin_actions: Vec<PluginAction>,
    applying_actions: bool,
    last_plugin_tick: Instant,
    rate_limits: RateLimits,
    stop_requested: bool,
}

impl Pump {
    pub(crate) fn start(
        options: ServerOptions,
        mut transport: Box<dyn ServerTransport>,
        metrics: Arc<ServerMetrics>,
    ) -> Result<Self> {
        options.simulation.validate().map_err(anyhow::Error::msg)?;
        let wake = Wake::new();
        transport.set_wake(wake.clone());
        let (control, control_rx) = ServerControl::new(wake.clone());
        let (outbound_tx, outbound_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut providers = options.providers;
        if providers.http.is_none() {
            let mut http = options.http;
            http.allow_private_networks &= !options.untrusted;
            providers = providers.with_http(asterune_http::Transport::new(http));
        }
        let rate_limits = options.rate_limits.sane();
        let max_players = options.max_players.clamp(1, MAX_PLAYERS);
        let runtime = runtime::spawn(
            Arc::clone(&metrics),
            max_players,
            options.game_name.clone(),
            options.session_id.clone(),
            options.place,
            options.native,
            options.restore,
            options.rejoin_patience,
            providers,
            RuntimeTuning {
                rate_limits,
                replication_rate: options.replication_rate,
                simulation: options.simulation,
                untrusted: options.untrusted,
            },
            OutboundTx::new(outbound_tx, wake.clone()),
        )?;
        let mut pump = Self {
            transport,
            runtime,
            outbound: outbound_rx,
            metrics,
            pending: HashMap::new(),
            sessions: HashMap::new(),
            by_session: HashMap::new(),
            next_session: 1,
            max_players,
            verified_players: matches!(options.join, JoinPolicy::Token(_)),
            joinable: true,
            project_joinable: true,
            last_network_publish: Instant::now() - NETWORK_STATS_INTERVAL,
            running: true,
            game_name: options.game_name,
            wake,
            control,
            control_rx,
            plugins: options.plugins,
            plugin_actions: Vec::new(),
            applying_actions: false,
            last_plugin_tick: Instant::now(),
            rate_limits,
            stop_requested: false,
        };
        for plugin in &pump.plugins {
            tracing::info!(plugin = plugin.name(), "Server plugin loaded");
        }
        pump.run_plugins(|plugin, server| plugin.started(server));
        Ok(pump)
    }

    pub(crate) fn player_count(&self) -> usize {
        self.sessions.len()
    }

    pub(crate) fn players(&self) -> Vec<PlayerEntry> {
        let mut players: Vec<PlayerEntry> = self
            .sessions
            .values()
            .map(|session| session.entry.clone())
            .collect();
        players.sort_by_key(|player| player.player_id);
        players
    }

    pub(crate) fn set_joinable(&mut self, joinable: bool) {
        self.joinable = joinable;
    }

    pub(crate) fn is_joinable(&self) -> bool {
        self.joinable
    }

    pub(crate) fn is_project_joinable(&self) -> bool {
        self.project_joinable
    }

    pub(crate) fn control(&self) -> &ServerControl {
        &self.control
    }

    pub(crate) fn stop_requested(&self) -> bool {
        self.stop_requested
    }

    pub(crate) fn wait(&self, timeout: Duration) -> bool {
        self.wake.wait(timeout)
    }

    pub(crate) fn poll(&mut self) -> bool {
        self.handle_control_requests();
        while let Ok(instruction) = self.outbound.try_recv() {
            self.handle_outbound(instruction);
        }
        while let Some(event) = self.transport.poll() {
            self.handle_event(event);
        }
        while let Ok(instruction) = self.outbound.try_recv() {
            self.handle_outbound(instruction);
        }
        let now = Instant::now();
        if !self.plugins.is_empty() && now.duration_since(self.last_plugin_tick) >= PLUGIN_TICK {
            self.last_plugin_tick = now;
            self.run_plugins(|plugin, server| plugin.tick(server));
        }
        self.publish_network_stats();
        self.transport.flush();
        self.running
    }

    fn run_plugins(&mut self, mut call: impl FnMut(&mut dyn ServerPlugin, &mut PluginContext<'_>)) {
        if self.plugins.is_empty() {
            return;
        }
        let now = Instant::now();
        {
            let Self {
                plugins,
                sessions,
                plugin_actions,
                control,
                ..
            } = self;
            for plugin in plugins.iter_mut() {
                let mut context = PluginContext {
                    sessions,
                    actions: plugin_actions,
                    control,
                    now,
                    max_players: self.max_players,
                    joinable: self.joinable && self.project_joinable,
                };
                call(plugin.as_mut(), &mut context);
            }
        }
        if !self.applying_actions && !self.plugin_actions.is_empty() {
            self.applying_actions = true;
            self.apply_plugin_actions();
            self.applying_actions = false;
        }
    }

    fn apply_plugin_actions(&mut self) {
        for _ in 0..16 {
            let actions = std::mem::take(&mut self.plugin_actions);
            if actions.is_empty() {
                return;
            }
            for action in actions {
                match action {
                    PluginAction::Kick { player_id, reason } => {
                        if let Some(peer) = self.peer_of(player_id) {
                            self.kick_peer(peer, "kicked", &reason);
                        }
                    }
                    PluginAction::Message { to, text } => {
                        let _ = self.send_notice(to, &text);
                    }
                    PluginAction::SetJoinable(joinable) => self.joinable = joinable,
                }
            }
        }
        if !self.plugin_actions.is_empty() {
            self.plugin_actions.clear();
            tracing::warn!("Plugins kept asking for more; the rest of their requests were dropped");
        }
    }

    fn peer_of(&self, player_id: i64) -> Option<PeerId> {
        self.sessions
            .values()
            .find(|session| session.entry.player_id == player_id)
            .map(|session| session.peer)
    }

    fn at_capacity(&self) -> bool {
        if self.sessions.len() >= self.max_players {
            return true;
        }
        if self.sessions.len() + self.pending.len() < self.max_players {
            return false;
        }
        let mut waiting: std::collections::HashSet<_> =
            self.pending.values().map(|entry| entry.player_id).collect();
        for session in self.sessions.values() {
            waiting.remove(&session.entry.player_id);
        }
        self.sessions.len() + waiting.len() >= self.max_players
    }

    fn refusal(&mut self, player: &JoinedPlayer, address: Option<String>) -> Option<Refusal> {
        if !self.joinable {
            return Some(Refusal::new(
                "not_joinable",
                "This server is not taking new players",
            ));
        }
        if !self.project_joinable {
            return Some(Refusal::new(
                "not_joinable",
                "This session is not open for joining",
            ));
        }
        let rejoining = self.peer_of(player.player_id).is_some();
        if rejoining && !self.verified_players {
            return Some(Refusal::new(
                "name_in_use",
                format!(
                    "{} is already playing on this server. If that was you, try again in a few \
                     seconds, or join under another name.",
                    player.username
                ),
            ));
        }
        if self
            .pending
            .values()
            .any(|entry| entry.player_id == player.player_id)
        {
            return Some(Refusal::new(
                "join_pending",
                "A join is already in progress",
            ));
        }
        if !rejoining && self.at_capacity() {
            return Some(Refusal::new("server_full", "This game server is full"));
        }
        if self.plugins.is_empty() {
            return None;
        }
        let attempt = JoinAttempt {
            ip: address
                .as_deref()
                .and_then(asterune_game_core::session::peer_ip),
            join_payload: player.join_payload.clone(),
            player_id: player.player_id,
            username: player.username.clone(),
            address,
        };
        let mut verdict = Ok(());
        self.run_plugins(|plugin, server| {
            if verdict.is_ok() {
                verdict = plugin.admit(&attempt, server);
            }
        });
        verdict.err()
    }

    fn send_away(&mut self, peer: PeerId, code: &str, message: &str) {
        if let Ok(payload) = encode(&ServerMessage::Error {
            code: code.to_owned(),
            message: message.to_owned(),
        }) {
            let _ = self.transport.send(
                peer,
                &payload,
                Delivery::ReliableOrdered(asterune_net::Lane::CONTROL),
            );
        }
        self.transport.flush();
        self.transport.disconnect(peer, code);
    }

    fn kick_peer(&mut self, peer: PeerId, code: &str, message: &str) {
        self.send_away(peer, code, message);
        self.end_session(peer, code);
    }

    fn end_session(&mut self, peer: PeerId, reason: &str) {
        let (entry, refused) = if let Some(held) = self.sessions.remove(&peer) {
            (held.entry, Some(held.refused))
        } else if let Some(entry) = self.pending.remove(&peer) {
            (entry, None)
        } else {
            return;
        };
        self.by_session.remove(&entry.connection_id);
        self.runtime.send(Command::Leave {
            player_id: entry.player_id,
            session: entry.connection_id,
        });
        if let Some(refused) = refused {
            tracing::info!(peer = %peer, player_id = entry.player_id, refused, reason, "Player left");
            self.run_plugins(|plugin, server| plugin.left(&entry, reason, server));
        }
    }

    fn send_notice(&mut self, to: Option<i64>, text: &str) -> Result<(), ControlError> {
        let text = asterune_game_core::session::notice_text(text)
            .ok_or_else(|| ControlError::Refused("the message is empty".into()))?;
        let peers: Vec<PeerId> = match to {
            Some(player_id) => vec![
                self.peer_of(player_id)
                    .ok_or(ControlError::NoSuchPlayer(player_id))?,
            ],
            None => self.sessions.keys().copied().collect(),
        };
        let Ok(payload) = encode(&ServerMessage::Notice {
            category: "server".into(),
            severity: "info".into(),
            message: text,
        }) else {
            return Err(ControlError::Refused(
                "the message could not be encoded".into(),
            ));
        };
        for peer in peers {
            if let Some(waiting) = self
                .sessions
                .get_mut(&peer)
                .and_then(|s| s.join_notices.as_mut())
            {
                waiting.push(payload.clone());
            } else {
                let _ = self.transport.send(
                    peer,
                    &payload,
                    Delivery::ReliableOrdered(asterune_net::Lane::CONTROL),
                );
            }
        }
        Ok(())
    }

    fn handle_control_requests(&mut self) {
        while let Ok(request) = self.control_rx.try_recv() {
            match request {
                ControlRequest::Players(reply) => self
                    .runtime
                    .send(Command::Control(RuntimeControl::Players(reply))),
                ControlRequest::PluginCommand { name, args, reply } => {
                    let mut answer = None;
                    self.run_plugins(|plugin, server| {
                        if answer.is_none() {
                            answer = plugin.admin_command(&name, &args, server);
                        }
                    });
                    if let Some(result) = answer {
                        let _ = reply.send(result.map_err(ControlError::Refused));
                    } else {
                        self.runtime
                            .send(Command::Control(RuntimeControl::AdminCommand {
                                name,
                                args,
                                reply,
                            }));
                    }
                }
                ControlRequest::Info(reply) => {
                    let endpoint = ServerInfo {
                        game_name: self.game_name.clone(),
                        server_id: String::new(),
                        place_key: String::new(),
                        players: self.sessions.len(),
                        max_players: self.max_players,
                        joinable: self.joinable,
                        game_joinable: self.project_joinable,
                        uptime_seconds: 0.0,
                        tick: 0,
                        tick_rate: 0,
                        replication_rate: 0,
                        simulation: Default::default(),
                    };
                    self.runtime
                        .send(Command::Control(RuntimeControl::Info { endpoint, reply }));
                }
                ControlRequest::Kick {
                    player_id,
                    reason,
                    reply,
                } => {
                    let result = match self.peer_of(player_id) {
                        Some(peer) => {
                            let reason = if reason.trim().is_empty() {
                                "You were removed from this server".to_owned()
                            } else {
                                reason
                            };
                            self.kick_peer(peer, "kicked", &reason);
                            Ok(())
                        }
                        None => Err(ControlError::NoSuchPlayer(player_id)),
                    };
                    let _ = reply.send(result);
                }
                ControlRequest::Message { to, text, reply } => {
                    let _ = reply.send(self.send_notice(to, &text));
                }
                ControlRequest::Teleport {
                    player_id,
                    position,
                    reply,
                } => self
                    .runtime
                    .send(Command::Control(RuntimeControl::Teleport {
                        player_id,
                        position: glam::Vec3::from_array(position),
                        reply,
                    })),
                ControlRequest::SetJoinable { joinable, reply } => {
                    self.joinable = joinable;
                    let _ = reply.send(Ok(()));
                }
                ControlRequest::SetMaxPlayers { max_players, reply } => {
                    if max_players == 0 || max_players > MAX_PLAYERS {
                        let _ = reply.send(Err(ControlError::Refused(format!(
                            "the player limit must be 1 to {MAX_PLAYERS}"
                        ))));
                        continue;
                    }
                    self.max_players = max_players;
                    self.runtime
                        .send(Command::Control(RuntimeControl::SetMaxPlayers(max_players)));
                    let _ = reply.send(Ok(()));
                }
                ControlRequest::SetSimulationSettings { settings, reply } => {
                    self.runtime
                        .send(Command::Control(RuntimeControl::SetSimulationSettings {
                            settings,
                            reply,
                        }))
                }
                ControlRequest::Stop(reply) => {
                    self.stop_requested = true;
                    let _ = reply.send(Ok(()));
                }
            }
        }
    }

    fn handle_event(&mut self, event: ServerEvent) {
        match event {
            ServerEvent::Connected { peer, hello } => {
                let Ok(player) = decode::<JoinedPlayer>(&hello) else {
                    self.send_away(
                        peer,
                        "bad_join",
                        "The join said nothing this server could read",
                    );
                    return;
                };
                let address = self.transport.peer_address(peer);
                if let Some(refusal) = self.refusal(&player, address.clone()) {
                    tracing::info!(
                        peer = %peer,
                        player_id = player.player_id,
                        username = %player.username,
                        code = %refusal.code,
                        "Join refused"
                    );
                    self.send_away(peer, &refusal.code, &refusal.message);
                    return;
                }
                let session = self.next_session;
                self.next_session += 1;
                self.pending.insert(
                    peer,
                    PlayerEntry {
                        connection_id: session,
                        player_id: player.player_id,
                        username: player.username.clone(),
                        ip: address
                            .as_deref()
                            .and_then(asterune_game_core::session::peer_ip),
                        address: address.clone(),
                        joined_at: Instant::now(),
                    },
                );
                self.by_session.insert(session, peer);
                self.runtime.send(Command::Join(JoinRequest {
                    address,
                    player_id: player.player_id,
                    session,
                    username: player.username,
                    join_payload: player.join_payload,
                    local_blobs: player.local_blobs,
                    blob_cache: player.blob_cache,
                }));
            }
            ServerEvent::Payload { peer, bytes } => {
                let now = Instant::now();
                let Some(held) = self.sessions.get_mut(&peer) else {
                    return;
                };
                let session_id = held.entry.connection_id;
                if !held.limiter.allow(RateCategory::Record, now) {
                    held.refused += 1;
                    self.metrics
                        .records_rate_limited
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let Ok(message) = decode::<ClientMessage>(&bytes) else {
                    return;
                };
                let category = message_rate_category(&message);
                if category != RateCategory::Record && !held.limiter.allow(category, now) {
                    held.refused += 1;
                    self.metrics
                        .records_rate_limited
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                }
                let player_id = held.entry.player_id;
                dispatch(&self.runtime, player_id, session_id, message);
            }
            ServerEvent::Disconnected { peer, reason } => self.end_session(peer, &reason),
        }
    }

    fn send_payload(&mut self, peer: PeerId, payload: Vec<u8>, delivery: Delivery) {
        if !delivery.is_reliable() {
            let _ = self.transport.send(peer, &payload, delivery);
            return;
        }
        for piece in pieces::split(payload, delivery.lane().index()) {
            let _ = self.transport.send(peer, &piece, delivery);
        }
    }

    fn handle_outbound(&mut self, instruction: Outbound) {
        match instruction {
            Outbound::Admitted(session) => {
                let Some(&peer) = self.by_session.get(&session) else {
                    return;
                };
                let Some(mut entry) = self.pending.remove(&peer) else {
                    return;
                };
                entry.joined_at = Instant::now();
                self.sessions.insert(
                    peer,
                    Session {
                        peer,
                        entry: entry.clone(),
                        join_notices: Some(Vec::new()),
                        limiter: ClientRateLimiter::new(self.rate_limits),
                        refused: 0,
                    },
                );
                self.metrics.joins.fetch_add(1, Ordering::Relaxed);
                tracing::info!(
                    peer = %peer,
                    player_id = entry.player_id,
                    username = %entry.username,
                    "Player joined"
                );
                self.run_plugins(|plugin, server| plugin.joined(&entry, server));
            }
            Outbound::Message {
                session,
                message,
                delivery,
            } => {
                let Some(peer) = self.by_session.get(&session).copied() else {
                    return;
                };
                let started = Instant::now();
                let encoded = encode(&message);
                self.metrics
                    .record_encode(started.elapsed(), encoded.as_ref().map_or(0, Vec::len));
                if let Ok(payload) = encoded {
                    self.send_payload(peer, payload, delivery);
                    let joined = match message {
                        ServerMessage::JoinData { .. } => true,
                        ServerMessage::JoinDataPage {
                            page_index,
                            page_count,
                            ..
                        } => page_index + 1 == page_count,
                        _ => false,
                    };
                    if joined
                        && let Some(notices) = self
                            .sessions
                            .get_mut(&peer)
                            .and_then(|s| s.join_notices.take())
                    {
                        for notice in notices {
                            self.send_payload(peer, notice, delivery);
                        }
                    }
                }
            }
            Outbound::Broadcast {
                targets,
                payloads,
                delivery,
            } => {
                let started = Instant::now();
                let mut bytes = 0usize;
                let mut count = 0u64;
                for session in targets {
                    let Some(peer) = self.by_session.get(&session).copied() else {
                        continue;
                    };
                    for payload in &payloads {
                        bytes += payload.len();
                        count += 1;
                        if payload.len() > pieces::PIECE_BYTES {
                            self.send_payload(peer, payload.to_vec(), delivery);
                        } else {
                            let _ = self.transport.send(peer, payload, delivery);
                        }
                    }
                }
                self.metrics
                    .record_encode_batch(started.elapsed(), count, bytes);
            }
            Outbound::Joinable(joinable) => self.project_joinable = joinable,
            Outbound::Kick {
                session,
                code,
                message,
            } => {
                let Some(peer) = self.by_session.get(&session).copied() else {
                    return;
                };
                self.kick_peer(peer, &code, &message);
            }
        }
    }

    fn publish_network_stats(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_network_publish) < NETWORK_STATS_INTERVAL {
            return;
        }
        self.last_network_publish = now;
        let connections = self
            .sessions
            .values()
            .map(|held| {
                let stats = self.transport.stats(held.peer).unwrap_or_default();
                NetworkConnectionStats {
                    peer: self.transport.peer_address(held.peer).unwrap_or_default(),
                    player_id: Some(held.entry.player_id),
                    bytes_sent: stats.bytes_sent,
                    bytes_received: stats.bytes_received,
                    ping_ms: stats.rtt.map_or(0.0, |rtt| rtt.as_secs_f32() * 1000.0),
                    packet_loss_percent: stats.packet_loss_percent,
                    jitter_ms: stats.rtt_variance.as_secs_f32() * 1000.0,
                    retransmission_percent: stats.retransmission_percent,
                }
            })
            .collect();
        self.runtime
            .send(Command::NetworkStats(NetworkRuntimeStats {
                port: 0,
                connections,
                mode: NetworkMode::DedicatedServer,
                transport: self.transport.kind().key().to_owned(),
                server_time: 0.0,
                connected: true,
            }));
    }

    pub(crate) fn snapshot(&mut self, patience: Duration) -> Result<Vec<u8>> {
        let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel(1);
        self.runtime.send(Command::Snapshot(reply_tx));
        let deadline = Instant::now() + patience;
        loop {
            while let Ok(instruction) = self.outbound.try_recv() {
                self.handle_outbound(instruction);
            }
            self.transport.flush();
            match reply_rx.recv_timeout(Duration::from_millis(10)) {
                Ok(snapshot) => return snapshot.map_err(|error| anyhow::anyhow!(error)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("the session ended before its snapshot")
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    anyhow::bail!("no snapshot within {patience:?}")
                }
            }
        }
    }

    pub(crate) fn shutdown(mut self, patience: Duration) -> Result<()> {
        self.running = false;
        self.run_plugins(|plugin, server| plugin.stopping(server));
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        self.runtime.send(Command::Shutdown(done_tx));
        let deadline = Instant::now() + patience;
        loop {
            while let Ok(instruction) = self.outbound.try_recv() {
                self.handle_outbound(instruction);
            }
            self.transport.flush();
            match done_rx.recv_timeout(Duration::from_millis(10)) {
                Ok(()) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    tracing::warn!("Place close callbacks did not finish in time");
                    break;
                }
            }
        }
        while let Ok(instruction) = self.outbound.try_recv() {
            self.handle_outbound(instruction);
        }
        self.transport.flush();
        Ok(())
    }
}

fn dispatch(runtime: &RuntimeHandle, player_id: i64, session: u64, message: ClientMessage) {
    match message {
        ClientMessage::Inputs {
            delivery,
            object,
            inputs,
        } => runtime.send(Command::Inputs {
            delivery,
            player_id,
            session,
            object,
            inputs,
        }),
        ClientMessage::Ping(nonce) => runtime.send(Command::Ping { session, nonce }),
        ClientMessage::Animation(graphs) => runtime.send(Command::Animation {
            player_id,
            session,
            graphs,
        }),
        ClientMessage::BlobRequest { blobs } => {
            runtime.send(Command::BlobRequest { session, blobs })
        }
        ClientMessage::RemoteEvent(invocation) => runtime.send(Command::RemoteEvent {
            player_id,
            session,
            invocation,
        }),
        ClientMessage::RemoteFunction(invocation) => runtime.send(Command::RemoteFunction {
            player_id,
            session,
            invocation,
        }),
        ClientMessage::RemoteFunctionResult { call_id, result } => {
            runtime.send(Command::RemoteFunctionResult {
                player_id,
                session,
                call_id,
                result,
            })
        }
        ClientMessage::OwnedPhysics {
            delivery,
            sequence,
            bodies: parts,
        } => runtime.send(Command::OwnedPhysics {
            delivery,
            player_id,
            session,
            sequence,
            parts,
        }),
        ClientMessage::ClickPart { part_id } => runtime.send(Command::ClickPart {
            player_id,
            session,
            part_id,
        }),
        ClientMessage::HoverPart { part_id } => runtime.send(Command::HoverPart {
            player_id,
            session,
            part_id,
        }),
        ClientMessage::Prompt { prompt, holding } => runtime.send(Command::Prompt {
            player_id,
            session,
            prompt,
            holding,
        }),
    }
}
