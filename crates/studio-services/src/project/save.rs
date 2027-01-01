use std::collections::{HashMap, HashSet};

use asterune_studio_document::SaveMark;

use super::*;

pub const BIG_MODEL: usize = 256;
use crate::session::history::{self, Snapshot};

pub struct PendingSave {
    root: PathBuf,
    key: String,
    document: u64,
    arena: std::sync::Arc<InstanceArena>,
    saved: Option<std::sync::Arc<InstanceArena>>,
    files: SceneFiles,
    exclude: BTreeSet<InstanceId>,
    scopes: HashMap<InstanceId, layout::Scope>,
    mark: Option<SaveMark>,
    reason: &'static str,
    read_only: bool,
}

pub struct SavedFiles {
    root: PathBuf,
    document: u64,
    arena: std::sync::Arc<InstanceArena>,
    root_id: InstanceId,
    written: Vec<PathBuf>,
    files: Option<SceneFiles>,
    assigned: Vec<(InstanceId, u64)>,
    mark: Option<SaveMark>,
    failure: Option<anyhow::Error>,
}

impl SavedFiles {
    pub fn written(&self) -> &[PathBuf] {
        &self.written
    }

    pub fn view(&self) -> (&InstanceArena, InstanceId) {
        (&self.arena, self.root_id)
    }

