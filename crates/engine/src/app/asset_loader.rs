mod refine;
pub(crate) mod sources;

use asterune_platform::time::{Duration, Instant};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use asterune_game_core::assets;

use super::gpu_slot::GpuSlot;

use crate::mesh::Vertex;
use crate::render::mip_chain::MipContent;
use crate::{http, render};

const UPLOAD_BYTES_PER_FRAME: usize = 4 * 1024 * 1024;
const UPLOAD_TIME_PER_FRAME: Duration = Duration::from_micros(750);
const MAX_RETAINED_BYTES: usize = 32 * 1024 * 1024;
const IDLE_FRAMES: u64 = 600;
const DECODED_IDLE_FRAMES: u64 = 30;
const WORK_HERE: Duration = Duration::from_millis(4);
const RETRY_BASE: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum AssetKind {
    Decal,
    MeshTexture,
    WornTexture(MipContent),
    StandIn,
    Particle,
    Mesh,
    SkyFace,
    ColorLut,
    LightCookie,
    LightProfile,
    Environment,
    HighClouds,
    FogDensity,
    Derived,
}

pub(crate) enum Decoded {
    Pixels {
        rgba: Vec<u8>,
        size: u32,
    },
    Image(std::sync::Arc<image::RgbaImage>),
    Mips(Vec<std::sync::Arc<image::RgbaImage>>),
    Staged(render::StagedTexture),
    Compressed(std::sync::Arc<render::compressed::CompressedTexture>),
    Mesh {
        vertices: Vec<Vertex>,
        indices: Vec<u32>,
        lods: render::LodIndices,
    },
    Lut(crate::render::ColorLut),
    Environment(std::sync::Arc<image::Rgb32FImage>),
    CubeFaces {
        side: u32,
        faces: Vec<Vec<u16>>,
    },
    Volume(asterune_texture::volume::DensityVolume),
}

impl Decoded {
    pub(crate) fn made(image: Arc<image::RgbaImage>, content: MipContent) -> Self {
        use render::compressed::{CompressedTexture, Effort};
        let levels = render::mip_chain::full_chain(image, content);
        match CompressedTexture::encode(&levels, Effort::Quick) {
            Some(texture) => Self::Compressed(Arc::new(texture)),
            None => Self::Mips(levels),
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        match self {
            Self::Pixels { rgba, .. } => rgba.len(),
            Self::Image(image) => image.as_raw().len(),
            Self::Mips(levels) => levels.iter().map(|level| level.as_raw().len()).sum(),
            Self::Staged(texture) => texture.bytes(),
            Self::Compressed(texture) => texture.bytes(),
            Self::Mesh {
                vertices,
                indices,
                lods,
            } => vertices.len() * std::mem::size_of::<Vertex>() + indices.len() * 4 + lods.bytes(),
            Self::Lut(lut) => lut.entries.len() * 12,
            Self::Environment(map) => map.as_raw().len() * 4,
            Self::CubeFaces { faces, .. } => faces.iter().map(|face| face.len() * 2).sum(),
            Self::Volume(volume) => volume.density.len(),
        }
    }
}

pub(crate) enum Fetch<'a> {
    Pending,
    Ready(&'a Decoded),
    Failed,
}

#[derive(Debug)]
pub(crate) struct LoadError {
    pub message: String,
    pub transient: bool,
    pub later: Option<u64>,
}

struct Ready {
    decoded: Decoded,
    last_used: u64,
}

struct Failure {
    until: Option<Instant>,
    attempts: u32,
    message: String,
}

type Key = (AssetKind, String);
pub(crate) type Derivation = Box<dyn FnOnce() -> Result<Decoded, LoadError> + Send>;
enum Job {
    Load(Key, u64),
    Derive(Key, u64, Derivation, Option<bool>),
}
type Answer = (Key, u64, Result<Decoded, LoadError>);

impl Job {
    fn run(self) -> Answer {
        match self {
            Self::Load(key, epoch) => {
                let result = load(key.0, &key.1);
                (key, epoch, result)
            }
            Self::Derive(key, epoch, derive, _) => (key, epoch, derive()),
        }
    }

    fn key(&self) -> &Key {
        let (Self::Load(key, _) | Self::Derive(key, ..)) = self;
        key
    }

    fn texture(&self) -> Option<bool> {
        match self {
            Self::Load(..) => None,
            Self::Derive(.., srgb) => *srgb,
        }
    }
}

fn hand_over(
    mut answer: Answer,
    texture: Option<bool>,
    gpu: &GpuSlot,
    sender: &mpsc::Sender<Answer>,
) -> bool {
    let gpu = gpu.read();
    if let (Some(srgb), Some(gpu), Ok(Decoded::Mips(levels))) = (texture, &*gpu, &answer.2)
        && let Some(staged) = render::StagedTexture::new(&gpu.device, levels, srgb, &answer.0.1)
    {
        answer.2 = Ok(Decoded::Staged(staged));
    }
    sender.send(answer).is_ok()
}

#[derive(Default)]
struct Lane {
    loads: VecDeque<Job>,
    derived: VecDeque<Job>,
}

impl Lane {
    fn push(&mut self, job: Job) {
        match job {
            Job::Derive(..) => self.derived.push_back(job),
            Job::Load(..) => self.loads.push_back(job),
        }
    }

