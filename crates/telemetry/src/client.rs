use asterune_platform::time::{Duration, Instant, SystemTime};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard};

use crate::context::{self, Trail};
use crate::counting;
use crate::crash;
use crate::hang;
use crate::outbox::{self, Outbox};
use crate::schema::{
    Cause, Crash, Display, End, Gpu, Language, Level, Origin, Product, Report, SCHEMA, Session,
    Surface, System,
};
use crate::session::Collector;
use crate::upload::{Pass, Uploader};

pub const DEFAULT_ENDPOINT: &str = "https://telemetry.asterune.com";

const CHECKPOINT_EVERY: Duration = Duration::from_secs(60);
const STALE_AFTER: Duration = Duration::from_secs(180);
const LOG_EVERY: Duration = Duration::from_secs(2);
const FIRST_RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(30 * 60);
const CRASH_REPORT_LIMIT: u64 = 1024 * 1024;
const COUNT_EVERY: Duration = Duration::from_secs(3600);

pub struct Config {
    pub surface: Surface,
    pub product: Product,
    pub directory: PathBuf,
    pub logs: Option<PathBuf>,
    pub level: Level,
    pub endpoint: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub disabled: bool,
    pub level: Level,
    pub install: Option<String>,
    /// Reports waiting to be sent.
    pub queued: usize,
    pub directory: Option<PathBuf>,
    pub endpoint: Option<String>,
}

static CLIENT: Mutex<Option<Client>> = Mutex::new(None);
static COLLECTING: AtomicBool = AtomicBool::new(false);
static CRASHES: AtomicBool = AtomicBool::new(false);
static WRITING: Mutex<()> = Mutex::new(());

fn writing() -> MutexGuard<'static, ()> {
    WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Client {
    endpoint: String,
    surface: Surface,
    product: Product,
    directory: PathBuf,
    logs: Option<PathBuf>,
    level: Level,
    session: String,
    system: System,
    collector: Collector,
    trail: Trail,
    hangs: usize,
    tap: Option<asterune_log::Tap>,
    last_log: Instant,
    last_checkpoint: Instant,
    worker: Option<Sender<Job>>,
    finished: bool,
}

enum Job {
    Sweep {
        level: Level,
        install: Option<String>,
        system: System,
        count: counting::Base,
    },
    Checkpoint(PathBuf, Vec<u8>, Kept),
    Send,
}

#[derive(Clone, Copy)]
enum Kept {
    Trail,
    Session,
}

impl Kept {
    fn still(self) -> bool {
        match self {
            Self::Trail => CRASHES.load(Ordering::Relaxed),
            Self::Session => COLLECTING.load(Ordering::Relaxed),
        }
    }
}

fn lock() -> MutexGuard<'static, Option<Client>> {
    CLIENT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn disabled() -> bool {
    asterune_env::TELEMETRY
        .string()
        .is_some_and(|value| matches!(value.trim(), "off" | "0" | "false" | "no"))
}

fn endpoint() -> String {
    asterune_env::TELEMETRY_URL
        .string()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned())
}

pub fn start(config: Config) {
    let mut guard = lock();
    if guard.as_ref().is_some_and(|client| !client.finished) {
        return;
    }
    let level = if disabled() { Level::Off } else { config.level };
    let now = Instant::now();
    let mut client = Client {
        endpoint: config.endpoint.unwrap_or_else(endpoint),
        surface: config.surface,
        product: config.product,
        directory: config.directory,
        logs: config.logs,
        level: Level::Off,
        session: random_id(8),
        system: system(),
        collector: Collector::new(now, unix_now() / 86_400),
        trail: Trail::default(),
        hangs: 0,
        tap: None,
        last_log: now,
        last_checkpoint: now,
        worker: None,
        finished: false,
    };
    client.apply(level);
    *guard = Some(client);
}

pub fn set_level(level: Level) {
    let level = if disabled() { Level::Off } else { level };
    if let Some(client) = lock().as_mut() {
        client.apply(level);
    }
}

