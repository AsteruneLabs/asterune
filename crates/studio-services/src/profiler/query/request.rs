use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};

pub use super::panel::CallMode;
use crate::profiler::selection::Range;

/// Metric plotted in the graph.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, AstraType)]
#[serde(rename_all = "lowercase")]
pub enum Metric {
    #[default]
    Interval,
    Cpu,
    Gpu,
}

/// Frame range displayed in the graph.
#[derive(Clone, Debug, Default, Deserialize, AstraType)]
#[serde(rename_all = "camelCase", default)]
pub struct View {
    pub from: Option<u64>,
    pub to: Option<u64>,
    /// Show the newest `seconds`, whatever from/to say.
    pub follow: bool,
    pub seconds: Option<f64>,
    pub buckets: Option<usize>,
    pub metric: Metric,
    pub budget_ms: Option<f64>,
    pub hitch_factor: Option<f64>,
    /// Bars of the overview strip (none without).
    pub overview: Option<usize>,
    /// The newest frame already seen: a later hitch is reported.
    pub after: Option<u64>,
}

/// The detail views.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, AstraType)]
#[serde(rename_all = "lowercase")]
pub enum DetailKind {
    #[default]
    Breakdown,
    Frame,
    Calltree,
    Flame,
    Scripts,
    Scopes,
    Counters,
}

/// Sort order for child tracks in the breakdown.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, AstraType)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Time,
    Order,
}

/// Content displayed in the detail view.
#[derive(Clone, Debug, Default, Deserialize, AstraType)]
#[serde(rename_all = "camelCase", default)]
pub struct DetailQuery {
    pub kind: DetailKind,
    /// The rows unfolded (track ids, or call-tree keys).
    pub open: Vec<String>,
    pub mode: CallMode,
    /// The flame graph's focus.
    pub focus: Option<String>,
    pub sort: Sort,
    pub query: String,
    /// Unfold the call tree's hottest path.
    pub expand_hot: bool,
    /// Every row open, for the breakdown: what an agent's report reads.
    pub expand_all: bool,
    pub limit: Option<usize>,
    pub buckets: Option<usize>,
}

/// One snapshot's request.
#[derive(Clone, Debug, Default, Deserialize, AstraType)]
#[serde(rename_all = "camelCase", default)]
pub struct Snapshot {
    pub source: Option<String>,
    pub view: View,
    pub selection: Option<Range>,
    pub frame: Option<u64>,
    pub detail: Option<DetailQuery>,
    pub baseline: Option<String>,
}
