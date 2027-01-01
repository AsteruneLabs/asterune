use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::Deserialize;
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;
use crate::tasks::{
    self, CancelOutcome, CancelRequest, Commit, Owner, Snapshot, Spec, Stall, State, TaskContext,
    TaskDetail, TaskError, TaskRef, Unfinished,
};

pub(super) enum Begun<A> {
    Done(A),
    Pending(tasks::TaskId),
}

impl StudioHost {
    pub(super) fn pump_tasks(&self) {
        tasks::pump(self, &self.tasks, tasks::COMMIT_BUDGET);
        self.pump_lineage();
        let (update, cancels) = {
            let mut hub = self.tasks.borrow_mut();
            (hub.take_update(), hub.take_cancel_requests())
        };
        if let Some(update) = update {
            let mut event = asterune_luau_contract::encode_reply(&update);
            event["kind"] = json!("tasks");
            self.push(event);
        }
        for id in cancels {
            if self.is_loading_task(id) {
                self.cancel_load();
            } else {
                let mut event = asterune_luau_contract::encode_reply(&CancelRequest { id });
                event["kind"] = json!("taskCancel");
                self.push(event);
            }
        }
    }

    pub(super) fn task_owner(&self) -> Owner {
        if let Some(owner) = self.task_owner_override.borrow().clone() {
            return owner;
        }
        match self.agent_caller() {
            Some(name) => Owner::Agent(name),
            None => Owner::Studio,
        }
    }

    pub(super) fn toast(&self, tone: &str, source: (&str, &str), title: &str, text: &str) {
        self.push(json!({
            "kind": "toast",
            "tone": tone,
            "title": title,
            "text": text,
            "source": { "kind": "studio", "label": source.0, "icon": source.1 },
        }));
    }

    pub(super) fn task(&self, kind: &str, title: String) -> Spec {
        Spec::new(kind, title).owner(self.task_owner())
    }

    pub(crate) fn run_task<T, W, S, C>(&self, spec: Spec, start: S, commit: C) -> tasks::TaskId
    where
        T: Send + 'static,
        W: FnOnce(&TaskContext) -> Result<T, TaskError> + Send + 'static,
        S: FnOnce(&StudioHost) -> Result<W, TaskError> + 'static,
        C: FnOnce(&StudioHost, T) -> Result<Commit<StudioHost>, TaskError> + 'static,
    {
        let spec = spec.owner(self.task_owner());
        self.tasks.borrow_mut().run(spec, start, commit)
    }

    pub(super) fn run_document_task<T, W, S, C>(
        &self,
        spec: Spec,
        start: S,
        commit: C,
    ) -> tasks::TaskId
    where
        T: Send + 'static,
        W: FnOnce(&TaskContext) -> Result<T, TaskError> + Send + 'static,
        S: FnOnce(&StudioHost) -> Result<W, TaskError> + 'static,
        C: FnOnce(&StudioHost, T) -> Result<Commit<StudioHost>, TaskError> + 'static,
    {
        self.run_document_task_waiting(
            spec,
            move |host| {
                let work = start(host)?;
                Ok(move |context: TaskContext| std::future::ready(work(&context)))
            },
            commit,
        )
    }

    pub(super) fn run_document_task_waiting<T, W, F, S, C>(
        &self,
        mut spec: Spec,
        start: S,
        commit: C,
    ) -> tasks::TaskId
    where
        T: Send + 'static,
        W: FnOnce(TaskContext) -> F + Send + 'static,
        F: Future<Output = Result<T, TaskError>> + 'static,
        S: FnOnce(&StudioHost) -> Result<W, TaskError> + 'static,
        C: FnOnce(&StudioHost, T) -> Result<Commit<StudioHost>, TaskError> + 'static,
    {
        let project = self.project.borrow();
        let document = project.document().load_token();
        spec.document = Some(document);
        spec.place = project.scene_key().map(str::to_owned);
        drop(project);
        self.tasks.borrow_mut().run_waiting(
            spec,
            move |host| {
                host.check_task_document(document)?;
                start(host)
            },
            move |host, output| {
                host.check_task_document(document)?;
                commit(host, output)
            },
        )
    }

    fn check_task_document(&self, token: u64) -> Result<(), TaskError> {
        if self.project.borrow().document().load_token() != token {
            return Err(tr!("tasks.errors.place_changed").into());
        }
        Ok(())
    }

