use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::assets::{self, AssetKind, MaterialAsset};
use crate::blobs::{BlobError, BlobHash, BlobKind, BlobSource, BlobStore};
use crate::instance::{ClassId, InstanceArena};

use super::{ReadOptions, read_scene_world_with, write_scene};

mod content;
mod library;
pub use content::{ScriptSyntax, SyntaxError};
pub use library::UnusedAsset;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub place: Option<String>,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct CheckReport {
    pub problems: Vec<Problem>,
    pub warnings: Vec<Problem>,
    pub unreferenced: Vec<PathBuf>,
    pub unused_assets: Vec<UnusedAsset>,
    pub missing_ids: Vec<String>,
    pub places: usize,
    pub blobs: usize,
}

impl CheckReport {
    pub fn is_clean(&self) -> bool {
        self.problems.is_empty()
    }
}

struct Recording {
    store: BlobStore,
    used: Mutex<HashSet<(BlobKind, BlobHash)>>,
}

impl BlobSource for Recording {
    fn blob(&self, kind: BlobKind, hash: BlobHash) -> Result<Arc<[u8]>, BlobError> {
        self.used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((kind, hash));
        self.store.blob(kind, hash)
    }
}

fn check_materials(root: &Path, report: &mut CheckReport) {
    let assets = root.join(assets::ASSETS_DIRECTORY);
    let library = assets::scan(&assets);
    for found in library.of_kind(AssetKind::Material) {
        let directory = found.path.join(&assets);
        let said = |message: String| Problem {
            place: None,
            message: format!("{}: {message}", found.path),
        };
        match MaterialAsset::read(&directory) {
            Ok(material) => {
                let unknown = material.unknown.iter();
                report
                    .warnings
                    .extend(unknown.map(|key| said(key.to_string())));
                for (_, file) in material.maps.files() {
                    if let Err(error) = MaterialAsset::map_file(&directory, file) {
                        report.problems.push(said(error.to_string()));
                    }
                }
            }
            Err(error) => report.problems.push(said(error.to_string())),
        }
    }
}

pub fn check_project(
    root: &Path,
    prune: bool,
    others: &[PathBuf],
) -> Result<CheckReport, super::LayoutError> {
    let manifest = super::read_manifest(root)?;
    let mut report = CheckReport::default();
    let recording = Recording {
        store: BlobStore::of_project(root),
        used: Mutex::new(HashSet::new()),
    };
    let mut complete = true;
    let mut contents = content::Contents::new(root);
    for entry in &manifest.scenes {
        report.places += 1;
        let key = entry.key.clone();
        let options = ReadOptions {
            blobs: Some(&recording),
            cache: false,
            strict: true,
            ..ReadOptions::default()
        };
        let (mut world, files) = match read_scene_world_with(root, &key, &options) {
            Ok((world, files, _)) => (world, files),
            Err(error) => {
                complete = false;
                report.problems.push(Problem {
                    place: Some(key),
                    message: error.to_string(),
                });
                continue;
            }
        };
        for warning in &files.warnings {
            report.problems.push(Problem {
                place: Some(key.clone()),
                message: warning.clone(),
            });
        }
        report.missing_ids.extend(files.pending.iter().cloned());
        for missing in crate::instance::missing_material_variants(&world) {
            report.warnings.push(Problem {
                place: Some(key.clone()),
                message: missing.to_string(),
            });
        }
        for message in parenting(world.instances()) {
            report.problems.push(Problem {
                place: Some(key.clone()),
                message,
            });
        }
        contents.scan(&mut world, &files, &mut report);
    }
    contents.finish(&mut report);
    if let Err(error) = crate::packages::resolve_project(root) {
        report.problems.push(Problem {
            place: None,
            message: format!("packages: {error}"),
        });
    }
    let (_, problems) = crate::project_settings::SettingsLayers::read_project(root);
    for problem in problems {
        report.problems.push(Problem {
            place: None,
            message: format!(
                "{}: {}{}",
                crate::project_settings::SETTINGS_FILE,
                if problem.at.is_empty() {
                    String::new()
                } else {
                    format!("{}: ", problem.at)
                },
                problem.reason
            ),
        });
    }
    check_materials(root, &mut report);
    let used = recording
        .used
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut library = library::Library::new(root);
    library.read_project();
    let mut named = HashSet::new();
    for other in others {
        let mut read = |bytes: &[u8]| {
            named.extend(blobs_named(bytes));
            library.read(bytes);
        };
        if let Err(error) = each_file(other, &mut read) {
            complete = false;
            report.problems.push(Problem {
                place: None,
                message: format!("{}: {error}", other.display()),
            });
        }
    }
    for (kind, hash, path) in recording.store.list() {
        report.blobs += 1;
        let wanted = used.contains(&(kind, hash)) || named.contains(&hash);
        match recording.store.read(kind, hash) {
            Ok(bytes) if BlobHash::of(&bytes) == hash => {
                if wanted {
                    library.read(&bytes);
                }
            }
            Ok(_) => report.problems.push(Problem {
                place: None,
                message: format!(
                    "{} does not hold what its name says (its hash differs)",
                    path.display()
                ),
            }),
            Err(error) => report.problems.push(Problem {
                place: None,
                message: error.to_string(),
            }),
        }
        if complete && !wanted {
            if prune {
                let _ = asterune_platform::fs::remove_file(&path);
                if let Some(parent) = path.parent() {
                    let _ = asterune_platform::fs::remove_dir(parent);
                }
            }
            report.unreferenced.push(path);
        }
    }
    if complete {
        report.unused_assets = library.unused();
        if prune {
            delete_imported(root, &report.unused_assets)?;
        }
    }
    if !complete && prune {
        report.problems.push(Problem {
            place: None,
            message: "nothing was pruned: a file failed to read, so what uses them is not known"
                .into(),
        });
    }
    report.missing_ids.sort();
    report.missing_ids.dedup();
    Ok(report)
}

