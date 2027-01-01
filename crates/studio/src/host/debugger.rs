use asterune_platform::time::Duration;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use asterune_game_core::{HostFailure, Payload};
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::StudioHost;
use crate::i18n::tr;
use asterune_game_core::blobs::PRIVATE_DIRECTORY as STATE_DIRECTORY;

const FILE: &str = "debugger.json";
const PATIENCE: Duration = Duration::from_millis(1500);
const EXCEPTIONS: [&str; 3] = ["never", "uncaught", "all"];

pub(crate) struct DebugHost {
    root: Option<PathBuf>,
    pub(super) breakpoints: BTreeMap<u64, Vec<Value>>,
    pub(super) landed: BTreeMap<u64, Vec<(i64, i64)>>,
    pub(super) exceptions: String,
    watches: Vec<String>,
    enabled: bool,
    paused: BTreeMap<String, Value>,
    /// Processes asked to pause that have not yet.
    pub(super) pausing: BTreeSet<String>,
    run: Run,
    seq: u64,
    revision: u64,
}

#[derive(Default, PartialEq)]
struct Run {
    running: bool,
    debugging: bool,
    processes: Vec<String>,
}

impl Default for DebugHost {
    fn default() -> Self {
        Self {
            root: None,
            breakpoints: BTreeMap::new(),
            landed: BTreeMap::new(),
            exceptions: "uncaught".to_owned(),
            watches: Vec::new(),
            enabled: true,
            paused: BTreeMap::new(),
            pausing: BTreeSet::new(),
            run: Run::default(),
            seq: 0,
            revision: 1,
        }
    }
}

fn state_file(root: &Path) -> PathBuf {
    root.join(STATE_DIRECTORY).join(FILE)
}

fn clean(line: i64, source: &Value) -> Value {
    let mut out = Map::new();
    out.insert("line".into(), json!(line));
    for key in ["condition", "log"] {
        if let Some(text) = source.text(key)
            && !text.trim().is_empty()
        {
            out.insert(key.into(), json!(text));
        }
    }
    if let Some(count) = source.uint("hitCount")
        && count > 1
    {
        out.insert("hitCount".into(), json!(count));
    }
    out.insert(
        "enabled".into(),
        json!(source.boolean("enabled").unwrap_or(true)),
    );
    Value::Object(out)
}

impl DebugHost {
    pub(super) fn touch(&mut self) {
        self.revision += 1;
    }

    fn load(&mut self, root: &Path) {
        if self.root.as_deref() == Some(root) {
            return;
        }
        *self = DebugHost {
            root: Some(root.to_owned()),
            ..DebugHost::default()
        };
        let Ok(text) = asterune_platform::fs::read_to_string(state_file(root)) else {
            return;
        };
        let Ok(saved) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if let Some(list) = saved.object("breakpoints") {
            for (uid, lines) in list {
                let Ok(uid) = uid.parse::<u64>() else {
                    continue;
                };
                let lines: Vec<Value> = lines
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|breakpoint| {
                        let line = breakpoint.int("line")?;
                        Some(clean(line, breakpoint))
                    })
                    .collect();
                if !lines.is_empty() {
                    self.breakpoints.insert(uid, lines);
                }
            }
        }
        if let Some(mode) = saved["exceptions"]
            .as_str()
            .filter(|mode| EXCEPTIONS.contains(mode))
        {
            self.exceptions = mode.to_owned();
        }
        self.watches = saved["watches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|watch| watch.as_str().map(str::to_owned))
            .collect();
        self.enabled = saved.boolean("enabled").unwrap_or(true);
        self.touch();
    }

    fn save(&self) {
        let Some(root) = &self.root else { return };
        let path = state_file(root);
        if let Some(parent) = path.parent()
            && asterune_platform::fs::create_dir_all(parent).is_err()
        {
            return;
        }
        let breakpoints: Map<String, Value> = self
            .breakpoints
            .iter()
            .map(|(uid, lines)| (uid.to_string(), json!(lines)))
            .collect();
        let body = json!({
            "breakpoints": breakpoints,
            "exceptions": self.exceptions,
            "watches": self.watches,
            "enabled": self.enabled,
        });
        if let Ok(text) = serde_json::to_string_pretty(&body) {
            let _ = asterune_platform::fs::write(path, text + "\n");
        }
    }