pub fn crash_marker() -> Option<String> {
    let guard = lock();
    let client = guard.as_ref()?;
    client.level.crashes().then(|| {
        format!(
            "{}{} {} {}",
            crash::MARKER,
            client.session,
            client.surface.name(),
            client.product.profile
        )
    })
}

pub fn frame(work_ms: f32, gpu_ms: Option<f32>, stages: impl FnOnce() -> Vec<(&'static str, f32)>) {
    if !COLLECTING.load(Ordering::Relaxed) {
        return;
    }
    let mut guard = lock();
    let Some(client) = guard.as_mut().filter(|client| !client.finished) else {
        return;
    };
    let Client {
        collector, trail, ..
    } = client;
    collector.frame(work_ms, gpu_ms, trail.activity.as_deref(), stages);
    client.tick();
}

macro_rules! when_collecting {
    (|$client:ident| $body:expr) => {
        if COLLECTING.load(Ordering::Relaxed)
            && let Some($client) = lock().as_mut().filter(|client| !client.finished)
        {
            $body;
        }
    };
}

pub fn milestone(name: &str) {
    when_collecting!(|client| client.collector.milestone(name));
}

pub fn timing(name: &str, took: Duration) {
    when_collecting!(|client| client.collector.timing(name, took.as_secs_f64()));
}

pub fn scene(instances: usize, parts: usize, entities: usize) {
    when_collecting!(|client| client.collector.scene(
        instances as u64,
        parts as u64,
        entities as u64
    ));
}

pub fn graphics(key: &str, value: impl ToString) {
    when_collecting!(|client| client.collector.graphics(key, value.to_string()));
}

pub fn command(id: &str) {
    if CRASHES.load(Ordering::Relaxed)
        && let Some(client) = lock().as_mut().filter(|client| !client.finished)
        && client.trail.command(id, unix_ms())
    {
        client.save_trail();
    }
}

pub fn set_activity(activity: Option<&'static str>) {
    if CRASHES.load(Ordering::Relaxed)
        && let Some(client) = lock().as_mut().filter(|client| !client.finished)
        && client.trail.activity.as_deref() != activity
    {
        client.trail.activity = activity.map(str::to_owned);
        client.save_trail();
    }
}

pub fn during<T>(activity: &'static str, run: impl FnOnce() -> T) -> T {
    if !CRASHES.load(Ordering::Relaxed) {
        return run();
    }
    let before = lock()
        .as_mut()
        .and_then(|client| client.trail.activity.clone());
    set_activity(Some(activity));
    let value = run();
    if let Some(client) = lock().as_mut().filter(|client| !client.finished)
        && client.trail.activity.as_deref() == Some(activity)
    {
        client.trail.activity = before;
        client.save_trail();
    }
    value
}

pub fn set_language(language: Language) {
    if let Some(client) = lock().as_mut()
        && client.trail.language != Some(language)
    {
        client.trail.language = Some(language);
        client.save_trail();
    }
}

pub fn count(key: &str, by: u64) {
    when_collecting!(|client| client.collector.count(key, by));
}

pub fn tally(key: &str, total: u64) {
    when_collecting!(|client| client.collector.tally(key, total));
}

pub fn gpu(gpu: Gpu) {
    if let Some(client) = lock().as_mut() {
        client.system.gpu = Some(gpu);
    }
}

pub fn display(display: Display) {
    if let Some(client) = lock().as_mut() {
        client.system.display = Some(display);
    }
}

pub fn finish(end: End) {
    let mut guard = lock();
    let Some(client) = guard.as_mut().filter(|client| !client.finished) else {
        return;
    };
    let _writing = writing();
    client.finished = true;
    COLLECTING.store(false, Ordering::Relaxed);
    CRASHES.store(false, Ordering::Relaxed);
    hang::watch(false);
    if end == End::Clean {
        let _ =
            asterune_platform::fs::remove_file(context::path(&client.directory, &client.session));
    }
    if !client.level.performance() {
        return;
    }
    client.drain_log();
    let report = Report::Session(client.report(end));
    if let Err(error) = client.outbox().put(&report) {
        tracing::debug!("Cannot queue the session report: {error}");
    }
    let _ = asterune_platform::fs::remove_file(client.checkpoint_path());
    if let Some(worker) = &client.worker {
        let _ = worker.send(Job::Send);
    }
}

pub fn on_crash() {
    let Ok(mut guard) = CLIENT.try_lock() else {
        return;
    };
    let Some(client) = guard.as_mut().filter(|client| !client.finished) else {
        return;
    };
    if !client.level.crashes() {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(&client.trail) {
        let path = context::path(&client.directory, &client.session);
        let _ = asterune_platform::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
        let _ = asterune_platform::fs::write(path, bytes);
    }
    if !client.level.performance() {
        return;
    }
    let session = client.report(End::Crashed);
    if let Ok(bytes) = serde_json::to_vec(&session) {
        let path = client.checkpoint_path();
        let _ = asterune_platform::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
        let _ = asterune_platform::fs::write(path, bytes);
    }
}

pub(crate) fn hang(report: bool, sample: impl FnOnce() -> Option<crate::hang::Sample>) -> bool {
    let mut guard = match CLIENT.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return false,
    };
    let Some(client) = guard.as_mut().filter(|client| !client.finished) else {
        return true;
    };
    if !report || !client.level.crashes() {
        return true;
    }
    client.hangs += 1;
    let mut crash = Crash {
        origin: client.origin(format!("hang-{}-{}", client.session, client.hangs)),
        occurred_at: unix_now(),
        cause: Cause::Hang,
        message: "The main thread stopped responding".to_owned(),
        location: None,
        thread: Some("main".to_owned()),
        backtrace: Vec::new(),
        stack: Vec::new(),
        symbols: crate::stack::symbols().cloned(),
        log: crash::recent_log(),
        context: client.trail.context(unix_ms()),
    };
    if let Some(sample) = sample() {
        crash.backtrace = sample.backtrace;
        crash.stack = sample.stack;
    }
    if let Err(error) = client.outbox().put(&Report::Crash(crash)) {
        tracing::debug!("Cannot queue the hang report: {error}");
    }
    if let Some(worker) = &client.worker {
        let _ = worker.send(Job::Send);
    }
    true
}

pub(crate) fn hang_ended(took: Duration) {
    when_collecting!(|client| client.collector.timing("hang", took.as_secs_f64()));
}

pub fn reset_install() {
    if let Some(client) = lock().as_mut() {
        if let Ok(old) = asterune_platform::fs::read_to_string(client.install_path()) {
            outbox::forget(&client.directory, old.trim());
        }
        let _ = asterune_platform::fs::remove_file(client.install_path());
        client.outbox().retain(|kind| kind == "ping");
        if client.level.identified() {
            client.install();
        }
        if let Some(worker) = &client.worker {
            let _ = worker.send(Job::Send);
        }
    }
}

pub fn status() -> Status {
    let guard = lock();
    let Some(client) = guard.as_ref() else {
        return Status {
            disabled: disabled(),
            ..Status::default()
        };
    };
    Status {
        disabled: disabled(),
        level: client.level,
        install: asterune_platform::fs::read_to_string(client.install_path())
            .ok()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty()),
        queued: client.outbox().list().len(),
        directory: Some(client.directory.clone()),
        endpoint: Some(client.endpoint.clone()),
    }
}

