pub mod filter;
mod limit;
mod record;
mod sink;
pub mod startup;
mod system;
mod time;

use asterune_platform::time::{Duration, Instant, SystemTime};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

use tracing::{Event, Level, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, Registry, reload};

pub use filter::SCRIPT;
pub use filter::is_engine_crate;
pub use record::Record;
pub use sink::{ConsoleFormat, KEEP_SESSIONS};
pub use system::{cpu_name, memory_bytes as total_memory_bytes, os_version};
pub use system::{peak_memory_bytes, resident_memory_bytes};
pub use tracing;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Console {
    #[default]
    Auto,
    Off,
    Json,
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub program: String,
    pub product: String,
    pub directory: Option<PathBuf>,
    pub header: Vec<String>,
    pub filter: Option<String>,
    pub console: Console,
}

pub const PIPE_MARKER: &str = "\u{1e}asterune-log ";

pub fn pipe_prefix(token: &str) -> String {
    format!("{PIPE_MARKER}{token} ")
}

const RECENT_LINES: usize = 300;

const SWEEP_EVERY: Duration = Duration::from_secs(2);

struct State {
    program: String,
    product: String,
    started: Instant,
    file: Option<Mutex<sink::FileSink>>,
    file_path: Option<PathBuf>,
    console: Option<sink::ConsoleSink>,
    #[cfg(target_os = "android")]
    logcat: Option<sink::LogcatSink>,
    pipe: Option<String>,
    recent: Mutex<VecDeque<Recent>>,
    taps: Mutex<Vec<Weak<TapQueue>>>,
    limiter: Mutex<limit::Limiter>,
    counts: [AtomicU64; 5],
    held: AtomicU64,
    reload: reload::Handle<EnvFilter, Registry>,
    program_filter: Mutex<Option<String>>,
    pinned: Option<String>,
    finished: AtomicBool,
}

static STATE: OnceLock<State> = OnceLock::new();

