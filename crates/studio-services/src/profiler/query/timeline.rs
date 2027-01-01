use super::*;

pub(super) fn metric_of(frame: &Frame, metric: Metric) -> f64 {
    match metric {
        Metric::Interval => f64::from(frame.wire.dt),
        Metric::Cpu => f64::from(frame.wire.cpu),
        Metric::Gpu => f64::from(frame.gpu_total().unwrap_or_default()),
    }
}

pub(super) fn timeline(
    source: &Source,
    view: Range,
    request: &View,
    budget: f64,
    hitch: f64,
) -> Timeline {
    let metric = request.metric;
    let shown: Vec<&Frame> = frames(source, view).collect();
    let wanted = request.buckets.unwrap_or(240).clamp(8, 2_000);
    let count = shown.len();
    let buckets = wanted.min(count.max(1));
    let mut rows = Vec::with_capacity(buckets);
    let mut peak: f64 = 0.0;
    let mut values = Vec::with_capacity(count);
    for bucket in 0..buckets {
        let start = bucket * count / buckets;
        let end = ((bucket + 1) * count / buckets).max(start + 1).min(count);
        let Some(worst) = shown[start..end]
            .iter()
            .max_by(|left, right| metric_of(left, metric).total_cmp(&metric_of(right, metric)))
        else {
            continue;
        };
        let value = metric_of(worst, metric);
        peak = peak.max(value);
        let cats = worst
            .cats
            .iter()
            .enumerate()
            .map(|(index, share)| {
                round(match metric {
                    Metric::Interval => f64::from(*share),
                    Metric::Cpu if index == IDLE => 0.0,
                    Metric::Cpu => f64::from(*share),
                    Metric::Gpu if CATEGORIES[index] == "rendering" => value,
                    Metric::Gpu => 0.0,
                })
            })
            .collect();
        rows.push(Bucket {
            from: shown[start].seq,
            to: shown[end - 1].seq,
            worst: worst.seq,
            value: round(value),
            cats,
        });
    }
    for frame in &shown {
        values.push(metric_of(frame, metric));
    }
    let new_hitch = request.after.and_then(|after| {
        frames(
            source,
            Range {
                from: after.checked_add(1)?,
                to: source.last_seq()?,
            },
        )
        .filter(|frame| metric_of(frame, metric) >= hitch)
        .max_by(|left, right| metric_of(left, metric).total_cmp(&metric_of(right, metric)))
        .map(|frame| Hitch {
            seq: frame.seq,
            value: round(metric_of(frame, metric)),
        })
    });
    let values = sorted(values);
    let overview_buckets = request.overview.unwrap_or(0).min(1_000);
    let mut overview = Vec::new();
    if overview_buckets > 0 && !source.frames.is_empty() {
        let all = source.frames.len();
        let buckets = overview_buckets.min(all);
        for bucket in 0..buckets {
            let start = bucket * all / buckets;
            let end = ((bucket + 1) * all / buckets).max(start + 1).min(all);
            let value = source
                .frames
                .range(start..end)
                .map(|frame| metric_of(frame, metric))
                .fold(0.0, f64::max);
            overview.push(Span {
                from: source.frames[start].seq,
                to: source.frames[end - 1].seq,
                value: round(value),
            });
        }
    }
    Timeline {
        from: view.from,
        to: view.to,
        first: source.first_seq(),
        last: source.last_seq(),
        count,
        buckets: rows,
        peak: round(peak),
        p50: round(percentile(&values, 0.5)),
        p95: round(percentile(&values, 0.95)),
        budget: round(budget),
        hitch: round(hitch),
        overview,
        new_hitch,
        metric,
    }
}
