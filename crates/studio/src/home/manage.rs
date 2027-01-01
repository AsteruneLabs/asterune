use asterune_platform::fs;
use asterune_platform::time::UNIX_EPOCH;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use asterune_game_core::game;
use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::projects::{self, ProjectKind};
use crate::atomic_file;
use crate::git::{Head, Repository};
use crate::i18n::tr;
use crate::project::MANIFEST_FILE;

/// What a project's own folder (`.asterune/`) keeps that a duplicate must
/// not carry: its save history, comment threads and debugger state.
const NOT_DUPLICATED: &[&str] = &["history", "threads", "debugger.json"];
const NOT_SCANNED: &[&str] = &["node_modules", "target", "Library", "build", "export"];
const SCAN_DEPTH: usize = 4;
const SCAN_LIMIT: usize = 200;
const README_LIMIT: usize = 280;

/// A project as its details show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, AstraType)]
pub struct Details {
    pub path: PathBuf,
    pub available: bool,
    /// The places of a game, by name (empty for a world or a place).
    pub places: Vec<String>,
    /// Last modification time in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<u64>,
    /// Number of prior versions Studio retains.
    pub versions: usize,
    /// The git branch it is on (or the commit, shortened, when detached).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The first paragraph of its README.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readme: Option<String>,
    /// True if the project manifest can store a new name. File-based places lack a manifest.
    pub renamable: bool,
}

fn seconds(time: asterune_platform::time::SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

pub fn details(root: &Path) -> Details {
    let kind = projects::kind_of(root);
    let mut details = Details {
        path: root.to_path_buf(),
        available: kind.is_some(),
        ..Details::default()
    };
    let Some(kind) = kind else {
        return details;
    };
    details.renamable = manifest_path(root, kind).is_some();
    if kind == ProjectKind::Game
        && let Ok(manifest) = game::read_manifest(root)
    {
        details.places = manifest
            .scenes
            .iter()
            .map(|place| place.title.clone())
            .collect();
    }
    details.saved = fs::read_dir(root).ok().and_then(|entries| {
        entries
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|entry| entry.metadata().ok()?.modified().ok())
            .filter_map(seconds)
            .max()
    });
    details.versions = fs::read_dir(root.join(".asterune").join("history"))
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);
    details.branch = Repository::find(root).and_then(|repository| {
        Some(match repository.head()? {
            Head::Branch(name) => name,
            Head::Detached(commit) => commit,
        })
    });
    details.readme = fs::read_to_string(root.join("README.md"))
        .ok()
        .and_then(|text| first_paragraph(&text));
    details
}

fn first_paragraph(text: &str) -> Option<String> {
    let mut paragraph = String::new();
    let mut fenced = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let prose = !(line.is_empty()
            || line.starts_with('#')
            || line.starts_with('!')
            || line.starts_with('<')
            || line.starts_with('|')
            || line.starts_with("- ")
            || line.starts_with("* ")
            || line.starts_with('>'));
        if !prose {
            if !paragraph.is_empty() {
                break;
            }
            continue;
        }
        if !paragraph.is_empty() {
            paragraph.push(' ');
        }
        paragraph.push_str(line);
    }
    let plain = strip_links(&paragraph).replace(['*', '`'], "");
    let plain = plain.trim();
    if plain.is_empty() {
        return None;
    }
    if plain.chars().count() <= README_LIMIT {
        return Some(plain.to_owned());
    }
    let cut: String = plain.chars().take(README_LIMIT).collect();
    let cut = cut.rsplit_once(' ').map(|(kept, _)| kept).unwrap_or(&cut);
    Some(format!("{}…", cut.trim_end_matches([',', '.', ';', ':'])))
}

fn strip_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|at| open + at) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|at| close + at) else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..close]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn size(root: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                total += entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            }
        }
    }
    total
}

fn manifest_path(root: &Path, kind: ProjectKind) -> Option<PathBuf> {
    match kind {
        ProjectKind::Game => Some(root.join(MANIFEST_FILE)),
    }
}

fn edit_manifest(
    path: &Path,
    change: impl FnOnce(&mut serde_json::Map<String, Value>),
) -> Result<()> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut manifest: Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is not readable", path.display()))?;
    let object = manifest
        .as_object_mut()
        .ok_or_else(|| anyhow!("{} is not a JSON object", path.display()))?;
    change(object);
    atomic_file::write(path, &serde_json::to_vec_pretty(&manifest)?)
}

