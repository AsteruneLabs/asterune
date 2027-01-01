pub mod clash;
pub mod hash;
pub mod json_doc;
pub mod merge;
pub mod model;
pub mod op;
pub mod pending;
pub mod perm;
pub mod presence;
pub mod restore;
pub mod sequencer;
pub mod session;
pub mod text;
pub mod value;
pub mod wire;

#[cfg(feature = "client")]
pub mod client;

pub use clash::{Clash, ClashKind};
pub use hash::StateHash;
pub use model::{DocKey, Field, FileEntry, Record, RecordId, RegionKey, State};
pub use op::{Batch, Op, Skip};
pub use perm::{Denied, Permissions, Role};
pub use sequencer::{Outcome, Sequencer};
pub use session::{RegionEvent, Session};
pub use text::TextDoc;
pub use value::Value;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Author {
    pub account: u64,
    pub device: u64,
    pub agent: Option<u32>,
}

impl Author {
    pub fn writer(self) -> (u64, u64) {
        (self.account, self.device)
    }
}

/// Milliseconds since 1970.
pub fn now_ms() -> u64 {
    asterune_platform::time::SystemTime::now()
        .duration_since(asterune_platform::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}
