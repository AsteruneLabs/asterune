use std::time::Duration;

pub use asterune_net::MAX_PAYLOAD as MAX_FRAGMENT;

pub const RTO: Duration = Duration::from_millis(200);

pub const KEEPALIVE: Duration = Duration::from_millis(1000);

pub const TIMEOUT: Duration = Duration::from_secs(10);

pub const INTEGRITY_REPLAY_CACHE: usize = 4096;

pub const MAX_REMOTE_CHANNEL: u8 = asterune_net::Lane::COUNT - 1;

pub const MAX_REMOTE_ARGUMENTS: usize = 32;

pub const MAX_REMOTE_STRING_BYTES: usize = 16 * 1024;

pub const MAX_REMOTE_BUFFER_BYTES: usize = 64 * 1024;

pub const MAX_SHARED_STRING_ENTRIES: usize = 1024;

pub const MAX_SHARED_STRING_BYTES: usize = 1024 * 1024;
