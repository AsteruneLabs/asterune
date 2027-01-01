use asterune_platform::time::{Duration, Instant};
use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use serde_json::{Value, json};

use super::context::{Cancel, Shared, TaskContext};
use super::{
    CancelOutcome, Owner, Snapshot, Spec, Stall, TaskError, TaskId, TaskRow, TaskState, Taskbar,
    TaskbarState, pool,
};
use crate::i18n::tr;

const HISTORY: usize = 50;

const STALL: Duration = Duration::from_secs(30);

const PROGRESS_EVERY: Duration = Duration::from_millis(100);

pub const COMMIT_BUDGET: Duration = Duration::from_millis(6);

type Output = Box<dyn Any + Send>;
type Working = Pin<Box<dyn Future<Output = Result<Output, TaskError>>>>;
type Work = Box<dyn FnOnce(TaskContext) -> Working + Send>;
type StartFn<H> = Box<dyn FnOnce(&H) -> Result<Work, TaskError>>;
type CommitFn<H> = Box<dyn FnOnce(&H, Output) -> Result<Commit<H>, TaskError>>;
type MoreFn<H> = Box<dyn FnOnce(&H) -> Result<Commit<H>, TaskError>>;

pub enum Commit<H> {
    Done {
        message: Option<String>,
        reveal: Option<std::path::PathBuf>,
    },
    More(MoreFn<H>),
}

impl<H> Commit<H> {
    pub fn done() -> Self {
        Self::Done {
            message: None,
            reveal: None,
        }
    }

    pub fn said(message: impl Into<String>) -> Self {
        Self::Done {
            message: Some(message.into()),
            reveal: None,
        }
    }

    pub fn shown(message: impl Into<String>, reveal: impl Into<std::path::PathBuf>) -> Self {
        Self::Done {
            message: Some(message.into()),
            reveal: Some(reveal.into()),
        }
    }

    pub fn more(next: impl FnOnce(&H) -> Result<Commit<H>, TaskError> + 'static) -> Self {
        Self::More(Box::new(next))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Cancelling,
    Committing,
    Done,
    Failed,
    Cancelled,
}

impl State {
    fn shown(self) -> TaskState {
        match self {
            State::Queued => TaskState::Queued,
            State::Running => TaskState::Running,
            State::Cancelling => TaskState::Cancelling,
            State::Committing => TaskState::Committing,
            State::Done => TaskState::Done,
            State::Failed => TaskState::Failed,
            State::Cancelled => TaskState::Cancelled,
        }
    }

    pub fn finished(self) -> bool {
        matches!(self, State::Done | State::Failed | State::Cancelled)
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub id: TaskId,
    pub spec: Spec,
    pub state: State,
    pub fraction: Option<f32>,
    pub stage: Option<String>,
    pub message: Option<String>,
    pub error: Option<String>,
    pub error_detail: Option<String>,
    pub log: Vec<String>,
    pub reveal: Option<std::path::PathBuf>,
    queued_at: Instant,
    started_at: Option<Instant>,
    ended_at: Option<Instant>,
    heard: Option<Instant>,
    waiting_for: Option<TaskId>,
    report_revision: u64,
    eta: Option<f64>,
}

impl Record {
    fn new(id: TaskId, spec: Spec, now: Instant) -> Self {
        Self {
            id,
            spec,
            state: State::Queued,
            fraction: None,
            stage: None,
            message: None,
            error: None,
            error_detail: None,
            log: Vec::new(),
            reveal: None,
            queued_at: now,
            started_at: None,
            ended_at: None,
            heard: None,
            waiting_for: None,
            report_revision: 0,
            eta: None,
        }
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        let from = self.started_at.unwrap_or(self.queued_at);
        self.ended_at.unwrap_or(now).saturating_duration_since(from)
    }

    fn stalled(&self, now: Instant) -> bool {
        self.state == State::Running
            && self
                .heard
                .or(self.started_at)
                .is_some_and(|heard| now.saturating_duration_since(heard) >= STALL)
    }

    fn estimate(&mut self, now: Instant) {
        let Some(fraction) = self.fraction.filter(|value| (0.03..1.0).contains(value)) else {
            self.eta = None;
            return;
        };
        let elapsed = self.elapsed(now).as_secs_f64();
        if elapsed < 1.5 {
            return;
        }
        let fresh = elapsed * f64::from(1.0 - fraction) / f64::from(fraction);
        self.eta = Some(match self.eta {
            Some(before) => before + (fresh - before) * 0.15,
            None => fresh,
        });
    }

