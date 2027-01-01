use std::collections::BTreeMap;

use super::*;

pub(super) fn counter_value(layout: &Layout, frame: &Frame, id: &str) -> Option<f64> {
    let at = layout
        .header
        .counters
        .iter()
        .position(|counter| counter.id == id)?;
    frame.wire.c.get(at).copied()
}

pub(super) fn summary(
    analysis: &Analysis,
    layout: &Layout,
    budget: f64,
    hitch: f64,
) -> Option<Summary> {
    let chosen = analysis.frames();
    if chosen.is_empty() {
        return None;
    }
    let intervals = sorted(
        chosen
            .iter()
            .map(|frame| f64::from(frame.wire.dt))
            .collect(),
    );
    let cpu = sorted(
        chosen
            .iter()
            .map(|frame| f64::from(frame.wire.cpu))
            .collect(),
    );
    let gpu = sorted(
        chosen
            .iter()
            .filter_map(|frame| frame.gpu_total().map(f64::from))
            .collect(),
    );
    let seconds: f64 = intervals.iter().sum::<f64>() / 1_000.0;
    let low = (intervals.len() / 100).max(1);
    let low_mean = mean(&intervals[intervals.len() - low..]);
    let worst = chosen
        .iter()
        .max_by(|left, right| left.wire.dt.total_cmp(&right.wire.dt))
        .map(|frame| frame.seq);
    let n = chosen.len() as f64;
    let mut totals = [0.0f64; CATEGORY_COUNT];
    for frame in chosen {
        for (slot, value) in totals.iter_mut().zip(frame.cats) {
            *slot += f64::from(value);
        }
    }
    let frame_mean = mean(&intervals);
    let categories: Vec<CategoryShare> = CATEGORIES
        .iter()
        .zip(totals)
        .map(|(id, total)| CategoryShare {
            id: (*id).to_owned(),
            mean: round(total / n),
            share: round(if frame_mean > 0.0 {
                total / n / frame_mean
            } else {
                0.0
            }),
        })
        .collect();
    let memory = |id: &str| {
        let values: Vec<f64> = chosen
            .iter()
            .filter_map(|frame| counter_value(layout, frame, id))
            .collect();
        Some(Memory {
            latest: *values.last()?,
            peak: values.iter().copied().fold(0.0, f64::max),
            first: *values.first()?,
        })
    };
    let sampled: f64 = chosen
        .iter()
        .flat_map(|frame| frame.wire.s.iter())
        .map(|(_, micros, _)| f64::from(*micros))
        .sum();
    let samples: u64 = chosen
        .iter()
        .flat_map(|frame| frame.wire.s.iter())
        .map(|(_, _, count)| u64::from(*count))
        .sum();
    let stats = |values: &[f64]| {
        Some(Stats {
            mean: round(mean(values)),
            p50: round(percentile(values, 0.5)),
            p95: round(percentile(values, 0.95)),
            p99: round(percentile(values, 0.99)),
            max: round(*values.last()?),
            min: round(*values.first()?),
        })
    };
    Some(Summary {
        from: chosen[0].seq,
        to: chosen[chosen.len() - 1].seq,
        frames: chosen.len(),
        seconds: round(seconds),
        fps: round(if seconds > 0.0 { n / seconds } else { 0.0 }),
        fps_low: round(if low_mean > 0.0 {
            1_000.0 / low_mean
        } else {
            0.0
        }),
        interval: stats(&intervals),
        cpu: stats(&cpu),
        gpu: stats(&gpu),
        over_budget: intervals.iter().filter(|value| **value > budget).count(),
        hitches: intervals.iter().filter(|value| **value > hitch).count(),
        worst,
        categories,
        astra_ms: ms(sampled / n),
        samples,
        astra_heap: memory("astraHeap"),
        resident: memory("resident"),
    })
}

pub(super) fn baseline(source: &Source, budget: f64, hitch: f64) -> Option<Baseline> {
    let (Some(layout), Some(first), Some(last)) = (
        source.layout.as_deref(),
        source.first_seq(),
        source.last_seq(),
    ) else {
        return None;
    };
    let range = Range {
        from: first,
        to: last,
    };
    let analysis = Analysis::new(source, frames(source, range));
    let chosen = analysis.frames();
    let n = chosen.len().max(1) as f64;
    let mut tracks = BTreeMap::new();
    for (at, track) in layout.header.tracks.iter().enumerate() {
        let total: f64 = chosen
            .iter()
            .map(|frame| f64::from(frame.wire.k.get(at).copied().unwrap_or_default()))
            .sum();
        tracks.insert(track.id.clone(), round(total / n));
    }
    for (at, label) in layout.header.gpu.iter().enumerate() {
        let total: f64 = chosen
            .iter()
            .filter_map(|frame| frame.wire.g.as_ref()?.get(at).copied())
            .map(f64::from)
            .sum();
        tracks.insert(format!("gpu.{label}"), round(total / n));
    }
    let mut by_script = BTreeMap::new();
    for row in &analysis.scripts().scripts {
        by_script.insert(row.source.clone(), ms(row.own / n));
    }
    let tree = analysis.tree(Direction::TopDown);
    let mut by_function = BTreeMap::new();
    for row in tree.function_totals(usize::MAX) {
        let key = format!(
            "{}|{}|{}",
            row.function.name, row.function.source, row.function.line
        );
        by_function.insert(key, ms(row.own / tree.frames.max(1) as f64));
    }
    Some(Baseline {
        label: source.label.clone(),
        summary: summary(&analysis, layout, budget, hitch),
        tracks,
        scripts: by_script,
        functions: by_function,
    })
}