    pub(super) fn require_task_resource(&self, claim: &str) -> Result<(), String> {
        if self.tasks.borrow().busy(claim) {
            return Err(tr!("tasks.errors.files_busy"));
        }
        Ok(())
    }

    pub(super) fn now_or_in_background<T, A, W, F>(
        &self,
        background: bool,
        spec: Spec,
        work: W,
        finish: F,
    ) -> Result<Begun<A>, String>
    where
        T: Send + 'static,
        W: FnOnce(&TaskContext) -> Result<T, TaskError> + Send + 'static,
        F: FnOnce(&StudioHost, T) -> Result<(A, Commit<StudioHost>), TaskError> + 'static,
    {
        if !background {
            let done = work(&TaskContext::detached()).map_err(TaskError::into_message)?;
            return finish(self, done)
                .map(|(answer, _)| Begun::Done(answer))
                .map_err(TaskError::into_message);
        }
        let task = self.tasks.borrow_mut().run(
            spec,
            move |_: &StudioHost| Ok(work),
            move |host: &StudioHost, done: T| finish(host, done).map(|(_, commit)| commit),
        );
        Ok(Begun::Pending(task))
    }

    fn invoke_retry(
        &self,
        method: &str,
        payload: &Value,
        owner: Owner,
    ) -> Result<Value, HostFailure> {
        struct Restore<'a>(&'a std::cell::RefCell<Option<Owner>>, Option<Owner>);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.replace(self.1.take());
            }
        }
        let _restore = Restore(
            &self.task_owner_override,
            self.task_owner_override.replace(Some(owner)),
        );
        asterune_engine::HostBridge::invoke(self, method, payload)
    }
}