    pub fn must_finish(&self) -> bool {
        self.spec.precious
            || (self.spec.writes
                && matches!(
                    self.state,
                    State::Running | State::Cancelling | State::Committing
                ))
    }

    fn describe(
        &self,
        now: Instant,
        titles: &dyn Fn(TaskId) -> Option<String>,
        cancellable: bool,
    ) -> TaskRow {
        TaskRow {
            id: self.id,
            kind: self.spec.kind.clone(),
            title: self.spec.title.clone(),
            detail: self.spec.detail.clone(),
            icon: self.spec.icon.clone(),
            owner: self.spec.owner.describe(),
            state: self.state.shown(),
            progress: self.fraction,
            stage: self.stage.clone(),
            message: self.message.clone(),
            error: self.error.clone(),
            error_detail: self.error_detail.clone(),
            has_log: !self.log.is_empty(),
            elapsed: self.elapsed(now).as_secs_f64(),
            eta: self.eta.filter(|_| self.state == State::Running),
            ago: self
                .ended_at
                .map(|ended| now.saturating_duration_since(ended).as_secs_f64()),
            cancellable,
            retry: self.spec.retry.is_some()
                && matches!(self.state, State::Failed | State::Cancelled),
            waiting_for: self.waiting_for.and_then(titles),
            stalled: self.stalled(now),
            precious: self.spec.precious,
            reveal: self.reveal.as_ref().map(|path| path.display().to_string()),
            place: self.spec.place.clone(),
        }
    }
}

enum Phase<H> {
    Queued {
        start: StartFn<H>,
        commit: CommitFn<H>,
    },
    Running {
        receiver: Receiver<Result<Output, TaskError>>,
        commit: CommitFn<H>,
    },
    Starting {
        commit: CommitFn<H>,
    },
    Ready {
        output: Output,
        commit: CommitFn<H>,
    },
    Committing {
        more: MoreFn<H>,
    },
    Out,
    External,
}

struct Live<H> {
    record: Record,
    shared: Arc<Shared>,
    phase: Phase<H>,
    on_end: Option<Box<dyn FnOnce(&Record)>>,
}

impl<H> Live<H> {
    fn holding(&self) -> bool {
        !matches!(self.phase, Phase::Queued { .. })
    }

    fn cancellable(&self) -> bool {
        let spec = &self.record.spec;
        spec.cancellable
            && self.record.state != State::Cancelling
            && match self.phase {
                Phase::Queued { .. } => true,
                Phase::External => !spec.precious,
                Phase::Running { .. } => !spec.precious,
                Phase::Ready { .. } => !spec.writes,
                Phase::Starting { .. } | Phase::Committing { .. } | Phase::Out => false,
            }
    }
}

pub struct Spawned<T> {
    id: TaskId,
    slot: Arc<Mutex<Slot<T>>>,
    cancel: Option<Cancel>,
    writes: bool,
}

enum Slot<T> {
    Waiting,
    Answered(Result<T, String>),
    Taken,
}

fn answer<T>(slot: &Mutex<Slot<T>>, value: Result<T, String>) {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if matches!(*slot, Slot::Waiting) {
        *slot = Slot::Answered(value);
    }
}

impl<T> Spawned<T> {
    pub fn id(&self) -> TaskId {
        self.id
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(Cancel::is_set)
    }

    pub fn take(&mut self) -> Option<Result<T, String>> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match std::mem::replace(&mut *slot, Slot::Taken) {
            Slot::Answered(answer) => {
                if !self.writes && self.cancel.as_ref().is_some_and(Cancel::is_set) {
                    Some(Err(tr!("tasks.states.cancelled")))
                } else {
                    Some(answer)
                }
            }
            waiting => {
                *slot = waiting;
                None
            }
        }
    }
}

impl<T> Drop for Spawned<T> {
    fn drop(&mut self) {
        let waiting = matches!(
            *self.slot.lock().unwrap_or_else(PoisonError::into_inner),
            Slot::Waiting
        );
        if waiting && let Some(cancel) = &self.cancel {
            cancel.set();
        }
    }
}

pub enum Step<H> {
    Start(TaskId, StartFn<H>),
    Commit(TaskId, CommitFn<H>, Output),
    More(TaskId, MoreFn<H>),
}

const STALL_CALL: Duration = Duration::from_millis(50);
const STALLS: usize = 32;

#[derive(Clone, Debug)]
struct HeldCall {
    pub method: String,
    pub took: Duration,
    pub at: Instant,
}

pub struct TaskHub<H> {
    stalls: VecDeque<HeldCall>,
    serial: TaskId,
    live: Vec<Live<H>>,
    history: VecDeque<Record>,
    revision: u64,
    told: (u64, u64, usize, bool),
    told_at: Option<Instant>,
    cancel_requests: Vec<TaskId>,
}

impl<H> Default for TaskHub<H> {
    fn default() -> Self {
        Self {
            stalls: VecDeque::new(),
            serial: 0,
            live: Vec::new(),
            history: VecDeque::new(),
            revision: 0,
            told: (u64::MAX, 0, 0, false),
            told_at: None,
            cancel_requests: Vec::new(),
        }
    }
}

fn claims_overlap(a: &Spec, b: &Spec) -> bool {
    a.claims.iter().any(|claim| b.claims.contains(claim))
}

fn panic_message(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned())
}

