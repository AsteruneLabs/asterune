use std::collections::{HashSet, VecDeque};

use chacha20poly1305::aead::{Aead, AeadInOut, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

pub use crate::constants::INTEGRITY_REPLAY_CACHE;

pub const SESSION_KEY_BYTES: usize = 32;
pub const HANDSHAKE_PUBLIC_KEY_BYTES: usize = 32;
pub const AEAD_TAG_BYTES: usize = 16;
const AEAD_NONCE_BYTES: usize = 12;
const NONCE_PREFIX_BYTES: usize = 8;

pub const SECURE_MAX_PAYLOAD_BYTES: usize = 256 * 1024;
pub const SECURE_MAX_RECORD_BYTES: usize =
    SECURE_MAX_PAYLOAD_BYTES + AEAD_TAG_BYTES + NONCE_PREFIX_BYTES + 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionKeys {
    pub client_to_server: [u8; SESSION_KEY_BYTES],
    pub server_to_client: [u8; SESSION_KEY_BYTES],
    pub packet: PacketKeys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketKeys {
    pub client_to_server: [u8; SESSION_KEY_BYTES],
    pub server_to_client: [u8; SESSION_KEY_BYTES],
}

impl SessionKeys {
    pub fn from_shared_secret(shared: &[u8]) -> Self {
        Self {
            client_to_server: derive_session_key(shared, b"asterune-p1000-c2s"),
            server_to_client: derive_session_key(shared, b"asterune-p1000-s2c"),
            packet: PacketKeys {
                client_to_server: derive_session_key(shared, b"asterune-p1000-c2s-packet"),
                server_to_client: derive_session_key(shared, b"asterune-p1000-s2c-packet"),
            },
        }
    }
}

pub struct HandshakeKeyPair {
    secret: StaticSecret,
    public: [u8; HANDSHAKE_PUBLIC_KEY_BYTES],
}

impl HandshakeKeyPair {
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("system CSPRNG is unavailable");
        Self::from_secret_bytes(seed)
    }

    fn from_secret_bytes(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    pub fn public_key(&self) -> [u8; HANDSHAKE_PUBLIC_KEY_BYTES] {
        self.public
    }

    pub fn derive_session(&self, peer_public: [u8; HANDSHAKE_PUBLIC_KEY_BYTES]) -> SessionKeys {
        let shared = self.secret.diffie_hellman(&PublicKey::from(peer_public));
        SessionKeys::from_shared_secret(shared.as_bytes())
    }
}

#[derive(Debug)]
pub enum SecureError {
    Codec(bincode::Error),
    NotAuthentic,
    Replay,
    PayloadTooLarge,
}

impl std::fmt::Display for SecureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Codec(error) => write!(f, "{error}"),
            Self::NotAuthentic => f.write_str("message authentication failed"),
            Self::Replay => f.write_str("message nonce was replayed"),
            Self::PayloadTooLarge => f.write_str("message payload is too large"),
        }
    }
}

impl std::error::Error for SecureError {}

impl From<bincode::Error> for SecureError {
    fn from(error: bincode::Error) -> Self {
        Self::Codec(error)
    }
}

#[derive(Clone)]
pub struct SecureCodec {
    send_cipher: ChaCha20Poly1305,
    recv_cipher: ChaCha20Poly1305,
    next_nonce: u64,
    replay: ReplayWindow,
}

#[derive(Clone, Debug, Default)]
pub struct ReplayWindow {
    seen: HashSet<u64>,
    order: VecDeque<u64>,
    highest: u64,
    accepted: u64,
}

impl ReplayWindow {
    pub fn accept(&mut self, counter: u64) -> bool {
        if counter == 0 {
            return false;
        }
        if self.highest != 0
            && counter.saturating_add(INTEGRITY_REPLAY_CACHE as u64) <= self.highest
        {
            return false;
        }
        if !self.seen.insert(counter) {
            return false;
        }
        self.highest = self.highest.max(counter);
        self.accepted += 1;
        self.order.push_back(counter);
        while self.order.len() > INTEGRITY_REPLAY_CACHE
            || self.order.front().is_some_and(|old| {
                old.saturating_add(INTEGRITY_REPLAY_CACHE as u64) <= self.highest
            })
        {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }

    pub fn highest(&self) -> u64 {
        self.highest
    }

    pub fn accepted(&self) -> u64 {
        self.accepted
    }
}

impl SecureCodec {
    pub fn new(send_key: [u8; SESSION_KEY_BYTES], recv_key: [u8; SESSION_KEY_BYTES]) -> Self {
        Self {
            send_cipher: ChaCha20Poly1305::new(&Key::from(send_key)),
            recv_cipher: ChaCha20Poly1305::new(&Key::from(recv_key)),
            next_nonce: 1,
            replay: ReplayWindow::default(),
        }
    }

