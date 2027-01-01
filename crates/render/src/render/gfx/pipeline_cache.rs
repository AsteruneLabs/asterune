#![cfg_attr(target_family = "wasm", allow(dead_code))]

use asterune_platform::time::Duration;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

thread_local! {
    static CURRENT: RefCell<Option<wgpu::PipelineCache>> = const { RefCell::new(None) };
    static GIVES_WAY: Cell<Option<Niceness>> = const { Cell::new(None) };
    static WHILE_WAITING: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

const TURN: Duration = Duration::from_millis(4);

pub fn while_waiting<T>(turn: impl Fn() + 'static, build: impl FnOnce() -> T) -> T {
    struct Restore(Option<Rc<dyn Fn()>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            WHILE_WAITING.set(self.0.take());
        }
    }
    let _restore = Restore(WHILE_WAITING.replace(Some(Rc::new(turn))));
    build()
}

pub(crate) fn current() -> Option<wgpu::PipelineCache> {
    CURRENT.with(|current| current.borrow().clone())
}

pub(crate) fn scoped(cache: Option<&wgpu::PipelineCache>) -> Scope {
    Scope(CURRENT.with(|current| current.replace(cache.cloned())))
}

pub(crate) struct Scope(Option<wgpu::PipelineCache>);

impl Drop for Scope {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT.with(|current| *current.borrow_mut() = previous);
    }
}

#[derive(Clone, Copy)]
struct Niceness {
    #[cfg(target_os = "linux")]
    value: libc::c_int,
}

impl Niceness {
    fn below_this_thread() -> Self {
        Self {
            // SAFETY: takes numbers only; 0 is the calling thread.
            #[cfg(target_os = "linux")]
            value: (unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) } + 5).min(19),
        }
    }

    fn apply(self) {
        #[cfg(target_os = "linux")]
        // SAFETY: takes numbers only; Linux keeps a niceness for each thread.
        unsafe {
            libc::setpriority(libc::PRIO_PROCESS, 0, self.value);
        }
        #[cfg(windows)]
        // SAFETY: the pseudo handle of the calling thread is always valid.
        unsafe {
            use windows_sys::Win32::System::Threading;
            Threading::SetThreadPriority(
                Threading::GetCurrentThread(),
                Threading::THREAD_PRIORITY_BELOW_NORMAL,
            );
        }
    }
}

pub fn lower_priority() {
    Niceness::below_this_thread().apply();
}

pub(crate) fn give_way() {
    GIVES_WAY.set(Some(Niceness::below_this_thread()));
}

#[cfg_attr(not(feature = "render-reflections"), allow(dead_code))]
pub(crate) fn gives_way() -> bool {
    GIVES_WAY.get().is_some()
}

pub(crate) fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope asterune_platform::thread::Scope<'scope, '_>,
    build: impl FnOnce() -> T + Send + 'scope,
) -> asterune_platform::thread::ScopedJoinHandle<'scope, T> {
    let cache = current();
    let shaders = crate::render::builtin_shaders::current();
    let gives_way = GIVES_WAY.get();
    let run = move || {
        if let Some(niceness) = gives_way {
            GIVES_WAY.set(gives_way);
            niceness.apply();
        }
        let _cached = scoped(cache.as_ref());
        crate::render::builtin_shaders::install_current(shaders);
        build()
    };
    #[cfg(not(target_os = "android"))]
    {
        asterune_platform::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, run)
            .expect("failed to spawn pipeline builder thread")
    }
    #[cfg(target_os = "android")]
    {
        scope.spawn(run)
    }
}

pub(crate) fn join<T>(handle: asterune_platform::thread::ScopedJoinHandle<'_, T>) -> T {
    if let Some(turn) = WHILE_WAITING.with_borrow(Clone::clone) {
        while !handle.is_finished() {
            turn();
            asterune_platform::thread::sleep(TURN);
        }
    }
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

pub(crate) struct Pool<'scope> {
    queue: std::sync::Arc<(std::sync::Mutex<PoolState<'scope>>, std::sync::Condvar)>,
}

struct PoolState<'scope> {
    jobs: std::collections::VecDeque<Box<dyn FnOnce() + Send + 'scope>>,
    closed: bool,
    failed: bool,
    panic: Option<Box<dyn std::any::Any + Send>>,
}