impl<H: 'static> TaskHub<H> {
    pub fn run<T, W, S, C>(&mut self, spec: Spec, start: S, commit: C) -> TaskId
    where
        T: Send + 'static,
        W: FnOnce(&TaskContext) -> Result<T, TaskError> + Send + 'static,
        S: FnOnce(&H) -> Result<W, TaskError> + 'static,
        C: FnOnce(&H, T) -> Result<Commit<H>, TaskError> + 'static,
    {
        self.run_waiting(
            spec,
            move |host| {
                let work = start(host)?;
                Ok(move |ctx: TaskContext| std::future::ready(work(&ctx)))
            },
            commit,
        )
    }

    pub fn run_waiting<T, W, F, S, C>(&mut self, spec: Spec, start: S, commit: C) -> TaskId
    where
        T: Send + 'static,
        W: FnOnce(TaskContext) -> F + Send + 'static,
        F: Future<Output = Result<T, TaskError>> + 'static,
        S: FnOnce(&H) -> Result<W, TaskError> + 'static,
        C: FnOnce(&H, T) -> Result<Commit<H>, TaskError> + 'static,
    {
        let start: StartFn<H> = Box::new(move |host| {
            let work = start(host)?;
            let work: Work = Box::new(move |ctx| {
                let working = work(ctx);
                Box::pin(async move { working.await.map(|output| Box::new(output) as Output) })
            });
            Ok(work)
        });
        let commit: CommitFn<H> = Box::new(move |host, output| {
            let output = output
                .downcast::<T>()
                .map_err(|_| TaskError::failed("Task returned an unexpected result type"))?;
            commit(host, *output)
        });
        self.admit(spec, Phase::Queued { start, commit })
    }

    pub fn spawn<T, W>(&mut self, spec: Spec, work: W) -> Spawned<T>
    where
        T: Send + 'static,
        W: FnOnce(&TaskContext) -> Result<T, TaskError> + Send + 'static,
    {
        debug_assert!(spec.claims.is_empty(), "spawned tasks start at once");
        let cancellable = spec.cancellable && !spec.precious;
        let writes = spec.writes;
        let slot = Arc::new(Mutex::new(Slot::Waiting));
        let commit: CommitFn<H> = Box::new(|_, _| Ok(Commit::done()));
        let id = self.admit(spec, Phase::Starting { commit });
        let live = self.find(id).expect("just admitted");
        let told = Arc::clone(&slot);
        live.on_end = Some(Box::new(move |record: &Record| {
            if record.state != State::Done {
                let why = record
                    .error
                    .clone()
                    .unwrap_or_else(|| tr!("tasks.states.cancelled"));
                answer(&told, Err(why));
            }
        }));
        let cancel = cancellable.then(|| live.shared.cancel.clone());
        let answered = Arc::clone(&slot);
        let work: Work = Box::new(move |ctx| {
            let done = match work(&ctx) {
                Ok(value) => {
                    answer(&answered, Ok(value));
                    Ok(Box::new(()) as Output)
                }
                Err(error) => {
                    if let TaskError::Failed { message, .. } = &error {
                        answer(&answered, Err(message.clone()));
                    }
                    Err(error)
                }
            };
            Box::pin(std::future::ready(done))
        });
        self.started(id, Ok(work));
        Spawned {
            id,
            slot,
            cancel,
            writes,
        }
    }

    pub fn track(&mut self, spec: Spec) -> TaskId {
        let id = self.admit(spec, Phase::External);
        let live = self.find(id).expect("just admitted");
        live.record.state = State::Running;
        live.record.started_at = Some(live.record.queued_at);
        id
    }

    fn admit(&mut self, spec: Spec, phase: Phase<H>) -> TaskId {
        if let Some(key) = &spec.supersede {
            let older: Vec<TaskId> = self
                .live
                .iter()
                .filter(|live| live.record.spec.supersede.as_ref() == Some(key))
                .map(|live| live.record.id)
                .collect();
            for id in older {
                self.cancel(id);
            }
        }
        self.serial += 1;
        let id = self.serial;
        self.live.push(Live {
            record: Record::new(id, spec, Instant::now()),
            shared: Arc::default(),
            phase,
            on_end: None,
        });
        self.touch(self.live.len() - 1);
        id
    }

    fn touch(&mut self, index: usize) {
        if !self.live[index].record.spec.quiet {
            self.revision += 1;
        }
    }

    pub fn report(&mut self, id: TaskId, fraction: Option<f32>, stage: Option<String>) {
        let Some(live) = self.find(id) else { return };
        if !matches!(live.phase, Phase::External) {
            return;
        }
        let mut report = live.shared.report();
        report.fraction = fraction
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0));
        report.stage = stage;
        report.heard = Some(Instant::now());
        report.revision += 1;
    }

    pub fn end(&mut self, id: TaskId, state: State, said: Option<String>) {
        let Some(index) = self.index(id) else { return };
        if !matches!(self.live[index].phase, Phase::External) {
            return;
        }
        match state {
            State::Failed => self.retire(
                index,
                State::Failed,
                None,
                Some(TaskError::failed(said.unwrap_or_default())),
            ),
            State::Cancelled => self.retire(index, State::Cancelled, said, None),
            _ => self.retire(index, State::Done, said, None),
        }
    }

    pub fn take_cancel_requests(&mut self) -> Vec<TaskId> {
        std::mem::take(&mut self.cancel_requests)
    }

    fn find(&mut self, id: TaskId) -> Option<&mut Live<H>> {
        self.live.iter_mut().find(|live| live.record.id == id)
    }

    fn index(&self, id: TaskId) -> Option<usize> {
        self.live.iter().position(|live| live.record.id == id)
    }

    pub fn cancel(&mut self, id: TaskId) -> CancelOutcome {
        let Some(index) = self.index(id) else {
            return CancelOutcome::Absent;
        };
        let live = &mut self.live[index];
        if live.record.state == State::Cancelling {
            return CancelOutcome::AlreadyCancelling;
        }
        if !live.cancellable() {
            return CancelOutcome::NotCancellable;
        }
        live.shared.cancel.set();
        let external = matches!(live.phase, Phase::External);
        let writing = live.record.spec.writes && matches!(live.phase, Phase::Running { .. });
        if external || writing {
            live.record.state = State::Cancelling;
            if external {
                self.cancel_requests.push(id);
            }
            self.touch(index);
        } else {
            self.retire(index, State::Cancelled, None, None);
        }
        CancelOutcome::Requested
    }

    pub fn cancel_all(&mut self) -> usize {
        let ids: Vec<TaskId> = self
            .live
            .iter()
            .filter(|live| !live.record.spec.precious && live.cancellable())
            .map(|live| live.record.id)
            .collect();
        ids.into_iter()
            .filter(|&id| self.cancel(id) == CancelOutcome::Requested)
            .count()
    }

    pub fn leave_scene(&mut self, key: &str) {
        let ids: Vec<TaskId> = self
            .live
            .iter()
            .filter(|live| {
                live.record.spec.place.as_deref() == Some(key) && !live.record.spec.writes
            })
            .map(|live| live.record.id)
            .collect();
        for id in ids {
            self.cancel(id);
        }
    }

    fn retire(
        &mut self,
        index: usize,
        state: State,
        said: Option<String>,
        error: Option<TaskError>,
    ) {
        self.touch(index);
        let mut live = self.live.remove(index);
        let mut record = live.record;
        {
            let report = live.shared.report();
            record.stage = report.stage.clone();
            record.log = report.log.iter().cloned().collect();
            record.fraction = if state == State::Done {
                Some(1.0)
            } else {
                report.fraction
            };
        }
        record.state = state;
        record.message = said;
        record.ended_at = Some(Instant::now());
        record.started_at.get_or_insert(record.queued_at);
        record.waiting_for = None;
        match error {
            Some(TaskError::Failed { message, detail }) => {
                record.error = Some(message);
                record.error_detail = detail;
            }
            Some(TaskError::Cancelled) => record.state = State::Cancelled,
            None => {}
        }
        let took = record
            .ended_at
            .zip(record.started_at)
            .map(|(ended, started)| ended.duration_since(started).as_secs_f64())
            .unwrap_or_default();
        if let Some(problem) = &record.error {
            tracing::warn!(
                "Task {:?} failed after {took:.2} s: {problem}",
                record.spec.title
            );
        } else if record.state == State::Cancelled {
            tracing::info!("Task {:?} cancelled after {took:.2} s", record.spec.title);
        } else if record.spec.quiet {
            tracing::debug!("Task {:?} finished in {took:.2} s", record.spec.title);
        } else {
            tracing::info!("Task {:?} finished in {took:.2} s", record.spec.title);
        }
        if let Some(tell) = live.on_end.take() {
            tell(&record);
        }
        if !record.spec.quiet {
            self.history.push_front(record);
            self.history.truncate(HISTORY);
        }
    }

    pub fn next_step(&mut self) -> Option<Step<H>> {
        self.collect();
        if let Some(index) = self.startable() {
            let live = &mut self.live[index];
            let Phase::Queued { start, commit } = std::mem::replace(&mut live.phase, Phase::Out)
            else {
                unreachable!("startable answers queued tasks")
            };
            live.phase = Phase::Starting { commit };
            return Some(Step::Start(live.record.id, start));
        }
        for index in 0..self.live.len() {
            let live = &mut self.live[index];
            match std::mem::replace(&mut live.phase, Phase::Out) {
                Phase::Ready { output, commit } => {
                    live.record.state = State::Committing;
                    let id = live.record.id;
                    self.touch(index);
                    return Some(Step::Commit(id, commit, output));
                }
                Phase::Committing { more } => return Some(Step::More(live.record.id, more)),
                other => live.phase = other,
            }
        }
        None
    }

    fn startable(&mut self) -> Option<usize> {
        let mut found = None;
        let mut waits: Vec<(usize, Option<TaskId>)> = Vec::new();
        for (index, live) in self.live.iter().enumerate() {
            if !matches!(live.phase, Phase::Queued { .. }) {
                continue;
            }
            let blocker = self.live[..index]
                .iter()
                .chain(
                    self.live[index + 1..]
                        .iter()
                        .filter(|other| other.holding()),
                )
                .find(|other| claims_overlap(&other.record.spec, &live.record.spec))
                .map(|other| other.record.id);
            waits.push((index, blocker));
            if blocker.is_none() && found.is_none() {
                found = Some(index);
            }
        }
        for (index, blocker) in waits {
            if self.live[index].record.waiting_for != blocker {
                self.live[index].record.waiting_for = blocker;
                self.touch(index);
            }
        }
        found
    }

    fn collect(&mut self) {
        let abandoned: Vec<TaskId> = self
            .live
            .iter()
            .filter(|live| live.shared.cancel.is_set() && live.cancellable())
            .map(|live| live.record.id)
            .collect();
        for id in abandoned {
            self.cancel(id);
        }
        let now = Instant::now();
        let mut index = 0;
        while index < self.live.len() {
            let live = &mut self.live[index];
            {
                let report = live.shared.report();
                live.record.heard = report.heard;
                if report.revision != live.record.report_revision {
                    live.record.report_revision = report.revision;
                    live.record.fraction = report.fraction;
                    live.record.stage = report.stage.clone();
                }
            }
            live.record.estimate(now);
            let answer = match &mut live.phase {
                Phase::Running { receiver, .. } => match receiver.try_recv() {
                    Ok(answer) => Some(answer),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(Err(TaskError::failed(tr!(
                        "tasks.errors.stopped_without_result"
                    )))),
                },
                _ => None,
            };
            let Some(answer) = answer else {
                index += 1;
                continue;
            };
            let Phase::Running { commit, .. } = std::mem::replace(&mut live.phase, Phase::Out)
            else {
                unreachable!("answers come from running tasks")
            };
            match answer {
                Ok(output) => {
                    live.phase = Phase::Ready { output, commit };
                    index += 1;
                }
                Err(error) => self.retire(index, ended(&error), None, Some(error)),
            }
        }
    }

    pub fn started(&mut self, id: TaskId, work: Result<Work, TaskError>) {
        let Some(index) = self.index(id) else { return };
        let work = match work {
            Ok(work) => work,
            Err(error) => return self.retire(index, ended(&error), None, Some(error)),
        };
        if self.live[index].shared.cancel.is_set() {
            return self.retire(index, State::Cancelled, None, None);
        }
        let live = &mut self.live[index];
        let (sender, receiver) = mpsc::channel();
        let shared = Arc::clone(&live.shared);
        let title = live.record.spec.title.clone();
        let job = move || {
            let ctx = TaskContext::new(shared);
            let current = ctx.clone();
            let mut working = Box::pin(async move {
                ctx.checkpoint()?;
                work(ctx).await
            });
            let guarded = std::future::poll_fn(move |waker| {
                let caught = super::context::with_current(current.clone(), || {
                    std::panic::catch_unwind(AssertUnwindSafe(|| working.as_mut().poll(waker)))
                });
                caught.unwrap_or_else(|panic| {
                    let message = panic_message(panic.as_ref());
                    tracing::error!("Task {title:?} panicked: {message}");
                    Poll::Ready(Err(TaskError::Failed {
                        message: tr!("tasks.errors.internal_error"),
                        detail: Some(message),
                    }))
                })
            });
            asterune_platform::complete(guarded, move |answer| {
                let _ = sender.send(answer);
            });
        };
        let kind = live.record.spec.kind.clone();
        if let Err(problem) = pool::run(live.record.spec.mode, &kind, job) {
            return self.retire(
                index,
                State::Failed,
                None,
                Some(TaskError::failed(tr!(
                    "tasks.errors.no_worker",
                    problem = problem
                ))),
            );
        }
        let live = &mut self.live[index];
        let Phase::Starting { commit } = std::mem::replace(&mut live.phase, Phase::Out) else {
            unreachable!("started settles a starting task")
        };
        live.phase = Phase::Running { receiver, commit };
        live.record.state = State::Running;
        live.record.started_at = Some(Instant::now());
        live.record.waiting_for = None;
        self.touch(index);
    }

    pub fn committed(&mut self, id: TaskId, outcome: Result<Commit<H>, TaskError>) {
        let Some(index) = self.index(id) else { return };
        match outcome {
            Ok(Commit::Done { message, reveal }) => {
                let live = &mut self.live[index];
                live.record.reveal = reveal;
                let state = if live.shared.cancel.is_set() {
                    State::Cancelled
                } else {
                    State::Done
                };
                self.retire(index, state, message, None)
            }
            Ok(Commit::More(more)) => self.live[index].phase = Phase::Committing { more },
            Err(error) => self.retire(index, ended(&error), None, Some(error)),
        }
    }

    pub fn queued_of(&self, kind: &str) -> Option<TaskId> {
        self.live
            .iter()
            .find(|live| {
                live.record.spec.kind == kind && matches!(live.phase, Phase::Queued { .. })
            })
            .map(|live| live.record.id)
    }

    pub fn is_live(&self, id: TaskId) -> bool {
        self.index(id).is_some()
    }

    pub fn record(&self, id: TaskId) -> Option<Record> {
        if let Some(live) = self.live.iter().find(|live| live.record.id == id) {
            let mut record = live.record.clone();
            record.log = live.shared.report().log.iter().cloned().collect();
            return Some(record);
        }
        self.history.iter().find(|record| record.id == id).cloned()
    }

    pub fn unfinished(&self) -> Vec<&Record> {
        self.live
            .iter()
            .map(|live| &live.record)
            .filter(|record| !record.spec.quiet || record.must_finish())
            .collect()
    }

    pub fn agent_owners(&self) -> Vec<String> {
        self.live
            .iter()
            .filter(|live| !live.record.spec.quiet)
            .filter_map(|live| match &live.record.spec.owner {
                Owner::Agent(name) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn busy(&self, claim: &str) -> bool {
        self.live
            .iter()
            .any(|live| live.record.spec.claims.iter().any(|held| held == claim))
    }

    pub fn dismiss(&mut self, id: TaskId) {
        let before = self.history.len();
        self.history.retain(|record| record.id != id);
        if self.history.len() != before {
            self.revision += 1;
        }
    }

    pub fn clear_finished(&mut self, keep_failed: bool) {
        let before = self.history.len();
        self.history
            .retain(|record| keep_failed && record.state == State::Failed);
        if self.history.len() != before {
            self.revision += 1;
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let now = Instant::now();
        let titles = |id: TaskId| {
            self.live
                .iter()
                .find(|live| live.record.id == id)
                .map(|live| live.record.spec.title.clone())
        };
        let live: Vec<TaskRow> = self
            .live
            .iter()
            .filter(|live| !live.record.spec.quiet)
            .map(|live| live.record.describe(now, &titles, live.cancellable()))
            .collect();
        let finished: Vec<TaskRow> = self
            .history
            .iter()
            .map(|record| record.describe(now, &titles, false))
            .collect();
        Snapshot {
            live,
            finished,
            taskbar: self.taskbar(),
        }
    }

    pub fn describe(&self) -> Value {
        serde_json::to_value(self.snapshot()).unwrap_or(Value::Null)
    }

    pub fn describe_task(&self, id: TaskId) -> Option<Value> {
        let cancellable = self
            .live
            .iter()
            .find(|live| live.record.id == id)
            .is_some_and(Live::cancellable);
        let record = self.record(id)?;
        let mut described =
            serde_json::to_value(record.describe(Instant::now(), &|_| None, cancellable))
                .unwrap_or(Value::Null);
        described["log"] = json!(record.log);
        Some(described)
    }

    pub fn take_update(&mut self) -> Option<Snapshot> {
        let now = Instant::now();
        let visible = || self.live.iter().filter(|live| !live.record.spec.quiet);
        let progress: u64 = visible().map(|live| live.record.report_revision).sum();
        let stalled = visible().filter(|live| live.record.stalled(now)).count();
        let failed = self.recent_failure(now);
        let (revision, told_progress, told_stalled, told_failed) = self.told;
        if revision == self.revision
            && failed == told_failed
            && ((progress, stalled) == (told_progress, told_stalled)
                || self
                    .told_at
                    .is_some_and(|at| now.saturating_duration_since(at) < PROGRESS_EVERY))
        {
            return None;
        }
        self.told = (self.revision, progress, stalled, failed);
        self.told_at = Some(now);
        Some(self.snapshot())
    }
}

fn ended(error: &TaskError) -> State {
    match error {
        TaskError::Cancelled => State::Cancelled,
        TaskError::Failed { .. } => State::Failed,
    }
}

pub fn pump<H: 'static>(host: &H, hub: &RefCell<TaskHub<H>>, budget: Duration) {
    let began = Instant::now();
    let mut committed = false;
    loop {
        let step = hub.borrow_mut().next_step();
        let Some(step) = step else { return };
        match step {
            Step::Start(id, start) => {
                let work = std::panic::catch_unwind(AssertUnwindSafe(|| start(host)))
                    .unwrap_or_else(|panic| Err(internal(panic.as_ref())));
                hub.borrow_mut().started(id, work);
            }
            Step::Commit(id, commit, output) => {
                let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| commit(host, output)))
                    .unwrap_or_else(|panic| Err(internal(panic.as_ref())));
                hub.borrow_mut().committed(id, outcome);
                committed = true;
            }
            Step::More(id, more) => {
                let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| more(host)))
                    .unwrap_or_else(|panic| Err(internal(panic.as_ref())));
                hub.borrow_mut().committed(id, outcome);
                committed = true;
            }
        }
        if committed && began.elapsed() >= budget {
            return;
        }
    }
}

