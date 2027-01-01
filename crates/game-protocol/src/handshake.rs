use serde::{Deserialize, Serialize};

use crate::{HANDSHAKE_PUBLIC_KEY_BYTES, PROTOCOL_VERSION, PlayerId, RemoteValue};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectRequest {
    pub protocol_version: u16,
    pub capabilities: ProtocolCapabilities,
    pub join_token: String,
    pub join_payload: RemoteValue,
    pub client_public_key: [u8; HANDSHAKE_PUBLIC_KEY_BYTES],
    #[serde(default)]
    pub binding_session: Option<String>,
    #[serde(default)]
    pub binding_proof: Option<[u8; 32]>,
    #[serde(default)]
    pub local_blobs: Option<String>,
    #[serde(default)]
    pub blob_cache: bool,
}

pub fn connect_binding_proof(
    mac_key: &[u8; 32],
    session_id: &str,
    join_token: &str,
    client_public_key: &[u8; HANDSHAKE_PUBLIC_KEY_BYTES],
) -> [u8; 32] {
    binding_mac(
        b"asterune-connect-binding-v1\0",
        mac_key,
        session_id,
        join_token,
        client_public_key,
    )
}

pub fn accept_binding_key(
    mac_key: &[u8; 32],
    session_id: &str,
    join_token: &str,
    client_public_key: &[u8; HANDSHAKE_PUBLIC_KEY_BYTES],
) -> [u8; 32] {
    binding_mac(
        b"asterune-accept-key-v1\0",
        mac_key,
        session_id,
        join_token,
        client_public_key,
    )
}

fn binding_mac(
    domain: &[u8],
    mac_key: &[u8; 32],
    session_id: &str,
    join_token: &str,
    client_public_key: &[u8; HANDSHAKE_PUBLIC_KEY_BYTES],
) -> [u8; 32] {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;

    let mut mac = Hmac::<Sha256>::new_from_slice(mac_key).expect("HMAC accepts a 32-byte key");
    mac.update(domain);
    mac.update(session_id.as_bytes());
    mac.update(b"\0");
    mac.update(join_token.as_bytes());
    mac.update(b"\0");
    mac.update(client_public_key);
    mac.finalize().into_bytes().into()
}

pub fn connect_accept_proof(
    accept_key: &[u8; 32],
    client_public_key: &[u8; HANDSHAKE_PUBLIC_KEY_BYTES],
    accept: &ConnectAccept,
) -> [u8; 32] {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;

    let mut mac = Hmac::<Sha256>::new_from_slice(accept_key).expect("HMAC accepts a 32-byte key");
    mac.update(b"asterune-connect-accept-v1\0");
    mac.update(&PROTOCOL_VERSION.to_le_bytes());
    mac.update(client_public_key);
    mac.update(&accept.server_public_key);
    mac.update(&accept.player_id.to_le_bytes());
    mac.update(&accept.tick_rate.to_le_bytes());
    mac.update(&[
        u8::from(accept.capabilities.authenticated_encryption),
        u8::from(accept.capabilities.bounded_payloads),
    ]);
    mac.finalize().into_bytes().into()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtocolCapabilities {
    pub authenticated_encryption: bool,
    pub bounded_payloads: bool,
}

impl ProtocolCapabilities {
    pub const CURRENT: Self = Self {
        authenticated_encryption: true,
        bounded_payloads: true,
    };

    pub fn supports_required(self) -> bool {
        self.authenticated_encryption && self.bounded_payloads
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectAccept {
    pub player_id: PlayerId,
    pub tick_rate: u16,
    pub capabilities: ProtocolCapabilities,
    pub server_public_key: [u8; HANDSHAKE_PUBLIC_KEY_BYTES],
    pub accept_proof: Option<[u8; 32]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConnectDeny {
    pub code: String,
    pub message: String,
}