    fn command(&self) -> Value {
        let scripts: Map<String, Value> = self
            .breakpoints
            .iter()
            .map(|(uid, lines)| (uid.to_string(), json!(lines)))
            .collect();
        json!({ "op": "breakpoints", "scripts": scripts })
    }

    fn launch(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let scripts: Map<String, Value> = self
            .breakpoints
            .iter()
            .map(|(uid, lines)| (uid.to_string(), json!(lines)))
            .collect();
        Some(json!({ "breakpoints": scripts, "exceptions": self.exceptions }).to_string())
    }
}

fn line_of(payload: &Value) -> Result<i64, String> {
    payload
        .int("line")
        .filter(|line| *line > 0)
        .ok_or_else(|| "expects a line".to_owned())
}

impl StudioHost {
    pub(super) fn with_debug<T>(&self, run: impl FnOnce(&mut DebugHost) -> T) -> T {
        let root = self.project.borrow().root().to_owned();
        let mut debug = self.debug.borrow_mut();
        debug.load(&root);
        run(&mut debug)
    }

    fn unique_of(&self, id: u64) -> Option<u64> {
        if crate::code::is_code(id) {
            return self.rust_uid_of(id);
        }
        self.project.borrow_mut().identity_of(id)
    }

    pub(super) fn studio_id_of(&self, uid: u64) -> Option<u64> {
        let project = self.project.borrow();
        project.document().arena().find_by_unique_id(uid)
    }

    fn breakpoints_changed(&self) {
        let command = self.with_debug(|debug| {
            debug.touch();
            debug.save();
            debug.command()
        });
        self.playtest.borrow_mut().send_debugger(None, &command);
        self.sync_rust_breakpoints();
    }

    pub(super) fn prepare_debug_launch(&self, debugged: bool) {
        let launch = self.with_debug(|debug| {
            debug.paused.clear();
            debug.pausing.clear();
            debug.landed.clear();
            debug.touch();
            if debugged { debug.launch() } else { None }
        });
        self.playtest.borrow_mut().set_debug_launch(launch);
    }

    pub(super) fn localize(&self, value: &mut Value) {
        let uid = value.text("script").and_then(|uid| uid.parse::<u64>().ok());
        let Some(uid) = uid else {
            value["id"] = Value::Null;
            return;
        };
        let project = self.project.borrow();
        let arena = project.document().arena();
        match arena.find_by_unique_id(uid) {
            Some(id) => {
                value["id"] = json!(id);
                if let Some(node) = arena.get(id) {
                    value["scriptName"] = json!(node.name);
                    value["class"] = json!(node.class.name());
                }
            }
            None => {
                drop(project);
                match self.rust_file_of(uid) {
                    Some((id, path, _)) => {
                        value["id"] = json!(id);
                        value["scriptName"] = json!(super::code::display_name(&path));
                        value["class"] = json!(super::code::code_class(&path));
                    }
                    None => value["id"] = Value::Null,
                }
            }
        }
    }