fn internal(panic: &(dyn Any + Send)) -> TaskError {
    let message = panic_message(panic);
    tracing::error!("Task step panicked: {message}");
    TaskError::Failed {
        message: tr!("tasks.errors.internal_error"),
        detail: Some(message),
    }
}

impl<H> TaskHub<H> {
    fn recent_failure(&self, now: Instant) -> bool {
        self.history.iter().any(|record| {
            record.state == State::Failed
                && record.ended_at.is_some_and(|ended| {
                    now.saturating_duration_since(ended) < Duration::from_secs(4)
                })
        })
    }

    pub fn note_call(&mut self, method: &str, took: Duration) {
        if took < STALL_CALL {
            return;
        }
        if cfg!(debug_assertions) {
            tracing::debug!(
                "{method} blocked the interface thread for {} ms",
                took.as_millis()
            );
        }
        self.stalls.push_front(HeldCall {
            method: method.to_owned(),
            took,
            at: Instant::now(),
        });
        self.stalls.truncate(STALLS);
    }

    pub fn stalls(&self) -> Vec<Stall> {
        let now = Instant::now();
        self.stalls
            .iter()
            .map(|held| Stall {
                method: held.method.clone(),
                ms: held.took.as_secs_f64() * 1000.0,
                ago: now.saturating_duration_since(held.at).as_secs_f64(),
            })
            .collect()
    }