#[derive(Deserialize, AstraType)]
struct ById {
    id: TaskRef,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Clear {
    #[serde(default)]
    keep_failed: bool,
}

/// A job the interface runs (a plugin's), shown with the rest.
#[derive(Deserialize, AstraType)]
struct Track {
    title: String,
    detail: Option<String>,
    plugin: Option<String>,
    cancellable: Option<bool>,
}

#[derive(Deserialize, AstraType)]
struct Report {
    id: TaskRef,
    progress: Option<f32>,
    stage: Option<String>,
}

/// Final status of a UI job.
#[derive(Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
enum Ending {
    Done,
    Failed,
    Cancelled,
}

#[derive(Deserialize, AstraType)]
struct End {
    id: TaskRef,
    state: Ending,
    message: Option<String>,
}

fn no_such_task() -> HostFailure {
    HostFailure::new("noSuchTask", tr!("tasks.errors.no_such_task"))
}

pub(crate) static TASKS: Domain<StudioHost, HostFailure> = Domain {
    name: "Tasks",
    doc: "Tracks background tasks and plugin jobs. Supports cancellation, retries and removal.",
    source: "crates/studio/src/host/tasks.rs",
    codes: &[
        "noSuchTask",
        "cannotRetry",
        "nothingToShow",
        "sceneChanged",
        "malformed",
    ],
    operations: &[
        operation!("tasks.list" => "list", "Every task, and what the taskbar shows.", () => Snapshot,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.tasks.borrow().snapshot()), HostFailure::malformed),
        operation!("tasks.detail" => "detail", "A task's error in full and its log, for Details.", ById => TaskDetail,
            |host: &StudioHost, request: ById| {
                let record = host.tasks.borrow().record(request.id.0).ok_or_else(no_such_task)?;
                Ok::<_, HostFailure>(TaskDetail {
                    title: record.spec.title,
                    error: record.error,
                    error_detail: record.error_detail,
                    log: record.log,
                })
            }, HostFailure::malformed),
        operation!("tasks.cancel" => "cancel", "Requests cancellation of the task.", ById => CancelOutcome,
            |host: &StudioHost, request: ById| Ok::<_, HostFailure>(host.tasks.borrow_mut().cancel(request.id.0)), HostFailure::malformed),
        operation!("tasks.cancelAll" => "cancelAll", "Requests cancellation of all tasks except saves and returns the number of requests.", () => usize,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.tasks.borrow_mut().cancel_all()), HostFailure::malformed),
        operation!("tasks.retry" => "retry", "Runs a failed or cancelled task again: what its call answers.", ById => Value,
            |host: &StudioHost, request: ById| host.retry_task(request.id.0), HostFailure::malformed),
        operation!("tasks.dismiss" => "dismiss", "Forgets a finished task.", ById => Nothing,
            |host: &StudioHost, request: ById| {
                host.tasks.borrow_mut().dismiss(request.id.0);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("tasks.clear" => "clear", "Forgets finished tasks.", Clear => Nothing,
            |host: &StudioHost, request: Clear| {
                host.tasks.borrow_mut().clear_finished(request.keep_failed);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("tasks.reveal" => "reveal", "Shows what a task made, in the file manager.", ById => Nothing,
            |host: &StudioHost, request: ById| {
                let record = host.tasks.borrow().record(request.id.0).ok_or_else(no_such_task)?;
                let path = record
                    .reveal
                    .ok_or_else(|| HostFailure::new("nothingToShow", tr!("tasks.errors.nothing_to_show")))?;
                super::reveal(&path).map_err(|error| HostFailure::from(error.to_string()))?;
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("tasks.unfinished" => "unfinished", "Lists operations that quitting would interrupt.", () => Vec<Unfinished>,
            |host: &StudioHost, (): ()| {
                let hub = host.tasks.borrow();
                Ok::<_, HostFailure>(hub
                    .unfinished()
                    .into_iter()
                    .map(|record| Unfinished {
                        id: record.id,
                        title: record.spec.title.clone(),
                        precious: record.spec.precious,
                        must_finish: record.must_finish(),
                        progress: record.fraction,
                    })
                    .collect())
            }, HostFailure::malformed),
        operation!("tasks.stalls" => "stalls", "Host calls that held the interface long enough to drop frames, newest first.", () => Vec<Stall>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.tasks.borrow().stalls()), HostFailure::malformed),
        operation!("tasks.track" => "track", "A job the interface runs, shown as a task: its id.", Track => TaskRef,
            |host: &StudioHost, request: Track| {
                let owner = match request.plugin {
                    Some(plugin) => Owner::Plugin(plugin),
                    None => host.task_owner(),
                };
                let mut spec = Spec::new("plugin.job", request.title).icon("toolbox").owner(owner);
                if let Some(detail) = request.detail {
                    spec = spec.detail(detail);
                }
                if request.cancellable == Some(false) {
                    spec = spec.uncancellable();
                }
                Ok::<_, HostFailure>(TaskRef(host.tasks.borrow_mut().track(spec)))
            }, HostFailure::malformed),
        operation!("tasks.report" => "report", "Reports progress for a UI job.", Report => Nothing,
            |host: &StudioHost, request: Report| {
                host.tasks.borrow_mut().report(request.id.0, request.progress, request.stage);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("tasks.end" => "finish", "Reports completion of a UI job.", End => Nothing,
            |host: &StudioHost, request: End| {
                let state = match request.state {
                    Ending::Done => State::Done,
                    Ending::Failed => State::Failed,
                    Ending::Cancelled => State::Cancelled,
                };
                host.tasks.borrow_mut().end(request.id.0, state, request.message);
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
    ],
    events: &[
        Event {
            wire: "tasks",
            client: "onSnapshot",
            doc: "The list changed (at most every so often for progress alone).",
            payload: shape_of::<Snapshot>,
        },
        Event {
            wire: "taskCancel",
            client: "onCancelRequested",
            doc: "The person cancelled a job the interface runs.",
            payload: shape_of::<CancelRequest>,
        },
    ],
};

impl StudioHost {
    fn retry_task(&self, id: tasks::TaskId) -> Result<Value, HostFailure> {
        let record = self.tasks.borrow().record(id).ok_or_else(no_such_task)?;
        let cannot = || HostFailure::new("cannotRetry", tr!("tasks.errors.cannot_retry"));
        if !matches!(record.state, State::Failed | State::Cancelled) {
            return Err(cannot());
        }
        if let Some(token) = record.spec.document {
            self.check_task_document(token)
                .map_err(|error| HostFailure::new("sceneChanged", error.into_message()))?;
        }
        let (method, again) = record.spec.retry.ok_or_else(cannot)?;
        let task = self.invoke_retry(&method, &again, record.spec.owner)?;
        self.tasks.borrow_mut().dismiss(id);
        Ok(task)
    }
}