    fn pop(&mut self) -> Option<Job> {
        self.derived.pop_front().or_else(|| self.loads.pop_front())
    }

    fn pop_ready(&mut self) -> Option<Job> {
        if let Some(job) = self.derived.pop_front() {
            return Some(job);
        }
        let ready = |job: &Job| !sources::arriving(&job.key().1);
        let at = self.loads.iter().position(ready)?;
        self.loads.remove(at)
    }

    fn remove(&mut self, key: &Key) -> Option<Job> {
        [&mut self.derived, &mut self.loads]
            .into_iter()
            .find_map(|jobs| {
                let at = jobs.iter().position(|job| job.key() == key)?;
                jobs.remove(at)
            })
    }

    fn clear(&mut self) {
        self.loads.clear();
        self.derived.clear();
    }
}

#[derive(Default)]
struct PendingJobs {
    stand_ins: VecDeque<Job>,
    drawn: Lane,
    awaited: Lane,
    awaited_next: bool,
    later: Vec<(Job, u64)>,
    closed: bool,
}

impl PendingJobs {
    fn next(&mut self, take: fn(&mut Lane) -> Option<Job>) -> Option<Job> {
        let mut lanes = [&mut self.drawn, &mut self.awaited];
        if self.awaited_next {
            lanes.reverse();
        }
        self.awaited_next = !self.awaited_next;
        lanes.into_iter().find_map(take)
    }
}

#[derive(Default)]
struct JobQueue {
    pending: Mutex<PendingJobs>,
    changed: Condvar,
    #[cfg(any(test, feature = "test-support"))]
    root: std::sync::Mutex<Option<std::path::PathBuf>>,
}

impl JobQueue {
    fn push(&self, job: Job, awaited: bool) {
        #[cfg(any(test, feature = "test-support"))]
        {
            *self.root.lock().unwrap() = assets::thread_project_root();
        }
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        if pending.closed {
            return;
        }
        if job.key().0 == AssetKind::StandIn {
            pending.stand_ins.push_back(job);
        } else if awaited {
            pending.awaited.push(job);
        } else {
            pending.drawn.push(job);
        }
        self.changed.notify_one();
    }

    fn hasten(&self, key: &Key) {
        if let Ok(mut pending) = self.pending.lock()
            && let Some(job) = pending.drawn.remove(key)
        {
            pending.awaited.push(job);
        }
    }

    fn put_off(&self, key: Key, epoch: u64, seen: u64) {
        if let Ok(mut pending) = self.pending.lock()
            && !pending.closed
        {
            pending.later.push((Job::Load(key, epoch), seen));
        }
    }

    fn take_up(&self) {
        let made = assets::made_count();
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        let due: Vec<_> = pending
            .later
            .extract_if(.., |(_, seen)| *seen != made)
            .collect();
        for (job, _) in due {
            pending.drawn.push(job);
            self.changed.notify_one();
        }
    }

    fn pop(&self) -> Option<Job> {
        let mut pending = self.pending.lock().ok()?;
        loop {
            if pending.closed {
                return None;
            }
            let stand_in = pending.stand_ins.pop_front();
            if let Some(job) = stand_in.or_else(|| pending.next(Lane::pop)) {
                return Some(job);
            }
            pending = self.changed.wait(pending).ok()?;
        }
    }

    fn next_ready(&self) -> Option<Job> {
        self.pending.lock().ok()?.next(Lane::pop_ready)
    }

    fn clear(&self, close: bool) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.stand_ins.clear();
            pending.drawn.clear();
            pending.awaited.clear();
            pending.later.clear();
            pending.closed |= close;
        }
        self.changed.notify_all();
    }
}

fn filter_threads(cores: usize) -> usize {
    cores.saturating_sub(1).clamp(1, (cores / 3).clamp(4, 8))
}

fn workers(cores: usize) -> usize {
    (filter_threads(cores) / 2).max(2)
}

fn cores() -> usize {
    asterune_platform::thread::available_parallelism().map_or(1, usize::from)
}

