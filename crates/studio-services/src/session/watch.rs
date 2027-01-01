#[allow(unused_imports)]
use asterune_platform::time::SystemTime as _;
use asterune_platform::time::{Duration, SystemTime};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};

const SETTLE: Duration = Duration::from_millis(100);
const OWN_LIMIT: usize = 4096;

type Stamp = (u64, Option<SystemTime>);

static OWN: Mutex<BTreeMap<PathBuf, Stamp>> = Mutex::new(BTreeMap::new());

static OWN_WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn own_writes() -> u64 {
    OWN_WRITES.load(std::sync::atomic::Ordering::Relaxed)
}

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = asterune_platform::fs::metadata(path).ok()?;
    Some((metadata.len(), metadata.modified().ok()))
}

pub fn note_own_write(path: &Path) {
    OWN_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some(stamp) = stamp(path) else {
        return;
    };
    let mut own = OWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if own.len() >= OWN_LIMIT {
        own.clear();
    }
    own.insert(path.to_path_buf(), stamp);
}

pub fn note_own_removal(path: &Path) {
    OWN_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut own = OWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if own.len() >= OWN_LIMIT {
        own.clear();
    }
    own.insert(path.to_path_buf(), REMOVED);
}

const REMOVED: Stamp = (u64::MAX, None);

fn is_own(path: &Path, now: &Stamp) -> bool {
    OWN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(path)
        .is_some_and(|written| written == now)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) files: Vec<PathBuf>,
}

pub struct DiskWatch {
    generation: u64,
    to_thread: Sender<Message>,
    from_thread: Receiver<(u64, Vec<PathBuf>)>,
}

enum Message {
    Watch(u64, Target),
    Changed(Vec<PathBuf>),
}

fn watched(target: &Target, path: &Path) -> bool {
    if target.files.iter().any(|file| file == path) {
        return true;
    }
    target.roots.iter().any(|root| {
        path.strip_prefix(root).is_ok_and(|rest| {
            !rest
                .components()
                .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
        })
    })
}

fn is_own_now(path: &Path) -> bool {
    match stamp(path) {
        Some(now) => is_own(path, &now),
        None => is_own(path, &REMOVED),
    }
}

#[cfg(not(target_family = "wasm"))]
fn start_watcher(
    target: &Target,
    changed: impl Fn(Vec<PathBuf>) + Clone + Send + 'static,
) -> Option<Box<dyn Send>> {
    fn watch_all(watcher: &mut dyn notify::Watcher, target: &Target) -> notify::Result<()> {
        for root in &target.roots {
            watcher.watch(root, notify::RecursiveMode::Recursive)?;
        }
        for file in &target.files {
            if let Some(parent) = file.parent() {
                watcher.watch(parent, notify::RecursiveMode::NonRecursive)?;
            }
        }
        Ok(())
    }
    let handler = move |result: notify::Result<notify::Event>| {
        if let Ok(event) = result
            && !matches!(event.kind, notify::EventKind::Access(_))
        {
            changed(event.paths);
        }
    };
    let native = notify::recommended_watcher(handler.clone()).and_then(|mut watcher| {
        watch_all(&mut watcher, target)?;
        Ok(watcher)
    });
    match native {
        Ok(watcher) => Some(Box::new(watcher)),
        Err(error) => {
            tracing::warn!(
                "File notifications unavailable ({error}). Checking for changes every two seconds"
            );
            Some(Box::new(Scan::start(
                target.clone(),
                Duration::from_secs(2),
                move |paths| {
                    handler(Ok(notify::Event {
                        kind: notify::EventKind::Any,
                        paths,
                        attrs: Default::default(),
                    }))
                },
            )))
        }
    }
}

#[cfg(target_family = "wasm")]
fn start_watcher(_: &Target, _: impl Fn(Vec<PathBuf>)) -> Option<Box<dyn Send>> {
    None
}

#[cfg(not(target_family = "wasm"))]
struct Scan {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(not(target_family = "wasm"))]
impl Scan {
    fn start(
        target: Target,
        interval: Duration,
        changed: impl Fn(Vec<PathBuf>) + Send + 'static,
    ) -> Self {
        use std::sync::atomic::Ordering;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        let _ = asterune_platform::thread::Builder::new()
            .name("studio-disk-scan".into())
            .spawn(move || {
                let mut before = Self::stamps(&target);
                while !stopped.load(Ordering::Relaxed) {
                    asterune_platform::thread::sleep(interval);
                    let now = Self::stamps(&target);
                    let mut paths: Vec<PathBuf> = now
                        .iter()
                        .filter(|(path, stamp)| before.get(*path) != Some(*stamp))
                        .map(|(path, _)| path.clone())
                        .collect();
                    paths.extend(
                        before
                            .keys()
                            .filter(|path| !now.contains_key(*path))
                            .cloned(),
                    );
                    if !paths.is_empty() {
                        changed(paths);
                    }
                    before = now;
                }
            });
        Self { stop }
    }