thread_local! {
    /// Inside the subscriber on this thread: an event raised while one is
    /// being written (a panic in a sink) is dropped, not deadlocked on.
    static WRITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn init(config: Config) -> bool {
    if STATE.get().is_some() {
        return false;
    }
    let pinned = asterune_env::LOG
        .string()
        .filter(|spec| filter::is_valid(spec));
    let spec = effective_spec(config.filter.as_deref(), pinned.as_deref());
    let env_filter =
        EnvFilter::try_new(filter::to_tracing(&spec)).unwrap_or_else(|_| EnvFilter::new("info"));
    let (filter_layer, reload) = reload::Layer::new(env_filter);
    let started_wall = SystemTime::now();

    let pipe = asterune_env::LOG_PIPE
        .string()
        .map(|token| pipe_prefix(&token));
    let format = match asterune_env::LOG_FORMAT.string().as_deref() {
        Some("json") => ConsoleFormat::Json,
        _ if config.console == Console::Json => ConsoleFormat::Json,
        _ => ConsoleFormat::Text,
    };
    let console = match config.console {
        Console::Off => None,
        Console::Auto if pipe.is_some() || cfg!(target_os = "android") => None,
        Console::Auto | Console::Json => Some(sink::ConsoleSink::new(format)),
    };

    let (file, file_path, file_error) = open_file(&config, started_wall);
    let state = State {
        program: config.program.clone(),
        product: config.product.clone(),
        started: Instant::now(),
        file_path: file.as_ref().map(|file| file.path.clone()),
        file: file.map(Mutex::new),
        console,
        #[cfg(target_os = "android")]
        logcat: Some(sink::LogcatSink::new("Asterune")),
        pipe,
        recent: Mutex::new(VecDeque::with_capacity(RECENT_LINES)),
        taps: Mutex::new(Vec::new()),
        limiter: Mutex::new(limit::Limiter::new(Instant::now())),
        counts: Default::default(),
        held: AtomicU64::new(0),
        reload,
        program_filter: Mutex::new(config.filter.clone()),
        pinned,
        finished: AtomicBool::new(false),
    };
    if STATE.set(state).is_err() {
        return false;
    }
    let installed = tracing_subscriber::registry()
        .with(filter_layer)
        .with(Hub)
        .try_init()
        .is_ok();
    if !installed {
        return false;
    }
    let _ = tracing_log::LogTracer::init();
    sync_log_max_level();
    write_header(&config, started_wall, &spec);
    asterune_platform::thread::Builder::new()
        .name("asterune-log".into())
        .spawn(|| {
            loop {
                asterune_platform::thread::sleep(SWEEP_EVERY);
                sweep();
            }
        })
        .ok();

    tracing::info!(target: "asterune_log", "Starting {}", config.product);
    if let Some(path) = &file_path {
        tracing::info!(target: "asterune_log", "Log file: {}", redact(&path.display().to_string()));
    }
    if let Some((path, error)) = file_error {
        tracing::warn!(target: "asterune_log", "Cannot create log file in {}: {error}", redact(&path.display().to_string()));
    }
    true
}

fn effective_spec(program: Option<&str>, pinned: Option<&str>) -> String {
    let base = filter::merge(&filter::default_spec(), program);
    match pinned {
        Some(pinned) => filter::merge(&base, Some(pinned)),
        None => base,
    }
}

fn open_file(
    config: &Config,
    started: SystemTime,
) -> (
    Option<sink::FileSink>,
    Option<PathBuf>,
    Option<(PathBuf, std::io::Error)>,
) {
    let explicit = asterune_env::LOG_FILE.string();
    if explicit
        .as_deref()
        .is_some_and(|value| value.eq_ignore_ascii_case("off"))
    {
        return (None, None, None);
    }
    let result = match explicit {
        Some(path) => {
            let path = PathBuf::from(path);
            sink::FileSink::at(path.clone()).map_err(|error| (path, error))
        }
        None => {
            let Some(directory) = asterune_env::LOG_DIR.path().or(config.directory.clone()) else {
                return (None, None, None);
            };
            let stamp = time::Civil::utc(started).file_stamp();
            sink::FileSink::create(&directory, &config.program, &stamp)
                .map_err(|error| (directory, error))
        }
    };
    match result {
        Ok(file) => {
            let path = file.path.clone();
            (Some(file), Some(path), None)
        }
        Err(failure) => (None, None, Some(failure)),
    }
}

fn write_header(config: &Config, started: SystemTime, spec: &str) {
    let Some(state) = STATE.get() else { return };
    let Some(file) = &state.file else { return };
    let local = time::Civil::local(started);
    let mut header = vec![config.product.clone()];
    header.extend(config.header.iter().cloned());
    header.push(format!("OS: {}", system::os()));
    header.push(format!("Hardware: {}", system::hardware()));
    header.push(format!(
        "Started: {} {} (pid {})",
        local.date_time(),
        local.zone(),
        asterune_platform::process_id()
    ));
    let arguments: Vec<String> = std::env::args().collect();
    header.push(format!("Command line: {}", redact(&arguments.join(" "))));
    header.push(format!("Log filter: {spec}"));
    let mut text = header.join("\n");
    text.push_str("\n\n");
    lock(file).raw(&text);
}

pub fn is_active() -> bool {
    STATE.get().is_some()
}

pub fn file_path() -> Option<&'static Path> {
    STATE.get()?.file_path.as_deref()
}

pub fn program() -> Option<&'static str> {
    STATE.get().map(|state| state.program.as_str())
}

pub fn recent() -> Vec<String> {
    recent_with(|recent| recent.line.clone())
}

pub fn recent_for_report() -> Vec<String> {
    recent_with(|recent| recent.report.clone())
}

fn recent_with(line: impl Fn(&Recent) -> String) -> Vec<String> {
    let Some(state) = STATE.get() else {
        return Vec::new();
    };
    // A crash on a thread that holds the lock must not hang the report.
    match state.recent.try_lock() {
        Ok(lines) => lines.iter().map(line).collect(),
        Err(std::sync::TryLockError::Poisoned(lines)) => {
            lines.into_inner().iter().map(line).collect()
        }
        Err(std::sync::TryLockError::WouldBlock) => Vec::new(),
    }
}

pub fn current_filter() -> Option<String> {
    let state = STATE.get()?;
    let program = lock(&state.program_filter).clone();
    Some(effective_spec(program.as_deref(), state.pinned.as_deref()))
}

pub fn filter_pinned() -> bool {
    STATE.get().is_some_and(|state| state.pinned.is_some())
}

pub fn set_filter(spec: Option<&str>) {
    let Some(state) = STATE.get() else { return };
    *lock(&state.program_filter) = spec.map(str::to_owned);
    let effective = effective_spec(spec, state.pinned.as_deref());
    let Ok(filter) = EnvFilter::try_new(filter::to_tracing(&effective)) else {
        return;
    };
    if state.reload.reload(filter).is_ok() {
        sync_log_max_level();
        tracing::debug!(target: "asterune_log", "Log filter: {effective}");
    }
}

pub fn program_filter() -> Option<String> {
    STATE
        .get()
        .and_then(|state| lock(&state.program_filter).clone())
}

pub fn filter_for_children() -> Option<String> {
    let state = STATE.get()?;
    state
        .pinned
        .clone()
        .or_else(|| lock(&state.program_filter).clone())
}

