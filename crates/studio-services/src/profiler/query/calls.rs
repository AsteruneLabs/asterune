use super::*;

fn describe(tree: &CallTree, at: usize, depth: usize, open: bool, matched: bool) -> CallRow {
    let node = &tree.nodes[at];
    let key = &tree.keys[node.key as usize];
    let root = tree.nodes[0].total.max(1e-9);
    CallRow {
        key: format!("{:016x}", node.hash),
        name: key.name.clone(),
        source: key.source.clone(),
        line: key.line,
        kind: key.kind.clone(),
        total: ms(node.total),
        own: ms(node.own),
        share: round(node.total / root),
        own_share: round(node.own / root),
        per_frame: ms(node.total / tree.frames.max(1) as f64),
        samples: node.samples,
        depth,
        children: node.children.len(),
        open,
        matched,
    }
}

pub(super) fn function_rows(tree: &CallTree, limit: usize) -> Vec<FunctionRow> {
    let root = tree.nodes[0].total.max(1e-9);
    tree.function_totals(limit)
        .into_iter()
        .map(|row| FunctionRow {
            name: row.function.name.clone(),
            source: row.function.source.clone(),
            line: row.function.line,
            kind: row.function.kind.clone(),
            own: ms(row.own),
            total: ms(row.total),
            own_share: round(row.own / root),
            share: round(row.total / root),
            per_frame: ms(row.own / tree.frames.max(1) as f64),
            samples: row.samples,
        })
        .collect()
}

pub(super) fn call_tree(analysis: &Analysis, detail: &DetailQuery) -> Calls {
    let inverted = detail.mode == CallMode::BottomUp;
    let tree = analysis.tree(if inverted {
        Direction::BottomUp
    } else {
        Direction::TopDown
    });
    let functions = function_rows(analysis.tree(Direction::TopDown), 60);
    let mut open: HashSet<String> = detail.open.iter().cloned().collect();
    let mut opened = Vec::new();
    let root_total = tree.nodes[0].total;
    if detail.expand_hot && open.is_empty() && root_total > 0.0 {
        let mut at = 0;
        for _ in 0..16 {
            let Some(&hottest) = tree.sorted_children(at).first() else {
                break;
            };
            if tree.nodes[hottest].total < root_total * 0.1 {
                break;
            }
            let key = format!("{:016x}", tree.nodes[hottest].hash);
            open.insert(key.clone());
            opened.push(key);
            at = hottest;
        }
    }
    let query = detail.query.to_lowercase();
    let mut keep: Option<HashSet<usize>> = None;
    if !query.is_empty() {
        let mut kept = HashSet::new();
        for at in 1..tree.nodes.len() {
            if tree.matches(at, &query) {
                let mut up = at;
                while up != 0 && kept.insert(up) {
                    up = tree.nodes[up].parent;
                }
            }
        }
        keep = Some(kept);
    }
    let limit = detail.limit.unwrap_or(2_000);
    let mut rows = Vec::new();
    let mut stack: Vec<(usize, usize)> = tree
        .sorted_children(0)
        .into_iter()
        .rev()
        .map(|child| (child, 0))
        .collect();
    while let Some((at, depth)) = stack.pop() {
        if rows.len() >= limit {
            break;
        }
        if let Some(keep) = &keep
            && !keep.contains(&at)
        {
            continue;
        }
        let key = format!("{:016x}", tree.nodes[at].hash);
        let children = tree.nodes[at].children.len();
        let is_open = open.contains(&key) || (keep.is_some() && children > 0);
        let matched = !query.is_empty() && tree.matches(at, &query);
        rows.push(describe(tree, at, depth, is_open, matched));
        if is_open {
            for child in tree.sorted_children(at).into_iter().rev() {
                stack.push((child, depth + 1));
            }
        }
    }
    Calls {
        mode: detail.mode,
        rows,
        opened,
        total_ms: ms(root_total),
        frames: tree.frames,
        per_frame: ms(root_total / tree.frames.max(1) as f64),
        functions,
    }
}

pub(super) fn flame(analysis: &Analysis, detail: &DetailQuery) -> Flame {
    let tree = analysis.tree(Direction::TopDown);
    let focus = detail
        .focus
        .as_deref()
        .and_then(|key| tree.find(key))
        .unwrap_or(0);
    let total = tree.nodes[focus].total;
    let mut crumbs = Vec::new();
    let mut up = focus;
    while up != 0 {
        let key = &tree.keys[tree.nodes[up].key as usize];
        crumbs.push(Crumb {
            key: format!("{:016x}", tree.nodes[up].hash),
            name: key.name.clone(),
            kind: key.kind.clone(),
        });
        up = tree.nodes[up].parent;
    }
    crumbs.reverse();
    let mut rects = Vec::new();
    if total > 0.0 {
        let minimum = total * 0.0015;
        let mut stack: Vec<(usize, f64, usize)> = Vec::new();
        if focus == 0 {
            let mut offset = 0.0;
            for child in tree.sorted_children(0) {
                stack.push((child, offset, 0));
                offset += tree.nodes[child].total;
            }
        } else {
            stack.push((focus, 0.0, 0));
        }
        while let Some((at, offset, depth)) = stack.pop() {
            let node = &tree.nodes[at];
            if node.total < minimum || depth > 48 || rects.len() >= 3_000 {
                continue;
            }
            let key = &tree.keys[node.key as usize];
            rects.push(FlameRect {
                key: format!("{:016x}", node.hash),
                depth,
                x: round(offset / total),
                width: round(node.total / total),
                name: key.name.clone(),
                kind: key.kind.clone(),
                total: ms(node.total),
                own: ms(node.own),
                source: key.source.clone(),
                line: key.line,
            });
            let mut cursor = offset;
            for child in tree.sorted_children(at) {
                stack.push((child, cursor, depth + 1));
                cursor += tree.nodes[child].total;
            }
        }
    }
    Flame {
        rects,
        crumbs,
        total_ms: ms(total),
        frames: tree.frames,
        focus: (focus != 0).then(|| format!("{:016x}", tree.nodes[focus].hash)),
    }
}