    pub fn taskbar(&self) -> Taskbar {
        let running: Vec<&Record> = self
            .live
            .iter()
            .map(|live| &live.record)
            .filter(|record| !record.spec.quiet && !record.state.finished())
            .collect();
        let failed = self.recent_failure(Instant::now());
        let state = |normal| if failed { TaskbarState::Error } else { normal };
        if running.is_empty() {
            return Taskbar {
                state: state(TaskbarState::None),
                progress: None,
            };
        }
        let known: Vec<f32> = running
            .iter()
            .filter_map(|record| record.fraction)
            .collect();
        if known.is_empty() {
            return Taskbar {
                state: TaskbarState::Indeterminate,
                progress: None,
            };
        }
        let mean = known.iter().sum::<f32>() / known.len() as f32;
        Taskbar {
            state: state(TaskbarState::Normal),
            progress: Some(mean),
        }
    }

    pub fn owner_of(&self, id: TaskId) -> Option<Owner> {
        self.live
            .iter()
            .find(|live| live.record.id == id)
            .map(|live| live.record.spec.owner.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_visible_until_taskbar_linger_expires() {
        let mut hub = TaskHub::<()>::default();
        let failed = hub.track(Spec::new("test", "Failed"));
        hub.end(failed, State::Failed, Some("problem".into()));
        assert_eq!(hub.taskbar().state, TaskbarState::Error);
        let later = hub.track(Spec::new("test", "Done"));
        hub.end(later, State::Done, None);
        assert_eq!(
            hub.taskbar().state,
            TaskbarState::Error,
            "a success does not hide the failure"
        );
        hub.take_update().unwrap();
        hub.history
            .iter_mut()
            .find(|record| record.id == failed)
            .unwrap()
            .ended_at = Some(Instant::now() - Duration::from_secs(5));
        assert!(
            hub.take_update().is_some(),
            "expiry must clear the taskbar without another task"
        );
        assert_eq!(hub.taskbar().state, TaskbarState::None);
        assert!(hub.take_update().is_none());
    }

    #[test]
    fn external_task_cancellation_preserves_reason() {
        let mut hub = TaskHub::<()>::default();
        let job = hub.track(Spec::new("plugin.job", "Scatter"));
        hub.end(
            job,
            State::Cancelled,
            Some("Stopped with its plugin".into()),
        );
        let record = hub.history.iter().find(|record| record.id == job).unwrap();
        assert_eq!(record.state, State::Cancelled);
        assert_eq!(record.message.as_deref(), Some("Stopped with its plugin"));
        assert!(record.error.is_none(), "a stop is not a failure");
    }

    #[test]
    fn unchanged_reports_refresh_worker_heartbeat() {
        let mut hub = TaskHub::<()>::default();
        let id = hub.track(Spec::new("test", "Working"));
        let ctx = TaskContext::new(Arc::clone(&hub.live[0].shared));
        ctx.stage("Reading");
        hub.live[0].shared.report().heard = Some(Instant::now() - STALL);
        hub.collect();
        assert!(hub.record(id).unwrap().stalled(Instant::now()));
        let revision = hub.live[0].record.report_revision;
        ctx.stage("Reading");
        hub.collect();
        assert_eq!(hub.live[0].record.report_revision, revision);
        assert!(!hub.record(id).unwrap().stalled(Instant::now()));
    }

    #[test]
    fn silent_worker_triggers_stall_detection() {
        let mut hub = TaskHub::<()>::default();
        let id = hub.track(Spec::new("test", "Silent"));
        hub.live[0].record.started_at = Some(Instant::now() - STALL);
        assert!(hub.record(id).unwrap().stalled(Instant::now()));
    }

    #[test]
    fn external_non_finite_progress_stays_indeterminate() {
        let mut hub = TaskHub::<()>::default();
        let id = hub.track(Spec::new("test", "Unmeasured"));
        hub.report(id, Some(f32::NAN), None);
        hub.collect();
        assert_eq!(hub.taskbar().state, TaskbarState::Indeterminate);
    }

    #[test]
    fn cancellation_discards_unclaimed_result() {
        let mut hub = TaskHub::<()>::default();
        let mut task = hub.spawn(Spec::new("test", "Unclaimed"), |_: &TaskContext| Ok(42));
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if matches!(*task.slot.lock().unwrap(), Slot::Answered(_)) {
                break;
            }
            assert!(Instant::now() < until);
            asterune_platform::thread::yield_now();
        }
        assert!(hub.cancel(task.id()).stopping());
        assert!(task.take().unwrap().is_err());
    }
}
