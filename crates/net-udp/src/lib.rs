#![forbid(unsafe_code)]

#[cfg(not(target_family = "wasm"))]
pub mod client;
pub mod datagram;
pub mod handshake;
#[cfg(target_family = "wasm")]
pub mod page;
#[cfg(not(target_family = "wasm"))]
pub mod server;
mod session;
#[cfg(not(target_family = "wasm"))]
mod web;

#[cfg(not(target_family = "wasm"))]
pub use client::UdpClient;
#[cfg(not(target_family = "wasm"))]
pub use client::UdpClient as Client;
pub use datagram::Timing;
pub use handshake::{ClientHandshake, Established, HandshakeStep};
#[cfg(target_family = "wasm")]
pub use page::PageClient as Client;
#[cfg(not(target_family = "wasm"))]
pub use server::{Accepted, Authorization, JoinAuthority, OpenToAll, ServerConfig, UdpServer};
pub use session::{Binding, Connect, Refused};
#[cfg(not(target_family = "wasm"))]
pub use web::{Certificate, Proxy, WebConfig};
