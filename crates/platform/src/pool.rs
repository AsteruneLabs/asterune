use std::sync::OnceLock;
use std::time::Duration;

use web_time::Instant;

pub fn shared() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .use_current_thread()
            .build()
            .expect("the page's pool is made before rayon's own")
    })
}

pub fn catch_up(budget: Duration) {
    let started = Instant::now();
    while started.elapsed() < budget && shared().yield_now() == Some(rayon::Yield::Executed) {}
}
