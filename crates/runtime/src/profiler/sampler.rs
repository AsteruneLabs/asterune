use asterune_platform::time::Instant;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32};

use parking_lot::Mutex;

static SAMPLING: AtomicBool = AtomicBool::new(false);
static SCOPES: AtomicBool = AtomicBool::new(false);
static INTERVAL_US: AtomicU32 = AtomicU32::new(250);
static EPOCH: AtomicU32 = AtomicU32::new(0);

const CLOCK_EVERY: u32 = 8;
const MAX_SCOPE_DEPTH: usize = 128;
const MAX_SPANS: usize = 512;

pub(super) fn configure(sampling: bool, scopes: bool, interval_us: u32) {
    INTERVAL_US.store(interval_us.max(1), Relaxed);
    SAMPLING.store(sampling, Relaxed);
    SCOPES.store(scopes, Relaxed);
}

pub fn sampling() -> bool {
    SAMPLING.load(Relaxed)
}

pub fn scopes() -> bool {
    SCOPES.load(Relaxed)
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct FunctionEntry {
    pub id: u32,
    pub name: String,
    pub source: String,
    pub line: i32,
    pub kind: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dictionary {
    pub functions: Vec<FunctionEntry>,
    pub nodes: Vec<[u32; 3]>,
    pub labels: Vec<(u32, String)>,
}

impl Dictionary {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.nodes.is_empty() && self.labels.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameSamples {
    pub nodes: Vec<(u32, u64, u32)>,
    pub lines: Vec<(u32, u32, u64)>,
    pub scopes: Vec<(u32, u64, u32)>,
    pub spans: Vec<(u32, u64, u64, u32)>,
}

impl FrameSamples {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.scopes.is_empty()
    }
}

#[derive(Default)]
struct Book {
    by_hash: HashMap<u64, Vec<u32>>,
    functions: Vec<FunctionEntry>,
    functions_sent: usize,
    nodes: HashMap<(u32, u32), u32>,
    node_list: Vec<[u32; 3]>,
    nodes_sent: usize,
    labels: HashMap<String, u32>,
    label_list: Vec<(u32, String)>,
    labels_sent: usize,
    unattributed: Option<u32>,
    pending: Pending,
}

#[derive(Default)]
struct Pending {
    nodes: HashMap<u32, (u64, u32)>,
    lines: HashMap<(u32, u32), u64>,
    scopes: HashMap<u32, (u64, u32)>,
    spans: Vec<(u32, u64, u64, u32)>,
    frame_start: Option<Instant>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with_book<R>(body: impl FnOnce(&mut Book) -> R) -> R {
    let mut guard = BOOK.lock();
    body(guard.get_or_insert_with(Book::default))
}

fn hash(parts: &[&[u8]], line: i32) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for part in parts {
        for byte in part.iter().copied().chain([0xff]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash ^ (line as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

impl Book {
    fn function(&mut self, name: &[u8], source: &[u8], line: i32, kind: &'static str) -> u32 {
        let key = hash(&[name, source, kind.as_bytes()], line);
        if let Some(ids) = self.by_hash.get(&key) {
            for &id in ids {
                let entry = &self.functions[id as usize - 1];
                if entry.line == line
                    && entry.kind == kind
                    && entry.name.as_bytes() == name
                    && entry.source.as_bytes() == source
                {
                    return id;
                }
            }
        }
        let id = self.functions.len() as u32 + 1;
        self.functions.push(FunctionEntry {
            id,
            name: String::from_utf8_lossy(name).into_owned(),
            source: String::from_utf8_lossy(source).into_owned(),
            line,
            kind,
        });
        self.by_hash.entry(key).or_default().push(id);
        id
    }

    fn node(&mut self, parent: u32, function: u32) -> u32 {
        if let Some(&id) = self.nodes.get(&(parent, function)) {
            return id;
        }
        let id = self.node_list.len() as u32 + 1;
        self.node_list.push([id, parent, function]);
        self.nodes.insert((parent, function), id);
        id
    }

    fn label(&mut self, label: &str) -> u32 {
        if let Some(&id) = self.labels.get(label) {
            return id;
        }
        let id = self.label_list.len() as u32 + 1;
        self.label_list.push((id, label.to_owned()));
        self.labels.insert(label.to_owned(), id);
        id
    }

    fn unattributed(&mut self) -> Last {
        let node = match self.unattributed {
            Some(node) => node,
            None => {
                let function = self.function(b"(short resumes)", b"", -1, "other");
                let node = self.node(0, function);
                self.unattributed = Some(node);
                node
            }
        };
        Last {
            node,
            function: self.node_list[node as usize - 1][2],
            line: 0,
        }
    }

    fn charge(&mut self, last: Last, nanos: u64, sampled: bool) {
        let slot = self.pending.nodes.entry(last.node).or_default();
        slot.0 += nanos;
        slot.1 += u32::from(sampled);
        if last.line > 0 {
            *self
                .pending
                .lines
                .entry((last.function, last.line))
                .or_default() += nanos;
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Last {
    node: u32,
    function: u32,
    line: u32,
}

#[derive(Default)]
struct Local {
    depth: u32,
    mark: Option<Instant>,
    last: Option<Last>,
    saved: Vec<Option<Last>>,
    ticks: u32,
    fresh: bool,
    scopes: Vec<(u32, Instant)>,
    skipped_scopes: usize,
    epoch: u32,
}

impl Local {
    fn current(&mut self) {
        let epoch = EPOCH.load(Relaxed);
        if self.epoch != epoch {
            self.epoch = epoch;
            self.last = None;
            self.saved.iter_mut().for_each(|saved| *saved = None);
            self.scopes.clear();
            self.skipped_scopes = 0;
        }
    }
}

thread_local! {
    static LOCAL: RefCell<Local> = RefCell::new(Local::default());
}

fn nanos(from: Instant, to: Instant) -> u64 {
    to.saturating_duration_since(from).as_nanos() as u64
}

fn settle(local: &mut Local, now: Instant) {
    let Some(mark) = local.mark else {
        return;
    };
    let spent = nanos(mark, now);
    if spent > 0 {
        let last = local.last;
        with_book(|book| {
            let last = last.unwrap_or_else(|| book.unattributed());
            book.charge(last, spent, false);
        });
    }
    local.mark = Some(now);
}

pub fn enter() {
    if !SAMPLING.load(Relaxed) {
        return;
    }
    LOCAL.with(|local| {
        let Ok(mut local) = local.try_borrow_mut() else {
            return;
        };
        local.current();
        let now = Instant::now();
        if local.depth > 0 {
            settle(&mut local, now);
            let last = local.last.take();
            local.saved.push(last);
        }
        local.depth += 1;
        local.mark = Some(now);
        local.fresh = true;
    });
}

pub struct Entered(());

impl Default for Entered {
    fn default() -> Self {
        Self::new()
    }
}

impl Entered {
    pub fn new() -> Self {
        enter();
        Self(())
    }
}

impl Drop for Entered {
    fn drop(&mut self) {
        leave();
    }
}

pub fn leave() {
    LOCAL.with(|local| {
        let Ok(mut local) = local.try_borrow_mut() else {
            return;
        };
        if local.depth == 0 {
            return;
        }
        local.current();
        let now = Instant::now();
        if SAMPLING.load(Relaxed) {
            settle(&mut local, now);
        }
        local.depth -= 1;
        if local.depth > 0 {
            local.last = local.saved.pop().flatten();
            local.mark = Some(now);
            local.fresh = false;
        } else {
            local.mark = None;
            local.last = None;
            local.saved.clear();
        }
    });
}

#[derive(Clone, Copy, Default)]
pub struct ScriptFrame<'a> {
    pub name: &'a [u8],
    pub source: &'a [u8],
    pub what: &'a [u8],
    pub line: i32,
    pub current: i32,
}

pub fn sample(
    in_core_scripts: impl FnOnce() -> bool,
    walk: impl FnOnce(&mut dyn FnMut(ScriptFrame<'_>)),
) {
    LOCAL.with(|local| {
        let Ok(mut local) = local.try_borrow_mut() else {
            return;
        };
        if local.depth == 0 {
            return;
        }
        local.ticks = local.ticks.wrapping_add(1);
        if !local.fresh && !local.ticks.is_multiple_of(CLOCK_EVERY) {
            return;
        }
        let now = Instant::now();
        let mark = local.mark.unwrap_or(now);
        let spent = nanos(mark, now);
        if !local.fresh && spent < u64::from(INTERVAL_US.load(Relaxed)) * 1_000 {
            return;
        }
        local.fresh = false;
        local.current();
        let core = in_core_scripts();
        let last = with_book(|book| {
            let mut parent = 0;
            let mut leaf = None;
            if core {
                let function = book.function(b"Core scripts", b"", -1, "core");
                parent = book.node(0, function);
            }
            walk(&mut |frame| {
                let what = frame.what;
                let source = frame.source;
                let shim = source.starts_with(b"=__mlua");
                let kind = if what == b"C" || shim {
                    "native"
                } else if what == b"main" || frame.line == 0 {
                    "script"
                } else {
                    "lua"
                };
                let (name, source, line) = if shim {
                    (&b""[..], &b""[..], -1)
                } else if kind == "native" {
                    (frame.name, &b""[..], frame.line)
                } else {
                    (frame.name, source, frame.line)
                };
                if shim
                    && leaf.is_some_and(|last: Last| {
                        book.functions[last.function as usize - 1].kind == "native"
                    })
                {
                    return;
                }
                let function = book.function(name, source, line, kind);
                parent = book.node(parent, function);
                leaf = Some(Last {
                    node: parent,
                    function,
                    line: frame.current.max(0) as u32,
                });
            });
            let last = leaf.unwrap_or_else(|| book.unattributed());
            book.charge(last, spent, true);
            last
        });
        local.last = Some(last);
        local.mark = Some(Instant::now());
    });
}

pub fn scope_begin(label: &str) {
    if !SCOPES.load(Relaxed) {
        return;
    }
    LOCAL.with(|local| {
        if let Ok(mut local) = local.try_borrow_mut() {
            local.current();
            if local.scopes.len() >= MAX_SCOPE_DEPTH {
                local.skipped_scopes += 1;
                return;
            }
            let id = with_book(|book| book.label(label));
            local.scopes.push((id, Instant::now()));
        }
    });
}

pub fn scope_end() {
    let closed = LOCAL.with(|local| {
        let mut local = local.try_borrow_mut().ok()?;
        local.current();
        if local.skipped_scopes > 0 {
            local.skipped_scopes -= 1;
            return None;
        }
        let (label, start) = local.scopes.pop()?;
        Some((label, start, local.scopes.len() as u32))
    });
    let Some((label, start, depth)) = closed else {
        return;
    };
    if !SCOPES.load(Relaxed) {
        return;
    }
    let now = Instant::now();
    let spent = nanos(start, now);
    with_book(|book| {
        let slot = book.pending.scopes.entry(label).or_default();
        slot.0 += spent;
        slot.1 += 1;
        if book.pending.spans.len() < MAX_SPANS {
            let visible_start = book
                .pending
                .frame_start
                .map_or(start, |frame| frame.max(start));
            let offset = book
                .pending
                .frame_start
                .map_or(0, |frame| nanos(frame, visible_start));
            book.pending
                .spans
                .push((label, offset, nanos(visible_start, now), depth));
        }
    });
}

pub fn begin_frame(at: Instant) {
    with_book(|book| book.pending.frame_start = Some(at));
}

pub fn take_frame() -> FrameSamples {
    with_book(|book| {
        let pending = &mut book.pending;
        pending.frame_start = None;
        let mut nodes: Vec<(u32, u64, u32)> = pending
            .nodes
            .drain()
            .map(|(node, (time, samples))| (node, time, samples))
            .collect();
        nodes.sort_unstable_by_key(|entry| entry.0);
        let mut lines: Vec<(u32, u32, u64)> = pending
            .lines
            .drain()
            .map(|((function, line), time)| (function, line, time))
            .collect();
        lines.sort_unstable();
        let mut scopes: Vec<(u32, u64, u32)> = pending
            .scopes
            .drain()
            .map(|(label, (time, count))| (label, time, count))
            .collect();
        scopes.sort_unstable_by_key(|entry| entry.0);
        FrameSamples {
            nodes,
            lines,
            scopes,
            spans: std::mem::take(&mut pending.spans),
        }
    })
}

pub fn take_dictionary() -> Dictionary {
    with_book(|book| {
        let dictionary = Dictionary {
            functions: book.functions[book.functions_sent..].to_vec(),
            nodes: book.node_list[book.nodes_sent..].to_vec(),
            labels: book.label_list[book.labels_sent..].to_vec(),
        };
        book.functions_sent = book.functions.len();
        book.nodes_sent = book.node_list.len();
        book.labels_sent = book.label_list.len();
        dictionary
    })
}

pub fn reset() {
    let mut book = BOOK.lock();
    *book = Some(Book::default());
    EPOCH.fetch_add(1, Relaxed);
}
