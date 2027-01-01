use asterune_platform::time::{Duration, Instant};
use std::collections::HashMap;

pub use asterune_game_protocol::constants::TIMEOUT;
use asterune_game_protocol::constants::{KEEPALIVE, RTO};
use asterune_game_protocol::security::{PacketKeys, ReplayWindow, SESSION_KEY_BYTES, aead_nonce};
pub use asterune_net::MAX_PAYLOAD as MAX_FRAGMENT;
use asterune_net::{Delivery, Lane};
use chacha20poly1305::aead::{AeadInOut, KeyInit as _};
use chacha20poly1305::{ChaCha20Poly1305, Key, Tag};

pub const MAGIC: u8 = 0xA5;
pub const TRANSPORT_VERSION: u8 = 3;

const LANES: usize = Lane::COUNT as usize;

mod kind {
    pub const CONNECT_REQUEST: u8 = 0;
    pub const CONNECT_ACCEPT: u8 = 1;
    pub const CONNECT_DENY: u8 = 2;
    pub const DISCONNECT: u8 = 3;
    pub const RELIABLE: u8 = 4;
    pub const ACK: u8 = 5;
    pub const UNRELIABLE: u8 = 6;
    pub const KEEPALIVE: u8 = 7;
    pub const CONNECT_CHALLENGE: u8 = 8;
}

pub const CONNECT_COOKIE_BYTES: usize = 16;

pub const PACKET_AUTH_OVERHEAD: usize = PACKET_NUMBER_BYTES + PACKET_TAG_BYTES;
const PACKET_NUMBER_BYTES: usize = 8;
const PACKET_TAG_BYTES: usize = 16;
const HEADER_BYTES: usize = 3;

#[derive(Debug, PartialEq)]
pub enum Packet<'a> {
    ConnectRequest {
        cookie: Option<[u8; CONNECT_COOKIE_BYTES]>,
        payload: &'a [u8],
    },
    ConnectChallenge([u8; CONNECT_COOKIE_BYTES]),
    ConnectAccept(&'a [u8]),
    ConnectDeny(&'a [u8]),
    Session(SessionKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Disconnect,
    Reliable,
    Ack,
    Unreliable,
    Keepalive,
}

#[derive(Debug, PartialEq)]
enum SessionPacket<'a> {
    Disconnect,
    Reliable {
        seq: u16,
        lane: u8,
        message_id: u16,
        frag_index: u8,
        frag_count: u8,
        payload: &'a [u8],
    },
    Ack {
        latest: u16,
        bits: u32,
    },
    Unreliable {
        lane: u8,
        sequenced: bool,
        seq: u16,
        payload: &'a [u8],
    },
    Keepalive,
}

pub fn parse(data: &[u8]) -> Option<Packet<'_>> {
    if data.len() < HEADER_BYTES || data[0] != MAGIC || data[1] != TRANSPORT_VERSION {
        return None;
    }
    let body = &data[HEADER_BYTES..];
    Some(match data[2] {
        kind::CONNECT_REQUEST => {
            let (&flag, rest) = body.split_first()?;
            match flag {
                0 => Packet::ConnectRequest {
                    cookie: None,
                    payload: rest,
                },
                1 if rest.len() >= CONNECT_COOKIE_BYTES => Packet::ConnectRequest {
                    cookie: Some(rest[..CONNECT_COOKIE_BYTES].try_into().ok()?),
                    payload: &rest[CONNECT_COOKIE_BYTES..],
                },
                _ => return None,
            }
        }
        kind::CONNECT_CHALLENGE => Packet::ConnectChallenge(body.try_into().ok()?),
        kind::CONNECT_ACCEPT => Packet::ConnectAccept(body),
        kind::CONNECT_DENY => Packet::ConnectDeny(body),
        kind::DISCONNECT => Packet::Session(SessionKind::Disconnect),
        kind::RELIABLE => Packet::Session(SessionKind::Reliable),
        kind::ACK => Packet::Session(SessionKind::Ack),
        kind::UNRELIABLE => Packet::Session(SessionKind::Unreliable),
        kind::KEEPALIVE => Packet::Session(SessionKind::Keepalive),
        _ => return None,
    })
}

