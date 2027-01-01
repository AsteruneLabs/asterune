use super::*;

pub(super) fn breakdown(analysis: &Analysis, layout: &Layout, detail: &DetailQuery) -> Breakdown {
    let chosen = analysis.frames();
    if chosen.is_empty() {
        return Breakdown {
            rows: Vec::new(),
            cpu: 0.0,
            untracked: 0.0,
            idle: 0.0,
            frames: 0,
            gpu: Vec::new(),
        };
    }
    let n = chosen.len() as f64;
    let open: HashSet<&str> = detail.open.iter().map(String::as_str).collect();
    let cpu_mean = chosen
        .iter()
        .map(|frame| f64::from(frame.wire.cpu))
        .sum::<f64>()
        / n;
    let tracks = layout.header.tracks.len();
    let mut means = vec![0.0f64; tracks];
    for frame in chosen {
        for (at, value) in frame.wire.k.iter().enumerate().take(tracks) {
            means[at] += f64::from(*value);
        }
    }
    for value in &mut means {
        *value /= n;
    }
    let mut owns = vec![0.0f64; tracks];
    for frame in chosen {
        for (at, slot) in owns.iter_mut().enumerate() {
            *slot += f64::from(layout.own(&frame.wire.k, at));
        }
    }
    fn dominant(layout: &Layout, owns: &[f64], at: usize) -> (f64, usize) {
        let mut best = (owns[at], layout.category[at]);
        for child in &layout.children[at] {
            let candidate = dominant(layout, owns, *child);
            if candidate.0 > best.0 {
                best = candidate;
            }
        }
        best
    }
    let by_time = detail.sort != Sort::Order;
    let mut rows = Vec::new();
    let limit = detail.limit.unwrap_or(1_500);
    let mut stack: Vec<usize> = Vec::new();
    let order = |list: &[usize]| {
        let mut list = list.to_vec();
        if by_time {
            list.sort_by(|left, right| means[*right].total_cmp(&means[*left]));
        }
        list
    };
    let mut roots = order(&layout.roots);
    roots.reverse();
    stack.extend(roots);
    let query = detail.query.to_lowercase();
    while let Some(at) = stack.pop() {
        if rows.len() >= limit {
            break;
        }
        let track = &layout.header.tracks[at];
        let values = sorted(
            chosen
                .iter()
                .map(|frame| f64::from(frame.wire.k.get(at).copied().unwrap_or_default()))
                .collect(),
        );
        let own = owns[at] / n;
        let is_open = detail.expand_all || open.contains(track.id.as_str());
        let has_children = !layout.children[at].is_empty();
        if !query.is_empty() && !track.label.to_lowercase().contains(&query) && !has_children {
            continue;
        }
        let category = if has_children {
            dominant(layout, &owns, at).1
        } else {
            layout.category[at]
        };
        rows.push(TrackRow {
            id: track.id.clone(),
            label: track.label.clone(),
            category: CATEGORIES[category].to_owned(),
            depth: layout.depth[at],
            mean: round(means[at]),
            p95: round(percentile(&values, 0.95)),
            max: round(values.last().copied().unwrap_or_default()),
            own: round(own),
            share: round(if cpu_mean > 0.0 {
                means[at] / cpu_mean
            } else {
                0.0
            }),
            children: layout.children[at].len(),
            open: is_open,
        });
        if (is_open || !query.is_empty()) && has_children {
            let mut children = order(&layout.children[at]);
            children.reverse();
            stack.extend(children);
        }
    }
    let tracked = layout.roots.iter().map(|root| means[*root]).sum::<f64>();
    let idle = chosen
        .iter()
        .map(|frame| f64::from((frame.wire.dt - frame.wire.cpu).max(0.0)))
        .sum::<f64>()
        / n;
    let gpu: Vec<GpuPass> = layout
        .header
        .gpu
        .iter()
        .enumerate()
        .map(|(at, label)| {
            let values = sorted(
                chosen
                    .iter()
                    .filter_map(|frame| frame.wire.g.as_ref()?.get(at).copied())
                    .map(f64::from)
                    .collect(),
            );
            GpuPass {
                label: label.clone(),
                mean: round(mean(&values)),
                p95: round(percentile(&values, 0.95)),
                max: round(values.last().copied().unwrap_or_default()),
            }
        })
        .filter(|row| row.max > 0.0)
        .collect();
    Breakdown {
        rows,
        cpu: round(cpu_mean),
        untracked: round((cpu_mean - tracked).max(0.0)),
        idle: round(idle),
        frames: chosen.len(),
        gpu,
    }
}

