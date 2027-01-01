use std::collections::HashMap;
use std::time::Instant;

use crate::runtime::types::Command;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RateCategory {
    Remote,
    Physics,
    Control,
    Record,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RateLimit {
    pub per_second: f64,
    pub burst: f64,
}

impl RateLimit {
    pub const fn new(per_second: f64, burst: f64) -> Self {
        Self { per_second, burst }
    }

    fn sane(self, fallback: Self) -> Self {
        if self.per_second.is_finite()
            && self.burst.is_finite()
            && self.per_second > 0.0
            && self.burst >= 1.0
        {
            self
        } else {
            fallback
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct RateLimits {
    pub remote: RateLimit,
    pub physics: RateLimit,
    pub control: RateLimit,
    pub record: RateLimit,
}

impl Default for RateLimits {
    fn default() -> Self {
        Self {
            remote: RateLimit::new(200.0, 400.0),
            physics: RateLimit::new(120.0, 240.0),
            control: RateLimit::new(60.0, 120.0),
            record: RateLimit::new(600.0, 1200.0),
        }
    }
}

impl RateLimits {
    pub fn sane(self) -> Self {
        let fallback = Self::default();
        Self {
            remote: self.remote.sane(fallback.remote),
            physics: self.physics.sane(fallback.physics),
            control: self.control.sane(fallback.control),
            record: self.record.sane(fallback.record),
        }
    }

    fn of(&self, category: RateCategory) -> (f64, f64) {
        let limit = match category {
            RateCategory::Remote => self.remote,
            RateCategory::Physics => self.physics,
            RateCategory::Control => self.control,
            RateCategory::Record => self.record,
        };
        (limit.per_second, limit.burst)
    }
}

pub fn message_rate_category(message: &asterune_game_protocol::ClientMessage) -> RateCategory {
    use asterune_game_protocol::ClientMessage;
    match message {
        ClientMessage::OwnedPhysics { .. }
        | ClientMessage::Inputs { .. }
        | ClientMessage::Animation(_) => RateCategory::Physics,
        ClientMessage::RemoteEvent(_)
        | ClientMessage::RemoteFunction(_)
        | ClientMessage::RemoteFunctionResult { .. } => RateCategory::Remote,
        ClientMessage::BlobRequest { .. } => RateCategory::Record,
        ClientMessage::Ping(_)
        | ClientMessage::ClickPart { .. }
        | ClientMessage::HoverPart { .. }
        | ClientMessage::Prompt { .. } => RateCategory::Control,
    }
}

pub(super) fn rate_category(command: &Command) -> Option<(u64, RateCategory)> {
    match command {
        Command::Join(_)
        | Command::Leave { .. }
        | Command::NetworkStats(_)
        | Command::Shutdown(_)
        | Command::Snapshot(_)
        | Command::Control(_) => None,
        Command::OwnedPhysics { session, .. }
        | Command::Inputs { session, .. }
        | Command::Animation { session, .. } => Some((*session, RateCategory::Physics)),
        Command::RemoteEvent { session, .. }
        | Command::RemoteFunction { session, .. }
        | Command::RemoteFunctionResult { session, .. } => Some((*session, RateCategory::Remote)),
        Command::BlobRequest { session, .. } => Some((*session, RateCategory::Record)),
        Command::Ping { session, .. }
        | Command::ClickPart { session, .. }
        | Command::HoverPart { session, .. }
        | Command::Prompt { session, .. } => Some((*session, RateCategory::Control)),
    }
}

struct TokenBucket {
    tokens: f64,
    capacity: f64,
    refill_per_sec: f64,
    last: Instant,
}

impl TokenBucket {
    fn new(refill_per_sec: f64, capacity: f64, now: Instant) -> Self {
        Self {
            tokens: capacity,
            capacity,
            refill_per_sec,
            last: now,
        }
    }

    fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
pub struct ClientRateLimiter {
    limits: RateLimits,
    buckets: HashMap<RateCategory, TokenBucket>,
}

impl ClientRateLimiter {
    pub fn new(limits: RateLimits) -> Self {
        Self {
            limits,
            buckets: HashMap::new(),
        }
    }

    pub fn allow(&mut self, category: RateCategory, now: Instant) -> bool {
        let (rate, capacity) = self.limits.of(category);
        self.buckets
            .entry(category)
            .or_insert_with(|| TokenBucket::new(rate, capacity, now))
            .take(now)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn rate_limiter_burst_and_refill() {
        let now = Instant::now();
        let mut limiter = ClientRateLimiter::new(RateLimits {
            control: RateLimit::new(1.0, 5.0),
            ..RateLimits::default()
        });
        let admitted = (0..20)
            .filter(|_| limiter.allow(RateCategory::Control, now))
            .count();
        assert_eq!(admitted, 5);
        assert!(limiter.allow(RateCategory::Remote, now));
        let later = now + Duration::from_secs(3);
        let refilled = (0..20)
            .filter(|_| limiter.allow(RateCategory::Control, later))
            .count();
        assert_eq!(refilled, 3);
    }

    #[test]
    fn unusable_limits_fall_back() {
        let limits = RateLimits {
            control: RateLimit::new(0.0, 5.0),
            remote: RateLimit::new(f64::NAN, 10.0),
            physics: RateLimit::new(30.0, 0.5),
            ..RateLimits::default()
        }
        .sane();
        assert_eq!(limits, RateLimits::default());
        let partial: RateLimits =
            serde_json::from_str(r#"{"control": {"perSecond": 3, "burst": 9}}"#).unwrap();
        assert_eq!(partial.control, RateLimit::new(3.0, 9.0));
        assert_eq!(partial.remote, RateLimits::default().remote);
    }

    #[test]
    fn physics_rate_limit_admits_60hz_streams() {
        let now = Instant::now();
        let mut limiter = ClientRateLimiter::default();
        let admitted = (0..120)
            .filter(|_| limiter.allow(RateCategory::Physics, now))
            .count();
        assert_eq!(
            admitted, 120,
            "60 Hz movement + owned physics fits the burst"
        );
    }
}
