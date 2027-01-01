use asterune_platform::time::Instant;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::game::{self, BundleScene, GameBundle, GameManifest};
use asterune_game_core::layout;
use asterune_game_core::serialize::save_astx;

use crate::project::BuildProgress;

use crate::StudioProject;
use crate::i18n::tr;
use crate::project::SceneSnapshot;

#[derive(Default)]
pub struct OpenScenes {
    parked: BTreeMap<String, StudioProject>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Switch {
    Same,
    Swapped,
    Load,
}

impl OpenScenes {
    pub fn switch(&mut self, current: &mut StudioProject, key: &str) -> Result<Switch> {
        let Some(from) = current.scene_key().map(str::to_owned) else {
            bail!(
                "{}",
                tr!("project.messages.game_project_required_no_other_places_available")
            );
        };
        if from == key {
            return Ok(Switch::Same);
        }
        if self.is_beside(current, key) {
            bail!("Unload '{key}' from the other scene before opening it in a tab");
        }
        current.refresh_game()?;
        let known = current
            .game()
            .is_some_and(|manifest| manifest.scene(key).is_some())
            || crate::project::package_scene(current.root(), key)?.is_some();
        if !known {
            let keys = current
                .game()
                .map(|manifest| {
                    manifest
                        .scenes
                        .iter()
                        .map(|place| place.key.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            bail!(
                "{}",
                tr!(
                    "project.errors.place_key_not_found_game_available_places",
                    key = key,
                    keys = keys
                )
            );
        }
        let Some(mut next) = self.parked.remove(key) else {
            return Ok(Switch::Load);
        };
        if let Some(parked) = next.package_scene()
            && crate::project::package_scene(current.root(), key)?.as_ref() != Some(parked)
        {
            if next.is_dirty() {
                let name = parked.name.clone();
                self.parked.insert(key.to_owned(), next);
                bail!(
                    "{}",
                    tr!(
                        "project.errors.package_changed_under_unsaved_scene",
                        package = name
                    )
                );
            }
            return Ok(Switch::Load);
        }
        next.refresh_game()?;
        self.park(current, next);
        Ok(Switch::Swapped)
    }

    pub fn switch_blocking(&mut self, current: &mut StudioProject, key: &str) -> Result<bool> {
        match self.switch(current, key)? {
            Switch::Same => Ok(false),
            Switch::Swapped => Ok(true),
            Switch::Load => {
                let loaded = StudioProject::open_scene(current.root(), key)?;
                self.adopt(current, loaded);
                Ok(true)
            }
        }
    }

    pub fn adopt(&mut self, current: &mut StudioProject, loaded: StudioProject) {
        if current.is_pending() && current.scene_key() == loaded.scene_key() {
            *current = loaded;
            return;
        }
        self.park(current, loaded);
    }

    fn park(&mut self, current: &mut StudioProject, mut next: StudioProject) {
        std::mem::swap(current, &mut next);
        if let Some(from) = next.scene_key().map(str::to_owned)
            && !next.is_pending()
        {
            self.parked.insert(from, next);
        }
    }

    pub fn is_beside(&self, current: &StudioProject, key: &str) -> bool {
        std::iter::once(current)
            .chain(self.parked.values())
            .any(|place| {
                place
                    .document()
                    .beside()
                    .iter()
                    .any(|(_, known)| known == key)
            })
    }

    pub fn any_dirty(&self) -> bool {
        self.parked.values().any(StudioProject::is_dirty)
    }

    pub fn forget_all(&mut self) {
        self.parked.clear();
    }

    pub fn reread(&mut self, moves: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut dropped = Vec::new();
        for (key, mut project) in std::mem::take(&mut self.parked) {
            let read = match moves.iter().find(|(from, _)| *from == key) {
                Some((_, to)) => project.reload_renamed(to),
                None => project.reload(),
            };
            match read {
                Ok(()) => {
                    let key = project.scene_key().map_or(key, str::to_owned);
                    self.parked.insert(key, project);
                }
                Err(error) => dropped.push((key, format!("{error:#}"))),
            }
        }
        dropped
    }

    pub fn is_dirty(&self, key: &str) -> bool {
        self.parked.get(key).is_some_and(StudioProject::is_dirty)
    }

    pub fn holds(&self, key: &str) -> bool {
        self.parked.contains_key(key)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&str, &mut StudioProject)> {
        self.parked
            .iter_mut()
            .map(|(key, project)| (key.as_str(), project))
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut StudioProject> {
        self.parked.get_mut(key)
    }

    pub fn get(&self, key: &str) -> Option<&StudioProject> {
        self.parked.get(key)
    }

    pub fn forget(&mut self, key: &str) -> bool {
        self.parked.remove(key).is_some()
    }

    pub fn insert(&mut self, project: StudioProject) -> bool {
        let Some(key) = project.scene_key().map(str::to_owned) else {
            return false;
        };
        if self.parked.contains_key(&key) {
            return false;
        }
        self.parked.insert(key, project);
        true
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &StudioProject)> {
        self.parked
            .iter()
            .map(|(key, project)| (key.as_str(), project))
    }

    pub fn begin_dirty(&mut self) -> Result<Vec<(String, crate::project::PendingSave)>> {
        let mut pending = Vec::new();
        for (key, project) in &mut self.parked {
            if project.is_dirty() {
                let save = project
                    .begin_save()
                    .with_context(|| tr!("project.errors.failed_save_place_key", key = key))?;
                pending.push((key.clone(), save));
            }
        }
        Ok(pending)
    }

    pub fn finish_save(
        &mut self,
        key: &str,
        saved: crate::project::SavedFiles,
    ) -> Option<Result<()>> {
        let project = self.parked.get_mut(key)?;
        Some(
            project
                .finish_save(saved)
                .with_context(|| tr!("project.errors.failed_save_place_key", key = key)),
        )
    }

    pub fn save_dirty(&mut self) -> Result<Vec<PathBuf>> {
        let mut written = Vec::new();
        for (key, project) in &mut self.parked {
            if !project.is_dirty() {
                continue;
            }
            project
                .save()
                .with_context(|| tr!("project.errors.failed_save_place_key", key = key))?;
            written.extend(project.last_written().iter().cloned());
        }
        Ok(written)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadProgress {
    pub stage: &'static str,
    pub build: BuildProgress,
}

static LOADERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Loader;

impl Loader {
    fn begin() -> Self {
        LOADERS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Loader
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        LOADERS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

pub fn wait_for_scene_loaders() {
    while LOADERS.load(std::sync::atomic::Ordering::Acquire) > 0 {
        asterune_platform::thread::sleep(asterune_platform::time::Duration::from_millis(1));
    }
}

pub enum LoadPoll {
    Busy(LoadProgress),
    Done(Result<StudioProject>),
}

pub struct SceneLoad {
    key: String,
    started: Instant,
    progress: Arc<Mutex<LoadProgress>>,
    receiver: Receiver<Result<StudioProject>>,
    result: Option<Result<StudioProject>>,
}

impl SceneLoad {
    pub fn start(root: &Path, key: &str, leaving: Option<Box<dyn FnOnce() + Send>>) -> Self {
        let progress = Arc::new(Mutex::new(LoadProgress {
            stage: "measuring",
            build: BuildProgress::default(),
        }));
        let (sender, receiver) = mpsc::channel();
        let root = root.to_path_buf();
        let owned_key = key.to_owned();
        let shared = Arc::clone(&progress);
        let loader = Loader::begin();
        asterune_platform::thread::start(format!("open-place-{key}"), move || {
            let _loader = loader;
            let mut observer = |build: &BuildProgress| {
                if let Ok(mut progress) = shared.lock() {
                    progress.stage = "reading";
                    progress.build = build.clone();
                }
            };
            #[cfg(any(test, feature = "test-support"))]
            crate::test_support::wait_for_scene_loads();
            let result = StudioProject::open_scene_observed(&root, &owned_key, Some(&mut observer));
            let leaving = leaving.and_then(|leaving| {
                asterune_platform::thread::Builder::new()
                    .name("leave-place".to_owned())
                    .spawn(leaving)
                    .ok()
            });
            if let Ok(mut progress) = shared.lock() {
                progress.stage = "building";
            }
            if let Ok(project) = &result {
                project.document().arena().prepare_viewport_meshes();
                project.shared_bytes_warmer()();
            }
            if let Some(leaving) = leaving {
                let _ = leaving.join();
            }
            let _ = sender.send(result);
        })
        .expect("spawn the place loader");
        Self {
            key: key.to_owned(),
            started: Instant::now(),
            progress,
            receiver,
            result: None,
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn elapsed(&self) -> asterune_platform::time::Duration {
        self.started.elapsed()
    }

    pub fn finished(&mut self) -> bool {
        if self.result.is_some() {
            return true;
        }
        match self.receiver.try_recv() {
            Ok(result) => self.result = Some(result),
            Err(TryRecvError::Disconnected) => {
                self.result = Some(Err(anyhow!(
                    "{}",
                    tr!("project.messages.place_loader_stopped_without_result")
                )));
            }
            Err(TryRecvError::Empty) => return false,
        }
        true
    }

    pub fn progress(&self) -> LoadProgress {
        self.progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default()
    }

    pub fn poll(&mut self) -> LoadPoll {
        if self.finished() {
            LoadPoll::Done(
                self.result
                    .take()
                    .expect("finished means the result is here"),
            )
        } else {
            LoadPoll::Busy(self.progress())
        }
    }

    pub fn take(mut self) -> Result<StudioProject> {
        if !self.finished() {
            bail!("{}", tr!("project.labels.place_loading_progress"));
        }
        self.result
            .take()
            .expect("finished means the result is here")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneSpec {
    pub key: String,
    pub name: String,
    pub summary: String,
    pub tags: Vec<String>,
}

pub fn key_from_name(name: &str) -> String {
    let mut key = String::with_capacity(name.len());
    let mut pending_hyphen = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            if pending_hyphen && !key.is_empty() {
                key.push('-');
            }
            pending_hyphen = false;
            key.push(character.to_ascii_lowercase());
        } else {
            pending_hyphen = true;
        }
    }
    key
}

fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() {
        bail!(
            "{}",
            tr!("project.messages.place_key_required_use_short_lowercase_name")
        );
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        bail!(
            "{}",
            tr!("project.errors.invalid_place_key_key_use_z0_9", key = key)
        );
    }
    Ok(())
}

pub fn create_game_scene(root: &Path, spec: &SceneSpec) -> Result<PathBuf> {
    validate_key(&spec.key)?;
    if !game::is_game_project(root) {
        bail!(
            "{}",
            tr!(
                "project.errors.root_not_game_project",
                root = root.display().to_string()
            )
        );
    }
    if game::read_manifest(root)
        .map(|manifest| manifest.scene(&spec.key).is_some())
        .unwrap_or(false)
    {
        bail!(
            "{}",
            tr!("project.messages.place_key_already_exists", key = spec.key)
        );
    }
    let about = asterune_game_core::scene::SceneAbout {
        title: spec.name.trim().to_owned(),
        summary: spec.summary.trim().to_owned(),
        tags: spec
            .tags
            .iter()
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| !tag.is_empty())
            .collect(),
        meta: serde_json::Value::Null,
        features: None,
    };
    layout::create_scene(root, &spec.key, about).map_err(|error| anyhow!("{error}"))
}

pub fn set_start_scene(root: &Path, key: &str) -> Result<()> {
    let manifest = game::read_manifest(root).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                "project.errors.failed_read_game_root_error",
                root = root.display().to_string(),
                error = error.to_string()
            )
        )
    })?;
    if manifest.scene(key).is_none() {
        bail!(
            "{}",
            tr!("project.errors.place_key_not_found_game", key = key)
        );
    }
    crate::project::set_manifest_field(root, "start", key.into()).map(|_| ())
}

fn beside_keys(current: &StudioProject) -> Vec<String> {
    current
        .document()
        .beside()
        .into_iter()
        .map(|(_, key)| key)
        .collect()
}

type BesidePiece = (
    crate::project::SourceScene,
    asterune_game_core::instance::InstanceArena,
    asterune_game_core::instance::InstanceId,
);

fn beside_pieces(current: &StudioProject, parked: &OpenScenes) -> Result<Vec<BesidePiece>> {
    let mut pieces = Vec::new();
    for place in std::iter::once(current).chain(parked.parked.values()) {
        let beside = place.document().beside();
        if beside.is_empty() {
            continue;
        }
        let arena = place.document().arena().share();
        for (id, key) in beside {
            let source = place.source_scene(&key)?;
            if source.editable {
                pieces.push((source, arena.share(), id));
            }
        }
    }
    Ok(pieces)
}

fn beside_overlay(
    project: &Path,
    pieces: &[BesidePiece],
) -> Result<asterune_game_core::layout::Overlay> {
    let mut overlay = asterune_game_core::layout::Overlay::new();
    for (source, arena, id) in pieces {
        overlay.extend(
            source
                .overlay_with_content(project, arena, *id)
                .with_context(|| {
                    format!("scene '{}' loaded alongside the active scene", source.named)
                })?,
        );
    }
    Ok(overlay)
}

pub fn pack_open_game(current: &StudioProject, parked: &OpenScenes) -> Result<Vec<u8>> {
    pack_game(current, parked, false)
}

pub fn pack_open_game_authored(current: &StudioProject, parked: &OpenScenes) -> Result<Vec<u8>> {
    pack_game(current, parked, true)
}

fn pack_game(current: &StudioProject, parked: &OpenScenes, authored: bool) -> Result<Vec<u8>> {
    GameSnapshot::take(current, parked)?.pack(authored)
}

pub fn pack_open_game_local(current: &StudioProject, parked: &OpenScenes) -> Result<Vec<u8>> {
    let manifest = current
        .game()
        .cloned()
        .ok_or_else(|| anyhow!("{}", tr!("common.labels.game_project_required")))?;
    let mut overlay = beside_overlay(current.root(), &beside_pieces(current, parked)?)?;
    for (_, place) in parked.iter() {
        if place.is_dirty() {
            overlay.extend(place.recovery_overlay()?);
        }
    }
    if current.is_dirty() {
        overlay.extend(current.recovery_overlay()?);
    }
    let overlay = std::sync::Arc::new(overlay);
    let root = current.root().to_path_buf();
    let scenes = manifest
        .scenes
        .iter()
        .map(|entry| {
            BundleScene::from_source_with(
                entry.clone(),
                root.clone(),
                std::sync::Arc::clone(&overlay),
            )
        })
        .collect();
    let mut bundle = GameBundle {
        manifest,
        scenes,
        additive: beside_keys(current),
        settings: asterune_game_core::project_settings::SettingsLayers::read_project(&root).0,
        packages: Vec::new(),
        input: Vec::new(),
    };
    game::add_packages_with(&mut bundle, &root, Some(&*overlay))?;
    Ok(game::save_bundle(&bundle))
}

pub struct GameSnapshot {
    manifest: GameManifest,
    root: PathBuf,
    current_key: Option<String>,
    current: SceneSnapshot,
    parked: BTreeMap<String, SceneSnapshot>,
    additive: Vec<String>,
    package_overlay: asterune_game_core::layout::Overlay,
    beside: Vec<BesidePiece>,
}

impl GameSnapshot {
    pub fn take(current: &StudioProject, parked: &OpenScenes) -> Result<Self> {
        let manifest = current
            .game()
            .ok_or_else(|| anyhow!("{}", tr!("common.labels.game_project_required")))?
            .clone();
        let mut package_overlay = asterune_game_core::layout::Overlay::new();
        for place in std::iter::once(current).chain(parked.parked.values()) {
            if place.package_scene().is_some() && place.is_dirty() {
                package_overlay.extend(place.recovery_overlay()?);
            }
        }
        Ok(Self {
            package_overlay,
            beside: beside_pieces(current, parked)?,
            root: current.root().to_path_buf(),
            current_key: current.scene_key().map(str::to_owned),
            current: SceneSnapshot::of(current),
            parked: parked
                .parked
                .iter()
                .map(|(key, project)| (key.clone(), SceneSnapshot::of(project)))
                .collect(),
            additive: beside_keys(current),
            manifest,
        })
    }

    pub fn manifest(&self) -> &GameManifest {
        &self.manifest
    }

    pub fn pack(&self, authored: bool) -> Result<Vec<u8>> {
        let beside = beside_overlay(&self.root, &self.beside)?;
        let mut scenes = Vec::with_capacity(self.manifest.scenes.len());
        for entry in &self.manifest.scenes {
            let astx = if self.current_key.as_deref() == Some(entry.key.as_str()) {
                self.current.astx(authored)?
            } else if let Some(place) = self.parked.get(&entry.key) {
                place.astx_with_shared(&self.current, authored)?
            } else {
                let world = self.build_scene(&entry.key, &beside).map_err(|error| {
                    anyhow!(
                        "{}",
                        tr!(
                            "project.errors.failed_build_place_key_error",
                            key = entry.key.to_string(),
                            error = error.to_string()
                        )
                    )
                })?;
                save_astx(world.instances()).with_context(|| {
                    tr!(
                        "project.messages.place_key_too_large_serialize",
                        key = entry.key
                    )
                })?
            };
            scenes.push(BundleScene::packed(entry.clone(), astx));
        }
        let mut bundle = GameBundle {
            manifest: self.manifest.clone(),
            scenes,
            additive: if authored {
                Vec::new()
            } else {
                self.additive.clone()
            },
            settings: asterune_game_core::project_settings::SettingsLayers::read_project(
                &self.root,
            )
            .0,
            packages: Vec::new(),
            input: Vec::new(),
        };
        let mut overlay = beside;
        overlay.extend(
            self.package_overlay
                .iter()
                .map(|(path, bytes)| (path.clone(), bytes.clone())),
        );
        game::add_packages_with(&mut bundle, &self.root, Some(&overlay))?;
        Ok(game::save_bundle(&bundle))
    }

    fn build_scene(
        &self,
        key: &str,
        overlay: &layout::Overlay,
    ) -> Result<asterune_game_core::World> {
        if overlay.is_empty() {
            return Ok(game::build_scene_world(&self.root, key)?);
        }
        let options = layout::ReadOptions {
            overlay: Some(overlay),
            cache: false,
            ..layout::ReadOptions::default()
        };
        let (mut world, files, _) = layout::read_scene_world_with(&self.root, key, &options)
            .map_err(|error| anyhow!("{error}"))?;
        layout::rooted(world.instances_mut(), &files.project_id, key);
        Ok(world)
    }
}

#[cfg(test)]
mod tests;