pub(crate) struct Slot<T> {
    rx: std::sync::mpsc::Receiver<T>,
}

impl<'scope> Pool<'scope> {
    pub(crate) fn new<'env>(
        scope: &'scope asterune_platform::thread::Scope<'scope, 'env>,
        threads: usize,
    ) -> Self {
        let queue = std::sync::Arc::new((
            std::sync::Mutex::new(PoolState {
                jobs: std::collections::VecDeque::new(),
                closed: false,
                failed: false,
                panic: None,
            }),
            std::sync::Condvar::new(),
        ));
        let threads = if asterune_platform::HAS_THREADS {
            threads.max(1)
        } else {
            0
        };
        for _ in 0..threads {
            let queue = std::sync::Arc::clone(&queue);
            spawn(scope, move || {
                loop {
                    let job = {
                        let (lock, cv) = &*queue;
                        let mut state = lock.lock().unwrap();
                        loop {
                            if let Some(job) = state.jobs.pop_front() {
                                break Some(job);
                            }
                            if state.closed {
                                break None;
                            }
                            state = cv.wait(state).unwrap();
                        }
                    };
                    match job {
                        Some(job) => job(),
                        None => break,
                    }
                }
            });
        }
        Self { queue }
    }

    pub(crate) fn submit<T: Send + 'scope>(
        &self,
        build: impl FnOnce() -> T + Send + 'scope,
    ) -> Slot<T> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let queue = std::sync::Arc::clone(&self.queue);
        let job = move || match std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)) {
            Ok(built) => {
                let _ = tx.send(built);
            }
            Err(panic) => {
                let mut state = queue.0.lock().unwrap();
                state.failed = true;
                state.panic.get_or_insert(panic);
                state.jobs.clear();
            }
        };
        if !asterune_platform::HAS_THREADS {
            job();
            return Slot { rx };
        }
        let (lock, cv) = &*self.queue;
        let mut state = lock.lock().unwrap();
        if !state.failed {
            state.jobs.push_back(Box::new(job));
            cv.notify_one();
        }
        Slot { rx }
    }

    pub(crate) fn join<T>(&self, slot: Slot<T>) -> T {
        let turn = WHILE_WAITING.with_borrow(Clone::clone);
        let built = if let Some(turn) = turn {
            loop {
                match slot.rx.try_recv() {
                    Ok(built) => break Some(built),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        turn();
                        asterune_platform::thread::sleep(TURN);
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break None,
                }
            }
        } else {
            slot.rx.recv().ok()
        };
        built.unwrap_or_else(|| {
            let panic = self.queue.0.lock().unwrap().panic.take();
            match panic {
                Some(panic) => std::panic::resume_unwind(panic),
                None => panic!("pipeline builder worker exited unexpectedly"),
            }
        })
    }
}

impl Drop for Pool<'_> {
    fn drop(&mut self) {
        let (lock, cv) = &*self.queue;
        lock.lock().unwrap().closed = true;
        cv.notify_all();
    }
}

pub(crate) fn builder_threads() -> usize {
    if std::env::var_os("NEXTEST_TEST_GROUP").is_some() || cfg!(target_os = "macos") {
        4
    } else {
        asterune_platform::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4)
            .min(16)
    }
}

pub(crate) fn build_each<I: Send, T: Send, const N: usize>(
    items: [I; N],
    build: impl Fn(I) -> T + Sync,
) -> [T; N] {
    let build = &build;
    asterune_platform::thread::scope(|scope| {
        items
            .map(|item| spawn(scope, move || build(item)))
            .map(join)
    })
}

pub(crate) fn compute_pipelines<const N: usize>(
    builds: [&(dyn Fn() -> wgpu::ComputePipeline + Sync); N],
) -> [wgpu::ComputePipeline; N] {
    build_each(builds, |build| build())
}

