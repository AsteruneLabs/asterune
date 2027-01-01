use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use asterune_game_protocol::{
    ConnectAccept, ConnectDeny, ConnectRequest, HANDSHAKE_PUBLIC_KEY_BYTES, HandshakeKeyPair,
    PROTOCOL_VERSION, ProtocolCapabilities, SecureCodec, connect_accept_proof, decode, encode,
};
use asterune_net::{
    Delivery, LinkStats, PeerId, SendError, ServerEvent, ServerTransport, TransportKind, Wake,
};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use crate::datagram::{self, ConnectCookie, Connection, Packet, Timing};
use crate::web::{self, Joining, WebAddress, WebConfig, WebEvent};

const MAX_AUTHENTICATING: usize = 256;

const MAX_CONCURRENT_AUTHORIZATIONS: usize = 32;

const CONNECTS_PER_IP: (f64, f64) = (8.0, 64.0);

const AUTH_ATTEMPT_LIFETIME: Duration = Duration::from_secs(30);

const FLUSH: Duration = Duration::from_millis(5);

const WEB_SOCKETS_JOINING: usize = 64;

const WEB_SOCKET_PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 20 });

pub enum Authorization {
    Accept(Box<Accepted>),
    Deny { code: String, message: String },
}

pub struct Accepted {
    pub accept: ConnectAccept,
    pub accept_key: Option<[u8; 32]>,
    pub identity: Vec<u8>,
}

pub trait JoinAuthority: Send + Sync + 'static {
    fn authorize(
        &self,
        request: ConnectRequest,
        from: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = Authorization> + Send>>;
}

pub struct OpenToAll<F>(pub F)
where
    F: Fn(&ConnectRequest, SocketAddr) -> Accepted + Send + Sync + 'static;

impl<F> JoinAuthority for OpenToAll<F>
where
    F: Fn(&ConnectRequest, SocketAddr) -> Accepted + Send + Sync + 'static,
{
    fn authorize(
        &self,
        request: ConnectRequest,
        from: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = Authorization> + Send>> {
        let accepted = (self.0)(&request, from);
        Box::pin(async move { Authorization::Accept(Box::new(accepted)) })
    }
}

pub struct ServerConfig {
    pub bind: String,
    pub max_sessions: usize,
    pub records_per_second: (f64, f64),
    pub timing: Timing,
    pub web: Option<WebConfig>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:27015".to_owned(),
            max_sessions: 64,
            records_per_second: (400.0, 400.0),
            timing: Timing::default(),
            web: None,
        }
    }
}

struct Budget {
    tokens: f64,
    refill: f64,
    capacity: f64,
    last: Instant,
}

impl Budget {
    fn new((refill, capacity): (f64, f64), now: Instant) -> Self {
        Self {
            tokens: capacity,
            refill,
            capacity,
            last: now,
        }
    }

    fn allow(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.refill).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
struct ConnectAdmission {
    buckets: HashMap<IpAddr, (f64, Instant)>,
}

impl ConnectAdmission {
    fn allow(&mut self, ip: IpAddr, now: Instant) -> bool {
        let (refill, capacity) = CONNECTS_PER_IP;
        let (tokens, last) = self.buckets.entry(ip).or_insert((capacity, now));
        let elapsed = now.saturating_duration_since(*last).as_secs_f64();
        *last = now;
        *tokens = (*tokens + elapsed * refill).min(capacity);
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            true
        } else {
            false
        }
    }

    fn prune(&mut self, now: Instant) {
        let (refill, capacity) = CONNECTS_PER_IP;
        self.buckets.retain(|_, (_, last)| {
            now.saturating_duration_since(*last) < Duration::from_secs_f64(capacity / refill)
        });
    }
}

enum Instruction {
    Send {
        peer: PeerId,
        payload: Vec<u8>,
        delivery: Delivery,
    },
    Disconnect {
        peer: PeerId,
        reason: String,
    },
}

#[derive(Clone, Debug, Default)]
struct PeerFacts {
    address: String,
    stats: LinkStats,
}

type WakeSlot = Arc<std::sync::Mutex<Option<Wake>>>;

fn notify(slot: &WakeSlot) {
    if let Ok(wake) = slot.lock()
        && let Some(wake) = wake.as_ref()
    {
        wake.notify();
    }
}

pub struct UdpServer {
    outbound: mpsc::UnboundedSender<Instruction>,
    inbound: mpsc::UnboundedReceiver<ServerEvent>,
    facts: Arc<std::sync::Mutex<HashMap<PeerId, PeerFacts>>>,
    wake: WakeSlot,
    local: SocketAddr,
    web: Option<SocketAddr>,
}