impl Client {
    fn apply(&mut self, level: Level) {
        let _writing = writing();
        let was = self.level;
        self.level = level;
        let crashes = level.crashes() && !self.finished;
        CRASHES.store(crashes, Ordering::Relaxed);
        hang::watch(crashes);
        if !level.performance() {
            COLLECTING.store(false, Ordering::Relaxed);
            if was.performance() {
                self.collector.clear();
                self.tap = None;
                let _ = asterune_platform::fs::remove_dir_all(self.directory.join("pending"));
                self.outbox().retain(|kind| kind != "session");
            }
        }
        if !level.identified() {
            if was.identified() || self.install_path().exists() {
                self.outbox().retain(|kind| kind == "ping");
                let _ = asterune_platform::fs::remove_dir_all(self.directory.join("pending"));
                let _ = asterune_platform::fs::remove_file(self.install_path());
            }
            let _ = asterune_platform::fs::remove_dir_all(context::directory(&self.directory));
        }
        if !level.counts() {
            self.outbox().clear();
            counting::forget(&self.directory);
            if self.worker.is_some() {
                self.start_worker(level, None);
            }
            return;
        }
        if level.performance() && !self.finished {
            if self.tap.is_none() {
                self.tap = Some(asterune_log::Tap::new(tracing::Level::WARN, 1024));
            }
            COLLECTING.store(true, Ordering::Relaxed);
        }
        let install = level.identified().then(|| self.install());
        self.start_worker(level, install);
        self.save_trail();
    }

