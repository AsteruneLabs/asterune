use super::*;

pub(super) fn counters(
    analysis: &Analysis,
    layout: &Layout,
    view: Range,
    detail: &DetailQuery,
) -> Counters {
    let source = analysis.source();
    let shown: Vec<&Frame> = frames(source, view).collect();
    let chosen = analysis.frames();
    let buckets = detail
        .buckets
        .unwrap_or(120)
        .clamp(4, 600)
        .min(shown.len().max(1));
    let rows: Vec<CounterSeries> = layout
        .header
        .counters
        .iter()
        .enumerate()
        .map(|(at, counter)| {
            let value = |frame: &&Frame| frame.wire.c.get(at).copied().unwrap_or_default();
            let mut series = Vec::with_capacity(buckets);
            for bucket in 0..buckets {
                let start = bucket * shown.len() / buckets;
                let end = ((bucket + 1) * shown.len() / buckets)
                    .max(start + 1)
                    .min(shown.len());
                if start >= end {
                    continue;
                }
                let slice = &shown[start..end];
                let total: f64 = slice.iter().map(value).sum();
                series.push(round(total / slice.len() as f64));
            }
            let values: Vec<f64> = chosen.iter().map(value).collect();
            CounterSeries {
                id: counter.id.clone(),
                label: counter.label.clone(),
                unit: counter.unit.clone(),
                group: counter.group.clone(),
                series,
                latest: values.last().copied(),
                min: values.iter().copied().reduce(f64::min),
                max: values.iter().copied().reduce(f64::max),
                mean: round(mean(&values)),
            }
        })
        .collect();
    Counters { counters: rows }
}