fn parse_session(kind: u8, body: &[u8]) -> Option<SessionPacket<'_>> {
    Some(match kind {
        kind::DISCONNECT => SessionPacket::Disconnect,
        kind::RELIABLE => {
            if body.len() < RELIABLE_HEADER_BYTES {
                return None;
            }
            SessionPacket::Reliable {
                seq: u16::from_le_bytes([body[0], body[1]]),
                lane: body[2],
                message_id: u16::from_le_bytes([body[3], body[4]]),
                frag_index: body[5],
                frag_count: body[6],
                payload: &body[RELIABLE_HEADER_BYTES..],
            }
        }
        kind::ACK => {
            if body.len() < 6 {
                return None;
            }
            SessionPacket::Ack {
                latest: u16::from_le_bytes([body[0], body[1]]),
                bits: u32::from_le_bytes([body[2], body[3], body[4], body[5]]),
            }
        }
        kind::UNRELIABLE => {
            if body.len() < UNRELIABLE_HEADER_BYTES {
                return None;
            }
            SessionPacket::Unreliable {
                lane: body[0],
                sequenced: body[1] & UNRELIABLE_SEQUENCED != 0,
                seq: u16::from_le_bytes([body[2], body[3]]),
                payload: &body[UNRELIABLE_HEADER_BYTES..],
            }
        }
        kind::KEEPALIVE => SessionPacket::Keepalive,
        _ => return None,
    })
}

const RELIABLE_HEADER_BYTES: usize = 7;
const UNRELIABLE_HEADER_BYTES: usize = 4;
const UNRELIABLE_SEQUENCED: u8 = 1;

fn frame(kind: u8, capacity: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(HEADER_BYTES + capacity);
    data.extend_from_slice(&[MAGIC, TRANSPORT_VERSION, kind]);
    data
}

pub fn connect_request_datagram(
    cookie: Option<&[u8; CONNECT_COOKIE_BYTES]>,
    payload: &[u8],
) -> Vec<u8> {
    let mut data = frame(
        kind::CONNECT_REQUEST,
        1 + CONNECT_COOKIE_BYTES + payload.len(),
    );
    match cookie {
        Some(cookie) => {
            data.push(1);
            data.extend_from_slice(cookie);
        }
        None => data.push(0),
    }
    data.extend_from_slice(payload);
    data
}

pub fn connect_challenge_datagram(cookie: &[u8; CONNECT_COOKIE_BYTES]) -> Vec<u8> {
    let mut data = frame(kind::CONNECT_CHALLENGE, CONNECT_COOKIE_BYTES);
    data.extend_from_slice(cookie);
    data
}

pub fn connect_accept_datagram(payload: &[u8]) -> Vec<u8> {
    let mut data = frame(kind::CONNECT_ACCEPT, payload.len());
    data.extend_from_slice(payload);
    data
}

pub fn connect_deny_datagram(payload: &[u8]) -> Vec<u8> {
    let mut data = frame(kind::CONNECT_DENY, payload.len());
    data.extend_from_slice(payload);
    data
}

pub struct ConnectCookie {
    key: [u8; SESSION_KEY_BYTES],
}

impl ConnectCookie {
    const BUCKET_SECONDS: u64 = 30;

    pub fn new(key: [u8; SESSION_KEY_BYTES]) -> Self {
        Self { key }
    }

    pub fn generate() -> Self {
        let mut key = [0u8; SESSION_KEY_BYTES];
        getrandom::fill(&mut key).expect("system CSPRNG is unavailable");
        Self::new(key)
    }

    pub fn mint(
        &self,
        addr: &std::net::SocketAddr,
        now_unix_seconds: u64,
    ) -> [u8; CONNECT_COOKIE_BYTES] {
        self.mint_for_bucket(addr, now_unix_seconds / Self::BUCKET_SECONDS)
    }

    pub fn verify(
        &self,
        addr: &std::net::SocketAddr,
        cookie: &[u8; CONNECT_COOKIE_BYTES],
        now_unix_seconds: u64,
    ) -> bool {
        use subtle_eq::ct_eq;
        let bucket = now_unix_seconds / Self::BUCKET_SECONDS;
        ct_eq(&self.mint_for_bucket(addr, bucket), cookie)
            || (bucket > 0 && ct_eq(&self.mint_for_bucket(addr, bucket - 1), cookie))
    }

