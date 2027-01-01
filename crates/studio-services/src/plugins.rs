use asterune_platform::time::{Duration, Instant};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::i18n::tr;

pub mod git;
pub mod manifest;
pub mod scaffold;
pub mod store;
pub mod testing;
pub mod validate;

pub use manifest::{DocumentAccess, Manifest, Permissions};
pub use store::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    Linked,
    Project,
    User,
    Package,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Linked => "linked",
            Self::Project => "project",
            Self::User => "user",
            Self::Package => "package",
        }
    }

    pub fn watched(self) -> bool {
        !matches!(self, Self::Package)
    }
}

#[derive(Clone, Debug)]
pub struct Found {
    pub root: PathBuf,
    pub origin: Origin,
    pub id: String,
    pub key: String,
    pub manifest: Result<Manifest, String>,
    pub shadowed_by: Option<Origin>,
}

impl Found {
    pub fn manifest(&self) -> Option<&Manifest> {
        self.manifest.as_ref().ok()
    }
}

fn read_manifest(root: &Path) -> Result<Manifest, String> {
    let path = root.join(manifest::FILE);
    let text =
        asterune_platform::fs::read_to_string(&path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => "No package.json found in this folder".to_owned(),
            _ => tr!(
                "plugins.errors.failed_read_plugin_toml_error",
                error = error.to_string()
            ),
        })?;
    manifest::parse(&text)
}

fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut folders = Vec::new();
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !asterune_platform::fs::is_dir(&path) || name.starts_with('.') {
            continue;
        }
        if name.starts_with('@') {
            folders.extend(folders_in(&path));
        } else if asterune_platform::fs::is_file(path.join(manifest::FILE)) {
            folders.push(path);
        }
    }
    folders.sort();
    folders
}

pub const EDITOR_FOLDER: &str = "editor";

pub const PROJECT_SETTINGS_FOLDER: &str = "plugin-settings";

pub fn project_plugin_dirs(project: &Path) -> Vec<PathBuf> {
    use asterune_game_core::packages::Role;
    let Ok(resolution) = asterune_game_core::packages::resolve_project(project) else {
        return Vec::new();
    };
    resolution
        .packages
        .into_iter()
        .filter(|package| package.manifest.roles.contains(&Role::Editor))
        .map(|package| package.root)
        .collect()
}

pub fn discover(project: Option<&Path>, store: &Store) -> Vec<Found> {
    let mut places: Vec<(Origin, PathBuf)> = Vec::new();
    for path in &store.linked {
        places.push((Origin::Linked, path.clone()));
    }
    if let Some(project) = project {
        for path in project_plugin_dirs(project) {
            places.push((Origin::Project, path));
        }
    }
    if let Some(dir) = store::user_dir() {
        for path in folders_in(&dir) {
            places.push((Origin::User, path));
        }
    }
    if let Some(dir) = store::packages_dir() {
        for path in folders_in(&dir) {
            places.push((Origin::Package, path));
        }
    }
    let mut found: Vec<Found> = places
        .into_iter()
        .map(|(origin, root)| {
            let manifest = read_manifest(&root);
            let id = match &manifest {
                Ok(manifest) => manifest.id.clone(),
                Err(_) => root
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("plugin")
                    .to_owned(),
            };
            let key = store::state_key(origin, &id, project);
            Found {
                root,
                origin,
                id,
                key,
                manifest,
                shadowed_by: None,
            }
        })
        .collect();
    found.sort_by(|a, b| a.origin.cmp(&b.origin).then_with(|| a.id.cmp(&b.id)));
    let mut winners: HashMap<String, Origin> = HashMap::new();
    for entry in &mut found {
        if entry.manifest.is_err() {
            continue;
        }
        match winners.get(&entry.id) {
            Some(origin) => entry.shadowed_by = Some(*origin),
            None => {
                winners.insert(entry.id.clone(), entry.origin);
            }
        }
    }
    found
}

pub fn needs_approval(permissions: &Permissions, approved: Option<&str>) -> bool {
    if permissions.is_empty() {
        return false;
    }
    match approved.and_then(Permissions::from_digest) {
        Some(approved) => !approved.covers(permissions),
        None => true,
    }
}

fn skipped(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules" || name == "target"
}