fn sync_log_max_level() {
    let Some(state) = STATE.get() else { return };
    let hint = state
        .reload
        .with_current(|filter| filter.max_level_hint())
        .ok()
        .flatten();
    let level = match hint.map(|hint| hint.into_level()) {
        None | Some(Some(Level::TRACE)) => log::LevelFilter::Trace,
        Some(None) => log::LevelFilter::Off,
        Some(Some(Level::ERROR)) => log::LevelFilter::Error,
        Some(Some(Level::WARN)) => log::LevelFilter::Warn,
        Some(Some(Level::INFO)) => log::LevelFilter::Info,
        Some(Some(Level::DEBUG)) => log::LevelFilter::Debug,
    };
    log::set_max_level(level);
}

fn sweep() {
    let Some(state) = STATE.get() else { return };
    let mut summaries = Vec::new();
    lock(&state.limiter).expire(Instant::now(), &mut summaries);
    for record in summaries {
        state.emit(&record);
    }
}

pub fn finish() {
    let Some(state) = STATE.get() else { return };
    if state.finished.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut summaries = Vec::new();
    lock(&state.limiter).drain(Instant::now(), &mut summaries);
    for record in summaries {
        state.emit(&record);
    }
    let uptime = format_duration(state.started.elapsed());
    let errors = state.counts[0].load(Ordering::Relaxed);
    let warnings = state.counts[1].load(Ordering::Relaxed);
    let held = state.held.load(Ordering::Relaxed);
    let mut message = format!(
        "Shutting down {}: uptime {uptime}, {}, {}",
        state.product,
        counted(errors, "error", "errors"),
        counted(warnings, "warning", "warnings")
    );
    if held > 0 {
        message.push_str(&format!(
            ", {} suppressed",
            counted(held, "repeated line", "repeated lines")
        ));
    }
    if let Some(peak) = peak_memory_bytes() {
        message.push_str(&format!(", peak memory {} MiB", peak >> 20));
    }
    tracing::info!(target: "asterune_log", "{message}");
}

fn counted(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

pub fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!(
            "{}h {:02}m {:02}s",
            seconds / 3600,
            (seconds % 3600) / 60,
            seconds % 60
        )
    } else if seconds >= 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{:.1} s", duration.as_secs_f64())
    }
}

pub fn redact(text: &str) -> String {
    static HOME: OnceLock<Option<String>> = OnceLock::new();
    let home = HOME.get_or_init(|| {
        let home = if cfg!(windows) {
            std::env::var_os("USERPROFILE")
        } else {
            std::env::var_os("HOME")
        }?;
        let home = home
            .to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_owned();
        (home.len() > 1).then_some(home)
    });
    match home {
        Some(home) if text.contains(home.as_str()) => text.replace(home.as_str(), "~"),
        _ => text.to_owned(),
    }
}

pub struct Tap(Arc<TapQueue>);

struct TapQueue {
    min: Level,
    capacity: usize,
    lines: Mutex<VecDeque<Record>>,
}

impl Tap {
    pub fn new(min: Level, capacity: usize) -> Self {
        let queue = Arc::new(TapQueue {
            min,
            capacity: capacity.max(1),
            lines: Mutex::new(VecDeque::new()),
        });
        if let Some(state) = STATE.get() {
            let mut taps = lock(&state.taps);
            taps.retain(|tap| tap.strong_count() > 0);
            taps.push(Arc::downgrade(&queue));
        }
        Self(queue)
    }

    pub fn drain(&self) -> Vec<Record> {
        lock(&self.0.lines).drain(..).collect()
    }
}

