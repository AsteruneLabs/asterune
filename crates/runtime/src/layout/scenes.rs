use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use super::LayoutError;
use crate::instance::{InstanceArena, InstanceId};
use crate::scene::{self, SCENES_DIRECTORY, SceneTemplate};
use crate::serialize::json::{Json, parse};

pub struct MadeScene {
    pub template: Arc<SceneTemplate>,
    pub source_ids: HashMap<u64, u64>,
}

pub fn make_scene(
    project: &Path,
    key: &str,
    arena: &InstanceArena,
    root: InstanceId,
    templates: &dyn Fn(&str) -> Option<Arc<SceneTemplate>>,
) -> Result<MadeScene, LayoutError> {
    if !scene::is_scene_key(key) {
        return Err(LayoutError::Layout(format!("'{key}' is not a scene key")));
    }
    if scene_keys(project)?
        .iter()
        .any(|known| known.eq_ignore_ascii_case(key))
    {
        return Err(LayoutError::Layout(format!(
            "the game has a scene '{key}' already"
        )));
    }
    let mut copy = InstanceArena::new();
    let holder = copy.allocate(
        crate::instance::ClassId::Folder,
        "holder",
        crate::instance::InstanceComponent::None,
    );
    let made = copy
        .graft_subtree_keeping_identity(arena, root, holder)
        .map_err(|error| LayoutError::Layout(format!("{error:?}")))?;
    copy.set_parent(made, None)
        .map_err(|error| LayoutError::Layout(format!("{error:?}")))?;
    let _ = copy.destroy(holder);

    if scene::enclosing_instance(arena, root).is_some() {
        return Err(LayoutError::Layout(
            "a scene is made of what is the scene's own, not of part of an instance".into(),
        ));
    }
    let pairs: Vec<(InstanceId, InstanceId)> = {
        let mut pairs = vec![(made, root)];
        let mut at = 0;
        while at < pairs.len() {
            let (into, from) = pairs[at];
            pairs.extend(copy.children(into).into_iter().zip(arena.children(from)));
            at += 1;
        }
        pairs
    };
    let outermost_within = |id: InstanceId| -> Option<InstanceId> {
        let mut found = None;
        let mut cursor = arena.get(id).and_then(|node| node.parent);
        while let Some(current) = cursor {
            if arena.get(current).is_some_and(|node| node.scene.is_some()) {
                found = Some(current);
            }
            if current == root {
                break;
            }
            cursor = arena.get(current).and_then(|node| node.parent);
        }
        found
    };
    let mut source_ids: HashMap<u64, u64> = HashMap::new();
    for (into, from) in &pairs {
        let old = arena
            .unique_id(*from)
            .ok_or_else(|| LayoutError::Layout("every node needs a unique id".into()))?;
        let fresh = match outermost_within(*from) {
            Some(instance) => {
                let instance_old = arena.unique_id(instance).unwrap_or_default();
                let instance_new = source_ids[&instance_old];
                scene::derive_id(instance_new, scene::source_id(instance_old, old))
            }
            None => crate::instance::fresh_unique_id(),
        };
        source_ids.insert(old, fresh);
        let _ = copy.set_unique_id(*into, Some(fresh));
    }

    let name = scene::root_name(key).to_owned();
    let _ = copy.set_name(made, name.clone());
    let unique_of = |id: InstanceId| copy.unique_id(id);
    let store = crate::blobs::BlobStore::of_project(project);
    let mut failed = None;
    let json = crate::serialize::json::subtree_json(
        &copy,
        made,
        &crate::serialize::json::WriteSubtree {
            implicit_name: Some(&name),
            baseline: None,
            alone: false,
            keep: None,
            templates: Some(templates),
        },
        &unique_of,
        &mut |_, object| object.clone(),
        &mut |kind, bytes| match store.write(kind, bytes) {
            Ok(hash) => hash,
            Err(error) => {
                failed = Some(error);
                crate::blobs::hash_shared(bytes)
            }
        },
    )
    .map_err(|error| LayoutError::Layout(format!("scene '{key}': {error}")))?;
    if let Some(error) = failed {
        return Err(LayoutError::Blob(error));
    }
    let path = project.join(SCENES_DIRECTORY).join(format!("{key}.json"));
    if let Some(directory) = path.parent() {
        asterune_platform::fs::create_dir_all(directory)
            .map_err(|error| LayoutError::Layout(format!("{}: {error}", directory.display())))?;
    }
    {
        use std::io::Write;
        let mut file = asterune_platform::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| LayoutError::Layout(format!("{}: {error}", path.display())))?;
        file.write_all((crate::serialize::json::print(&json) + "\n").as_bytes())
            .map_err(|error| LayoutError::Layout(format!("{}: {error}", path.display())))?;
    }
    let template = super::read_scene_template(project, key, &Default::default())?;
    Ok(MadeScene {
        template,
        source_ids,
    })
}

pub fn scene_dependencies(
    project: &Path,
) -> Result<BTreeMap<String, BTreeSet<String>>, LayoutError> {
    SceneDependencies::default().read(project)
}

