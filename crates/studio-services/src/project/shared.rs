mod transfer;
pub use transfer::SceneSnapshot;

use std::collections::BTreeMap;

use asterune_game_core::layout::Stored;
use asterune_game_core::serialize::save_astx_subtree;

use super::*;
use crate::i18n::tr;

#[derive(Default)]
pub(crate) struct SubtreeBytes(
    std::sync::Mutex<
        std::collections::HashMap<
            (bool, InstanceId),
            (InstanceArena, Option<std::sync::Arc<Vec<u8>>>),
        >,
    >,
);

impl SubtreeBytes {
    fn of(
        &self,
        saved: bool,
        arena: &InstanceArena,
        id: InstanceId,
    ) -> Option<std::sync::Arc<Vec<u8>>> {
        let lock = || {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some((from, bytes)) = lock().get(&(saved, id))
            && subtree_unchanged(arena, from, id)
        {
            return bytes.clone();
        }
        let bytes = save_astx_subtree(arena, id).ok().map(std::sync::Arc::new);
        let mut kept = lock();
        if kept.len() >= KEPT_SUBTREES {
            kept.clear();
        }
        kept.insert((saved, id), (arena.share(), bytes.clone()));
        bytes
    }

    fn keep_only(&self, live: &std::collections::HashSet<(bool, InstanceId)>) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|key, _| live.contains(key));
    }
}

const KEPT_SUBTREES: usize = 4096;

fn subtree_unchanged(arena: &InstanceArena, from: &InstanceArena, id: InstanceId) -> bool {
    if !arena.same_node(from, id) {
        return false;
    }
    let mut under: std::collections::HashSet<InstanceId> =
        arena.descendants(id).into_iter().collect();
    if !under.iter().all(|node| arena.same_node(from, *node)) {
        return false;
    }
    under.insert(id);
    arena.components_alike_where(from, |holder| under.contains(&holder))
}

const CONTENT_ROOTS: [ClassId; 4] = [
    ClassId::Server,
    ClassId::Client,
    ClassId::Shared,
    ClassId::Materials,
];

pub(super) fn content_of(arena: &InstanceArena, root: InstanceId) -> Vec<(String, InstanceId)> {
    let core: BTreeSet<InstanceId> = crate::core_scripts::pruned(arena, root)
        .into_iter()
        .collect();
    let mut roots = Vec::new();
    for service in arena.children(root) {
        if !arena
            .get(service)
            .is_some_and(|node| CONTENT_ROOTS.contains(&node.class))
        {
            continue;
        }
        for child in arena.children(service) {
            if arena.get(child).is_some_and(|node| node.archivable)
                && !core.contains(&child)
                && let Some(path) = instance_path(arena, root, child)
            {
                roots.push((path, child));
            }
        }
    }
    roots.sort();
    roots
}

impl StudioProject {
    pub fn shared_ids(&self) -> BTreeSet<InstanceId> {
        let mut ids = BTreeSet::new();
        let arena = self.document.arena();
        for (_, root) in self.shared_content() {
            ids.insert(root);
            ids.extend(arena.descendants(root));
        }
        ids
    }

    pub(crate) fn shared_content_in(
        &self,
        arena: &InstanceArena,
        root: InstanceId,
    ) -> Vec<(String, InstanceId)> {
        if !matches!(self.backing, Backing::Place(_)) {
            return Vec::new();
        }
        content_of(arena, root)
    }

    pub(crate) fn shared_root_paths(&self) -> Vec<String> {
        self.shared_content()
            .into_iter()
            .map(|(path, _)| path)
            .collect()
    }

