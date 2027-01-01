mod context;
mod hub;
mod pool;
mod rows;
#[cfg(test)]
mod tests;

pub use context::{Cancel, TaskContext, current_cancel, current_cancelled, current_context};
pub use hub::{COMMIT_BUDGET, Commit, Record, Spawned, State, TaskHub, pump};
pub use pool::configure as configure_workers;
pub use rows::{
    CancelOutcome, CancelRequest, Snapshot, Stall, TaskDetail, TaskOwner, TaskRef, TaskRow,
    TaskState, Taskbar, TaskbarState, Unfinished,
};

pub type TaskId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    Studio,
    Plugin(String),
    Agent(String),
}

impl Owner {
    fn describe(&self) -> TaskOwner {
        match self {
            Owner::Studio => TaskOwner::Studio,
            Owner::Plugin(name) => TaskOwner::Plugin { name: name.clone() },
            Owner::Agent(name) => TaskOwner::Agent { name: name.clone() },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Compute,
    Blocking,
}

#[derive(Debug)]
pub enum TaskError {
    Cancelled,
    Failed {
        message: String,
        detail: Option<String>,
    },
}

impl TaskError {
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
            detail: None,
        }
    }
}

impl TaskError {
    pub fn into_message(self) -> String {
        match self {
            Self::Cancelled => crate::i18n::tr!("tasks.states.cancelled"),
            Self::Failed { message, .. } => message,
        }
    }
}

impl From<String> for TaskError {
    fn from(message: String) -> Self {
        Self::failed(message)
    }
}

impl From<&str> for TaskError {
    fn from(message: &str) -> Self {
        Self::failed(message)
    }
}

impl From<anyhow::Error> for TaskError {
    fn from(error: anyhow::Error) -> Self {
        let message = error.to_string();
        let full = format!("{error:#}");
        Self::Failed {
            detail: (full != message).then_some(full),
            message,
        }
    }
}

impl From<std::io::Error> for TaskError {
    fn from(error: std::io::Error) -> Self {
        Self::failed(error.to_string())
    }
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub kind: String,
    pub title: String,
    pub detail: Option<String>,
    pub icon: String,
    pub owner: Owner,
    pub claims: Vec<String>,
    pub cancellable: bool,
    pub mode: Mode,
    pub quiet: bool,
    pub supersede: Option<String>,
    pub writes: bool,
    pub precious: bool,
    pub place: Option<String>,
    pub document: Option<u64>,
    pub retry: Option<(String, serde_json::Value)>,
}

impl Spec {
    pub fn new(kind: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            title: title.into(),
            detail: None,
            icon: "clock".to_owned(),
            owner: Owner::Studio,
            claims: Vec::new(),
            cancellable: true,
            mode: Mode::Compute,
            quiet: false,
            supersede: None,
            writes: false,
            precious: false,
            place: None,
            document: None,
            retry: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = icon.into();
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn owner(mut self, owner: Owner) -> Self {
        self.owner = owner;
        self
    }

    pub fn claim(mut self, claim: impl Into<String>) -> Self {
        self.claims.push(claim.into());
        self
    }

    pub fn blocking(mut self) -> Self {
        self.mode = Mode::Blocking;
        self
    }

    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    pub fn supersede(mut self, key: impl Into<String>) -> Self {
        self.supersede = Some(key.into());
        self
    }

    pub fn writes(mut self) -> Self {
        self.writes = true;
        self
    }

    pub fn precious(mut self) -> Self {
        self.precious = true;
        self.writes = true;
        self
    }

    pub fn uncancellable(mut self) -> Self {
        self.cancellable = false;
        self
    }

    pub fn place(mut self, key: Option<&str>) -> Self {
        self.place = key.map(str::to_owned);
        self
    }

    pub fn retry(mut self, method: impl Into<String>, payload: &serde_json::Value) -> Self {
        self.retry = Some((method.into(), payload.clone()));
        self
    }
}
