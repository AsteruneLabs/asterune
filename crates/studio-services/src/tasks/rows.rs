use asterune_luau_contract::AstraType;
use serde::Serialize;

use super::TaskId;

/// Task location.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, AstraType)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Queued,
    Running,
    Cancelling,
    Committing,
    Done,
    Failed,
    Cancelled,
}

/// Task requester.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TaskOwner {
    Studio,
    Plugin { name: String },
    Agent { name: String },
}

/// One task, as the interface lists it.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    #[astra(id = "TaskId")]
    pub id: TaskId,
    /// Task type, such as `place.open` or `plugin.job`.
    pub kind: String,
    pub title: String,
    pub detail: Option<String>,
    pub icon: String,
    pub owner: TaskOwner,
    pub state: TaskState,
    /// Progress from 0 to 1, when available.
    pub progress: Option<f32>,
    /// Current task activity.
    pub stage: Option<String>,
    /// Completion message.
    pub message: Option<String>,
    pub error: Option<String>,
    pub error_detail: Option<String>,
    pub has_log: bool,
    /// Seconds since it started (or was queued).
    pub elapsed: f64,
    /// Seconds left, estimated, while it runs.
    pub eta: Option<f64>,
    /// Seconds since it ended.
    pub ago: Option<f64>,
    pub cancellable: bool,
    pub retry: bool,
    /// The title of the task it waits for.
    pub waiting_for: Option<String>,
    /// Running, but silent for a while.
    pub stalled: bool,
    /// A save: quitting waits for it.
    pub precious: bool,
    /// A path the task made, which Show reveals.
    pub reveal: Option<String>,
    pub place: Option<String>,
}

/// Studio taskbar progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, AstraType)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarState {
    None,
    Normal,
    Indeterminate,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct Taskbar {
    pub state: TaskbarState,
    /// The mean progress of what runs, when it can be told.
    pub progress: Option<f32>,
}

/// Every task the interface shows: live ones oldest first, then the
/// finished, newest first.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct Snapshot {
    pub live: Vec<TaskRow>,
    pub finished: Vec<TaskRow>,
    pub taskbar: Taskbar,
}

/// A host call that held the interface's thread long enough to drop frames.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct Stall {
    pub method: String,
    /// Time spent on the thread in milliseconds.
    pub ms: f64,
    /// Seconds since completion.
    pub ago: f64,
}

/// Result of requesting cancellation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub enum CancelOutcome {
    Requested,
    AlreadyCancelling,
    Absent,
    NotCancellable,
}

impl CancelOutcome {
    pub fn stopping(self) -> bool {
        matches!(self, Self::Requested | Self::AlreadyCancelling)
    }
}

/// A finished task's error in full, and its log, for Details.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct TaskDetail {
    pub title: String,
    pub error: Option<String>,
    pub error_detail: Option<String>,
    pub log: Vec<String>,
}

/// Work quitting now would interrupt.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub struct Unfinished {
    #[astra(id = "TaskId")]
    pub id: TaskId,
    pub title: String,
    pub precious: bool,
    /// A save, or work that has begun writing files.
    pub must_finish: bool,
    pub progress: Option<f32>,
}

/// A task's id, as a reply or a request field reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, AstraType)]
#[serde(transparent)]
#[astra(id = "TaskId")]
pub struct TaskRef(pub TaskId);

/// The person cancelled a job the interface runs (a plugin's).
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub struct CancelRequest {
    #[astra(id = "TaskId")]
    pub id: TaskId,
}