    fn breakpoint_rows(&self) -> Vec<Value> {
        let listed: Vec<(u64, Vec<Value>, Vec<(i64, i64)>)> = self.with_debug(|debug| {
            debug
                .breakpoints
                .iter()
                .map(|(uid, lines)| {
                    (
                        *uid,
                        lines.clone(),
                        debug.landed.get(uid).cloned().unwrap_or_default(),
                    )
                })
                .collect()
        });
        let rust: std::collections::BTreeMap<u64, (u64, String, String, &'static str)> = listed
            .iter()
            .filter(|(uid, _, _)| self.studio_id_of(*uid).is_none())
            .filter_map(|(uid, _, _)| {
                let (id, path, relative) = self.rust_file_of(*uid)?;
                let name = super::code::display_name(&path);
                Some((*uid, (id, name, relative, super::code::code_class(&path))))
            })
            .collect();
        let project = self.project.borrow();
        let arena = project.document().arena();
        let mut rows = Vec::new();
        for (uid, lines, landed) in listed {
            let id = arena.find_by_unique_id(uid);
            let node = id.and_then(|id| arena.get(id));
            let file = rust.get(&uid);
            for breakpoint in lines {
                let line = breakpoint.int("line").unwrap_or_default();
                let at = landed
                    .iter()
                    .find(|(asked, _)| *asked == line)
                    .map(|(_, at)| *at);
                let mut row = breakpoint.clone();
                row["uid"] = json!(uid.to_string());
                row["id"] = json!(id);
                row["script"] = json!(node.map(|node| node.name.clone()));
                row["class"] = json!(node.map(|node| node.class.name()));
                row["path"] = json!(id.and_then(|id| arena.full_name(id)));
                if let Some((id, name, relative, class)) = file {
                    row["id"] = json!(id);
                    row["script"] = json!(name);
                    row["class"] = json!(class);
                    row["path"] = json!(relative);
                }
                row["landed"] = json!(at);
                rows.push(row);
            }
        }
        rows.sort_by(|a, b| (a.text("path"), a.int("line")).cmp(&(b.text("path"), b.int("line"))));
        rows
    }

    fn debug_run(&self) -> Run {
        let mut playtest = self.playtest.borrow_mut();
        let running = playtest.is_running();
        Run {
            running,
            debugging: running && playtest.debugging(),
            processes: playtest.labels().into_iter().map(str::to_owned).collect(),
        }
    }

    fn debug_state(&self) -> Value {
        let breakpoints = self.breakpoint_rows();
        let run = self.debug_run();
        let native = self.code.borrow().files.is_some().then(|| {
            let support = crate::code::debugger::support();
            json!({
                "available": support.available,
                "supported": support.supported,
                "install": support.install,
            })
        });
        self.with_debug(|debug| {
            json!({
                "revision": debug.revision,
                "enabled": debug.enabled,
                "canPause": asterune_platform::HAS_THREADS,
                "exceptions": debug.exceptions,
                "watches": debug.watches,
                "breakpoints": breakpoints,
                "running": run.running,
                "debugging": run.debugging,
                "processes": run.processes,
                "paused": debug.paused.values().cloned().collect::<Vec<_>>(),
                "pausing": debug.pausing.iter().cloned().collect::<Vec<_>>(),
                "native": native,
            })
        })
    }

    fn debug_poll(&self) -> Value {
        let run = self.debug_run();
        let running = run.running;
        let mut events = self.playtest.borrow().drain_debug();
        events.extend(self.tick_rust_debugger(running));
        let mut notices = Vec::new();
        for (label, mut event) in events {
            match event.text("event") {
                Some("paused") => {
                    self.localize(&mut event);
                    if let Some(frames) = event.get_mut("frames").and_then(Value::as_array_mut) {
                        for frame in frames {
                            self.localize(frame);
                        }
                    }
                    event["process"] = json!(label);
                    self.with_debug(|debug| {
                        debug.pausing.remove(&label);
                        debug.paused.insert(label.clone(), event.clone());
                        debug.touch();
                    });
                    notices.push(event);
                }
                Some("continued") => {
                    self.with_debug(|debug| {
                        if debug.paused.remove(&label).is_some() {
                            debug.touch();
                        }
                    });
                    notices.push(json!({ "event": "continued", "process": label }));
                }
                Some("pausing") => {
                    self.with_debug(|debug| {
                        debug.pausing.insert(label.clone());
                        debug.touch();
                    });
                }
                Some("verified") => {
                    let uid = event["script"]
                        .as_str()
                        .and_then(|uid| uid.parse::<u64>().ok());
                    let lines: Vec<(i64, i64)> = event["lines"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|pair| Some((pair[0].as_i64()?, pair[1].as_i64()?)))
                        .collect();
                    if let Some(uid) = uid {
                        self.with_debug(|debug| {
                            debug.landed.insert(uid, lines);
                            debug.touch();
                        });
                    }
                }
                Some("output") => {
                    let uid = event["script"]
                        .as_str()
                        .and_then(|uid| uid.parse::<u64>().ok());
                    let id = uid.and_then(|uid| self.studio_id_of(uid));
                    let name = id.and_then(|id| {
                        let project = self.project.borrow();
                        project
                            .document()
                            .arena()
                            .get(id)
                            .map(|node| node.name.clone())
                    });
                    let severity = event.text("severity").unwrap_or("info");
                    self.push(json!({
                        "kind": "output",
                        "text": event["text"],
                        "severity": if severity == "warning" { "warning" } else { "output" },
                        "source": label,
                        "id": id,
                        "script": name,
                        "line": event["line"],
                    }));
                }
                _ => {}
            }
        }
        let revision = self.with_debug(|debug| {
            if !running && !(debug.paused.is_empty() && debug.pausing.is_empty()) {
                debug.paused.clear();
                debug.pausing.clear();
                debug.touch();
            }
            if debug.run != run {
                debug.run = run;
                debug.touch();
            }
            debug.revision
        });
        json!({ "revision": revision, "events": notices })
    }

    fn debug_request(&self, payload: &Value) -> Result<Value, String> {
        let process = payload
            .text("process")
            .ok_or_else(|| "expects a process".to_owned())?
            .to_owned();
        let op = payload.text("op").unwrap_or_default();
        let seq = self.with_debug(|debug| {
            debug.seq += 1;
            debug.seq
        });
        let frame = payload.uint("frame").unwrap_or(0);
        let command = match op {
            "stack" => json!({ "op": "stack", "seq": seq }),
            "scopes" => json!({ "op": "scopes", "seq": seq, "frame": frame }),
            "variables" => json!({
                "op": "variables",
                "seq": seq,
                "reference": payload.uint("reference").unwrap_or(0),
            }),
            "evaluate" => json!({
                "op": "evaluate",
                "seq": seq,
                "frame": frame,
                "expression": payload.text("expression").unwrap_or_default(),
            }),
            other => {
                return Err(tr!(
                    "debugger.errors.unknown_debugger_request_other",
                    other = other
                ));
            }
        };
        if !self.with_debug(|debug| debug.paused.contains_key(&process)) {
            return Err(tr!(
                "debugger.errors.process_not_paused",
                process = process.as_str()
            ));
        }
        if let Some(answer) = self.request_rust(&process, payload) {
            return answer;
        }
        self.playtest
            .borrow_mut()
            .send_debugger(Some(&process), &command);
        let reply = self
            .playtest
            .borrow()
            .wait_reply(&process, seq, PATIENCE)
            .ok_or_else(|| {
                tr!(
                    "debugger.messages.no_response_process",
                    process = process.as_str()
                )
            })?;
        if let Some(error) = reply.text("error") {
            return Err(error.to_owned());
        }
        let mut body = reply["body"].clone();
        if op == "stack"
            && let Some(frames) = body.as_array_mut()
        {
            for frame in frames {
                self.localize(frame);
            }
        }
        Ok(body)
    }

    fn debugger_call(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "debugger.state" => Ok(self.debug_state()),
            "debugger.poll" => Ok(self.debug_poll()),
            "debugger.toggle" => {
                let id = payload.require().id("id")?;
                let line = line_of(payload)?;
                let uid = self
                    .unique_of(id)
                    .ok_or_else(|| tr!("debugger.labels.expected_script"))?;
                let on = self.with_debug(|debug| {
                    let lines = debug.breakpoints.entry(uid).or_default();
                    let before = lines.len();
                    lines.retain(|breakpoint| breakpoint.int("line") != Some(line));
                    let removed = lines.len() != before;
                    if !removed {
                        lines.push(clean(line, &Value::Null));
                    }
                    if lines.is_empty() {
                        debug.breakpoints.remove(&uid);
                    }
                    !removed
                });
                self.breakpoints_changed();
                Ok(json!(on))
            }
            "debugger.set" => {
                let id = payload.require().id("id")?;
                let line = line_of(payload)?;
                let uid = self
                    .unique_of(id)
                    .ok_or_else(|| tr!("debugger.labels.expected_script"))?;
                let breakpoint = clean(line, payload);
                self.with_debug(|debug| {
                    let lines = debug.breakpoints.entry(uid).or_default();
                    match lines
                        .iter_mut()
                        .find(|existing| existing.int("line") == Some(line))
                    {
                        Some(existing) => *existing = breakpoint,
                        None => lines.push(breakpoint),
                    }
                });
                self.breakpoints_changed();
                Ok(Value::Null)
            }
            "debugger.remove" => {
                let id = payload.require().id("id")?;
                let uid = self
                    .unique_of(id)
                    .ok_or_else(|| tr!("debugger.labels.expected_script"))?;
                let line = payload.int("line");
                self.with_debug(|debug| match line {
                    Some(line) => {
                        if let Some(lines) = debug.breakpoints.get_mut(&uid) {
                            lines.retain(|breakpoint| breakpoint.int("line") != Some(line));
                            if lines.is_empty() {
                                debug.breakpoints.remove(&uid);
                            }
                        }
                    }
                    None => {
                        debug.breakpoints.remove(&uid);
                    }
                });
                self.breakpoints_changed();
                Ok(Value::Null)
            }
            "debugger.clear" => {
                self.with_debug(|debug| debug.breakpoints.clear());
                self.breakpoints_changed();
                Ok(Value::Null)
            }
            "debugger.enableAll" => {
                let on = payload.boolean("enabled").unwrap_or(true);
                self.with_debug(|debug| {
                    for lines in debug.breakpoints.values_mut() {
                        for breakpoint in lines {
                            breakpoint["enabled"] = json!(on);
                        }
                    }
                });
                self.breakpoints_changed();
                Ok(Value::Null)
            }
            "debugger.shift" => {
                let id = payload.require().id("id")?;
                let from = payload.int("from").unwrap_or(1);
                let delta = payload.int("delta").unwrap_or(0);
                if delta == 0 {
                    return Ok(Value::Null);
                }
                let Some(uid) = self.unique_of(id) else {
                    return Ok(Value::Null);
                };
                let changed = self.with_debug(|debug| {
                    let Some(lines) = debug.breakpoints.get_mut(&uid) else {
                        return false;
                    };
                    let mut changed = false;
                    let mut seen = BTreeSet::new();
                    lines.retain_mut(|breakpoint| {
                        let line = breakpoint.int("line").unwrap_or_default();
                        let mut next = line;
                        if line >= from {
                            next = (line + delta).max(from);
                            if delta < 0 && line < from - delta {
                                changed = true;
                                return false;
                            }
                        }
                        if next != line {
                            breakpoint["line"] = json!(next);
                            changed = true;
                        }
                        seen.insert(next)
                    });
                    changed
                });
                if changed {
                    self.breakpoints_changed();
                }
                Ok(json!(changed))
            }
            "debugger.exceptions" => {
                let mode = payload
                    .text("mode")
                    .filter(|mode| EXCEPTIONS.contains(mode))
                    .ok_or("expects never, uncaught or all")?
                    .to_owned();
                self.with_debug(|debug| {
                    debug.exceptions = mode.clone();
                    debug.touch();
                    debug.save();
                });
                self.playtest
                    .borrow_mut()
                    .send_debugger(None, &json!({ "op": "exceptions", "mode": mode }));
                Ok(Value::Null)
            }
            "debugger.enabled" => {
                let on = payload.boolean("enabled").unwrap_or(true);
                self.with_debug(|debug| {
                    debug.enabled = on;
                    debug.touch();
                    debug.save();
                });
                Ok(Value::Null)
            }
            "debugger.watches" => {
                let watches: Vec<String> = payload
                    .array("watches")
                    .into_iter()
                    .flatten()
                    .filter_map(|watch| watch.as_str().map(str::to_owned))
                    .filter(|watch| !watch.trim().is_empty())
                    .collect();
                self.with_debug(|debug| {
                    debug.watches = watches;
                    debug.touch();
                    debug.save();
                });
                Ok(Value::Null)
            }
            "debugger.control" => {
                let op = payload.text("op").unwrap_or_default();
                let op = match op {
                    "continue" | "stepOver" | "stepInto" | "stepOut" | "pause" => op,
                    other => {
                        return Err(tr!(
                            "debugger.messages.unsupported_debugger_action_other",
                            other = other
                        ));
                    }
                };
                let process = payload.text("process").map(str::to_owned);
                if op != "pause" {
                    let paused = self.with_debug(|debug| match &process {
                        Some(process) => debug.paused.contains_key(process),
                        None => !debug.paused.is_empty(),
                    });
                    if !paused {
                        return Ok(json!(false));
                    }
                }
                let rust = self.control_rust(op, process.as_deref());
                if rust.is_none() {
                    self.playtest
                        .borrow_mut()
                        .send_debugger(process.as_deref(), &json!({ "op": op }));
                }
                if op == "pause" {
                    self.with_debug(|debug| {
                        match &process {
                            Some(process) => {
                                debug.pausing.insert(process.clone());
                            }
                            None => {
                                for label in self.playtest.borrow().labels() {
                                    debug.pausing.insert(label.to_owned());
                                }
                            }
                        }
                        debug.touch();
                    });
                }
                Ok(json!(true))
            }
            other => Err(super::unknown_method(other)),
        }
    }
}

