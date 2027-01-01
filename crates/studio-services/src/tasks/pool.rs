#[cfg(not(target_family = "wasm"))]
use std::sync::OnceLock;

use super::Mode;

#[cfg(not(target_family = "wasm"))]
const KEEP_FREE: usize = 2;

static WORKERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn configure(workers: usize) {
    WORKERS.store(workers, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(target_family = "wasm"))]
pub fn workers() -> usize {
    let cores = asterune_platform::thread::available_parallelism().map_or(2, |count| count.get());
    match WORKERS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => cores.saturating_sub(KEEP_FREE).max(1),
        asked => asked.clamp(1, cores),
    }
}

#[cfg(not(target_family = "wasm"))]
fn pool() -> Result<&'static rayon::ThreadPool, String> {
    static POOL: OnceLock<Result<rayon::ThreadPool, String>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers())
            .thread_name(|index| format!("studio-task-{index}"))
            .start_handler(|_| lower_priority())
            .build()
            .map_err(|error| error.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}

pub(super) fn run(
    mode: Mode,
    name: &str,
    job: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    #[cfg(any(test, feature = "test-support"))]
    let job = {
        use asterune_core_types::assets;
        let root = assets::thread_project_root();
        move || {
            assets::set_thread_project_root(root);
            job();
            assets::set_thread_project_root(None);
        }
    };
    match mode {
        Mode::Compute => {
            #[cfg(target_family = "wasm")]
            asterune_platform::pool::shared().spawn(job);
            #[cfg(not(target_family = "wasm"))]
            pool()?.spawn(job);
            Ok(())
        }
        Mode::Blocking => {
            asterune_platform::thread::start(format!("studio-task-{name}"), move || {
                lower_priority();
                job();
            })
            .map_err(|error| error.to_string())
        }
    }
}

fn lower_priority() {
    #[cfg(target_os = "linux")]
    // SAFETY: setpriority on this thread's own id; a refusal is ignored.
    unsafe {
        let thread = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, thread, 10);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: sets this thread's own quality of service; a refusal is ignored.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(target_os = "windows")]
    // SAFETY: lowers the calling thread's own priority; a refusal is ignored.
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