impl UdpServer {
    pub async fn bind(config: ServerConfig, authority: Arc<dyn JoinAuthority>) -> Result<Self> {
        let socket = UdpSocket::bind(&config.bind)
            .await
            .with_context(|| format!("failed to bind udp {}", config.bind))?;
        let local = socket
            .local_addr()
            .context("the bound socket has no address")?;
        let (web, pages) = match &config.web {
            Some(web) => {
                let sockets = config.max_sessions + WEB_SOCKETS_JOINING;
                let (local, pages) = web::listen(web, sockets).await?;
                (Some(local), pages)
            }
            None => (None, mpsc::channel(1).1),
        };
        let paths = Paths {
            socket,
            web: HashMap::new(),
        };
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let (in_tx, in_rx) = mpsc::unbounded_channel();
        let facts: Arc<std::sync::Mutex<HashMap<PeerId, PeerFacts>>> = Arc::default();
        let task_facts = Arc::clone(&facts);
        let wake: WakeSlot = Arc::default();
        let task_wake = Arc::clone(&wake);
        tokio::spawn(async move {
            if let Err(error) = endpoint(
                paths, pages, config, authority, out_rx, in_tx, task_facts, task_wake,
            )
            .await
            {
                tracing::error!(%error, "UDP endpoint stopped");
            }
        });
        Ok(Self {
            outbound: out_tx,
            inbound: in_rx,
            facts,
            wake,
            local,
            web,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    pub fn web_addr(&self) -> Option<SocketAddr> {
        self.web
    }
}

impl ServerTransport for UdpServer {
    fn poll(&mut self) -> Option<ServerEvent> {
        self.inbound.try_recv().ok()
    }

    fn set_wake(&mut self, wake: Wake) {
        if let Ok(mut slot) = self.wake.lock() {
            *slot = Some(wake);
        }
    }

    fn send(&mut self, peer: PeerId, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        if !delivery.is_reliable() && payload.len() > asterune_net::MAX_PAYLOAD {
            return Err(SendError::TooLarge {
                bytes: payload.len(),
                limit: asterune_net::MAX_PAYLOAD,
            });
        }
        self.outbound
            .send(Instruction::Send {
                peer,
                payload: payload.to_vec(),
                delivery,
            })
            .map_err(|_| SendError::Closed)
    }

    fn flush(&mut self) {}

    fn stats(&self, peer: PeerId) -> Option<LinkStats> {
        self.facts.lock().ok()?.get(&peer).map(|facts| facts.stats)
    }

    fn kind(&self) -> TransportKind {
        TransportKind::DirectUdp
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        let _ = self.outbound.send(Instruction::Disconnect {
            peer,
            reason: reason.to_owned(),
        });
    }

    fn peer_address(&self, peer: PeerId) -> Option<String> {
        self.facts
            .lock()
            .ok()?
            .get(&peer)
            .map(|facts| facts.address.clone())
    }
}

struct Peer {
    conn: Connection,
    secure: SecureCodec,
    id: PeerId,
    address: Address,
    accept_datagram: Vec<u8>,
    bytes_sent: u64,
    bytes_received: u64,
    budget: Budget,
    refused: u64,
}

struct PendingAuth {
    started: Instant,
    generation: u64,
    client_public_key: [u8; HANDSHAKE_PUBLIC_KEY_BYTES],
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

static NEXT_PEER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Address {
    Udp(SocketAddr),
    Web(WebAddress),
}

impl Address {
    fn socket(&self) -> SocketAddr {
        match self {
            Self::Udp(address) => *address,
            Self::Web(address) => address.from,
        }
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.socket().fmt(formatter)
    }
}

struct WebSocket {
    outgoing: mpsc::Sender<Vec<u8>>,
    opened: Instant,
    joining: Option<Joining>,
}

struct Paths {
    socket: UdpSocket,
    web: HashMap<WebAddress, WebSocket>,
}

impl Paths {
    async fn send(&self, data: &[u8], to: Address) {
        match to {
            Address::Udp(address) => send_datagram(&self.socket, data, address).await,
            Address::Web(address) => {
                if let Some(page) = self.web.get(&address) {
                    let _ = page.outgoing.try_send(data.to_vec());
                }
            }
        }
    }

    fn joined(&mut self, address: Address) {
        if let Address::Web(address) = address
            && let Some(page) = self.web.get_mut(&address)
        {
            page.joining = None;
        }
    }

    fn close(&mut self, address: Address) {
        if let Address::Web(address) = address {
            self.web.remove(&address);
        }
    }
}

const MAX_RECEIVE_FAILURES: u32 = 64;

fn passes(error: &std::io::Error, failures: &mut u32) -> bool {
    use std::io::ErrorKind;
    if matches!(
        error.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused | ErrorKind::Interrupted
    ) {
        return true;
    }
    *failures += 1;
    *failures < MAX_RECEIVE_FAILURES
}

#[allow(clippy::too_many_arguments)]
async fn endpoint(
    mut paths: Paths,
    mut pages: mpsc::Receiver<WebEvent>,
    config: ServerConfig,
    authority: Arc<dyn JoinAuthority>,
    mut outbound: mpsc::UnboundedReceiver<Instruction>,
    inbound: mpsc::UnboundedSender<ServerEvent>,
    facts: Arc<std::sync::Mutex<HashMap<PeerId, PeerFacts>>>,
    wake: WakeSlot,
) -> Result<()> {
    let mut peers: HashMap<Address, Peer> = HashMap::new();
    let mut addresses: HashMap<PeerId, Address> = HashMap::new();
    let mut authenticating: HashMap<Address, PendingAuth> = HashMap::new();
    let mut next_generation: u64 = 1;
    let cookies = ConnectCookie::generate();
    let mut admission = ConnectAdmission::default();
    let authorizations = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_AUTHORIZATIONS));
    let (auth_tx, mut auth_rx) = mpsc::unbounded_channel::<(Address, u64, Authorization)>();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut flush = tokio::time::interval(FLUSH);
    let mut wire: Vec<Vec<u8>> = Vec::new();
    let mut receive_failures = 0;

    loop {
        let mut arrived = None;
        tokio::select! {
            received = paths.socket.recv_from(&mut buffer) => {
                let (length, from) = match received {
                    Ok(received) => {
                        receive_failures = 0;
                        received
                    }
                    Err(error) if passes(&error, &mut receive_failures) => continue,
                    Err(error) => return Err(error.into()),
                };
                arrived = Some((Address::Udp(from), length));
            }
            Some(event) = pages.recv() => match event {
                WebEvent::Opened(address, outgoing, joining) => {
                    paths.web.insert(address, WebSocket {
                        outgoing,
                        opened: Instant::now(),
                        joining: Some(joining),
                    });
                }
                WebEvent::Datagram(address, datagram) => {
                    buffer[..datagram.len()].copy_from_slice(&datagram);
                    arrived = Some((Address::Web(address), datagram.len()));
                }
                WebEvent::Closed(address) => {
                    paths.web.remove(&address);
                    let address = Address::Web(address);
                    authenticating.remove(&address);
                    if let Some(peer) = peers.remove(&address) {
                        addresses.remove(&peer.id);
                        forget(&facts, peer.id);
                        let _ = inbound.send(ServerEvent::Disconnected {
                            peer: peer.id,
                            reason: "the client disconnected".into(),
                        });
                        notify(&wake);
                    }
                }
            },
            Some((addr, generation, outcome)) = auth_rx.recv() => {
                if authenticating.get(&addr).is_none_or(|pending| pending.generation != generation) {
                    tracing::debug!(%addr, generation, "Dropped authorization for superseded attempt");
                    continue;
                }
                let pending = authenticating.remove(&addr).expect("checked above");
                match outcome {
                    Authorization::Deny { code, message } => {
                        tracing::info!(%addr, code, "Connection denied");
                        deny(&paths, addr, &code, &message).await;
                    }
                    Authorization::Accept(accepted) => {
                        let Accepted { mut accept, accept_key, identity } = *accepted;
                        let server_keys = HandshakeKeyPair::generate();
                        let session_keys = server_keys.derive_session(pending.client_public_key);
                        accept.server_public_key = server_keys.public_key();
                        accept.accept_proof = accept_key
                            .map(|key| connect_accept_proof(&key, &pending.client_public_key, &accept));
                        let Ok(payload) = encode(&accept) else { continue };
                        let accept_datagram = datagram::connect_accept_datagram(&payload);
                        paths.send(&accept_datagram, addr).await;
                        let id = PeerId(NEXT_PEER.fetch_add(1, Ordering::Relaxed));
                        let now = Instant::now();
                        paths.joined(addr);
                        peers.insert(addr, Peer {
                            conn: Connection::server(now, session_keys.packet)
                                .with_timing(config.timing),
                            secure: SecureCodec::server(session_keys),
                            id,
                            address: addr,
                            accept_datagram,
                            bytes_sent: 0,
                            bytes_received: 0,
                            budget: Budget::new(config.records_per_second, now),
                            refused: 0,
                        });
                        addresses.insert(id, addr);
                        if let Ok(mut facts) = facts.lock() {
                            facts.insert(id, PeerFacts { address: addr.to_string(), stats: LinkStats::default() });
                        }
                        let _ = inbound.send(ServerEvent::Connected { peer: id, hello: identity });
                        notify(&wake);
                    }
                }
            }
            Some(instruction) = outbound.recv() => {
                let mut batch = vec![instruction];
                while let Ok(next) = outbound.try_recv() {
                    batch.push(next);
                }
                let mut touched: Vec<Address> = Vec::new();
                for instruction in batch {
                    match instruction {
                        Instruction::Send { peer, payload, delivery } => {
                            let Some(addr) = addresses.get(&peer).copied() else {
                                continue;
                            };
                            let Some(peer) = peers.get_mut(&addr) else {
                                continue;
                            };
                            match peer.secure.encode_payload(&payload) {
                                Ok(sealed) => {
                                    peer.conn.send(delivery, &sealed);
                                    if !touched.contains(&addr) {
                                        touched.push(addr);
                                    }
                                }
                                Err(error) => tracing::warn!(%error, bytes = payload.len(), "Message not sent"),
                            }
                        }
                        Instruction::Disconnect { peer, reason } => {
                            let Some(addr) = addresses.remove(&peer) else { continue };
                            let Some(mut gone) = peers.remove(&addr) else { continue };
                            wire.clear();
                            gone.conn.poll_transmit(Instant::now(), &mut wire);
                            wire.push(gone.conn.disconnect_datagram());
                            for datagram in wire.drain(..) {
                                paths.send(&datagram, addr).await;
                            }
                            paths.close(addr);
                            forget(&facts, peer);
                            tracing::info!(%addr, %peer, reason, "Session closed by server");
                            let _ = inbound.send(ServerEvent::Disconnected { peer, reason });
                            notify(&wake);
                        }
                    }
                }
                let now = Instant::now();
                for addr in touched {
                    let Some(peer) = peers.get_mut(&addr) else { continue };
                    wire.clear();
                    peer.conn.poll_transmit(now, &mut wire);
                    for datagram in wire.drain(..) {
                        peer.bytes_sent = peer.bytes_sent.saturating_add(datagram.len() as u64);
                        paths.send(datagram.as_slice(), addr).await;
                    }
                }
            }
            _ = flush.tick() => {
                let now = Instant::now();
                authenticating.retain(|_, pending| now.duration_since(pending.started) < AUTH_ATTEMPT_LIFETIME);
                admission.prune(now);
                paths.web.retain(|address, page| {
                    let address = Address::Web(*address);
                    now.duration_since(page.opened) < WEB_SOCKET_PATIENCE
                        || peers.contains_key(&address)
                        || authenticating.contains_key(&address)
                });
                let mut lost: Vec<Address> = Vec::new();
                for (addr, peer) in peers.iter_mut() {
                    if peer.conn.is_timed_out(now) || peer.conn.is_backlogged() {
                        lost.push(*addr);
                        continue;
                    }
                    wire.clear();
                    peer.conn.poll_transmit(now, &mut wire);
                    for datagram in wire.drain(..) {
                        peer.bytes_sent = peer.bytes_sent.saturating_add(datagram.len() as u64);
                        paths.send(datagram.as_slice(), *addr).await;
                    }
                }
                publish(&facts, &peers);
                for addr in lost {
                    let peer = peers.remove(&addr).expect("named by the pass above");
                    addresses.remove(&peer.id);
                    paths.close(addr);
                    forget(&facts, peer.id);
                    let stats = peer.conn.stats();
                    tracing::info!(
                        %addr,
                        peer = %peer.id,
                        backlogged = peer.conn.is_backlogged(),
                        packets_rejected = stats.packets_rejected,
                        records_refused = peer.refused,
                        "peer timed out"
                    );
                    let _ = inbound.send(ServerEvent::Disconnected {
                        peer: peer.id,
                        reason: "the connection timed out".into(),
                    });
                    notify(&wake);
                }
            }
        }
        if let Some((addr, length)) = arrived {
            let data = &buffer[..length];
            match datagram::parse(data) {
                Some(Packet::ConnectRequest { cookie, payload }) => {
                    if let Some(peer) = peers.get(&addr) {
                        paths.send(&peer.accept_datagram, addr).await;
                    } else if authenticating.contains_key(&addr) {
                    } else if !cookie.is_some_and(|cookie| {
                        cookies.verify(&addr.socket(), &cookie, unix_seconds())
                    }) {
                        let challenge = datagram::connect_challenge_datagram(
                            &cookies.mint(&addr.socket(), unix_seconds()),
                        );
                        paths.send(&challenge, addr).await;
                    } else if !admission.allow(addr.socket().ip(), Instant::now())
                        || authenticating.len() >= MAX_AUTHENTICATING
                    {
                        deny(
                            &paths,
                            addr,
                            "busy",
                            "The game server is busy; try again shortly",
                        )
                        .await;
                    } else if peers.len() >= config.max_sessions {
                        deny(&paths, addr, "full", "The game server is full").await;
                    } else {
                        match decode::<ConnectRequest>(payload) {
                            Ok(request)
                                if request.protocol_version == PROTOCOL_VERSION
                                    && request.capabilities.supports_required() =>
                            {
                                let generation = next_generation;
                                next_generation += 1;
                                authenticating.insert(
                                    addr,
                                    PendingAuth {
                                        started: Instant::now(),
                                        generation,
                                        client_public_key: request.client_public_key,
                                    },
                                );
                                let authority = Arc::clone(&authority);
                                let auth_tx = auth_tx.clone();
                                let authorizations = Arc::clone(&authorizations);
                                tokio::spawn(async move {
                                    let Ok(_permit) = authorizations.acquire().await else {
                                        return;
                                    };
                                    let outcome = authority.authorize(request, addr.socket()).await;
                                    let _ = auth_tx.send((addr, generation, outcome));
                                });
                            }
                            _ => {
                                deny(
                                    &paths,
                                    addr,
                                    "protocol_mismatch",
                                    "Client protocol is not supported",
                                )
                                .await;
                            }
                        }
                    }
                }
                Some(Packet::Session(_)) => {
                    if let Some(peer) = peers.get_mut(&addr) {
                        peer.bytes_received = peer.bytes_received.saturating_add(length as u64);
                        let now = Instant::now();
                        let mut gone = peer.conn.remote_closed();
                        for payload in peer.conn.handle_datagram(data, now) {
                            if !peer.budget.allow(now) {
                                peer.refused += 1;
                                continue;
                            }
                            match peer.secure.decode_payload(&payload) {
                                Ok(bytes) => {
                                    let _ = inbound.send(ServerEvent::Payload {
                                        peer: peer.id,
                                        bytes,
                                    });
                                }
                                Err(error) => {
                                    tracing::debug!(%addr, %error, "Dropped unauthenticated record");
                                }
                            }
                        }
                        gone |= peer.conn.remote_closed();
                        if gone {
                            let peer = peers.remove(&addr).expect("checked above");
                            addresses.remove(&peer.id);
                            paths.close(addr);
                            forget(&facts, peer.id);
                            let _ = inbound.send(ServerEvent::Disconnected {
                                peer: peer.id,
                                reason: "the client disconnected".into(),
                            });
                        }
                        notify(&wake);
                    }
                }
                Some(
                    Packet::ConnectChallenge(_) | Packet::ConnectAccept(_) | Packet::ConnectDeny(_),
                )
                | None => {}
            }
        }
    }
}

fn publish(facts: &std::sync::Mutex<HashMap<PeerId, PeerFacts>>, peers: &HashMap<Address, Peer>) {
    let Ok(mut facts) = facts.lock() else { return };
    for peer in peers.values() {
        let measured = peer.conn.stats();
        facts.insert(
            peer.id,
            PeerFacts {
                address: peer.address.to_string(),
                stats: LinkStats {
                    bytes_sent: peer.bytes_sent,
                    bytes_received: peer.bytes_received,
                    rtt: measured.smoothed_rtt,
                    rtt_variance: measured.rtt_variance,
                    packet_loss_percent: measured.packet_loss_percent(),
                    retransmission_percent: if measured.reliable_transmissions == 0 {
                        0.0
                    } else {
                        measured.retransmissions as f32 / measured.reliable_transmissions as f32
                            * 100.0
                    },
                    unacked_payloads: measured
                        .reliable_transmissions
                        .saturating_sub(measured.reliable_acked),
                    rejected: measured.packets_rejected,
                },
            },
        );
    }
}

fn forget(facts: &std::sync::Mutex<HashMap<PeerId, PeerFacts>>, peer: PeerId) {
    if let Ok(mut facts) = facts.lock() {
        facts.remove(&peer);
    }
}

async fn deny(paths: &Paths, addr: Address, code: &str, message: &str) {
    let deny = ConnectDeny {
        code: code.to_owned(),
        message: message.to_owned(),
    };
    if let Ok(payload) = encode(&deny) {
        paths
            .send(&datagram::connect_deny_datagram(&payload), addr)
            .await;
    }
}

async fn send_datagram(socket: &UdpSocket, data: &[u8], addr: SocketAddr) {
    let result = match socket.try_send_to(data, addr) {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            socket.send_to(data, addr).await
        }
        result => result,
    };
    if let Err(error) = result {
        static REFUSALS: AtomicU64 = AtomicU64::new(0);
        let failures = REFUSALS.fetch_add(1, Ordering::Relaxed) + 1;
        if failures.is_power_of_two() {
            tracing::warn!(%addr, %error, bytes = data.len(), failures, "UDP send failed");
        }
    }
}

pub const REQUIRED_CAPABILITIES: ProtocolCapabilities = ProtocolCapabilities::CURRENT;

#[cfg(test)]
mod tests {
    use asterune_net::{ClientTransport, Lane};
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncRead, AsyncWrite};
    use tokio::net::TcpStream;
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Message;
    use web_transport_proto::{
        ConnectRequest as Ask, ConnectResponse, Settings, StreamUni, VarInt,
    };