#[derive(Default)]
pub struct SceneDependencies {
    files: HashMap<std::path::PathBuf, FileUses>,
    generation: u64,
}

struct FileUses {
    len: u64,
    modified: Option<asterune_platform::time::SystemTime>,
    uses: BTreeSet<String>,
    seen: u64,
}

impl SceneDependencies {
    pub fn read(
        &mut self,
        project: &Path,
    ) -> Result<BTreeMap<String, BTreeSet<String>>, LayoutError> {
        use rayon::prelude::*;
        type Listed = Vec<(
            std::path::PathBuf,
            u64,
            Option<asterune_platform::time::SystemTime>,
        )>;
        fn files(path: &Path, out: &mut Listed) {
            let Ok(entries) = asterune_platform::fs::read_dir(path) else {
                return;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let Ok(meta) = entry.metadata() else { continue };
                let path = entry.path();
                if meta.is_dir() {
                    files(&path, out);
                } else if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    out.push((path, meta.len(), meta.modified().ok()));
                }
            }
        }
        let scenes = project.join(SCENES_DIRECTORY);
        let listed: Vec<(String, Listed)> = scene_keys(project)?
            .into_par_iter()
            .map(|key| {
                let file = scenes.join(format!("{key}.json"));
                let mut paths = Vec::new();
                match asterune_platform::fs::metadata(&file) {
                    Ok(meta) if meta.is_file() => {
                        paths.push((file, meta.len(), meta.modified().ok()))
                    }
                    _ => files(&scenes.join(&key), &mut paths),
                }
                (key, paths)
            })
            .collect();
        self.generation += 1;
        let generation = self.generation;
        let mut stale: Vec<&std::path::PathBuf> = Vec::new();
        for (path, len, modified) in listed.iter().flat_map(|(_, paths)| paths) {
            match self.files.get_mut(path) {
                Some(known) if known.len == *len && known.modified == *modified => {
                    known.seen = generation
                }
                _ => stale.push(path),
            }
        }
        let read: Vec<Option<BTreeSet<String>>> =
            stale.par_iter().map(|path| file_uses(path)).collect();
        let fresh: HashMap<&std::path::PathBuf, BTreeSet<String>> = stale
            .into_iter()
            .zip(read)
            .filter_map(|(path, uses)| Some((path, uses?)))
            .collect();
        let mut found = BTreeMap::new();
        for (key, paths) in &listed {
            let mut uses = BTreeSet::new();
            for (path, len, modified) in paths {
                if let Some(read) = fresh.get(path) {
                    uses.extend(read.iter().cloned());
                    self.files.insert(
                        path.clone(),
                        FileUses {
                            len: *len,
                            modified: *modified,
                            uses: read.clone(),
                            seen: generation,
                        },
                    );
                } else if let Some(known) = self
                    .files
                    .get(path)
                    .filter(|known| known.seen == generation)
                {
                    uses.extend(known.uses.iter().cloned());
                }
            }
            found.insert(key.clone(), uses);
        }
        self.files.retain(|_, known| known.seen == generation);
        Ok(found)
    }
}

fn file_uses(path: &Path) -> Option<BTreeSet<String>> {
    fn walk(value: &Json, out: &mut BTreeSet<String>) {
        if let Some(source) = value
            .get("scene")
            .and_then(|link| link.get("source"))
            .and_then(Json::as_str)
        {
            out.insert(source.to_owned());
        }
        if let Some(children) = value.get("children").and_then(Json::as_array) {
            for child in children {
                walk(child, out);
            }
        }
        if let Some(Json::Object(overrides)) =
            value.get("scene").and_then(|link| link.get("overrides"))
        {
            for entry in overrides {
                walk(&entry.value, out);
            }
        }
    }
    let text = asterune_platform::fs::read_to_string(path).ok()?;
    let mut uses = BTreeSet::new();
    if (text.contains("\"source\"") || text.contains("\\u"))
        && let Ok(json) = parse(&text)
    {
        walk(&json, &mut uses);
    }
    Some(uses)
}

pub fn dependency_cycles(dependencies: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
    let mut cycles: BTreeSet<Vec<String>> = BTreeSet::new();
    fn visit(
        key: &str,
        dependencies: &BTreeMap<String, BTreeSet<String>>,
        path: &mut Vec<String>,
        cycles: &mut BTreeSet<Vec<String>>,
    ) {
        if let Some(at) = path.iter().position(|seen| seen == key) {
            let mut cycle = path[at..].to_vec();
            let smallest = cycle
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.cmp(b.1))
                .map_or(0, |(index, _)| index);
            cycle.rotate_left(smallest);
            cycles.insert(cycle);
            return;
        }
        if path.len() > 64 {
            return;
        }
        path.push(key.to_owned());
        for next in dependencies.get(key).into_iter().flatten() {
            visit(next, dependencies, path, cycles);
        }
        path.pop();
    }
    for key in dependencies.keys() {
        visit(key, dependencies, &mut Vec::new(), &mut cycles);
    }
    cycles.into_iter().collect()
}

use super::scene_keys;
