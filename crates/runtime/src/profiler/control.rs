use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};

use serde::Deserialize;

use crate::{devtools, embed, inspect, log_pipe};

pub const INTERVAL_RANGE: (u32, u32) = (50, 20_000);

static STREAMING: AtomicBool = AtomicBool::new(false);
static ASTRA: AtomicBool = AtomicBool::new(false);
static SCOPES: AtomicBool = AtomicBool::new(true);
static INTERVAL_US: AtomicU32 = AtomicU32::new(250);
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub streaming: bool,
    pub astra: bool,
    pub scopes: bool,
    pub interval_us: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            streaming: false,
            astra: false,
            scopes: true,
            interval_us: 250,
        }
    }
}

pub fn settings() -> Settings {
    Settings {
        streaming: STREAMING.load(Relaxed),
        astra: ASTRA.load(Relaxed),
        scopes: SCOPES.load(Relaxed),
        interval_us: INTERVAL_US.load(Relaxed),
    }
}

pub fn streaming() -> bool {
    STREAMING.load(Relaxed)
}

pub fn generation() -> u64 {
    GENERATION.load(Relaxed)
}

pub fn apply(settings: Settings) {
    let interval = settings
        .interval_us
        .clamp(INTERVAL_RANGE.0, INTERVAL_RANGE.1);
    let was = self::settings();
    STREAMING.store(settings.streaming, Relaxed);
    ASTRA.store(settings.astra, Relaxed);
    SCOPES.store(settings.scopes, Relaxed);
    INTERVAL_US.store(interval, Relaxed);
    super::sampler::configure(
        settings.streaming && settings.astra,
        settings.streaming && settings.scopes,
        interval,
    );
    if was != self::settings() {
        GENERATION.fetch_add(1, Relaxed);
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Patch {
    streaming: Option<bool>,
    astra: Option<bool>,
    scopes: Option<bool>,
    interval_us: Option<u32>,
}

#[derive(Deserialize)]
struct Envelope {
    profiler: Patch,
}

pub fn apply_json(text: &str) -> bool {
    let patch = match serde_json::from_str::<Envelope>(text) {
        Ok(envelope) => envelope.profiler,
        Err(_) => match serde_json::from_str::<Patch>(text) {
            Ok(patch) => patch,
            Err(_) => return false,
        },
    };
    let mut next = settings();
    if let Some(streaming) = patch.streaming {
        next.streaming = streaming;
    }
    if let Some(astra) = patch.astra {
        next.astra = astra;
    }
    if let Some(scopes) = patch.scopes {
        next.scopes = scopes;
    }
    if let Some(interval) = patch.interval_us {
        next.interval_us = interval;
    }
    apply(next);
    true
}

pub fn listen() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(text) = asterune_env::PROFILE.string()
            && !apply_json(&text)
        {
            let name = asterune_env::PROFILE.name();
            tracing::warn!("Unknown profiler setting {name}: {text}");
        }
        let Some(prefix) = log_pipe::log_pipe().filter(|_| asterune_platform::HAS_THREADS) else {
            return;
        };
        let spawned = asterune_platform::thread::Builder::new()
            .name("profiler-control".into())
            .spawn(move || {
                use std::io::BufRead;
                let stdin = std::io::stdin();
                for line in stdin.lock().lines().map_while(Result::ok) {
                    receive(prefix, &line);
                }
            });
        if let Err(error) = spawned {
            tracing::warn!("Cannot apply Studio profiler settings: {error}");
        }
    });
}

pub fn receive(prefix: &str, line: &str) {
    if let Some(record) = line.strip_prefix(prefix)
        && !debugger_receives(record)
        && !devtools::receive(record)
        && !inspect::receive(record)
        && !embed::receive(record)
    {
        apply_json(record);
    }
}

#[doc(hidden)]
pub struct DebuggerReceiver(pub fn(&str) -> bool);

inventory::collect!(DebuggerReceiver);

fn debugger_receives(record: &str) -> bool {
    inventory::iter::<DebuggerReceiver>
        .into_iter()
        .any(|receiver| (receiver.0)(record))
}
