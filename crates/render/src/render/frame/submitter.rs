use asterune_platform::time::Duration;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Condvar, LazyLock, Mutex, PoisonError, mpsc};

const FRAMES_AHEAD: usize = 2;

const FINISHERS: usize = 4;

/// A frame that waits longer than this for an older one stops waiting (a
/// hung or lost device must not hang the program too).
const FRAME_WAIT_LIMIT: Duration = Duration::from_secs(2);

thread_local! {
    static IN_FLIGHT: RefCell<VecDeque<wgpu::SubmissionIndex>> = const { RefCell::new(VecDeque::new()) };
}

pub(crate) fn submitted_with_ahead(
    index: Option<wgpu::SubmissionIndex>,
    ahead: usize,
) -> Option<wgpu::SubmissionIndex> {
    let index = index?;
    IN_FLIGHT.with_borrow_mut(|frames| {
        frames.push_back(index);
        let mut oldest = None;
        while frames.len() > ahead {
            oldest = frames.pop_front();
        }
        oldest
    })
}

pub(crate) fn submitted(index: Option<wgpu::SubmissionIndex>) -> Option<wgpu::SubmissionIndex> {
    submitted_with_ahead(index, FRAMES_AHEAD)
}

pub(crate) fn submitted_threaded(
    index: Option<wgpu::SubmissionIndex>,
) -> Option<wgpu::SubmissionIndex> {
    submitted_with_ahead(index, FRAMES_AHEAD.saturating_sub(1))
}

pub(crate) fn retire(device: &wgpu::Device, oldest: Option<wgpu::SubmissionIndex>) {
    let _ = device.poll(match oldest {
        Some(index) => wgpu::PollType::Wait {
            submission_index: Some(index),
            timeout: Some(FRAME_WAIT_LIMIT),
        },
        None => wgpu::PollType::Poll,
    });
}

pub(crate) enum Finishing {
    Here(wgpu::CommandEncoder),
    Elsewhere(mpsc::Receiver<wgpu::CommandBuffer>),
}

pub(crate) fn start_finishing(encoder: wgpu::CommandEncoder) -> Finishing {
    static THREADS: LazyLock<Option<rayon::ThreadPool>> = LazyLock::new(|| {
        let cores =
            asterune_platform::thread::available_parallelism().map_or(1, |cores| cores.get());
        (cores >= 8)
            .then(|| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(FINISHERS)
                    .thread_name(|index| format!("asterune-encode-{index}"))
                    .build()
                    .ok()
            })
            .flatten()
    });
    let Some(threads) = &*THREADS else {
        return Finishing::Here(encoder);
    };
    let (finished, buffer) = mpsc::sync_channel(1);
    threads.spawn(move || {
        let _ = finished.send(encoder.finish());
    });
    Finishing::Elsewhere(buffer)
}

pub(crate) fn finish(encoders: Vec<Finishing>) -> Vec<wgpu::CommandBuffer> {
    encoders
        .into_iter()
        .map(|encoder| match encoder {
            Finishing::Here(encoder) => encoder.finish(),
            Finishing::Elsewhere(buffer) => buffer
                .recv()
                .expect("a thread finishing a frame's commands stopped"),
        })
        .collect()
}

type Work = Box<dyn FnOnce() + Send>;
type Job = Box<dyn FnOnce() -> (Work, Work) + Send>;

#[derive(Default)]
struct Retired {
    count: Mutex<u64>,
    grew: Condvar,
}

pub(crate) struct GpuSubmitter {
    jobs: Option<mpsc::Sender<Job>>,
    done: mpsc::Receiver<()>,
    pending: Cell<bool>,
    presented: mpsc::Receiver<()>,
    unpresented: Cell<u32>,
    handed_over: Cell<u64>,
    retired: Arc<Retired>,
    worker: Option<asterune_platform::thread::JoinHandle<()>>,
    retire_worker: Option<asterune_platform::thread::JoinHandle<()>>,
}

impl GpuSubmitter {
    pub(crate) fn new() -> Option<Self> {
        if asterune_env::SYNC_SUBMIT.flag() {
            return None;
        }
        Self::start()
    }

