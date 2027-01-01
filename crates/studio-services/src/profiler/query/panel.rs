use asterune_luau_contract::AstraType;
use serde::Serialize;

pub use super::request::Metric;
use crate::profiler::model::Store;

/// Data collection settings and retention limits for profiled processes.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    pub recording: bool,
    /// Astra functions are sampled.
    pub astra: bool,
    /// Scripts' own profiling scopes are kept.
    pub scopes: bool,
    pub interval_us: u32,
    /// Seconds of frames kept.
    pub history: f64,
    /// Bumped whenever the store changes.
    pub revision: u64,
}

impl Control {
    pub fn of(store: &Store, recording: bool, astra: bool, scopes: bool, interval_us: u32) -> Self {
        Self {
            recording,
            astra,
            scopes,
            interval_us,
            history: store.history_seconds,
            revision: store.revision,
        }
    }
}

/// One snapshot of the panel: the sources, and of the chosen one what the
/// request asked for.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Panel {
    pub revision: u64,
    pub history: f64,
    /// The category ids, in the order of every `cats` list.
    pub categories: Vec<String>,
    pub sources: Vec<SourceSummary>,
    /// The source shown (none while there is none).
    pub source: Option<String>,
    pub timeline: Option<Timeline>,
    /// The selection's statistics (none without frames).
    pub summary: Option<Summary>,
    pub baseline: Option<Baseline>,
    pub detail: Option<Detail>,
    pub control: Control,
    /// A playtest is running.
    pub running: bool,
}

/// A process or capture the store has frames of.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct SourceSummary {
    pub label: String,
    pub role: String,
    pub live: bool,
    /// The file a capture came from.
    pub capture: Option<String>,
    pub frames: usize,
    pub first: Option<u64>,
    pub last: Option<u64>,
    pub seconds: f64,
    pub fps: f64,
    pub astra: bool,
    pub scopes: bool,
    pub interval_us: Option<u32>,
    pub tick_hz: Option<f32>,
    pub gpu: bool,
    pub pid: Option<u32>,
}

/// The frame graph over the frames shown.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub from: u64,
    pub to: u64,
    pub first: Option<u64>,
    pub last: Option<u64>,
    pub count: usize,
    pub buckets: Vec<Bucket>,
    pub peak: f64,
    pub p50: f64,
    pub p95: f64,
    pub budget: f64,
    pub hitch: f64,
    /// The whole history, coarsely, for the overview strip.
    pub overview: Vec<Span>,
    /// The worst hitch since the frame the request said it had seen.
    pub new_hitch: Option<Hitch>,
    pub metric: Metric,
}

/// One bar of the graph: the worst frame of its frames.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Bucket {
    pub from: u64,
    pub to: u64,
    pub worst: u64,
    pub value: f64,
    /// The worst frame's time per category, in `Panel.categories` order.
    pub cats: Vec<f64>,
}

/// A run of frames and the most any of them took.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Span {
    pub from: u64,
    pub to: u64,
    pub value: f64,
}

/// A frame over the hitch threshold.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Hitch {
    pub seq: u64,
    pub value: f64,
}

/// Statistics of the selected frames.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub from: u64,
    pub to: u64,
    pub frames: usize,
    pub seconds: f64,
    pub fps: f64,
    /// Frames per second of the slowest 1%.
    pub fps_low: f64,
    pub interval: Option<Stats>,
    pub cpu: Option<Stats>,
    pub gpu: Option<Stats>,
    pub over_budget: usize,
    pub hitches: usize,
    pub worst: Option<u64>,
    pub categories: Vec<CategoryShare>,
    pub astra_ms: f64,
    pub samples: u64,
    pub astra_heap: Option<Memory>,
    pub resident: Option<Memory>,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Stats {
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
    pub min: f64,
}

/// A category's mean time per frame, and its share of the frame.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct CategoryShare {
    pub id: String,
    pub mean: f64,
    pub share: f64,
}

/// A memory counter over the selection, in its own unit.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Memory {
    pub latest: f64,
    pub peak: f64,
    pub first: f64,
}

/// Comparison summary and per-frame means keyed by track, script and function name.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Baseline {
    pub label: String,
    pub summary: Option<Summary>,
    pub tracks: std::collections::BTreeMap<String, f64>,
    pub scripts: std::collections::BTreeMap<String, f64>,
    /// Keyed `name|source|line`.
    pub functions: std::collections::BTreeMap<String, f64>,
}

/// The detail view the request asked for.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Detail {
    Breakdown { view: Breakdown },
    Frame { view: FrameDetail },
    Calltree { view: Calls },
    Flame { view: Flame },
    Scripts { view: Scripts },
    Scopes { view: Scopes },
    Counters { view: Counters },
}