pub fn unused_imported_pictures(root: &Path, others: &[PathBuf]) -> Vec<UnusedAsset> {
    let mut library = library::Library::of_imports(root);
    let mut found = library.unused();
    if found.is_empty() {
        return found;
    }
    library.read_project();
    found = library.unused();
    if found.is_empty() {
        return found;
    }
    for other in others {
        if each_file(other, &mut |bytes| library.read(bytes)).is_err() {
            return Vec::new();
        }
    }
    let blobs = BlobStore::of_project(root);
    for (kind, hash, _) in blobs.list() {
        match blobs.read(kind, hash) {
            Ok(bytes) => library.read(&bytes),
            Err(_) => return Vec::new(),
        }
    }
    library.unused()
}

pub fn delete_imported(root: &Path, unused: &[UnusedAsset]) -> Result<usize, super::LayoutError> {
    let mut deleted = 0;
    for asset in unused.iter().filter(|asset| asset.imported) {
        if asterune_platform::fs::remove_file(root.join(&asset.path)).is_ok() {
            deleted += 1;
        }
        let meta = format!("{}{}", asset.path, crate::assets::META_SUFFIX);
        let _ = asterune_platform::fs::remove_file(root.join(meta));
    }
    if deleted > 0 {
        renew_assets_module(root)?;
    }
    Ok(deleted)
}

fn renew_assets_module(root: &Path) -> Result<(), super::LayoutError> {
    use super::assets_module::{ASTRA_MODULE, rust_module_path};
    let rust = crate::packages::project_language(root) == crate::packages::Language::Rust;
    let module = if rust {
        rust_module_path(root)
    } else {
        Some(root.join(ASTRA_MODULE))
    };
    if module.is_some_and(asterune_platform::fs::exists) {
        super::write_assets_module(root, rust)?;
    }
    Ok(())
}

fn each_file(path: &Path, read: &mut impl FnMut(&[u8])) -> std::io::Result<()> {
    if !asterune_platform::fs::exists(path) {
        return Ok(());
    }
    if asterune_platform::fs::is_dir(path) {
        for entry in asterune_platform::fs::read_dir(path)? {
            each_file(&entry?.path(), read)?;
        }
        return Ok(());
    }
    read(&asterune_platform::fs::read(path)?);
    Ok(())
}

fn blobs_named(bytes: &[u8]) -> impl Iterator<Item = BlobHash> {
    bytes
        .split(|byte| !byte.is_ascii_hexdigit())
        .filter_map(|word| BlobHash::parse(std::str::from_utf8(word).ok()?))
}

fn parenting(arena: &InstanceArena) -> Vec<String> {
    let mut problems = Vec::new();
    for node in arena.iter() {
        let Some(parent) = node.parent.and_then(|parent| arena.get(parent)) else {
            continue;
        };
        if parent.class == ClassId::DataModel {
            continue;
        }
        let verdict = crate::api::can_parent(node.class.name(), parent.class.name());
        if verdict != crate::api::Containment::Allowed {
            let path = arena
                .full_name(node.id)
                .unwrap_or_else(|| node.name.clone());
            problems.push(format!(
                "{path}: a {} cannot be in a {}",
                node.class.name(),
                parent.class.name()
            ));
        }
    }
    problems
}

