use asterune_platform::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use asterune_game_core::{game, layout};
use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::{atomic_file, session};

const RECENT_LIMIT: usize = 96;
const FILE: &str = "projects.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    directory: Option<PathBuf>,
    #[serde(default)]
    view: View,
    #[serde(default)]
    recent: Vec<Recent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Recent {
    path: PathBuf,
    name: String,
    /// Last open time in Unix seconds.
    opened: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
}

/// One remembered project, as the home page and the project menu show it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
pub struct RecentProject {
    pub path: PathBuf,
    pub name: String,
    pub opened: u64,
    pub pinned: bool,
    /// Still there, and still a project.
    pub available: bool,
    pub kind: ProjectKind,
    /// Project thumbnail URI, available after Home generates the image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// Project list layout and sort order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(default)]
pub struct View {
    /// "grid" or "list".
    pub layout: String,
    /// "recent" or "name".
    pub sort: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            layout: "grid".to_owned(),
            sort: "recent".to_owned(),
        }
    }
}

pub fn view() -> View {
    read().view
}

pub fn set_view(layout: Option<&str>, sort: Option<&str>) -> Result<()> {
    update(|store| {
        if let Some(layout) = layout.filter(|layout| matches!(*layout, "grid" | "list")) {
            store.view.layout = layout.to_owned();
        }
        if let Some(sort) = sort.filter(|sort| matches!(*sort, "recent" | "name")) {
            store.view.sort = sort.to_owned();
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub enum ProjectKind {
    Game,
}

fn path() -> Option<PathBuf> {
    Some(session::state_directory()?.join(FILE))
}

fn access<R>(action: impl FnOnce(Option<&Path>) -> Result<R>) -> Result<R> {
    let Some(path) = path() else {
        return action(None);
    };
    fs::create_dir_all(path.parent().expect("state file has a parent"))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    action(Some(&path))
}

fn read() -> Store {
    access(|path| match path {
        Some(path) => load(path),
        None => Ok(Store::default()),
    })
    .unwrap_or_else(|error| {
        tracing::warn!("Cannot read recent projects list: {error:#}");
        Store::default()
    })
}

fn load(path: &Path) -> Result<Store> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Store::default()),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    match serde_json::from_slice(&bytes) {
        Ok(store) => Ok(store),
        Err(error) => {
            let mut aside = path.with_extension("json.bad");
            let mut number = 1;
            while fs::exists(&aside) {
                aside = path.with_extension(format!("json.bad.{number}"));
                number += 1;
            }
            tracing::warn!(
                "Cannot read recent projects from {} ({error}). Moved the file to {} and started a new list",
                path.display(),
                aside.display()
            );
            fs::rename(path, &aside).with_context(|| {
                format!("cannot preserve {} as {}", path.display(), aside.display())
            })?;
            Ok(Store::default())
        }
    }
}

fn update(change: impl FnOnce(&mut Store)) -> Result<()> {
    access(|path| {
        let Some(path) = path else {
            return Ok(());
        };
        let mut store = load(path)?;
        change(&mut store);
        trim(&mut store.recent);
        atomic_file::write(path, &serde_json::to_vec_pretty(&store)?)
    })
}

fn canonical(path: &Path) -> PathBuf {
    asterune_fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

pub fn kind_of(root: &Path) -> Option<ProjectKind> {
    game::is_game_project(root).then_some(ProjectKind::Game)
}

pub fn name_of(root: &Path) -> String {
    let named = match kind_of(root) {
        Some(ProjectKind::Game) => layout::manifest::read_value(root)
            .ok()
            .and_then(|manifest| Some(manifest.get("name")?.as_str()?.to_owned())),
        None => None,
    };
    named
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.display().to_string())
        })
}

pub fn record(root: &Path) -> Result<()> {
    let root = canonical(root);
    update(|store| {
        let pinned = store
            .recent
            .iter()
            .any(|entry| entry.path == root && entry.pinned);
        store.recent.retain(|entry| entry.path != root);
        store.recent.insert(
            0,
            Recent {
                name: name_of(&root),
                path: root,
                opened: session::now_seconds(),
                pinned,
            },
        );
    })
}

fn trim(recent: &mut Vec<Recent>) {
    let mut kept = 0;
    recent.retain(|entry| {
        if entry.pinned {
            return true;
        }
        kept += 1;
        kept <= RECENT_LIMIT
    });
}

pub fn recent() -> Vec<RecentProject> {
    let mut list: Vec<RecentProject> = read()
        .recent
        .into_iter()
        .map(|entry| {
            let kind = kind_of(&entry.path);
            RecentProject {
                available: kind.is_some(),
                kind: kind.unwrap_or(ProjectKind::Game),
                image: None,
                name: if kind.is_some() {
                    name_of(&entry.path)
                } else {
                    entry.name
                },
                path: entry.path,
                opened: entry.opened,
                pinned: entry.pinned,
            }
        })
        .collect();
    list.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.opened.cmp(&a.opened)));
    list
}