pub(crate) fn shader_modules<const N: usize>(
    device: &wgpu::Device,
    sources: [(&str, std::borrow::Cow<'static, str>); N],
) -> [wgpu::ShaderModule; N] {
    build_each(sources, |(label, source)| {
        crate::render::builtin_shaders::module(device, label, source)
    })
}

pub(crate) fn build_limited<I: Sync, T: Send>(
    items: &[I],
    threads: usize,
    build: impl Fn(&I) -> T + Sync,
) -> Vec<T> {
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(build).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (next, build) = (&next, &build);
    let mut built: Vec<Option<T>> = std::iter::repeat_with(|| None).take(items.len()).collect();
    asterune_platform::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                spawn(scope, move || {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(index) else { break };
                        done.push((index, build(item)));
                    }
                    done
                })
            })
            .collect();
        for (index, value) in workers.into_iter().flat_map(join) {
            built[index] = Some(value);
        }
    });
    built
        .into_iter()
        .map(|value| value.expect("every item built"))
        .collect()
}

pub(crate) struct PipelineCacheFile {
    pub(crate) cache: wgpu::PipelineCache,
    #[cfg_attr(not(feature = "render-reflections"), allow(dead_code))]
    pub(crate) empty: bool,
    store: Store,
    saved: std::sync::Mutex<Option<usize>>,
}

impl PipelineCacheFile {
    pub(crate) fn open(device: &wgpu::Device, adapter: &wgpu::AdapterInfo) -> Option<Self> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE)
            || asterune_env::PIPELINE_CACHE.toggle() == Some(false)
        {
            return None;
        }
        let directory = if cfg!(any(test, feature = "test-support")) {
            asterune_fs::cache::dir("pipeline-cache-test")
        } else {
            asterune_player_meta::directory_for(
                &asterune_player_meta::ApplicationMetadata::asterune_client(),
            )?
            .join("pipeline-cache")
        };
        let store = Store {
            directory,
            adapter: wgpu::util::pipeline_cache_key(adapter)?,
            build: asterune_fs::cache::executable_key().unwrap_or_default(),
            most: MOST_BYTES,
        };
        remove_stale_temporaries(&store.directory);
        let data = store.load();
        // SAFETY: the only data ever read here is what `save` wrote from
        // `get_data`, under a name `pipeline_cache_key` derives from this
        // adapter; wgpu checks its own header (driver, version) and, with
        // `fallback`, starts empty when the data does not fit.
        let cache = unsafe {
            device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: Some("pipeline_cache"),
                data: data.as_ref().map(|(_, data)| data.as_slice()),
                fallback: true,
            })
        };
        let (path, size) = data.map_or((store.path(), 0), |(path, data)| (path, data.len()));
        tracing::info!(
            "Pipeline cache: {} ({:.1} MiB)",
            path.display(),
            size as f64 / (1 << 20) as f64
        );
        let own = path == store.path();
        Some(Self {
            cache,
            empty: size == 0,
            store,
            saved: std::sync::Mutex::new(Some(if own { size } else { 0 })),
        })
    }

    pub(crate) fn save(&self) {
        let started = asterune_platform::time::Instant::now();
        let Ok(mut saved) = self.saved.lock() else {
            return;
        };
        let Some(before) = *saved else {
            return;
        };
        let Some(data) = self.cache.get_data() else {
            return;
        };
        if data.len() == before {
            return;
        }
        if cfg!(any(test, feature = "test-support"))
            && asterune_platform::fs::metadata(self.store.path())
                .is_ok_and(|meta| meta.len() >= data.len() as u64)
        {
            *saved = Some(data.len());
            return;
        }
        match self.store.save(&data) {
            Ok(true) => {
                *saved = Some(data.len());
                tracing::debug!(
                    "Pipeline cache saved: {:.1} MiB in {:.0} ms",
                    data.len() as f64 / (1 << 20) as f64,
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            Ok(false) => {
                *saved = None;
                tracing::info!(
                    "Pipeline cache grew to {:.0} MiB; the next start begins it again",
                    data.len() as f64 / (1 << 20) as f64
                );
            }
            Err(error) => tracing::warn!("Pipeline cache not saved: {error}"),
        }
    }
}

const MOST_BYTES: usize = 128 << 20;

const KEPT: usize = 3;

struct Store {
    directory: PathBuf,
    adapter: String,
    build: u64,
    most: usize,
}

impl Store {
    fn path(&self) -> PathBuf {
        self.directory
            .join(format!("{}-{:016x}", self.adapter, self.build))
    }

    fn load(&self) -> Option<(PathBuf, Vec<u8>)> {
        let read = |path: PathBuf| Some((path.clone(), asterune_platform::fs::read(path).ok()?));
        read(self.path()).or_else(|| {
            let room = (self.most / 2) as u64;
            self.files()
                .into_iter()
                .find(|path| {
                    asterune_platform::fs::metadata(path).is_ok_and(|meta| meta.len() <= room)
                })
                .and_then(read)
        })
    }

    fn save(&self, data: &[u8]) -> std::io::Result<bool> {
        let path = self.path();
        if data.len() > self.most {
            return match asterune_platform::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(false),
            };
        }
        asterune_platform::fs::create_dir_all(&self.directory)?;
        asterune_fs::atomic::Options::default()
            .sync(false)
            .write(&path, data)?;
        for old in self.files().into_iter().skip(KEPT) {
            let _ = asterune_platform::fs::remove_file(old);
        }
        Ok(true)
    }

    fn files(&self) -> Vec<PathBuf> {
        let Ok(entries) = asterune_platform::fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        let mut files: Vec<_> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_prefix(self.adapter.as_str()))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            })
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        files.into_iter().map(|(_, path)| path).collect()
    }
}

