use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The wire format's version. Additive changes (a new optional field) keep
/// it; anything else raises it, and the server says which it reads.
pub const SCHEMA: u32 = 1;

pub const MAX_REPORT_BYTES: usize = 512 * 1024;

pub const FRAME_BUCKETS_MS: &[f32] = &[
    1.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.7, 20.0, 25.0, 33.3, 40.0, 50.0, 66.7, 100.0,
    150.0, 250.0, 500.0, 1000.0,
];

pub const HITCH_MS: f32 = 50.0;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    #[default]
    Off,
    Count,
    Crashes,
    Performance,
}

impl Level {
    pub const ALL: [Self; 4] = [Self::Off, Self::Count, Self::Crashes, Self::Performance];

    pub fn from_number(number: i64) -> Self {
        Self::ALL[number.clamp(0, Self::ALL.len() as i64 - 1) as usize]
    }

    pub fn number(self) -> u8 {
        self as u8
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Count => "count",
            Self::Crashes => "crashes",
            Self::Performance => "performance",
        }
    }

    pub fn counts(self) -> bool {
        self >= Self::Count
    }

    pub fn crashes(self) -> bool {
        self >= Self::Crashes
    }

    pub fn performance(self) -> bool {
        self >= Self::Performance
    }

    pub fn identified(self) -> bool {
        self.crashes()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Report {
    Ping(Ping),
    Session(Session),
    Crash(Crash),
}

impl Report {
    pub fn origin(&self) -> Option<&Origin> {
        match self {
            Self::Ping(_) => None,
            Self::Session(session) => Some(&session.origin),
            Self::Crash(crash) => Some(&crash.origin),
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Ping(ping) => &ping.id,
            Self::Session(session) => &session.origin.id,
            Self::Crash(crash) => &crash.origin.id,
        }
    }

    pub fn schema(&self) -> u32 {
        match self {
            Self::Ping(ping) => ping.schema,
            Self::Session(session) => session.origin.schema,
            Self::Crash(crash) => crash.origin.schema,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Ping(_) => "ping",
            Self::Session(_) => "session",
            Self::Crash(_) => "crash",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ping {
    pub schema: u32,
    pub id: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub week: u64,
    pub month: u32,
    pub first_of_month: bool,
    pub first_of_year: bool,
}

pub fn week_of(unix_seconds: u64) -> u64 {
    (unix_seconds / 86_400 + 3) / 7
}

pub fn week_start(week: u64) -> u64 {
    (week * 7).saturating_sub(3) * 86_400
}

pub fn month_number(unix_seconds: u64) -> u32 {
    let (year, month) = year_month(unix_seconds);
    (year * 12 + i64::from(month) - 1).max(0) as u32
}

pub fn year_month(unix_seconds: u64) -> (i64, u32) {
    let days = (unix_seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub schema: u32,
    pub id: String,
    pub install: String,
    pub session: String,
    pub product: Product,
    pub surface: Surface,
    pub system: System,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    Astra,
    Rust,
}

impl Language {
    pub fn name(self) -> &'static str {
        match self {
            Self::Astra => "astra",
            Self::Rust => "rust",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub name: String,
    pub version: String,
    pub commit: String,
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Surface {
    Home,
    Editor,
    Playtest,
}

impl Surface {
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Editor => "editor",
            Self::Playtest => "playtest",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "home" => Some(Self::Home),
            "editor" => Some(Self::Editor),
            "playtest" => Some(Self::Playtest),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct System {
    pub os: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    pub arch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    pub cpu_threads: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<Gpu>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<Display>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub origin: Origin,
    pub day: u64,
    pub seconds: f64,
    pub end: End,
    #[serde(default)]
    pub milestones: BTreeMap<String, f64>,
    #[serde(default)]
    pub timings: BTreeMap<String, Timing>,
    pub frames: Frames,
    #[serde(default)]
    pub scene: Scene,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_memory_mb: Option<u64>,
    #[serde(default)]
    pub graphics: BTreeMap<String, String>,
    #[serde(default)]
    pub counters: BTreeMap<String, u64>,
    #[serde(default)]
    pub log: Vec<LogLine>,
}

/// A breadcrumb or activity: a fixed identifier from Studio's own catalogs
/// (`command:file.save`), never free text.
pub fn is_catalog_key(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum End {
    Clean,
    Crashed,
    Lost,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timing {
    pub count: u64,
    pub total_seconds: f64,
    pub worst_seconds: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frames {
    pub count: u64,
    pub work: Histogram,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<Histogram>,
    pub hitches: Hitches,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stages: BTreeMap<String, StageTotal>,
}

pub const FRAME_STAGES: usize = 32;

pub const OTHER_STAGES: &str = "other";

pub const STAGE_SAMPLE_EVERY: u64 = 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageTotal {
    pub samples: u64,
    pub total_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Histogram {
    pub buckets: Vec<u64>,
    pub total_ms: f64,
    pub max_ms: f32,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            buckets: vec![0; FRAME_BUCKETS_MS.len() + 1],
            total_ms: 0.0,
            max_ms: 0.0,
        }
    }
}

impl Histogram {
    pub fn add(&mut self, ms: f32) {
        let ms = if ms.is_finite() { ms.max(0.0) } else { 0.0 };
        let bucket = FRAME_BUCKETS_MS
            .iter()
            .position(|bound| ms <= *bound)
            .unwrap_or(FRAME_BUCKETS_MS.len());
        if self.buckets.len() <= bucket {
            self.buckets.resize(FRAME_BUCKETS_MS.len() + 1, 0);
        }
        self.buckets[bucket] += 1;
        self.total_ms += f64::from(ms);
        self.max_ms = self.max_ms.max(ms);
    }

    pub fn count(&self) -> u64 {
        self.buckets.iter().sum()
    }

    pub fn quantile(&self, fraction: f64) -> f32 {
        let count = self.count();
        if count == 0 {
            return 0.0;
        }
        let wanted = ((count as f64) * fraction.clamp(0.0, 1.0)).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (index, bucket) in self.buckets.iter().enumerate() {
            seen += bucket;
            if seen >= wanted {
                return FRAME_BUCKETS_MS
                    .get(index)
                    .copied()
                    .unwrap_or(self.max_ms)
                    .min(self.max_ms.max(FRAME_BUCKETS_MS[0]));
            }
        }
        self.max_ms
    }

    pub fn merge(&mut self, other: &Self) {
        if self.buckets.len() < other.buckets.len() {
            self.buckets.resize(other.buckets.len(), 0);
        }
        for (into, from) in self.buckets.iter_mut().zip(&other.buckets) {
            *into += from;
        }
        self.total_ms += other.total_ms;
        self.max_ms = self.max_ms.max(other.max_ms);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hitches {
    pub over_50: u64,
    pub over_100: u64,
    pub over_250: u64,
    pub over_1000: u64,
    pub worst: Vec<Hitch>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hitch {
    pub at: f64,
    pub ms: f32,
    pub stages: Vec<Stage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub name: String,
    pub ms: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub instances: u64,
    pub parts: u64,
    pub entities: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogLine {
    pub level: String,
    pub area: String,
    pub message: String,
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Crash {
    pub origin: Origin,
    pub occurred_at: u64,
    pub cause: Cause,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default)]
    pub backtrace: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<Address>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Symbols>,
    #[serde(default)]
    pub log: Vec<String>,
    #[serde(default, skip_serializing_if = "Context::is_empty")]
    pub context: Context,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub module: String,
    pub offset: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbols {
    pub module: String,
    pub id: String,
}

impl Symbols {
    pub fn is_valid_id(id: &str) -> bool {
        (16..=64).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
    }
}

pub const STACK_LIMIT: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<Breadcrumb>,
}

impl Context {
    pub fn is_empty(&self) -> bool {
        self.activity.is_none() && self.recent.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Breadcrumb {
    pub id: String,
    pub ago: f64,
}

pub const BREADCRUMBS: usize = 10;

pub const HANG_SECONDS: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cause {
    Panic,
    Native,
    Fatal,
    Hang,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
}

pub fn round_up_pow2(count: u64) -> u64 {
    if count == 0 {
        0
    } else {
        count.checked_next_power_of_two().unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_and_weeks() {
        let saturday = 1_796_428_800 + 12 * 3600;
        assert_eq!(year_month(saturday), (2026, 12));
        assert_eq!(year_month(0), (1970, 1));
        assert_eq!(year_month(951_782_400), (2000, 2), "29 Feb 2000");
        let week = week_of(saturday);
        let monday = week_start(week);
        assert_eq!(year_month(monday), (2026, 11));
        assert_eq!((monday / 86_400 + 3) % 7, 0, "weeks start on Monday");
        assert_eq!(week_of(monday), week);
        assert_eq!(week_of(monday - 1), week - 1);
    }

    #[test]
    fn levels_nest() {
        assert!(!Level::Off.counts());
        assert!(Level::Count.counts() && !Level::Count.identified());
        assert!(Level::Crashes.crashes() && !Level::Crashes.performance());
        assert!(Level::Performance.performance() && Level::Performance.crashes());
        assert_eq!(Level::from_number(9), Level::Performance);
        assert_eq!(Level::from_number(-1), Level::Off);
    }
}