fn usable_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || projects::folder_name(name).is_empty() {
        return Err(anyhow!("{}", tr!("home.errors.name_needed")));
    }
    Ok(name)
}

pub fn rename(root: &Path, name: &str) -> Result<()> {
    let name = usable_name(name)?;
    let kind = projects::kind_of(root).ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "home.errors.not_a_project",
                folder = root.display().to_string()
            )
        )
    })?;
    let manifest = manifest_path(root, kind)
        .ok_or_else(|| anyhow!("{}", tr!("home.errors.cannot_rename_place")))?;
    edit_manifest(&manifest, |object| {
        object.insert("name".to_owned(), Value::String(name.to_owned()));
    })?;
    projects::renamed(root, name)
}

pub fn duplicate_destination(root: &Path, name: &str) -> Option<(PathBuf, bool)> {
    projects::destination(name, root.parent()?)
}

pub fn duplicate(root: &Path, name: &str) -> Result<PathBuf> {
    let name = usable_name(name)?;
    let kind = projects::kind_of(root).ok_or_else(|| {
        anyhow!(
            "{}",
            tr!(
                "home.errors.not_a_project",
                folder = root.display().to_string()
            )
        )
    })?;
    let parent = root
        .parent()
        .ok_or_else(|| anyhow!("{} has no parent directory", root.display()))?;
    let (target, taken) = duplicate_destination(root, name)
        .ok_or_else(|| anyhow!("{}", tr!("home.errors.name_needed")))?;
    if taken {
        return Err(anyhow!(
            "{}",
            tr!(
                "home.errors.folder_taken",
                folder = target.display().to_string()
            )
        ));
    }
    let staging = parent.join(format!(".asterune-copy-{:016x}", rand::random::<u64>()));
    let made = (|| -> Result<()> {
        copy_tree(root, &staging, true)?;
        if let Some(manifest) = manifest_path(&staging, kind) {
            edit_manifest(&manifest, |object| {
                object.insert("name".to_owned(), Value::String(name.to_owned()));
                if object.contains_key("projectId") {
                    object.insert(
                        "projectId".to_owned(),
                        Value::String(game::new_project_id()),
                    );
                }
            })?;
        }
        if fs::is_dir(&target) {
            fs::remove_dir(&target).with_context(|| {
                format!(
                    "Choose an empty folder. {} now contains files",
                    target.display()
                )
            })?;
        }
        fs::rename(&staging, &target).with_context(|| format!("cannot create {}", target.display()))
    })();
    if let Err(error) = made {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    projects::record(&target)?;
    Ok(target)
}

fn copy_tree(from: &Path, to: &Path, top: bool) -> Result<()> {
    fs::create_dir_all(to).with_context(|| format!("cannot create {}", to.display()))?;
    for entry in fs::read_dir(from).with_context(|| format!("cannot read {}", from.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let source = entry.path();
        let target = to.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if top && name == ".asterune" {
                copy_own_folder(&source, &target)?;
            } else {
                copy_tree(&source, &target, false)?;
            }
        } else if kind.is_symlink() {
            copy_link(&source, &target)?;
        } else {
            fs::copy(&source, &target)
                .with_context(|| format!("cannot copy {}", source.display()))?;
        }
    }
    Ok(())
}

fn copy_own_folder(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if NOT_DUPLICATED.iter().any(|skipped| name == *skipped) {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &to.join(&name), false)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_link(source: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(fs::read_link(source)?, target)?;
    Ok(())
}

#[cfg(not(unix))]
fn copy_link(source: &Path, target: &Path) -> Result<()> {
    if source.is_dir() {
        copy_tree(source, target, false)
    } else {
        fs::copy(source, target).map(drop).map_err(Into::into)
    }
}

pub fn scan(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![(folder.to_path_buf(), 0)];
    while let Some((at, depth)) = pending.pop() {
        if found.len() >= SCAN_LIMIT {
            break;
        }
        if projects::kind_of(&at).is_some() {
            found.push(at);
            continue;
        }
        if depth >= SCAN_DEPTH {
            continue;
        }
        let Ok(entries) = fs::read_dir(&at) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.starts_with('.') && !NOT_SCANNED.contains(&name.as_ref())
            })
            .map(|entry| entry.path())
            .collect();
        children.sort();
        children.reverse();
        pending.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    found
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
    fn readme_preview_extracts_first_paragraph() {
        let text =
            "# Title\n\n![picture](a.png)\n\nA [small](https://x) game\nabout *boats*.\n\nMore.";
        assert_eq!(
            first_paragraph(text).as_deref(),
            Some("A small game about boats.")
        );
        assert_eq!(first_paragraph("# Only a title\n"), None);
        let long = format!("{}\n", "word ".repeat(200));
        let cut = first_paragraph(&long).unwrap();
        assert!(
            cut.ends_with('…') && cut.chars().count() <= README_LIMIT + 1,
            "{cut}"
        );
    }

    #[test]
    fn renaming_changes_manifest_and_list() {
        let state = pinned_state("manage-rename");
        let project = crate::StudioProject::create(state.join("Boats"), "Boats").unwrap();
        let root = asterune_fs::canonicalize(project.root()).unwrap();
        projects::record(&root).unwrap();
        rename(&root, "  Sail Away ").unwrap();
        assert_eq!(projects::name_of(&root), "Sail Away");
        assert_eq!(projects::recent()[0].name, "Sail Away");
        assert!(rename(&root, "   ").is_err());
        let details = details(&root);
        assert!(details.available && details.renamable);
        assert!(details.saved.is_some());
        crate::session::pin_state_for_test(None);
        asterune_game_core::blobs::flush_background();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn duplicate_has_independent_project_identity() {
        let state = pinned_state("manage-duplicate");
        let project = crate::StudioProject::create(state.join("Kart"), "Kart").unwrap();
        let root = asterune_fs::canonicalize(project.root()).unwrap();
        let own = root.join(".asterune");
        fs::create_dir_all(own.join("history").join("v1")).unwrap();
        fs::write(own.join("thumbnail.jpg"), b"jpg").unwrap();
        fs::create_dir_all(root.join("assets").join("Images")).unwrap();
        fs::write(root.join("assets").join("Images").join("a.png"), b"png").unwrap();

        let copy = duplicate(&root, "Kart Copy").unwrap();
        assert_eq!(copy, root.with_file_name("Kart Copy"));
        assert_eq!(projects::name_of(&copy), "Kart Copy");
        assert!(
            copy.join("assets/Images/a.png").is_file(),
            "assets come along"
        );
        assert!(
            copy.join(".asterune/thumbnail.jpg").is_file(),
            "and its picture"
        );
        assert!(!copy.join(".asterune/history").exists(), "not its history");
        assert!(
            !copy.join(".asterune/sample.json").exists(),
            "nor a sample's mark"
        );
        let id = |at: &Path| {
            let manifest: Value =
                serde_json::from_slice(&fs::read(at.join(MANIFEST_FILE)).unwrap()).unwrap();
            manifest["projectId"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        assert_ne!(id(&root), id(&copy), "a new project id");
        assert_eq!(projects::recent()[0].path, copy, "on the list, first");
        assert!(
            duplicate(&root, "Kart Copy").is_err(),
            "a taken name is refused"
        );
        assert_eq!(
            fs::read_dir(&state)
                .unwrap()
                .flatten()
                .filter(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".asterune-copy"))
                .count(),
            0,
            "no staging left behind"
        );
        crate::session::pin_state_for_test(None);
        asterune_game_core::blobs::flush_background();
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn project_scan_skips_nested_projects() {
        let state = pinned_state("manage-scan");
        let games = state.join("Games");
        crate::StudioProject::create(games.join("One"), "One").unwrap();
        crate::StudioProject::create(games.join("Deep/er/Two"), "Two").unwrap();
        crate::StudioProject::create(games.join("One/Inner"), "Inner").unwrap();
        crate::StudioProject::create(games.join("node_modules/Skip"), "Skip").unwrap();
        crate::StudioProject::create(games.join(".hidden/Skip"), "Skip").unwrap();
        let found: Vec<String> = scan(&games)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(found, ["Two", "One"]);
        crate::session::pin_state_for_test(None);
        asterune_game_core::blobs::flush_background();
        fs::remove_dir_all(state).unwrap();
    }
}
