#![cfg_attr(
    not(feature = "astra"),
    allow(dead_code, unused_imports, unused_variables)
)]
#![forbid(unsafe_code)]

#[cfg(not(target_family = "wasm"))]
pub mod control;
#[cfg(not(target_family = "wasm"))]
mod metrics;
#[cfg(not(target_family = "wasm"))]
pub mod plugins;
pub mod profiles;
#[cfg(not(target_family = "wasm"))]
mod runtime;
#[cfg(not(target_family = "wasm"))]
mod server;
#[cfg(not(target_family = "wasm"))]
mod session;

#[cfg(not(target_family = "wasm"))]
pub use server::*;