pub fn add(roots: &[PathBuf]) -> Result<usize> {
    let found: Vec<(PathBuf, u64)> = roots
        .iter()
        .map(|root| {
            let root = canonical(root);
            let written = fs::metadata(&root)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| {
                    time.duration_since(asterune_platform::time::UNIX_EPOCH)
                        .ok()
                })
                .map_or(0, |elapsed| elapsed.as_secs());
            (root, written)
        })
        .collect();
    let mut added = 0;
    update(|store| {
        for (root, written) in found {
            if store.recent.iter().any(|entry| entry.path == root) {
                continue;
            }
            added += 1;
            store.recent.push(Recent {
                name: name_of(&root),
                path: root,
                opened: written,
                pinned: false,
            });
        }
        store
            .recent
            .sort_by_key(|entry| std::cmp::Reverse(entry.opened));
    })?;
    Ok(added)
}

pub fn renamed(root: &Path, name: &str) -> Result<()> {
    let canonical = canonical(root);
    update(|store| {
        for entry in &mut store.recent {
            if entry.path == root || entry.path == canonical {
                entry.name = name.to_owned();
            }
        }
    })
}

pub fn forget(root: &Path) -> Result<()> {
    let canonical = canonical(root);
    update(|store| {
        store
            .recent
            .retain(|entry| entry.path != root && entry.path != canonical)
    })
}

pub fn pin(root: &Path, pinned: bool) -> Result<()> {
    let root = canonical(root);
    update(|store| {
        for entry in &mut store.recent {
            if entry.path == root {
                entry.pinned = pinned;
            }
        }
    })
}

pub fn directory() -> PathBuf {
    read().directory.unwrap_or_else(default_directory)
}

pub fn set_directory(directory: &Path) -> Result<()> {
    let directory = canonical(directory);
    update(|store| store.directory = Some(directory))
}

pub fn default_directory() -> PathBuf {
    #[cfg(target_family = "wasm")]
    return crate::web::PROJECTS.into();
    #[cfg(not(target_family = "wasm"))]
    documents_directory()
}

#[cfg(not(target_family = "wasm"))]
fn documents_directory() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(asterune_platform::fs::temp_dir);
    let documents = std::env::var_os("XDG_DOCUMENTS_DIR")
        .map(PathBuf::from)
        .filter(|path| fs::is_dir(path))
        .or_else(|| Some(home.join("Documents")).filter(|path| fs::is_dir(path)));
    documents.unwrap_or(home).join("Asterune")
}

const FOLDER_NAME_LIMIT: usize = 80;
const FOLDER_BYTE_LIMIT: usize = 255;

pub fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(FOLDER_NAME_LIMIT)
        .collect();
    let mut folder = cleaned
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned();
    let stem = folder
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| {
                matches!(
                    number,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
    if reserved {
        let at = folder.find('.').unwrap_or(folder.len());
        folder.insert_str(at, " project");
    }
    let end = folder
        .char_indices()
        .enumerate()
        .find_map(|(index, (offset, c))| {
            (index >= FOLDER_NAME_LIMIT || offset + c.len_utf8() > FOLDER_BYTE_LIMIT)
                .then_some(offset)
        })
        .unwrap_or(folder.len());
    folder[..end]
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned()
}

pub fn destination(name: &str, location: &Path) -> Option<(PathBuf, bool)> {
    let folder = folder_name(name);
    if folder.is_empty() {
        return None;
    }
    let path = location.join(folder);
    let taken = match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_dir() => {
            fs::read_dir(&path).map_or(true, |mut dir| dir.next().is_some())
        }
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    };
    Some((path, taken))
}

pub fn create(
    name: &str,
    location: &Path,
    template: &str,
    language: asterune_build::Language,
) -> Result<PathBuf> {
    let name = name.trim();
    let Some((root, taken)) = destination(name, location) else {
        return Err(anyhow!("{}", tr!("home.errors.name_needed")));
    };
    if taken {
        return Err(anyhow!(
            "{}",
            tr!(
                "home.errors.folder_taken",
                folder = root.display().to_string()
            )
        ));
    }
    let template = if template.is_empty() {
        "baseplate"
    } else {
        template
    };
    let Some(template) = asterune_game_core::layout::templates::find(template) else {
        return Err(anyhow!(
            "{}",
            tr!(
                "home.errors.unknown_template",
                template = template.to_owned()
            )
        ));
    };
    let mut staging = Staging::new(location)?;
    crate::StudioProject::create(&staging.path, name).map(drop)?;
    template
        .apply(&staging.path, crate::project::NEW_SCENE_KEY)
        .map_err(|error| anyhow!("{error}"))?;
    if language == asterune_build::Language::Rust {
        make_rust(&staging.path)?;
    }
    let existed = fs::is_dir(&root);
    if existed {
        fs::remove_dir(&root).with_context(|| {
            format!(
                "Choose an empty folder. {} now contains files",
                root.display()
            )
        })?;
    }
    if let Err(error) = fs::rename(&staging.path, &root) {
        if existed {
            let _ = fs::create_dir(&root);
        }
        return Err(error).with_context(|| format!("cannot create {}", root.display()));
    }
    staging.pending = false;
    let _ = crate::code::trust::trust(&root);
    if location != directory() {
        let _ = set_directory(location);
    }
    Ok(root)
}

