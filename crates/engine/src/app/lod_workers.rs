use std::sync::mpsc::{Receiver, Sender};

use crate::render::LodIndices;

type Job<T> = (u64, Box<dyn FnOnce() -> T + Send>);

pub(crate) struct LodWorkers<T = LodIndices> {
    jobs: Sender<Job<T>>,
    done: Receiver<(u64, T)>,
}

impl<T: Default + Send + 'static> LodWorkers<T> {
    pub(crate) fn start(name: &str) -> Option<Self> {
        let (jobs, queue) = std::sync::mpsc::channel::<Job<T>>();
        let (answer, done) = std::sync::mpsc::channel();
        let count = asterune_platform::thread::available_parallelism()
            .map_or(1, |n| (n.get() / 2).clamp(1, 4));
        let started = asterune_platform::thread::serve(name, count, queue, move |(key, make)| {
            let made =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)).unwrap_or_default();
            answer.send((key, made)).is_ok()
        });
        (!asterune_platform::HAS_THREADS || !started.is_empty()).then_some(Self { jobs, done })
    }

    pub(crate) fn send(&self, key: u64, make: impl FnOnce() -> T + Send + 'static) {
        let _ = self.jobs.send((key, Box::new(make)));
    }

    pub(crate) fn finished(&self) -> impl Iterator<Item = (u64, T)> + '_ {
        self.done.try_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lod_lookup_defaults_to_empty_on_failure() {
        let workers = LodWorkers::start("lod-test").expect("a thread");
        workers.send(7, || vec![vec![0, 1, 2]].into());
        workers.send(9, || panic!("cannot simplify"));
        let mut got = Vec::new();
        let deadline = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(10);
        while got.len() < 2 && asterune_platform::time::Instant::now() < deadline {
            got.extend(workers.finished());
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(2));
        }
        got.sort_by_key(|(key, _)| *key);
        let made = LodIndices::from(vec![vec![0, 1, 2]]);
        assert_eq!(got, vec![(7, made), (9, LodIndices::default())]);
    }
}