    fn mint_for_bucket(
        &self,
        addr: &std::net::SocketAddr,
        bucket: u64,
    ) -> [u8; CONNECT_COOKIE_BYTES] {
        use hmac::{Hmac, KeyInit, Mac};
        use sha2::Sha256;
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key)
            .expect("HMAC accepts a 32-byte key");
        mac.update(b"asterune-p1000-connect-cookie-v1\0");
        match addr.ip() {
            std::net::IpAddr::V4(ip) => {
                mac.update(&[4]);
                mac.update(&ip.octets());
            }
            std::net::IpAddr::V6(ip) => {
                mac.update(&[6]);
                mac.update(&ip.octets());
            }
        }
        mac.update(&addr.port().to_le_bytes());
        mac.update(&bucket.to_le_bytes());
        let tag = mac.finalize().into_bytes();
        tag[..CONNECT_COOKIE_BYTES]
            .try_into()
            .expect("a SHA-256 tag is longer than a cookie")
    }
}

mod subtle_eq {
    pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

fn seq_newer(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

struct OutFragment {
    lane: u8,
    message_id: u16,
    frag_index: u8,
    frag_count: u8,
    payload: Vec<u8>,
    seq: u16,
    last_sent: Option<Instant>,
    transmissions: u32,
}

struct InboundMessage {
    fragments: Vec<Option<Vec<u8>>>,
    received: usize,
    bytes: usize,
}

pub const MAX_INBOUND_LEAD: u16 = 1024;

pub const MAX_OUTSTANDING_MESSAGES: u16 = 16 * 1024;

pub const MAX_INBOUND_BYTES: usize = 4 * 1024 * 1024;

pub const MAX_PROTOCOL_VIOLATIONS: u32 = 64;

pub const SEND_WINDOW: usize = 256;

pub const MAX_UNACKED_BYTES: usize = 8 * 1024 * 1024;

pub const MAX_UNRELIABLE_QUEUE: usize = 512;

pub const MAX_RTO: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Accepted {
    Yes,
    NoRoom,
    Malformed,
}

struct PacketAuth {
    send_cipher: ChaCha20Poly1305,
    recv_cipher: ChaCha20Poly1305,
    next_packet: u64,
    replay: ReplayWindow,
}

impl PacketAuth {
    fn new(send_key: [u8; SESSION_KEY_BYTES], recv_key: [u8; SESSION_KEY_BYTES]) -> Self {
        Self {
            send_cipher: ChaCha20Poly1305::new(&Key::from(send_key)),
            recv_cipher: ChaCha20Poly1305::new(&Key::from(recv_key)),
            next_packet: 1,
            replay: ReplayWindow::default(),
        }
    }

    fn seal(&mut self, mut datagram: Vec<u8>) -> Vec<u8> {
        let number = self.next_packet;
        self.next_packet = self.next_packet.wrapping_add(1).max(1);
        datagram.splice(HEADER_BYTES..HEADER_BYTES, number.to_le_bytes());
        let tag = self
            .send_cipher
            .encrypt_inout_detached(&aead_nonce(number), &datagram, (&mut [][..]).into())
            .expect("sealing an empty plaintext cannot fail");
        datagram.extend_from_slice(&tag);
        datagram
    }

    fn open<'a>(&mut self, datagram: &'a [u8]) -> Option<&'a [u8]> {
        if datagram.len() < HEADER_BYTES + PACKET_AUTH_OVERHEAD {
            return None;
        }
        let (authenticated, tag) = datagram.split_at(datagram.len() - PACKET_TAG_BYTES);
        let number = u64::from_le_bytes(
            authenticated[HEADER_BYTES..HEADER_BYTES + PACKET_NUMBER_BYTES]
                .try_into()
                .expect("length checked above"),
        );
        self.recv_cipher
            .decrypt_inout_detached(
                &aead_nonce(number),
                authenticated,
                (&mut [][..]).into(),
                &Tag::try_from(tag).expect("length checked above"),
            )
            .ok()?;
        if !self.replay.accept(number) {
            return None;
        }
        Some(&authenticated[HEADER_BYTES + PACKET_NUMBER_BYTES..])
    }
}

