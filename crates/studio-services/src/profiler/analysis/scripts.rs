use std::collections::{HashMap, HashSet};

use super::samples::{Samples, functions_on_path};
use crate::profiler::model::{Frame, Source};
const CORE_SCRIPTS: &str = "(core scripts)";

pub(in crate::profiler) struct HotFunction {
    pub(in crate::profiler) name: String,
    pub(in crate::profiler) line: i32,
}
pub(in crate::profiler) struct ScriptTotal {
    pub(in crate::profiler) source: String,
    pub(in crate::profiler) own: f64,
    pub(in crate::profiler) total: f64,
    pub(in crate::profiler) native: f64,
    pub(in crate::profiler) hottest: Option<HotFunction>,
}
pub(in crate::profiler) struct LineTotal<'a> {
    pub(in crate::profiler) source: &'a str,
    pub(in crate::profiler) line: u32,
    pub(in crate::profiler) micros: f64,
    pub(in crate::profiler) function: &'a str,
}
pub(in crate::profiler) struct ScriptAnalysis<'a> {
    pub(in crate::profiler) scripts: Vec<ScriptTotal>,
    pub(in crate::profiler) lines: Vec<LineTotal<'a>>,
    pub(in crate::profiler) total: f64,
}

pub(super) fn analyze<'a>(
    source: &'a Source,
    chosen: &[&Frame],
    samples: &Samples,
) -> ScriptAnalysis<'a> {
    #[derive(Default)]
    struct Script {
        own: f64,
        total: f64,
        native: f64,
        hottest: HashMap<(String, i32), f64>,
    }
    let mut by_source: HashMap<String, Script> = HashMap::new();
    let mut lines: HashMap<(&str, u32), (f64, &str)> = HashMap::new();
    let mut core_functions: HashSet<(u16, u32)> = HashSet::new();
    let mut all = 0.0;
    for sample in &samples.nodes {
        let (epoch_id, node, micros) = (sample.epoch, sample.node, sample.micros);
        let Some(epoch) = source.epochs.get(epoch_id as usize) else {
            continue;
        };
        all += micros;
        let path: Vec<_> = functions_on_path(epoch, node).collect();
        let core = path
            .last()
            .and_then(|root| epoch.function(*root))
            .is_some_and(|root| root.kind == "core");
        if core {
            for function in &path {
                core_functions.insert((epoch_id, *function));
            }
            let script = by_source.entry(CORE_SCRIPTS.to_owned()).or_default();
            script.own += micros;
            script.total += micros;
            continue;
        }
        let mut owner: Option<&str> = None;
        let mut native = false;
        let mut owner_function = None;
        for function in &path {
            let Some(entry) = epoch.function(*function) else {
                continue;
            };
            if entry.kind == "native" {
                native = native || owner.is_none();
                continue;
            }
            if !entry.source.is_empty() {
                owner = Some(entry.source.as_str());
                owner_function = Some(entry);
                break;
            }
        }
        let owner = owner.unwrap_or("(engine)");
        let script = by_source.entry(owner.to_owned()).or_default();
        script.own += micros;
        if native {
            script.native += micros;
        }
        if let Some(function) = owner_function {
            *script
                .hottest
                .entry((function.name.clone(), function.line))
                .or_default() += micros;
        }
        let mut seen: HashSet<&str> = HashSet::new();
        for function in &path {
            if let Some(entry) = epoch.function(*function)
                && !entry.source.is_empty()
                && seen.insert(entry.source.as_str())
                && entry.source != owner
            {
                by_source.entry(entry.source.clone()).or_default().total += micros;
            }
        }
        if let Some(script) = by_source.get_mut(owner) {
            script.total += micros;
        }
    }
    for frame in chosen {
        let Some(epoch) = source.epoch(frame) else {
            continue;
        };
        for (function, line, micros) in &frame.wire.l {
            if core_functions.contains(&(frame.epoch, *function)) {
                continue;
            }
            let Some(entry) = epoch.function(*function) else {
                continue;
            };
            let slot = lines
                .entry((entry.source.as_str(), *line))
                .or_insert((0.0, entry.name.as_str()));
            slot.0 += f64::from(*micros);
        }
    }
    let mut rows: Vec<_> = by_source.into_iter().collect();
    rows.sort_by(|left, right| {
        right
            .1
            .own
            .total_cmp(&left.1.own)
            .then_with(|| left.0.cmp(&right.0))
    });
    let scripts = rows
        .into_iter()
        .map(|(source, script)| {
            let hottest = script
                .hottest
                .into_iter()
                .min_by(|left, right| {
                    right
                        .1
                        .total_cmp(&left.1)
                        .then_with(|| left.0.cmp(&right.0))
                })
                .map(|((name, line), _)| HotFunction { name, line });
            ScriptTotal {
                source,
                own: script.own,
                total: script.total,
                native: script.native,
                hottest,
            }
        })
        .collect();
    let mut hot: Vec<_> = lines.into_iter().collect();
    hot.sort_by(|left, right| {
        right
            .1
            .0
            .total_cmp(&left.1.0)
            .then_with(|| left.0.cmp(&right.0))
    });
    let lines = hot
        .into_iter()
        .map(|((source, line), (micros, function))| LineTotal {
            source,
            line,
            micros,
            function,
        })
        .collect();
    ScriptAnalysis {
        scripts,
        lines,
        total: all,
    }
}
