use asterune_platform::fs;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use asterune_game_core::game::{self, GameManifest};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
use asterune_game_core::layout::{self, SceneFiles};
use serde::{Deserialize, Serialize};

use crate::StudioDocument;
use crate::i18n::tr;

pub mod application;
mod assets;
mod backing;
mod load;
mod manifest;
pub mod native_modules;
mod paths;
mod pull;
pub use pull::{Choice, PendingPull, Pulled};
mod save;
pub use save::{PendingSave, SaveStage, SavedFiles};
mod shared;
pub mod workspace;

pub use application::{APPLICATION_FILE, AppManifest};
pub use assets::{PREVIEW_LIMIT, Preview, PreviewPart, preview_of, scene_preview};
use asterune_game_core::instance::InstanceComponent;
use asterune_player_meta::player::VrSupport;
pub use backing::{PackageScene, SourceScene};
pub use load::{BuildProgress, NEW_SCENE_KEY, package_scene};
pub use shared::{SceneSnapshot, roots as shared_roots};

use crate::session::watch::Target;
use crate::{atomic_file, core_scripts};

use backing::{Backing, SceneBacking, SceneLocation};
pub use manifest::*;
use paths::*;

pub struct StudioProject {
    root: PathBuf,
    manifest: ProjectManifest,
    document: StudioDocument,
    backing: Backing,
    written: Vec<PathBuf>,
    subtree_bytes: std::sync::Arc<shared::SubtreeBytes>,
}

impl StudioProject {
    pub fn game(&self) -> Option<&GameManifest> {
        self.backing.location().map(|location| &location.manifest)
    }

    pub fn package_scene(&self) -> Option<&PackageScene> {
        self.backing.location()?.package.as_ref()
    }

    pub fn content_owner(&self) -> Option<&Path> {
        self.package_scene().map(|package| package.root.as_path())
    }

    pub fn scene(&self) -> Option<&game::SceneEntry> {
        let key = self.scene_key()?;
        self.game()?.scene(key)
    }

    pub fn sources(&self) -> Vec<PathBuf> {
        let Some(location) = self.backing.location() else {
            return Vec::new();
        };
        let (root, key) = match &location.package {
            Some(package) => (package.root.as_path(), package.scene.as_str()),
            None => (self.root.as_path(), location.key.as_str()),
        };
        let scene = root.join(layout::Scope::Scene(key.to_owned()).directory());
        layout::GAME_ROOTS
            .iter()
            .map(|name| root.join(name))
            .chain([scene.clone(), scene.with_extension("json")])
            .filter(|path| fs::exists(path))
            .collect()
    }

    pub fn scene_key(&self) -> Option<&str> {
        self.backing
            .location()
            .map(|location| location.key.as_str())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn project_id(&self) -> &str {
        match self.game() {
            Some(game) => &game.project_id,
            None => &self.manifest.project_id,
        }
    }

    pub fn manifest(&self) -> &ProjectManifest {
        &self.manifest
    }

    pub fn manifest_mut(&mut self) -> &mut ProjectManifest {
        &mut self.manifest
    }

    pub fn application(&self) -> Result<application::AppManifest> {
        application::read(&self.root)
    }

    pub fn display_name(&self) -> String {
        self.game()
            .map(|game| game.name.clone())
            .unwrap_or_else(|| self.manifest.name.clone())
    }

    pub fn manifest_is_writable(&self) -> bool {
        true
    }

    pub fn write_manifest(&mut self) -> Result<PathBuf> {
        let name = self
            .manifest
            .name
            .split(" — ")
            .next()
            .unwrap_or(&self.manifest.name)
            .to_owned();
        let path =
            manifest::set_manifest_field(&self.root, "name", serde_json::Value::String(name))?;
        let title = self.manifest.name.clone();
        self.refresh_game()?;
        self.manifest.name = title;
        Ok(path)
    }

    pub fn is_dirty(&self) -> bool {
        self.document.is_dirty()
    }

    pub fn document(&self) -> &StudioDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut StudioDocument {
        &mut self.document
    }

    pub fn last_written(&self) -> &[PathBuf] {
        &self.written
    }

    pub fn last_left_alone(&self) -> &[String] {
        &[]
    }

    pub fn shared_content(&self) -> Vec<(String, InstanceId)> {
        self.shared_content_in(self.document.arena(), self.document.root())
    }

    pub fn note_template(
        &mut self,
        template: std::sync::Arc<asterune_game_core::scene::SceneTemplate>,
    ) {
        if let Backing::Place(backing) = &mut self.backing {
            backing
                .files
                .templates
                .insert(template.key.clone(), template);
        }
    }

    pub fn set_scene_features(&mut self, features: Vec<String>) -> Result<PathBuf> {
        let Backing::Place(backing) = &mut self.backing else {
            bail!("{}", tr!("project.errors.no_open_scene"));
        };
        if backing.location.package.is_some() {
            bail!("{}", tr!("project.errors.package_scene_features"));
        }
        let file = layout::set_scene_features(&self.root, &backing.location.key, &features)
            .map_err(|error| anyhow!("{error}"))?;
        crate::session::watch::note_own_write(&file);
        backing.files.about.features = (!features.is_empty()).then_some(features);
        self.refresh_game()?;
        Ok(file)
    }

    pub fn note_scene_about(
        &mut self,
        key: &str,
        title: &str,
        summary: &str,
        tags: &[String],
    ) -> Result<()> {
        if let Backing::Place(backing) = &mut self.backing
            && backing.location.package.is_none()
            && backing.location.key == key
        {
            backing.files.about.title = title.trim().to_owned();
            backing.files.about.summary = summary.trim().to_owned();
            backing.files.about.tags = tags.to_vec();
        }
        self.refresh_game()
    }

    pub fn files(&self) -> Option<&SceneFiles> {
        match &self.backing {
            Backing::Place(backing) => Some(&backing.files),
            _ => None,
        }
    }

    pub fn refresh_astra_workspace(&self, scaffold: bool) {
        let Backing::Place(backing) = &self.backing else {
            return;
        };
        if rust_project(&self.root) {
            return;
        }
        if scaffold && let Err(error) = workspace::scaffold(&self.root) {
            tracing::warn!(%error, "Failed to initialize Astra editor workspace");
        }
        workspace::write_sourcemap(
            &self.root,
            &self.manifest.name,
            self.document.arena().share(),
            self.document.root(),
            backing.files.clone(),
        );
    }

    pub fn refresh_assets_module(&self) {
        if !matches!(self.backing, Backing::Place(_)) {
            return;
        }
        let rust = rust_project(&self.root);
        if let Err(error) = asterune_game_core::layout::write_assets_module(&self.root, rust) {
            tracing::warn!(%error, "Failed to write Assets module");
        }
        if let Err(error) = asterune_game_core::layout::write_actions_module(&self.root, rust) {
            tracing::warn!(%error, "Failed to write Actions module");
        }
    }

    pub fn text_backed_scripts(&self) -> Vec<InstanceId> {
        let Backing::Place(backing) = &self.backing else {
            return Vec::new();
        };
        let arena = self.document.arena();
        backing
            .files
            .stored
            .iter()
            .filter(|(_, stored)| stored.storage == layout::Storage::Script)
            .filter_map(|(uid, _)| arena.find_by_unique_id(*uid))
            .collect()
    }
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_file::write(path, bytes)
}

pub fn rust_project(root: &Path) -> bool {
    matches!(
        application::read(root).map(|manifest| manifest.runtime.language),
        Ok(asterune_build::Language::Rust)
    )
}

#[cfg(test)]
mod tests;