#[derive(Default)]
struct LaneState {
    next_message_id: u16,
    next_deliver: u16,
    inbound: HashMap<u16, InboundMessage>,
    next_unreliable_seq: u16,
    newest_unreliable_in: Option<u16>,
}

pub struct Connection {
    auth: PacketAuth,
    lanes: [LaneState; LANES],
    next_seq: u16,
    unacked: Vec<OutFragment>,
    unacked_bytes: usize,
    recv_latest: Option<u16>,
    received_unacked: Vec<u16>,
    unreliable_queue: Vec<Vec<u8>>,
    last_recv: Instant,
    last_send: Instant,
    remote_closed: bool,
    inbound_bytes: usize,
    stats: ConnectionStats,
    timing: Timing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConnectionStats {
    pub reliable_transmissions: u64,
    pub retransmissions: u64,
    pub reliable_acked: u64,
    pub smoothed_rtt: Option<Duration>,
    pub rtt_variance: Duration,
    pub fragments_refused: u64,
    pub protocol_violations: u32,
    pub packets_rejected: u64,
    pub packets_received: u64,
    pub packets_lost: u64,
    pub unreliable_refused: u64,
    pub unreliable_stale: u64,
}

impl ConnectionStats {
    pub fn packet_loss_percent(&self) -> f32 {
        let sent = self.packets_received + self.packets_lost;
        if sent == 0 {
            0.0
        } else {
            self.packets_lost as f32 / sent as f32 * 100.0
        }
    }

    pub fn rto(&self) -> Duration {
        match self.smoothed_rtt {
            Some(srtt) => (srtt + self.rtt_variance * 4).clamp(RTO, MAX_RTO),
            None => RTO,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub timeout: Duration,
    pub keepalive: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            timeout: TIMEOUT,
            keepalive: KEEPALIVE,
        }
    }
}

impl Timing {
    #[must_use]
    pub fn sane(timeout: Duration, keepalive: Duration) -> Self {
        let timeout = timeout.clamp(Duration::from_secs(1), Duration::from_secs(600));
        let keepalive = keepalive.clamp(Duration::from_millis(50), timeout / 3);
        Self { timeout, keepalive }
    }
}

impl Connection {
    pub fn client(now: Instant, keys: PacketKeys) -> Self {
        Self::new(
            now,
            PacketAuth::new(keys.client_to_server, keys.server_to_client),
        )
    }

    pub fn server(now: Instant, keys: PacketKeys) -> Self {
        Self::new(
            now,
            PacketAuth::new(keys.server_to_client, keys.client_to_server),
        )
    }

    #[must_use]
    pub fn with_timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    fn new(now: Instant, auth: PacketAuth) -> Self {
        Self {
            timing: Timing::default(),
            auth,
            lanes: std::array::from_fn(|_| LaneState::default()),
            next_seq: 0,
            unacked: Vec::new(),
            unacked_bytes: 0,
            recv_latest: None,
            received_unacked: Vec::new(),
            unreliable_queue: Vec::new(),
            last_recv: now,
            last_send: now,
            remote_closed: false,
            inbound_bytes: 0,
            stats: ConnectionStats::default(),
        }
    }

    pub fn send(&mut self, delivery: Delivery, payload: &[u8]) -> bool {
        match delivery {
            Delivery::ReliableOrdered(lane) => {
                self.send_reliable(lane, payload);
                true
            }
            Delivery::UnreliableSequenced(lane) => self.send_unreliable(lane, true, payload),
            Delivery::Unreliable(lane) => self.send_unreliable(lane, false, payload),
        }
    }

