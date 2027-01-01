use asterune_platform::time::{Duration, Instant};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use crate::instance::terrain::TerrainField;
use crate::instance::terrain::tiles::{Tile, TileKey};
use crate::instance::{InstanceComponent, InstanceId};
use crate::world::model::{EventLog, World};

const FRAME_BUDGET: Duration = Duration::from_millis(4);
const ATTEMPTS: u32 = 4;

pub type FieldEdit = Arc<dyn Fn(&mut TerrainField, &TerrainJobProgress) + Send + Sync>;

#[derive(Default)]
pub struct TerrainJobProgress {
    done: AtomicU32,
    cancelled: AtomicBool,
}

impl TerrainJobProgress {
    pub fn report(&self, done: f32) -> bool {
        self.done.store(done.to_bits(), Ordering::Relaxed);
        !self.cancelled.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerrainJobId(pub(crate) u64);

pub struct TerrainJobHandle {
    id: TerrainJobId,
    queue: Arc<Mutex<Vec<TerrainJobId>>>,
}

impl TerrainJobHandle {
    pub fn id(&self) -> TerrainJobId {
        self.id
    }
}

impl std::fmt::Debug for TerrainJobHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TerrainJobHandle").field(&self.id).finish()
    }
}

impl Drop for TerrainJobHandle {
    fn drop(&mut self) {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(self.id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainJobStatus {
    Running,
    Done,
    Cancelled,
}

impl TerrainJobStatus {
    pub fn enum_item(self) -> (&'static str, u32) {
        match self {
            Self::Running => ("Running", 0),
            Self::Done => ("Done", 1),
            Self::Cancelled => ("Cancelled", 2),
        }
    }
}

pub struct TerrainJob {
    pub terrain: InstanceId,
    pub status: TerrainJobStatus,
    edit: FieldEdit,
    progress: Arc<TerrainJobProgress>,
    attempts: u32,
    stage: Stage,
    released: bool,
}

impl TerrainJob {
    pub fn progress(&self) -> f64 {
        match &self.stage {
            Stage::Waiting => 0.0,
            Stage::Making(_) => {
                f64::from(f32::from_bits(self.progress.done.load(Ordering::Relaxed))) * 0.9
            }
            Stage::Writing { tiles, total } => {
                1.0 - 0.1 * tiles.len() as f64 / (*total).max(1) as f64
            }
            Stage::Ended => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainJobEvent {
    pub job: TerrainJobId,
    pub status: TerrainJobStatus,
}

type Tiles = VecDeque<(TileKey, Option<Tile>)>;

struct Made {
    from: TerrainField,
    tiles: Tiles,
}

enum Stage {
    Waiting,
    Making(Mutex<Receiver<Made>>),
    Writing { tiles: Tiles, total: usize },
    Ended,
}

#[derive(Default)]
pub(crate) struct TerrainJobs {
    next: u64,
    jobs: HashMap<TerrainJobId, TerrainJob>,
    running: Vec<TerrainJobId>,
    events: EventLog<TerrainJobEvent>,
    released: Arc<Mutex<Vec<TerrainJobId>>>,
}

fn make(field: &TerrainField, edit: &FieldEdit, progress: &Arc<TerrainJobProgress>) -> Stage {
    let (sender, receiver) = std::sync::mpsc::channel();
    let from = field.clone();
    let (edit, progress) = (Arc::clone(edit), Arc::clone(progress));
    rayon::spawn(move || {
        let mut made = from.clone();
        edit(&mut made, &progress);
        let tiles = made
            .differing_tiles(&from)
            .into_iter()
            .map(|key| (key, made.tile(&key)))
            .collect();
        let _ = sender.send(Made { from, tiles });
    });
    Stage::Making(Mutex::new(receiver))
}

impl World {
    pub fn start_terrain_edit(&mut self, terrain: InstanceId, edit: FieldEdit) -> TerrainJobId {
        let jobs = &mut self.terrain_jobs;
        jobs.next += 1;
        let id = TerrainJobId(jobs.next);
        jobs.jobs.insert(
            id,
            TerrainJob {
                terrain,
                status: TerrainJobStatus::Running,
                edit,
                progress: Arc::default(),
                attempts: 0,
                stage: Stage::Waiting,
                released: false,
            },
        );
        jobs.running.push(id);
        id
    }

    pub fn terrain_job(&self, id: TerrainJobId) -> Option<&TerrainJob> {
        self.terrain_jobs.jobs.get(&id)
    }

    pub fn cancel_terrain_job(&mut self, id: TerrainJobId) -> bool {
        self.end_terrain_job(id, TerrainJobStatus::Cancelled)
    }

    fn end_terrain_job(&mut self, id: TerrainJobId, status: TerrainJobStatus) -> bool {
        let jobs = &mut self.terrain_jobs;
        let Some(job) = jobs.jobs.get_mut(&id) else {
            return false;
        };
        if job.status != TerrainJobStatus::Running {
            return false;
        }
        job.status = status;
        job.stage = Stage::Ended;
        job.progress.cancelled.store(true, Ordering::Relaxed);
        jobs.events.push(TerrainJobEvent { job: id, status });
        if job.released {
            jobs.jobs.remove(&id);
        }
        jobs.running.retain(|running| *running != id);
        true
    }

    pub fn release_terrain_job(&mut self, id: TerrainJobId) {
        let jobs = &mut self.terrain_jobs;
        match jobs.jobs.get_mut(&id) {
            Some(job) if job.status == TerrainJobStatus::Running => job.released = true,
            _ => {
                jobs.jobs.remove(&id);
            }
        }
    }

    pub(crate) fn terrain_job_release_queue(&self) -> Arc<Mutex<Vec<TerrainJobId>>> {
        Arc::clone(&self.terrain_jobs.released)
    }

    pub fn terrain_job_handle(&self, id: TerrainJobId) -> TerrainJobHandle {
        TerrainJobHandle {
            id,
            queue: self.terrain_job_release_queue(),
        }
    }

    pub fn running_terrain_jobs(&self) -> usize {
        self.terrain_jobs.running.len()
    }

    pub fn terrain_job_events(&self) -> &EventLog<TerrainJobEvent> {
        &self.terrain_jobs.events
    }

    pub(crate) fn begin_frame_terrain_jobs(&mut self) {
        self.terrain_jobs.events.begin_frame();
    }

    pub fn step_terrain_jobs(&mut self) {
        let released = std::mem::take(
            &mut *self
                .terrain_jobs
                .released
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for id in released {
            self.release_terrain_job(id);
        }
        let began = Instant::now();
        let mut busy: Vec<InstanceId> = Vec::new();
        for id in self.terrain_jobs.running.clone() {
            if began.elapsed() >= FRAME_BUDGET {
                break;
            }
            let Some(terrain) = self.terrain_job(id).map(|job| job.terrain) else {
                continue;
            };
            if busy.contains(&terrain) {
                continue;
            }
            match self.run_terrain_job(id, began) {
                Some(status) => {
                    self.end_terrain_job(id, status);
                }
                None => busy.push(terrain),
            }
        }
    }

    fn run_terrain_job(&mut self, id: TerrainJobId, began: Instant) -> Option<TerrainJobStatus> {
        let World {
            terrain_jobs,
            data_model,
            ..
        } = self;
        let job = terrain_jobs.jobs.get_mut(&id)?;
        let Some(InstanceComponent::Terrain(terrain)) = data_model
            .instances
            .get_mut(job.terrain)
            .map(|node| &mut node.component)
        else {
            return Some(TerrainJobStatus::Cancelled);
        };
        let field = &mut terrain.field;
        if matches!(job.stage, Stage::Waiting) {
            job.attempts += 1;
            job.stage = make(field, &job.edit, &job.progress);
        }
        if let Stage::Making(receiver) = &mut job.stage {
            let receiver = receiver
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match receiver.try_recv() {
                Ok(Made { from, tiles }) => {
                    let moved_on = tiles
                        .iter()
                        .any(|(key, _)| field.tile(key) != from.tile(key));
                    if moved_on && job.attempts < ATTEMPTS {
                        job.stage = Stage::Waiting;
                        return None;
                    }
                    let total = tiles.len();
                    job.stage = Stage::Writing { tiles, total };
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return Some(TerrainJobStatus::Cancelled),
            }
        }
        let Stage::Writing { tiles, .. } = &mut job.stage else {
            return None;
        };
        while began.elapsed() < FRAME_BUDGET {
            let Some((key, tile)) = tiles.pop_front() else {
                break;
            };
            field.put(key, tile, None);
        }
        tiles.is_empty().then_some(TerrainJobStatus::Done)
    }

    pub fn settle_terrain_jobs(&mut self) {
        while !self.terrain_jobs.running.is_empty() {
            self.step_terrain_jobs();
            asterune_platform::thread::sleep(Duration::from_micros(200));
        }
    }
}
