#![forbid(unsafe_code)]

use asterune_platform::time::Duration;
use std::fmt;

pub const MAX_PAYLOAD: usize = 1100;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Lane(u8);

impl Lane {
    pub const COUNT: u8 = 8;

    pub const CONTROL: Self = Self(0);
    pub const GAMEPLAY: Self = Self(1);
    pub const STATE: Self = Self(2);
    pub const BULK: Self = Self(4);

    pub const NAMED: [Self; 4] = [Self::CONTROL, Self::GAMEPLAY, Self::STATE, Self::BULK];

    #[must_use]
    pub const fn new(index: u8) -> Option<Self> {
        if index < Self::COUNT {
            Some(Self(index))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn clamped(index: u8) -> Self {
        Self(if index < Self::COUNT {
            index
        } else {
            Self::COUNT - 1
        })
    }

    #[must_use]
    pub const fn index(self) -> u8 {
        self.0
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self.0 {
            0 => "control",
            1 => "gameplay",
            2 => "state",
            3 => "3",
            4 => "bulk",
            5 => "5",
            6 => "6",
            _ => "7",
        }
    }
}

impl fmt::Display for Lane {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Delivery {
    ReliableOrdered(Lane),
    UnreliableSequenced(Lane),
    Unreliable(Lane),
}

impl Default for Delivery {
    fn default() -> Self {
        Self::ReliableOrdered(Lane::GAMEPLAY)
    }
}

impl Delivery {
    #[must_use]
    pub const fn lane(self) -> Lane {
        match self {
            Self::ReliableOrdered(lane)
            | Self::UnreliableSequenced(lane)
            | Self::Unreliable(lane) => lane,
        }
    }

    #[must_use]
    pub const fn is_reliable(self) -> bool {
        matches!(self, Self::ReliableOrdered(_))
    }

    #[must_use]
    pub const fn on(self, lane: Lane) -> Self {
        match self {
            Self::ReliableOrdered(_) => Self::ReliableOrdered(lane),
            Self::UnreliableSequenced(_) => Self::UnreliableSequenced(lane),
            Self::Unreliable(_) => Self::Unreliable(lane),
        }
    }

    #[must_use]
    pub const fn mode(self) -> &'static str {
        match self {
            Self::ReliableOrdered(_) => "reliable-ordered",
            Self::UnreliableSequenced(_) => "unreliable-sequenced",
            Self::Unreliable(_) => "unreliable",
        }
    }
}

impl fmt::Display for Delivery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} on {}", self.mode(), self.lane())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TransportKind {
    #[default]
    Offline,
    DirectUdp,
    WebSocket,
    WebTransport,
    Loopback,
}

impl TransportKind {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::DirectUdp => "direct-udp",
            Self::WebSocket => "websocket",
            Self::WebTransport => "webtransport",
            Self::Loopback => "loopback",
        }
    }
}

impl fmt::Display for TransportKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.key())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinkStats {
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub rtt: Option<Duration>,
    pub rtt_variance: Duration,
    pub packet_loss_percent: f32,
    pub retransmission_percent: f32,
    pub unacked_payloads: u64,
    pub rejected: u64,
}

impl LinkStats {
    #[must_use]
    pub fn quality(&self) -> Option<Quality> {
        let rtt = self.rtt?.as_secs_f32() * 1000.0;
        let loss = self.packet_loss_percent;
        Some(if rtt < 60.0 && loss < 1.0 {
            Quality::Excellent
        } else if rtt < 120.0 && loss < 3.0 {
            Quality::Good
        } else if rtt < 220.0 && loss < 8.0 {
            Quality::Fair
        } else if rtt < 400.0 && loss < 20.0 {
            Quality::Poor
        } else {
            Quality::Bad
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Quality {
    Excellent,
    Good,
    Fair,
    Poor,
    Bad,
}

impl Quality {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Excellent => "excellent",
            Self::Good => "good",
            Self::Fair => "fair",
            Self::Poor => "poor",
            Self::Bad => "bad",
        }
    }
}

impl fmt::Display for Quality {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.key())
    }
}

/// Who a server is talking to. Opaque, per connection, never reused inside one
/// run of a server: a peer id is not a player id and must not be treated as one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct PeerId(pub u64);

impl fmt::Display for PeerId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "peer#{}", self.0)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SendError {
    Closed,
    TooLarge { bytes: usize, limit: usize },
    Backlogged,
}

impl fmt::Display for SendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => formatter.write_str("the connection is closed"),
            Self::TooLarge { bytes, limit } => {
                write!(
                    formatter,
                    "an unreliable payload of {bytes} bytes is larger than the {limit} a datagram carries"
                )
            }
            Self::Backlogged => formatter.write_str("the peer has stopped acknowledging"),
        }
    }
}

impl std::error::Error for SendError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    Connected { accept: Vec<u8> },
    Payload(Vec<u8>),
    Disconnected { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    Connected { peer: PeerId, hello: Vec<u8> },
    Payload { peer: PeerId, bytes: Vec<u8> },
    Disconnected { peer: PeerId, reason: String },
}