    fn send_reliable(&mut self, lane: Lane, payload: &[u8]) {
        let chunks: Vec<&[u8]> = if payload.is_empty() {
            vec![&[]]
        } else {
            payload.chunks(MAX_FRAGMENT).collect()
        };
        if chunks.len() > u8::MAX as usize {
            tracing::warn!(
                bytes = payload.len(),
                "Reliable message exceeds the fragment limit; not sent"
            );
            return;
        }
        let state = &mut self.lanes[lane.index() as usize];
        let message_id = state.next_message_id;
        state.next_message_id = state.next_message_id.wrapping_add(1);
        let frag_count = chunks.len() as u8;
        for (index, chunk) in chunks.into_iter().enumerate() {
            self.unacked_bytes += chunk.len();
            self.unacked.push(OutFragment {
                lane: lane.index(),
                message_id,
                frag_index: index as u8,
                frag_count,
                payload: chunk.to_vec(),
                seq: 0,
                last_sent: None,
                transmissions: 0,
            });
        }
    }

    fn send_unreliable(&mut self, lane: Lane, sequenced: bool, payload: &[u8]) -> bool {
        if payload.len() > MAX_FRAGMENT {
            self.stats.unreliable_refused += 1;
            return false;
        }
        let state = &mut self.lanes[lane.index() as usize];
        let seq = state.next_unreliable_seq;
        state.next_unreliable_seq = state.next_unreliable_seq.wrapping_add(1);
        let mut data = frame(kind::UNRELIABLE, UNRELIABLE_HEADER_BYTES + payload.len());
        data.push(lane.index());
        data.push(if sequenced { UNRELIABLE_SEQUENCED } else { 0 });
        data.extend_from_slice(&seq.to_le_bytes());
        data.extend_from_slice(payload);
        if self.unreliable_queue.len() >= MAX_UNRELIABLE_QUEUE {
            self.unreliable_queue.remove(0);
        }
        self.unreliable_queue.push(data);
        true
    }

    pub fn disconnect_datagram(&mut self) -> Vec<u8> {
        self.auth.seal(frame(kind::DISCONNECT, 0))
    }

    fn outstanding_messages(&self) -> u16 {
        let mut oldest: [Option<u16>; LANES] = [None; LANES];
        for fragment in &self.unacked {
            let lane = fragment.lane as usize;
            let next = self.lanes[lane].next_message_id;
            let behind = next.wrapping_sub(fragment.message_id);
            if oldest[lane].is_none_or(|worst| behind > worst) {
                oldest[lane] = Some(behind);
            }
        }
        oldest.into_iter().flatten().max().unwrap_or(0)
    }

    pub fn is_backlogged(&self) -> bool {
        self.unacked_bytes > MAX_UNACKED_BYTES
            || self.outstanding_messages() >= MAX_OUTSTANDING_MESSAGES
    }

    pub fn remote_closed(&self) -> bool {
        self.remote_closed
    }

    pub fn is_timed_out(&self, now: Instant) -> bool {
        now.duration_since(self.last_recv) > self.timing.timeout
    }

    pub fn stats(&self) -> ConnectionStats {
        self.stats
    }

    pub fn handle_datagram(&mut self, data: &[u8], now: Instant) -> Vec<Vec<u8>> {
        if !matches!(parse(data), Some(Packet::Session(_))) {
            return Vec::new();
        }
        let Some(body) = self.auth.open(data) else {
            self.stats.packets_rejected += 1;
            return Vec::new();
        };
        self.stats.packets_received += 1;
        self.stats.packets_lost = self
            .auth
            .replay
            .highest()
            .saturating_sub(self.auth.replay.accepted());
        let Some(packet) = parse_session(data[2], body) else {
            self.note_violation();
            return Vec::new();
        };
        self.last_recv = now;
        match packet {
            SessionPacket::Reliable {
                seq,
                lane,
                message_id,
                frag_index,
                frag_count,
                payload,
            } => {
                let Some(lane) = Lane::new(lane) else {
                    self.note_violation();
                    return Vec::new();
                };
                match self.accept_fragment(lane, message_id, frag_index, frag_count, payload) {
                    Accepted::Yes => self.note_received_seq(seq),
                    Accepted::NoRoom => self.stats.fragments_refused += 1,
                    Accepted::Malformed => self.note_violation(),
                }
                self.drain_deliverable(lane)
            }
            SessionPacket::Ack { latest, bits } => {
                self.handle_ack(latest, bits, now);
                Vec::new()
            }
            SessionPacket::Unreliable {
                lane,
                sequenced,
                seq,
                payload,
            } => {
                let Some(lane) = Lane::new(lane) else {
                    self.note_violation();
                    return Vec::new();
                };
                let state = &mut self.lanes[lane.index() as usize];
                if sequenced {
                    if state
                        .newest_unreliable_in
                        .is_some_and(|newest| !seq_newer(seq, newest))
                    {
                        self.stats.unreliable_stale += 1;
                        return Vec::new();
                    }
                    state.newest_unreliable_in = Some(seq);
                }
                vec![payload.to_vec()]
            }
            SessionPacket::Disconnect => {
                self.remote_closed = true;
                Vec::new()
            }
            SessionPacket::Keepalive => Vec::new(),
        }
    }

