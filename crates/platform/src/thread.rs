use std::sync::mpsc::Receiver;

#[cfg(not(target_family = "wasm"))]
pub use std::thread::*;

#[cfg(target_family = "wasm")]
pub use inline::*;

/// Lets the threads a person waits for go first.
pub fn lower_priority() {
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

pub fn later(work: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_family = "wasm"))]
    drop(spawn(work));
    #[cfg(target_family = "wasm")]
    inline::queue_once(work);
}

pub fn start(name: impl Into<String>, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    #[cfg(not(target_family = "wasm"))]
    return Builder::new().name(name.into()).spawn(work).map(drop);
    #[cfg(target_family = "wasm")]
    {
        let _ = name;
        inline::queue_once(work);
        Ok(())
    }
}

pub fn serve<T: Send + 'static>(
    name: &str,
    count: usize,
    queue: Receiver<T>,
    each: impl Fn(T) -> bool + Send + Sync + 'static,
) -> Vec<JoinHandle<()>> {
    #[cfg(target_family = "wasm")]
    {
        let _ = (name, count);
        inline::queue_all(queue, each);
        Vec::new()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = std::sync::Arc::new((std::sync::Mutex::new(queue), each));
        (0..count.max(1))
            .filter_map(|index| {
                let shared = std::sync::Arc::clone(&shared);
                let work = move || {
                    loop {
                        let job = shared
                            .0
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .recv();
                        if !job.is_ok_and(&shared.1) {
                            return;
                        }
                    }
                };
                Builder::new()
                    .name(format!("{name}-{index}"))
                    .spawn(work)
                    .ok()
            })
            .collect()
    }
}

#[cfg(any(target_family = "wasm", test))]
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
mod inline {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::io;
    use std::marker::PhantomData;
    use std::num::NonZeroUsize;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::mpsc::{Receiver, TryRecvError};
    use std::time::Duration;

    use crate::time::Instant;

    pub use std::thread::{JoinHandle, Result};
    #[cfg(target_family = "wasm")]
    pub use std::thread::{Thread, ThreadId, current, panicking};

    #[derive(Clone, Copy, PartialEq)]
    enum Did {
        Work,
        Nothing,
        Last,
    }

    thread_local! {
        static WAITING: RefCell<VecDeque<Box<dyn FnMut() -> Did>>> = RefCell::default();
    }

    fn queue(task: impl FnMut() -> Did + 'static) {
        WAITING.with_borrow_mut(|waiting| waiting.push_back(Box::new(task)));
    }

    pub(super) fn queue_once(work: impl FnOnce() + 'static) {
        let mut work = Some(work);
        queue(move || {
            work.take().expect("done once")();
            Did::Last
        });
    }

