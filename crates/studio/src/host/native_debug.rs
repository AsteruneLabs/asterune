use std::path::PathBuf;

use serde_json::{Value, json};

use super::StudioHost;
use crate::code::debugger::{self, Breakpoint, Event, StopReason};
use crate::code::files::debug_uid;

impl StudioHost {
    pub(super) fn rust_uid_of(&self, id: u64) -> Option<u64> {
        if !crate::code::is_code(id) {
            return None;
        }
        let code = self.code.borrow();
        let files = code.files.as_ref()?;
        let path = files.path(id)?;
        path.extension()
            .is_some_and(|extension| extension == "rs")
            .then(|| debug_uid(&files.relative(path)))
    }

    pub(super) fn rust_file_of(&self, uid: u64) -> Option<(u64, PathBuf, String)> {
        let mut code = self.code.borrow_mut();
        let files = code.files.as_mut()?;
        files
            .sources()
            .into_iter()
            .find(|(_, relative, _)| debug_uid(relative) == uid)
            .map(|(id, relative, path)| (id, path, relative))
    }

    pub(super) fn rust_files_checked(&self) -> usize {
        let mut code = self.code.borrow_mut();
        code.files.as_mut().map_or(0, |files| {
            files
                .sources()
                .iter()
                .filter(|(_, relative, _)| relative.ends_with(".rs"))
                .count()
        })
    }

    fn rust_run(&self) -> bool {
        self.code.borrow().files.is_some()
    }

    fn rust_breakpoints(&self) -> Vec<(u64, Breakpoint)> {
        let listed: Vec<(u64, Vec<Value>)> = self.with_debug(|debug| {
            debug
                .breakpoints
                .iter()
                .map(|(uid, lines)| (*uid, lines.clone()))
                .collect()
        });
        let mut out = Vec::new();
        for (uid, lines) in listed {
            if self.studio_id_of(uid).is_some() {
                continue;
            }
            let Some((_, path, _)) = self.rust_file_of(uid) else {
                continue;
            };
            for breakpoint in lines {
                if breakpoint["enabled"] == json!(false) {
                    continue;
                }
                let Some(line) = breakpoint["line"].as_i64() else {
                    continue;
                };
                let condition = breakpoint["condition"].as_str().map(str::to_owned);
                out.push((
                    uid,
                    Breakpoint {
                        file: path.clone(),
                        line,
                        condition,
                    },
                ));
            }
        }
        out
    }

    pub(super) fn sync_rust_breakpoints(&self) {
        if self.code.borrow().debuggers.is_empty() {
            return;
        }
        let breakpoints = self.rust_breakpoints();
        let wanted: Vec<Breakpoint> = breakpoints
            .iter()
            .map(|(_, breakpoint)| breakpoint.clone())
            .collect();
        let on_panic = self.with_debug(|debug| debug.exceptions != "never");
        let mut landed: std::collections::BTreeMap<u64, Vec<(i64, i64)>> = Default::default();
        {
            let mut code = self.code.borrow_mut();
            for native in code.debuggers.values_mut() {
                let placed = native.set_breakpoints(&wanted, on_panic);
                for ((uid, breakpoint), at) in breakpoints.iter().zip(placed) {
                    let Some(at) = at else { continue };
                    let lines = landed.entry(*uid).or_default();
                    if !lines.contains(&(breakpoint.line, at)) {
                        lines.push((breakpoint.line, at));
                    }
                }
            }
        }
        self.with_debug(|debug| {
            for (uid, lines) in landed {
                debug.landed.insert(uid, lines);
            }
            debug.touch();
        });
    }