fn filter_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(filter_threads(cores()))
            .thread_name(|i| format!("asset-filter-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

pub(crate) struct AssetLoader {
    jobs: Arc<JobQueue>,
    gpu: GpuSlot,
    answers: Receiver<Answer>,
    answer_here: mpsc::Sender<Answer>,
    ready: HashMap<Key, Ready>,
    retained_bytes: usize,
    in_flight: HashSet<Key>,
    awaited: bool,
    hastened: HashSet<Key>,
    failed: HashMap<Key, Failure>,
    epoch: u64,
    frame: u64,
    assets_seen: assets::AssetWatch,
    last_change: assets::AssetChange,
    upload_started: Option<Instant>,
    upload_bytes: usize,
    streaming_started: Option<Instant>,
    streaming_settled: bool,
    uploaded_textures: usize,
    completed: u64,
}

fn load(kind: AssetKind, source: &str) -> Result<Decoded, LoadError> {
    let made = assets::made_count();
    let result =
        match kind {
            AssetKind::Decal => sources::load_decal_pixels(source)
                .map(|(rgba, size)| Decoded::Pixels { rgba, size }),
            AssetKind::MeshTexture => sources::load_mesh_texture(source),
            AssetKind::WornTexture(content) => sources::load_worn_texture(source, content),
            AssetKind::StandIn => sources::load_stand_in(source),
            AssetKind::Particle => sources::load_particle_pixels(source)
                .map(|(rgba, size)| Decoded::Pixels { rgba, size }),
            AssetKind::Mesh => {
                sources::load_custom_mesh_data(source).map(|(mut vertices, mut indices)| {
                    crate::mesh::compact::compact(&mut vertices, &mut indices);
                    crate::mesh::pieces::arrange(&mut vertices, &mut indices);
                    let lods = render::lod_indices(&vertices, &indices, true, false);
                    Decoded::Mesh {
                        vertices,
                        indices,
                        lods,
                    }
                })
            }
            AssetKind::SkyFace => sources::load_sky_face_pixels(source)
                .map(|(rgba, size)| Decoded::Pixels { rgba, size }),
            AssetKind::ColorLut => sources::load_color_lut(source).map(Decoded::Lut),
            AssetKind::LightCookie => sources::load_light_cookie(source)
                .map(|image| Decoded::Image(std::sync::Arc::new(image))),
            AssetKind::LightProfile => sources::load_light_profile(source)
                .map(|image| Decoded::Image(std::sync::Arc::new(image))),
            AssetKind::Environment => sources::load_environment(source)
                .map(|map| Decoded::Environment(std::sync::Arc::new(map))),
            AssetKind::HighClouds => sources::load_high_clouds(source)
                .map(|map| Decoded::Environment(std::sync::Arc::new(map))),
            AssetKind::FogDensity => sources::load_density_volume(source).map(Decoded::Volume),
            AssetKind::Derived => Err(anyhow::anyhow!("{source} is made, not loaded")),
        };
    result.map_err(|error| LoadError {
        transient: http::is_transient(&error),
        later: matches!(error.downcast_ref(), Some(assets::AssetError::StillMaking))
            .then_some(made),
        message: format!("{error:#}"),
    })
}

impl render::DecalImages for AssetLoader {
    fn decal_pixels(&mut self, source: &str) -> Option<(&[u8], u32)> {
        match self.request(AssetKind::Decal, source) {
            Fetch::Ready(Decoded::Pixels { rgba, size }) => Some((rgba, *size)),
            _ => None,
        }
    }
}

impl AssetLoader {
    pub(crate) fn new() -> Self {
        Self::with_threads(workers(cores()))
    }

    pub(crate) fn with_threads(count: usize) -> Self {
        let jobs = Arc::new(JobQueue::default());
        let (answer_sender, answers) = mpsc::channel::<Answer>();
        let gpu = GpuSlot::default();
        let pool = filter_pool();
        for index in 0..count {
            let receiver = Arc::clone(&jobs);
            let gpu = gpu.clone();
            let sender = answer_sender.clone();
            let _ = asterune_platform::thread::Builder::new()
                .name(format!("asset-loader-{index}"))
                .spawn(move || {
                    loop {
                        let Some(job) = receiver.pop() else {
                            return;
                        };
                        let texture = job.texture();
                        #[cfg(any(test, feature = "test-support"))]
                        let root = receiver.root.lock().unwrap().clone();
                        let run = move || {
                            #[cfg(any(test, feature = "test-support"))]
                            assets::set_thread_project_root(root);
                            let answer = job.run();
                            #[cfg(any(test, feature = "test-support"))]
                            assets::set_thread_project_root(None);
                            answer
                        };
                        let answer = match pool {
                            Some(pool) => pool.install(run),
                            None => run(),
                        };
                        if !hand_over(answer, texture, &gpu, &sender) {
                            return;
                        }
                    }
                });
        }
        Self {
            jobs,
            gpu,
            answers,
            answer_here: answer_sender,
            ready: HashMap::new(),
            retained_bytes: 0,
            in_flight: HashSet::new(),
            awaited: false,
            hastened: HashSet::new(),
            failed: HashMap::new(),
            epoch: 0,
            frame: 0,
            assets_seen: assets::AssetWatch::new(),
            last_change: assets::AssetChange::Nothing,
            upload_started: None,
            upload_bytes: 0,
            streaming_started: None,
            streaming_settled: false,
            uploaded_textures: 0,
            completed: 0,
        }
    }

    pub(crate) fn light_texture_for(
        &mut self,
        gfx: &render::Gfx,
        kind: render::LightTextureKind,
        source: &str,
    ) -> Option<u32> {
        let source = source.trim();
        if source.is_empty() {
            return None;
        }
        let (kind, prefix) = match kind {
            render::LightTextureKind::Cookie => (AssetKind::LightCookie, "cookie"),
            render::LightTextureKind::Profile => (AssetKind::LightProfile, "ies"),
        };
        let key = format!("{prefix}:{source}");
        if let Some(layer) = gfx.light_texture_layer(&key) {
            return Some(layer);
        }
        match self.request(kind, source) {
            Fetch::Ready(Decoded::Image(image)) => Some(gfx.upload_light_texture(&key, image)),
            _ => None,
        }
    }

    pub(crate) fn frame(&self) -> u64 {
        self.frame
    }

    pub(crate) fn changed(&self, source: &str) -> bool {
        source.trim().starts_with(assets::SCHEME) && self.last_change.reaches(source)
    }

    pub(crate) fn settled(&self, kind: AssetKind, source: &str) -> bool {
        let key = (kind, source.to_owned());
        self.ready.contains_key(&key)
            || self
                .failed
                .get(&key)
                .is_some_and(|failure| failure.until.is_none())
    }

    fn texture_failures(&self, source: &str) -> impl Iterator<Item = &Failure> {
        [
            AssetKind::MeshTexture,
            AssetKind::WornTexture(MipContent::Color),
            AssetKind::WornTexture(MipContent::Linear),
            AssetKind::WornTexture(MipContent::Normal),
        ]
        .into_iter()
        .filter_map(move |kind| self.failed.get(&(kind, source.to_owned())))
    }

    pub(crate) fn retrying(&self, source: &str) -> bool {
        self.texture_failures(source)
            .any(|failure| failure.until.is_some())
    }

    pub(crate) fn texture_failure(&self, source: &str) -> Option<&str> {
        let failure = self.texture_failures(source).next()?;
        Some(&failure.message)
    }

    pub(crate) fn is_idle(&self, last_used: u64) -> bool {
        self.frame.saturating_sub(last_used) > IDLE_FRAMES
    }

    fn work_here(&self) {
        let started = Instant::now();
        while started.elapsed() < WORK_HERE {
            let Some(job) = self.jobs.next_ready() else {
                return;
            };
            let _ = self.answer_here.send(job.run());
        }
    }

    pub(crate) fn poll(&mut self) {
        self.frame += 1;
        self.upload_started = None;
        self.upload_bytes = 0;
        let change = self.assets_seen.poll();
        if change != assets::AssetChange::Nothing {
            let project =
                |key: &Key| key.1.trim().starts_with(assets::SCHEME) && change.reaches(&key.1);
            let dropped: usize = self
                .ready
                .iter()
                .filter(|(key, _)| project(key))
                .map(|(_, entry)| entry.decoded.bytes())
                .sum();
            self.retained_bytes -= dropped;
            self.ready.retain(|key, _| !project(key));
            self.failed.retain(|key, _| !project(key));
        }
        self.last_change = change;
        self.jobs.take_up();
        if !asterune_platform::HAS_THREADS {
            self.work_here();
        }
        while let Ok((key, epoch, result)) = self.answers.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            if let Err(LoadError {
                later: Some(seen), ..
            }) = result
            {
                self.hastened.remove(&key);
                self.jobs.put_off(key, epoch, seen);
                continue;
            }
            self.in_flight.remove(&key);
            self.hastened.remove(&key);
            if key.0 == AssetKind::StandIn {
                if let Err(error) = result {
                    let failure = Failure {
                        until: None,
                        attempts: 1,
                        message: error.message,
                    };
                    self.failed.insert(key, failure);
                    continue;
                }
            } else {
                self.completed += 1;
            }
            match result {
                Ok(decoded) => {
                    self.failed.remove(&key);
                    self.retained_bytes += decoded.bytes();
                    self.ready.insert(
                        key,
                        Ready {
                            decoded,
                            last_used: self.frame,
                        },
                    );
                }
                Err(error) => {
                    let attempts = self.failed.get(&key).map_or(0, |failure| failure.attempts) + 1;
                    let until = error.transient.then(|| {
                        let pause = RETRY_BASE
                            .saturating_mul(1u32 << (attempts - 1).min(16))
                            .min(RETRY_MAX);
                        Instant::now() + pause
                    });
                    match until {
                        Some(at) => tracing::warn!(
                            "Failed to load {} '{}' ({}); retrying in {} s",
                            describe(key.0),
                            key.1,
                            error.message,
                            at.saturating_duration_since(Instant::now()).as_secs()
                        ),
                        None => tracing::warn!(
                            "Failed to load {} '{}': {}",
                            describe(key.0),
                            key.1,
                            error.message
                        ),
                    }
                    self.failed.insert(
                        key,
                        Failure {
                            until,
                            attempts,
                            message: error.message,
                        },
                    );
                }
            }
        }
        if self.retained_bytes > MAX_RETAINED_BYTES {
            let frame = self.frame;
            let mut idle: Vec<(Key, u64, usize)> = self
                .ready
                .iter()
                .filter(|(_, entry)| frame.saturating_sub(entry.last_used) > DECODED_IDLE_FRAMES)
                .map(|(key, entry)| (key.clone(), entry.last_used, entry.decoded.bytes()))
                .collect();
            idle.sort_by_key(|(_, last_used, _)| *last_used);
            for (key, _, bytes) in idle {
                if self.retained_bytes <= MAX_RETAINED_BYTES {
                    break;
                }
                self.ready.remove(&key);
                self.retained_bytes -= bytes;
            }
        }
    }

    pub(crate) fn peek(&self, kind: AssetKind, source: &str) -> Option<&Decoded> {
        self.ready
            .get(&(kind, source.to_owned()))
            .map(|entry| &entry.decoded)
    }

    pub(crate) fn request(&mut self, kind: AssetKind, source: &str) -> Fetch<'_> {
        let key = (kind, source.to_owned());
        if let Some(entry) = self.ready.get_mut(&key) {
            entry.last_used = self.frame;
            return Fetch::Ready(&entry.decoded);
        }
        if self.in_flight.contains(&key) {
            if self.awaited && !self.hastened.contains(&key) {
                self.jobs.hasten(&key);
                self.hastened.insert(key);
            }
            return Fetch::Pending;
        }
        if let Some(failure) = self.failed.get(&key) {
            match failure.until {
                None => return Fetch::Failed,
                Some(until) if Instant::now() < until => return Fetch::Failed,
                Some(_) => {}
            }
        }
        self.in_flight.insert(key.clone());
        self.streaming_started.get_or_insert_with(Instant::now);
        self.streaming_settled = false;
        self.jobs.push(Job::Load(key, self.epoch), self.awaited);
        Fetch::Pending
    }

    pub(crate) fn set_awaited(&mut self, awaited: bool) {
        self.awaited = awaited;
    }

    pub(crate) fn awaited(&self) -> bool {
        self.awaited
    }

    #[cfg(test)]
    pub(crate) fn next_queued(&self) -> Option<(AssetKind, String)> {
        Some(self.jobs.next_ready()?.key().clone())
    }

    pub(crate) fn derive(&mut self, name: &str, job: impl FnOnce() -> Derivation) -> Fetch<'_> {
        self.derive_for(name, None, job)
    }

    pub(crate) fn derive_texture(
        &mut self,
        gfx: &render::Gfx,
        name: &str,
        srgb: bool,
        job: impl FnOnce() -> Derivation,
    ) -> Fetch<'_> {
        if asterune_platform::HAS_THREADS {
            self.gpu.hold(gfx);
        }
        self.derive_for(name, Some(srgb), job)
    }

    fn derive_for(
        &mut self,
        name: &str,
        texture: Option<bool>,
        job: impl FnOnce() -> Derivation,
    ) -> Fetch<'_> {
        let key = (AssetKind::Derived, name.to_owned());
        if self.ready.contains_key(&key) || self.in_flight.contains(&key) {
            return self.request(AssetKind::Derived, name);
        }
        if self.failed.contains_key(&key) {
            return Fetch::Failed;
        }
        self.in_flight.insert(key.clone());
        self.streaming_started.get_or_insert_with(Instant::now);
        self.streaming_settled = false;
        let job = Job::Derive(key, self.epoch, job(), texture);
        self.jobs.push(job, self.awaited);
        Fetch::Pending
    }

    pub(crate) fn take_derived(&mut self, name: &str) -> Option<Decoded> {
        let entry = self.ready.remove(&(AssetKind::Derived, name.to_owned()))?;
        self.retained_bytes -= entry.decoded.bytes();
        Some(entry.decoded)
    }

    pub(crate) fn reserve_texture_upload(&mut self, bytes: usize) -> bool {
        if self.upload_started.is_some_and(|started| {
            self.upload_bytes.saturating_add(bytes) > UPLOAD_BYTES_PER_FRAME
                || started.elapsed() >= UPLOAD_TIME_PER_FRAME
        }) {
            return false;
        }
        self.upload_started.get_or_insert_with(Instant::now);
        self.upload_bytes = self.upload_bytes.saturating_add(bytes);
        self.uploaded_textures += 1;
        true
    }

    pub(crate) fn note_streaming(&mut self) {
        if self.streaming_settled
            || !self.in_flight.is_empty()
            || self.ready.keys().any(|key| key.0 == AssetKind::Derived)
        {
            return;
        }
        if let Some(started) = self.streaming_started {
            let (hits, misses) = render::mip_chain::cache_stats();
            tracing::info!(
                "Asset stream settled after {:.3} s ({} texture uploads, {} failures, {} mip cache hits, {} misses)",
                started.elapsed().as_secs_f64(),
                self.uploaded_textures,
                self.failed.len(),
                hits,
                misses
            );
            self.streaming_settled = true;
        }
    }

    pub(crate) fn stream(&self) -> asterune_game_core::scene::live::AssetStream {
        let derived = self.ready.keys().filter(|key| key.0 == AssetKind::Derived);
        let loads = self
            .in_flight
            .iter()
            .filter(|key| key.0 != AssetKind::StandIn);
        let pending: Vec<&Key> = loads.chain(derived).collect();
        asterune_game_core::scene::live::AssetStream {
            pending: pending.len() as u32,
            completed: self.completed,
            pending_sources: pending
                .into_iter()
                .map(|key| source_of(key).to_owned())
                .collect(),
        }
    }

    pub(crate) fn forget_place(&mut self) {
        self.epoch += 1;
        self.jobs.clear(false);
        self.ready.clear();
        self.retained_bytes = 0;
        self.failed.clear();
        self.in_flight.clear();
        self.hastened.clear();
        self.streaming_started = None;
        self.streaming_settled = false;
        self.uploaded_textures = 0;
    }

    #[cfg(test)]
    fn failed_count(&self) -> usize {
        self.failed.len()
    }
}

