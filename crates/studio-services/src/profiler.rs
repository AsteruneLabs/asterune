mod analysis;
mod capture;
mod model;
mod query;
mod selection;

pub use capture::{CAPTURE_EXTENSION, Capture, chrome_trace, read_capture, write_capture};
pub use model::{Source, Store, profile_record};
pub use query::{
    Baseline, Breakdown, Bucket, CallMode, CallRow, Calls, CategoryShare, Control, CounterSeries,
    CounterValue, Counters, Crumb, Detail, DetailKind, DetailQuery, Flame, FlameRect, FrameDetail,
    FunctionRow, GpuLane, GpuPass, Hitch, HotFunction, Lane, LineRow, Memory, Metric, Panel,
    ScopeLane, ScopeRow, Scopes, ScriptRow, Scripts, Snapshot, Sort, SourceSummary, Span, Stats,
    Summary, Timeline, TrackRow, View, snapshot,
};
pub use selection::Range;

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod fixture;
