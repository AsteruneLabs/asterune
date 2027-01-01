mod calls;
mod counters;
mod panel;
mod request;
mod scripts;
mod summary;
mod timeline;
mod tracks;
mod units;

use std::collections::HashSet;

use super::analysis::{Analysis, CallTree, Direction};
use super::model::{CATEGORIES, CATEGORY_COUNT, Frame, IDLE, Layout, Source, Store};
use super::selection::{Range, frames};
use calls::{call_tree, flame};
use counters::counters;
pub use panel::*;
pub use request::{CallMode, DetailKind, DetailQuery, Metric, Snapshot, Sort, View};
use scripts::{scopes, scripts};
use summary::{baseline, summary};
use timeline::{metric_of, timeline};
use tracks::{breakdown, frame_detail};
use units::{mean, ms, percentile, round, sorted};

fn visible(source: &Source, view: &View) -> Option<Range> {
    let first = source.first_seq()?;
    let last = source.last_seq()?;
    if view.follow || view.from.is_none() || view.to.is_none() {
        let seconds = view.seconds.unwrap_or(10.0).max(0.25);
        let newest = source.frames.back()?.at;
        let since = newest - seconds * 1_000.0;
        let start = source.frames.partition_point(|frame| frame.at < since);
        let from = source.frames.get(start).map_or(first, |frame| frame.seq);
        return Some(Range { from, to: last });
    }
    let from = view.from?.clamp(first, last);
    let to = view.to?.clamp(from, last);
    Some(Range { from, to })
}

fn source_summary(source: &Source) -> SourceSummary {
    let layout = source.layout.as_deref();
    let seconds = match (source.frames.front(), source.frames.back()) {
        (Some(first), Some(last)) => (last.at + f64::from(last.wire.dt) - first.at) / 1_000.0,
        _ => 0.0,
    };
    let recent: Vec<f64> = source
        .frames
        .iter()
        .rev()
        .take(60)
        .map(|frame| f64::from(frame.wire.dt))
        .collect();
    let epoch = source.epochs.last();
    SourceSummary {
        label: source.label.clone(),
        role: layout.map_or_else(String::new, |layout| layout.header.role.clone()),
        live: source.live,
        capture: source.capture.clone(),
        frames: source.frames.len(),
        first: source.first_seq(),
        last: source.last_seq(),
        seconds: round(seconds),
        fps: if recent.is_empty() {
            0.0
        } else {
            round(1_000.0 / mean(&recent).max(1e-6))
        },
        astra: epoch.is_some_and(|epoch| epoch.astra),
        scopes: epoch.is_some_and(|epoch| epoch.scopes),
        interval_us: epoch.map(|epoch| epoch.interval_us),
        tick_hz: layout.and_then(|layout| layout.header.tick_hz),
        gpu: layout.is_some_and(|layout| !layout.header.gpu.is_empty()),
        pid: layout.map(|layout| layout.header.pid),
    }
}

pub fn snapshot(store: &Store, request: &Snapshot) -> Panel {
    let chosen = request
        .source
        .as_deref()
        .and_then(|label| store.source(label))
        .or_else(|| {
            store
                .sources
                .iter()
                .find(|source| source.live && !source.frames.is_empty())
        })
        .or_else(|| {
            store
                .sources
                .iter()
                .find(|source| !source.frames.is_empty())
        })
        .or_else(|| store.sources.first());
    let mut answer = Panel {
        revision: store.revision,
        history: store.history_seconds,
        categories: CATEGORIES.iter().map(|id| (*id).to_owned()).collect(),
        sources: store.sources.iter().map(source_summary).collect(),
        source: None,
        timeline: None,
        summary: None,
        baseline: None,
        detail: None,
        control: Control::of(store, false, true, true, 250),
        running: false,
    };
    let Some(source) = chosen else {
        return answer;
    };
    answer.source = Some(source.label.clone());
    let (Some(layout), Some(view)) = (source.layout.as_deref(), visible(source, &request.view))
    else {
        return answer;
    };
    let budget = request.view.budget_ms.unwrap_or(1_000.0 / 60.0).max(0.1);
    let hitch = budget * request.view.hitch_factor.unwrap_or(2.0).max(1.0);
    answer.timeline = Some(timeline(source, view, &request.view, budget, hitch));
    let range = request.selection.map(Range::normalized).unwrap_or(view);
    let analysis = Analysis::new(source, frames(source, range));
    answer.summary = summary(&analysis, layout, budget, hitch);
    answer.baseline = request
        .baseline
        .as_deref()
        .filter(|label| *label != source.label)
        .and_then(|label| store.source(label))
        .and_then(|base| baseline(base, budget, hitch));
    answer.detail = request
        .detail
        .as_ref()
        .and_then(|detail| match detail.kind {
            DetailKind::Breakdown => Some(Detail::Breakdown {
                view: breakdown(&analysis, layout, detail),
            }),
            DetailKind::Frame => {
                let focus = request.frame.filter(|seq| source.frame(*seq).is_some());
                frame_detail(&analysis, layout, focus, request.view.metric, budget)
                    .map(|view| Detail::Frame { view })
            }
            DetailKind::Calltree => Some(Detail::Calltree {
                view: call_tree(&analysis, detail),
            }),
            DetailKind::Flame => Some(Detail::Flame {
                view: flame(&analysis, detail),
            }),
            DetailKind::Scripts => Some(Detail::Scripts {
                view: scripts(&analysis),
            }),
            DetailKind::Scopes => Some(Detail::Scopes {
                view: scopes(&analysis),
            }),
            DetailKind::Counters => Some(Detail::Counters {
                view: counters(&analysis, layout, view, detail),
            }),
        });
    answer
}