impl Drop for AssetLoader {
    fn drop(&mut self) {
        self.jobs.clear(true);
        self.gpu.release();
    }
}

fn source_of(key: &Key) -> &str {
    match key {
        (AssetKind::Derived, name) => name.split_once(':').map_or(name.as_str(), |(_, from)| from),
        (_, source) => source,
    }
}

fn describe(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Decal => "decal",
        AssetKind::MeshTexture | AssetKind::WornTexture(_) => "mesh texture",
        AssetKind::StandIn => "stand-in",
        AssetKind::Particle => "ParticleEmitter.Texture",
        AssetKind::Mesh => "mesh",
        AssetKind::SkyFace => "skybox face",
        AssetKind::Environment => "Sky.SkyboxHdr",
        AssetKind::HighClouds => "Clouds.HighImage",
        AssetKind::ColorLut => "ColorGradingEffect.LookupTable",
        AssetKind::LightCookie => "Light.Texture",
        AssetKind::LightProfile => "Light.IesProfile",
        AssetKind::FogDensity => "FogVolume.DensityTexture",
        AssetKind::Derived => "derived texture",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_images_take_priority_over_decodes() {
        let queue = JobQueue::default();
        queue.push(picture("later", 1), false);
        let ready = Job::Derive(
            (AssetKind::Derived, "ready".into()),
            1,
            Box::new(|| Ok(Decoded::Mips(Vec::new()))),
            None,
        );
        queue.push(ready, false);
        queue.push(Job::Load((AssetKind::StandIn, "later".into()), 1), false);
        assert!(matches!(
            queue.pop(),
            Some(Job::Load((AssetKind::StandIn, _), _))
        ));
        assert!(matches!(queue.pop(), Some(Job::Derive(..))));
        assert!(matches!(queue.pop(), Some(Job::Load(..))));
        queue.push(picture("cancelled", 1), false);
        queue.push(picture("cancelled too", 1), true);
        queue.clear(false);
        queue.push(picture("new place", 2), false);
        assert!(matches!(queue.pop(), Some(Job::Load(_, 2))));
        queue.clear(true);
        assert!(queue.pop().is_none());
    }

    fn picture(name: &str, epoch: u64) -> Job {
        Job::Load((AssetKind::MeshTexture, name.into()), epoch)
    }

    #[test]
    fn loader_alternates_awaited_and_visible_jobs() {
        let queue = JobQueue::default();
        for name in ["drawn 1", "drawn 2", "drawn 3", "both"] {
            queue.push(picture(name, 1), false);
        }
        queue.push(picture("awaited", 1), true);
        queue.hasten(picture("both", 1).key());
        let order: Vec<_> = (0..5)
            .map(|_| queue.pop().unwrap().key().1.clone())
            .collect();
        assert_eq!(order, ["drawn 1", "awaited", "drawn 2", "both", "drawn 3"]);
    }

    #[test]
    fn loader_threads_leave_most_cores_free() {
        for (cores, threads, jobs) in [
            (1, 1, 2),
            (2, 1, 2),
            (4, 3, 2),
            (8, 4, 2),
            (12, 4, 2),
            (24, 8, 4),
            (64, 8, 4),
        ] {
            assert_eq!(
                (filter_threads(cores), workers(cores)),
                (threads, jobs),
                "{cores}"
            );
        }
    }

    #[test]
    fn upload_budget_allows_oversized_textures() {
        let mut loader = AssetLoader::new();
        assert!(loader.reserve_texture_upload(UPLOAD_BYTES_PER_FRAME));
        assert!(!loader.reserve_texture_upload(1));
        loader.poll();
        assert!(loader.reserve_texture_upload(UPLOAD_BYTES_PER_FRAME * 2));
        assert!(!loader.reserve_texture_upload(1));
    }

    #[test]
    fn loader_drop_releases_worker_device() {
        let Ok(gfx) = render::Gfx::new_offscreen(16, 16) else {
            eprintln!("skipping: no GPU adapter");
            return;
        };
        let (held, released) = mpsc::channel::<()>();
        gfx.device.set_device_lost_callback(move |_, _| {
            let _ = &held;
        });
        let mut loader = AssetLoader::new();
        let (started, running) = mpsc::channel::<()>();
        let (finish, finished) = mpsc::channel::<()>();
        let _ = loader.derive_texture(&gfx, "slow", true, || {
            Box::new(move || {
                started.send(()).unwrap();
                finished.recv().unwrap();
                Ok(Decoded::Mips(vec![Arc::new(image::RgbaImage::new(2, 2))]))
            })
        });
        running.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(loader);
        drop(gfx);
        assert_eq!(
            released.recv_timeout(Duration::from_secs(10)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        finish.send(()).unwrap();
    }

    pub(super) fn settle(loader: &mut AssetLoader, kind: AssetKind, source: &str) -> bool {
        let deadline = asterune_platform::time::Instant::now() + Duration::from_secs(10);
        while asterune_platform::time::Instant::now() < deadline {
            loader.poll();
            match loader.request(kind, source) {
                Fetch::Pending => asterune_platform::thread::sleep(Duration::from_millis(5)),
                Fetch::Ready(_) => return true,
                Fetch::Failed => return false,
            }
        }
        panic!("{source} never settled");
    }

    #[test]
    fn derived_job_runs_once_on_worker() {
        let mut loader = AssetLoader::new();
        let main = asterune_platform::thread::current().id();
        let made = |thread: Arc<Mutex<Option<asterune_platform::thread::ThreadId>>>| -> Derivation {
            Box::new(move || {
                *thread.lock().unwrap() = Some(asterune_platform::thread::current().id());
                Ok(Decoded::Mips(vec![Arc::new(image::RgbaImage::new(2, 2))]))
            })
        };
        let thread = Arc::new(Mutex::new(None));
        let mut handed_out = 0;
        let mut ready = false;
        for _ in 0..200 {
            loader.poll();
            let fetch = loader.derive("mips:a", || {
                handed_out += 1;
                made(Arc::clone(&thread))
            });
            if matches!(fetch, Fetch::Ready(Decoded::Mips(_))) {
                ready = true;
                break;
            }
            asterune_platform::thread::sleep(Duration::from_millis(5));
        }
        assert!(ready, "the work never arrived");
        assert_eq!(handed_out, 1, "handed out once while in flight");
        assert_ne!(thread.lock().unwrap().unwrap(), main);
        assert!(matches!(
            loader.take_derived("mips:a"),
            Some(Decoded::Mips(_))
        ));
        assert!(loader.take_derived("mips:a").is_none());
        assert_eq!(loader.retained_bytes, 0);
    }

    #[test]
    fn asset_load_pending_then_ready() {
        let mut loader = AssetLoader::new();
        assert!(matches!(
            loader.request(AssetKind::Decal, "asterune://logo"),
            Fetch::Pending
        ));
        assert!(
            matches!(
                loader.request(AssetKind::Decal, "asterune://logo"),
                Fetch::Pending
            ),
            "asked once"
        );
        assert!(settle(&mut loader, AssetKind::Decal, "asterune://logo"));
        match loader.request(AssetKind::Decal, "asterune://logo") {
            Fetch::Ready(Decoded::Pixels { size, rgba }) => {
                assert_eq!(*size, 512);
                assert_eq!(rgba.len(), 512 * 512 * 4);
            }
            _ => panic!("ready"),
        }
        assert_eq!(loader.retained_bytes, 512 * 512 * 4);
    }

    #[test]
    fn asset_failures_cached_by_kind() {
        let mut loader = AssetLoader::new();
        assert!(!settle(
            &mut loader,
            AssetKind::Decal,
            "file:///nowhere/at/all.png"
        ));
        assert_eq!(
            loader.failed[&(AssetKind::Decal, "file:///nowhere/at/all.png".to_owned())].until,
            None
        );
        assert!(matches!(
            loader.request(AssetKind::Decal, "file:///nowhere/at/all.png"),
            Fetch::Failed
        ));
        assert!(
            loader.in_flight.is_empty(),
            "a permanent failure is not tried again"
        );

        let mut loader = AssetLoader::new();
        let unreachable = "http://127.0.0.1:9/decal.png";
        assert!(!settle(&mut loader, AssetKind::Decal, unreachable));
        let failure = &loader.failed[&(AssetKind::Decal, unreachable.to_owned())];
        assert!(failure.until.is_some(), "a connection failure is transient");
        assert_eq!(failure.attempts, 1);
        assert!(matches!(
            loader.request(AssetKind::Decal, unreachable),
            Fetch::Failed
        ));
        assert!(
            loader.in_flight.is_empty(),
            "and not before its pause is over"
        );

        loader.forget_place();
        assert_eq!(loader.failed_count(), 0);
        assert!(matches!(
            loader.request(AssetKind::Decal, unreachable),
            Fetch::Pending
        ));
    }
}

#[cfg(test)]
pub(crate) mod touch_tests {
    use super::tests::settle;
    use super::*;

    #[test]
    fn file_change_invalidates_only_textures() {
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = asterune_testkit::scratch_path("loader-touch");
        asterune_platform::fs::create_dir_all(root.join("images")).unwrap();
        for name in ["Kept", "Changed"] {
            image::RgbaImage::new(4, 4)
                .save(root.join(format!("images/{name}.png")))
                .unwrap();
        }
        assets::set_project_root(Some(root));
        let mut loader = AssetLoader::new();
        let kept = "asset://images/Kept.png";
        let changed = "asset://images/Changed.png";
        let until = asterune_platform::time::Instant::now()
            + asterune_platform::time::Duration::from_secs(10);
        while !(loader.settled(AssetKind::Decal, kept) && loader.settled(AssetKind::Decal, changed))
        {
            assert!(asterune_platform::time::Instant::now() < until, "both load");
            let _ = loader.request(AssetKind::Decal, kept);
            let _ = loader.request(AssetKind::Decal, changed);
            loader.poll();
            asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
        }
        assets::touch_assets([changed.to_owned()]);
        loader.poll();
        assert!(
            loader.settled(AssetKind::Decal, kept),
            "an untouched picture stays"
        );
        assert!(
            !loader.settled(AssetKind::Decal, changed),
            "the touched one is read again"
        );
        assets::set_project_root(None);
    }

    pub(crate) static LATE: Mutex<Option<Vec<u8>>> = Mutex::new(None);

    inventory::submit! {
        assets::ImageGenerator {
            kind: assets::AssetKind::VolumeTexture,
            generate: |_, _, _| {
                let made = LATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                made.clone().ok_or(assets::AssetError::StillMaking)
            },
        }
    }

    fn png(pixel: [u8; 4]) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 4, image::Rgba(pixel))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn pending_texture_loads_when_available() {
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = asterune_testkit::scratch_path("loader-late");
        asterune_platform::fs::create_dir_all(root.join("volumes")).unwrap();
        asterune_platform::fs::write(root.join("volumes/Late.ktx2"), b"volume").unwrap();
        assets::set_project_root(Some(root));
        let late = "asset://volumes/Late.ktx2";
        let mut loader = AssetLoader::new();
        for _ in 0..20 {
            loader.poll();
            assert!(matches!(
                loader.request(AssetKind::Decal, late),
                Fetch::Pending
            ));
            asterune_platform::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(loader.failed_count(), 0);

        *LATE.lock().unwrap() = Some(png([10, 200, 30, 255]));
        assets::note_made();
        assert!(settle(&mut loader, AssetKind::Decal, late));
        let Some(Decoded::Pixels { rgba, .. }) = loader.peek(AssetKind::Decal, late) else {
            panic!("no pixels");
        };
        assert_eq!(rgba[..4], [10, 200, 30, 255]);
        *LATE.lock().unwrap() = None;
        assets::set_project_root(None);
    }

    #[test]
    fn file_change_reported_for_one_poll() {
        let _root = crate::project_assets::PROJECT_ROOT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = asterune_testkit::scratch_path("loader-changed");
        asterune_platform::fs::create_dir_all(root.join("volumes")).unwrap();
        assets::set_project_root(Some(root));
        let mut loader = AssetLoader::new();
        loader.poll();
        let changed = "asset://volumes/Smoke.ktx2";
        let kept = "asset://volumes/Mist.ktx2";
        assets::touch_assets([changed.to_owned()]);
        loader.poll();
        assert!(loader.changed(changed));
        assert!(!loader.changed(kept));
        assert!(!loader.changed("rbxassetid://5"), "not a project file");
        loader.poll();
        assert!(!loader.changed(changed), "only the poll that found it");
        assets::set_project_root(None);
    }
}
