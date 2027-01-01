use asterune_platform::fs::{self, File};
use asterune_platform::time::{SystemTime, UNIX_EPOCH};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Once};

use anyhow::{Context, Result};

use crate::{OpenScenes, StudioProject};

pub(super) enum Content {
    Place(Vec<u8>),
    Game(Vec<u8>),
}

impl Content {
    pub(super) fn capture(project: &StudioProject, parked: &OpenScenes) -> Result<Self> {
        if project.game().is_some() {
            Ok(Self::Game(crate::pack_open_game_local(project, parked)?))
        } else {
            Ok(Self::Place(asterune_game_core::serialize::save_astx_local(
                project.document().arena(),
                &[],
            )?))
        }
    }

    pub(super) fn capture_whole(project: &StudioProject, parked: &OpenScenes) -> Result<Self> {
        if project.game().is_some() {
            Ok(Self::Game(crate::pack_open_game(project, parked)?))
        } else {
            Ok(Self::Place(project.document().to_astx()?))
        }
    }

    pub(super) fn is_game(&self) -> bool {
        matches!(self, Self::Game(_))
    }

    fn extension(&self) -> &'static str {
        if self.is_game() { "astg" } else { "astx" }
    }

    pub(super) fn filename(&self) -> &'static str {
        if self.is_game() {
            "game.astg"
        } else {
            "place.astx"
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Self::Place(bytes) | Self::Game(bytes) => bytes,
        }
    }

    pub(super) fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Place(bytes) | Self::Game(bytes) => bytes,
        }
    }
}

pub(super) struct Snapshot {
    path: PathBuf,
}

const PREFIX: &str = "asterune-studio-play-";

impl Snapshot {
    pub(super) fn write(content: &Content) -> Result<Self> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        static SWEPT: Once = Once::new();
        let directory = asterune_platform::fs::temp_dir();
        if !cfg!(test) {
            SWEPT.call_once(|| remove_abandoned(&directory));
        }
        let path = directory.join(format!(
            "{PREFIX}{}-{}-{}.{}",
            asterune_platform::process_id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            SERIAL.fetch_add(1, Ordering::Relaxed),
            content.extension()
        ));
        let mut file = File::create_new(&path)
            .with_context(|| format!("failed to write playtest snapshot {}", path.display()))?;
        let snapshot = Self { path };
        let written = file.write_all(content.bytes());
        drop(file);
        written.with_context(|| {
            format!(
                "failed to write playtest snapshot {}",
                snapshot.path.display()
            )
        })?;
        Ok(snapshot)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn path_buf(&self) -> &PathBuf {
        &self.path
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Taken {
    root: PathBuf,
    place: Option<String>,
    document: (u64, u64),
    parked: Vec<(String, u64, u64)>,
}

impl Taken {
    fn of(project: &StudioProject, parked: &OpenScenes) -> Self {
        let document = project.document();
        Self {
            root: project.root().to_path_buf(),
            place: project.scene_key().map(str::to_owned),
            document: (document.load_token(), document.revision()),
            parked: parked
                .iter()
                .filter(|(_, place)| place.is_dirty())
                .map(|(key, place)| {
                    (
                        key.to_owned(),
                        place.document().load_token(),
                        place.document().revision(),
                    )
                })
                .collect(),
        }
    }
}

#[derive(Default)]
pub(super) struct LastSnapshot(Option<(Taken, Arc<Snapshot>, bool)>);

impl LastSnapshot {
    pub(super) fn reuse_or_write(
        &mut self,
        project: &StudioProject,
        parked: &OpenScenes,
    ) -> Result<(Arc<Snapshot>, bool)> {
        let taken = Taken::of(project, parked);
        if let Some((was, snapshot, game)) = &self.0
            && *was == taken
            && asterune_platform::fs::is_file(&snapshot.path)
        {
            return Ok((Arc::clone(snapshot), *game));
        }
        let content = Content::capture(project, parked)?;
        let game = content.is_game();
        let snapshot = Arc::new(Snapshot::write(&content)?);
        self.0 = Some((taken, Arc::clone(&snapshot), game));
        Ok((snapshot, game))
    }
}

fn remove_abandoned(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let writer = name
            .to_str()
            .and_then(|name| name.strip_prefix(PREFIX)?.split('-').next()?.parse().ok());
        if writer.is_some_and(|pid| !crate::session::process_alive(pid)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abandoned_snapshots_are_removed() {
        let directory = asterune_testkit::scratch("abandoned-play-snapshots");
        fs::create_dir_all(&directory).unwrap();
        let mut writer = std::process::Command::new("sort")
            .stdin(std::process::Stdio::null())
            .spawn()
            .unwrap();
        writer.wait().unwrap();
        let file = |name: String| {
            let path = directory.join(name);
            fs::write(&path, b"").unwrap();
            path
        };
        let gone = file(format!("{PREFIX}{}-1-0.astg", writer.id()));
        let running = file(format!("{PREFIX}{}-1-0.astg", std::process::id()));
        let others = [
            file(format!("asterune-play-{}.snapshot", writer.id())),
            file(format!("{PREFIX}notes.txt")),
        ];

        remove_abandoned(&directory);

        assert!(!fs::exists(&gone));
        assert!(fs::exists(&running));
        assert!(others.iter().all(fs::exists));
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn replayed_snapshot_is_reused_and_removed_with_owner() {
        let project = crate::test_support::scratch_project("play-snapshot-owner", "Arena");
        let parked = OpenScenes::default();
        let mut last = LastSnapshot::default();

        let (first, _) = last.reuse_or_write(&project, &parked).unwrap();
        let (again, _) = last.reuse_or_write(&project, &parked).unwrap();
        let path = first.path_buf().clone();
        assert_eq!(again.path(), path);
        drop((first, again));
        assert!(fs::is_file(&path), "kept to play again");

        drop(last);
        assert!(!fs::exists(&path));
    }
}
