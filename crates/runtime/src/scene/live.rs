use asterune_platform::time::Instant;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::SceneTemplate;
use crate::instance::InstanceId;
use crate::world::EventLog;

pub trait SceneSource: Send + Sync {
    fn keys(&self) -> Vec<String>;
    fn read(&self, key: &str) -> Result<Arc<SceneTemplate>, String>;
}

pub struct ProjectScenes {
    root: PathBuf,
}

impl ProjectScenes {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl SceneSource for ProjectScenes {
    fn keys(&self) -> Vec<String> {
        crate::layout::scene_keys(&self.root).unwrap_or_default()
    }

    fn read(&self, key: &str) -> Result<Arc<SceneTemplate>, String> {
        crate::layout::read_scene_template(&self.root, key, &Default::default())
            .map_err(|error| error.to_string())
    }
}

pub struct BundledScenes;

impl BundledScenes {
    fn locate(key: &str) -> Option<(PathBuf, &str, &str)> {
        let (name, inner) = super::split_package_key(key)?;
        let package =
            crate::packages::store::bundled_dir(&crate::packages::PackageName::parse(name).ok()?);
        let scenes = package.join(super::SCENES_DIRECTORY);
        let found = asterune_platform::fs::is_file(scenes.join(format!("{inner}.json")))
            || asterune_platform::fs::is_file(scenes.join(inner).join(crate::layout::SCENE_FILE));
        found.then_some((package, name, inner))
    }

    pub fn has(key: &str) -> bool {
        Self::locate(key).is_some()
    }
}

impl SceneSource for BundledScenes {
    fn keys(&self) -> Vec<String> {
        crate::packages::store::bundled_names()
            .into_iter()
            .flat_map(|name| {
                let keys = crate::layout::scene_keys(&crate::packages::store::bundled_dir(&name))
                    .unwrap_or_default();
                keys.into_iter()
                    .map(move |key| crate::scene::package_key(&name, &key))
            })
            .collect()
    }

    fn read(&self, key: &str) -> Result<Arc<SceneTemplate>, String> {
        let (package, name, inner) =
            Self::locate(key).ok_or_else(|| format!("there is no scene '{key}'"))?;
        crate::layout::read_package_scene(&package, name, inner).map_err(|error| error.to_string())
    }
}

#[derive(Default)]
pub struct MemoryScenes {
    templates: HashMap<String, Arc<SceneTemplate>>,
}

impl MemoryScenes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, template: SceneTemplate) -> Self {
        self.insert(template);
        self
    }

    pub fn insert(&mut self, template: SceneTemplate) {
        self.templates
            .insert(template.key.clone(), Arc::new(template));
    }
}

