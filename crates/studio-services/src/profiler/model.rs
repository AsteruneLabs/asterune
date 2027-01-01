use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub(crate) const CATEGORIES: [&str; 10] = [
    "scripts",
    "physics",
    "animation",
    "rendering",
    "ui",
    "network",
    "audio",
    "engine",
    "wait",
    "idle",
];
pub(crate) const CATEGORY_COUNT: usize = CATEGORIES.len();
pub(crate) const ENGINE: usize = 7;
pub(crate) const IDLE: usize = 9;

pub(crate) const MAX_FRAMES: usize = 150_000;
pub(crate) const DEFAULT_HISTORY_SECONDS: f64 = 60.0;

pub(crate) fn category_index(name: &str) -> usize {
    CATEGORIES
        .iter()
        .position(|candidate| *candidate == name)
        .unwrap_or(ENGINE)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Track {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub category: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Counter {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub group: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Header {
    pub role: String,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub gpu: Vec<String>,
    #[serde(default)]
    pub counters: Vec<Counter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tick_hz: Option<f32>,
    #[serde(default)]
    pub astra: bool,
    #[serde(default)]
    pub scopes: bool,
    #[serde(default)]
    pub interval_us: u32,
    #[serde(default)]
    pub pid: u32,
}

impl Header {
    fn same_shape(&self, other: &Header) -> bool {
        self.role == other.role
            && self.tracks == other.tracks
            && self.gpu == other.gpu
            && self.counters == other.counters
    }
}

#[derive(Debug)]
pub(crate) struct Layout {
    pub header: Header,
    pub children: Vec<Vec<usize>>,
    pub roots: Vec<usize>,
    pub category: Vec<usize>,
    pub depth: Vec<usize>,
}

impl Layout {
    pub(crate) fn new(header: Header) -> Self {
        let index: HashMap<&str, usize> = header
            .tracks
            .iter()
            .enumerate()
            .map(|(at, track)| (track.id.as_str(), at))
            .collect();
        let parent: Vec<Option<usize>> = header
            .tracks
            .iter()
            .map(|track| {
                track
                    .parent
                    .as_deref()
                    .and_then(|parent| index.get(parent).copied())
            })
            .collect();
        let mut children = vec![Vec::new(); header.tracks.len()];
        let mut roots = Vec::new();
        for (at, parent) in parent.iter().enumerate() {
            match parent {
                Some(parent) if *parent != at => children[*parent].push(at),
                _ => roots.push(at),
            }
        }
        let mut depth = vec![0; header.tracks.len()];
        for at in 0..header.tracks.len() {
            let mut steps = 0;
            let mut up = parent[at];
            while let Some(next) = up {
                steps += 1;
                if steps > header.tracks.len() {
                    break;
                }
                up = parent[next];
            }
            depth[at] = steps;
        }
        let category = header
            .tracks
            .iter()
            .map(|track| category_index(&track.category))
            .collect();
        Self {
            header,
            children,
            roots,
            category,
            depth,
        }
    }

    pub(crate) fn own(&self, tracks: &[f32], at: usize) -> f32 {
        let whole = tracks.get(at).copied().unwrap_or_default();
        let children: f32 = self.children[at]
            .iter()
            .map(|child| tracks.get(*child).copied().unwrap_or_default())
            .sum();
        (whole - children).max(0.0)
    }

    pub(crate) fn categories(&self, frame: &WireFrame) -> [f32; CATEGORY_COUNT] {
        let mut out = [0.0; CATEGORY_COUNT];
        let mut tracked = 0.0;
        for at in 0..self.header.tracks.len() {
            out[self.category[at]] += self.own(&frame.k, at);
        }
        for root in &self.roots {
            tracked += frame.k.get(*root).copied().unwrap_or_default();
        }
        out[ENGINE] += (frame.cpu - tracked).max(0.0);
        out[IDLE] += (frame.dt - frame.cpu).max(0.0);
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Function {
    pub name: String,
    pub source: String,
    pub line: i32,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Epoch {
    pub number: u64,
    pub functions: Vec<Function>,
    pub nodes: Vec<[u32; 2]>,
    pub labels: Vec<String>,
    pub astra: bool,
    pub scopes: bool,
    pub interval_us: u32,
}

impl Epoch {
    pub(crate) fn function(&self, id: u32) -> Option<&Function> {
        self.functions.get((id as usize).checked_sub(1)?)
    }

    pub(crate) fn node(&self, id: u32) -> Option<[u32; 2]> {
        self.nodes.get((id as usize).checked_sub(1)?).copied()
    }

    pub(crate) fn label(&self, id: u32) -> &str {
        (id as usize)
            .checked_sub(1)
            .and_then(|at| self.labels.get(at))
            .map_or("?", String::as_str)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct WireFrame {
    pub i: u64,
    pub t: f64,
    pub dt: f32,
    pub cpu: f32,
    #[serde(default)]
    pub k: Vec<f32>,
    #[serde(default)]
    pub g: Option<Vec<f32>>,
    #[serde(default)]
    pub c: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub s: Vec<(u32, f32, u32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub l: Vec<(u32, u32, f32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub m: Vec<(u32, f32, u32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub z: Vec<(u32, f32, f32, u32)>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct WireDict {
    #[serde(default)]
    functions: Vec<(u32, String, String, i32, String)>,
    #[serde(default)]
    nodes: Vec<[u32; 3]>,
    #[serde(default)]
    labels: Vec<(u32, String)>,
}

#[derive(Debug, Deserialize)]
pub struct WireBatch {
    epoch: u64,
    #[serde(default)]
    header: Option<Header>,
    #[serde(default)]
    dict: Option<WireDict>,
    #[serde(default)]
    frames: Vec<WireFrame>,
}

#[derive(Deserialize)]
struct Envelope {
    profile: WireBatch,
}

pub fn profile_record(line: &str, prefix: &str) -> Option<WireBatch> {
    let record = line.strip_prefix(prefix)?;
    if !record.starts_with("{\"profile\"") {
        return None;
    }
    serde_json::from_str::<Envelope>(record)
        .ok()
        .map(|envelope| envelope.profile)
}

#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub seq: u64,
    pub at: f64,
    pub epoch: u16,
    pub cats: [f32; CATEGORY_COUNT],
    pub wire: Arc<WireFrame>,
}

impl Frame {
    pub(crate) fn gpu_total(&self) -> Option<f32> {
        self.wire.g.as_ref().map(|passes| passes.iter().sum())
    }
}

#[derive(Debug)]
pub struct Source {
    pub label: String,
    pub live: bool,
    pub capture: Option<String>,
    pub(crate) layout: Option<Arc<Layout>>,
    pub(crate) epochs: Vec<Arc<Epoch>>,
    pub(crate) frames: VecDeque<Frame>,
    pub(crate) next_seq: u64,
    wire_epoch: Option<u64>,
    base: f64,
    stale: bool,
}

impl Source {
    pub(crate) fn new(label: &str) -> Self {
        Self {
            label: label.to_owned(),
            live: true,
            capture: None,
            layout: None,
            epochs: Vec::new(),
            frames: VecDeque::new(),
            next_seq: 1,
            wire_epoch: None,
            base: 0.0,
            stale: false,
        }
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn epoch_astra_flags(
        &self,
    ) -> impl ExactSizeIterator<Item = bool> + DoubleEndedIterator + '_ {
        self.epochs.iter().map(|epoch| epoch.astra)
    }

    pub fn first_seq(&self) -> Option<u64> {
        self.frames.front().map(|frame| frame.seq)
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.frames.back().map(|frame| frame.seq)
    }

    pub(crate) fn position(&self, seq: u64) -> Option<usize> {
        let first = self.first_seq()?;
        let at = seq.checked_sub(first)? as usize;
        (at < self.frames.len()).then_some(at)
    }

    pub(crate) fn frame(&self, seq: u64) -> Option<&Frame> {
        self.frames.get(self.position(seq)?)
    }

    pub fn excerpt(&self, range: Option<super::Range>) -> Source {
        Source {
            label: self.label.clone(),
            live: false,
            capture: self.capture.clone(),
            layout: self.layout.clone(),
            epochs: self.epochs.clone(),
            frames: super::selection::selected(self, range).cloned().collect(),
            next_seq: self.next_seq,
            wire_epoch: self.wire_epoch,
            base: self.base,
            stale: self.stale,
        }
    }

    pub(crate) fn epoch(&self, frame: &Frame) -> Option<&Epoch> {
        self.epochs.get(frame.epoch as usize).map(Arc::as_ref)
    }

    fn clear_frames(&mut self) {
        self.frames.clear();
        self.epochs.clear();
        self.wire_epoch = None;
        self.base = 0.0;
    }

    fn ingest(&mut self, batch: WireBatch) {
        if std::mem::take(&mut self.stale) {
            self.clear_frames();
            self.layout = None;
        }
        if self.wire_epoch != Some(batch.epoch) {
            let Some(header) = batch.header else {
                return;
            };
            let reshaped = self
                .layout
                .as_ref()
                .is_none_or(|layout| !layout.header.same_shape(&header));
            if reshaped {
                self.clear_frames();
            }
            self.base = self
                .frames
                .back()
                .map_or(0.0, |frame| frame.at + f64::from(frame.wire.dt));
            self.epochs.push(Arc::new(Epoch {
                number: batch.epoch,
                astra: header.astra,
                scopes: header.scopes,
                interval_us: header.interval_us,
                ..Epoch::default()
            }));
            self.layout = Some(Arc::new(Layout::new(header)));
            self.wire_epoch = Some(batch.epoch);
        } else if let Some(header) = batch.header {
            self.layout = Some(Arc::new(Layout::new(header)));
        }
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let slot = self.epochs.len() - 1;
        if let Some(dict) = batch.dict {
            let epoch = Arc::make_mut(&mut self.epochs[slot]);
            for (id, name, source, line, kind) in dict.functions {
                let at = id.saturating_sub(1) as usize;
                if epoch.functions.len() < at {
                    epoch.functions.resize(
                        at,
                        Function {
                            name: "?".into(),
                            source: String::new(),
                            line: -1,
                            kind: "other".into(),
                        },
                    );
                }
                let function = Function {
                    name,
                    source,
                    line,
                    kind,
                };
                if at < epoch.functions.len() {
                    epoch.functions[at] = function;
                } else {
                    epoch.functions.push(function);
                }
            }
            for [id, parent, function] in dict.nodes {
                let at = id.saturating_sub(1) as usize;
                if epoch.nodes.len() < at {
                    epoch.nodes.resize(at, [0, 0]);
                }
                if at < epoch.nodes.len() {
                    epoch.nodes[at] = [parent, function];
                } else {
                    epoch.nodes.push([parent, function]);
                }
            }
            for (id, label) in dict.labels {
                let at = id.saturating_sub(1) as usize;
                if epoch.labels.len() < at {
                    epoch.labels.resize(at, "?".into());
                }
                if at < epoch.labels.len() {
                    epoch.labels[at] = label;
                } else {
                    epoch.labels.push(label);
                }
            }
        }
        for wire in batch.frames {
            let cats = layout.categories(&wire);
            let at = self.base + wire.t;
            self.frames.push_back(Frame {
                seq: self.next_seq,
                at,
                epoch: slot as u16,
                cats,
                wire: Arc::new(wire),
            });
            self.next_seq += 1;
        }
    }

    pub(crate) fn load(
        &mut self,
        header: Header,
        epochs: Vec<Epoch>,
        frames: Vec<(u16, f64, WireFrame)>,
    ) {
        self.clear_frames();
        let layout = Arc::new(Layout::new(header));
        self.epochs = epochs.into_iter().map(Arc::new).collect();
        for (epoch, at, wire) in frames {
            let cats = layout.categories(&wire);
            self.frames.push_back(Frame {
                seq: self.next_seq,
                at,
                epoch,
                cats,
                wire: Arc::new(wire),
            });
            self.next_seq += 1;
        }
        self.layout = Some(layout);
        self.live = false;
    }

    fn trim(&mut self, history_ms: f64) {
        let Some(newest) = self.frames.back().map(|frame| frame.at) else {
            return;
        };
        while self.frames.len() > MAX_FRAMES
            || self
                .frames
                .front()
                .is_some_and(|frame| newest - frame.at > history_ms)
        {
            self.frames.pop_front();
        }
        self.trim_epochs();
    }

    fn trim_epochs(&mut self) {
        let unused = self.frames.front().map_or_else(
            || self.epochs.len().saturating_sub(1),
            |frame| frame.epoch as usize,
        );
        if unused == 0 {
            return;
        }
        self.epochs.drain(..unused);
        for frame in &mut self.frames {
            frame.epoch -= unused as u16;
        }
    }
}

#[derive(Debug)]
pub struct Store {
    pub sources: Vec<Source>,
    pub history_seconds: f64,
    pub revision: u64,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            sources: Vec::new(),
            history_seconds: DEFAULT_HISTORY_SECONDS,
            revision: 0,
        }
    }
}

impl Store {
    pub fn source(&self, label: &str) -> Option<&Source> {
        self.sources.iter().find(|source| source.label == label)
    }

    pub fn source_mut(&mut self, label: &str) -> &mut Source {
        match self.sources.iter().position(|source| source.label == label) {
            Some(at) => &mut self.sources[at],
            None => {
                self.sources.push(Source::new(label));
                self.sources.last_mut().expect("just pushed")
            }
        }
    }

    pub fn ingest(&mut self, label: &str, batch: WireBatch) {
        let history = self.history_seconds * 1_000.0;
        let source = self.source_mut(label);
        source.live = true;
        source.ingest(batch);
        source.trim(history);
        self.revision += 1;
    }

    pub fn begin_run(&mut self) {
        for source in &mut self.sources {
            if source.capture.is_none() {
                source.live = false;
                source.stale = true;
            }
        }
        self.revision += 1;
    }

    pub fn end_run(&mut self) {
        for source in &mut self.sources {
            if source.capture.is_none() {
                source.live = false;
            }
        }
        self.revision += 1;
    }

    pub fn clear(&mut self, label: Option<&str>) {
        match label {
            Some(label) => {
                if let Some(source) = self.sources.iter_mut().find(|source| source.label == label) {
                    if source.capture.is_some() {
                        self.sources.retain(|source| source.label != label);
                    } else {
                        source.frames.clear();
                        source.trim_epochs();
                    }
                }
            }
            None => {
                self.sources.retain(|source| source.capture.is_none());
                for source in &mut self.sources {
                    source.frames.clear();
                    source.trim_epochs();
                }
            }
        }
        self.revision += 1;
    }

    pub fn set_history(&mut self, seconds: f64) {
        self.history_seconds = seconds.clamp(5.0, 900.0);
        let history = self.history_seconds * 1_000.0;
        for source in &mut self.sources {
            if source.capture.is_none() {
                source.trim(history);
            }
        }
        self.revision += 1;
    }

    pub(crate) fn add_capture(
        &mut self,
        name: &str,
        path: &str,
        header: Header,
        epochs: Vec<Epoch>,
        frames: Vec<(u16, f64, WireFrame)>,
    ) -> String {
        let mut label = format!("{name} (capture)");
        let mut serial = 2;
        while self.source(&label).is_some() {
            label = format!("{name} (capture {serial})");
            serial += 1;
        }
        let mut source = Source::new(&label);
        source.capture = Some(path.to_owned());
        source.load(header, epochs, frames);
        self.sources.push(source);
        self.revision += 1;
        label
    }
}