    fn stamps(target: &Target) -> BTreeMap<PathBuf, Stamp> {
        fn walk(dir: &Path, into: &mut BTreeMap<PathBuf, Stamp>) {
            for entry in asterune_platform::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => walk(&path, into),
                    Ok(_) => {
                        if let Some(stamp) = stamp(&path) {
                            into.insert(path, stamp);
                        }
                    }
                    Err(_) => {}
                }
            }
        }
        let mut stamps = BTreeMap::new();
        for root in &target.roots {
            walk(root, &mut stamps);
        }
        for file in &target.files {
            if let Some(stamp) = stamp(file) {
                stamps.insert(file.clone(), stamp);
            }
        }
        stamps
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for Scan {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl DiskWatch {
    pub fn start() -> Self {
        let (to_thread, orders) = std::sync::mpsc::channel::<Message>();
        let (report, from_thread) = std::sync::mpsc::channel();
        let events = to_thread.clone();
        let _ = asterune_platform::thread::Builder::new()
            .name("studio-disk-watch".into())
            .spawn(move || {
                let mut current: Option<(u64, Target)> = None;
                let mut watcher: Option<Box<dyn Send>> = None;
                let mut pending: BTreeMap<PathBuf, ()> = BTreeMap::new();
                let mut deadline: Option<asterune_platform::time::Instant> = None;
                loop {
                    let wait = deadline.map_or(Duration::from_secs(3600), |deadline| {
                        deadline.saturating_duration_since(asterune_platform::time::Instant::now())
                    });
                    match orders.recv_timeout(wait) {
                        Ok(Message::Watch(generation, target)) => {
                            pending.clear();
                            deadline = None;
                            drop(watcher.take());
                            let sender = events.clone();
                            watcher = start_watcher(&target, move |paths| {
                                let _ = sender.send(Message::Changed(paths));
                            });
                            current = Some((generation, target));
                        }
                        Ok(Message::Changed(paths)) => {
                            let Some((_, target)) = &current else {
                                continue;
                            };
                            for path in paths {
                                if watched(target, &path) {
                                    pending.insert(path, ());
                                }
                            }
                            if !pending.is_empty() {
                                deadline = Some(asterune_platform::time::Instant::now() + SETTLE);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            deadline = None;
                            let Some((generation, _)) = &current else {
                                continue;
                            };
                            let changed: Vec<PathBuf> = std::mem::take(&mut pending)
                                .into_keys()
                                .filter(|path| {
                                    !asterune_platform::fs::is_dir(path) && !is_own_now(path)
                                })
                                .collect();
                            if !changed.is_empty() && report.send((*generation, changed)).is_err() {
                                return;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
        Self {
            generation: 0,
            to_thread,
            from_thread,
        }
    }

    pub fn rebaseline(&mut self, target: Target) {
        self.generation += 1;
        let _ = self.to_thread.send(Message::Watch(self.generation, target));
    }

    pub fn poll(&self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        while let Ok((generation, paths)) = self.from_thread.try_recv() {
            if generation == self.generation {
                changed.extend(paths);
            }
        }
        changed.sort();
        changed.dedup();
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(watch: &DiskWatch, wanted: impl Fn(&[PathBuf]) -> bool) -> Vec<PathBuf> {
        let started = asterune_platform::time::Instant::now();
        let mut seen = Vec::new();
        while started.elapsed() < Duration::from_secs(10) {
            seen.extend(watch.poll());
            if wanted(&seen) {
                return seen;
            }
            asterune_platform::thread::sleep(Duration::from_millis(20));
        }
        seen
    }

    #[test]
    fn scan_detects_same_second_rewrite_and_removal() {
        let root = asterune_testkit::scratch("watch-scan");
        let file = root.join("Part.json");
        asterune_platform::fs::write(&file, b"one").unwrap();
        let (sender, seen) = std::sync::mpsc::channel();
        let _scan = Scan::start(
            Target {
                roots: vec![root.clone()],
                files: Vec::new(),
            },
            Duration::from_millis(20),
            move |paths| {
                let _ = sender.send(paths);
            },
        );
        asterune_platform::thread::sleep(Duration::from_millis(60));
        asterune_platform::fs::write(&file, b"two").unwrap();
        let next = || seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(next(), vec![file.clone()]);
        asterune_platform::fs::remove_file(&file).unwrap();
        assert_eq!(next(), vec![file.clone()]);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn watcher_deduplicates_changes_and_ignores_local_writes() {
        let root = asterune_testkit::scratch("watch-events");
        asterune_platform::fs::create_dir_all(root.join("scenes/main")).unwrap();
        asterune_platform::fs::create_dir_all(root.join("scenes/main/.hidden")).unwrap();
        let part = root.join("scenes/main/Part.json");
        asterune_platform::fs::write(&part, b"one").unwrap();
        let manifest = root.join("asterune.json");
        asterune_platform::fs::write(&manifest, b"{}").unwrap();
        let mut watch = DiskWatch::start();
        watch.rebaseline(Target {
            roots: vec![root.join("scenes/main")],
            files: vec![manifest.clone()],
        });
        asterune_platform::thread::sleep(Duration::from_millis(200));
        crate::atomic_file::write(&part, b"written by Studio").unwrap();
        asterune_platform::fs::write(root.join("scenes/main/.hidden/x"), b"ignored").unwrap();
        asterune_platform::thread::sleep(SETTLE * 3);
        assert!(
            watch.poll().is_empty(),
            "a save and a hidden file are not changes"
        );

        asterune_platform::fs::write(&part, b"two!").unwrap();
        asterune_platform::fs::write(&manifest, b"{ }").unwrap();
        let seen = wait_for(&watch, |seen| {
            seen.contains(&part) && seen.contains(&manifest)
        });
        assert!(seen.contains(&part) && seen.contains(&manifest), "{seen:?}");
        asterune_platform::fs::remove_file(&part).unwrap();
        let seen = wait_for(&watch, |seen| seen.contains(&part));
        assert_eq!(seen, vec![part.clone()]);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