    fn start_worker(&mut self, level: Level, install: Option<String>) {
        let worker = self.worker.get_or_insert_with(|| {
            spawn_worker(
                self.endpoint.clone(),
                Outbox::new(self.directory.join("outbox")),
                self.directory.clone(),
                self.logs.clone(),
                &self.product,
            )
        });
        let _ = worker.send(Job::Sweep {
            level,
            install,
            system: self.system.clone(),
            count: counting::Base {
                version: self.product.version.clone(),
                os: self.system.os.clone(),
                arch: self.system.arch.clone(),
                level,
            },
        });
    }

    fn install_path(&self) -> PathBuf {
        self.directory.join("install")
    }

    fn checkpoint_path(&self) -> PathBuf {
        self.directory
            .join("pending")
            .join(format!("{}.json", self.session))
    }

    fn save_trail(&self) {
        if !self.level.crashes() {
            return;
        }
        if let (Some(worker), Ok(bytes)) = (&self.worker, serde_json::to_vec(&self.trail)) {
            let path = context::path(&self.directory, &self.session);
            let _ = worker.send(Job::Checkpoint(path, bytes, Kept::Trail));
        }
    }

    fn outbox(&self) -> Outbox {
        Outbox::new(self.directory.join("outbox"))
    }

    fn install(&self) -> String {
        let path = self.install_path();
        if let Ok(id) = asterune_platform::fs::read_to_string(&path)
            && !id.trim().is_empty()
        {
            return id.trim().to_owned();
        }
        let id = random_id(16);
        let _ = asterune_platform::fs::create_dir_all(&self.directory);
        let _ = asterune_platform::fs::write(&path, &id);
        id
    }

    fn origin(&self, id: String) -> Origin {
        Origin {
            schema: SCHEMA,
            id,
            install: self.install(),
            session: self.session.clone(),
            product: self.product.clone(),
            surface: self.surface,
            system: self.system.clone(),
            language: self.trail.language,
        }
    }

    fn report(&self, end: End) -> Session {
        self.collector
            .session(self.origin(format!("session-{}", self.session)), end)
    }

    fn drain_log(&mut self) {
        let Some(tap) = &self.tap else { return };
        for record in tap.drain() {
            let level = if record.level == tracing::Level::ERROR {
                "error"
            } else {
                "warn"
            };
            self.collector.log(
                level,
                &record.area,
                record.source.as_deref(),
                &record.text(),
            );
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_log) >= LOG_EVERY {
            self.last_log = now;
            self.drain_log();
        }
        if now.duration_since(self.last_checkpoint) >= CHECKPOINT_EVERY {
            self.last_checkpoint = now;
            let session = self.report(End::Lost);
            if let (Some(worker), Ok(bytes)) = (&self.worker, serde_json::to_vec(&session)) {
                let _ = worker.send(Job::Checkpoint(
                    self.checkpoint_path(),
                    bytes,
                    Kept::Session,
                ));
            }
        }
    }
}