pub fn fingerprint(root: &Path) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let Ok(root) = asterune_fs::canonicalize(root) else {
        return hasher.finish();
    };
    let mut stack = vec![root.clone()];
    let mut visited = HashSet::new();
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        let Ok(entries) = asterune_platform::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries
            .take(SOURCE_SCAN_LIMIT - seen + 1)
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            seen += 1;
            if seen > SOURCE_SCAN_LIMIT {
                return hasher.finish();
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if skipped(name) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if metadata.is_dir() {
                if let Ok(resolved) = asterune_fs::canonicalize(&path)
                    && resolved.starts_with(&root)
                {
                    stack.push(resolved);
                }
                continue;
            }
            path.strip_prefix(&root).unwrap_or(&path).hash(&mut hasher);
            metadata.len().hash(&mut hasher);
            if let Ok(modified) = metadata.modified()
                && let Ok(since) = modified.duration_since(asterune_platform::time::UNIX_EPOCH)
            {
                since.as_nanos().hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

pub const SOURCE_FILE_LIMIT: u64 = 1024 * 1024;
pub const SOURCE_TOTAL_LIMIT: u64 = 8 * 1024 * 1024;
const SOURCE_COUNT_LIMIT: usize = 2000;
const SOURCE_SCAN_LIMIT: usize = 10_000;

pub fn read_sources(root: &Path) -> Result<BTreeMap<String, String>, String> {
    read_astra(root, false)
}

pub fn read_tests(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut tests = read_astra(root, true)?;
    tests.retain(|path, _| path.starts_with("tests/"));
    Ok(tests)
}

pub fn is_spec(path: &str) -> bool {
    path.starts_with("tests/") && (path.ends_with(".spec.astra") || path.ends_with(".spec.lua"))
}

fn read_astra(root: &Path, tests: bool) -> Result<BTreeMap<String, String>, String> {
    let canonical = asterune_fs::canonicalize(root).map_err(|error| {
        tr!(
            "plugins.errors.failed_read_plugin_folder_error",
            error = error.to_string()
        )
    })?;
    let mut sources = BTreeMap::new();
    let mut total = 0u64;
    let mut stack = vec![canonical.clone()];
    let mut visited = HashSet::new();
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        let entries = asterune_platform::fs::read_dir(&dir).map_err(|error| {
            tr!(
                "plugins.errors.failed_read_dir_error",
                dir = dir.display().to_string(),
                error = error.to_string()
            )
        })?;
        for entry in entries.filter_map(Result::ok) {
            seen += 1;
            if seen > SOURCE_SCAN_LIMIT {
                return Err(tr!(
                    "plugins.messages.plugin_folder_exceeds_source_scan_limit_entries",
                    SOURCE_SCAN_LIMIT = SOURCE_SCAN_LIMIT
                ));
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if skipped(name) {
                continue;
            }
            let path = entry.path();
            let Ok(resolved) = asterune_fs::canonicalize(&path) else {
                continue;
            };
            if !resolved.starts_with(&canonical) {
                continue;
            }
            let relative = resolved
                .strip_prefix(&canonical)
                .unwrap_or(&resolved)
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let top = dir == canonical;
            if asterune_platform::fs::is_dir(&resolved) {
                if !top || relative == EDITOR_FOLDER || (tests && relative == "tests") {
                    stack.push(resolved);
                }
                continue;
            }
            if top || !(name.ends_with(".astra") || name.ends_with(".lua")) {
                continue;
            }
            if sources.contains_key(&relative) {
                continue;
            }
            let metadata =
                asterune_platform::fs::metadata(&resolved).map_err(|error| error.to_string())?;
            if !metadata.is_file() {
                continue;
            }
            let size = metadata.len();
            if size > SOURCE_FILE_LIMIT {
                return Err(tr!(
                    "plugins.messages.plugin_file_relative_exceeds_size_limit_kilobytes",
                    relative = relative,
                    kilobytes = size / 1024,
                    kilobytes2 = SOURCE_FILE_LIMIT / 1024
                ));
            }
            total += size;
            if total > SOURCE_TOTAL_LIMIT || sources.len() >= SOURCE_COUNT_LIMIT {
                return Err(tr!(
                    "plugins.messages.plugin_astra_exceeds_load_limits_kilobytes_mb",
                    kilobytes = SOURCE_TOTAL_LIMIT / 1024 / 1024,
                    SOURCE_COUNT_LIMIT = SOURCE_COUNT_LIMIT
                ));
            }
            use std::io::Read;
            let file =
                asterune_platform::fs::File::open(&resolved).map_err(|error| error.to_string())?;
            let mut text = String::new();
            file.take(SOURCE_FILE_LIMIT + 1)
                .read_to_string(&mut text)
                .map_err(|error| {
                    tr!(
                        "plugins.errors.failed_read_relative_utf_8_error",
                        relative = relative.to_string(),
                        error = error.to_string()
                    )
                })?;
            total = total - size + text.len() as u64;
            if text.len() as u64 > SOURCE_FILE_LIMIT || total > SOURCE_TOTAL_LIMIT {
                return Err(tr!(
                    "plugins.messages.relative_exceeds_plugin_source_size_limit",
                    relative = relative
                ));
            }
            sources.insert(relative, text);
        }
    }
    Ok(sources)
}

#[derive(Clone, Debug)]
pub struct Loaded {
    pub name: String,
    pub root: PathBuf,
    pub origin: Origin,
    pub permissions: Permissions,
    pub fingerprint: u64,
}

const WATCH_EVERY: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct Hub {
    pub store: Store,
    pub loaded: HashMap<String, Loaded>,
    pub jobs: Vec<git::Job>,
    pub checking: HashMap<u64, Origin>,
    pub previews: HashMap<u64, (Origin, git::Preview)>,
    watched_at: Option<Instant>,
    catalog: Option<u64>,
    store_loaded: bool,
}

impl Hub {
    pub fn store(&mut self) -> &mut Store {
        if !self.store_loaded {
            self.store = Store::load();
            self.store_loaded = true;
        }
        &mut self.store
    }

    fn catalog_signature(&mut self, project: Option<&Path>) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut folders: Vec<PathBuf> = Vec::new();
        if let Some(project) = project {
            folders.extend(project_plugin_dirs(project));
        }
        dirs.extend(store::user_dir());
        dirs.extend(store::packages_dir());
        for dir in dirs {
            folders.extend(folders_in(&dir));
        }
        for folder in folders {
            folder.hash(&mut hasher);
            if let Ok(modified) = asterune_platform::fs::metadata(folder.join(manifest::FILE))
                .and_then(|meta| meta.modified())
            {
                modified.hash(&mut hasher);
            }
        }
        for path in &self.store().linked.clone() {
            path.hash(&mut hasher);
            if let Ok(modified) = asterune_platform::fs::metadata(path.join(manifest::FILE))
                .and_then(|meta| meta.modified())
            {
                modified.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    pub fn watch(&mut self, project: Option<&Path>) -> Option<Value> {
        let now = Instant::now();
        if self
            .watched_at
            .is_some_and(|at| now.duration_since(at) < WATCH_EVERY)
        {
            return None;
        }
        self.watched_at = Some(now);
        let mut changed = Vec::new();
        for (id, loaded) in &mut self.loaded {
            if !loaded.origin.watched() {
                continue;
            }
            let now = fingerprint(&loaded.root);
            if now != loaded.fingerprint {
                loaded.fingerprint = now;
                changed.push(id.clone());
            }
        }
        changed.sort();
        let signature = self.catalog_signature(project);
        let catalog = self.catalog.is_some_and(|before| before != signature);
        self.catalog = Some(signature);
        (catalog || !changed.is_empty()).then(|| {
            json!({
                "kind": "plugins",
                "changed": changed,
                "catalog": catalog,
            })
        })
    }

    pub fn pump_jobs(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        let mut finished = Vec::new();
        for (index, job) in self.jobs.iter_mut().enumerate() {
            if let Some(event) = job.poll() {
                if job.done() {
                    finished.push(index);
                }
                events.push(event);
            }
        }
        for index in finished.into_iter().rev() {
            let job = self.jobs.remove(index);
            if let Some(preview) = job.previewed() {
                let origin = self.checking.remove(&job.serial).unwrap_or(Origin::Package);
                self.previews.insert(job.serial, (origin, preview.clone()));
            }
            if let Some(package) = job.installed() {
                let store = self.store();
                store.packages.retain(|existing| existing.id != package.id);
                store.packages.push(package.clone());
                let key = store::state_key(Origin::Package, &package.id, None);
                if let Some(digest) = job.approved() {
                    store.update(&key, |state| state.approved = Some(digest.to_owned()));
                }
                let _ = store.save();
            }
        }
        events
    }
}

pub fn describe(found: &Found, store: &Store) -> Value {
    let state = store.state(&found.key);
    let source = match found.origin {
        Origin::Linked => json!({ "kind": "linked" }),
        Origin::Project => json!({ "kind": "project" }),
        Origin::User => json!({ "kind": "user" }),
        Origin::Package => json!({
            "kind": "package",
            "package": store.package(&found.id).map(|package| json!({
                "url": package.url,
                "reference": package.reference,
                "commit": package.commit,
                "installed": package.installed,
                "previous": package.previous.as_ref().map(|previous| json!({
                    "commit": previous.commit,
                    "version": previous.version,
                })),
            })),
        }),
    };
    let mut entry = json!({
        "id": found.id,
        "key": found.key,
        "source": source,
        "path": found.root.display().to_string(),
        "shadowedBy": found.shadowed_by.map(Origin::name),
    });
    match &found.manifest {
        Ok(manifest) => {
            let object = entry.as_object_mut().expect("an object");
            for (key, value) in manifest.to_json().as_object().expect("an object") {
                object.insert(key.clone(), value.clone());
            }
            object.insert(
                "permissionRows".into(),
                Value::Array(manifest.permissions.describe()),
            );
            let activation = if needs_approval(&manifest.permissions, state.approved.as_deref()) {
                if state.enabled {
                    let review = if state.approved.is_some() {
                        "expanded"
                    } else {
                        "initial"
                    };
                    json!({ "kind": "waiting", "review": review })
                } else {
                    json!({ "kind": "disabledAwaitingApproval" })
                }
            } else if state.enabled {
                json!({ "kind": "enabled" })
            } else {
                json!({ "kind": "disabled" })
            };
            object.insert("activation".into(), activation);
        }
        Err(problem) => {
            entry["name"] = json!(found.id);
            entry["activation"] = json!({ "kind": "invalid", "message": problem });
        }
    }
    entry
}

#[cfg(test)]
mod tests;