pub(super) fn frame_detail(
    analysis: &Analysis,
    layout: &Layout,
    seq: Option<u64>,
    metric: Metric,
    budget: f64,
) -> Option<FrameDetail> {
    let source = analysis.source();
    let chosen = seq.and_then(|seq| source.frame(seq)).or_else(|| {
        analysis
            .frames()
            .iter()
            .copied()
            .max_by(|left, right| metric_of(left, metric).total_cmp(&metric_of(right, metric)))
    });
    let frame = chosen?;
    let wire = &frame.wire;
    let mut cpu = Vec::new();
    fn place(layout: &Layout, tracks: &[f32], at: usize, start: f64, out: &mut Vec<Lane>) {
        let value = f64::from(tracks.get(at).copied().unwrap_or_default());
        if value < 0.0005 {
            return;
        }
        let track = &layout.header.tracks[at];
        out.push(Lane {
            id: track.id.clone(),
            label: track.label.clone(),
            category: CATEGORIES[layout.category[at]].to_owned(),
            start: round(start),
            ms: round(value),
            depth: layout.depth[at],
        });
        let mut cursor = start;
        for child in &layout.children[at] {
            place(layout, tracks, *child, cursor, out);
            cursor += f64::from(tracks.get(*child).copied().unwrap_or_default());
        }
    }
    let mut cursor = 0.0;
    for root in &layout.roots {
        place(layout, &wire.k, *root, cursor, &mut cpu);
        cursor += f64::from(wire.k.get(*root).copied().unwrap_or_default());
    }
    let mut gpu = Vec::new();
    if let Some(passes) = &wire.g {
        let mut cursor = 0.0;
        for (label, value) in layout.header.gpu.iter().zip(passes) {
            let value = f64::from(*value);
            if value >= 0.0005 {
                gpu.push(GpuLane {
                    label: label.clone(),
                    start: round(cursor),
                    ms: round(value),
                });
            }
            cursor += value;
        }
    }
    let epoch = source.epoch(frame);
    let spans: Vec<ScopeLane> = wire
        .z
        .iter()
        .map(|(label, start, micros, depth)| ScopeLane {
            label: epoch.map_or("?", |epoch| epoch.label(*label)).to_owned(),
            start: ms(f64::from(*start)),
            ms: ms(f64::from(*micros)),
            depth: *depth,
        })
        .collect();
    let frame_analysis = Analysis::new(source, std::iter::once(frame));
    let tree = frame_analysis.tree(Direction::TopDown);
    let functions = super::calls::function_rows(tree, 12);
    let counters: Vec<CounterValue> = layout
        .header
        .counters
        .iter()
        .zip(&wire.c)
        .map(|(counter, value)| CounterValue {
            id: counter.id.clone(),
            label: counter.label.clone(),
            unit: counter.unit.clone(),
            value: *value,
        })
        .collect();
    let position = source.position(frame.seq).unwrap_or_default();
    Some(FrameDetail {
        seq: frame.seq,
        index: wire.i,
        at: round(frame.at),
        dt: round(f64::from(wire.dt)),
        cpu_ms: round(f64::from(wire.cpu)),
        gpu_ms: frame.gpu_total().map(|total| round(f64::from(total))),
        budget: round(budget),
        cats: frame
            .cats
            .iter()
            .map(|value| round(f64::from(*value)))
            .collect(),
        cpu,
        tracked: round(cursor),
        gpu,
        scopes: spans,
        functions,
        counters,
        previous: position
            .checked_sub(1)
            .and_then(|at| source.frames.get(at))
            .map(|frame| frame.seq),
        next: source.frames.get(position + 1).map(|frame| frame.seq),
    })
}