fn remove_stale_temporaries(directory: &std::path::Path) {
    let Ok(entries) = asterune_platform::fs::read_dir(directory) else {
        return;
    };
    let old = asterune_platform::time::Duration::from_secs(60 * 60);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with('.') && name.ends_with(".tmp")) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > old);
        if stale {
            let _ = asterune_platform::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn nested_pipeline_workers_share_priority() {
        // SAFETY: takes numbers only.
        let nice = || unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        let depths = move || {
            build_each([()], |()| {
                let [inner] = build_each([()], |()| nice());
                [nice(), inner]
            })
        };
        let own = nice();
        assert_eq!(depths(), [[own; 2]]);
        let (given, after) = asterune_platform::thread::spawn(move || {
            give_way();
            (depths(), nice())
        })
        .join()
        .unwrap();
        assert_eq!(given, [[(own + 5).min(19); 2]]);
        assert_eq!(after, own, "the thread they are built for keeps its place");
    }

    fn store(directory: &std::path::Path, build: u64) -> Store {
        Store {
            directory: directory.to_owned(),
            adapter: "gpu_1_20".to_owned(),
            build,
            most: 100,
        }
    }

    fn cache_file(directory: &std::path::Path, name: &str, size: usize, age: u64) {
        let path = directory.join(name);
        asterune_platform::fs::write(&path, vec![age as u8; size]).unwrap();
        asterune_platform::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(
                asterune_platform::time::SystemTime::now()
                    - asterune_platform::time::Duration::from_secs(age),
            )
            .unwrap();
    }

    fn loaded(store: &Store) -> Option<Vec<u8>> {
        store.load().map(|(_, data)| data)
    }

    #[test]
    fn upgraded_cache_survives_restart() {
        let directory = asterune_testkit::scratch("pipeline-cache-grown");
        cache_file(&directory, "gpu_1_20", 95, 60);
        let studio = store(&directory, 7);
        assert_eq!(loaded(&studio), None);
        assert!(studio.save(&[1; 60]).unwrap());
        assert_eq!(loaded(&store(&directory, 7)), Some(vec![1; 60]));
    }

    #[test]
    fn new_build_starts_from_newest_cache_with_room() {
        let directory = asterune_testkit::scratch("pipeline-cache-seed");
        cache_file(&directory, "gpu_1_20", 10, 40);
        cache_file(&directory, "gpu_1_20-000000000000000a", 50, 30);
        cache_file(&directory, "gpu_1_20-000000000000000b", 51, 20);
        cache_file(&directory, "gpu_1_201-000000000000000c", 10, 10);
        assert_eq!(loaded(&store(&directory, 7)), Some(vec![30; 50]));
    }

    #[test]
    fn oversized_cache_is_removed_not_saved() {
        let directory = asterune_testkit::scratch("pipeline-cache-oversized");
        let store = store(&directory, 7);
        assert!(store.save(&[1; 100]).unwrap());
        assert!(!store.save(&[1; 101]).unwrap());
        assert_eq!(loaded(&store), None);
        assert!(!store.save(&[1; 101]).unwrap(), "nothing there to remove");
    }

    #[test]
    fn save_preserves_newest_builds_per_adapter() {
        let directory = asterune_testkit::scratch("pipeline-cache-prune");
        cache_file(&directory, "gpu_1_20", 1, 40);
        cache_file(&directory, "gpu_1_20-000000000000000a", 1, 30);
        cache_file(&directory, "gpu_1_20-000000000000000b", 1, 20);
        cache_file(&directory, "gpu_1_201-000000000000000c", 1, 50);
        store(&directory, 7).save(&[1; 1]).unwrap();
        let mut left: Vec<_> = asterune_platform::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "gpu_1_20-0000000000000007",
                "gpu_1_20-000000000000000a",
                "gpu_1_20-000000000000000b",
                "gpu_1_201-000000000000000c",
            ]
        );
    }

    #[test]
    fn build_limited_keeps_item_order() {
        let items: Vec<u32> = (0..9).collect();
        for threads in [1, 3, 16] {
            let built = build_limited(&items, threads, |item| item * 10);
            assert_eq!(built, (0..9).map(|item| item * 10).collect::<Vec<_>>());
        }
    }

    #[test]
    fn waiting_thread_helps_build_pipelines() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static TURNS: AtomicU32 = AtomicU32::new(0);
        let turn = || {
            TURNS.fetch_add(1, Ordering::SeqCst);
        };
        let build = |item: u32| {
            let wanted = TURNS.load(Ordering::SeqCst) + 3;
            let deadline = asterune_platform::time::Instant::now() + Duration::from_secs(10);
            while TURNS.load(Ordering::SeqCst) < wanted {
                assert!(
                    asterune_platform::time::Instant::now() < deadline,
                    "no turn was taken"
                );
                asterune_platform::thread::sleep(Duration::from_millis(1));
            }
            item * 10
        };
        assert_eq!(while_waiting(turn, || build_each([1, 2], build)), [10, 20]);

        let taken = TURNS.load(Ordering::SeqCst);
        build_each([()], |()| asterune_platform::thread::sleep(TURN * 3));
        assert_eq!(TURNS.load(Ordering::SeqCst), taken, "only inside the call");
    }

    #[test]
    fn pool_jobs_run_off_joining_thread() {
        let joining = asterune_platform::thread::current().id();
        asterune_platform::thread::scope(|scope| {
            let pool = Pool::new(scope, 1);
            let slots = [(); 4].map(|()| {
                pool.submit(|| {
                    asterune_platform::thread::sleep(TURN);
                    asterune_platform::thread::current().id()
                })
            });
            for slot in slots {
                assert_ne!(pool.join(slot), joining);
            }
        });
    }

    #[test]
    fn pool_failure_drops_queued_jobs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ran = AtomicUsize::new(0);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            asterune_platform::thread::scope(|scope| {
                let pool = Pool::new(scope, 1);
                let (start, started) = std::sync::mpsc::channel::<()>();
                let failing = pool.submit(move || {
                    started.recv().unwrap();
                    panic!("shader rejected");
                });
                let queued = pool.submit(|| ran.fetch_add(1, Ordering::SeqCst));
                start.send(()).unwrap();
                pool.join(queued);
                pool.join(failing);
            });
        }));
        let panic = caught.expect_err("the failure reaches the caller");
        assert_eq!(panic.downcast_ref(), Some(&"shader rejected"));
        assert_eq!(ran.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn build_limited_runs_at_most_threads_at_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        build_limited(&[(); 12], 3, |_| {
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(5));
            running.fetch_sub(1, Ordering::SeqCst);
        });
        let most = most.load(Ordering::SeqCst);
        assert!((2..=3).contains(&most), "{most} at once");
    }
}
