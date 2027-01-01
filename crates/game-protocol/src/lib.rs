pub mod animation;
mod codec;
pub mod components;
pub mod constants;
mod delivery;
mod handshake;
pub mod http;
mod messages;
pub mod pieces;
mod players;
pub mod prediction;
pub mod replication;
mod scene;
pub mod security;
mod simulation;
mod values;

pub use animation::{GraphSource, GraphUpdate, LayerChange};
pub use codec::*;
pub use components::{
    AttributesChange, CollectionEdit, ComponentChange, ComponentDeclaration, ComponentRemoval,
    ComponentValue, InstanceShape, ReplicaTarget, ReplicaUpdate, TagsChange,
};
pub use constants::MAX_REMOTE_CHANNEL;
pub use delivery::PlaceDelivery;
pub use handshake::*;
pub use messages::*;
pub use players::*;
pub use prediction::{ObjectState, TickInput};
pub use replication::{
    Bytes, CompactTransform, InexactNumber, RemoteInvocation, RemoteQos, RemoteValue,
    SchemaManifest, SharedString,
};
pub use scene::*;
pub use security::{
    HANDSHAKE_PUBLIC_KEY_BYTES, HandshakeKeyPair, INTEGRITY_REPLAY_CACHE, PacketKeys,
    SECURE_MAX_PAYLOAD_BYTES, SESSION_KEY_BYTES, SecureCodec, SecureError, SessionKeys, aead_nonce,
};
pub use simulation::*;
pub use values::*;

pub const PROTOCOL_NAME: &str = "P-1000";
pub const PROTOCOL_VERSION: u16 = 73;

pub const SERVER_TICK_RATE: u32 = 60;

#[must_use]
pub fn server_tick_seconds(tick: u64) -> f64 {
    tick as f64 / f64::from(SERVER_TICK_RATE)
}

#[cfg(test)]
mod tests;