    fn start() -> Option<Self> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (finished, done) = mpsc::channel();
        let (shown, presented) = mpsc::channel();
        let (retire_tx, retire_rx) = mpsc::sync_channel::<Work>(1);
        let retired = Arc::new(Retired::default());
        let counted = Arc::clone(&retired);
        let retire_worker = asterune_platform::thread::Builder::new()
            .name("asterune-retire".into())
            .spawn(move || {
                for retire in retire_rx {
                    retire();
                    *counted.count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                    counted.grew.notify_one();
                }
            })
            .ok()?;
        let worker = asterune_platform::thread::Builder::new()
            .name("asterune-submit".into())
            .spawn(move || {
                for job in inbox {
                    let (after_release, retire) = job();
                    let delivered = finished.send(()).is_ok();
                    after_release();
                    let _ = shown.send(());
                    let _ = retire_tx.send(retire);
                    if !delivered {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            jobs: Some(jobs),
            done,
            pending: Cell::new(false),
            presented,
            unpresented: Cell::new(0),
            handed_over: Cell::new(0),
            retired,
            worker: Some(worker),
            retire_worker: Some(retire_worker),
        })
    }

    pub(crate) fn run<P, R>(&self, job: impl FnOnce() -> (P, R) + Send + 'static)
    where
        P: FnOnce() + Send + 'static,
        R: FnOnce() + Send + 'static,
    {
        debug_assert!(!self.pending.get(), "a frame is still being submitted");
        if let Some(jobs) = &self.jobs
            && jobs
                .send(Box::new(move || {
                    let (after_release, retire) = job();
                    (Box::new(after_release), Box::new(retire))
                }))
                .is_ok()
        {
            self.pending.set(true);
            self.handed_over.set(self.handed_over.get() + 1);
            let shown = self.presented.try_iter().count() as u32;
            self.unpresented.set(self.unpresented.get() + 1 - shown);
        }
    }

    pub(crate) fn wait_for_retirement(&self) {
        let wanted = self.handed_over.get().saturating_sub(1);
        let count = self
            .retired
            .count
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _ = self
            .retired
            .grew
            .wait_timeout_while(count, FRAME_WAIT_LIMIT, |count| *count < wanted);
    }

    pub(crate) fn wait(&self) -> bool {
        if !self.pending.replace(false) {
            return false;
        }
        let _ = self.done.recv();
        true
    }

    pub(crate) fn wait_for_present(&self) {
        self.wait();
        while self.unpresented.get() > 0 {
            if self.presented.recv().is_err() {
                self.unpresented.set(0);
                return;
            }
            self.unpresented.set(self.unpresented.get() - 1);
        }
    }
}

pub struct GuardedQueue {
    queue: wgpu::Queue,
    submitter: Option<Rc<GpuSubmitter>>,
}

impl GuardedQueue {
    pub(crate) fn new(queue: wgpu::Queue, submitter: Option<Rc<GpuSubmitter>>) -> Self {
        Self { queue, submitter }
    }

    pub(crate) fn unguarded(&self) -> &wgpu::Queue {
        &self.queue
    }
}

impl std::ops::Deref for GuardedQueue {
    type Target = wgpu::Queue;

    fn deref(&self) -> &wgpu::Queue {
        if let Some(submitter) = &self.submitter {
            submitter.wait();
        }
        &self.queue
    }
}

impl Drop for GpuSubmitter {
    fn drop(&mut self) {
        self.wait();
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(retire_worker) = self.retire_worker.take() {
            let _ = retire_worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submission_releases_queue_before_retirement() {
        let (release, held) = mpsc::channel();
        let (observed, completion) = mpsc::channel();
        let (retired, retirement) = mpsc::channel();
        let owner = asterune_platform::thread::spawn(move || {
            let Some(submitter) = GpuSubmitter::start() else {
                return;
            };
            submitter.run(move || {
                (
                    || {},
                    move || {
                        held.recv().unwrap();
                        retired.send(()).unwrap();
                    },
                )
            });
            assert!(submitter.wait());
            assert!(!submitter.wait(), "completion is consumed once");
            observed.send(()).unwrap();
        });
        let completed = completion.recv_timeout(asterune_platform::time::Duration::from_secs(10));
        release.send(()).unwrap();
        owner.join().unwrap();
        assert!(completed.is_ok(), "queue was blocked on retirement");
        retirement.recv().unwrap();
    }

    #[test]
    fn present_blocks_surface_reuse_only() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let submitter = GpuSubmitter::start().expect("submit threads");
        submitter.run(|| (|| {}, || {}));
        submitter.wait();
        let (release, held) = mpsc::channel::<()>();
        let presented = Arc::new(AtomicBool::new(false));
        let shown = Arc::clone(&presented);
        submitter.run(move || {
            let present = move || {
                let _ = held.recv_timeout(Duration::from_secs(10));
                shown.store(true, Ordering::SeqCst);
            };
            (present, || {})
        });
        assert!(submitter.wait());
        assert!(
            !presented.load(Ordering::SeqCst),
            "queue held for a present"
        );
        let releaser = asterune_platform::thread::spawn(move || {
            asterune_platform::thread::sleep(Duration::from_millis(50));
            release.send(()).unwrap();
        });
        submitter.wait_for_present();
        assert!(presented.load(Ordering::SeqCst), "surface free too early");
        releaser.join().unwrap();
    }

    #[test]
    fn next_frame_allows_one_pending_retirement() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let submitter = GpuSubmitter::start().expect("submit threads");
        let (release, held) = mpsc::channel::<()>();
        let retired = Arc::new(AtomicBool::new(false));
        let finished = Arc::clone(&retired);
        submitter.run(move || {
            (
                || {},
                move || {
                    held.recv().unwrap();
                    finished.store(true, Ordering::SeqCst);
                },
            )
        });
        submitter.wait();
        let began = asterune_platform::time::Instant::now();
        submitter.wait_for_retirement();
        assert!(
            began.elapsed() < FRAME_WAIT_LIMIT / 2,
            "waited for the last frame"
        );
        submitter.run(|| (|| {}, || {}));
        let releaser = asterune_platform::thread::spawn(move || {
            asterune_platform::thread::sleep(Duration::from_millis(50));
            release.send(()).unwrap();
        });
        submitter.wait_for_retirement();
        assert!(retired.load(Ordering::SeqCst), "the first frame is not out");
        releaser.join().unwrap();
    }
}