pub fn format_project(root: &Path, rust: bool) -> Result<Vec<String>, super::LayoutError> {
    let manifest = super::read_manifest(root)?;
    let mut written: BTreeSet<String> = BTreeSet::new();
    for entry in &manifest.scenes {
        let options = ReadOptions {
            cache: false,
            strict: true,
            ..ReadOptions::default()
        };
        let (mut world, files, _) = read_scene_world_with(root, &entry.key, &options)?;
        let unkept: Vec<&String> = files
            .warnings
            .iter()
            .filter(|warning| warning.ends_with("a write would drop it"))
            .collect();
        if !unkept.is_empty() {
            return Err(super::LayoutError::Layout(format!(
                "{} property values would be lost; fix them first:\n{}",
                unkept.len(),
                unkept
                    .iter()
                    .map(|warning| warning.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            )));
        }
        let before = files.files.clone();
        let after = write_scene(root, &files, world.instances_mut(), false)?;
        for (path, stamp) in &after.files {
            if before.get(path).is_none_or(|old| old.hash != stamp.hash) {
                written.insert(path.clone());
            }
        }
    }
    let settings_path = root.join(crate::project_settings::SETTINGS_FILE);
    if let Ok(text) = asterune_platform::fs::read_to_string(&settings_path) {
        let (layers, problems) = crate::project_settings::SettingsLayers::from_project_json(&text);
        let canonical = layers.project_json();
        if problems.is_empty() && canonical != text {
            asterune_platform::fs::write(&settings_path, canonical)
                .map_err(|error| super::LayoutError::Io(settings_path.clone(), error))?;
            written.insert(crate::project_settings::SETTINGS_FILE.to_owned());
        }
    }
    super::git::write_git_files(root, rust)
        .map_err(|error| super::LayoutError::Io(root.to_path_buf(), error))?;
    write_sourcemap(root)?;
    if let Some(path) = super::write_actions_module(root, rust)? {
        written.insert(super::relative_path(root, &path));
    }
    if let Some(path) = super::write_assets_module(root, rust)? {
        written.insert(super::relative_path(root, &path));
    }
    crate::blobs::flush_background();
    Ok(written.into_iter().collect())
}

pub fn write_sourcemap(root: &Path) -> Result<(), super::LayoutError> {
    let manifest = super::read_manifest(root)?;
    let (world, files) = super::read_scene_world(root, &manifest.start)?;
    write_sourcemap_of(
        root,
        &manifest.name,
        world.instances(),
        world.data_model.root,
        &files,
    )
}

pub fn write_sourcemap_of(
    root: &Path,
    name: &str,
    arena: &InstanceArena,
    data_model: crate::instance::InstanceId,
    files: &super::SceneFiles,
) -> Result<(), super::LayoutError> {
    let is_script = |class: ClassId| class.is_a("LuaSourceContainer") || class.is_a("BaseScript");
    let file_of = |id: crate::instance::InstanceId| -> Vec<String> {
        let Some(stored) = arena.unique_id(id).and_then(|uid| files.stored(uid)) else {
            return Vec::new();
        };
        match stored.storage {
            super::Storage::Script => vec![stored.path.clone()],
            super::Storage::Directory => files
                .files_under(&stored.path)
                .filter(|path| {
                    path[stored.path.len() + 1..]
                        .strip_prefix("init.")
                        .is_some_and(|rest| rest.ends_with(".astra") && !rest.contains('/'))
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    };
    fn node(
        arena: &InstanceArena,
        id: crate::instance::InstanceId,
        is_script: &dyn Fn(ClassId) -> bool,
        file_of: &dyn Fn(crate::instance::InstanceId) -> Vec<String>,
    ) -> Option<serde_json::Value> {
        let instance = arena.get(id)?;
        let children: Vec<serde_json::Value> = arena
            .children(id)
            .into_iter()
            .filter_map(|child| node(arena, child, is_script, file_of))
            .collect();
        if children.is_empty() && !is_script(instance.class) {
            return None;
        }
        let mut value =
            serde_json::json!({ "name": instance.name, "className": instance.class.name() });
        let paths = file_of(id);
        if !paths.is_empty() {
            value["filePaths"] = serde_json::json!(paths);
        }
        if !children.is_empty() {
            value["children"] = serde_json::Value::Array(children);
        }
        Some(value)
    }
    let mut map = node(arena, data_model, &is_script, &file_of)
        .unwrap_or_else(|| serde_json::json!({ "className": "DataModel" }));
    map["name"] = serde_json::json!(name);
    let mut text = serde_json::to_string_pretty(&map).expect("plain JSON");
    text.push('\n');
    let path = root.join("sourcemap.json");
    if asterune_platform::fs::read(&path).ok().as_deref() == Some(text.as_bytes()) {
        return Ok(());
    }
    asterune_fs::atomic::write(&path, text.as_bytes())
        .map_err(|error| super::LayoutError::Io(path, error))
}
