use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

pub const PHASES: [&str; 8] = [
    "commands",
    "scripts",
    "physics",
    "touches",
    "lifecycle",
    "replication",
    "broadcast",
    "other",
];

pub const PHASE_COMMANDS: usize = 0;
pub const PHASE_SCRIPTS: usize = 1;
pub const PHASE_PHYSICS: usize = 2;
pub const PHASE_TOUCHES: usize = 3;
pub const PHASE_LIFECYCLE: usize = 4;
pub const PHASE_REPLICATION: usize = 5;
pub const PHASE_BROADCAST: usize = 6;

pub const TICK_BUCKET_EDGES_US: [u64; 10] = [
    250,
    500,
    1_000,
    2_000,
    4_000,
    8_000,
    16_666,
    33_333,
    66_666,
    u64::MAX,
];

#[derive(Default)]
pub struct ServerMetrics {
    pub ticks: AtomicU64,
    pub tick_total_ns: AtomicU64,
    pub tick_max_ns: AtomicU64,
    pub tick_over_budget: AtomicU64,
    tick_buckets: [AtomicU64; TICK_BUCKET_EDGES_US.len()],
    phase_ns: [AtomicU64; PHASES.len()],
    phase_max_ns: [AtomicU64; PHASES.len()],

    pub sleep_ns: AtomicU64,

    pub commands_handled: AtomicU64,
    pub commands_rate_limited: AtomicU64,
    pub command_backlog_max: AtomicU64,
    pub commands_dropped: AtomicU64,
    pub command_budget_exhausted: AtomicU64,
    pub records_rate_limited: AtomicU64,
    pub packets_rejected: AtomicU64,
    pub connects_challenged: AtomicU64,
    pub connects_refused: AtomicU64,
    pub auth_results_stale: AtomicU64,
    pub send_failures: AtomicU64,

    pub outbound_messages: AtomicU64,
    pub outbound_payload_bytes: AtomicU64,
    pub superseded_broadcasts: AtomicU64,
    pub encode_ns: AtomicU64,
    pub encodes: AtomicU64,

    pub datagrams_sent: AtomicU64,
    pub datagrams_received: AtomicU64,
    pub bytes_sent: AtomicU64,
    pub bytes_received: AtomicU64,
    pub send_ns: AtomicU64,

    pub players: AtomicU64,
    pub joins: AtomicU64,
    pub replicated_parts: AtomicU64,
    pub physics_bodies: AtomicU64,

    systems: std::sync::Mutex<std::collections::BTreeMap<&'static str, (u64, u64)>>,
}

impl ServerMetrics {
    pub fn record_tick(&self, cost: Duration, budget: Duration) {
        let nanos = cost.as_nanos() as u64;
        self.ticks.fetch_add(1, Relaxed);
        self.tick_total_ns.fetch_add(nanos, Relaxed);
        self.tick_max_ns.fetch_max(nanos, Relaxed);
        if cost > budget {
            self.tick_over_budget.fetch_add(1, Relaxed);
        }
        let micros = nanos / 1_000;
        let bucket = TICK_BUCKET_EDGES_US
            .iter()
            .position(|edge| micros <= *edge)
            .unwrap_or(TICK_BUCKET_EDGES_US.len() - 1);
        self.tick_buckets[bucket].fetch_add(1, Relaxed);
    }

    pub fn record_encode(&self, elapsed: Duration, bytes: usize) {
        self.encodes.fetch_add(1, Relaxed);
        self.encode_ns.fetch_add(elapsed.as_nanos() as u64, Relaxed);
        self.outbound_messages.fetch_add(1, Relaxed);
        self.outbound_payload_bytes.fetch_add(bytes as u64, Relaxed);
    }

    pub fn record_encode_batch(&self, elapsed: Duration, count: u64, bytes: usize) {
        self.encodes.fetch_add(count, Relaxed);
        self.encode_ns.fetch_add(elapsed.as_nanos() as u64, Relaxed);
        self.outbound_messages.fetch_add(count, Relaxed);
        self.outbound_payload_bytes.fetch_add(bytes as u64, Relaxed);
    }

    pub fn add_phase(&self, phase: usize, elapsed: Duration) {
        let nanos = elapsed.as_nanos() as u64;
        self.phase_ns[phase].fetch_add(nanos, Relaxed);
        self.phase_max_ns[phase].fetch_max(nanos, Relaxed);
    }