    pub fn client(keys: SessionKeys) -> Self {
        Self::new(keys.client_to_server, keys.server_to_client)
    }

    pub fn server(keys: SessionKeys) -> Self {
        Self::new(keys.server_to_client, keys.client_to_server)
    }

    pub fn encode<T: Serialize>(&mut self, message: &T) -> Result<Vec<u8>, SecureError> {
        self.encode_payload(&bincode::serialize(message)?)
    }

    pub fn encode_payload(&mut self, payload: &[u8]) -> Result<Vec<u8>, SecureError> {
        if payload.len() > SECURE_MAX_PAYLOAD_BYTES {
            return Err(SecureError::PayloadTooLarge);
        }
        let nonce = self.next_nonce;
        self.next_nonce = self.next_nonce.wrapping_add(1).max(1);
        let mut record = Vec::with_capacity(NONCE_PREFIX_BYTES + payload.len() + AEAD_TAG_BYTES);
        record.extend_from_slice(&nonce.to_le_bytes());
        record.extend_from_slice(payload);
        let tag = self
            .send_cipher
            .encrypt_inout_detached(
                &aead_nonce(nonce),
                &[],
                (&mut record[NONCE_PREFIX_BYTES..]).into(),
            )
            .map_err(|_| SecureError::NotAuthentic)?;
        record.extend_from_slice(&tag);
        Ok(record)
    }

    pub fn decode<T: DeserializeOwned>(&mut self, bytes: &[u8]) -> Result<T, SecureError> {
        bincode::deserialize(&self.decode_payload(bytes)?).map_err(Into::into)
    }

    pub fn decode_payload(&mut self, bytes: &[u8]) -> Result<Vec<u8>, SecureError> {
        if bytes.len() > SECURE_MAX_RECORD_BYTES {
            return Err(SecureError::PayloadTooLarge);
        }
        if bytes.len() < NONCE_PREFIX_BYTES + AEAD_TAG_BYTES {
            return Err(SecureError::NotAuthentic);
        }
        let mut nonce_bytes = [0u8; NONCE_PREFIX_BYTES];
        nonce_bytes.copy_from_slice(&bytes[..NONCE_PREFIX_BYTES]);
        let nonce = u64::from_le_bytes(nonce_bytes);
        let payload = self
            .recv_cipher
            .decrypt(&aead_nonce(nonce), &bytes[NONCE_PREFIX_BYTES..])
            .map_err(|_| SecureError::NotAuthentic)?;
        if payload.len() > SECURE_MAX_PAYLOAD_BYTES {
            return Err(SecureError::PayloadTooLarge);
        }
        if !self.replay.accept(nonce) {
            return Err(SecureError::Replay);
        }
        Ok(payload)
    }
}

impl std::fmt::Debug for SecureCodec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecureCodec")
            .field("next_nonce", &self.next_nonce)
            .field("recv_highest", &self.replay.highest())
            .finish_non_exhaustive()
    }
}

pub fn aead_nonce(counter: u64) -> Nonce {
    let mut nonce = [0u8; AEAD_NONCE_BYTES];
    nonce[..NONCE_PREFIX_BYTES].copy_from_slice(&counter.to_le_bytes());
    Nonce::from(nonce)
}