    use super::*;
    use crate::client::UdpClient;
    use crate::handshake::HandshakeStep;
    use crate::session::{Connect, Link};
    use crate::web::{Certificate, JOINING_PER_ADDRESS};

    fn request(token: &str) -> ConnectRequest {
        ConnectRequest {
            protocol_version: PROTOCOL_VERSION,
            capabilities: ProtocolCapabilities::CURRENT,
            join_token: token.to_owned(),
            join_payload: Default::default(),
            client_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
            binding_session: None,
            binding_proof: None,
            local_blobs: None,
            blob_cache: false,
        }
    }

    fn open_server() -> Arc<dyn JoinAuthority> {
        Arc::new(OpenToAll(|request: &ConnectRequest, _from: SocketAddr| {
            Accepted {
                accept: ConnectAccept {
                    player_id: request.join_token.len() as i64,
                    tick_rate: asterune_game_protocol::SERVER_TICK_RATE as u16,
                    capabilities: ProtocolCapabilities::CURRENT,
                    server_public_key: [0u8; HANDSHAKE_PUBLIC_KEY_BYTES],
                    accept_proof: None,
                },
                accept_key: None,
                identity: request.join_token.as_bytes().to_vec(),
            }
        }))
    }

    async fn poll_until<T>(mut f: impl FnMut() -> Option<T>) -> T {
        for _ in 0..2_000 {
            if let Some(value) = f() {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("nothing arrived in ten seconds");
    }

    #[tokio::test]
    async fn client_joins_open_server_over_udp() {
        let mut server = UdpServer::bind(
            ServerConfig {
                bind: "127.0.0.1:0".into(),
                ..ServerConfig::default()
            },
            open_server(),
        )
        .await
        .unwrap();
        let endpoint = server.local_addr().to_string();

        let client = tokio::task::spawn_blocking(move || {
            UdpClient::connect(Connect {
                endpoint,
                request: request("player-one"),
                binding: None,
                timing: Default::default(),
            })
        })
        .await
        .unwrap()
        .unwrap();

        let connected = poll_until(|| client.poll()).await;
        let asterune_net::ClientEvent::Connected { accept } = connected else {
            panic!("the first event is the accept: {connected:?}");
        };
        let accept: ConnectAccept = decode(&accept).unwrap();
        assert_eq!(accept.player_id, "player-one".len() as i64);

        let joined = poll_until(|| server.poll()).await;
        let ServerEvent::Connected { peer, hello } = joined else {
            panic!("the server sees the join: {joined:?}");
        };
        assert_eq!(hello, b"player-one");
        assert!(server.peer_address(peer).unwrap().starts_with("127.0.0.1:"));

        client
            .send(b"shot", Delivery::ReliableOrdered(Lane::GAMEPLAY))
            .unwrap();
        client
            .send(b"hello all", Delivery::ReliableOrdered(Lane::BULK))
            .unwrap();
        let mut received: Vec<Vec<u8>> = Vec::new();
        while received.len() < 2 {
            if let ServerEvent::Payload { bytes, .. } = poll_until(|| server.poll()).await {
                received.push(bytes);
            }
        }
        received.sort();
        assert_eq!(received, vec![b"hello all".to_vec(), b"shot".to_vec()]);

        server
            .send(peer, b"welcome", Delivery::ReliableOrdered(Lane::CONTROL))
            .unwrap();
        server
            .send(peer, b"pose", Delivery::UnreliableSequenced(Lane::GAMEPLAY))
            .unwrap();
        let mut back: Vec<Vec<u8>> = Vec::new();
        while back.len() < 2 {
            if let asterune_net::ClientEvent::Payload(bytes) = poll_until(|| client.poll()).await {
                back.push(bytes);
            }
        }
        back.sort();
        assert_eq!(back, vec![b"pose".to_vec(), b"welcome".to_vec()]);

        assert!(client.stats().bytes_received > 0);
        assert!(server.stats(peer).unwrap().bytes_received > 0);

        server.disconnect(peer, "test over");
        let reason = poll_until(|| match client.poll() {
            Some(asterune_net::ClientEvent::Disconnected { reason }) => Some(reason),
            _ => None,
        })
        .await;
        assert!(reason.contains("closed"), "{reason}");
        let ended = poll_until(|| match server.poll() {
            Some(ServerEvent::Disconnected { peer: gone, reason }) => Some((gone, reason)),
            _ => None,
        })
        .await;
        assert_eq!(
            ended,
            (peer, "test over".to_owned()),
            "the owner hears its own kick"
        );
    }

    async fn web_server(certificate: Option<Certificate>) -> UdpServer {
        web_server_behind(&[], certificate).await
    }

    async fn web_server_behind(proxies: &[&str], certificate: Option<Certificate>) -> UdpServer {
        UdpServer::bind(
            ServerConfig {
                bind: "127.0.0.1:0".into(),
                max_sessions: 2,
                web: Some(WebConfig {
                    bind: "127.0.0.1:0".into(),
                    certificate,
                    proxies: proxies.iter().map(|proxy| proxy.parse().unwrap()).collect(),
                }),
                ..ServerConfig::default()
            },
            open_server(),
        )
        .await
        .unwrap()
    }

    struct Issued {
        files: Certificate,
        folder: std::path::PathBuf,
    }

    impl Issued {
        fn new(name: &str) -> (Self, rustls::RootCertStore) {
            let folder =
                std::env::temp_dir().join(format!("asterune-web-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let issued = Self {
                files: Certificate {
                    chain: folder.join("chain.pem"),
                    key: folder.join("key.pem"),
                },
                folder,
            };
            let trusted = issued.renew();
            (issued, trusted)
        }

        fn renew(&self) -> rustls::RootCertStore {
            let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
            std::fs::write(&self.files.chain, made.cert.pem()).unwrap();
            std::fs::write(&self.files.key, made.signing_key.serialize_pem()).unwrap();
            let mut trusted = rustls::RootCertStore::empty();
            trusted.add(made.cert.der().clone()).unwrap();
            trusted
        }
    }

    impl Drop for Issued {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    fn trusting(roots: rustls::RootCertStore, protocol: Option<&[u8]>) -> rustls::ClientConfig {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols.extend(protocol.map(<[u8]>::to_vec));
        config
    }

    async fn encrypted(
        server: &UdpServer,
        roots: rustls::RootCertStore,
    ) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
        tokio_rustls::TlsConnector::from(Arc::new(trusting(roots, None)))
            .connect("localhost".try_into().unwrap(), web_stream(server).await)
            .await
    }

    async fn web_stream(server: &UdpServer) -> TcpStream {
        TcpStream::connect(server.web_addr().unwrap())
            .await
            .unwrap()
    }

    trait Socket {
        async fn send(&mut self, datagram: Vec<u8>);
        async fn next(&mut self) -> Option<Vec<u8>>;
    }

    impl<S: AsyncRead + AsyncWrite + Unpin> Socket for WebSocketStream<S> {
        async fn send(&mut self, datagram: Vec<u8>) {
            SinkExt::send(self, Message::Binary(datagram.into()))
                .await
                .unwrap();
        }

        async fn next(&mut self) -> Option<Vec<u8>> {
            match StreamExt::next(self).await {
                Some(Ok(Message::Binary(datagram))) => Some(datagram.into()),
                _ => None,
            }
        }
    }

    async fn web_socket<S: AsyncRead + AsyncWrite + Unpin>(stream: S) -> WebSocketStream<S> {
        let opened = tokio_tungstenite::client_async("ws://localhost/", stream).await;
        opened.unwrap().0
    }

    struct WebTransport {
        connection: quinn::Connection,
        _streams: Vec<quinn::SendStream>,
        in_streams: usize,
    }

    impl WebTransport {
        async fn open(server: &UdpServer, roots: rustls::RootCertStore) -> Self {
            let tls = trusting(roots, Some(b"h3"));
            let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
            let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
            endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(tls)));
            let at = server.web_addr().unwrap();
            let connection = endpoint.connect(at, "localhost").unwrap().await.unwrap();
            let mut control = connection.open_uni().await.unwrap();
            let mut settings = Settings::default();
            settings.enable_webtransport(1);
            settings.write(&mut control).await.unwrap();
            let mut theirs = connection.accept_uni().await.unwrap();
            let theirs = Settings::read(&mut theirs).await.unwrap();
            assert!(theirs.supports_webtransport() > 0);
            let (mut asked, mut answer) = connection.open_bi().await.unwrap();
            let address = "https://localhost/".parse::<url::Url>().unwrap();
            Ask::new(address).write(&mut asked).await.unwrap();
            let answer = ConnectResponse::read(&mut answer).await.unwrap();
            assert_eq!(answer.status.as_u16(), 200);
            Self {
                connection,
                _streams: vec![control, asked],
                in_streams: 0,
            }
        }
    }

    impl Socket for WebTransport {
        async fn send(&mut self, datagram: Vec<u8>) {
            let framed = [&[0], datagram.as_slice()].concat();
            if framed.len() <= self.connection.max_datagram_size().unwrap() {
                return self.connection.send_datagram(framed.into()).unwrap();
            }
            let mut start = Vec::new();
            StreamUni::WEBTRANSPORT.encode(&mut start);
            VarInt::from_u32(0).encode(&mut start);
            let mut stream = self.connection.open_uni().await.unwrap();
            stream.write_all(&start).await.unwrap();
            stream.write_all(&datagram).await.unwrap();
            stream.finish().unwrap();
        }

        async fn next(&mut self) -> Option<Vec<u8>> {
            tokio::select! {
                datagram = self.connection.read_datagram() => Some(datagram.ok()?[1..].to_vec()),
                stream = self.connection.accept_uni() => {
                    let whole = stream.ok()?.read_to_end(64 << 10).await.unwrap();
                    self.in_streams += 1;
                    Some(whole[3..].to_vec())
                }
            }
        }
    }

    struct Page<S> {
        socket: S,
        link: Link,
    }

    impl<S: Socket> Page<S> {
        async fn join(mut socket: S, token: &str) -> Self {
            let connect = Connect {
                endpoint: String::new(),
                request: request(token),
                binding: None,
                timing: Timing::default(),
            };
            let mut handshake = connect.handshake().unwrap();
            loop {
                socket.send(handshake.request_datagram()).await;
                let answer = socket.next().await.unwrap();
                match handshake.handle(&answer) {
                    HandshakeStep::Accepted(established) => {
                        let link = Link::new(&established, connect.timing, Instant::now());
                        return Self { socket, link };
                    }
                    HandshakeStep::Challenged => {}
                    other => panic!("not let in: {other:?}"),
                }
            }
        }

        async fn say(&mut self, payload: &[u8]) {
            self.link
                .send(payload, Delivery::ReliableOrdered(Lane::GAMEPLAY));
            let mut wire = Vec::new();
            self.link.transmit(Instant::now(), &mut wire);
            for datagram in wire {
                self.socket.send(datagram).await;
            }
        }

        async fn hear(&mut self) -> Result<Vec<u8>, &'static str> {
            loop {
                let now = Instant::now();
                let Some(datagram) = self.socket.next().await else {
                    return Err(self.link.ended(now).unwrap_or("the socket closed"));
                };
                if let Some(payload) = self.link.receive(&datagram, now).pop() {
                    return Ok(payload);
                }
                let mut wire = Vec::new();
                self.link.transmit(now, &mut wire);
                for datagram in wire {
                    self.socket.send(datagram).await;
                }
            }
        }
    }