/// Conditions under which script errors pause execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ExceptionMode {
    Never,
    Uncaught,
    All,
}

/// A breakpoint, where it is and when it stops.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BreakpointRow {
    /// The script's unique id (it survives renames and saves).
    pub uid: String,
    /// Studio's id for the script (none while it is not in the place).
    pub id: Option<u64>,
    pub script: Option<String>,
    pub class: Option<String>,
    pub path: Option<String>,
    pub line: i64,
    /// Executable line where the process installed the breakpoint.
    pub landed: Option<i64>,
    pub condition: Option<String>,
    pub hit_count: Option<u64>,
    pub log: Option<String>,
    pub enabled: bool,
}

/// Code executing in this stack frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum FrameKind {
    Lua,
    C,
    Rust,
    Native,
}

/// One frame of a paused process's stack.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Frame {
    pub index: u64,
    pub name: String,
    pub kind: FrameKind,
    pub line: i64,
    pub chunk: Option<String>,
    /// Studio's id for the frame's script, when it is one of the place's.
    pub id: Option<u64>,
    pub script_name: Option<String>,
    pub class: Option<String>,
}

/// Why a process stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Reason {
    Breakpoint,
    Step,
    Pause,
    Exception,
    #[serde(other)]
    Other,
}

/// A process stopped, and where.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Paused {
    pub process: String,
    pub reason: Reason,
    pub message: Option<String>,
    /// Studio's id for the script it stopped in.
    pub id: Option<u64>,
    pub line: Option<i64>,
    pub frames: Vec<Frame>,
}

