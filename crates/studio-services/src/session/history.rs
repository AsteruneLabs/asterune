use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use asterune_game_core::Payload;
use serde::{Deserialize, Serialize};

use crate::{atomic_file, settings};

pub use asterune_update::client::studio::HISTORY as DIRECTORY;
const VERSION_FILE: &str = "version.json";
const OUTSIDE: &str = "_outside";
pub const DEFAULT_KEEP: usize = 10;

pub const SAVE: &str = "save";
pub const COMMAND: &str = "command";
const RESTORE: &str = "restore";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    #[serde(default)]
    pub id: String,
    pub saved_at: u64,
    pub place: Option<String>,
    pub files: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
}

pub fn keep() -> usize {
    settings::resolved()
        .number("general.saveHistory")
        .map_or(DEFAULT_KEEP, |count| count.max(0.0) as usize)
}

fn directory(root: &Path) -> PathBuf {
    root.join(DIRECTORY)
}

fn relative(root: &Path, file: &Path) -> String {
    match file.strip_prefix(root) {
        Ok(inside) => inside.to_string_lossy().replace('\\', "/"),
        Err(_) => format!(
            "{OUTSIDE}/{}",
            file.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
    }
}

pub struct Snapshot {
    root: PathBuf,
    place: Option<String>,
    reason: &'static str,
    keep: usize,
    folder: Option<PathBuf>,
    files: Vec<String>,
    added: Vec<String>,
}

impl Snapshot {
    pub fn begin(root: &Path, place: Option<&str>, reason: &'static str) -> Self {
        Self::with_reason(root, place, reason, keep())
    }

    fn with_reason(root: &Path, place: Option<&str>, reason: &'static str, keep: usize) -> Self {
        Self {
            root: root.to_path_buf(),
            place: place.map(str::to_owned),
            reason,
            keep,
            folder: None,
            files: Vec::new(),
            added: Vec::new(),
        }
    }

    pub fn keep_current(&mut self, file: &Path) -> Result<()> {
        if self.keep == 0 || !asterune_platform::fs::is_file(file) {
            return Ok(());
        }
        let name = relative(&self.root, file);
        if self.files.contains(&name) {
            return Ok(());
        }
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None => {
                let folder = new_folder(&self.root)?;
                self.folder = Some(folder.clone());
                folder
            }
        };
        let target = folder.join(&name);
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        asterune_platform::fs::copy(file, &target)
            .with_context(|| format!("Cannot back up {}", file.display()))?;
        self.files.push(name);
        Ok(())
    }

    pub fn note_added(&mut self, file: &Path) {
        let name = relative(&self.root, file);
        if !self.files.contains(&name) && !self.added.contains(&name) {
            self.added.push(name);
        }
    }

    pub fn keep(&mut self, file: &Path, next: &[u8]) -> Result<()> {
        if self.keep == 0 {
            return Ok(());
        }
        let Ok(current) = asterune_platform::fs::read(file) else {
            return Ok(());
        };
        if current == next {
            return Ok(());
        }
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None => {
                let folder = new_folder(&self.root)?;
                self.folder = Some(folder.clone());
                folder
            }
        };
        let name = relative(&self.root, file);
        let target = folder.join(&name);
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        asterune_platform::fs::write(&target, current)
            .with_context(|| format!("Cannot back up {}", file.display()))?;
        self.files.push(name);
        Ok(())
    }

    pub fn finish(mut self) -> Result<Option<Version>> {
        if self.keep == 0 {
            return Ok(None);
        }
        if self.folder.is_none() && !self.added.is_empty() {
            self.folder = Some(new_folder(&self.root)?);
        }
        let Some(folder) = self.folder else {
            return Ok(None);
        };
        let version = Version {
            id: folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            saved_at: super::now_seconds(),
            place: self.place,
            files: self.files,
            reason: self.reason.to_owned(),
            added: self.added,
        };
        asterune_platform::fs::write(
            folder.join(VERSION_FILE),
            serde_json::to_vec_pretty(&version)?,
        )?;
        prune(&self.root, self.keep);
        Ok(Some(version))
    }
}

fn new_folder(root: &Path) -> Result<PathBuf> {
    let base = directory(root);
    asterune_platform::fs::create_dir_all(&base)
        .with_context(|| format!("cannot create {}", base.display()))?;
    let ignore = base.join(".gitignore");
    if !asterune_platform::fs::exists(&ignore) {
        let _ = asterune_platform::fs::write(ignore, "*\n");
    }
    let stamp = asterune_player_meta::utc_stamp(super::now_seconds());
    let first = asterune_platform::fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&format!("{stamp}-"))?.parse::<u32>().ok()
        })
        .max()
        .map_or(0, |newest| newest + 1);
    for sequence in first..first + 1000 {
        let folder = base.join(format!("{stamp}-{sequence:03}"));
        match asterune_platform::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("cannot create {}", folder.display()));
            }
        }
    }
    bail!("too many versions saved this second")
}

pub fn list(root: &Path) -> Vec<Version> {
    let Ok(entries) = asterune_platform::fs::read_dir(directory(root)) else {
        return Vec::new();
    };
    let mut versions: Vec<Version> = entries
        .flatten()
        .filter_map(|entry| {
            let mut version: Version = serde_json::from_slice(
                &asterune_platform::fs::read(entry.path().join(VERSION_FILE)).ok()?,
            )
            .ok()?;
            version.id = entry.file_name().to_string_lossy().into_owned();
            Some(version)
        })
        .collect();
    versions.sort_by(|a, b| b.id.cmp(&a.id));
    versions
}