    pub(super) fn tick_rust_debugger(&self, running: bool) -> Vec<(String, Value)> {
        if !self.rust_run() {
            return Vec::new();
        }
        let debugging = running && self.playtest.borrow().debugging();
        if !debugging {
            let mut code = self.code.borrow_mut();
            code.debuggers.clear();
            code.attaching.clear();
            code.debugger_problem = None;
            return Vec::new();
        }
        let support = debugger::support();
        if !support.available {
            if self.code.borrow().debugger_problem.is_none() && !self.rust_breakpoints().is_empty()
            {
                let message = match &support.install {
                    Some(install) => {
                        format!("Rust debugging requires GDB. Install it with {install}")
                    }
                    None => "Rust breakpoints are unavailable on this platform".to_owned(),
                };
                self.code.borrow_mut().debugger_problem = Some(message.clone());
                self.push(json!({ "kind": "output", "text": message, "severity": "warning" }));
            }
        } else {
            let labels: Vec<String> = self
                .playtest
                .borrow()
                .labels()
                .into_iter()
                .map(str::to_owned)
                .collect();
            let mut attached: Vec<String> = Vec::new();
            for label in labels {
                let Some(pid) = self.playtest.borrow().pid(&label) else {
                    continue;
                };
                let mut code = self.code.borrow_mut();
                if code
                    .debuggers
                    .get(&label)
                    .is_some_and(|native| native.pid() == pid)
                {
                    continue;
                }
                let answer = match code.attaching.get(&label) {
                    Some(attaching) if attaching.pid == pid => attaching.take(),
                    _ => {
                        if code.debugger_problem.is_none() {
                            code.attaching.insert(label, debugger::attach(pid));
                        }
                        continue;
                    }
                };
                let Some(answer) = answer else { continue };
                code.attaching.remove(&label);
                match answer {
                    Ok(native) => {
                        code.debuggers.insert(label.clone(), native);
                        attached.push(label);
                    }
                    Err(error) => {
                        let message = format!("The Rust debugger could not attach: {error:#}");
                        code.debugger_problem = Some(message.clone());
                        drop(code);
                        self.push(
                            json!({ "kind": "output", "text": message, "severity": "warning" }),
                        );
                    }
                }
            }
            if !attached.is_empty() {
                self.sync_rust_breakpoints();
                let pausing = self.with_debug(|debug| debug.pausing.clone());
                let mut code = self.code.borrow_mut();
                for label in attached {
                    let Some(native) = code.debuggers.get_mut(&label) else {
                        continue;
                    };
                    if native.is_stopped() {
                        let _ = native.resume();
                    }
                    if pausing.contains(&label) {
                        let _ = native.pause();
                    }
                }
            }
        }
        let mut events = Vec::new();
        let labels: Vec<String> = self.code.borrow().debuggers.keys().cloned().collect();
        for label in labels {
            let polled = {
                let mut code = self.code.borrow_mut();
                code.debuggers
                    .get_mut(&label)
                    .map(|native| native.poll())
                    .unwrap_or_default()
            };
            for event in polled {
                match event {
                    Event::Stopped(reason) => {
                        let all = self.rust_frames(&label);
                        let faulted = matches!(reason, StopReason::Panic | StopReason::Exception);
                        let frames: Vec<Value> = if faulted {
                            let game = all
                                .iter()
                                .position(|frame| frame["kind"] == "rust")
                                .unwrap_or(0);
                            all[game..].to_vec()
                        } else {
                            all
                        };
                        let top = frames.first().cloned().unwrap_or(Value::Null);
                        events.push((
                            label.clone(),
                            json!({
                                "event": "paused",
                                "reason": pause_reason(&reason),
                                "script": top["script"],
                                "line": top["line"].as_i64().filter(|line| *line >= 0),
                                "frames": frames,
                            }),
                        ));
                    }
                    Event::Running => {
                        events.push((label.clone(), json!({ "event": "continued" })));
                    }
                    Event::Exited => {
                        self.code.borrow_mut().debuggers.remove(&label);
                        events.push((label.clone(), json!({ "event": "continued" })));
                    }
                }
            }
        }
        events
    }