    fn note_violation(&mut self) {
        self.stats.protocol_violations = self.stats.protocol_violations.saturating_add(1);
        if self.stats.protocol_violations >= MAX_PROTOCOL_VIOLATIONS {
            self.remote_closed = true;
        }
    }

    pub fn poll_transmit(&mut self, now: Instant, out: &mut Vec<Vec<u8>>) {
        let rto = self.stats.rto();
        let mut plain: Vec<Vec<u8>> = Vec::new();
        let mut in_flight = self
            .unacked
            .iter()
            .filter(|fragment| fragment.last_sent.is_some())
            .count();
        for fragment in &mut self.unacked {
            let due = match fragment.last_sent {
                None if in_flight >= SEND_WINDOW => break,
                None => {
                    in_flight += 1;
                    true
                }
                Some(at) => {
                    let wait = rto
                        .saturating_mul(1u32 << fragment.transmissions.saturating_sub(1).min(8))
                        .min(MAX_RTO);
                    now.duration_since(at) >= wait
                }
            };
            if !due {
                continue;
            }
            if fragment.transmissions > 0 {
                self.stats.retransmissions += 1;
            }
            fragment.transmissions += 1;
            self.stats.reliable_transmissions += 1;
            fragment.seq = self.next_seq;
            self.next_seq = self.next_seq.wrapping_add(1);
            fragment.last_sent = Some(now);
            let mut data = frame(
                kind::RELIABLE,
                RELIABLE_HEADER_BYTES + fragment.payload.len(),
            );
            data.extend_from_slice(&fragment.seq.to_le_bytes());
            data.push(fragment.lane);
            data.extend_from_slice(&fragment.message_id.to_le_bytes());
            data.push(fragment.frag_index);
            data.push(fragment.frag_count);
            data.extend_from_slice(&fragment.payload);
            plain.push(data);
        }

        self.ack_datagrams(&mut plain);

        plain.append(&mut self.unreliable_queue);

        if plain.is_empty() && now.duration_since(self.last_send) >= self.timing.keepalive {
            plain.push(frame(kind::KEEPALIVE, 0));
        }
        if !plain.is_empty() {
            self.last_send = now;
        }
        out.extend(plain.into_iter().map(|datagram| self.auth.seal(datagram)));
    }

    fn note_received_seq(&mut self, seq: u16) {
        match self.recv_latest {
            Some(latest) if !seq_newer(seq, latest) => {}
            _ => self.recv_latest = Some(seq),
        }
        self.received_unacked.push(seq);
    }

    fn ack_datagrams(&mut self, out: &mut Vec<Vec<u8>>) {
        let Some(latest) = self.recv_latest else {
            self.received_unacked.clear();
            return;
        };
        if self.received_unacked.is_empty() {
            return;
        }
        let mut seqs = std::mem::take(&mut self.received_unacked);
        seqs.sort_unstable_by_key(|seq| latest.wrapping_sub(*seq));
        seqs.dedup();
        let ack = |latest: u16, bits: u32| {
            let mut data = frame(kind::ACK, 6);
            data.extend_from_slice(&latest.to_le_bytes());
            data.extend_from_slice(&bits.to_le_bytes());
            data
        };
        let mut window: Option<(u16, u32)> = None;
        for seq in seqs {
            match &mut window {
                Some((newest, bits)) => {
                    let distance = newest.wrapping_sub(seq) as u32;
                    if (1..=32).contains(&distance) {
                        *bits |= 1u32 << (distance - 1);
                    } else {
                        out.push(ack(*newest, *bits));
                        window = Some((seq, 0));
                    }
                }
                None => window = Some((seq, 0)),
            }
        }
        if let Some((newest, bits)) = window {
            out.push(ack(newest, bits));
        }
    }