    async fn joined(server: &mut UdpServer) -> (PeerId, Vec<u8>) {
        match poll_until(|| server.poll()).await {
            ServerEvent::Connected { peer, hello } => (peer, hello),
            other => panic!("not a join: {other:?}"),
        }
    }

    #[tokio::test]
    async fn page_and_udp_client_share_server() {
        let mut server = web_server(None).await;
        let mut page = Page::join(web_socket(web_stream(&server).await).await, "page").await;
        let (from_page, hello) = joined(&mut server).await;
        assert_eq!(hello, b"page");
        assert_eq!(
            server.peer_address(from_page).unwrap(),
            page.socket.get_ref().local_addr().unwrap().to_string(),
            "a page is known by its own address"
        );

        let endpoint = server.local_addr().to_string();
        let client = UdpClient::connect(Connect {
            endpoint,
            request: request("desktop"),
            binding: None,
            timing: Timing::default(),
        })
        .unwrap();
        let (from_desktop, _) = joined(&mut server).await;
        assert_ne!(from_page, from_desktop);

        page.say(b"moved").await;
        assert_eq!(
            poll_until(|| server.poll()).await,
            ServerEvent::Payload {
                peer: from_page,
                bytes: b"moved".to_vec()
            }
        );
        let whole = vec![7u8; 50_000];
        let bulk = Delivery::ReliableOrdered(Lane::BULK);
        server.send(from_page, &whole, bulk).unwrap();
        assert_eq!(page.hear().await, Ok(whole), "in pieces, put together");

        drop(page);
        assert_eq!(
            poll_until(|| server.poll()).await,
            ServerEvent::Disconnected {
                peer: from_page,
                reason: "the client disconnected".into()
            }
        );
        client
            .send(b"still here", Delivery::ReliableOrdered(Lane::GAMEPLAY))
            .unwrap();
        assert_eq!(
            poll_until(|| server.poll()).await,
            ServerEvent::Payload {
                peer: from_desktop,
                bytes: b"still here".to_vec()
            }
        );
    }

