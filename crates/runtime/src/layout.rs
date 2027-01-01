pub mod assets_module;
pub mod cache;
pub mod check;
pub mod data;
pub mod git;
pub mod manifest;
pub mod merge;
pub mod names;
mod read;
pub mod references;
mod scenes;
pub mod templates;
pub use assets_module::{write_actions_module, write_assets_module};
pub use references::{
    Reference, Renamed, asset_references, delete_scene, package_references, rename_scene,
    scene_references,
};
pub use scenes::{MadeScene, SceneDependencies, dependency_cycles, make_scene, scene_dependencies};
mod write;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub use read::{
    ChangedScenes, Overlay, ReadOptions, ReadStats, package_overlay_prefix, package_project_id,
    read_changed_scenes, read_game_world, read_package_scene, read_package_scene_template,
    read_package_scene_world, read_package_world, read_package_world_with, read_scene_template,
    read_scene_world, read_scene_world_with, read_scope_scripts, scene_key_free, scene_keys,
};
pub use write::{
    Changes, FileEvent, SaveOptions, SavePlan, apply_plan, ensure_new_scene_ids, ensure_scene_ids,
    give_assigned_ids, plan_save, write_scene,
};

pub use manifest::{
    MANIFEST_FILE, create_scene, read_manifest, scene_root_file, set_scene_about,
    set_scene_features,
};

pub use crate::scene::{SCENE_FILE, SCENES_DIRECTORY};

pub use asterune_astra_project::package::GAME_ROOTS;

pub const INIT_FILE: &str = "init.json";

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Scope {
    Game,
    Scene(String),
}

impl Scope {
    pub fn directory(&self) -> String {
        match self {
            Self::Game => String::new(),
            Self::Scene(key) => format!("{SCENES_DIRECTORY}/{key}"),
        }
    }

    pub fn id_scope(&self) -> &str {
        match self {
            Self::Game => "",
            Self::Scene(key) => key,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stamp {
    pub len: u64,
    pub modified_ns: u128,
    pub hash: [u8; 16],
}

impl Stamp {
    pub fn of(bytes: &[u8], meta: Option<&asterune_platform::fs::Metadata>) -> Self {
        Self {
            len: bytes.len() as u64,
            modified_ns: meta.map_or(0, modified_ns),
            hash: crate::blobs::BlobHash::of(bytes).0,
        }
    }
}

pub fn modified_ns(meta: &asterune_platform::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|time| {
            time.duration_since(asterune_platform::time::UNIX_EPOCH)
                .ok()
        })
        .map_or(0, |since| since.as_nanos())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storage {
    Scene,
    Script,
    Directory,
    Service,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stored {
    pub path: String,
    pub storage: Storage,
    pub scope: Scope,
}

#[derive(Clone, Debug, Default)]
pub struct SceneFiles {
    pub project_id: String,
    pub key: String,
    pub directory_scene: bool,
    pub root_uid: Option<u64>,
    pub about: crate::scene::SceneAbout,
    pub files: BTreeMap<String, Stamp>,
    pub stored: HashMap<u64, Stored>,
    pub directories: BTreeSet<u64>,
    pub terrain: HashMap<u64, std::sync::Arc<asterune_core_types::terrain::TerrainField>>,
    pub foliage: HashMap<
        u64,
        std::sync::Arc<BTreeMap<crate::instance::FoliageCell, crate::instance::CellBlob>>,
    >,
    pub pending: BTreeSet<String>,
    pub warnings: Vec<String>,
    pub templates: BTreeMap<String, std::sync::Arc<crate::scene::SceneTemplate>>,
}

impl SceneFiles {
    pub fn stored(&self, unique_id: u64) -> Option<&Stored> {
        self.stored.get(&unique_id)
    }

    pub fn files_under<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a String> + 'a {
        let start = format!("{prefix}/");
        self.files
            .range(start.clone()..)
            .take_while(move |(path, _)| path.starts_with(&start))
            .map(|(path, _)| path)
    }
}

#[derive(Debug)]
pub enum LayoutError {
    Io(PathBuf, std::io::Error),
    Manifest(String),
    Layout(String),
    Scene(PathBuf, crate::serialize::json::SceneFileError),
    Blob(crate::blobs::BlobError),
    Record(crate::place::PlaceError),
    World(String),
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Manifest(message) | Self::Layout(message) | Self::World(message) => {
                f.write_str(message)
            }
            Self::Scene(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Blob(error) => error.fmt(f),
            Self::Record(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LayoutError {}

pub(crate) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> LayoutError + '_ {
    move |error| LayoutError::Io(path.to_path_buf(), error)
}

pub(crate) fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

#[cfg(test)]
pub(crate) mod tests;

const OVERLAY_MAGIC: &[u8; 8] = b"ASTRCV\x01\n";

pub fn world_uid(project_id: &str) -> u64 {
    crate::serialize::json::derived_id(project_id, "", crate::instance::ClassId::World.name())
}

pub fn rooted(arena: &mut crate::instance::InstanceArena, project_id: &str, key: &str) {
    let world = arena
        .iter()
        .find(|node| node.class == crate::instance::ClassId::World && node.parent.is_some())
        .map(|node| node.id);
    if let Some(world) = world {
        crate::scene::flat::reroot(arena, world, key, world_uid(project_id));
    }
}

pub fn encode_overlay(overlay: &Overlay) -> Vec<u8> {
    let mut out = OVERLAY_MAGIC.to_vec();
    out.extend_from_slice(&(overlay.len() as u32).to_le_bytes());
    for (path, bytes) in overlay {
        out.extend_from_slice(&(path.len() as u32).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        match bytes {
            Some(bytes) => {
                out.push(1);
                out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
                out.extend_from_slice(bytes);
            }
            None => out.push(0),
        }
    }
    out
}

pub fn decode_overlay(bytes: &[u8]) -> Option<Overlay> {
    let mut at = 8usize;
    if bytes.get(..8)? != OVERLAY_MAGIC {
        return None;
    }
    let mut take = |n: usize| -> Option<&[u8]> {
        let slice = bytes.get(at..at.checked_add(n)?)?;
        at += n;
        Some(slice)
    };
    let count = u32::from_le_bytes(take(4)?.try_into().ok()?);
    let mut overlay = Overlay::new();
    for _ in 0..count {
        let len = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
        let path = std::str::from_utf8(take(len)?).ok()?.to_owned();
        let present = take(1)?[0] == 1;
        let value = if present {
            let len = u64::from_le_bytes(take(8)?.try_into().ok()?) as usize;
            Some(take(len)?.to_vec())
        } else {
            None
        };
        overlay.insert(path, value);
    }
    Some(overlay)
}

pub(crate) fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}