pub use crate::project::application::{RUST_PACKAGE, make_rust};

struct Staging {
    path: PathBuf,
    pending: bool,
}

impl Staging {
    fn new(location: &Path) -> Result<Self> {
        fs::create_dir_all(location)?;
        loop {
            let path = location.join(format!(".asterune-new-{:016x}", rand::random::<u64>()));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        pending: true,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.pending {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pinned_state(tag: &str) -> PathBuf {
        let state = asterune_testkit::scratch(tag);
        crate::session::pin_state_for_test(Some(state.clone()));
        state
    }

    #[test]
    fn recent_projects_list_pinned_then_latest() {
        let state = pinned_state("recent-order");
        let a = crate::StudioProject::create(state.join("A"), "Alpha").unwrap();
        let b = crate::StudioProject::create(state.join("B"), "Beta").unwrap();
        record(a.root()).unwrap();
        record(b.root()).unwrap();
        let names: Vec<String> = recent().into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, ["Beta", "Alpha"]);

        pin(a.root(), true).unwrap();
        let list = recent();
        assert_eq!(list[0].name, "Alpha", "pinned first");
        assert!(list[0].pinned);
        record(a.root()).unwrap();
        assert!(recent()[0].pinned, "opening again keeps the pin");

        fs::remove_dir_all(b.root()).unwrap();
        let gone = recent()
            .into_iter()
            .find(|entry| entry.name == "Beta")
            .unwrap();
        assert!(!gone.available, "a moved project is shown as missing");
        forget(&gone.path).unwrap();
        assert_eq!(recent().len(), 1);

        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn project_name_does_not_need_scenes() {
        let root = asterune_testkit::scratch("name-alone");
        crate::StudioProject::create(&root, "Sail Away").unwrap();
        fs::remove_dir_all(root.join("scenes")).unwrap();
        assert_eq!(name_of(&root), "Sail Away");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_project_list_is_quarantined() {
        let state = pinned_state("corrupt");
        fs::write(state.join(FILE), b"{ not json").unwrap();
        assert!(recent().is_empty());
        assert!(
            state.join("projects.json.bad").is_file(),
            "kept for the person"
        );
        let project = crate::StudioProject::create(state.join("P"), "Pong").unwrap();
        record(project.root()).unwrap();
        assert_eq!(recent().len(), 1, "a new list is started");
        assert_eq!(
            fs::read(state.join("projects.json.bad")).unwrap(),
            b"{ not json",
            "and the old one is not written over"
        );
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn failed_project_creation_cleans_up_directory() {
        let state = pinned_state("half-made");
        let error = create(
            "Odd One",
            &state,
            "no-such-template",
            asterune_build::Language::Astra,
        )
        .unwrap_err();
        assert!(error.to_string().contains("no-such-template"), "{error}");
        assert!(!state.join("Odd One").exists(), "no half-made folder");
        fs::create_dir(state.join("Kept")).unwrap();
        assert!(
            create(
                "Kept",
                &state,
                "no-such-template",
                asterune_build::Language::Astra
            )
            .is_err()
        );
        assert!(state.join("Kept").is_dir());
        assert_eq!(fs::read_dir(state.join("Kept")).unwrap().count(), 0);
        assert!(
            create("Kept", &state, "baseplate", asterune_build::Language::Astra).is_ok(),
            "and can be used after"
        );
        assert!(
            crate::code::trust::trusted(&state.join("Kept")),
            "Studio made it"
        );
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn project_list_enforces_capacity() {
        let mut list: Vec<Recent> = (0..120)
            .map(|n| Recent {
                path: PathBuf::from(format!("/p/{n}")),
                name: n.to_string(),
                opened: n,
                pinned: n == 119,
            })
            .collect();
        trim(&mut list);
        assert_eq!(list.len(), RECENT_LIMIT + 1);
        assert!(list.iter().any(|entry| entry.pinned));
    }

    #[test]
    fn folder_names_strip_invalid_characters() {
        assert_eq!(folder_name("  My Game  "), "My Game");
        assert_eq!(folder_name("a/b:c?"), "a-b-c-");
        assert_eq!(folder_name("..."), "");
        assert_eq!(folder_name(""), "");
        assert_eq!(folder_name("con"), "con project");
        assert_eq!(folder_name("LPT1.txt"), "LPT1 project.txt");
        assert_eq!(folder_name("Console"), "Console");
        assert_eq!(
            folder_name(&"x".repeat(300)).chars().count(),
            FOLDER_NAME_LIMIT
        );
        assert_eq!(folder_name("Kart Racer 2"), "Kart Racer 2");
        assert!(folder_name(&"🎮".repeat(80)).len() <= 255);
        assert_eq!(folder_name("COM¹.txt"), "COM¹ project.txt");
    }

    #[test]
    fn concurrent_windows_merge_project_lists() {
        let state = pinned_state("concurrent-windows");
        let barrier = std::sync::Barrier::new(8);
        asterune_platform::thread::scope(|scope| {
            for index in 0..8 {
                let state = &state;
                let barrier = &barrier;
                scope.spawn(move || {
                    crate::session::pin_state_for_test(Some(state.clone()));
                    barrier.wait();
                    record(&state.join(format!("Project {index}"))).unwrap();
                    crate::session::pin_state_for_test(None);
                });
            }
        });
        assert_eq!(recent().len(), 8);
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn repeated_corrupt_lists_preserve_each_original() {
        let state = pinned_state("corrupt-again");
        fs::write(state.join(FILE), b"first broken list").unwrap();
        assert!(recent().is_empty());
        fs::write(state.join(FILE), b"second broken list").unwrap();
        assert!(recent().is_empty());
        assert_eq!(
            fs::read(state.join("projects.json.bad")).unwrap(),
            b"first broken list"
        );
        assert_eq!(
            fs::read(state.join("projects.json.bad.1")).unwrap(),
            b"second broken list"
        );
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_blocks_destination() {
        let state = pinned_state("destination-link");
        let root = state.join("Link");
        std::os::unix::fs::symlink(state.join("Missing"), &root).unwrap();
        assert_eq!(destination("Link", &state), Some((root.clone(), true)));
        assert!(create("Link", &state, "baseplate", asterune_build::Language::Astra).is_err());
        assert!(fs::symlink_metadata(root).unwrap().is_symlink());
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn project_creation_uses_named_directory() {
        let state = pinned_state("create");
        let made = create(
            "Space Race",
            &state,
            "baseplate",
            asterune_build::Language::Astra,
        )
        .unwrap();
        assert_eq!(made, state.join("Space Race"));
        assert_eq!(kind_of(&made), Some(ProjectKind::Game));
        assert_eq!(name_of(&made), "Space Race");
        assert_eq!(directory(), canonical(&state), "the location is remembered");
        let again = create(
            "Space Race",
            &state,
            "baseplate",
            asterune_build::Language::Astra,
        )
        .unwrap_err();
        assert!(again.to_string().contains("already"), "{again}");
        assert!(create("  ", &state, "baseplate", asterune_build::Language::Astra).is_err());
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn rust_project_contains_scene_and_gameplay_package() {
        let state = pinned_state("create-rust");
        let made = create("Orbit", &state, "baseplate", asterune_build::Language::Rust).unwrap();
        assert_eq!(kind_of(&made), Some(ProjectKind::Game));
        let manifest = crate::project::application::checked(&made).unwrap();
        assert_eq!(manifest.runtime.language, asterune_build::Language::Rust);
        assert_eq!(manifest.runtime.gameplay.as_deref(), Some(RUST_PACKAGE));
        for file in [
            "Cargo.toml",
            "build.rs",
            "src/lib.rs",
            "src/client.rs",
            "src/server.rs",
        ] {
            assert!(made.join(RUST_PACKAGE).join(file).is_file(), "{file}");
        }
        let ignored = fs::read_to_string(made.join(".gitignore")).unwrap();
        assert!(
            ignored.lines().any(|line| line == "/.asterune/"),
            "{ignored}"
        );
        asterune_build::native::NativeProject::new(&made, manifest.runtime).unwrap();
        let vr = create("Headset", &state, "vr", asterune_build::Language::Rust).unwrap();
        let manifest = crate::project::application::checked(&vr).unwrap();
        assert_eq!(manifest.runtime.language, asterune_build::Language::Rust);
        assert!(vr.join("scenes/main/Spawn.json").is_file());
        let listed = fs::read_to_string(vr.join("asterune.json")).unwrap();
        assert!(listed.contains("@asterune/vr"), "{listed}");
        crate::session::pin_state_for_test(None);
        fs::remove_dir_all(state).unwrap();
    }
}