pub trait ClientTransport: Send + Sync {
    fn send(&self, payload: &[u8], delivery: Delivery) -> Result<(), SendError>;

    fn send_latest(&self, tag: u32, payload: &[u8], delivery: Delivery) -> Result<(), SendError> {
        let _ = tag;
        self.send(payload, delivery)
    }

    fn poll(&self) -> Option<ClientEvent>;

    fn stats(&self) -> LinkStats;

    fn kind(&self) -> TransportKind;

    fn is_backlogged(&self) -> bool;

    fn close(&self);
}

pub trait ServerTransport: Send {
    fn poll(&mut self) -> Option<ServerEvent>;

    fn set_wake(&mut self, wake: Wake) {
        let _ = wake;
    }

    fn send(&mut self, peer: PeerId, payload: &[u8], delivery: Delivery) -> Result<(), SendError>;

    fn flush(&mut self);

    fn stats(&self, peer: PeerId) -> Option<LinkStats>;

    fn kind(&self) -> TransportKind;

    fn disconnect(&mut self, peer: PeerId, reason: &str);

    fn peer_address(&self, peer: PeerId) -> Option<String>;
}

#[derive(Clone, Default)]
pub struct Wake(std::sync::Arc<WakeState>);

#[derive(Default)]
struct WakeState {
    pending: std::sync::atomic::AtomicBool,
    lock: std::sync::Mutex<()>,
    signal: std::sync::Condvar,
}

impl Wake {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn notify(&self) {
        use std::sync::atomic::Ordering;
        if self.0.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        drop(self.0.lock.lock());
        self.0.signal.notify_all();
    }

    pub fn wait(&self, timeout: Duration) -> bool {
        use std::sync::atomic::Ordering;
        if self.0.pending.swap(false, Ordering::AcqRel) {
            return true;
        }
        let Ok(guard) = self.0.lock.lock() else {
            return false;
        };
        let deadline = asterune_platform::time::Instant::now() + timeout;
        let mut guard = guard;
        loop {
            if self.0.pending.swap(false, Ordering::AcqRel) {
                return true;
            }
            let now = asterune_platform::time::Instant::now();
            if now >= deadline {
                return false;
            }
            guard = match self.0.signal.wait_timeout(guard, deadline - now) {
                Ok((guard, _)) => guard,
                Err(_) => return false,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_new_rejects_out_of_range() {
        assert_eq!(Lane::new(0), Some(Lane::CONTROL));
        assert_eq!(Lane::new(4), Some(Lane::BULK));
        assert_eq!(
            Lane::new(Lane::COUNT),
            None,
            "a lane past the budget is refused, not folded"
        );
        assert_eq!(Lane::clamped(200), Lane::new(Lane::COUNT - 1).unwrap());
        assert_eq!(Lane::CONTROL.label(), "control");
        for lane in Lane::NAMED {
            assert!(lane.index() < Lane::COUNT);
        }
    }

    #[test]
    fn delivery_class_and_lane_are_independent() {
        let delivery = Delivery::UnreliableSequenced(Lane::GAMEPLAY);
        assert_eq!(delivery.lane(), Lane::GAMEPLAY);
        assert!(!delivery.is_reliable());
        assert_eq!(
            delivery.on(Lane::BULK),
            Delivery::UnreliableSequenced(Lane::BULK)
        );
        assert!(Delivery::default().is_reliable());
        assert_eq!(Delivery::default().lane(), Lane::GAMEPLAY);
    }

    #[test]
    fn link_quality_from_measurements() {
        assert_eq!(
            LinkStats::default().quality(),
            None,
            "a link with no sample is not 'excellent'"
        );
        let at = |ms: u64, loss: f32| {
            LinkStats {
                rtt: Some(Duration::from_millis(ms)),
                packet_loss_percent: loss,
                ..LinkStats::default()
            }
            .quality()
            .unwrap()
        };
        assert_eq!(at(20, 0.0), Quality::Excellent);
        assert_eq!(at(90, 0.5), Quality::Good);
        assert_eq!(at(180, 2.0), Quality::Fair);
        assert_eq!(at(300, 5.0), Quality::Poor);
        assert_eq!(at(900, 30.0), Quality::Bad);
        assert_eq!(at(20, 40.0), Quality::Bad);
    }

    #[test]
    fn wake_coalesces_notifies() {
        let wake = Wake::new();
        wake.notify();
        wake.notify();
        assert!(
            wake.wait(Duration::from_secs(5)),
            "a notify before the wait ends it"
        );
        let started = asterune_platform::time::Instant::now();
        assert!(
            !wake.wait(Duration::from_millis(30)),
            "both notifies were one wake"
        );
        assert!(started.elapsed() >= Duration::from_millis(30));
    }

    #[test]
    fn wake_crosses_threads() {
        let wake = Wake::new();
        let other = wake.clone();
        let started = asterune_platform::time::Instant::now();
        let notifier = asterune_platform::thread::spawn(move || {
            asterune_platform::thread::sleep(Duration::from_millis(20));
            other.notify();
        });
        assert!(wake.wait(Duration::from_secs(10)));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "woken, not timed out"
        );
        notifier.join().unwrap();
    }
}