fn spawn_worker(
    endpoint: String,
    outbox: Outbox,
    directory: PathBuf,
    logs: Option<PathBuf>,
    product: &Product,
) -> Sender<Job> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let user_agent = format!("asterune-{}/{}", product.name, product.version);
    let this_build = product.clone();
    let spawned = asterune_platform::thread::Builder::new()
        .name("telemetry".into())
        .spawn(move || {
            let uploader = Uploader::new(endpoint, user_agent, directory.clone());
            work(
                &receiver,
                uploader,
                &outbox,
                &directory,
                logs.as_deref(),
                &this_build,
            );
        });
    if let Err(error) = spawned {
        tracing::debug!("Cannot start the telemetry thread: {error}");
    }
    sender
}

fn work(
    receiver: &Receiver<Job>,
    mut uploader: Uploader,
    outbox: &Outbox,
    directory: &Path,
    logs: Option<&Path>,
    this_build: &Product,
) {
    let mut retry_in: Option<Duration> = None;
    let mut wait = COUNT_EVERY;
    let mut counting: Option<counting::Base> = None;
    loop {
        let job = match receiver.recv_timeout(wait) {
            Ok(job) => Some(job),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let woken = job.is_some();
        match job {
            Some(Job::Sweep {
                level,
                install,
                system,
                count,
            }) => {
                if !level.counts() {
                    outbox.clear();
                    counting::forget(directory);
                }
                sweep(
                    directory,
                    logs,
                    outbox,
                    level,
                    install.as_deref(),
                    &system,
                    this_build,
                );
                counting = Some(count);
            }
            Some(Job::Checkpoint(path, bytes, kept)) => {
                let _writing = writing();
                if kept.still() {
                    let _ = asterune_platform::fs::create_dir_all(
                        path.parent().unwrap_or(Path::new(".")),
                    );
                    let temporary = path.with_extension("json.part");
                    if asterune_platform::fs::write(&temporary, bytes).is_ok() {
                        let _ = asterune_platform::fs::rename(&temporary, &path);
                    }
                }
                continue;
            }
            Some(Job::Send) | None => {}
        }
        if let Some(base) = counting.as_ref().filter(|base| base.level.counts())
            && let Some(ping) = counting::due(
                directory,
                base,
                unix_now(),
                format!("ping-{}", random_id(12)),
            )
        {
            let _ = outbox.put(&Report::Ping(ping));
        }
        if woken && retry_in.is_some() {
            continue;
        }
        match uploader.run(outbox) {
            Pass::Done => {
                retry_in = None;
                wait = COUNT_EVERY;
            }
            Pass::Retry => {
                let next = retry_in.map_or(FIRST_RETRY, |last| (last * 2).min(LONGEST_RETRY));
                retry_in = Some(next);
                wait = next;
            }
        }
    }
}

fn sweep(
    directory: &Path,
    logs: Option<&Path>,
    outbox: &Outbox,
    level: Level,
    install: Option<&str>,
    system: &System,
    this_build: &Product,
) {
    let Some(install) = install.filter(|_| level.crashes()) else {
        return;
    };
    let performance = level.performance();
    let mut crashed = BTreeSet::new();
    if let Some(logs) = logs {
        crashed = sweep_crashes(directory, logs, outbox, install, system, this_build);
    }
    context::prune(directory);
    let pending = directory.join("pending");
    let Ok(entries) = asterune_platform::fs::read_dir(&pending) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_AFTER);
        if !stale {
            continue;
        }
        if performance
            && let Ok(bytes) = asterune_platform::fs::read(&path)
            && let Ok(mut session) = serde_json::from_slice::<Session>(&bytes)
        {
            if crashed.contains(&session.origin.session) {
                session.end = End::Crashed;
            }
            session.origin.install = install.to_owned();
            let _ = outbox.put(&Report::Session(session));
        }
        let _ = asterune_platform::fs::remove_file(&path);
    }
}

