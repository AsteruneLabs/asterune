use anyhow::Result;
use asterune_game_protocol::{
    ConnectRequest, HandshakeKeyPair, SecureCodec, accept_binding_key, connect_binding_proof,
};
use asterune_net::{Delivery, LinkStats};
use asterune_platform::time::{Duration, Instant};

use crate::datagram::{Connection, Timing};
use crate::handshake::{ClientHandshake, Established};

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const CONNECT_RESEND: Duration = Duration::from_millis(500);

pub struct Connect {
    pub endpoint: String,
    pub request: ConnectRequest,
    pub binding: Option<Binding>,
    pub timing: Timing,
}

#[derive(Clone)]
pub struct Binding {
    pub session_id: String,
    pub mac_key: [u8; 32],
}

impl std::fmt::Debug for Binding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Binding")
            .field("session_id", &self.session_id)
            .field("mac_key", &"<redacted>")
            .finish()
    }
}

#[derive(Debug)]
pub struct Refused {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "game server refused the connection: {} ({})",
            self.message, self.code
        )
    }
}

impl std::error::Error for Refused {}

impl Connect {
    pub(crate) fn handshake(&self) -> Result<ClientHandshake> {
        let keypair = HandshakeKeyPair::generate();
        let public_key = keypair.public_key();
        let mut request = self.request.clone();
        request.client_public_key = public_key;
        let binding = self.binding.as_ref();
        request.binding_session = binding.map(|binding| binding.session_id.clone());
        request.binding_proof = binding.map(|binding| {
            connect_binding_proof(
                &binding.mac_key,
                &binding.session_id,
                &request.join_token,
                &public_key,
            )
        });
        let accept_key = binding.map(|binding| {
            accept_binding_key(
                &binding.mac_key,
                &binding.session_id,
                &request.join_token,
                &public_key,
            )
        });
        Ok(ClientHandshake::new(&request, keypair, accept_key)?)
    }
}

pub(crate) struct Link {
    conn: Connection,
    secure: SecureCodec,
    traffic: LinkStats,
}

impl Link {
    pub(crate) fn new(established: &Established, timing: Timing, now: Instant) -> Self {
        Self {
            conn: established.connection(now).with_timing(timing),
            secure: established.codec(),
            traffic: LinkStats::default(),
        }
    }

    pub(crate) fn receive(&mut self, datagram: &[u8], now: Instant) -> Vec<Vec<u8>> {
        self.traffic.bytes_received += datagram.len() as u64;
        let rejected = self.conn.stats().packets_rejected;
        let mut payloads = self.conn.handle_datagram(datagram, now);
        self.traffic.rejected += self.conn.stats().packets_rejected - rejected;
        payloads.retain_mut(|payload| match self.secure.decode_payload(payload) {
            Ok(plain) => {
                *payload = plain;
                true
            }
            Err(_) => {
                self.traffic.rejected += 1;
                false
            }
        });
        payloads
    }

    pub(crate) fn send(&mut self, payload: &[u8], delivery: Delivery) {
        match self.secure.encode_payload(payload) {
            Ok(sealed) => {
                self.conn.send(delivery, &sealed);
            }
            Err(error) => {
                tracing::warn!(%error, bytes = payload.len(), "Message not sent")
            }
        }
    }

    pub(crate) fn transmit(&mut self, now: Instant, wire: &mut Vec<Vec<u8>>) {
        wire.clear();
        self.conn.poll_transmit(now, wire);
        self.traffic.bytes_sent += wire
            .iter()
            .map(|datagram| datagram.len() as u64)
            .sum::<u64>();
    }

    pub(crate) fn farewell(&mut self) -> Vec<u8> {
        self.conn.disconnect_datagram()
    }

    pub(crate) fn is_backlogged(&self) -> bool {
        self.conn.is_backlogged()
    }

    pub(crate) fn ended(&self, now: Instant) -> Option<&'static str> {
        if self.conn.remote_closed() {
            Some("the game server closed the connection")
        } else if self.conn.is_timed_out(now) {
            Some("the connection to the game server timed out")
        } else if self.conn.is_backlogged() {
            Some("the game server stopped acknowledging")
        } else {
            None
        }
    }

    pub(crate) fn stats(&self) -> LinkStats {
        let measured = self.conn.stats();
        LinkStats {
            rtt: measured.smoothed_rtt,
            rtt_variance: measured.rtt_variance,
            packet_loss_percent: measured.packet_loss_percent(),
            retransmission_percent: if measured.reliable_transmissions == 0 {
                0.0
            } else {
                measured.retransmissions as f32 / measured.reliable_transmissions as f32 * 100.0
            },
            unacked_payloads: measured
                .reliable_transmissions
                .saturating_sub(measured.reliable_acked),
            ..self.traffic
        }
    }
}

#[cfg(any(target_family = "wasm", test))]
pub(crate) fn page_addresses(endpoint: &str, page_is_secure: bool) -> (String, Option<String>) {
    if endpoint.starts_with("ws://") || endpoint.starts_with("wss://") {
        return (endpoint.to_owned(), None);
    }
    let (at, named) = match endpoint.strip_prefix("https://") {
        Some(at) => (at.trim_end_matches('/'), true),
        None => (endpoint, false),
    };
    let host = at.rsplit_once(':').map_or(at, |(host, _)| host);
    let own_machine = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    if named || (page_is_secure && !own_machine) {
        (format!("wss://{at}/"), Some(format!("https://{at}/")))
    } else {
        (format!("ws://{at}/"), None)
    }
}

#[cfg(test)]
mod tests {
    use super::page_addresses;

    #[test]
    fn page_addresses_follow_page_security() {
        let far = "play.example.com:27015";
        let both = |at: &str| (format!("wss://{at}/"), Some(format!("https://{at}/")));
        let plain = |at: &str| (format!("ws://{at}/"), None);
        for (endpoint, secure, addresses) in [
            (far, true, both(far)),
            (far, false, plain(far)),
            ("localhost:27015", true, plain("localhost:27015")),
            ("[::1]:27015", true, plain("[::1]:27015")),
            ("https://localhost:27015", false, both("localhost:27015")),
            (
                "wss://example.com/game",
                true,
                ("wss://example.com/game".to_owned(), None),
            ),
        ] {
            assert_eq!(page_addresses(endpoint, secure), addresses, "{endpoint}");
        }
    }
}