/// Rust debugging availability and instructions for installing gdb if needed.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
pub(crate) struct NativeDebug {
    pub available: bool,
    pub supported: bool,
    pub install: Option<String>,
}

/// The debugger as the panel shows it.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DebugState {
    pub revision: u64,
    /// Runs start under the debugger.
    pub enabled: bool,
    /// A run can be stopped: a web page's shares Studio's only thread.
    pub can_pause: bool,
    pub exceptions: ExceptionMode,
    pub watches: Vec<String>,
    pub breakpoints: Vec<BreakpointRow>,
    pub running: bool,
    pub debugging: bool,
    pub processes: Vec<String>,
    pub paused: Vec<Paused>,
    /// Processes asked to pause that have not yet.
    pub pausing: Vec<String>,
    pub native: Option<NativeDebug>,
}

/// Process events since the last poll that require a UI update.
#[derive(Clone, Debug, Serialize, AstraType)]
#[serde(tag = "event", rename_all = "camelCase")]
pub(crate) enum DebugEvent {
    Paused { paused: Paused },
    Continued { process: String },
}

#[derive(Clone, Debug, Serialize, AstraType)]
pub(crate) struct Poll {
    pub revision: u64,
    pub events: Vec<DebugEvent>,
}

/// A frame's scope (locals, upvalues, globals): its variables are read by
/// `reference`.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
pub(crate) struct Scope {
    pub name: String,
    pub reference: u64,
    pub count: u64,
}

