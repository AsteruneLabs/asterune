use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::assets::{self, AssetKind, AssetPath};
use crate::layout::assets_module::{self, AssetName};
use crate::layout::{references, relative_path};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UnusedAsset {
    pub path: String,
    pub bytes: u64,
    pub imported: bool,
}

pub(super) struct Library {
    assets: Vec<Listed>,
    by_path: HashMap<String, usize>,
    root: PathBuf,
    complete: bool,
}

struct Listed {
    path: AssetPath,
    key: String,
    name: AssetName,
    used: bool,
}

impl Library {
    pub(super) fn of_imports(root: &Path) -> Self {
        Self::holding(root, AssetPath::written_by_import)
    }

    pub(super) fn new(root: &Path) -> Self {
        Self::holding(root, |_| true)
    }

    fn holding(root: &Path, wanted: impl Fn(&AssetPath) -> bool) -> Self {
        let scan = assets::scan(&root.join(assets::ASSETS_DIRECTORY));
        let assets: Vec<Listed> = scan
            .assets
            .iter()
            .filter(|found| wanted(&found.path))
            .map(|found| Listed {
                key: assets::canonical_key(&found.path.relative()),
                name: AssetName::of(&found.path.relative()),
                used: matches!(
                    found.path.kind(),
                    AssetKind::BakedLighting | AssetKind::Bake
                ),
                path: found.path.clone(),
            })
            .collect();
        Self {
            by_path: assets
                .iter()
                .enumerate()
                .map(|(index, asset)| (asset.key.clone(), index))
                .collect(),
            assets,
            root: root.to_path_buf(),
            complete: scan.completeness.is_authoritative(),
        }
    }

    pub(super) fn read_project(&mut self) {
        if self.assets.is_empty() {
            return;
        }
        for path in references::project_files(&self.root) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if references::generated(&self.root, &path)
                || (name.ends_with(assets::META_SUFFIX)
                    && path.starts_with(self.root.join(assets::ASSETS_DIRECTORY)))
            {
                continue;
            }
            let Ok(bytes) = asterune_platform::fs::read(&path) else {
                self.complete = false;
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            self.read_text(&text);
            if path
                .extension()
                .is_some_and(|extension| extension != "json")
            {
                self.read_code(&text);
            }
        }
        let recipes: Vec<PathBuf> = self
            .assets
            .iter()
            .filter(|asset| matches!(asset.path.kind(), AssetKind::TextureGraph | AssetKind::Bake))
            .map(|asset| asset.path.join(&self.root.join(assets::ASSETS_DIRECTORY)))
            .collect();
        for recipe in recipes {
            match asterune_platform::fs::read(&recipe) {
                Ok(bytes) => self.read(&bytes),
                Err(_) => self.complete = false,
            }
        }
    }

    pub(super) fn read(&mut self, bytes: &[u8]) {
        if !self.assets.is_empty() {
            self.read_text(&String::from_utf8_lossy(bytes));
        }
    }

    fn read_text(&mut self, text: &str) {
        let in_path =
            |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')' | '/');
        for word in text.split(|c| !in_path(c)) {
            let reference = word.strip_prefix("//");
            let word = reference.unwrap_or(word).trim();
            if word.is_empty() || (reference.is_none() && !word.contains(['/', '.'])) {
                continue;
            }
            let key = assets::canonical_key(word);
            let library = format!("{}/", assets::ASSETS_DIRECTORY);
            let key = key.strip_prefix(&library).unwrap_or(&key);
            let mut named = false;
            for end in std::iter::once(key.len()).chain(key.rmatch_indices('/').map(|(at, _)| at)) {
                if let Some(index) = self.by_path.get(&key[..end]) {
                    self.assets[*index].used = true;
                    named = true;
                    break;
                }
            }
            if !named && reference.is_some() {
                for asset in &mut self.assets {
                    asset.used |= asset.key.starts_with(key);
                }
            }
        }
    }

    fn read_code(&mut self, text: &str) {
        for said in assets_module::names_in_code(text) {
            for asset in &mut self.assets {
                asset.used |= asset.name.is_named_by(&said);
            }
        }
    }

    pub(super) fn unused(&self) -> Vec<UnusedAsset> {
        if !self.complete {
            return Vec::new();
        }
        self.assets
            .iter()
            .filter(|asset| !asset.used)
            .map(|asset| {
                let file = asset.path.join(&self.root.join(assets::ASSETS_DIRECTORY));
                UnusedAsset {
                    path: relative_path(&self.root, &file),
                    bytes: size(&file),
                    imported: asset.path.written_by_import(),
                }
            })
            .collect()
    }
}

fn size(path: &Path) -> u64 {
    if asterune_platform::fs::is_dir(path) {
        return asterune_platform::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| size(&entry.path()))
            .sum();
    }
    asterune_platform::fs::metadata(path).map_or(0, |metadata| metadata.len())
}