    fn rust_frames(&self, label: &str) -> Vec<Value> {
        let stack = {
            let mut code = self.code.borrow_mut();
            match code.debuggers.get_mut(label) {
                Some(native) => native.stack().unwrap_or_default(),
                None => Vec::new(),
            }
        };
        stack
            .into_iter()
            .map(|frame| {
                let located = frame.file.as_ref().and_then(|file| {
                    let mut code = self.code.borrow_mut();
                    let files = code.files.as_mut()?;
                    let id = files.locate(file)?;
                    let relative = files.relative(files.path(id)?);
                    Some(debug_uid(&relative))
                });
                json!({
                    "index": frame.level,
                    "name": frame.function,
                    "kind": if located.is_some() { "rust" } else { "native" },
                    "line": frame.line.unwrap_or(-1),
                    "chunk": frame.file.map(|file| file.display().to_string()),
                    "script": located.map(|uid| uid.to_string()),
                })
            })
            .collect()
    }

    pub(super) fn control_rust(&self, op: &str, process: Option<&str>) -> Option<bool> {
        let mut code = self.code.borrow_mut();
        if code.debuggers.is_empty() {
            return None;
        }
        let labels: Vec<String> = match process {
            Some(label) => vec![label.to_owned()],
            None => code.debuggers.keys().cloned().collect(),
        };
        let mut done = false;
        for label in labels {
            let Some(native) = code.debuggers.get_mut(&label) else {
                continue;
            };
            let result = match op {
                "continue" => native.resume(),
                "stepOver" => native.step_over(),
                "stepInto" => native.step_into(),
                "stepOut" => native.step_out(),
                "pause" => native.pause(),
                _ => continue,
            };
            done |= result.is_ok();
        }
        Some(done)
    }

    pub(super) fn request_rust(
        &self,
        process: &str,
        payload: &Value,
    ) -> Option<Result<Value, String>> {
        if !self.code.borrow().debuggers.contains_key(process) {
            return None;
        }
        let op = payload["op"].as_str().unwrap_or_default();
        let frame = payload["frame"].as_u64().unwrap_or(0);
        Some(match op {
            "stack" => {
                let mut frames = self.rust_frames(process);
                for frame in &mut frames {
                    self.localize(frame);
                }
                Ok(json!(frames))
            }
            "scopes" => {
                let count = {
                    let mut code = self.code.borrow_mut();
                    let native = code.debuggers.get_mut(process).expect("held");
                    native.locals(frame).map(|locals| locals.len())
                };
                count
                    .map(|count| json!([{ "name": "Locals", "reference": frame + 1, "count": count }]))
                    .map_err(|error| error.to_string())
            }
            "variables" => {
                let reference = payload["reference"].as_u64().unwrap_or(0);
                if reference == 0 {
                    return Some(Err("This value is no longer available".to_owned()));
                }
                let mut code = self.code.borrow_mut();
                let native = code.debuggers.get_mut(process).expect("held");
                let frame = reference - 1;
                native
                    .locals(frame)
                    .map(|locals| {
                        json!(
                            locals
                                .into_iter()
                                .map(|local| {
                                    let value = if local.kind.contains("Handle<") {
                                        native.instance(frame, &local.name).unwrap_or(local.value)
                                    } else {
                                        local.value
                                    };
                                    json!({
                                        "name": local.name,
                                        "type": local.kind,
                                        "value": value,
                                        "reference": 0,
                                    })
                                })
                                .collect::<Vec<_>>()
                        )
                    })
                    .map_err(|error| error.to_string())
            }
            "evaluate" => {
                let expression = payload["expression"].as_str().unwrap_or_default();
                let mut code = self.code.borrow_mut();
                let native = code.debuggers.get_mut(process).expect("held");
                native
                    .evaluate(frame, expression)
                    .map(|value| json!({ "type": "", "value": value, "reference": 0 }))
                    .map_err(|error| error.to_string())
            }
            other => Err(format!("unknown debugger request {other}")),
        })
    }
}

fn pause_reason(reason: &StopReason) -> &str {
    match reason {
        StopReason::Breakpoint => "breakpoint",
        StopReason::Step => "step",
        StopReason::Pause => "pause",
        StopReason::Panic | StopReason::Exception => "exception",
        StopReason::Other(other) => other,
    }
}
