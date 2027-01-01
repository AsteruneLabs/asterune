#![cfg_attr(target_family = "wasm", allow(dead_code))]

pub mod sanitize;
pub mod schema;

#[cfg(feature = "client")]
mod client;
#[cfg(feature = "client")]
mod context;
#[cfg(feature = "client")]
mod counting;
#[cfg(feature = "client")]
pub mod crash;
#[cfg(feature = "client")]
mod hang;
#[cfg(feature = "client")]
mod outbox;
#[cfg(feature = "client")]
mod session;
#[cfg(feature = "client")]
mod stack;
#[cfg(feature = "client")]
mod symbol;
#[cfg(feature = "client")]
mod upload;

#[cfg(feature = "client")]
pub use client::{
    Config, DEFAULT_ENDPOINT, Status, command, count, crash_marker, display, during, finish, frame,
    gpu, graphics, milestone, on_crash, reset_install, scene, set_activity, set_language,
    set_level, start, status, tally, timing,
};
#[cfg(feature = "client")]
pub use hang::{busy, idle, waiting};
pub use schema::Level;
#[cfg(feature = "client")]
pub use stack::{build_id, stack_lines, symbols};
