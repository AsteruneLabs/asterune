use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use asterune_core_types::assets::{
    self, AssetIndex, AssetKind, AssetPath, IndexEntry, MAX_AUDIO_SECONDS, MAX_IMAGE_EDGE,
    MAX_MATERIALS, MAX_NAME_CHARS, MaterialAsset, MaterialMaps, MaterialTuning, sha256_hex,
};
use asterune_core_types::enums::MATERIALS;
use asterune_game_core::instance::{InstanceArena, InstanceId, InstanceNode};
use asterune_game_core::reflection::{self, Variant};
use asterune_project_assets as project_assets;
use asterune_text as text_metrics;
use sha2::{Digest, Sha256};

use crate::i18n::tr;
use crate::{StudioDocument, StudioProject, atomic_file};

mod folders;
mod import;
mod listing;
mod materials;
pub(crate) mod references;
mod storage;

pub use self::folders::*;
pub use self::import::*;
pub use self::listing::*;
pub use self::materials::*;
pub use self::references::*;
pub use self::storage::*;

pub fn root(project: &StudioProject) -> PathBuf {
    root_of(project.root())
}

pub fn root_of(project: &Path) -> PathBuf {
    project.join(assets::ASSETS_DIRECTORY)
}

#[cfg(test)]
mod tests;
