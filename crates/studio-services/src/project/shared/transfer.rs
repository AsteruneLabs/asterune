use asterune_game_core::serialize::{save_astx, save_astx_excluding};

use super::*;

impl StudioProject {
    pub fn adopt_shared_from(&mut self, from: &mut StudioProject) -> Result<bool> {
        if !matches!(
            (&self.backing, &from.backing),
            (Backing::Place(_), Backing::Place(_))
        ) {
            return Ok(false);
        }
        if self.content_owner() != from.content_owner() {
            return Ok(false);
        }
        let paths = from.shared_root_paths();
        let theirs: BTreeSet<&String> = paths.iter().collect();
        let known = match &from.backing {
            Backing::Place(backing) => &backing.shared_known,
            Backing::Pending(_) => return Ok(false),
        };
        let gone: Vec<String> = self
            .shared_root_paths()
            .into_iter()
            .filter(|path| !theirs.contains(path) && known.contains(path))
            .collect();
        let taken = if paths.is_empty() && gone.is_empty() {
            0
        } else {
            self.receive_shared(
                from,
                &paths,
                &gone,
                "Import shared code from the previous scene",
            )?
        };
        let now = self.shared_root_paths().into_iter().collect();
        if let Backing::Place(backing) = &mut self.backing {
            backing.shared_known = now;
        }
        Ok(taken > 0)
    }

    pub fn astx_with_shared_from(&self, current: &StudioProject) -> Result<Vec<u8>> {
        SceneSnapshot::of(self).astx_with_shared(&SceneSnapshot::of(current), false)
    }

    pub fn authored_astx_with_shared_from(&self, current: &StudioProject) -> Result<Vec<u8>> {
        SceneSnapshot::of(self).astx_with_shared(&SceneSnapshot::of(current), true)
    }
}

pub struct SceneSnapshot {
    arena: InstanceArena,
    root: InstanceId,
    shared: Vec<(String, InstanceId)>,
    project: PathBuf,
    owner: Option<PathBuf>,
    scene: Option<(String, String)>,
}

impl SceneSnapshot {
    pub fn of(project: &StudioProject) -> Self {
        let mut arena = project.document.arena().share();
        for (id, _) in project.document.beside() {
            let _ = arena.destroy(id);
        }
        Self {
            arena,
            root: project.document.root(),
            shared: project.shared_content(),
            project: project.root.clone(),
            owner: project.content_owner().map(Path::to_path_buf),
            scene: project
                .files()
                .map(|files| (files.project_id.clone(), files.key.clone())),
        }
    }

    fn packed(&self, arena: &InstanceArena) -> InstanceArena {
        let mut arena = arena.share();
        if let Some((project_id, key)) = &self.scene {
            layout::rooted(&mut arena, project_id, key);
        }
        arena
    }

    pub fn arena(&self) -> &InstanceArena {
        &self.arena
    }

    pub fn root(&self) -> InstanceId {
        self.root
    }

    pub fn project(&self) -> &Path {
        &self.project
    }

    pub fn astx(&self, authored: bool) -> Result<Vec<u8>> {
        let arena = self.packed(&self.arena);
        let bytes = if authored {
            save_astx_excluding(&arena, &core_scripts::pruned(&arena, self.root))
        } else {
            save_astx(&arena)
        };
        bytes.with_context(|| tr!("document.labels.document_exceeds_serialization_size_limit"))
    }

    pub fn astx_with_shared(&self, current: &SceneSnapshot, authored: bool) -> Result<Vec<u8>> {
        if current.shared.is_empty() || current.owner != self.owner {
            return self.astx(authored);
        }
        let mut arena = self.arena.share();
        let root = self.root;
        for (path, id) in &current.shared {
            if let Some((parent_path, name)) = path.rsplit_once('/')
                && let Some(parent) = resolve_path(&arena, root, parent_path)
            {
                if let Some(old) = arena.find_first_child(parent, name, false) {
                    let _ = arena.destroy(old);
                }
                let _ = arena.graft_subtree_keeping_identity(&current.arena, *id, parent);
            }
        }
        let arena = self.packed(&arena);
        let excluded = if authored {
            core_scripts::pruned(&arena, root)
        } else {
            Vec::new()
        };
        save_astx_excluding(&arena, &excluded).with_context(|| {
            tr!("project.messages.place_shared_code_exceeds_serialization_size_limit")
        })
    }
}
