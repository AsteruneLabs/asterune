use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::content::{Content, Snapshot};
use crate::{OpenScenes, StudioProject};

pub(super) struct AstraWatch {
    snapshot: PathBuf,
    revision: u64,
    sources: u64,
    pending: Option<Snapshot>,
    restart: bool,
    server: bool,
    root: PathBuf,
    natives: u64,
    natives_checked: asterune_platform::time::Instant,
}

pub(super) enum Edited {
    Nothing,
    Restarting,
    Noticed,
}

impl AstraWatch {
    pub(super) fn new(
        project: &StudioProject,
        snapshot: PathBuf,
        restart: bool,
        server: bool,
    ) -> Self {
        let _ = asterune_platform::fs::remove_file(&snapshot);
        Self {
            snapshot,
            revision: project.document().revision(),
            sources: sources(project),
            pending: None,
            restart,
            server,
            root: project.root().to_path_buf(),
            natives: native_sources(project.root()),
            natives_checked: asterune_platform::time::Instant::now(),
        }
    }

    pub(super) fn has_server(&self) -> bool {
        self.server
    }

    pub(super) fn restarts(&self) -> bool {
        self.restart
    }

    pub(super) fn snapshot_path(&self) -> &Path {
        &self.snapshot
    }

    pub(super) fn restarting(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn tick(&mut self, project: &StudioProject, parked: &OpenScenes) -> Result<Edited> {
        if self.pending.is_some() {
            return Ok(Edited::Nothing);
        }
        let mut edited = false;
        let revision = project.document().revision();
        if revision != self.revision {
            self.revision = revision;
            let now = sources(project);
            edited |= now != self.sources;
            self.sources = now;
        }
        if self.natives_checked.elapsed() >= asterune_platform::time::Duration::from_secs(1) {
            self.natives_checked = asterune_platform::time::Instant::now();
            let now = native_sources(&self.root);
            edited |= now != self.natives;
            self.natives = now;
        }
        if !edited {
            return Ok(Edited::Nothing);
        }
        if !self.restart {
            return Ok(Edited::Noticed);
        }
        let place = Snapshot::write(&Content::capture(project, parked)?)?;
        let _ = asterune_platform::fs::remove_file(&self.snapshot);
        asterune_platform::fs::write(self.snapshot.with_extension("request"), b"")?;
        self.pending = Some(place);
        Ok(Edited::Restarting)
    }

    pub(super) fn ready(&mut self) -> Option<(PathBuf, Snapshot)> {
        if !asterune_platform::fs::is_file(&self.snapshot) {
            return None;
        }
        self.pending
            .take()
            .map(|place| (self.snapshot.clone(), place))
    }

    pub(super) fn give_up(&mut self) {
        self.pending = None;
    }
}

impl Drop for AstraWatch {
    fn drop(&mut self) {
        let _ = asterune_platform::fs::remove_file(&self.snapshot);
        let _ = asterune_platform::fs::remove_file(self.snapshot.with_extension("request"));
    }
}

fn sources(project: &StudioProject) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let document = project.document();
    let arena = document.arena();
    for node in arena.iter() {
        if let asterune_game_core::instance::InstanceComponent::Script(script) = &node.component {
            node.id.hash(&mut hasher);
            script.source.hash(&mut hasher);
            script.disabled.hash(&mut hasher);
        }
    }
    hasher.finish()
}

fn native_sources(root: &Path) -> u64 {
    fn walk(dir: &Path, hasher: &mut std::collections::hash_map::DefaultHasher) {
        let Ok(entries) = asterune_platform::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(asterune_platform::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if entry.file_name() != "target" && entry.file_name() != ".git" {
                    walk(&path, hasher);
                }
                continue;
            }
            path.hash(hasher);
            meta.len().hash(hasher);
            meta.modified().ok().hash(hasher);
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    walk(
        &root.join(asterune_build::native::astra_modules::SOURCE_DIR),
        &mut hasher,
    );
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::native_sources;

    #[test]
    fn native_sources_change_on_edit_not_build_output() {
        let root = asterune_testkit::scratch("native-sources");
        let src = root.join("native/noise/src");
        asterune_platform::fs::create_dir_all(&src).unwrap();
        asterune_platform::fs::write(src.join("lib.rs"), "fn a() {}").unwrap();
        let before = native_sources(&root);
        let target = root.join("native/noise/target");
        asterune_platform::fs::create_dir_all(&target).unwrap();
        asterune_platform::fs::write(target.join("out.so"), "built").unwrap();
        assert_eq!(
            native_sources(&root),
            before,
            "build output is not a source"
        );
        asterune_platform::fs::write(src.join("lib.rs"), "fn a() { /* longer */ }").unwrap();
        assert_ne!(native_sources(&root), before);
    }
}
