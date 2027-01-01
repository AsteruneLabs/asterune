use std::sync::OnceLock;

static WORKERS: OnceLock<rayon::ThreadPool> = OnceLock::new();

pub fn start_physics_workers(name: &'static str) {
    if asterune_platform::HAS_THREADS {
        workers(name);
    }
}

fn workers(name: &'static str) -> &'static rayon::ThreadPool {
    WORKERS.get_or_init(|| {
        let threads = asterune_env::PHYSICS_THREADS
            .parse::<usize>()
            .filter(|threads| *threads > 0)
            .unwrap_or_else(|| {
                asterune_platform::thread::available_parallelism()
                    .map_or(1, usize::from)
                    .min(4)
            });
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(move |index| format!("{name}-{index}"))
            .build()
            .expect("start the physics workers")
    })
}

pub(super) fn run<R: Send>(step: impl FnOnce() -> R + Send) -> R {
    if asterune_platform::HAS_THREADS {
        workers("asterune-physics").install(step)
    } else {
        step()
    }
}