fn same_build(this_build: &Product, crashed: &Product, written: Option<u64>) -> bool {
    let rebuilt_since = std::env::current_exe()
        .and_then(asterune_platform::fs::metadata)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(SystemTime::UNIX_EPOCH).ok())
        .zip(written)
        .is_none_or(|(built, written)| built.as_secs() > written);
    !crashed.commit.is_empty()
        && crashed.version == this_build.version
        && crashed.commit == this_build.commit
        && crashed.profile == this_build.profile
        && !rebuilt_since
}

fn sweep_crashes(
    directory: &Path,
    logs: &Path,
    outbox: &Outbox,
    install: &str,
    system: &System,
    this_build: &Product,
) -> BTreeSet<String> {
    let sent_path = directory.join("sent-crashes.json");
    let mut sent: BTreeSet<String> = asterune_platform::fs::read(&sent_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut crashed = BTreeSet::new();
    let Ok(entries) = asterune_platform::fs::read_dir(logs) else {
        return crashed;
    };
    let mut present = BTreeSet::new();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !crash::is_report(&name) {
            continue;
        }
        present.insert(name.clone());
        if sent.contains(&name) {
            continue;
        }
        sent.insert(name.clone());
        let metadata = entry.metadata().ok();
        let readable = metadata
            .as_ref()
            .is_some_and(|metadata| metadata.len() <= CRASH_REPORT_LIMIT);
        let written = metadata
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_secs());
        let Some(text) = readable
            .then(|| asterune_platform::fs::read_to_string(entry.path()).ok())
            .flatten()
        else {
            continue;
        };
        if let Some(mut parsed) = crash::parse(&name, &text, install, system) {
            if let Some(written) = written {
                parsed.crash.occurred_at = written;
            }
            parsed.read_native_stack(same_build(
                this_build,
                &parsed.crash.origin.product,
                written,
            ));
            if let Some(trail) = context::take(directory, &parsed.session) {
                parsed.crash.context = trail.context(parsed.crash.occurred_at * 1000);
                parsed.crash.origin.language = trail.language;
            }
            crashed.insert(parsed.session);
            let _ = outbox.put(&Report::Crash(parsed.crash));
        }
    }
    sent.retain(|name| present.contains(name));
    if let Ok(bytes) = serde_json::to_vec(&sent) {
        let _ = asterune_platform::fs::create_dir_all(directory);
        let _ = asterune_platform::fs::write(sent_path, bytes);
    }
    crashed
}

fn system() -> System {
    System {
        os: std::env::consts::OS.to_owned(),
        os_version: asterune_log::os_version(),
        arch: std::env::consts::ARCH.to_owned(),
        cpu: asterune_log::cpu_name(),
        cpu_threads: asterune_platform::thread::available_parallelism()
            .map(|count| count.get() as u32)
            .unwrap_or(1),
        memory_mb: asterune_log::total_memory_bytes().map(|bytes| bytes >> 20),
        gpu: None,
        display: None,
    }
}