    fn handle_ack(&mut self, latest: u16, bits: u32, now: Instant) {
        let acked = |seq: u16| -> bool {
            if seq == latest {
                return true;
            }
            let distance = latest.wrapping_sub(seq) as u32;
            (1..=32).contains(&distance) && bits & (1u32 << (distance - 1)) != 0
        };
        self.unacked.retain(|fragment| {
            let acknowledged = fragment.last_sent.is_some() && acked(fragment.seq);
            if acknowledged {
                self.stats.reliable_acked += 1;
                self.unacked_bytes -= fragment.payload.len();
                if fragment.transmissions == 1
                    && let Some(sent) = fragment.last_sent
                {
                    let sample = now.saturating_duration_since(sent);
                    self.stats.smoothed_rtt = Some(match self.stats.smoothed_rtt {
                        Some(previous) => {
                            let deviation = previous.abs_diff(sample);
                            self.stats.rtt_variance =
                                self.stats.rtt_variance.mul_f32(0.75) + deviation.mul_f32(0.25);
                            previous.mul_f32(0.875) + sample.mul_f32(0.125)
                        }
                        None => {
                            self.stats.rtt_variance = sample / 2;
                            sample
                        }
                    });
                }
            }
            !acknowledged
        });
    }

    fn accept_fragment(
        &mut self,
        lane: Lane,
        message_id: u16,
        frag_index: u8,
        frag_count: u8,
        payload: &[u8],
    ) -> Accepted {
        let next_deliver = self.lanes[lane.index() as usize].next_deliver;
        let behind = next_deliver.wrapping_sub(message_id);
        if (1..=MAX_OUTSTANDING_MESSAGES).contains(&behind) {
            return Accepted::Yes;
        }
        if frag_count == 0 || frag_index >= frag_count || payload.len() > MAX_FRAGMENT {
            return Accepted::Malformed;
        }
        if message_id.wrapping_sub(next_deliver) >= MAX_INBOUND_LEAD {
            return Accepted::NoRoom;
        }
        let over_budget = self.inbound_bytes + payload.len() > MAX_INBOUND_BYTES;
        let entry = match self.lanes[lane.index() as usize].inbound.entry(message_id) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                let entry = entry.into_mut();
                if entry.fragments.len() != frag_count as usize {
                    return Accepted::Malformed;
                }
                if entry.fragments[frag_index as usize].is_some() {
                    return Accepted::Yes;
                }
                if over_budget {
                    return Accepted::NoRoom;
                }
                entry
            }
            std::collections::hash_map::Entry::Vacant(vacant) => {
                if over_budget {
                    return Accepted::NoRoom;
                }
                vacant.insert(InboundMessage {
                    fragments: vec![None; frag_count as usize],
                    received: 0,
                    bytes: 0,
                })
            }
        };
        entry.fragments[frag_index as usize] = Some(payload.to_vec());
        entry.received += 1;
        entry.bytes += payload.len();
        self.inbound_bytes += payload.len();
        Accepted::Yes
    }

    fn drain_deliverable(&mut self, lane: Lane) -> Vec<Vec<u8>> {
        let mut delivered = Vec::new();
        let state = &mut self.lanes[lane.index() as usize];
        while let Some(message) = state.inbound.get(&state.next_deliver) {
            if message.received != message.fragments.len() {
                break;
            }
            let message = state.inbound.remove(&state.next_deliver).unwrap();
            self.inbound_bytes -= message.bytes;
            let mut payload = Vec::new();
            for fragment in message.fragments {
                payload.extend_from_slice(&fragment.unwrap());
            }
            delivered.push(payload);
            state.next_deliver = state.next_deliver.wrapping_add(1);
        }
        delivered
    }
}

#[cfg(test)]
impl Connection {
    fn seal_raw(&mut self, datagram: Vec<u8>) -> Vec<u8> {
        self.auth.seal(datagram)
    }
}

#[cfg(test)]
mod tests;
