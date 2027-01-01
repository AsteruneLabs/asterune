use asterune_platform::time::Duration;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use glam::Vec3;

use crate::world::model::{EventLog, World};
use crate::world::navigation::{
    NavAgent, NavResult, NavStatus, NavWaypoint, find_path, first_blocked, is_available,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathId(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathRequestId(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathRequestStatus {
    Pending,
    Done,
    Cancelled,
}

impl PathRequestStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Done => "Done",
            Self::Cancelled => "Cancelled",
        }
    }
}

pub struct Path {
    pub agent: NavAgent,
    pub status: NavStatus,
    pub waypoints: Vec<NavWaypoint>,
    pub finish: Vec3,
    pub progress: usize,
    pub blocked: Option<usize>,
    pub auto_replan: bool,
    pub watch_blocking: bool,
    request: Option<PathRequestId>,
    checked: Option<(usize, u64, u64, Option<(u64, u64)>)>,
    since_check: f32,
    released: bool,
}

impl Path {
    fn new(agent: NavAgent) -> Self {
        Self {
            agent,
            status: NavStatus::NoPath,
            waypoints: Vec::new(),
            finish: Vec3::ZERO,
            progress: 1,
            blocked: None,
            auto_replan: false,
            watch_blocking: false,
            request: None,
            checked: None,
            since_check: 0.0,
            released: false,
        }
    }

    pub fn request(&self) -> Option<PathRequestId> {
        self.request
    }

    fn watched(&self) -> bool {
        !self.released
            && self.status == NavStatus::Success
            && self.waypoints.len() >= 2
            && (self.auto_replan || self.watch_blocking)
    }
}