fn random_id(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect()
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn product() -> Product {
        Product {
            name: "studio".into(),
            version: "0.4.0".into(),
            commit: "abc".into(),
            profile: "debug".into(),
            channel: None,
        }
    }

    #[test]
    fn crash_frames_require_matching_build() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(same_build(&product(), &product(), Some(now)));
        let other = Product {
            commit: "def".into(),
            ..product()
        };
        assert!(!same_build(&product(), &other, Some(now)));
        let unknown = Product {
            commit: String::new(),
            ..product()
        };
        assert!(!same_build(&unknown, &unknown, Some(now)));
        assert!(!same_build(&product(), &product(), Some(0)));
        assert!(!same_build(&product(), &product(), None));
    }

    fn queued(outbox: &Outbox) -> Vec<Report> {
        outbox
            .list()
            .iter()
            .map(|path| {
                serde_json::from_slice(&asterune_platform::fs::read(path).unwrap()).unwrap()
            })
            .collect()
    }

    #[test]
    fn telemetry_level_controls_collection_retention_and_upload() {
        let directory = asterune_testkit::scratch_path("telemetry-client");
        let logs = directory.join("logs");
        asterune_platform::fs::create_dir_all(&logs).unwrap();
        start(Config {
            surface: Surface::Editor,
            product: product(),
            directory: directory.join("state"),
            logs: Some(logs.clone()),
            level: Level::Off,
            endpoint: Some("http://127.0.0.1:1".into()),
        });
        frame(80.0, None, || vec![("script", 70.0)]);
        assert!(
            crash_marker().is_none(),
            "no marker while crash reports are off"
        );
        assert!(!directory.join("state/install").exists(), "no id while off");
        let outbox = Outbox::new(directory.join("state/outbox"));

        set_level(Level::Count);
        let deadline = Instant::now() + Duration::from_secs(10);
        while outbox.list().is_empty() && Instant::now() < deadline {
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        let pings = queued(&outbox);
        assert!(
            matches!(pings.as_slice(), [Report::Ping(ping)] if ping.version == "0.4.0"),
            "counting sends one ping: {pings:?}"
        );
        assert!(status().install.is_none(), "counting has no install id");
        assert!(crash_marker().is_none());

        set_level(Level::Performance);
        let marker = crash_marker().expect("a marker once allowed");
        assert!(marker.starts_with("telemetry ") && marker.ends_with(" editor debug"));
        let install = status().install.expect("an install id once allowed");
        frame(4.0, Some(3.0), Vec::new);
        frame(120.0, None, || {
            vec![("render", 90.0), ("script", 20.0), ("tiny", 0.1)]
        });
        milestone("firstFrame");
        set_language(Language::Rust);
        command("command:file.save");
        command("a name with spaces");
        timing("save", Duration::from_millis(1500));
        scene(3000, 900, 0);

        let session = marker.split_whitespace().nth(1).unwrap();
        let state = directory.join("state");
        asterune_platform::fs::create_dir_all(context::directory(&state)).unwrap();
        let mut trail = Trail {
            activity: Some("saving".into()),
            language: Some(Language::Astra),
            ..Trail::default()
        };
        trail.command("command:file.save", unix_ms() - 2_000);
        asterune_platform::fs::write(
            context::path(&state, &format!("old{session}")),
            serde_json::to_vec(&trail).unwrap(),
        )
        .unwrap();
        asterune_platform::fs::write(
            logs.join("crash-2026-12-05-101112.log"),
            format!("Asterune Studio 0.4.0\nengine 0.4.0 (abc)\ntelemetry old{session} editor release\n\npanic: boom\n"),
        )
        .unwrap();
        asterune_platform::fs::write(
            logs.join("crash-2026-12-04-101112.log"),
            "Asterune Studio 0.4.0\n\npanic: private\n",
        )
        .unwrap();
        set_level(Level::Performance);
        finish(End::Clean);
        let deadline = Instant::now() + Duration::from_secs(10);
        while outbox
            .list()
            .iter()
            .all(|path| !path.to_string_lossy().contains("-crash-"))
            && Instant::now() < deadline
        {
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        let reports = queued(&outbox);
        assert_eq!(
            reports
                .iter()
                .filter(|report| report.kind() == "ping")
                .count(),
            1,
            "one ping a week, however often the level changes"
        );
        let crash = reports
            .iter()
            .find_map(|report| match report {
                Report::Crash(crash) => Some(crash),
                _ => None,
            })
            .expect("the marked crash is queued");
        assert_eq!(crash.message, "boom");
        assert_eq!(crash.origin.install, install);
        assert_eq!(crash.context.activity.as_deref(), Some("saving"));
        assert_eq!(crash.context.recent[0].id, "command:file.save");
        assert!(crash.context.recent[0].ago >= 1.0);
        assert_eq!(crash.origin.language, Some(Language::Astra));
        assert!(
            !context::path(&state, &format!("old{session}")).exists(),
            "a trail goes with its crash once"
        );
        assert_eq!(
            crash.origin.product.profile, "release",
            "the profile is the crashed build's, not the sender's"
        );
        assert_eq!(
            reports
                .iter()
                .filter(|report| report.kind() == "crash")
                .count(),
            1,
            "the unmarked crash stays on the machine"
        );
        let session = reports
            .iter()
            .find_map(|report| match report {
                Report::Session(session) => Some(session),
                _ => None,
            })
            .expect("the session is queued at finish");
        assert_eq!(session.end, End::Clean);
        assert_eq!(
            session.frames.count, 2,
            "frames before consent are not kept"
        );
        assert_eq!(session.frames.hitches.over_100, 1);
        let hitch = &session.frames.hitches.worst[0];
        assert_eq!(
            hitch
                .stages
                .iter()
                .map(|stage| stage.name.as_str())
                .collect::<Vec<_>>(),
            ["render", "script"],
            "a hitch says where its time went, largest first, without crumbs"
        );
        assert_eq!(session.scene.instances, 4096);
        assert_eq!(session.timings["save"].count, 1);
        assert!(session.milestones.contains_key("firstFrame"));
        assert_eq!(session.origin.language, Some(Language::Rust));
        let own_trail = context::path(&state, marker.split_whitespace().nth(1).unwrap());
        assert!(!own_trail.exists(), "a clean end leaves no trail");
        set_language(Language::Astra);
        asterune_platform::thread::sleep(Duration::from_millis(300));
        assert!(!own_trail.exists(), "nor does anything after it");
        assert!(
            !state
                .join("pending")
                .join(format!("{}.json", session.origin.session))
                .exists(),
            "nor a checkpoint of the session"
        );

        reset_install();
        let renewed = status().install.expect("a new id at once");
        assert_ne!(renewed, install);
        assert!(
            queued(&outbox)
                .iter()
                .all(|report| report.origin().is_none()),
            "nothing waits under the old id"
        );
        assert_eq!(
            outbox::forgotten(&directory.join("state")),
            std::slice::from_ref(&install),
            "the server is to forget the old id (unreachable here, so it waits)"
        );

        set_level(Level::Count);
        assert!(
            status().install.is_none(),
            "below crash reports the install id goes"
        );
        assert!(!context::directory(&state).exists(), "and so do trails");
        assert_eq!(
            outbox::forgotten(&directory.join("state")),
            [install],
            "what the server has stays there: only Reset asks it to forget"
        );
        set_level(Level::Off);
        assert!(
            outbox.list().is_empty(),
            "turning it off empties the outbox"
        );
        assert!(
            !directory.join("state/count.json").exists(),
            "and forgets when it first counted"
        );
        reset_install();
        asterune_platform::thread::sleep(Duration::from_millis(300));
        assert!(
            outbox.list().is_empty() && !directory.join("state/count.json").exists(),
            "no ping once off"
        );

        let window = |surface| Config {
            surface,
            product: product(),
            directory: directory.join("state"),
            logs: None,
            level: Level::Crashes,
            endpoint: Some("http://127.0.0.1:1".into()),
        };
        start(window(Surface::Home));
        let next = crash_marker().expect("reported from the new session");
        assert!(next.ends_with(" home debug"));
        assert_ne!(
            next.split_whitespace().nth(1),
            marker.split_whitespace().nth(1)
        );
        start(window(Surface::Playtest));
        assert_eq!(crash_marker(), Some(next), "one session at a time");
        set_level(Level::Off);
        asterune_platform::thread::sleep(Duration::from_millis(300));
        asterune_platform::fs::remove_dir_all(&directory).unwrap();
    }
}