impl SceneSource for MemoryScenes {
    fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.templates.keys().cloned().collect();
        keys.sort();
        keys
    }

    fn read(&self, key: &str) -> Result<Arc<SceneTemplate>, String> {
        self.templates
            .get(key)
            .cloned()
            .ok_or_else(|| format!("there is no scene '{key}'"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SceneHandle(pub(crate) u32);

impl SceneHandle {
    pub fn get(self) -> u32 {
        self.0
    }

    #[doc(hidden)]
    pub fn from_raw(raw: u32) -> Self {
        Self(raw)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadOptions {
    pub parent: Option<InstanceId>,
    pub players: Option<BTreeSet<i64>>,
    pub entry: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneState {
    Loading,
    Loaded,
    Unloading,
    Failed,
}

#[derive(Clone, Debug)]
pub struct LoadedScene {
    pub handle: SceneHandle,
    pub key: String,
    pub main: bool,
    pub state: SceneState,
    pub root: Option<InstanceId>,
    pub options: LoadOptions,
    pub error: Option<String>,
    pub load_seconds: Option<f32>,
    pub(crate) requested: Instant,
    pub(crate) leaving: Option<Vec<InstanceId>>,
    pub(crate) streaming: Option<StreamWatch>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetStream {
    pub pending: u32,
    pub completed: u64,
    pub pending_sources: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StreamWatch {
    sources: rustc_hash::FxHashSet<String>,
    seen: rustc_hash::FxHashSet<String>,
    quiet: u32,
    shown: f32,
}

impl StreamWatch {
    pub(crate) fn new(sources: rustc_hash::FxHashSet<String>) -> Self {
        Self {
            sources,
            seen: Default::default(),
            quiet: 0,
            shown: 0.0,
        }
    }

    pub(crate) fn note(&mut self, stream: &AssetStream) -> bool {
        let mut out = 0usize;
        for source in &stream.pending_sources {
            if self.sources.contains(source) {
                out += 1;
                if !self.seen.contains(source) {
                    self.seen.insert(source.clone());
                }
            }
        }
        if !self.seen.is_empty() {
            let done = self.seen.len().saturating_sub(out) as f32;
            self.shown = self.shown.max((done / self.seen.len() as f32).min(0.99));
        }
        self.quiet = if out == 0 { self.quiet + 1 } else { 0 };
        self.quiet >= 2
    }

    fn fraction(&self) -> f32 {
        self.shown
    }
}

const READ_SHARE: f32 = 0.25;

impl LoadedScene {
    pub fn progress(&self) -> f32 {
        match (self.state, &self.streaming) {
            (SceneState::Loading, _) => 0.0,
            (SceneState::Loaded, Some(watch)) => READ_SHARE + (1.0 - READ_SHARE) * watch.fraction(),
            _ => 1.0,
        }
    }

    pub fn is_streamed(&self) -> bool {
        self.state == SceneState::Loaded && self.streaming.is_none()
    }

    pub fn is_loaded(&self) -> bool {
        self.state == SceneState::Loaded
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneEventKind {
    Loading,
    Loaded,
    MainChanged,
    Unloading,
    Unloaded,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneEvent {
    pub handle: SceneHandle,
    pub key: String,
    pub kind: SceneEventKind,
}

type ReadSlot = Arc<Mutex<Option<Result<Arc<SceneTemplate>, String>>>>;

#[derive(Default)]
pub struct Scenes {
    pub(crate) source: Option<Arc<dyn SceneSource>>,
    pub(crate) keys: std::collections::BTreeSet<String>,
    pub(crate) cache: HashMap<String, Arc<SceneTemplate>>,
    pub(crate) reading: HashMap<String, ReadSlot>,
    pub(crate) failed_reads: Vec<(String, String)>,
    pub(crate) loaded: Vec<LoadedScene>,
    pub(crate) next: u32,
    pub(crate) events: EventLog<SceneEvent>,
    pub(crate) main_changed: Option<(SceneHandle, String)>,
    pub(crate) pools: HashMap<String, Vec<InstanceId>>,
    pub(crate) pooled: HashMap<InstanceId, String>,
    pub(crate) outside: HashMap<InstanceId, String>,
    pub(crate) blobs: crate::blobs::MemoryBlobs,
    pub(crate) stream: Option<AssetStream>,
}

impl std::fmt::Debug for Scenes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scenes")
            .field("loaded", &self.loaded)
            .field("cached", &self.cache.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl Scenes {
    pub(crate) fn handle(&mut self) -> SceneHandle {
        self.next += 1;
        SceneHandle(self.next)
    }

    pub(crate) fn find(&self, handle: SceneHandle) -> Option<&LoadedScene> {
        self.loaded.iter().find(|scene| scene.handle == handle)
    }

    pub(crate) fn find_mut(&mut self, handle: SceneHandle) -> Option<&mut LoadedScene> {
        self.loaded.iter_mut().find(|scene| scene.handle == handle)
    }

    pub(crate) fn begin_read(&mut self, key: &str) -> Result<(), String> {
        if self.cache.contains_key(key) || self.reading.contains_key(key) {
            return Ok(());
        }
        let source = self.source_of(key)?;
        self.failed_reads.retain(|(failed, _)| failed != key);
        let slot: ReadSlot = Arc::default();
        let filled = slot.clone();
        let wanted = key.to_owned();
        rayon::spawn(move || {
            let read = source.read(&wanted);
            *filled
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(read);
        });
        self.reading.insert(key.to_owned(), slot);
        Ok(())
    }

    pub(crate) fn template_now(&mut self, key: &str) -> Result<Arc<SceneTemplate>, String> {
        self.collect_reads();
        if let Some(template) = self.cache.get(key) {
            return Ok(template.clone());
        }
        let source = self.source_of(key)?;
        self.reading.remove(key);
        let template = source.read(key)?;
        self.cache.insert(key.to_owned(), template.clone());
        Ok(template)
    }

    pub(crate) fn collect_reads(&mut self) {
        let done: Vec<String> = self
            .reading
            .iter()
            .filter(|(_, slot)| {
                slot.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_some()
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in done {
            let Some(slot) = self.reading.remove(&key) else {
                continue;
            };
            let read = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            match read {
                Some(Ok(template)) => {
                    self.cache.insert(key, template);
                }
                Some(Err(error)) => self.failed_reads.push((key, error)),
                None => {}
            }
        }
    }

    pub(crate) fn knows(&self, key: &str) -> bool {
        self.cache.contains_key(key) || self.keys.contains(key) || BundledScenes::has(key)
    }

    fn source_of(&self, key: &str) -> Result<Arc<dyn SceneSource>, String> {
        match &self.source {
            Some(source) if self.keys.contains(key) => Ok(source.clone()),
            _ if BundledScenes::has(key) => Ok(Arc::new(BundledScenes)),
            Some(source) => Ok(source.clone()),
            None => Err("this World has no scenes to load from".to_owned()),
        }
    }
}
