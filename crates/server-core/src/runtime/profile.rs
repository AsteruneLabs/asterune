//! What a server sends Studio's Profiler while it asks for ticks: the frame
//! table, the tick's cost and the server's counters. The wire format is
//! `asterune_game_core::profiler::stream`'s.

use std::time::{Duration, Instant};

use asterune_game_core::log_pipe;
use asterune_game_core::profiler::{self, CounterSpec, FrameRecord, Header, ProfileStream};
use asterune_game_core::schedule::{Role, SystemTimings};

use crate::metrics::ServerMetrics;

const COUNTERS: &[(&str, &str, &str, &str)] = &[
    ("players", "Players", "count", "Session"),
    ("instances", "Instances", "count", "Scene"),
    ("astraHeap", "Astra heap", "bytes", "Memory"),
    ("resident", "Process memory", "bytes", "Memory"),
    ("received", "Received", "bytes/s", "Network"),
    ("sent", "Sent", "bytes/s", "Network"),
    ("messages", "Messages out", "count/s", "Network"),
];

const RESIDENT_EVERY: Duration = Duration::from_millis(250);
const RATE_WINDOW: Duration = Duration::from_millis(500);

pub(super) struct ServerProfile {
    stream: Option<ProfileStream>,
    tick_hz: f32,
    previous: Option<Instant>,
    resident: Option<(Instant, u64)>,
    rate: Option<(Instant, [u64; 3])>,
    rates: [f64; 3],
}

pub(super) struct TickInput<'a> {
    pub(super) tick: u64,
    pub(super) started: Instant,
    pub(super) cost: Duration,
    pub(super) timings: &'a SystemTimings,
    pub(super) players: usize,
    pub(super) instances: usize,
    pub(super) astra_heap: usize,
    pub(super) metrics: &'a ServerMetrics,
}

impl ServerProfile {
    pub(super) fn new(tick_hz: f32) -> Self {
        Self {
            stream: None,
            tick_hz,
            previous: None,
            resident: None,
            rate: None,
            rates: [0.0; 3],
        }
    }

    pub(super) fn active(&self) -> bool {
        profiler::streaming() && log_pipe::log_pipe().is_some()
    }

    pub(super) fn begin_tick(&mut self, at: Instant) {
        if profiler::streaming() {
            profiler::sampler::begin_frame(at);
        }
    }

    pub(super) fn idle(&mut self, started: Instant) {
        self.previous = Some(started);
    }

    pub(super) fn record(&mut self, input: TickInput<'_>) {
        let previous = self.previous.replace(input.started);
        let tick_hz = self.tick_hz;
        let stream = self.stream.get_or_insert_with(|| {
            ProfileStream::new(Header {
                role: "Server".to_owned(),
                tracks: profiler::schedule::tracks(Role::Server),
                gpu: Vec::new(),
                counters: COUNTERS
                    .iter()
                    .map(|(id, label, unit, group)| CounterSpec::new(*id, *label, unit, group))
                    .collect(),
                tick_hz: Some(tick_hz),
            })
        });
        let now = Instant::now();
        let resident = match self.resident {
            Some((at, bytes)) if now.duration_since(at) < RESIDENT_EVERY => bytes,
            _ => {
                let bytes = profiler::resident_bytes().unwrap_or_default();
                self.resident = Some((now, bytes));
                bytes
            }
        };
        use std::sync::atomic::Ordering::Relaxed;
        let totals = [
            input.metrics.bytes_received.load(Relaxed),
            input.metrics.bytes_sent.load(Relaxed),
            input.metrics.outbound_messages.load(Relaxed),
        ];
        match self.rate {
            Some((at, before)) if now.duration_since(at) >= RATE_WINDOW => {
                let seconds = now.duration_since(at).as_secs_f64();
                for (slot, (total, before)) in totals.iter().zip(before).enumerate() {
                    self.rates[slot] = total.saturating_sub(before) as f64 / seconds;
                }
                self.rate = Some((now, totals));
            }
            Some(_) => {}
            None => self.rate = Some((now, totals)),
        }
        let mut tracks = Vec::with_capacity(96);
        profiler::schedule::values(Role::Server, input.timings, &mut tracks);
        let interval = previous.map_or(1_000.0 / f64::from(self.tick_hz), |previous| {
            input.started.duration_since(previous).as_secs_f64() * 1_000.0
        });
        stream.record(FrameRecord {
            index: input.tick,
            interval_ms: interval as f32,
            cpu_ms: input.cost.as_secs_f32() * 1_000.0,
            tracks,
            gpu: None,
            counters: vec![
                input.players as f64,
                input.instances as f64,
                input.astra_heap as f64,
                resident as f64,
                self.rates[0],
                self.rates[1],
                self.rates[2],
            ],
        });
    }
}
