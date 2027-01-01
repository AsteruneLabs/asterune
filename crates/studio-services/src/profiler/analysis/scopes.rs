use std::collections::HashMap;

use crate::profiler::model::{Frame, Source};

pub(in crate::profiler) struct ScopeTotal<'a> {
    pub(in crate::profiler) label: &'a str,
    pub(in crate::profiler) total: f64,
    pub(in crate::profiler) calls: u64,
    pub(in crate::profiler) frames: u64,
    pub(in crate::profiler) max: f64,
}

pub(super) fn analyze<'a>(source: &'a Source, frames: &[&Frame]) -> Vec<ScopeTotal<'a>> {
    struct Scope<'a> {
        total: ScopeTotal<'a>,
        last_frame: Option<u64>,
        frame_micros: f64,
    }
    let mut by_label = HashMap::new();
    for frame in frames {
        let Some(epoch) = source.epoch(frame) else {
            continue;
        };
        for (label, micros, count) in &frame.wire.m {
            let label = epoch.label(*label);
            let scope = by_label.entry(label).or_insert_with(|| Scope {
                total: ScopeTotal {
                    label,
                    total: 0.0,
                    calls: 0,
                    frames: 0,
                    max: 0.0,
                },
                last_frame: None,
                frame_micros: 0.0,
            });
            if scope.last_frame != Some(frame.seq) {
                scope.last_frame = Some(frame.seq);
                scope.frame_micros = 0.0;
                scope.total.frames += 1;
            }
            let micros = f64::from(*micros);
            scope.total.total += micros;
            scope.total.calls += u64::from(*count);
            scope.frame_micros += micros;
            scope.total.max = scope.total.max.max(scope.frame_micros);
        }
    }
    let mut rows: Vec<_> = by_label.into_values().map(|scope| scope.total).collect();
    rows.sort_by(|left, right| {
        right
            .total
            .total_cmp(&left.total)
            .then_with(|| left.label.cmp(right.label))
    });
    rows
}