    pub(super) fn queue_all<T: 'static>(jobs: Receiver<T>, each: impl Fn(T) -> bool + 'static) {
        queue(move || match jobs.try_recv() {
            Ok(job) => {
                if each(job) {
                    Did::Work
                } else {
                    Did::Last
                }
            }
            Err(TryRecvError::Disconnected) => Did::Last,
            Err(TryRecvError::Empty) => Did::Nothing,
        });
    }

    pub fn catch_up(budget: Duration) {
        let started = Instant::now();
        let mut idle = 0;
        while started.elapsed() < budget {
            let next = WAITING.with_borrow_mut(|waiting| {
                (idle < waiting.len())
                    .then(|| waiting.pop_front())
                    .flatten()
            });
            let Some(mut task) = next else { return };
            let did = catch_unwind(AssertUnwindSafe(&mut task)).unwrap_or(Did::Last);
            idle = if did == Did::Nothing { idle + 1 } else { 0 };
            if did != Did::Last {
                WAITING.with_borrow_mut(|waiting| waiting.push_back(task));
            }
        }
    }

    pub struct Scope<'scope, 'env: 'scope> {
        scope: PhantomData<&'scope mut &'scope ()>,
        env: PhantomData<&'env mut &'env ()>,
    }

    pub struct ScopedJoinHandle<'scope, T> {
        result: Result<T>,
        scope: PhantomData<&'scope ()>,
    }

    impl<T> ScopedJoinHandle<'_, T> {
        pub fn join(self) -> Result<T> {
            self.result
        }

        pub fn is_finished(&self) -> bool {
            true
        }
    }

    impl<'scope> Scope<'scope, '_> {
        pub fn spawn<F, T>(&'scope self, work: F) -> ScopedJoinHandle<'scope, T>
        where
            F: FnOnce() -> T + Send + 'scope,
            T: Send + 'scope,
        {
            ScopedJoinHandle {
                result: catch_unwind(AssertUnwindSafe(work)),
                scope: PhantomData,
            }
        }
    }

    pub fn scope<'env, F, T>(run: F) -> T
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> T,
    {
        run(&Scope {
            scope: PhantomData,
            env: PhantomData,
        })
    }

    #[derive(Debug, Default)]
    pub struct Builder;

    impl Builder {
        pub fn new() -> Self {
            Self
        }

        pub fn name(self, _name: String) -> Self {
            self
        }

        pub fn stack_size(self, _bytes: usize) -> Self {
            self
        }

        pub fn spawn<F, T>(self, _work: F) -> io::Result<JoinHandle<T>>
        where
            F: FnOnce() -> T + Send + 'static,
            T: Send + 'static,
        {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub fn spawn_scoped<'scope, 'env, F, T>(
            self,
            scope: &'scope Scope<'scope, 'env>,
            work: F,
        ) -> io::Result<ScopedJoinHandle<'scope, T>>
        where
            F: FnOnce() -> T + Send + 'scope,
            T: Send + 'scope,
        {
            Ok(scope.spawn(work))
        }
    }

    pub fn available_parallelism() -> io::Result<NonZeroUsize> {
        Ok(NonZeroUsize::MIN)
    }

    pub fn yield_now() {}

    pub fn sleep(_duration: Duration) {}

    #[cfg(test)]
    mod tests {
        use super::*;

        const LONG: Duration = Duration::from_secs(60);

        #[test]
        fn catch_up_runs_jobs_once_despite_panic() {
            let (done, results) = std::sync::mpsc::channel();
            let (jobs, queue) = std::sync::mpsc::channel();
            let served = done.clone();
            queue_all(queue, move |job: u32| served.send(job * 10).is_ok());
            queue_once(|| panic!("a job that fails"));
            queue_once(move || {
                queue_once(move || done.send(7).unwrap());
            });
            jobs.send(1).unwrap();
            jobs.send(2).unwrap();
            assert!(results.try_recv().is_err(), "nothing runs when queued");
            catch_up(LONG);
            let mut got: Vec<u32> = results.try_iter().collect();
            got.sort_unstable();
            assert_eq!(got, [7, 10, 20]);
            jobs.send(3).unwrap();
            catch_up(LONG);
            assert_eq!(results.try_iter().collect::<Vec<_>>(), [30]);
            drop(jobs);
            catch_up(LONG);
            assert!(WAITING.with_borrow(VecDeque::is_empty));
        }

        #[test]
        fn catch_up_defers_jobs_over_budget() {
            let (jobs, queue) = std::sync::mpsc::channel();
            let (done, results) = std::sync::mpsc::channel();
            queue_all(queue, move |()| {
                std::thread::sleep(Duration::from_millis(3));
                done.send(()).is_ok()
            });
            for _ in 0..50 {
                jobs.send(()).unwrap();
            }
            catch_up(Duration::from_millis(5));
            let did = results.try_iter().count();
            assert!((1..50).contains(&did), "{did} of 50");
        }

        #[test]
        fn scoped_work_runs_in_spawn_order_and_borrows() {
            let items = [1, 2, 3];
            let order = std::sync::Mutex::new(Vec::new());
            let doubled = scope(|scope| {
                let handles = items.each_ref().map(|item| {
                    let order = &order;
                    scope.spawn(move || {
                        order.lock().unwrap().push(*item);
                        item * 2
                    })
                });
                handles.map(|handle| handle.join().unwrap())
            });
            assert_eq!(doubled, [2, 4, 6]);
            assert_eq!(*order.lock().unwrap(), items);
        }

        #[test]
        fn scoped_panic_reaches_join_only() {
            let joined = scope(|scope| {
                let failed = scope.spawn(|| -> u32 { std::panic::panic_any("stopped") });
                assert_eq!(scope.spawn(|| 7).join().unwrap(), 7);
                failed.join()
            });
            assert_eq!(joined.unwrap_err().downcast_ref(), Some(&"stopped"));
        }

        #[test]
        fn detached_thread_reports_unsupported() {
            let started = Builder::new().name("worker".into()).spawn(|| ());
            assert_eq!(started.unwrap_err().kind(), io::ErrorKind::Unsupported);
        }
    }
}