/// A variable, as the debugger words its value.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
pub(crate) struct Variable {
    pub name: String,
    pub r#type: String,
    pub value: String,
    /// Non-zero when it opens onto more (a table, an Instance).
    pub reference: u64,
}

/// An expression's value.
#[derive(Clone, Debug, Serialize, Deserialize, AstraType)]
pub(crate) struct Shown {
    pub r#type: String,
    pub value: String,
    pub reference: u64,
}

/// Going on, stepping, or stopping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Control {
    Continue,
    StepOver,
    StepInto,
    StepOut,
    Pause,
}

#[derive(Serialize, Deserialize, AstraType)]
struct At {
    id: u64,
    line: i64,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Edit {
    id: u64,
    line: i64,
    condition: Option<String>,
    hit_count: Option<u64>,
    log: Option<String>,
    #[serde(default = "switched_on")]
    enabled: bool,
}

fn switched_on() -> bool {
    true
}

#[derive(Serialize, Deserialize, AstraType)]
struct Removal {
    id: u64,
    line: Option<i64>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Switch {
    enabled: bool,
}

/// Lines from `from` on moved by `delta` (an edit above them).
#[derive(Serialize, Deserialize, AstraType)]
struct Shift {
    id: u64,
    from: i64,
    delta: i64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Exceptions {
    mode: ExceptionMode,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Watches {
    watches: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Steer {
    op: Control,
    process: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
struct OfProcess {
    process: String,
}

#[derive(Serialize, Deserialize, AstraType)]
struct OfFrame {
    process: String,
    frame: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct OfReference {
    process: String,
    reference: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
struct Evaluation {
    process: String,
    frame: u64,
    expression: String,
}

fn refused(message: String) -> HostFailure {
    HostFailure::new("failed", message)
}

fn read<T: serde::de::DeserializeOwned>(answer: Value) -> Result<T, HostFailure> {
    serde_json::from_value(answer).map_err(|error| {
        HostFailure::new("unreadable", format!("Invalid debugger response: {error}"))
    })
}

impl StudioHost {
    fn debugger_answer<R: Serialize, T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or_default();
        let answer = self.debugger_call(method, &payload).map_err(refused)?;
        read(answer)
    }

    fn debugger_done<R: Serialize>(
        &self,
        method: &str,
        request: &R,
    ) -> Result<Nothing, HostFailure> {
        let payload = serde_json::to_value(request).unwrap_or_default();
        self.debugger_call(method, &payload).map_err(refused)?;
        Ok(Nothing)
    }

    fn debugger_poll_typed(&self) -> Result<Poll, HostFailure> {
        let polled = self.debug_poll();
        let revision = polled.uint("revision").unwrap_or_default();
        let mut events = Vec::new();
        for event in polled.array("events").into_iter().flatten() {
            match event.text("event") {
                Some("paused") => events.push(DebugEvent::Paused {
                    paused: read(event.clone())?,
                }),
                Some("continued") => events.push(DebugEvent::Continued {
                    process: event.text("process").unwrap_or_default().to_owned(),
                }),
                _ => {}
            }
        }
        Ok(Poll { revision, events })
    }

    fn debugger_request<R: Serialize, T: serde::de::DeserializeOwned>(
        &self,
        op: &str,
        request: &R,
    ) -> Result<T, HostFailure> {
        let mut payload = serde_json::to_value(request).unwrap_or_default();
        payload["op"] = json!(op);
        let answer = self.debug_request(&payload).map_err(|problem| {
            let line = problem.lines().next().unwrap_or_default();
            let line = line
                .split_once(": ")
                .filter(|(at, _)| at.contains(':'))
                .map_or(line, |(_, rest)| rest);
            refused(line.to_owned())
        })?;
        read(answer)
    }
}

pub(crate) static DEBUGGER: Domain<StudioHost, HostFailure> = Domain {
    name: "Debugger",
    doc: "Manages Astra breakpoints and inspects or steps through playtest processes.",
    source: "crates/studio/src/host/debugger.rs",
    codes: &["malformed", "unreadable"],
    operations: &[
        operation!("debugger.state" => "state", "The debugger as the panel shows it.", () => DebugState,
            |host: &StudioHost, (): ()| read(host.debug_state()), HostFailure::malformed),
        operation!("debugger.poll" => "poll", "Returns process activity since the previous poll.", () => Poll,
            |host: &StudioHost, (): ()| host.debugger_poll_typed(), HostFailure::malformed),
        operation!("debugger.toggle" => "toggle", "Toggles a breakpoint and returns true if the breakpoint is now set.", At => bool,
            |host: &StudioHost, request: At| host.debugger_answer("debugger.toggle", &request), HostFailure::malformed),
        operation!("debugger.set" => "set", "Sets a breakpoint's condition, hit count, message and switch.", Edit => Nothing,
            |host: &StudioHost, request: Edit| host.debugger_done("debugger.set", &request), HostFailure::malformed),
        operation!("debugger.remove" => "remove", "Removes a breakpoint (or every one of a script).", Removal => Nothing,
            |host: &StudioHost, request: Removal| host.debugger_done("debugger.remove", &request), HostFailure::malformed),
        operation!("debugger.clear" => "clear", "Removes every breakpoint.", () => Nothing,
            |host: &StudioHost, (): ()| host.debugger_done("debugger.clear", &()), HostFailure::malformed),
        operation!("debugger.enableAll" => "enableAll", "Turns every breakpoint on or off.", Switch => Nothing,
            |host: &StudioHost, request: Switch| host.debugger_done("debugger.enableAll", &request), HostFailure::malformed),
        operation!("debugger.shift" => "shift", "Moves a script's breakpoints with an edit above them.", Shift => Nothing,
            |host: &StudioHost, request: Shift| host.debugger_done("debugger.shift", &request), HostFailure::malformed),
        operation!("debugger.exceptions" => "setExceptions", "Conditions under which script errors pause execution.", Exceptions => Nothing,
            |host: &StudioHost, request: Exceptions| host.debugger_done("debugger.exceptions", &request), HostFailure::malformed),
        operation!("debugger.enabled" => "setEnabled", "Starts playtests under the debugger when enabled.", Switch => Nothing,
            |host: &StudioHost, request: Switch| host.debugger_done("debugger.enabled", &request), HostFailure::malformed),
        operation!("debugger.watches" => "setWatches", "The expressions watched.", Watches => Nothing,
            |host: &StudioHost, request: Watches| host.debugger_done("debugger.watches", &request), HostFailure::malformed),
        operation!("debugger.control" => "control", "Goes on, steps or stops: whether it was asked of a process.", Steer => bool,
            |host: &StudioHost, request: Steer| host.debugger_answer("debugger.control", &request), HostFailure::malformed),
        operation!("debugger.stack" => "stack", "A paused process's stack.", OfProcess => Vec<Frame>,
            |host: &StudioHost, request: OfProcess| host.debugger_request("stack", &request), HostFailure::malformed),
        operation!("debugger.scopes" => "scopes", "A paused frame's scopes.", OfFrame => Vec<Scope>,
            |host: &StudioHost, request: OfFrame| host.debugger_request("scopes", &request), HostFailure::malformed),
        operation!("debugger.variables" => "variables", "Children of an expanded scope or value.", OfReference => Vec<Variable>,
            |host: &StudioHost, request: OfReference| host.debugger_request("variables", &request), HostFailure::malformed),
        operation!("debugger.evaluate" => "evaluate", "An expression's value in a paused frame.", Evaluation => Shown,
            |host: &StudioHost, request: Evaluation| host.debugger_request("evaluate", &request), HostFailure::malformed),
    ],
    events: &[],
};