pub struct PathRequest {
    pub path: PathId,
    pub status: PathRequestStatus,
    pub result: Option<NavStatus>,
    cancel: Arc<AtomicBool>,
    released: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEventKind {
    Completed {
        request: PathRequestId,
        status: NavStatus,
        replanned: Option<bool>,
    },
    Cancelled {
        request: PathRequestId,
    },
    Blocked(usize),
    Unblocked(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathEvent {
    pub path: PathId,
    pub kind: PathEventKind,
}

#[derive(Clone, Copy, Debug)]
#[doc(hidden)]
pub enum PathHandle {
    Path(PathId),
    Request(PathRequestId),
}

struct Job {
    path: PathId,
    request: PathRequestId,
    receiver: Mutex<Receiver<NavResult>>,
    ready: Option<NavResult>,
    replan_from: Option<usize>,
}

#[derive(Default)]
pub(crate) struct Paths {
    next: u64,
    paths: HashMap<PathId, Path>,
    requests: HashMap<PathRequestId, PathRequest>,
    running: Vec<Job>,
    waited: Duration,
    events: EventLog<PathEvent>,
    released: Arc<Mutex<Vec<PathHandle>>>,
}

fn receiver(job: &mut Job) -> &mut Receiver<NavResult> {
    job.receiver
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const INLINE_BUDGET: Duration = Duration::from_millis(4);

const CHECK_INTERVAL: f32 = 0.2;

impl World {
    pub fn create_path(&mut self, agent: NavAgent) -> PathId {
        self.paths.next += 1;
        let id = PathId(self.paths.next);
        self.paths.paths.insert(id, Path::new(agent));
        id
    }

    pub fn path(&self, id: PathId) -> Option<&Path> {
        self.paths.paths.get(&id)
    }

    pub fn path_request(&self, id: PathRequestId) -> Option<&PathRequest> {
        self.paths.requests.get(&id)
    }

    pub fn set_path_progress(&mut self, id: PathId, progress: usize) {
        if let Some(path) = self.paths.paths.get_mut(&id) {
            let progress = progress.clamp(1, path.waypoints.len().max(1));
            if path.progress != progress {
                path.progress = progress;
                path.checked = None;
            }
        }
    }

    pub fn set_path_auto_replan(&mut self, id: PathId, on: bool) {
        if let Some(path) = self.paths.paths.get_mut(&id) {
            path.auto_replan = on;
        }
    }

    pub fn watch_path_blocking(&mut self, id: PathId) {
        if let Some(path) = self.paths.paths.get_mut(&id) {
            path.watch_blocking = true;
        }
    }

    pub fn compute_path(&mut self, id: PathId, start: Vec3, finish: Vec3) -> Option<PathRequestId> {
        self.start_path_request(id, start, finish, None)
    }

    pub fn replan_path(&mut self, id: PathId, from: Option<Vec3>) -> Option<PathRequestId> {
        let path = self.paths.paths.get(&id)?;
        if path.waypoints.is_empty() {
            return None;
        }
        let index = path.progress.clamp(1, path.waypoints.len());
        let start = from.unwrap_or(path.waypoints[index - 1].position);
        let finish = path.finish;
        self.start_path_request(id, start, finish, Some(index))
    }

    fn start_path_request(
        &mut self,
        id: PathId,
        start: Vec3,
        finish: Vec3,
        replan_from: Option<usize>,
    ) -> Option<PathRequestId> {
        if !is_available() {
            return None;
        }
        let previous = self.paths.paths.get_mut(&id)?.request.take();
        if let Some(previous) = previous {
            self.cancel_path_request(previous);
        }
        let agent = {
            let path = self.paths.paths.get_mut(&id)?;
            if replan_from.is_none() {
                path.finish = finish;
            }
            path.agent.clone()
        };
        let snapshot = self.navigation_snapshot(!agent.costs.is_empty());
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = std::sync::mpsc::channel();
        {
            let cancel = Arc::clone(&cancel);
            rayon::spawn(move || {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let _ = sender.send(find_path(&snapshot, start, finish, &agent));
            });
        }
        self.paths.next += 1;
        let request = PathRequestId(self.paths.next);
        self.paths.requests.insert(
            request,
            PathRequest {
                path: id,
                status: PathRequestStatus::Pending,
                result: None,
                cancel,
                released: false,
            },
        );
        if let Some(path) = self.paths.paths.get_mut(&id) {
            path.request = Some(request);
        }
        self.paths.running.push(Job {
            path: id,
            request,
            receiver: Mutex::new(receiver),
            ready: None,
            replan_from,
        });
        Some(request)
    }

    pub fn cancel_path_request(&mut self, id: PathRequestId) -> bool {
        let Some(request) = self.paths.requests.get_mut(&id) else {
            return false;
        };
        if request.status != PathRequestStatus::Pending {
            return false;
        }
        request.cancel.store(true, Ordering::Relaxed);
        request.status = PathRequestStatus::Cancelled;
        let path = request.path;
        if request.released {
            self.paths.requests.remove(&id);
        }
        self.paths.running.retain(|job| job.request != id);
        self.paths.events.push(PathEvent {
            path,
            kind: PathEventKind::Cancelled { request: id },
        });
        true
    }

    pub fn wait_for_path_request(&mut self, id: PathRequestId) -> bool {
        let left = INLINE_BUDGET.saturating_sub(self.paths.waited);
        if left.is_zero() {
            return false;
        }
        let began = asterune_platform::time::Instant::now();
        let Some(job) = self.paths.running.iter_mut().find(|job| job.request == id) else {
            return false;
        };
        job.ready = receiver(job).recv_timeout(left).ok();
        let arrived = job.ready.is_some();
        self.paths.waited += began.elapsed();
        arrived
    }

    pub fn running_path_searches(&self) -> usize {
        self.paths.running.len()
    }

    pub fn path_count(&self) -> usize {
        self.paths.paths.len()
    }

    pub fn path_request_count(&self) -> usize {
        self.paths.requests.len()
    }

    pub fn release_path(&mut self, id: PathId) {
        if let Some(path) = self.paths.paths.get_mut(&id) {
            path.released = true;
        }
    }

    pub fn release_path_request(&mut self, id: PathRequestId) {
        match self.paths.requests.get_mut(&id) {
            Some(request) if request.status == PathRequestStatus::Pending => {
                request.released = true;
            }
            _ => {
                self.paths.requests.remove(&id);
            }
        }
    }

    #[doc(hidden)]
    pub fn path_release_queue(&self) -> Arc<Mutex<Vec<PathHandle>>> {
        Arc::clone(&self.paths.released)
    }

    pub fn path_events(&self) -> &EventLog<PathEvent> {
        &self.paths.events
    }

    pub(crate) fn begin_frame_paths(&mut self) {
        self.paths.events.begin_frame();
    }

    pub fn step_paths(&mut self, dt: f32) {
        if !is_available() {
            return;
        }
        let released = std::mem::take(
            &mut *self
                .paths
                .released
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for handle in released {
            match handle {
                PathHandle::Path(id) => self.release_path(id),
                PathHandle::Request(id) => self.release_path_request(id),
            }
        }
        if dt > 0.0 {
            self.paths.waited = Duration::ZERO;
        }
        if self.paths.running.is_empty() && self.paths.paths.is_empty() {
            return;
        }
        let mut finished = Vec::new();
        let mut index = 0;
        while index < self.paths.running.len() {
            let job = &mut self.paths.running[index];
            if let Some(result) = job.ready.take() {
                finished.push((self.paths.running.swap_remove(index), result));
                continue;
            }
            match receiver(job).try_recv() {
                Ok(result) => finished.push((self.paths.running.swap_remove(index), result)),
                Err(TryRecvError::Disconnected) => finished.push((
                    self.paths.running.swap_remove(index),
                    NavResult {
                        status: NavStatus::NoPath,
                        waypoints: Vec::new(),
                    },
                )),
                Err(TryRecvError::Empty) => index += 1,
            }
        }
        for (job, result) in finished {
            self.complete_path_job(job, result);
        }
        self.watch_paths(dt);
    }

    fn complete_path_job(&mut self, job: Job, result: NavResult) {
        let Some(request) = self.paths.requests.get_mut(&job.request) else {
            return;
        };
        if request.status != PathRequestStatus::Pending {
            return;
        }
        let status = result.status;
        request.status = PathRequestStatus::Done;
        request.result = Some(status);
        if request.released {
            self.paths.requests.remove(&job.request);
        }
        let replanned = self.paths.paths.get_mut(&job.path).map(|path| {
            path.checked = None;
            match job.replan_from {
                Some(from) if status == NavStatus::Success => {
                    path.waypoints.truncate(from.saturating_sub(1));
                    path.waypoints.extend(result.waypoints);
                    path.progress = from.max(1);
                    path.blocked = None;
                    true
                }
                Some(_) => false,
                None => {
                    path.status = status;
                    path.waypoints = result.waypoints;
                    path.progress = 1;
                    path.blocked = None;
                    false
                }
            }
        });
        self.paths.events.push(PathEvent {
            path: job.path,
            kind: PathEventKind::Completed {
                request: job.request,
                status,
                replanned: job.replan_from.and(replanned),
            },
        });
    }

    fn watch_paths(&mut self, dt: f32) {
        let Paths {
            paths,
            requests,
            running,
            ..
        } = &mut self.paths;
        paths.retain(|id, path| !path.released || running.iter().any(|job| job.path == *id));
        let mut due: Vec<PathId> = Vec::new();
        for (id, path) in paths.iter_mut() {
            if !path.watched() {
                continue;
            }
            path.since_check += dt;
            if path.since_check < CHECK_INTERVAL && path.checked.is_some() {
                continue;
            }
            path.since_check = 0.0;
            let busy = path.request.is_some_and(|request| {
                requests
                    .get(&request)
                    .is_some_and(|request| request.status == PathRequestStatus::Pending)
            });
            if !busy {
                due.push(*id);
            }
        }
        if due.is_empty() {
            return;
        }
        due.sort_unstable();
        let colliders = self.primitive_colliders();
        let key = (
            Arc::as_ptr(&colliders) as usize,
            self.primitive_collider_version(),
            self.instances().global_mutation_revision(),
            self.ground().map(|ground| ground.version()),
        );
        let mut snapshot = None;
        for id in due {
            if self
                .paths
                .paths
                .get(&id)
                .is_none_or(|path| path.checked == Some(key))
            {
                continue;
            }
            let snapshot = snapshot.get_or_insert_with(|| self.navigation_snapshot(false));
            let Some(path) = self.paths.paths.get_mut(&id) else {
                continue;
            };
            path.checked = Some(key);
            let from = path.progress.saturating_sub(1);
            let blocked = first_blocked(snapshot, &path.agent, &path.waypoints, from);
            let previous = std::mem::replace(&mut path.blocked, blocked);
            let auto_replan = path.auto_replan;
            match (previous, blocked) {
                (_, Some(index)) if previous != Some(index) => {
                    self.paths.events.push(PathEvent {
                        path: id,
                        kind: PathEventKind::Blocked(index),
                    });
                    if auto_replan {
                        self.replan_path(id, None);
                    }
                }
                (Some(index), None) => self.paths.events.push(PathEvent {
                    path: id,
                    kind: PathEventKind::Unblocked(index),
                }),
                _ => {}
            }
        }
    }

    pub fn settle_paths(&mut self) -> bool {
        if self.paths.running.is_empty() {
            return false;
        }
        for job in &mut self.paths.running {
            if job.ready.is_none() {
                job.ready = receiver(job).recv().ok();
            }
        }
        self.step_paths(0.0);
        true
    }
}