impl State {
    fn dispatch(&self, record: Record, site: &str) {
        let index = match record.level {
            Level::ERROR => 0,
            Level::WARN => 1,
            Level::INFO => 2,
            Level::DEBUG => 3,
            Level::TRACE => 4,
        };
        self.counts[index].fetch_add(1, Ordering::Relaxed);
        if record.is_script()
            && let Some(prefix) = &self.pipe
        {
            let level = match record.level {
                Level::ERROR => "error",
                Level::WARN => "warning",
                _ => "output",
            };
            pipe_line(
                prefix,
                serde_json::json!({ "level": level, "message": record.message }),
            );
        }
        let mut out = Vec::new();
        let verdict = lock(&self.limiter).admit(&record, site, Instant::now(), &mut out);
        for summary in &out {
            self.emit(summary);
        }
        match verdict {
            limit::Verdict::Write => self.emit(&record),
            limit::Verdict::Hold => {
                self.held.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn emit(&self, record: &Record) {
        let recent_line = Recent {
            line: record.file_line(),
            report: record.report_line(),
        };
        if let Some(file) = &self.file {
            lock(file).write(record);
        }
        if let Some(console) = &self.console {
            console.write(record);
        }
        #[cfg(target_os = "android")]
        if let Some(logcat) = &self.logcat {
            logcat.write(record);
        }
        if !record.is_script()
            && let Some(prefix) = &self.pipe
        {
            pipe_line(
                prefix,
                serde_json::json!({ "log": {
                    "level": record::level_name(record.level),
                    "area": record.area,
                    "message": record.text(),
                }}),
            );
        }
        {
            let mut recent = lock(&self.recent);
            if recent.len() == RECENT_LINES {
                recent.pop_front();
            }
            recent.push_back(recent_line);
        }
        let taps = lock(&self.taps);
        for tap in taps.iter().filter_map(Weak::upgrade) {
            if record.level > tap.min || record.is_script() {
                continue;
            }
            let mut lines = lock(&tap.lines);
            if lines.len() == tap.capacity {
                lines.pop_front();
            }
            lines.push_back(record.clone());
        }
    }
}

struct Recent {
    line: String,
    report: String,
}

pub fn pipe_line(prefix: &str, record: impl std::fmt::Display) {
    #[cfg(target_family = "wasm")]
    if let Some(hear) = page::HEARS.get() {
        hear(&format!("{prefix}{record}"));
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{prefix}{record}").and_then(|()| out.flush());
    }
}

#[cfg(target_family = "wasm")]
pub mod page {
    pub(super) static HEARS: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

    pub fn send_pipe_to(hear: fn(&str)) {
        let _ = HEARS.set(hear);
    }
}

struct Writing;

impl Drop for Writing {
    fn drop(&mut self) {
        WRITING.set(false);
    }
}

struct Hub;

impl<S: Subscriber> Layer<S> for Hub {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let Some(state) = STATE.get() else { return };
        if WRITING.get() {
            return;
        }
        WRITING.set(true);
        let _writing = Writing;
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        let mut fields = record::Fields::default();
        event.record(&mut fields);
        let mut record = Record::new(
            *metadata.level(),
            metadata.target(),
            redact(&fields.message),
        );
        record.fields = fields
            .fields
            .into_iter()
            .map(|(name, value)| (name, redact(&value)))
            .collect();
        record.source = metadata.file().map(|file| {
            let file = redact(&file.replace('\\', "/"));
            format!("{file}:{}", metadata.line().unwrap_or_default())
        });
        let site = format!(
            "{}:{}:{}",
            metadata.target(),
            metadata.file().unwrap_or_default(),
            metadata.line().unwrap_or_default()
        );
        state.dispatch(record, &site);
    }
}

#[macro_export]
macro_rules! first_for {
    ($key:expr) => {{
        static SEEN: ::std::sync::Mutex<::std::option::Option<::std::collections::HashSet<u64>>> =
            ::std::sync::Mutex::new(::std::option::Option::None);
        $crate::__first_for(&SEEN, &$key)
    }};
}

#[doc(hidden)]
pub fn __first_for<K: std::hash::Hash + ?Sized>(
    seen: &Mutex<Option<std::collections::HashSet<u64>>>,
    key: &K,
) -> bool {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    let hash = hasher.finish();
    let mut seen = lock(seen);
    let seen = seen.get_or_insert_with(Default::default);
    if seen.len() >= 4096 && !seen.contains(&hash) {
        seen.clear();
    }
    seen.insert(hash)
}

#[macro_export]
macro_rules! once {
    ($level:ident, $($arg:tt)+) => {{
        static ONCE: ::std::sync::Once = ::std::sync::Once::new();
        ONCE.call_once(|| $crate::tracing::$level!($($arg)+));
    }};
}

pub fn attach_parent_console() {
    #[cfg(windows)]
    windows_console::attach();
}

#[cfg(windows)]
mod windows_console {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };

    pub(super) fn attach() {
        // Safety: plain Win32 calls on this process's own handles.
        unsafe {
            let has = |id| {
                let handle = GetStdHandle(id);
                !handle.is_null() && handle != INVALID_HANDLE_VALUE
            };
            if has(STD_ERROR_HANDLE) || AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                return;
            }
            let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
            let console = CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if console == INVALID_HANDLE_VALUE {
                return;
            }
            if !has(STD_OUTPUT_HANDLE) {
                SetStdHandle(STD_OUTPUT_HANDLE, console);
            }
            SetStdHandle(STD_ERROR_HANDLE, console);
        }
    }
}

#[cfg(test)]
mod tests;