fn prune(root: &Path, keep: usize) {
    let (commands, saves): (Vec<_>, Vec<_>) = list(root)
        .into_iter()
        .partition(|version| version.reason == COMMAND);
    let old = |versions: Vec<Version>| versions.into_iter().skip(keep);
    for version in old(commands).chain(old(saves)) {
        let _ = asterune_platform::fs::remove_dir_all(directory(root).join(&version.id));
    }
}

pub fn restore(root: &Path, id: &str) -> Result<Vec<PathBuf>> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        bail!("invalid version ID {id:?}");
    }
    let folder = directory(root).join(id);
    let version: Version = serde_json::from_slice(
        &asterune_platform::fs::read(folder.join(VERSION_FILE))
            .with_context(|| format!("saved version {id} not found"))?,
    )
    .with_context(|| format!("failed to parse saved version {id}"))?;
    let mut pending = Vec::new();
    for name in &version.files {
        if name.starts_with(OUTSIDE) || name.split('/').any(|part| part == "..") {
            continue;
        }
        let bytes = asterune_platform::fs::read(folder.join(name))
            .with_context(|| format!("version {id} is missing {name}"))?;
        pending.push((root.join(name), bytes));
    }
    let mut before = Snapshot::with_reason(root, version.place.as_deref(), RESTORE, keep().max(1));
    for (file, bytes) in &pending {
        before.keep(file, bytes)?;
    }
    let mut removed = Vec::new();
    for name in &version.added {
        if name.starts_with(OUTSIDE) || name.split('/').any(|part| part == "..") {
            continue;
        }
        let file = root.join(name);
        if asterune_platform::fs::is_file(&file) {
            before.keep_current(&file)?;
            removed.push(file);
        }
    }
    before.finish()?;
    for file in &removed {
        asterune_platform::fs::remove_file(file)?;
        super::watch::note_own_removal(file);
    }
    let mut written = Vec::new();
    for (file, bytes) in pending {
        if let Some(parent) = file.parent() {
            asterune_platform::fs::create_dir_all(parent)?;
        }
        atomic_file::write(&file, &bytes)?;
        written.push(file);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_recovers_previous_save() {
        let root = asterune_testkit::scratch("history");
        let file = root.join("scenes/lobby/Baseplate.json");
        asterune_platform::fs::create_dir_all(file.parent().unwrap()).unwrap();
        asterune_platform::fs::write(&file, b"first").unwrap();

        let mut snapshot = Snapshot::with_reason(&root, Some("lobby"), SAVE, 10);
        snapshot.keep(&file, b"first").unwrap();
        assert!(
            snapshot.finish().unwrap().is_none(),
            "nothing changed, nothing kept"
        );
        assert!(list(&root).is_empty());

        let mut snapshot = Snapshot::with_reason(&root, Some("lobby"), SAVE, 10);
        snapshot.keep(&file, b"second").unwrap();
        snapshot
            .keep(&root.join("scenes/lobby/New.json"), b"new")
            .unwrap();
        let version = snapshot.finish().unwrap().expect("a version");
        assert_eq!(
            version.files,
            vec!["scenes/lobby/Baseplate.json".to_owned()]
        );
        asterune_platform::fs::write(&file, b"second").unwrap();
        assert_eq!(
            asterune_platform::fs::read_to_string(root.join(DIRECTORY).join(".gitignore")).unwrap(),
            "*\n"
        );

        let written = restore(&root, &version.id).unwrap();
        assert_eq!(written, vec![file.clone()]);
        assert_eq!(asterune_platform::fs::read(&file).unwrap(), b"first");
        let versions = list(&root);
        assert_eq!(versions.len(), 2, "the restore kept what it replaced");
        assert_eq!(versions[0].reason, RESTORE);
        assert!(restore(&root, "../escape").is_err());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_newest_versions_are_kept() {
        let root = asterune_testkit::scratch("history-prune");
        let file = root.join("asterune.json");
        for index in 0..5u8 {
            asterune_platform::fs::write(&file, [index]).unwrap();
            let mut snapshot = Snapshot::with_reason(&root, None, SAVE, 3);
            snapshot.keep(&file, &[index + 1]).unwrap();
            snapshot.finish().unwrap();
        }
        let versions = list(&root);
        assert_eq!(versions.len(), 3);
        let newest = root
            .join(DIRECTORY)
            .join(&versions[0].id)
            .join("asterune.json");
        assert_eq!(asterune_platform::fs::read(newest).unwrap(), [4]);
        let mut off = Snapshot::with_reason(&root, None, SAVE, 0);
        off.keep(&file, b"x").unwrap();
        assert!(off.finish().unwrap().is_none(), "history off keeps nothing");
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn commands_and_saves_use_separate_history_limits() {
        let root = asterune_testkit::scratch("history-commands");
        let file = root.join("asterune.json");
        let mut next = 0u8;
        let mut replace = |reason: &'static str| {
            asterune_platform::fs::write(&file, [next]).unwrap();
            next += 1;
            let mut snapshot = Snapshot::with_reason(&root, None, reason, 3);
            snapshot.keep(&file, &[next]).unwrap();
            snapshot.finish().unwrap().expect("a version").id
        };
        let first: Vec<String> = [SAVE, RESTORE, SAVE].map(&mut replace).into();
        let commands: Vec<String> = [COMMAND; 5].map(&mut replace).into();
        let kept = || -> Vec<String> {
            let versions = list(&root).into_iter();
            versions.map(|version| version.id).rev().collect()
        };
        assert_eq!(kept(), [&first[..], &commands[2..]].concat());
        let later: Vec<String> = [SAVE; 3].map(&mut replace).into();
        assert_eq!(kept(), [&commands[2..], &later[..]].concat());
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
