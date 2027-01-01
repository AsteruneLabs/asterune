pub mod control;
pub mod sampler;
pub mod schedule;
pub mod stream;

pub use control::{Settings, apply_json, listen, settings, streaming};
pub use stream::{CounterSpec, FrameRecord, Header, ProfileStream, TrackSpec};

pub fn resident_bytes() -> Option<u64> {
    asterune_log::resident_memory_bytes()
}
