use asterune_platform::time::Instant;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::TaskError;

const LOG_LINES: usize = 200;

#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(super) fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.0)
    }
}

thread_local! {
    static CURRENT: std::cell::RefCell<Option<TaskContext>> = const { std::cell::RefCell::new(None) };
}

pub fn current_cancelled() -> bool {
    CURRENT.with(|current| {
        current
            .borrow()
            .as_ref()
            .is_some_and(TaskContext::cancelled)
    })
}

pub fn current_cancel() -> Option<Cancel> {
    CURRENT.with(|current| current.borrow().as_ref().map(TaskContext::cancel))
}

pub fn current_context() -> Option<TaskContext> {
    CURRENT.with(|current| current.borrow().clone())
}

pub(super) fn with_current<R>(context: TaskContext, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<TaskContext>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.with(|current| *current.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(CURRENT.with(|current| current.replace(Some(context))));
    work()
}

#[derive(Debug, Default)]
pub(super) struct Report {
    pub fraction: Option<f32>,
    pub stage: Option<String>,
    pub log: VecDeque<String>,
    pub heard: Option<Instant>,
    pub revision: u64,
}

#[derive(Debug, Default)]
pub(super) struct Shared {
    pub cancel: Cancel,
    pub report: Mutex<Report>,
}

impl Shared {
    pub fn report(&self) -> std::sync::MutexGuard<'_, Report> {
        self.report
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Clone, Debug)]
pub struct TaskContext {
    shared: Arc<Shared>,
    from: f32,
    to: f32,
}

impl TaskContext {
    pub(super) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            from: 0.0,
            to: 1.0,
        }
    }

    pub fn detached() -> Self {
        Self::new(Arc::default())
    }

    pub fn part(&self, from: f32, to: f32) -> Self {
        let span = self.to - self.from;
        Self {
            shared: Arc::clone(&self.shared),
            from: self.from + span * from.clamp(0.0, 1.0),
            to: self.from + span * to.clamp(0.0, 1.0),
        }
    }

    pub fn progress(&self, fraction: f32) {
        let fraction = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let value = self.from + (self.to - self.from) * fraction;
        let mut report = self.shared.report();
        // Never backwards: parts reporting out of order must not make the
        // bar jump about.
        if report.fraction.is_none_or(|before| value > before + 1e-4) {
            report.fraction = Some(value);
            report.revision += 1;
        }
        report.heard = Some(Instant::now());
    }

    pub fn steps(&self, done: usize, total: usize) {
        if total > 0 {
            self.progress(done as f32 / total as f32);
        }
    }

    pub fn stage(&self, stage: impl Into<String>) {
        let stage = stage.into();
        let mut report = self.shared.report();
        if report.stage.as_deref() != Some(stage.as_str()) {
            report.stage = Some(stage);
            report.revision += 1;
        }
        report.heard = Some(Instant::now());
    }

    pub fn log(&self, line: impl Into<String>) {
        let mut report = self.shared.report();
        if report.log.len() >= LOG_LINES {
            report.log.pop_front();
        }
        report.log.push_back(line.into());
        report.revision += 1;
        report.heard = Some(Instant::now());
    }

    pub fn cancelled(&self) -> bool {
        self.shared.cancel.is_set()
    }

    pub fn checkpoint(&self) -> Result<(), TaskError> {
        if self.cancelled() {
            Err(TaskError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn cancel(&self) -> Cancel {
        self.shared.cancel.clone()
    }

    pub fn reporter(&self) -> impl Fn(f32) -> bool + Send + Sync + '_ {
        move |fraction| {
            self.progress(fraction);
            !self.cancelled()
        }
    }
}