    pub fn shared_bytes_warmer(&self) -> impl FnOnce() + Send + 'static {
        let cache = std::sync::Arc::clone(&self.subtree_bytes);
        let arena = self.document.arena().share();
        let root = self.document.root();
        let roots = self.shared_content();
        let saved = match &self.backing {
            Backing::Place(place) => place.saved.clone(),
            _ => None,
        };
        move || {
            use rayon::prelude::*;
            let live: std::collections::HashSet<(bool, InstanceId)> = roots
                .par_iter()
                .flat_map_iter(|(path, id)| {
                    cache.of(false, &arena, *id);
                    let before = saved.as_ref().and_then(|saved| {
                        let before = resolve_path(saved, root, path)?;
                        cache.of(true, saved, before);
                        Some((true, before))
                    });
                    std::iter::once((false, *id)).chain(before)
                })
                .collect();
            cache.keep_only(&live);
        }
    }

    #[cfg(test)]
    pub(crate) fn subtree_bytes_kept(&self) -> usize {
        self.subtree_bytes.0.lock().unwrap().len()
    }

    pub fn instance_at(&self, path: &str) -> Option<InstanceId> {
        resolve_path(self.document.arena(), self.document.root(), path)
    }

    fn backing_mut(&mut self) -> Result<&mut SceneBacking> {
        match &mut self.backing {
            Backing::Place(backing) => Ok(backing),
            Backing::Pending(_) => Err(anyhow!(
                "{}",
                tr!("common.labels.source_backed_project_required")
            )),
        }
    }

    fn receive_shared(
        &mut self,
        from: &StudioProject,
        paths: &[String],
        gone: &[String],
        label: &str,
    ) -> Result<usize> {
        let mut wanted: Vec<(String, InstanceId)> = Vec::new();
        for path in paths {
            let Some(theirs) = from.instance_at(path) else {
                continue;
            };
            let same = self.instance_at(path).is_some_and(|mine| {
                self.subtree_bytes.of(false, self.document.arena(), mine)
                    == from.subtree_bytes.of(false, from.document.arena(), theirs)
            });
            if !same {
                wanted.push((path.clone(), theirs));
            }
        }
        let given_saved = match &from.backing {
            Backing::Place(theirs) => theirs.saved.as_ref().is_some_and(|saved| {
                let root = from.document.root();
                wanted.iter().all(|(path, id)| {
                    resolve_path(saved, root, path).is_some_and(|before| {
                        from.subtree_bytes.of(true, saved, before)
                            == from.subtree_bytes.of(false, from.document.arena(), *id)
                    })
                }) && gone
                    .iter()
                    .all(|path| resolve_path(saved, root, path).is_none())
            }),
            _ => false,
        };
        let was_clean = !self.document.is_dirty() && given_saved;
        if !wanted.is_empty() || !gone.is_empty() {
            let root = self.document.root();
            let source = from.document.arena().share();
            let replacements = wanted.clone();
            let removals = gone.to_vec();
            self.document.edit(label, move |arena| {
                for path in &removals {
                    if let Some(id) = resolve_path(arena, root, path) {
                        arena.destroy(id).map_err(|error| anyhow!("{error:?}"))?;
                    }
                }
                for (path, id) in &replacements {
                    graft_at(arena, root, path, &source, *id)?;
                }
                Ok(())
            })?;
        }
        let given: Vec<(u64, Stored)> = match &from.backing {
            Backing::Place(theirs) => paths
                .iter()
                .filter_map(|path| from.instance_at(path))
                .flat_map(|id| std::iter::once(id).chain(from.document.arena().descendants(id)))
                .filter_map(|id| from.document.arena().unique_id(id))
                .filter_map(|uid| theirs.files.stored(uid).map(|stored| (uid, stored.clone())))
                .collect(),
            _ => Vec::new(),
        };
        let arena_now = self.document.arena().share();
        let backing = self.backing_mut()?;
        for (uid, stored) in given {
            backing.files.stored.insert(uid, stored);
        }
        if was_clean {
            backing.saved = Some(std::sync::Arc::new(arena_now));
            self.document.mark_saved();
        }
        Ok(wanted.len() + gone.len())
    }
}

fn instance_path(arena: &InstanceArena, root: InstanceId, id: InstanceId) -> Option<String> {
    asterune_game_core::instance::paths::instance_path(arena, root, id)
}

fn graft_at(
    arena: &mut InstanceArena,
    root: InstanceId,
    path: &str,
    source: &InstanceArena,
    top: InstanceId,
) -> Result<()> {
    let (parent_path, name) = path.rsplit_once('/').ok_or_else(|| {
        anyhow!(
            "{}",
            tr!("sync.errors.cannot_share_service_path", path = path)
        )
    })?;
    let parent = ensure_container(arena, root, parent_path)?;
    if let Some(old) = arena.find_first_child(parent, name, false) {
        arena.destroy(old).map_err(|error| anyhow!("{error:?}"))?;
    }
    arena
        .graft_subtree_keeping_identity(source, top, parent)
        .map_err(|error| anyhow!("{error:?}"))?;
    Ok(())
}

fn ensure_container(arena: &mut InstanceArena, root: InstanceId, path: &str) -> Result<InstanceId> {
    use asterune_game_core::instance::InstanceBuilder;
    let mut parts = path.split('/');
    let service = parts
        .next()
        .ok_or_else(|| anyhow!("{}", tr!("sync.errors.path_cannot_empty")))?;
    let mut id = arena
        .children(root)
        .into_iter()
        .find(|id| arena.get(*id).is_some_and(|node| node.name == service))
        .ok_or_else(|| {
            anyhow!(
                "{}",
                tr!("sync.messages.place_no_service", service = service)
            )
        })?;
    for part in parts {
        id = match arena.find_first_child(id, part, false) {
            Some(child) => child,
            None => InstanceBuilder::new(ClassId::Folder, part, InstanceComponent::None)
                .parent(id)
                .build(arena),
        };
    }
    Ok(id)
}

pub fn roots(project: &StudioProject) -> BTreeMap<String, InstanceId> {
    project.shared_content().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_game_core::instance::ecs::{ComponentDef, FieldDef, FieldValue};

    fn folder(arena: &mut InstanceArena, name: &str, parent: Option<InstanceId>) -> InstanceId {
        let id = arena.allocate(ClassId::Folder, name, InstanceComponent::None);
        arena.set_parent(id, parent).unwrap();
        id
    }

    #[test]
    fn subtree_bytes_follow_component_write() {
        let mut arena = InstanceArena::new();
        let (value, _) = arena
            .define_component(ComponentDef::new("Box").field(FieldDef::number("Value", 0.0)))
            .unwrap();
        let top = folder(&mut arena, "Top", None);
        let inner = folder(&mut arena, "Inner", Some(top));
        let other = folder(&mut arena, "Other", None);
        arena.add_component(inner, value, &[]).unwrap();
        arena.add_component(other, value, &[]).unwrap();
        let cache = SubtreeBytes::default();
        let before = cache.of(false, &arena, top).unwrap();

        arena
            .set_component_field_named(other, value, "Value", FieldValue::Float(7.0))
            .unwrap();
        assert!(
            std::sync::Arc::ptr_eq(&before, &cache.of(false, &arena, top).unwrap()),
            "a write outside the subtree keeps its bytes"
        );

        arena
            .set_component_field_named(inner, value, "Value", FieldValue::Float(42.0))
            .unwrap();
        let after = cache.of(false, &arena, top).unwrap();
        assert_ne!(before, after);
        assert_eq!(*after, save_astx_subtree(&arena, top).unwrap());
    }
}