    pub fn record_systems(&self, rows: impl Iterator<Item = (&'static str, f32)>) {
        let Ok(mut systems) = self.systems.lock() else {
            return;
        };
        for (label, ms) in rows {
            if ms <= 0.0 {
                continue;
            }
            let nanos = (f64::from(ms) * 1e6) as u64;
            let held = systems.entry(label).or_default();
            held.0 += nanos;
            held.1 = held.1.max(nanos);
        }
    }

    pub fn json(&self) -> serde_json::Value {
        let ticks = self.ticks.load(Relaxed);
        let phases: serde_json::Map<String, serde_json::Value> = PHASES
            .iter()
            .zip(&self.phase_ns)
            .map(|(name, value)| ((*name).to_owned(), value.load(Relaxed).into()))
            .collect();
        let phase_max: serde_json::Map<String, serde_json::Value> = PHASES
            .iter()
            .zip(&self.phase_max_ns)
            .map(|(name, value)| ((*name).to_owned(), value.load(Relaxed).into()))
            .collect();
        let buckets: Vec<serde_json::Value> = TICK_BUCKET_EDGES_US
            .iter()
            .zip(&self.tick_buckets)
            .map(|(edge, count)| serde_json::json!({ "leUs": edge, "count": count.load(Relaxed) }))
            .collect();
        let (system_ns, system_max_ns) = self
            .systems
            .lock()
            .map(|systems| {
                let totals: serde_json::Map<String, serde_json::Value> = systems
                    .iter()
                    .map(|(label, (total, _))| ((*label).to_owned(), (*total).into()))
                    .collect();
                let worst: serde_json::Map<String, serde_json::Value> = systems
                    .iter()
                    .map(|(label, (_, max))| ((*label).to_owned(), (*max).into()))
                    .collect();
                (totals, worst)
            })
            .unwrap_or_default();
        serde_json::json!({
            "systemNs": system_ns,
            "systemMaxNs": system_max_ns,
            "ticks": ticks,
            "tickTotalNs": self.tick_total_ns.load(Relaxed),
            "tickMaxNs": self.tick_max_ns.load(Relaxed),
            "tickOverBudget": self.tick_over_budget.load(Relaxed),
            "tickBuckets": buckets,
            "phaseNs": phases,
            "phaseMaxNs": phase_max,
            "sleepNs": self.sleep_ns.load(Relaxed),
            "commandsHandled": self.commands_handled.load(Relaxed),
            "commandsRateLimited": self.commands_rate_limited.load(Relaxed),
            "commandBacklogMax": self.command_backlog_max.load(Relaxed),
            "commandsDropped": self.commands_dropped.load(Relaxed),
            "commandBudgetExhausted": self.command_budget_exhausted.load(Relaxed),
            "recordsRateLimited": self.records_rate_limited.load(Relaxed),
            "packetsRejected": self.packets_rejected.load(Relaxed),
            "connectsChallenged": self.connects_challenged.load(Relaxed),
            "connectsRefused": self.connects_refused.load(Relaxed),
            "authResultsStale": self.auth_results_stale.load(Relaxed),
            "sendFailures": self.send_failures.load(Relaxed),
            "outboundMessages": self.outbound_messages.load(Relaxed),
            "outboundPayloadBytes": self.outbound_payload_bytes.load(Relaxed),
            "supersededBroadcasts": self.superseded_broadcasts.load(Relaxed),
            "encodeNs": self.encode_ns.load(Relaxed),
            "encodes": self.encodes.load(Relaxed),
            "datagramsSent": self.datagrams_sent.load(Relaxed),
            "datagramsReceived": self.datagrams_received.load(Relaxed),
            "bytesSent": self.bytes_sent.load(Relaxed),
            "bytesReceived": self.bytes_received.load(Relaxed),
            "sendNs": self.send_ns.load(Relaxed),
            "players": self.players.load(Relaxed),
            "joins": self.joins.load(Relaxed),
            "replicatedParts": self.replicated_parts.load(Relaxed),
            "physicsBodies": self.physics_bodies.load(Relaxed),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_timings_total_and_worst() {
        let metrics = ServerMetrics::default();
        metrics.record_systems([("physics", 2.0), ("broadcast", 0.0)].into_iter());
        metrics.record_systems([("physics", 0.5)].into_iter());
        let report = metrics.json();
        assert_eq!(report["systemNs"]["physics"], 2_500_000);
        assert_eq!(report["systemMaxNs"]["physics"], 2_000_000);
        assert!(
            report["systemNs"].get("broadcast").is_none(),
            "idle systems are left out"
        );
    }
}