    #[tokio::test]
    async fn disconnect_notifies_page_and_closes_socket() {
        let mut server = web_server(None).await;
        let mut page = Page::join(web_socket(web_stream(&server).await).await, "page").await;
        let (peer, _) = joined(&mut server).await;
        server.disconnect(peer, "kicked");
        assert_eq!(
            page.hear().await,
            Err("the game server closed the connection")
        );
    }

    #[tokio::test]
    async fn page_joins_with_certificate_and_renewal() {
        let (issued, first) = Issued::new("renewal");
        let mut server = web_server(Some(issued.files.clone())).await;
        let stream = encrypted(&server, first.clone()).await.unwrap();
        let mut page = Page::join(web_socket(stream).await, "page").await;
        let (peer, _) = joined(&mut server).await;

        std::fs::write(&issued.files.chain, "not a certificate").unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        encrypted(&server, first.clone()).await.unwrap();

        let second = issued.renew();
        let deadline = Instant::now() + Duration::from_secs(10);
        while encrypted(&server, second.clone()).await.is_err() {
            assert!(Instant::now() < deadline, "the renewal is never served");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(encrypted(&server, first).await.is_err());

        page.say(b"still here").await;
        assert_eq!(
            poll_until(|| server.poll()).await,
            ServerEvent::Payload {
                peer,
                bytes: b"still here".to_vec()
            }
        );
    }

    #[tokio::test]
    async fn page_joins_over_web_transport() {
        let (issued, trusted) = Issued::new("transport");
        let mut server = web_server(Some(issued.files.clone())).await;
        let socket = WebTransport::open(&server, trusted).await;
        let token = "a long token ".repeat(200);
        let mut page = Page::join(socket, &token).await;
        let (peer, hello) = joined(&mut server).await;
        assert_eq!(hello, token.as_bytes());

        page.say(b"moved").await;
        assert_eq!(
            poll_until(|| server.poll()).await,
            ServerEvent::Payload {
                peer,
                bytes: b"moved".to_vec()
            }
        );
        let whole = vec![7u8; 50_000];
        let bulk = Delivery::ReliableOrdered(Lane::BULK);
        server.send(peer, &whole, bulk).unwrap();
        assert_eq!(page.hear().await, Ok(whole));
        assert_eq!(page.socket.in_streams, 0, "the protocol's own fit a packet");

        server.disconnect(peer, "kicked");
        assert_eq!(
            page.hear().await,
            Err("the game server closed the connection")
        );
    }

    #[tokio::test]
    async fn web_transport_exit_disconnects_page() {
        let (issued, trusted) = Issued::new("leaving");
        let mut server = web_server(Some(issued.files.clone())).await;
        let page = Page::join(WebTransport::open(&server, trusted).await, "page").await;
        let (peer, _) = joined(&mut server).await;
        page.socket.connection.close(0u8.into(), b"");
        assert_eq!(
            poll_until(|| server.poll()).await,
            ServerEvent::Disconnected {
                peer,
                reason: "the client disconnected".into()
            }
        );
    }

    #[tokio::test]
    async fn page_behind_proxy_has_own_address() {
        for (proxies, address) in [(&["127.0.0.1"][..], "203.0.113.7:"), (&[], "127.0.0.1:")] {
            let mut server = web_server_behind(proxies, None).await;
            let stream = web_stream(&server).await;
            let mut asked =
                tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(
                    "ws://localhost/",
                )
                .unwrap();
            asked
                .headers_mut()
                .insert("x-forwarded-for", "203.0.113.7".parse().unwrap());
            let (socket, _) = tokio_tungstenite::client_async(asked, stream)
                .await
                .unwrap();
            let _page = Page::join(socket, "page").await;
            let (peer, _) = joined(&mut server).await;
            let seen = server.peer_address(peer).unwrap();
            assert!(seen.starts_with(address), "{seen}");
        }
    }

    #[tokio::test]
    async fn unjoined_web_socket_is_closed() {
        let server = web_server(None).await;
        let mut socket = web_socket(web_stream(&server).await).await;
        let ended =
            tokio::time::timeout(Duration::from_secs(10), StreamExt::next(&mut socket)).await;
        assert!(
            matches!(ended, Ok(Some(Ok(Message::Close(_))) | None)),
            "{ended:?}"
        );
    }

    #[tokio::test]
    async fn web_sockets_are_limited() {
        let server = web_server_behind(&["127.0.0.1"], None).await;
        let mut held = Vec::new();
        for _ in 0..2 + WEB_SOCKETS_JOINING {
            held.push(web_stream(&server).await);
        }
        let mut last = web_stream(&server).await;
        assert!(is_let_go(&mut last, 5000).await);
    }

    #[tokio::test]
    async fn joined_page_releases_pending_address_slot() {
        let mut server = web_server(None).await;
        let _page = Page::join(web_socket(web_stream(&server).await).await, "page").await;
        joined(&mut server).await;
        let mut held = Vec::new();
        for _ in 0..JOINING_PER_ADDRESS {
            held.push(web_stream(&server).await);
        }
        let mut last = web_stream(&server).await;
        assert!(is_let_go(&mut last, 5000).await);
        assert!(!is_let_go(held.last_mut().unwrap(), 100).await);
    }

    async fn is_let_go(stream: &mut TcpStream, within_ms: u64) -> bool {
        let mut byte = [0u8; 1];
        let read = tokio::io::AsyncReadExt::read(stream, &mut byte);
        let ended = tokio::time::timeout(Duration::from_millis(within_ms), read).await;
        matches!(ended, Ok(Ok(0) | Err(_)))
    }

    #[tokio::test]
    async fn events_wake_owner() {
        let mut server = UdpServer::bind(
            ServerConfig {
                bind: "127.0.0.1:0".into(),
                ..ServerConfig::default()
            },
            open_server(),
        )
        .await
        .unwrap();
        let wake = Wake::new();
        server.set_wake(wake.clone());
        let endpoint = server.local_addr().to_string();
        let _client = tokio::task::spawn_blocking(move || {
            UdpClient::connect(Connect {
                endpoint,
                request: request("waker"),
                binding: None,
                timing: Default::default(),
            })
        })
        .await
        .unwrap()
        .unwrap();
        let woke = tokio::task::spawn_blocking(move || wake.wait(Duration::from_secs(10)))
            .await
            .unwrap();
        assert!(woke, "a join wakes the owner");
        assert!(matches!(server.poll(), Some(ServerEvent::Connected { .. })));
    }

    #[test]
    fn endpoint_survives_client_disconnect() {
        use std::io::{Error, ErrorKind};
        let mut failures = 0;
        for _ in 0..1_000 {
            assert!(passes(&ErrorKind::ConnectionReset.into(), &mut failures));
        }
        let broken = Error::other("the socket is gone");
        let survived = (0..1_000)
            .take_while(|_| passes(&broken, &mut failures))
            .count();
        assert!(survived < 1_000, "a broken socket ends the endpoint");
    }

    #[tokio::test]
    async fn join_refusal_reason() {
        struct Closed;
        impl JoinAuthority for Closed {
            fn authorize(
                &self,
                _request: ConnectRequest,
                _from: SocketAddr,
            ) -> Pin<Box<dyn Future<Output = Authorization> + Send>> {
                Box::pin(async {
                    Authorization::Deny {
                        code: "not_invited".into(),
                        message: "This server is private".into(),
                    }
                })
            }
        }
        let server = UdpServer::bind(
            ServerConfig {
                bind: "127.0.0.1:0".into(),
                ..ServerConfig::default()
            },
            Arc::new(Closed),
        )
        .await
        .unwrap();
        let endpoint = server.local_addr().to_string();
        let client = tokio::task::spawn_blocking(move || {
            UdpClient::connect(Connect {
                endpoint,
                request: request("x"),
                binding: None,
                timing: Default::default(),
            })
        })
        .await
        .unwrap()
        .unwrap();
        let reason = poll_until(|| match client.poll() {
            Some(asterune_net::ClientEvent::Disconnected { reason }) => Some(reason),
            _ => None,
        })
        .await;
        assert!(reason.contains("not_invited"), "{reason}");
        assert!(reason.contains("This server is private"), "{reason}");
    }
}
