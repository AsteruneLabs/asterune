use asterune_platform::time::{Duration, Instant};
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

use anyhow::{Context, Result};
use asterune_game_core::Payload;

use crate::profiler::{self, Store};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlayLevel {
    Output,
    Warning,
    Error,
    Engine,
    EngineWarning,
    EngineError,
}

impl PlayLevel {
    pub(crate) fn severity(self) -> &'static str {
        match self {
            PlayLevel::Output => "output",
            PlayLevel::Warning | PlayLevel::EngineWarning => "warning",
            PlayLevel::Error | PlayLevel::EngineError => "error",
            PlayLevel::Engine => "info",
        }
    }

    pub(crate) fn is_engine(self) -> bool {
        matches!(
            self,
            PlayLevel::Engine | PlayLevel::EngineWarning | PlayLevel::EngineError
        )
    }

    pub(crate) fn shown_with(self, choice: &str) -> bool {
        match self {
            PlayLevel::Engine => choice == "all",
            PlayLevel::EngineWarning | PlayLevel::EngineError => choice != "off",
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlayLine {
    pub text: String,
    pub level: PlayLevel,
    pub source: String,
}

impl PlayLine {
    pub(crate) fn read(line: String, stderr: bool, prefix: &str) -> PlayLine {
        if let Some(record) = line.strip_prefix(prefix)
            && let Ok(record) = serde_json::from_str::<serde_json::Value>(record)
        {
            if let Some(log) = record.get("log") {
                let message = log.text("message").unwrap_or_default();
                return PlayLine {
                    text: match log.text("area").filter(|area| !area.is_empty()) {
                        Some(area) => format!("{area}: {message}"),
                        None => message.to_owned(),
                    },
                    level: match log.text("level") {
                        Some("error") => PlayLevel::EngineError,
                        Some("warn") => PlayLevel::EngineWarning,
                        _ => PlayLevel::Engine,
                    },
                    source: String::new(),
                };
            }
            let level = match record.text("level") {
                Some("warning") => PlayLevel::Warning,
                Some("error") => PlayLevel::Error,
                _ => PlayLevel::Output,
            };
            return PlayLine {
                text: record.text("message").unwrap_or_default().to_owned(),
                level,
                source: String::new(),
            };
        }
        if !stderr && !line.starts_with(asterune_game_core::log_pipe::LOG_PIPE_MARKER) {
            return PlayLine {
                text: line,
                level: PlayLevel::Output,
                source: String::new(),
            };
        }
        let lowered = line.to_ascii_lowercase();
        let failed = lowered.contains("panicked at")
            || lowered.starts_with("error")
            || lowered.starts_with("script error")
            || (lowered.starts_with("script:") && lowered.contains("failed"));
        PlayLine {
            level: if failed && stderr {
                PlayLevel::Error
            } else if lowered.starts_with("warning") && stderr {
                PlayLevel::Warning
            } else {
                PlayLevel::Engine
            },
            text: line,
            source: String::new(),
        }
    }

    fn from(mut self, source: &str) -> Self {
        self.source = source.to_owned();
        self
    }
}

#[derive(Default)]
struct DebugInbox {
    events: Mutex<std::collections::VecDeque<(String, serde_json::Value)>>,
    arrived: std::sync::Condvar,
}

impl DebugInbox {
    fn push(&self, label: &str, event: serde_json::Value) {
        if let Ok(mut events) = self.events.lock() {
            if events.len() >= 4096 {
                events.pop_front();
            }
            events.push_back((label.to_owned(), event));
            self.arrived.notify_all();
        }
    }
}

fn debug_record(line: &str, prefix: &str) -> Option<serde_json::Value> {
    pipe_record(line, prefix, "debug")
}

fn pipe_record(line: &str, prefix: &str, kind: &str) -> Option<serde_json::Value> {
    let record = line.strip_prefix(prefix)?;
    if !record
        .strip_prefix("{\"")?
        .strip_prefix(kind)?
        .starts_with('"')
    {
        return None;
    }
    let mut value: serde_json::Value = serde_json::from_str(record).ok()?;
    Some(value.get_mut(kind)?.take())
}

#[derive(Default)]
struct PlayOutput {
    active: bool,
    run: u64,
    lines: std::collections::VecDeque<PlayLine>,
    schedules: std::collections::BTreeMap<String, serde_json::Value>,
    schedule_revision: u64,
    devtools: std::collections::BTreeMap<String, serde_json::Value>,
    requests: Vec<serde_json::Value>,
    network: super::network::NetworkLog,
    live: super::inspect::LiveRecords,
}

fn devtools_record(line: &str, prefix: &str) -> Option<serde_json::Value> {
    pipe_record(line, prefix, "devtools")
}

fn studio_record(line: &str, prefix: &str) -> Option<serde_json::Value> {
    pipe_record(line, prefix, "studio")
}

fn schedule_record(line: &str, prefix: &str) -> Option<serde_json::Value> {
    pipe_record(line, prefix, "schedule")
}

fn http_record(line: &str, prefix: &str) -> Option<serde_json::Value> {
    pipe_record(line, prefix, "http")
}

impl PlayOutput {
    pub(super) fn begin_run(&mut self) {
        self.run += 1;
        self.active = true;
        self.lines.clear();
        self.schedules.clear();
        self.schedule_revision += 1;
        self.devtools.clear();
        self.requests.clear();
        self.network.clear();
        self.live.clear();
    }

    pub(super) fn push(&mut self, run: u64, line: PlayLine) -> bool {
        if self.run != run || !self.active {
            return false;
        }
        if self.lines.len() >= 4096 {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        true
    }
}

#[derive(Clone)]
pub(super) struct LineRouter {
    output: Arc<Mutex<PlayOutput>>,
    profiles: Arc<Mutex<Store>>,
    debug: Arc<DebugInbox>,
    prefix: String,
    label: String,
    run: u64,
}

impl LineRouter {
    fn current(&self) -> Option<MutexGuard<'_, PlayOutput>> {
        let output = self.output.lock().ok()?;
        (output.active && output.run == self.run).then_some(output)
    }

    pub(super) fn route(&self, line: String, error: bool) -> bool {
        let (prefix, label, run) = (&self.prefix, &self.label, self.run);
        if let Some(batch) = profiler::profile_record(&line, prefix) {
            let Some(_session) = self.current() else {
                return false;
            };
            if let Ok(mut profiles) = self.profiles.lock() {
                profiles.ingest(label, batch);
            }
            return true;
        }
        if let Some(event) = debug_record(&line, prefix) {
            let Some(_session) = self.current() else {
                return false;
            };
            self.debug.push(label, event);
            return true;
        }
        let Some(mut output) = self.current() else {
            return false;
        };
        if let Some(schedule) = schedule_record(&line, prefix) {
            output.schedules.insert(label.clone(), schedule);
            output.schedule_revision += 1;
            return true;
        }
        if let Some(state) = devtools_record(&line, prefix) {
            output.devtools.insert(label.clone(), state);
            return true;
        }
        if let Some(record) = pipe_record(&line, prefix, "embed") {
            let process = if label.is_empty() {
                "Client"
            } else {
                label.as_str()
            };
            output.live.ingest_embed(process, &record);
            return true;
        }
        if let Some(record) = pipe_record(&line, prefix, "inspect") {
            let process = if label.is_empty() {
                "Client"
            } else {
                label.as_str()
            };
            output.live.ingest(process, record);
            return true;
        }
        if let Some(record) = http_record(&line, prefix) {
            let process = if label.is_empty() {
                "Playtest"
            } else {
                label.as_str()
            };
            output.network.ingest(process, &record);
            return true;
        }
        if let Some(request) = studio_record(&line, prefix) {
            if output.requests.len() < 64 {
                output.requests.push(request);
            }
            return true;
        }
        output.push(run, PlayLine::read(line, error, prefix).from(label))
    }
}

#[derive(Clone, Default)]
pub(super) struct Telemetry {
    output: Arc<Mutex<PlayOutput>>,
    profiles: Arc<Mutex<Store>>,
    debug: Arc<DebugInbox>,
}

impl Telemetry {
    pub(super) fn begin(&self, token: &str) -> Result<RunOutput> {
        let mut output = self
            .output
            .lock()
            .map_err(|_| anyhow::anyhow!("playtest output is unavailable"))?;
        let mut profiles = self
            .profiles
            .lock()
            .map_err(|_| anyhow::anyhow!("playtest profiles are unavailable"))?;
        let mut events = self
            .debug
            .events
            .lock()
            .map_err(|_| anyhow::anyhow!("playtest debugger is unavailable"))?;
        output.begin_run();
        profiles.begin_run();
        events.clear();
        Ok(RunOutput {
            telemetry: self.clone(),
            run: output.run,
            prefix: asterune_engine::log_pipe_prefix(token),
        })
    }

    pub(super) fn live(&self) -> super::inspect::LiveRecords {
        self.output
            .lock()
            .map(|output| output.live.clone())
            .unwrap_or_default()
    }

    pub(super) fn drain_requests(&self) -> Vec<serde_json::Value> {
        self.output
            .lock()
            .map(|mut output| std::mem::take(&mut output.requests))
            .unwrap_or_default()
    }

    pub(super) fn devtools(&self) -> Vec<(String, serde_json::Value)> {
        self.output
            .lock()
            .map(|output| {
                output
                    .devtools
                    .iter()
                    .map(|(label, state)| (label.clone(), state.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn drain_debug(&self) -> Vec<(String, serde_json::Value)> {
        self.debug
            .events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }

    pub(super) fn wait_reply(
        &self,
        label: &str,
        seq: u64,
        patience: Duration,
    ) -> Option<serde_json::Value> {
        let deadline = asterune_platform::time::Instant::now() + patience;
        let mut events = self.debug.events.lock().ok()?;
        loop {
            if let Some(index) = events.iter().position(|(from, event)| {
                from == label && event["event"] == "reply" && event["seq"] == seq
            }) {
                return events.remove(index).map(|(_, event)| event);
            }
            let now = asterune_platform::time::Instant::now();
            if now >= deadline {
                return None;
            }
            events = self
                .debug
                .arrived
                .wait_timeout(events, deadline - now)
                .ok()?
                .0;
        }
    }

    #[cfg(test)]
    pub(super) fn pretend_debug_event(&self, label: &str, event: serde_json::Value) {
        self.debug.push(label, event);
    }

    pub(super) fn drain_output(&self) -> Vec<PlayLine> {
        self.output
            .lock()
            .map(|mut output| Vec::from(std::mem::take(&mut output.lines)))
            .unwrap_or_default()
    }

    pub(super) fn profiles(&self) -> Arc<Mutex<Store>> {
        Arc::clone(&self.profiles)
    }

    #[cfg(test)]
    pub(super) fn pretend_devtools(&self, label: &str, state: serde_json::Value) {
        let mut output = self.output.lock().expect("playtest output");
        output.devtools.insert(label.to_owned(), state);
    }

    #[cfg(test)]
    pub(super) fn pretend_schedule(&self, label: &str, schedule: serde_json::Value) {
        let mut output = self.output.lock().expect("playtest output");
        output.schedules.insert(label.to_owned(), schedule);
        output.schedule_revision += 1;
    }

    pub(super) fn network(&self, since: u64) -> Option<(u64, Vec<serde_json::Value>)> {
        let output = self.output.lock().ok()?;
        let revision = output.network.revision();
        (revision != since).then(|| (revision, output.network.rows()))
    }

    pub(super) fn network_detail(&self, key: u64) -> Option<serde_json::Value> {
        self.output.lock().ok()?.network.detail(key)
    }

    pub(super) fn clear_network(&self) {
        if let Ok(mut output) = self.output.lock() {
            output.network.clear();
        }
    }

    #[cfg(test)]
    pub(super) fn pretend_http(&self, label: &str, record: serde_json::Value) {
        let mut output = self.output.lock().expect("playtest output");
        output.network.ingest(label, &record);
    }

    pub(super) fn schedules(&self, since: u64) -> Option<(u64, Vec<(String, serde_json::Value)>)> {
        let output = self.output.lock().ok()?;
        if output.schedule_revision == since {
            return None;
        }
        Some((
            output.schedule_revision,
            output
                .schedules
                .iter()
                .map(|(label, schedule)| (label.clone(), schedule.clone()))
                .collect(),
        ))
    }
}

pub(super) struct RunOutput {
    telemetry: Telemetry,
    run: u64,
    prefix: String,
}

impl RunOutput {
    pub(super) fn control_line(&self, record: &str) -> String {
        format!("{}{record}", self.prefix)
    }

    pub(super) fn forget_live(&self, label: &str) {
        self.telemetry.live().forget(label);
    }

    pub(super) fn router(&self, label: &str) -> LineRouter {
        LineRouter {
            output: Arc::clone(&self.telemetry.output),
            profiles: Arc::clone(&self.telemetry.profiles),
            debug: Arc::clone(&self.telemetry.debug),
            prefix: self.prefix.clone(),
            label: label.to_owned(),
            run: self.run,
        }
    }

    pub(super) fn finish(&self) {
        let Ok(mut output) = self.telemetry.output.lock() else {
            return;
        };
        if output.run != self.run || !output.active {
            return;
        }
        output.active = false;
        if let Ok(mut profiles) = self.telemetry.profiles.lock() {
            profiles.end_run();
        }
    }
}

impl Drop for RunOutput {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Wait briefly for the last buffered output after a child exits. Inherited
/// pipes must not keep Stop waiting for an unrelated descendant indefinitely.
pub(super) struct OutputReader {
    finished: mpsc::Receiver<()>,
    thread: asterune_platform::thread::JoinHandle<()>,
}

impl OutputReader {
    pub(super) fn finish(self, deadline: Instant) {
        if self
            .finished
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            != Err(mpsc::RecvTimeoutError::Timeout)
        {
            let _ = self.thread.join();
        }
    }
}

pub(super) fn read_stream(
    stream: impl std::io::Read + Send + 'static,
    error: bool,
    router: LineRouter,
) -> Result<OutputReader> {
    let (finished, receipt) = mpsc::channel();
    let thread = asterune_platform::thread::Builder::new()
        .name("playtest-output".into())
        .spawn(move || {
            for line in BufReader::new(stream)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if !router.route(line, error) {
                    break;
                }
            }
            let _ = finished.send(());
        })
        .context("failed to read playtest output")?;
    Ok(OutputReader {
        finished: receipt,
        thread,
    })
}

#[cfg(test)]
mod tests;
