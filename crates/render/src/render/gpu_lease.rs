use asterune_platform::thread::ThreadId;
use std::sync::{Condvar, Mutex, PoisonError};

struct Holder {
    thread: Option<ThreadId>,
    depth: usize,
}

static HOLDER: Mutex<Holder> = Mutex::new(Holder {
    thread: None,
    depth: 0,
});
static RELEASED: Condvar = Condvar::new();

pub(crate) const fn enforced() -> bool {
    cfg!(any(test, feature = "test-support"))
}

#[must_use = "a lease dropped at once serializes nothing"]
pub struct GpuLease(());

impl GpuLease {
    pub fn acquire() -> Self {
        let me = asterune_platform::thread::current().id();
        let mut holder = HOLDER.lock().unwrap_or_else(PoisonError::into_inner);
        while holder.thread.is_some_and(|thread| thread != me) {
            holder = RELEASED
                .wait(holder)
                .unwrap_or_else(PoisonError::into_inner);
        }
        holder.thread = Some(me);
        holder.depth += 1;
        Self(())
    }

    pub fn acquire_if_enforced() -> Option<Self> {
        enforced().then(|| {
            if let Ok(group) = std::env::var("NEXTEST_TEST_GROUP") {
                assert_eq!(
                    group, "gpu",
                    "renderer test is missing from .config/nextest.toml's GPU group."
                );
            }
            Self::acquire()
        })
    }
}

impl Drop for GpuLease {
    fn drop(&mut self) {
        let mut holder = HOLDER.lock().unwrap_or_else(PoisonError::into_inner);
        holder.depth -= 1;
        if holder.depth == 0 {
            holder.thread = None;
            RELEASED.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn gpu_lease_exclusive_and_reentrant() {
        let inside = Arc::new(AtomicUsize::new(0));
        let overlap = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let inside = Arc::clone(&inside);
                let overlap = Arc::clone(&overlap);
                asterune_platform::thread::spawn(move || {
                    for _ in 0..50 {
                        let outer = GpuLease::acquire();
                        let inner = GpuLease::acquire();
                        if inside.fetch_add(1, Ordering::SeqCst) != 0 {
                            overlap.fetch_add(1, Ordering::SeqCst);
                        }
                        asterune_platform::thread::yield_now();
                        inside.fetch_sub(1, Ordering::SeqCst);
                        drop(inner);
                        drop(outer);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(
            overlap.load(Ordering::SeqCst),
            0,
            "two threads held the GPU at once"
        );
        let (taken, took) = std::sync::mpsc::channel();
        asterune_platform::thread::spawn(move || {
            let _lease = GpuLease::acquire();
            taken.send(()).unwrap();
        });
        assert!(
            took.recv_timeout(asterune_platform::time::Duration::from_secs(120))
                .is_ok(),
            "the last drop hands it back"
        );
    }
}