fn derive_session_key(shared: &[u8], label: &[u8]) -> [u8; SESSION_KEY_BYTES] {
    let hk = Hkdf::<Sha256>::new(Some(b"asterune-p1000-session-v20"), shared);
    let mut okm = [0u8; SESSION_KEY_BYTES];
    hk.expand(label, &mut okm)
        .expect("HKDF expand of one key block is always valid");
    okm
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replication::{RemoteInvocation, RemoteValue, SchemaManifest};

    fn agree(client_seed: u8, server_seed: u8) -> SessionKeys {
        let client = HandshakeKeyPair::from_secret_bytes([client_seed; 32]);
        let server = HandshakeKeyPair::from_secret_bytes([server_seed; 32]);
        let client_keys = client.derive_session(server.public_key());
        let server_keys = server.derive_session(client.public_key());
        assert_eq!(client_keys, server_keys, "both sides derive the same keys");
        client_keys
    }

    fn handshake(client_seed: u8, server_seed: u8) -> (SecureCodec, SecureCodec) {
        let keys = agree(client_seed, server_seed);
        (SecureCodec::client(keys), SecureCodec::server(keys))
    }

    #[test]
    fn key_exchange_derives_shared_key() {
        let client = HandshakeKeyPair::from_secret_bytes([7u8; 32]);
        let server = HandshakeKeyPair::from_secret_bytes([9u8; 32]);
        let keys = client.derive_session(server.public_key());
        assert_ne!(keys.client_to_server, client.public_key());
        assert_ne!(keys.client_to_server, server.public_key());
        assert_eq!(keys, server.derive_session(client.public_key()));
        let intruder = HandshakeKeyPair::from_secret_bytes([13u8; 32]);
        assert_ne!(keys, client.derive_session(intruder.public_key()));
    }

    #[test]
    fn secure_codec_rejects_tampering() {
        let (mut client, mut server) = handshake(0x12, 0x34);
        let invocation = RemoteInvocation {
            instance_id: 99,
            event_id: SchemaManifest::default().event_id("OnServerEvent").unwrap(),
            call_id: 0,
            arguments: vec![RemoteValue::Number(12.0)],
        };
        let record = client.encode(&invocation).unwrap();
        let plaintext = bincode::serialize(&invocation).unwrap();
        assert!(
            !record
                .windows(plaintext.len())
                .any(|w| w == plaintext.as_slice()),
            "payload must be encrypted, not plaintext on the wire"
        );
        let decoded: RemoteInvocation = server.decode(&record).unwrap();
        assert_eq!(decoded, invocation);

        let mut tampered = record.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x40;
        assert!(matches!(
            server.decode::<RemoteInvocation>(&tampered),
            Err(SecureError::NotAuthentic)
        ));

        let mut wrong_direction = SecureCodec::client(agree(0x12, 0x34));
        assert!(matches!(
            wrong_direction.decode::<RemoteInvocation>(&client.encode(&invocation).unwrap()),
            Err(SecureError::NotAuthentic)
        ));
    }

    #[test]
    fn secure_codec_rejects_replayed_records() {
        let (mut client, mut server) = handshake(0x11, 0x22);
        let record = client.encode(&RemoteValue::Bool(true)).unwrap();
        assert_eq!(
            server.decode::<RemoteValue>(&record).unwrap(),
            RemoteValue::Bool(true)
        );
        assert!(matches!(
            server.decode::<RemoteValue>(&record),
            Err(SecureError::Replay)
        ));
    }

    #[test]
    fn secure_codec_rejects_evicted_replay() {
        let (mut client, mut server) = handshake(0x22, 0x33);
        let replay = client.encode(&RemoteValue::Bool(true)).unwrap();
        assert_eq!(
            server.decode::<RemoteValue>(&replay).unwrap(),
            RemoteValue::Bool(true)
        );
        for index in 0..INTEGRITY_REPLAY_CACHE {
            let record = client.encode(&RemoteValue::Number(index as f64)).unwrap();
            assert!(server.decode::<RemoteValue>(&record).is_ok());
        }
        assert!(matches!(
            server.decode::<RemoteValue>(&replay),
            Err(SecureError::Replay)
        ));
    }

    #[test]
    fn secure_codec_rejects_bad_size() {
        let (_, mut server) = handshake(0x44, 0x55);
        let oversized = vec![0u8; SECURE_MAX_RECORD_BYTES + 1];
        assert!(matches!(
            server.decode::<RemoteValue>(&oversized),
            Err(SecureError::PayloadTooLarge)
        ));
        assert!(matches!(
            server.decode::<RemoteValue>(&[0u8; 4]),
            Err(SecureError::NotAuthentic)
        ));
    }
}