    pub fn succeeded_for(&self, project: &StudioProject) -> bool {
        self.failure.is_none()
            && self.root == project.root
            && self.document == project.document.load_token()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveStage {
    Serializing,
    KeepingHistory,
    Writing,
}

pub(super) fn changes_since(
    arena: &InstanceArena,
    saved: &InstanceArena,
    files: &SceneFiles,
) -> (HashSet<InstanceId>, HashSet<u64>) {
    let differences = arena.differences(saved);
    let changed: HashSet<InstanceId> = differences
        .written
        .iter()
        .chain(&differences.only_here)
        .copied()
        .collect();
    let mut touched = HashSet::new();
    for gone in differences.only_there {
        let mut cursor = Some(gone);
        while let Some(id) = cursor {
            let Some(node) = saved.get(id) else { break };
            if let Some(uid) = node.unique_id
                && files.stored(uid).is_some()
            {
                touched.insert(uid);
                break;
            }
            cursor = node.parent;
        }
    }
    (changed, touched)
}

impl PendingSave {
    pub fn write(self, progress: &dyn Fn(f32, SaveStage)) -> SavedFiles {
        let root_id = self
            .arena
            .iter()
            .find(|node| node.parent.is_none() && node.class == ClassId::DataModel)
            .map_or(0, |node| node.id);
        let mut saved = SavedFiles {
            root: self.root.clone(),
            document: self.document,
            arena: self.arena,
            root_id,
            written: Vec::new(),
            files: None,
            assigned: Vec::new(),
            mark: None,
            failure: None,
        };
        if self.read_only {
            saved.files = Some(self.files);
            saved.mark = self.mark;
            progress(1.0, SaveStage::Writing);
            return saved;
        }
        let outcome = (|| -> Result<()> {
            progress(0.0, SaveStage::Serializing);
            let exclude = &self.exclude;
            let scopes = &self.scopes;
            let options = layout::SaveOptions {
                exclude: &|id| exclude.contains(&id),
                verbatim: true,
                scope_of: &|id| scopes.get(&id).cloned(),
            };
            let plan = match &self.saved {
                Some(before) => {
                    let (changed, touched) = changes_since(&saved.arena, before, &self.files);
                    layout::plan_save(
                        &self.root,
                        &self.files,
                        &saved.arena,
                        layout::Changes::Some {
                            changed: &changed,
                            touched: &touched,
                        },
                        &options,
                    )
                }
                None => layout::plan_save(
                    &self.root,
                    &self.files,
                    &saved.arena,
                    layout::Changes::All,
                    &options,
                ),
            }
            .map_err(|error| anyhow!("{error}"))?;
            saved.assigned = plan.assigned.clone();
            progress(0.6, SaveStage::KeepingHistory);
            let mut history = Snapshot::begin(&self.root, Some(&self.key), self.reason);
            let root = self.root.clone();
            let mut written = Vec::new();
            progress(0.7, SaveStage::Writing);
            let applied = layout::apply_plan(&self.root, plan, &mut |event| match event {
                layout::FileEvent::Replacing(path) => {
                    if let Err(error) = history.keep_current(&root.join(path)) {
                        tracing::warn!(
                            "Failed to record previous version in save history: {error:#}"
                        );
                    }
                }
                layout::FileEvent::Written(path) => {
                    let path = root.join(path);
                    crate::session::watch::note_own_write(&path);
                    history.note_added(&path);
                    written.push(path);
                }
                layout::FileEvent::Removed(path) => {
                    crate::session::watch::note_own_removal(&root.join(path));
                }
            });
            if let Err(error) = history.finish() {
                tracing::warn!("Failed to record previous version in save history: {error:#}");
            }
            saved.written = written;
            let files = applied.map_err(|error| anyhow!("{error}"))?;
            saved.files = Some(files);
            saved.mark = self.mark;
            Ok(())
        })();
        saved.failure = outcome.err();
        progress(1.0, SaveStage::Writing);
        saved
    }
}

impl StudioProject {
    pub fn save(&mut self) -> Result<()> {
        self.save_as(history::SAVE)
    }

    pub fn save_by_command(&mut self) -> Result<()> {
        self.save_as(history::COMMAND)
    }

    fn save_as(&mut self, reason: &'static str) -> Result<()> {
        let mut pending = self.begin_save()?;
        pending.reason = reason;
        let saved = pending.write(&|_, _| {});
        self.finish_save(saved)
    }

    pub fn begin_save(&mut self) -> Result<PendingSave> {
        self.begin(true)
    }

    fn begin(&mut self, whole: bool) -> Result<PendingSave> {
        if self.is_pending() {
            bail!(
                "{}",
                tr!("project.messages.place_loading_progress_save_unavailable_until_loading")
            );
        }
        if whole {
            self.document.preview_commit()?;
        }
        let exclude = load::unsaved_subtrees(&self.document);
        let Backing::Place(backing) = &self.backing else {
            bail!("{}", tr!("common.labels.source_backed_project_required"));
        };
        let (root, key) = match &backing.location.package {
            Some(package) => (package.root.clone(), package.scene.clone()),
            None => (self.root.clone(), backing.location.key.clone()),
        };
        Ok(PendingSave {
            root,
            key,
            document: self.document.load_token(),
            arena: self
                .document
                .shared_arena()
                .unwrap_or_else(|| std::sync::Arc::new(self.document.arena().share())),
            saved: backing.saved.clone(),
            files: backing.files.clone(),
            exclude,
            scopes: backing.scopes.clone(),
            mark: whole.then(|| self.document.save_mark()),
            reason: history::SAVE,
            read_only: backing
                .location
                .package
                .as_ref()
                .is_some_and(|package| !package.editable),
        })
    }

    pub fn finish_save(&mut self, saved: SavedFiles) -> Result<()> {
        let root = self
            .backing
            .location()
            .map_or(self.root.as_path(), |location| {
                location.files_root(&self.root)
            });
        if saved.root != root || saved.document != self.document.load_token() {
            bail!("{}", tr!("tasks.errors.place_changed"));
        }
        let SavedFiles {
            arena,
            written,
            files,
            assigned,
            mark,
            failure,
            ..
        } = saved;
        self.written = written;
        if let Some(error) = failure {
            return Err(error);
        }
        self.document.adopt_unique_ids(&assigned);
        let arena = if assigned.is_empty() {
            arena
        } else {
            let mut arena = std::sync::Arc::try_unwrap(arena).unwrap_or_else(|arena| arena.share());
            layout::give_assigned_ids(&mut arena, &assigned);
            std::sync::Arc::new(arena)
        };
        if let (Backing::Place(backing), Some(files)) = (&mut self.backing, files) {
            backing.files = files;
            if let Some(old) = backing.saved.replace(arena) {
                asterune_game_core::blobs::background(move || drop(old));
            }
            backing.scopes.clear();
        }
        let whole = mark.is_some();
        if let Some(mark) = mark {
            self.document.mark_saved_at(mark);
        }
        let scripts_moved = self.written.iter().any(|path| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            name.ends_with(".astra") || name.ends_with(".meta.json") || name == "init.json"
        });
        if scripts_moved {
            self.refresh_astra_workspace(false);
        }
        self.refresh_assets_module();
        if whole {
            tracing::info!(
                "Saved scene '{}' (files written: {})",
                self.manifest.name,
                self.written.len()
            );
        }
        Ok(())
    }

    pub fn identity_of(&mut self, id: InstanceId) -> Option<u64> {
        if let Some(uid) = self.document.arena().unique_id(id) {
            return Some(uid);
        }
        let Backing::Place(backing) = &self.backing else {
            return None;
        };
        let exclude = load::unsaved_subtrees(&self.document);
        let scopes = &backing.scopes;
        let options = layout::SaveOptions {
            exclude: &|id| exclude.contains(&id),
            verbatim: true,
            scope_of: &|id| scopes.get(&id).cloned(),
        };
        let empty = std::collections::HashSet::new();
        let plan = layout::plan_save(
            &self.root,
            &backing.files,
            self.document.arena(),
            layout::Changes::Some {
                changed: &empty,
                touched: &Default::default(),
            },
            &options,
        )
        .ok()?;
        let assigned: Vec<(InstanceId, u64)> = plan
            .assigned
            .iter()
            .copied()
            .filter(|(at, _)| *at == id)
            .collect();
        self.document.adopt_unique_ids(&assigned);
        self.document.arena().unique_id(id)
    }

    pub fn stored_as_folder(&self, id: InstanceId) -> Option<bool> {
        let Backing::Place(backing) = &self.backing else {
            return None;
        };
        let node = self.document.arena().get(id)?;
        if node.class == ClassId::Folder || node.class.is_a("BaseScript") {
            return None;
        }
        let uid = node.unique_id?;
        let stored = backing.files.stored(uid)?;
        match stored.storage {
            layout::Storage::Scene => Some(false),
            layout::Storage::Directory => Some(true),
            _ => None,
        }
    }

    pub fn store_as_folder(&mut self, id: InstanceId, folder: bool) -> Result<()> {
        let Some(now) = self.stored_as_folder(id) else {
            bail!("{}", tr!("document.errors.store_as_unavailable_object"));
        };
        if now == folder {
            return Ok(());
        }
        if let Some(reason) = self.document.locked() {
            bail!("{reason}");
        }
        let uid = self
            .document
            .arena()
            .unique_id(id)
            .expect("a stored instance has an id");
        let Backing::Place(backing) = &mut self.backing else {
            unreachable!("stored_as_folder answered");
        };
        let path = backing
            .files
            .stored(uid)
            .map(|stored| stored.path.clone())
            .unwrap_or_default();
        if folder {
            backing.files.directories.insert(uid);
        } else {
            backing.files.directories.remove(&uid);
            backing.files.pending.insert(format!("{path}.json"));
        }
        self.document.mark_unsaved();
        Ok(())
    }

    pub fn lay_out_import(&mut self, root: InstanceId) -> usize {
        let Backing::Place(backing) = &mut self.backing else {
            return 0;
        };
        let arena = self.document.arena();
        let mut made = 0;
        for id in std::iter::once(root).chain(arena.descendants(root)) {
            let Some(node) = arena.get(id) else { continue };
            if node.class != ClassId::Object || node.children.is_empty() {
                continue;
            }
            if arena.descendants(id).len() < BIG_MODEL {
                continue;
            }
            if let Some(uid) = node.unique_id
                && backing.files.directories.insert(uid)
            {
                made += 1;
            }
        }
        let parts: Vec<_> = std::iter::once(root)
            .chain(arena.descendants(root))
            .filter_map(|id| arena.object(id)?.geometry.as_ref()?.source.mesh().cloned())
            .collect();
        asterune_game_core::blobs::write_meshes_in_background(&self.root, parts);
        made
    }

    pub fn recovery_overlay(&self) -> Result<crate::session::recovery::Overlay> {
        let Backing::Place(backing) = &self.backing else {
            bail!("{}", tr!("common.labels.source_backed_project_required"));
        };
        let package = backing.location.package.as_ref();
        if package.is_some_and(|package| !package.editable) {
            return Ok(Default::default());
        }
        let files_root = backing.location.files_root(&self.root).to_path_buf();
        let prefix = package.map_or_else(String::new, |package| {
            layout::package_overlay_prefix(&package.name)
        });
        let arena = self.document.arena();
        let exclude = load::unsaved_subtrees(&self.document);
        let options = layout::SaveOptions {
            exclude: &|id| exclude.contains(&id),
            verbatim: true,
            scope_of: &|id| backing.scopes.get(&id).cloned(),
        };
        let plan = match &backing.saved {
            Some(before) => {
                let (changed, touched) = changes_since(arena, before, &backing.files);
                layout::plan_save(
                    &files_root,
                    &backing.files,
                    arena,
                    layout::Changes::Some {
                        changed: &changed,
                        touched: &touched,
                    },
                    &options,
                )
            }
            None => layout::plan_save(
                &files_root,
                &backing.files,
                arena,
                layout::Changes::All,
                &options,
            ),
        }
        .map_err(|error| anyhow!("{error}"))?;
        write_overlay_blobs(&files_root, &plan)?;
        let mut overlay = crate::session::recovery::Overlay::new();
        for (from, to) in &plan.moves {
            if let Ok(bytes) = fs::read(files_root.join(from)) {
                overlay.insert(format!("{prefix}{to}"), Some(bytes));
            }
            overlay.insert(format!("{prefix}{from}"), None);
        }
        for path in &plan.deletes {
            overlay.insert(format!("{prefix}{path}"), None);
        }
        for (path, bytes) in plan.writes {
            overlay.insert(format!("{prefix}{path}"), Some(bytes));
        }
        Ok(overlay)
    }

    pub fn save_content(&mut self) -> Result<Vec<PathBuf>> {
        if !matches!(self.backing, Backing::Place(_)) {
            bail!("{}", tr!("common.labels.source_backed_project_required"));
        }
        let pending = self.begin(false)?;
        let saved = pending.write(&|_, _| {});
        self.finish_save(saved)?;
        Ok(self.written.clone())
    }
}

fn write_overlay_blobs(root: &Path, plan: &layout::SavePlan) -> Result<()> {
    use rayon::prelude::*;
    let store = asterune_game_core::blobs::BlobStore::of_project(root);
    let write = |(kind, hash, bytes): &(_, _, std::sync::Arc<[u8]>)| {
        store.write_hashed(*kind, *hash, bytes)
    };
    match plan.blobs.as_slice() {
        [] => (),
        [one] => write(one)?,
        blobs => blobs
            .par_chunks(blobs.len().div_ceil(4))
            .try_for_each(|chunk| chunk.iter().try_for_each(write))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::blobs::{BlobHash, BlobKind, BlobStore};

    #[test]
    fn overlay_writes_all_blobs_before_returning() {
        let root = asterune_testkit::scratch("overlay-blobs");
        let store = BlobStore::of_project(&root);
        let mut plan = layout::SavePlan::default();
        for value in 0u8..9 {
            let bytes = [value; 64];
            plan.blobs
                .push((BlobKind::Mesh, BlobHash::of(&bytes), bytes.into()));
        }
        write_overlay_blobs(&root, &plan).unwrap();
        for value in 0u8..9 {
            let expected = [value; 64];
            assert_eq!(
                store.read(BlobKind::Mesh, BlobHash::of(&expected)).unwrap(),
                expected
            );
        }
        let blocked = root.join("file");
        fs::write(&blocked, b"").unwrap();
        assert!(write_overlay_blobs(&blocked, &plan).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