/// The frame's tracks as a tree, mean time each.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Breakdown {
    pub rows: Vec<TrackRow>,
    pub cpu: f64,
    /// CPU time no track covers.
    pub untracked: f64,
    pub idle: f64,
    pub frames: usize,
    pub gpu: Vec<GpuPass>,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct TrackRow {
    pub id: String,
    pub label: String,
    pub category: String,
    pub depth: usize,
    pub mean: f64,
    pub p95: f64,
    pub max: f64,
    pub own: f64,
    pub share: f64,
    pub children: usize,
    pub open: bool,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct GpuPass {
    pub label: String,
    pub mean: f64,
    pub p95: f64,
    pub max: f64,
}

/// One frame, laid out in lanes.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct FrameDetail {
    pub seq: u64,
    pub index: u64,
    pub at: f64,
    pub dt: f64,
    pub cpu_ms: f64,
    pub gpu_ms: Option<f64>,
    pub budget: f64,
    /// Time per category, in `Panel.categories` order.
    pub cats: Vec<f64>,
    pub cpu: Vec<Lane>,
    /// Time the tracks cover.
    pub tracked: f64,
    pub gpu: Vec<GpuLane>,
    pub scopes: Vec<ScopeLane>,
    pub functions: Vec<FunctionRow>,
    pub counters: Vec<CounterValue>,
    pub previous: Option<u64>,
    pub next: Option<u64>,
}

/// A track's span in the frame.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Lane {
    pub id: String,
    pub label: String,
    pub category: String,
    pub start: f64,
    pub ms: f64,
    pub depth: usize,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct GpuLane {
    pub label: String,
    pub start: f64,
    pub ms: f64,
}

/// A script's profiling scope in the frame.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct ScopeLane {
    pub label: String,
    pub start: f64,
    pub ms: f64,
    pub depth: u32,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct CounterValue {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub value: f64,
}

/// A function's time, summed over every call path.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct FunctionRow {
    pub name: String,
    pub source: String,
    pub line: i32,
    pub kind: String,
    pub own: f64,
    pub total: f64,
    pub own_share: f64,
    pub share: f64,
    pub per_frame: f64,
    pub samples: u64,
}

/// The call tree, flattened to its open rows.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Calls {
    pub mode: CallMode,
    pub rows: Vec<CallRow>,
    /// Keys opened for the hottest path.
    pub opened: Vec<String>,
    pub total_ms: f64,
    pub frames: usize,
    pub per_frame: f64,
    pub functions: Vec<FunctionRow>,
}

/// Call tree orientation, with callers or callees at the top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize, AstraType)]
#[serde(rename_all = "kebab-case")]
pub enum CallMode {
    #[default]
    TopDown,
    BottomUp,
}

#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct CallRow {
    pub key: String,
    pub name: String,
    pub source: String,
    pub line: i32,
    pub kind: String,
    pub total: f64,
    pub own: f64,
    pub share: f64,
    pub own_share: f64,
    pub per_frame: f64,
    pub samples: u64,
    pub depth: usize,
    pub children: usize,
    pub open: bool,
    /// The row matches the query (rather than leading to one that does).
    #[serde(rename = "match")]
    pub matched: bool,
}

/// The flame graph's rectangles, from the focus down.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Flame {
    pub rects: Vec<FlameRect>,
    /// The path from the root to the focus.
    pub crumbs: Vec<Crumb>,
    pub total_ms: f64,
    pub frames: usize,
    pub focus: Option<String>,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct FlameRect {
    pub key: String,
    pub depth: usize,
    /// Start offset and width as fractions of the focused range.
    pub x: f64,
    pub width: f64,
    pub name: String,
    pub kind: String,
    pub total: f64,
    pub own: f64,
    pub source: String,
    pub line: i32,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Crumb {
    pub key: String,
    pub name: String,
    pub kind: String,
}

/// Astra time by script and by line.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Scripts {
    pub scripts: Vec<ScriptRow>,
    pub lines: Vec<LineRow>,
    pub total_ms: f64,
    pub per_frame: f64,
    pub frames: usize,
}

#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRow {
    pub source: String,
    pub own: f64,
    pub total: f64,
    pub native: f64,
    pub share: f64,
    pub total_share: f64,
    pub per_frame: f64,
    pub hottest: Option<HotFunction>,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct HotFunction {
    pub name: String,
    pub line: i32,
}

#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct LineRow {
    pub source: String,
    pub line: u32,
    /// The function the line is in.
    pub function_name: String,
    pub ms: f64,
    pub per_frame: f64,
    pub share: f64,
}

/// Scripts' profiling scopes, summed.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Scopes {
    pub rows: Vec<ScopeRow>,
    pub frames: usize,
}

#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct ScopeRow {
    pub label: String,
    pub total: f64,
    pub per_frame: f64,
    pub per_call: f64,
    pub calls: u64,
    pub calls_per_frame: f64,
    pub frames: u64,
    pub max: f64,
    pub share: f64,
}

/// Every counter's series over the frames shown, and its statistics over
/// the selection.
#[derive(Clone, Debug, Serialize, AstraType)]
pub struct Counters {
    pub counters: Vec<CounterSeries>,
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub struct CounterSeries {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub group: String,
    pub series: Vec<f64>,
    pub latest: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: f64,
}
