#[cfg(not(target_family = "wasm"))]
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HardwareInfo {
    pub cpu: String,
    pub cores: u32,
    pub memory: Option<u64>,
    pub gpu: Option<String>,
    pub gpu_backend: Option<String>,
    pub video_memory: Option<u64>,
    pub architecture: String,
    pub os_version: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PowerInfo {
    pub on_battery: bool,
    pub percent: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickRequest {
    pub title: Option<String>,
    pub filters: Vec<PickFilter>,
    pub multiple: bool,
    pub name: Option<String>,
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PickFilter {
    pub label: String,
    pub extensions: Vec<String>,
}

impl PickFilter {
    pub fn parse(text: &str) -> Self {
        let (label, patterns) = match text.split_once('|') {
            Some((label, patterns)) => (label.trim().to_owned(), patterns),
            None => (text.trim().to_owned(), text),
        };
        let extensions = patterns
            .split([';', ','])
            .map(|pattern| {
                pattern
                    .trim()
                    .trim_start_matches("*.")
                    .trim_start_matches('.')
            })
            .filter(|extension| !extension.is_empty() && *extension != "*")
            .map(str::to_owned)
            .collect();
        Self { label, extensions }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    Save,
    Folder,
}

pub type Picked = Box<dyn FnOnce(Result<Vec<PathBuf>, String>) + Send>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcessRequest {
    pub program: String,
    pub arguments: Vec<String>,
    pub directory: Option<PathBuf>,
    pub environment: Vec<(String, String)>,
    pub input: Option<Vec<u8>>,
    pub timeout: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcessOutput {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

pub trait SystemProvider: Send + Sync {
    fn set_clipboard(&self, text: &str) -> Result<(), String>;
    fn clipboard(&self) -> Result<String, String>;
    fn open_url(&self, url: &str) -> Result<bool, String>;
    fn notify(&self, title: &str, body: &str) -> Result<(), String>;
    fn hardware(&self) -> HardwareInfo;
    fn power(&self) -> Option<PowerInfo>;
    fn locale(&self) -> String;
    fn time_zone(&self) -> String;
    fn pick(&self, what: Pick, request: &PickRequest, answer: Picked);
    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, String>;
}

pub fn local_hardware() -> HardwareInfo {
    HardwareInfo {
        cpu: cpu_name().unwrap_or_else(|| std::env::consts::ARCH.to_owned()),
        cores: asterune_platform::thread::available_parallelism()
            .map_or(1, |count| count.get() as u32),
        memory: total_memory(),
        gpu: None,
        gpu_backend: None,
        video_memory: None,
        architecture: std::env::consts::ARCH.to_owned(),
        os_version: os_version(),
    }
}

fn cpu_name() -> Option<String> {
    if cfg!(target_os = "linux") || cfg!(target_os = "android") {
        let text = asterune_platform::fs::read_to_string("/proc/cpuinfo").ok()?;
        return text.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            matches!(key.trim(), "model name" | "Hardware" | "Processor")
                .then(|| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        });
    }
    std::env::var("PROCESSOR_IDENTIFIER").ok()
}

fn total_memory() -> Option<u64> {
    if cfg!(target_os = "linux") || cfg!(target_os = "android") {
        let text = asterune_platform::fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find(|line| line.starts_with("MemTotal:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        return Some(kib * 1024);
    }
    None
}

fn os_version() -> String {
    if cfg!(target_os = "linux")
        && let Ok(text) = asterune_platform::fs::read_to_string("/etc/os-release")
        && let Some(name) = text
            .lines()
            .find_map(|line| line.strip_prefix("PRETTY_NAME="))
    {
        return name.trim_matches('"').to_owned();
    }
    std::env::consts::OS.to_owned()
}

pub fn local_locale() -> String {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let tag = value
                .split(['.', '@'])
                .next()
                .unwrap_or("")
                .replace('_', "-");
            if !tag.is_empty() && tag != "C" && tag != "POSIX" {
                return tag;
            }
        }
    }
    "en-US".to_owned()
}

pub fn local_time_zone() -> String {
    if let Ok(zone) = std::env::var("TZ") {
        let zone = zone.trim_start_matches(':');
        if !zone.is_empty() {
            return zone.to_owned();
        }
    }
    if let Ok(text) = asterune_platform::fs::read_to_string("/etc/timezone") {
        let zone = text.trim();
        if !zone.is_empty() {
            return zone.to_owned();
        }
    }
    if let Ok(target) = asterune_platform::fs::read_link("/etc/localtime") {
        let text = target.to_string_lossy();
        if let Some((_, zone)) = text.split_once("zoneinfo/") {
            return zone.to_owned();
        }
    }
    "UTC".to_owned()
}

#[cfg(target_family = "wasm")]
pub fn run_local(request: &ProcessRequest) -> Result<ProcessOutput, String> {
    Err(format!("{}: a web page runs no programs", request.program))
}

#[cfg(not(target_family = "wasm"))]
pub fn run_local(request: &ProcessRequest) -> Result<ProcessOutput, String> {
    let mut command = std::process::Command::new(&request.program);
    command.args(&request.arguments);
    if let Some(directory) = &request.directory {
        command.current_dir(directory);
    }
    for (key, value) in &request.environment {
        command.env(key, value);
    }
    if request.input.is_none() {
        command.stdin(std::process::Stdio::null());
    }
    let piped = asterune_spawn::Piped {
        stdin: request.input.is_some(),
        stdout: true,
        stderr: true,
    };
    let mut child = asterune_spawn::Child::start(&mut command, piped)
        .map_err(|error| format!("{}: {error}", request.program))?;
    if let (Some(input), Some(mut stdin)) = (&request.input, child.take_stdin()) {
        let input = input.clone();
        asterune_platform::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        asterune_platform::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = read(child.take_stdout());
    let stderr = read(child.take_stderr());
    let deadline = request
        .timeout
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| {
            asterune_platform::time::Instant::now()
                + asterune_platform::time::Duration::from_secs_f64(seconds)
        });
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(error) => return Err(format!("{}: {error}", request.program)),
        }
        if deadline.is_some_and(|deadline| asterune_platform::time::Instant::now() >= deadline) {
            let _ = child.kill();
            timed_out = true;
            break child.wait().ok();
        }
        asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(5));
    };
    Ok(ProcessOutput {
        code: status.and_then(|status| status.code()),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
        timed_out,
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HeadlessSystem;

const NO_DESKTOP: &str = "there is no desktop here (a headless run)";

impl SystemProvider for HeadlessSystem {
    fn set_clipboard(&self, _: &str) -> Result<(), String> {
        Err(NO_DESKTOP.into())
    }
    fn clipboard(&self) -> Result<String, String> {
        Err(NO_DESKTOP.into())
    }
    fn open_url(&self, _: &str) -> Result<bool, String> {
        Err(NO_DESKTOP.into())
    }
    fn notify(&self, _: &str, _: &str) -> Result<(), String> {
        Err(NO_DESKTOP.into())
    }
    fn hardware(&self) -> HardwareInfo {
        local_hardware()
    }
    fn power(&self) -> Option<PowerInfo> {
        None
    }
    fn locale(&self) -> String {
        local_locale()
    }
    fn time_zone(&self) -> String {
        local_time_zone()
    }
    fn pick(&self, _: Pick, _: &PickRequest, answer: Picked) {
        answer(Err(NO_DESKTOP.into()));
    }
    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, String> {
        run_local(request)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SystemCall {
    SetClipboard(String),
    GetClipboard,
    OpenUrl(String),
    Notify { title: String, body: String },
    PickOpen(PickRequest),
    PickSave(PickRequest),
    PickFolder(PickRequest),
    Run(ProcessRequest),
}

#[derive(Debug, Default)]
struct Script {
    calls: Vec<SystemCall>,
    clipboard: String,
    agree: bool,
    picks: std::collections::VecDeque<Vec<PathBuf>>,
    runs: std::collections::VecDeque<ProcessOutput>,
    hardware: HardwareInfo,
}

#[derive(Clone, Debug, Default)]
pub struct ScriptedSystem(Arc<Mutex<Script>>);

impl ScriptedSystem {
    pub fn new() -> Self {
        Self::default()
    }

    fn script(&self) -> std::sync::MutexGuard<'_, Script> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn with_clipboard(self, text: impl Into<String>) -> Self {
        self.script().clipboard = text.into();
        self
    }

    pub fn agreeing(self) -> Self {
        self.script().agree = true;
        self
    }

    pub fn picking(self, paths: Vec<PathBuf>) -> Self {
        self.script().picks.push_back(paths);
        self
    }

    pub fn running(self, code: i32, stdout: impl Into<Vec<u8>>) -> Self {
        self.script().runs.push_back(ProcessOutput {
            code: Some(code),
            stdout: stdout.into(),
            ..ProcessOutput::default()
        });
        self
    }

    pub fn with_hardware(self, hardware: HardwareInfo) -> Self {
        self.script().hardware = hardware;
        self
    }

    pub fn calls(&self) -> Vec<SystemCall> {
        self.script().calls.clone()
    }

    pub fn clipboard_text(&self) -> String {
        self.script().clipboard.clone()
    }

    fn record(&self, call: SystemCall) {
        self.script().calls.push(call);
    }

    fn next_pick(&self) -> Vec<PathBuf> {
        self.script().picks.pop_front().unwrap_or_default()
    }
}

impl SystemProvider for ScriptedSystem {
    fn set_clipboard(&self, text: &str) -> Result<(), String> {
        self.record(SystemCall::SetClipboard(text.to_owned()));
        self.script().clipboard = text.to_owned();
        Ok(())
    }
    fn clipboard(&self) -> Result<String, String> {
        self.record(SystemCall::GetClipboard);
        Ok(self.script().clipboard.clone())
    }
    fn open_url(&self, url: &str) -> Result<bool, String> {
        self.record(SystemCall::OpenUrl(url.to_owned()));
        Ok(self.script().agree)
    }
    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        self.record(SystemCall::Notify {
            title: title.to_owned(),
            body: body.to_owned(),
        });
        Ok(())
    }
    fn hardware(&self) -> HardwareInfo {
        self.script().hardware.clone()
    }
    fn power(&self) -> Option<PowerInfo> {
        None
    }
    fn locale(&self) -> String {
        "en-US".to_owned()
    }
    fn time_zone(&self) -> String {
        "UTC".to_owned()
    }
    fn pick(&self, what: Pick, request: &PickRequest, answer: Picked) {
        self.record(match what {
            Pick::Open => SystemCall::PickOpen(request.clone()),
            Pick::Save => SystemCall::PickSave(request.clone()),
            Pick::Folder => SystemCall::PickFolder(request.clone()),
        });
        answer(Ok(self.next_pick()));
    }
    fn run(&self, request: &ProcessRequest) -> Result<ProcessOutput, String> {
        self.record(SystemCall::Run(request.clone()));
        self.script()
            .runs
            .pop_front()
            .ok_or_else(|| format!("{}: no such program", request.program))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_filter_parses_label_and_patterns() {
        assert_eq!(
            PickFilter::parse("Levels|*.lvl;*.map"),
            PickFilter {
                label: "Levels".into(),
                extensions: vec!["lvl".into(), "map".into()]
            }
        );
        assert_eq!(PickFilter::parse("*.png").extensions, ["png"]);
        assert!(PickFilter::parse("*.*").extensions.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn run_local_captures_output_and_code() {
        let output = run_local(&ProcessRequest {
            program: "sh".into(),
            arguments: vec![
                "-c".into(),
                "read x; echo out $x; echo err >&2; exit 3".into(),
            ],
            input: Some(b"in\n".to_vec()),
            ..ProcessRequest::default()
        })
        .unwrap();
        assert_eq!(output.code, Some(3));
        assert_eq!(output.stdout, b"out in\n");
        assert_eq!(output.stderr, b"err\n");
        assert!(!output.timed_out);
    }

    #[cfg(unix)]
    #[test]
    fn run_local_timeout_stops_program() {
        let started = asterune_platform::time::Instant::now();
        let output = run_local(&ProcessRequest {
            program: "sleep".into(),
            arguments: vec!["5".into()],
            timeout: Some(0.1),
            ..ProcessRequest::default()
        })
        .unwrap();
        assert!(output.timed_out);
        assert_eq!(output.code, None);
        assert!(started.elapsed() < asterune_platform::time::Duration::from_secs(4));
    }
}
