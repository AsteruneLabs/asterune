use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use super::names::{ScriptKind, escape_name, init_script, meta_of, unescape_stem};
use super::read::entry_rel_under;
use super::{
    GAME_ROOTS, INIT_FILE, LayoutError, SCENE_FILE, SCENES_DIRECTORY, SceneFiles, Scope, Stamp,
    Storage, Stored, data, io, join,
};
use crate::blobs::{BlobHash, BlobKind, BlobStore};
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId, SaveFilter};
use crate::serialize::json::scene::instance_object;
use crate::serialize::json::syntax::{Json, print};
use crate::serialize::json::{
    WriteSubtree, derived_id, encode_id, objects_by_id, parse, subtree_json, unique_prop_record,
};
use crate::serialize::props::{PropMap, PropVal};

pub enum Changes<'a> {
    All,
    Some {
        changed: &'a HashSet<InstanceId>,
        touched: &'a HashSet<u64>,
    },
}

pub struct SaveOptions<'a> {
    pub exclude: &'a (dyn Fn(InstanceId) -> bool + Sync),
    pub verbatim: bool,
    pub scope_of: &'a (dyn Fn(InstanceId) -> Option<Scope> + Sync),
}

impl Default for SaveOptions<'_> {
    fn default() -> Self {
        Self {
            exclude: &|_| false,
            verbatim: true,
            scope_of: &|_| None,
        }
    }
}

#[derive(Debug, Default)]
pub struct SavePlan {
    pub writes: Vec<(String, Vec<u8>)>,
    pub moves: Vec<(String, String)>,
    pub deletes: Vec<String>,
    pub blobs: Vec<(BlobKind, BlobHash, Arc<[u8]>)>,
    pub files: SceneFiles,
    pub assigned: Vec<(InstanceId, u64)>,
}

impl SavePlan {
    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
            && self.moves.is_empty()
            && self.deletes.is_empty()
            && self.blobs.is_empty()
    }
}

#[derive(Clone, Debug)]
enum Kind {
    Scene,
    Script(ScriptKind),
    Directory { script: Option<ScriptKind> },
    Service,
}

#[derive(Clone, Debug)]
struct Planned {
    id: InstanceId,
    uid: u64,
    name: String,
    path: String,
    scope: Scope,
    kind: Kind,
    scene_root: bool,
}

struct Planner<'a> {
    root: &'a Path,
    files: &'a SceneFiles,
    arena: &'a InstanceArena,
    options: &'a SaveOptions<'a>,
    planned: Vec<Planned>,
    by_id: HashMap<InstanceId, usize>,
    store: BlobStore,
    blobs: Vec<(BlobKind, BlobHash, Arc<[u8]>)>,
    queued: HashSet<(BlobKind, BlobHash)>,
    assigned: std::sync::Mutex<HashMap<InstanceId, u64>>,
    owner_dirs: std::sync::OnceLock<HashMap<String, String>>,
    referenced: HashSet<u64>,
    extras: Vec<InstanceId>,
}

pub fn plan_save(
    root: &Path,
    files: &SceneFiles,
    arena: &InstanceArena,
    changes: Changes<'_>,
    options: &SaveOptions<'_>,
) -> Result<SavePlan, LayoutError> {
    let data_model = arena
        .iter()
        .find(|node| node.parent.is_none() && node.class == ClassId::DataModel)
        .map(|node| node.id)
        .ok_or_else(|| LayoutError::Layout("the world has no DataModel".into()))?;
    let mut planner = Planner {
        root,
        files,
        arena,
        options,
        planned: Vec::new(),
        by_id: HashMap::new(),
        store: BlobStore::of_project(root),
        blobs: Vec::new(),
        queued: HashSet::new(),
        assigned: Default::default(),
        owner_dirs: Default::default(),
        referenced: HashSet::new(),
        extras: Vec::new(),
    };
    let registry = crate::reflection::ReflectionRegistry::standard();
    let mut world = None;
    for service in arena.children(data_model) {
        let Some(node) = arena.get(service) else {
            continue;
        };
        let is_service = registry
            .class(node.class.name())
            .is_some_and(|class| class.service);
        if !planner.saved(service) || !is_service {
            continue;
        }
        if GAME_ROOTS.contains(&node.name.as_str()) {
            planner.plan_service(service, &node.name)?;
        } else if node.class == ClassId::World {
            world = Some(service);
        }
    }
    if let (Some(world), false) = (world, files.key.is_empty()) {
        planner.plan_scene(world)?;
    }
    let mut targets: Vec<InstanceId> = Vec::new();
    let mut note = |id: InstanceId| targets.push(id);
    match &changes {
        Changes::All => {
            for node in arena.iter() {
                references_of(&node.component, &mut note);
            }
        }
        Changes::Some { changed, .. } => {
            for id in changed.iter() {
                if let Some(node) = arena.get(*id) {
                    references_of(&node.component, &mut note);
                }
            }
        }
    }
    planner.referenced = targets
        .into_iter()
        .filter_map(|id| planner.known_uid(id))
        .collect();
    let mut dirty: BTreeSet<usize> = BTreeSet::new();
    let previous = &files.stored;
    for (index, entry) in planner.planned.iter().enumerate() {
        let moved = previous
            .get(&entry.uid)
            .is_none_or(|old| old.path != entry.path);
        let scene = matches!(entry.kind, Kind::Scene);
        if matches!(changes, Changes::All)
            || files.pending.contains(&entry.path)
            || (moved && !scene)
        {
            dirty.insert(index);
        }
        if let Changes::Some { touched, .. } = &changes
            && touched.contains(&entry.uid)
        {
            dirty.insert(index);
        }
        if !previous.contains_key(&entry.uid) {
            dirty.insert(index);
        }
        if planner.referenced.contains(&entry.uid)
            && let Some(sidecar) = sidecar_of(entry)
            && !files.files.contains_key(&sidecar)
        {
            dirty.insert(index);
        }
    }
    let changed_ids: Option<&HashSet<InstanceId>> = match &changes {
        Changes::All => None,
        Changes::Some { changed, .. } => {
            for id in changed.iter() {
                if let Some(index) = planner.owner_entry(*id) {
                    dirty.insert(index);
                }
            }
            Some(changed)
        }
    };
    let planned_len = planner.planned.len();
    let mut plan = SavePlan::default();
    let mut next = SceneFiles {
        project_id: files.project_id.clone(),
        key: files.key.clone(),
        directory_scene: files.directory_scene,
        root_uid: files.root_uid,
        about: files.about.clone(),
        files: files.files.clone(),
        stored: HashMap::with_capacity(planned_len),
        directories: BTreeSet::new(),
        terrain: files.terrain.clone(),
        foliage: files.foliage.clone(),
        pending: BTreeSet::new(),
        warnings: files.warnings.clone(),
        templates: files.templates.clone(),
    };
    let mut desired: HashSet<String> = HashSet::new();
    let mut kept_data_dirs: HashSet<String> = HashSet::new();
    let mut written_data: HashSet<String> = HashSet::new();

    let planned = std::mem::take(&mut planner.planned);
    let mut written_scenes = planner.scene_texts_apart(&planned, &dirty, previous, changed_ids);
    for (index, entry) in planned.iter().enumerate() {
        next.stored.insert(
            entry.uid,
            Stored {
                path: entry.path.clone(),
                storage: match entry.kind {
                    Kind::Scene => Storage::Scene,
                    Kind::Script(_) => Storage::Script,
                    Kind::Directory { .. } => Storage::Directory,
                    Kind::Service => Storage::Service,
                },
                scope: entry.scope.clone(),
            },
        );
        if let Kind::Directory { script: None } = entry.kind
            && !entry.scene_root
            && planner
                .arena
                .get(entry.id)
                .is_some_and(|node| node.class != ClassId::Folder)
        {
            next.directories.insert(entry.uid);
        }
        let old = previous.get(&entry.uid);
        match &entry.kind {
            Kind::Scene => {
                desired.insert(entry.path.clone());
                let data_dir = data_dir_of(&entry.path);
                if !dirty.contains(&index) {
                    if let Some(old) = old
                        && old.path != entry.path
                    {
                        plan.moves.push((old.path.clone(), entry.path.clone()));
                        let old_dir = data_dir_of(&old.path);
                        for file in files.files_under(&old_dir) {
                            let to = format!("{data_dir}{}", &file[old_dir.len()..]);
                            plan.moves.push((file.clone(), to.clone()));
                            desired.insert(to);
                        }
                    } else {
                        kept_data_dirs.insert(data_dir);
                    }
                    continue;
                }
                let text = match written_scenes.remove(&index) {
                    Some(made) => planner.take_scene_text(made)?,
                    None => {
                        let verbatim = old
                            .filter(|_| planner.options.verbatim && changed_ids.is_some())
                            .and_then(|old| planner.old_objects(&old.path))
                            .unwrap_or_default();
                        planner.scene_text(entry, &verbatim, changed_ids)?
                    }
                };
                planner.write_if_changed(&mut plan, &entry.path, text.into_bytes());
                let (data, kept) = planner.data_files(entry, &data_dir, &mut next)?;
                for (path, bytes) in data {
                    written_data.insert(path.clone());
                    desired.insert(path.clone());
                    match bytes {
                        Some(bytes) => planner.write_if_changed(&mut plan, &path, bytes),
                        None => plan.deletes.push(path),
                    }
                }
                kept_data_dirs.extend(kept);
            }
            Kind::Script(kind) => {
                desired.insert(entry.path.clone());
                let meta = join(parent_of(&entry.path), &meta_of(file_name_of(&entry.path)));
                if dirty.contains(&index) {
                    let source = script_source(planner.arena, entry.id);
                    planner.write_if_changed(&mut plan, &entry.path, source.into_bytes());
                    if let Some(text) = planner.meta_text(entry, *kind, &entry.path)? {
                        desired.insert(meta.clone());
                        planner.write_if_changed(&mut plan, &meta, text.into_bytes());
                    }
                } else if files.files.contains_key(&meta) {
                    desired.insert(meta);
                }
            }
            Kind::Directory { script } => {
                let (init, text) = match script {
                    Some(kind) => {
                        let script_path = join(&entry.path, &init_script(*kind));
                        desired.insert(script_path.clone());
                        if dirty.contains(&index) {
                            let source = script_source(planner.arena, entry.id);
                            planner.write_if_changed(&mut plan, &script_path, source.into_bytes());
                        }
                        let meta = join(&entry.path, &meta_of(&init_script(*kind)));
                        let text = if dirty.contains(&index) {
                            planner.meta_text(entry, *kind, &entry.path)?
                        } else {
                            None
                        };
                        (meta, text)
                    }
                    None if entry.scene_root => {
                        let init = join(&entry.path, SCENE_FILE);
                        let text = if dirty.contains(&index) {
                            Some(planner.scene_file_text(entry)?)
                        } else {
                            None
                        };
                        (init, text)
                    }
                    None => {
                        let init = join(&entry.path, INIT_FILE);
                        let text = if dirty.contains(&index) {
                            planner.directory_init_text(entry)?
                        } else {
                            None
                        };
                        (init, text)
                    }
                };
                match text {
                    Some(text) => {
                        desired.insert(init.clone());
                        planner.write_if_changed(&mut plan, &init, text.into_bytes());
                    }
                    None if !dirty.contains(&index) && files.files.contains_key(&init) => {
                        desired.insert(init);
                    }
                    None => {}
                }
            }
            Kind::Service => {
                let init = join(&entry.path, INIT_FILE);
                if dirty.contains(&index) {
                    if let Some(text) = planner.service_init_text(entry)? {
                        desired.insert(init.clone());
                        planner.write_if_changed(&mut plan, &init, text.into_bytes());
                    }
                } else if files.files.contains_key(&init) {
                    desired.insert(init);
                }
            }
        }
    }
    let moved_from: HashSet<&String> = plan.moves.iter().map(|(from, _)| from).collect();
    for path in files.files.keys() {
        if desired.contains(path) || moved_from.contains(path) || written_data.contains(path) {
            continue;
        }
        if path
            .match_indices('/')
            .any(|(at, _)| kept_data_dirs.contains(&path[..at]))
        {
            continue;
        }
        if !plan.deletes.contains(path) {
            plan.deletes.push(path.clone());
        }
    }
    let written: HashSet<String> = plan.writes.iter().map(|(path, _)| path.clone()).collect();
    plan.moves.retain(|(_, to)| !written.contains(to));
    plan.deletes.retain(|path| !written.contains(path));

    for path in &plan.deletes {
        next.files.remove(path);
    }
    for (from, to) in &plan.moves {
        if let Some(stamp) = next.files.remove(from) {
            next.files.insert(to.clone(), stamp);
        }
    }
    for (path, bytes) in &plan.writes {
        next.files.insert(path.clone(), Stamp::of(bytes, None));
    }
    plan.assigned = std::mem::take(&mut *lock(&planner.assigned))
        .into_iter()
        .collect();
    plan.blobs = planner.blobs;
    plan.files = next;
    Ok(plan)
}

fn references_of(component: &InstanceComponent, note: &mut dyn FnMut(InstanceId)) {
    match component {
        InstanceComponent::Object(object) => {
            if let Some(id) = object.animator().and_then(|rig| rig.skeleton_root) {
                note(id);
            }
            if let Some(controller) = object.movement() {
                controller.root.into_iter().for_each(&mut *note);
            }
        }
        InstanceComponent::None
        | InstanceComponent::Script(_)
        | InstanceComponent::Terrain(_)
        | InstanceComponent::Foliage(_) => {}
        other => {
            let mut copy = other.clone();
            crate::instance::refs::remap_instance_refs(&mut copy, |id| {
                note(id);
                Some(id)
            });
        }
    }
}

fn sidecar_of(entry: &Planned) -> Option<String> {
    match entry.kind {
        Kind::Script(_) => Some(join(
            parent_of(&entry.path),
            &meta_of(file_name_of(&entry.path)),
        )),
        Kind::Directory { script: Some(kind) } => {
            Some(join(&entry.path, &meta_of(&init_script(kind))))
        }
        Kind::Directory { script: None } if entry.scene_root => Some(join(&entry.path, SCENE_FILE)),
        Kind::Directory { script: None } => Some(join(&entry.path, INIT_FILE)),
        Kind::Scene | Kind::Service => None,
    }
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn file_name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn data_dir_of(scene: &str) -> String {
    format!("{}.data", scene.strip_suffix(".json").unwrap_or(scene))
}

fn script_source(arena: &InstanceArena, id: InstanceId) -> String {
    match arena.get(id).map(|node| &node.component) {
        Some(InstanceComponent::Script(script)) => script.source.clone(),
        _ => String::new(),
    }
}

impl Planner<'_> {
    fn saved(&self, id: InstanceId) -> bool {
        self.arena.is_in_save_scope(id, SaveFilter::SaveAll)
            && !(self.options.exclude)(id)
            && self
                .arena
                .get(id)
                .is_some_and(|node| node.class != ClassId::StatsItem)
    }

    fn known_uid(&self, id: InstanceId) -> Option<u64> {
        self.arena
            .unique_id(id)
            .or_else(|| lock(&self.assigned).get(&id).copied())
    }

    fn uid_or_assign(&self, id: InstanceId, derive: Option<(&Scope, &str)>) -> u64 {
        if let Some(uid) = self.arena.unique_id(id) {
            return uid;
        }
        *lock(&self.assigned)
            .entry(id)
            .or_insert_with(|| match derive {
                Some((scope, path)) => derived_id(
                    &self.files.project_id,
                    scope.id_scope(),
                    &entry_rel_under(scope, path),
                ),
                None => crate::instance::fresh_unique_id(),
            })
    }

    fn add(&mut self, entry: Planned) {
        self.by_id.insert(entry.id, self.planned.len());
        self.planned.push(entry);
    }

    fn owner_entry(&self, id: InstanceId) -> Option<usize> {
        let mut cursor = Some(id);
        while let Some(at) = cursor {
            if let Some(index) = self.by_id.get(&at) {
                return Some(*index);
            }
            cursor = self.arena.get(at).and_then(|node| node.parent);
        }
        None
    }

    fn plan_service(&mut self, service: InstanceId, name: &str) -> Result<(), LayoutError> {
        let uid = match self.known_uid(service) {
            Some(uid) => uid,
            None => {
                let uid = derived_id(&self.files.project_id, "", name);
                lock(&self.assigned).insert(service, uid);
                uid
            }
        };
        self.add(Planned {
            id: service,
            uid,
            name: name.to_owned(),
            path: name.to_owned(),
            scope: Scope::Game,
            kind: Kind::Service,
            scene_root: false,
        });
        let children: Vec<InstanceId> = self.arena.children(service);
        self.plan_scoped(&children, name, &Scope::Game)
    }

    fn plan_scene(&mut self, world: InstanceId) -> Result<(), LayoutError> {
        let key = self.files.key.clone();
        let scope = Scope::Scene(key.clone());
        let children: Vec<InstanceId> = self
            .arena
            .children(world)
            .into_iter()
            .filter(|child| self.saved(*child))
            .collect();
        let root = std::iter::once(world)
            .chain(children.iter().copied())
            .find(|id| self.known_uid(*id).is_some() && self.known_uid(*id) == self.files.root_uid)
            .ok_or_else(|| {
                LayoutError::Layout(format!(
                    "scene '{key}' has lost its root: World holds no {}",
                    crate::scene::root_name(&key)
                ))
            })?;
        self.extras = children
            .into_iter()
            .filter(|child| *child != root && self.belongs_to_scene(*child, root == world))
            .collect();
        let uid = self.uid_or_assign(root, None);
        let name = if root == world {
            crate::scene::root_name(&key).to_owned()
        } else {
            self.arena
                .get(root)
                .map(|node| node.name.clone())
                .unwrap_or_default()
        };
        let index = self.planned.len();
        if self.files.directory_scene {
            let directory = scope.directory();
            self.add(Planned {
                id: root,
                uid,
                name,
                path: directory.clone(),
                scope: scope.clone(),
                kind: Kind::Directory { script: None },
                scene_root: true,
            });
            let mut inside: Vec<InstanceId> = if root == world {
                Vec::new()
            } else {
                self.arena
                    .children(root)
                    .into_iter()
                    .filter(|child| self.saved(*child))
                    .collect()
            };
            inside.extend(self.extras.iter().copied());
            self.plan_children(&inside, &directory, &scope)?;
        } else {
            self.add(Planned {
                id: root,
                uid,
                name,
                path: format!("{SCENES_DIRECTORY}/{key}.json"),
                scope,
                kind: Kind::Scene,
                scene_root: true,
            });
            for extra in self.extras.clone() {
                self.by_id.insert(extra, index);
            }
        }
        Ok(())
    }

    fn belongs_to_scene(&self, id: InstanceId, world_is_root: bool) -> bool {
        !crate::scene::flat::is_worlds_own(self.arena, id)
            || (world_is_root
                && self
                    .known_uid(id)
                    .is_some_and(|uid| self.files.stored.contains_key(&uid)))
    }

    fn plan_scoped(
        &mut self,
        children: &[InstanceId],
        under: &str,
        default: &Scope,
    ) -> Result<(), LayoutError> {
        let mut groups: BTreeMap<Scope, Vec<InstanceId>> = BTreeMap::new();
        for &child in children {
            if !self.saved(child) {
                continue;
            }
            let scope = (self.options.scope_of)(child).unwrap_or_else(|| {
                self.known_uid(child)
                    .and_then(|uid| self.files.stored(uid))
                    .map_or_else(|| default.clone(), |stored| stored.scope.clone())
            });
            groups.entry(scope).or_default().push(child);
        }
        for (scope, children) in groups {
            self.plan_children(&children, &join(&scope.directory(), under), &scope)?;
        }
        Ok(())
    }

    fn plan_children(
        &mut self,
        children: &[InstanceId],
        directory: &str,
        scope: &Scope,
    ) -> Result<(), LayoutError> {
        let mut named: Vec<(String, String, InstanceId)> = children
            .iter()
            .map(|&child| {
                let stem = escape_name(&self.arena.get(child).expect("a child").name);
                let lower = stem.to_lowercase();
                (stem, lower, child)
            })
            .collect();
        named.sort_by(|a, b| a.1.cmp(&b.1));
        let mut at = 0;
        while at < named.len() {
            let end = named[at..]
                .iter()
                .position(|entry| entry.1 != named[at].1)
                .map_or(named.len(), |offset| at + offset);
            if end - at > 1 {
                for (_, _, child) in &named[at..end] {
                    self.uid_or_assign(*child, None);
                }
                named[at..end].sort_by_cached_key(|(_, _, child)| match self.known_uid(*child) {
                    Some(uid) => encode_id(uid),
                    None => format!("~{child:020}"),
                });
            }
            at = end;
        }
        let mut at = 0;
        while at < named.len() {
            let end = named[at..]
                .iter()
                .position(|entry| entry.1 != named[at].1)
                .map_or(named.len(), |offset| at + offset);
            let ids: Vec<String> = named[at + 1..end]
                .iter()
                .map(|(_, _, child)| encode_id(self.uid_or_assign(*child, None)))
                .collect();
            let mut length = 5;
            while length < crate::serialize::json::ids::ID_LEN {
                let tags: HashSet<&str> = ids.iter().map(|id| &id[..length]).collect();
                if tags.len() == ids.len() {
                    break;
                }
                length += 1;
            }
            for index in at..end {
                let child = named[index].2;
                let unique_stem = match index - at {
                    0 => std::mem::take(&mut named[index].0),
                    nth => format!("{}~{}", named[index].0, &ids[nth - 1][..length]),
                };
                self.plan_one(child, &unique_stem, directory, scope)?;
            }
            at = end;
        }
        Ok(())
    }

    fn plan_one(
        &mut self,
        id: InstanceId,
        stem: &str,
        directory: &str,
        scope: &Scope,
    ) -> Result<(), LayoutError> {
        let node = self.arena.get(id).expect("a planned instance");
        let name = node.name.clone();
        let runs_on = match &node.component {
            InstanceComponent::Script(script) => Some(script.runs_on),
            _ => None,
        };
        let script = runs_on.and_then(|runs_on| super::names::kind_of(node.class, runs_on));
        let known = self.known_uid(id);
        let as_directory = node.scene.is_none()
            && (node.class == ClassId::Folder
                || known.is_some_and(|uid| self.files.directories.contains(&uid)));
        let children: Vec<InstanceId> = if script.is_some() || as_directory {
            node.children
                .iter()
                .copied()
                .filter(|child| self.saved(*child))
                .collect()
        } else {
            Vec::new()
        };
        match script {
            Some(kind) if children.is_empty() => {
                let path = join(directory, &format!("{stem}{}.astra", kind.suffix()));
                let uid = self.uid_or_assign(id, Some((scope, &path)));
                self.add(Planned {
                    id,
                    uid,
                    name,
                    path,
                    scope: scope.clone(),
                    kind: Kind::Script(kind),
                    scene_root: false,
                });
            }
            Some(kind) => {
                let path = join(directory, stem);
                let uid = self.uid_or_assign(id, Some((scope, &path)));
                self.add(Planned {
                    id,
                    uid,
                    name,
                    path: path.clone(),
                    scope: scope.clone(),
                    kind: Kind::Directory { script: Some(kind) },
                    scene_root: false,
                });
                self.plan_scoped(&children, &entry_rel_under(scope, &path), scope)?;
            }
            None if as_directory => {
                let path = join(directory, stem);
                let uid = self.uid_or_assign(id, Some((scope, &path)));
                self.add(Planned {
                    id,
                    uid,
                    name,
                    path: path.clone(),
                    scope: scope.clone(),
                    kind: Kind::Directory { script: None },
                    scene_root: false,
                });
                self.plan_scoped(&children, &entry_rel_under(scope, &path), scope)?;
            }
            None => {
                let uid = self.uid_or_assign(id, None);
                self.add(Planned {
                    id,
                    uid,
                    name,
                    path: join(directory, &format!("{stem}.json")),
                    scope: scope.clone(),
                    kind: Kind::Scene,
                    scene_root: false,
                });
            }
        }
        Ok(())
    }

    fn unique_or_mint(&self, id: InstanceId) -> Option<u64> {
        Some(self.uid_or_assign(id, None))
    }

    fn blob_hash(&mut self, kind: BlobKind, bytes: &Arc<[u8]>) -> BlobHash {
        let hash = crate::blobs::hash_shared(bytes);
        if !self.queued.contains(&(kind, hash)) && !self.store.contains(kind, hash) {
            self.queued.insert((kind, hash));
            self.blobs.push((kind, hash, Arc::clone(bytes)));
        }
        hash
    }

    fn old_objects(&self, path: &str) -> Option<HashMap<u64, Json>> {
        let stamp = self.files.files.get(path)?;
        let full = self.root.join(path);
        let meta = asterune_platform::fs::metadata(&full).ok()?;
        if meta.len() != stamp.len {
            return None;
        }
        let bytes = asterune_platform::fs::read(&full).ok()?;
        if crate::blobs::BlobHash::of(&bytes).0 != stamp.hash {
            return None;
        }
        let json = parse(std::str::from_utf8(&bytes).ok()?).ok()?;
        Some(objects_by_id(&json))
    }

    fn scene_texts_apart(
        &self,
        planned: &[Planned],
        dirty: &BTreeSet<usize>,
        previous: &HashMap<u64, Stored>,
        changed: Option<&HashSet<InstanceId>>,
    ) -> HashMap<usize, Result<SceneText, LayoutError>> {
        use rayon::prelude::*;
        let apart: Vec<usize> = dirty
            .iter()
            .copied()
            .filter(|index| {
                matches!(planned[*index].kind, Kind::Scene) && !planned[*index].scene_root
            })
            .collect();
        if apart.len() < 2 {
            return HashMap::new();
        }
        apart
            .into_par_iter()
            .map(|index| {
                let entry = &planned[index];
                let verbatim = previous
                    .get(&entry.uid)
                    .filter(|_| self.options.verbatim && changed.is_some())
                    .and_then(|old| self.old_objects(&old.path))
                    .unwrap_or_default();
                let mut blobs = Vec::new();
                let mut sink = |kind: BlobKind, bytes: &Arc<[u8]>| {
                    let hash = crate::blobs::hash_shared(bytes);
                    blobs.push((kind, hash, Arc::clone(bytes)));
                    hash
                };
                let json = self.scene_json(entry, &verbatim, changed, &mut sink);
                (
                    index,
                    json.map(|json| SceneText {
                        text: print(&json),
                        blobs,
                    }),
                )
            })
            .collect()
    }

    fn take_scene_text(
        &mut self,
        made: Result<SceneText, LayoutError>,
    ) -> Result<String, LayoutError> {
        let made = made?;
        for (kind, hash, bytes) in made.blobs {
            if self.queued.insert((kind, hash)) && !self.store.contains(kind, hash) {
                self.blobs.push((kind, hash, bytes));
            }
        }
        Ok(made.text)
    }

    fn scene_json(
        &self,
        entry: &Planned,
        verbatim: &HashMap<u64, Json>,
        changed: Option<&HashSet<InstanceId>>,
        sink: &mut dyn FnMut(BlobKind, &Arc<[u8]>) -> BlobHash,
    ) -> Result<Json, LayoutError> {
        let implicit = unescape_stem(
            file_name_of(&entry.path)
                .strip_suffix(".json")
                .unwrap_or_default(),
        );
        let arena = self.arena;
        let unique_of = |id: InstanceId| self.unique_or_mint(id);
        let keep = |id: InstanceId| self.saved(id);
        let mut object_for = |id: InstanceId, made: &Json| {
            if let Some(changed) = changed
                && !changed.contains(&id)
                && let Some(uid) = arena.unique_id(id)
                && let Some(old) = verbatim.get(&uid)
            {
                return old.clone();
            }
            made.clone()
        };
        let templates = |key: &str| self.files.templates.get(key).cloned();
        let options = WriteSubtree {
            implicit_name: Some(&implicit),
            baseline: None,
            alone: false,
            keep: Some(&keep),
            templates: Some(&templates),
        };
        subtree_json(arena, entry.id, &options, &unique_of, &mut object_for, sink)
            .map_err(|error| LayoutError::Scene(self.root.join(&entry.path), error))
    }

    fn scene_text(
        &mut self,
        entry: &Planned,
        verbatim: &HashMap<u64, Json>,
        changed: Option<&HashSet<InstanceId>>,
    ) -> Result<String, LayoutError> {
        let implicit = unescape_stem(
            file_name_of(&entry.path)
                .strip_suffix(".json")
                .unwrap_or_default(),
        );
        let arena = self.arena;
        let mut blobs = std::mem::take(&mut self.blobs);
        let mut queued = std::mem::take(&mut self.queued);
        let store = self.store.clone();
        let this = &*self;
        let unique_of = |id: InstanceId| this.unique_or_mint(id);
        let keep = |id: InstanceId| this.saved(id);
        let mut object_for = |id: InstanceId, made: &Json| {
            if let Some(changed) = changed
                && !changed.contains(&id)
                && let Some(uid) = arena.unique_id(id)
                && let Some(old) = verbatim.get(&uid)
            {
                return old.clone();
            }
            made.clone()
        };
        let mut sink = |kind: BlobKind, bytes: &Arc<[u8]>| {
            let hash = crate::blobs::hash_shared(bytes);
            if queued.insert((kind, hash)) && !store.contains(kind, hash) {
                blobs.push((kind, hash, Arc::clone(bytes)));
            }
            hash
        };
        let templates = |key: &str| this.files.templates.get(key).cloned();
        let options = WriteSubtree {
            implicit_name: Some(&implicit),
            baseline: None,
            alone: false,
            keep: Some(&keep),
            templates: Some(&templates),
        };
        let world_is_root = entry.scene_root && this.is_world(entry.id);
        let json = if world_is_root {
            Ok(Json::Null)
        } else {
            subtree_json(
                arena,
                entry.id,
                &options,
                &unique_of,
                &mut object_for,
                &mut sink,
            )
        };
        let extras: Result<Vec<Json>, _> = if entry.scene_root {
            this.extras
                .iter()
                .map(|extra| {
                    subtree_json(
                        arena,
                        *extra,
                        &WriteSubtree {
                            implicit_name: None,
                            ..options
                        },
                        &unique_of,
                        &mut object_for,
                        &mut sink,
                    )
                })
                .collect()
        } else {
            Ok(Vec::new())
        };
        self.blobs = blobs;
        self.queued = queued;
        let at = |error| LayoutError::Scene(self.root.join(&entry.path), error);
        let mut json = json.map_err(at)?;
        let extras =
            extras.map_err(|error| LayoutError::Scene(self.root.join(&entry.path), error))?;
        if world_is_root {
            json = self.world_root_object(entry, &implicit)?;
        }
        if entry.scene_root {
            let members = self.scene_members()?;
            add_scene_members(&mut json, members, extras);
        }
        Ok(print(&json))
    }

    fn scene_file_text(&mut self, entry: &Planned) -> Result<String, LayoutError> {
        let implicit = unescape_stem(crate::scene::root_name(&self.files.key));
        let mut object = if self.is_world(entry.id) {
            self.world_root_object(entry, &implicit)?
        } else {
            self.object_of(entry, &implicit, None, &[])?
        };
        let derived = derived_id(&self.files.project_id, &self.files.key, "");
        if let Json::Object(members) = &mut object {
            members.retain(|member| {
                member.key != "id"
                    || member
                        .value
                        .as_str()
                        .and_then(crate::serialize::json::decode_id)
                        != Some(derived)
            });
        }
        let members = self.scene_members()?;
        add_scene_members(&mut object, members, Vec::new());
        Ok(print(&object))
    }

    fn scene_members(&mut self) -> Result<Vec<(&'static str, Json)>, LayoutError> {
        let mut members = Vec::new();
        if self.files.about != crate::scene::SceneAbout::default() {
            let value = serde_json::to_value(&self.files.about).expect("about is plain JSON");
            members.push(("about", Json::from_serde(&value)));
        }
        Ok(members)
    }

    fn is_world(&self, id: InstanceId) -> bool {
        self.arena
            .get(id)
            .is_some_and(|node| node.class == ClassId::World)
    }

    fn world_root_object(&mut self, entry: &Planned, implicit: &str) -> Result<Json, LayoutError> {
        let (scratch, folder) = crate::scene::flat::root_node(self.arena, entry.id, &entry.name);
        let unique_of = |_: InstanceId| Some(entry.uid);
        let record = unique_prop_record(&scratch, folder, &unique_of)
            .ok_or_else(|| LayoutError::Layout("the scene's root has no record".into()))?;
        let mut sink = |kind: BlobKind, bytes: &Arc<[u8]>| self.blob_hash(kind, bytes);
        instance_object(&record, Some(implicit), None, &mut sink)
            .map_err(|error| LayoutError::Scene(self.root.join(&entry.path), error))
    }

    fn object_of(
        &mut self,
        entry: &Planned,
        implicit: &str,
        baseline: Option<&PropMap>,
        drop: &[&str],
    ) -> Result<Json, LayoutError> {
        let arena = self.arena;
        let this = &*self;
        let unique_of = |id: InstanceId| this.unique_or_mint(id);
        let mut record = unique_prop_record(arena, entry.id, &unique_of).ok_or_else(|| {
            LayoutError::Layout(format!(
                "{} has no unique id",
                arena.full_name(entry.id).unwrap_or_default()
            ))
        })?;
        record.props.retain(|key, _| !drop.contains(key));
        let mut sink = |kind: BlobKind, bytes: &Arc<[u8]>| self.blob_hash(kind, bytes);
        instance_object(&record, Some(implicit), baseline, &mut sink)
            .map_err(|error| LayoutError::Scene(self.root.join(&entry.path), error))
    }

    fn needed(object: &Json, derived: u64) -> bool {
        let id = object
            .get("id")
            .and_then(Json::as_str)
            .and_then(crate::serialize::json::decode_id);
        id != Some(derived)
            || object
                .members()
                .iter()
                .any(|member| member.key != "class" && member.key != "id")
    }

    fn strip_class(object: Json) -> Json {
        match object {
            Json::Object(members) => {
                Json::Object(members.into_iter().filter(|m| m.key != "class").collect())
            }
            other => other,
        }
    }

    fn meta_text(
        &mut self,
        entry: &Planned,
        kind: ScriptKind,
        identity_path: &str,
    ) -> Result<Option<String>, LayoutError> {
        let schema = crate::serialize::json::schema::schema(super::names::class_of(kind))
            .expect("script classes have schemas");
        let mut baseline = schema.defaults.clone();
        baseline.insert(
            "Source",
            PropVal::String(script_source(self.arena, entry.id)),
        );
        if let ScriptKind::Script(runs_on) = kind {
            baseline.insert("RunsOn", PropVal::Token(u32::from(runs_on)));
        }
        let object = self.object_of(
            entry,
            &entry.name.clone(),
            Some(&baseline),
            &["CookedSchema"],
        )?;
        let derived = derived_id(
            &self.files.project_id,
            entry.scope.id_scope(),
            &entry_rel_under(&entry.scope, identity_path),
        );
        Ok(
            (Self::needed(&object, derived) || self.keeps_sidecar(entry))
                .then(|| print(&Self::strip_class(object))),
        )
    }

    fn keeps_sidecar(&self, entry: &Planned) -> bool {
        self.referenced.contains(&entry.uid)
            || sidecar_of(entry).is_some_and(|sidecar| self.files.files.contains_key(&sidecar))
    }

    fn directory_init_text(&mut self, entry: &Planned) -> Result<Option<String>, LayoutError> {
        let object = self.object_of(entry, &entry.name.clone(), None, &[])?;
        let is_folder = self
            .arena
            .get(entry.id)
            .is_some_and(|node| node.class == ClassId::Folder);
        let empty = !self
            .arena
            .child_ids(entry.id)
            .iter()
            .any(|child| self.saved(*child));
        let derived = derived_id(
            &self.files.project_id,
            entry.scope.id_scope(),
            &entry_rel_under(&entry.scope, &entry.path),
        );
        Ok(
            (!is_folder || empty || Self::needed(&object, derived) || self.keeps_sidecar(entry))
                .then(|| print(&object)),
        )
    }

    fn service_init_text(&mut self, entry: &Planned) -> Result<Option<String>, LayoutError> {
        let class = self
            .arena
            .get(entry.id)
            .map(|node| node.class)
            .expect("a service");
        let baseline = service_baseline(class);
        let object = self.object_of(entry, &entry.name.clone(), baseline.as_ref(), &[])?;
        let derived = derived_id(&self.files.project_id, "", &entry.name);
        Ok(Self::needed(&object, derived).then(|| print(&object)))
    }

    fn write_if_changed(&self, plan: &mut SavePlan, path: &str, bytes: Vec<u8>) {
        if let Some(stamp) = self.files.files.get(path)
            && stamp.len == bytes.len() as u64
            && stamp.hash == crate::blobs::BlobHash::of(&bytes).0
            && asterune_platform::fs::is_file(self.root.join(path))
        {
            return;
        }
        plan.writes.push((path.to_owned(), bytes));
    }

    fn old_owner_dirs(&self) -> &HashMap<String, String> {
        self.owner_dirs.get_or_init(|| {
            let mut dirs = HashMap::new();
            for path in self.files.files.keys() {
                let Some(at) = path.find(".data/") else {
                    continue;
                };
                let start = at + ".data/".len();
                let Some(length) = path[start..].find('/') else {
                    continue;
                };
                let id = &path[start..start + length];
                if !dirs.contains_key(id) {
                    dirs.insert(id.to_owned(), path[..start + length].to_owned());
                }
            }
            dirs
        })
    }

    #[allow(clippy::type_complexity)]
    fn data_files(
        &mut self,
        entry: &Planned,
        data_dir: &str,
        next: &mut SceneFiles,
    ) -> Result<(Vec<(String, Option<Vec<u8>>)>, Vec<String>), LayoutError> {
        let mut out = Vec::new();
        let mut kept = Vec::new();
        let mut stack = vec![entry.id];
        while let Some(id) = stack.pop() {
            let Some(node) = self.arena.get(id) else {
                continue;
            };
            if !self.saved(id) {
                continue;
            }
            stack.extend(node.children.iter().copied());
            if !matches!(
                node.component,
                InstanceComponent::Terrain(_) | InstanceComponent::Foliage(_)
            ) {
                continue;
            }
            let uid = self.uid_or_assign(id, None);
            let id_text = encode_id(uid);
            let owner_dir = join(data_dir, &id_text);
            let everything =
                self.old_owner_dirs().get(&id_text).map(String::as_str) != Some(owner_dir.as_str());
            if !everything {
                kept.push(owner_dir.clone());
            }
            match &node.component {
                InstanceComponent::Terrain(terrain) => {
                    let saved = self
                        .files
                        .terrain
                        .get(&uid)
                        .map(|field| &**field)
                        .filter(|_| !everything);
                    let regions = data::regions(&terrain.field);
                    let wanted: BTreeSet<data::RegionKey> = match saved {
                        Some(saved) => data::changed_regions(&terrain.field, saved),
                        None => regions.keys().copied().collect(),
                    };
                    for region in wanted {
                        let path = join(&owner_dir, &data::region_file(region));
                        let tiles = regions.get(&region).cloned().unwrap_or_default();
                        out.push((path, data::encode_region(&terrain.field, &tiles)));
                    }
                    next.terrain
                        .insert(uid, std::sync::Arc::new(terrain.field.clone()));
                }
                InstanceComponent::Foliage(foliage) => {
                    let saved = self.files.foliage.get(&uid).filter(|_| !everything);
                    if saved.is_some_and(|saved| Arc::ptr_eq(saved, &foliage.cells)) {
                        continue;
                    }
                    for (cell, blob) in foliage.cells.iter() {
                        let unchanged = saved
                            .and_then(|saved| saved.get(cell))
                            .is_some_and(|old| old.0 == blob.0);
                        if !unchanged {
                            out.push((
                                join(&owner_dir, &data::cell_file(cell.x, cell.z)),
                                Some(data::encode_cell(&blob.0)),
                            ));
                        }
                    }
                    if let Some(saved) = saved {
                        for cell in saved.keys() {
                            if !foliage.cells.contains_key(cell) {
                                out.push((
                                    join(&owner_dir, &data::cell_file(cell.x, cell.z)),
                                    None,
                                ));
                            }
                        }
                    }
                    next.foliage.insert(uid, Arc::clone(&foliage.cells));
                }
                _ => {}
            }
        }
        out.retain(|(path, bytes)| bytes.is_some() || self.files.files.contains_key(path));
        Ok((out, kept))
    }
}

fn add_scene_members(object: &mut Json, members: Vec<(&'static str, Json)>, extra: Vec<Json>) {
    let Json::Object(fields) = object else {
        return;
    };
    let mut children = match fields.iter().position(|member| member.key == "children") {
        Some(at) => match fields.remove(at).value {
            Json::Array(children) => children,
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    for (key, value) in members {
        fields.push(crate::serialize::json::syntax::Member {
            key: key.to_owned(),
            value,
            line: 0,
        });
    }
    if !extra.is_empty() {
        children.extend(extra);
        children
            .sort_by_cached_key(|child| crate::serialize::json::scene::sibling_key(child, None));
    }
    if !children.is_empty() {
        fields.push(crate::serialize::json::syntax::Member {
            key: "children".into(),
            value: Json::Array(children),
            line: 0,
        });
    }
}

pub(crate) fn service_baseline(class: ClassId) -> Option<PropMap> {
    static BASELINES: std::sync::LazyLock<HashMap<ClassId, PropMap>> =
        std::sync::LazyLock::new(|| {
            let world = crate::project::tree_world_for(crate::datamodel::RuntimeContext::Studio);
            let registry = crate::reflection::ReflectionRegistry::standard();
            world
                .instances()
                .iter()
                .filter(|node| node.parent == Some(world.data_model.root))
                .map(|node| {
                    let record = crate::place::record_for(node);
                    let mut props =
                        crate::serialize::props::to_prop_record(&record, registry).props;
                    for name in crate::serialize::json::schema::SPECIAL_PROPS {
                        props.remove(name);
                    }
                    (node.class, props)
                })
                .collect()
        });
    BASELINES.get(&class).cloned()
}

pub enum FileEvent<'a> {
    Replacing(&'a str),
    Written(&'a str),
    Removed(&'a str),
}

fn write_side_by_side(
    root: &Path,
    writes: &[(String, Vec<u8>)],
    events: &mut dyn FnMut(FileEvent<'_>),
) -> Option<LayoutError> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let write = |index: usize| {
        let (path, bytes) = writes.get(index)?;
        let target = root.join(path);
        Some(asterune_fs::atomic::write(&target, bytes).map_err(io(&target)))
    };
    let mut failed = None;
    let mut landed = |index: usize, result: Result<(), LayoutError>| match result {
        Ok(()) => events(FileEvent::Written(&writes[index].0)),
        Err(error) => {
            failed.get_or_insert(error);
        }
    };
    let helpers = asterune_platform::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 8)
        .min(writes.len())
        .saturating_sub(1);
    asterune_platform::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::channel();
        for _ in 0..helpers {
            let (send, next, write) = (send.clone(), &next, &write);
            let _ = asterune_platform::thread::Builder::new().spawn_scoped(scope, move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(result) = write(index) else { break };
                    if send.send((index, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        loop {
            while let Ok((index, result)) = receive.try_recv() {
                landed(index, result);
            }
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(result) = write(index) else { break };
            landed(index, result);
        }
        for (index, result) in receive {
            landed(index, result);
        }
    });
    failed
}

pub fn apply_plan(
    root: &Path,
    plan: SavePlan,
    events: &mut dyn FnMut(FileEvent<'_>),
) -> Result<SceneFiles, LayoutError> {
    let SavePlan {
        writes,
        moves,
        deletes,
        blobs,
        mut files,
        assigned: _,
    } = plan;
    let store = BlobStore::of_project(root);
    for (kind, hash, bytes) in &blobs {
        store
            .write_hashed(*kind, *hash, bytes)
            .map_err(LayoutError::Blob)?;
    }
    let mut staged = Vec::with_capacity(moves.len());
    for (index, (from, to)) in moves.iter().enumerate() {
        let source = root.join(from);
        if !asterune_platform::fs::is_file(&source) {
            continue;
        }
        events(FileEvent::Replacing(from));
        let temporary = root.join(format!("{from}.moving{index}"));
        asterune_platform::fs::rename(&source, &temporary).map_err(io(&source))?;
        staged.push((temporary, to.clone(), from.clone()));
    }
    for (temporary, to, _) in &staged {
        let target = root.join(to);
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        asterune_platform::fs::rename(temporary, &target).map_err(io(&target))?;
        events(FileEvent::Written(to));
    }
    for (path, _) in &writes {
        let target = root.join(path);
        if asterune_platform::fs::is_file(&target) {
            events(FileEvent::Replacing(path));
        }
        if let Some(parent) = target.parent() {
            asterune_platform::fs::create_dir_all(parent).map_err(io(parent))?;
        }
    }
    if let Some(error) = write_side_by_side(root, &writes, events) {
        return Err(error);
    }
    let mut emptied = BTreeSet::new();
    for path in &deletes {
        let target = root.join(path);
        if asterune_platform::fs::is_file(&target) {
            events(FileEvent::Replacing(path));
            asterune_platform::fs::remove_file(&target).map_err(io(&target))?;
            events(FileEvent::Removed(path));
        }
        if let Some(parent) = target.parent() {
            emptied.insert(parent.to_path_buf());
        }
    }
    for (_, _, from) in &staged {
        if let Some(parent) = root.join(from).parent() {
            emptied.insert(parent.to_path_buf());
        }
    }
    for directory in emptied.into_iter().rev() {
        let mut cursor = Some(directory);
        while let Some(dir) = cursor {
            if dir == root || !dir.starts_with(root) {
                break;
            }
            let rel = dir.strip_prefix(root).unwrap_or(&dir);
            if rel.components().count() <= 1 {
                break;
            }
            if asterune_platform::fs::remove_dir(&dir).is_err() {
                break;
            }
            cursor = dir.parent().map(Path::to_path_buf);
        }
    }
    for path in writes
        .iter()
        .map(|(path, _)| path)
        .chain(staged.iter().map(|(_, to, _)| to))
    {
        if let Some(stamp) = files.files.get_mut(path)
            && let Ok(meta) = asterune_platform::fs::metadata(root.join(path))
        {
            stamp.modified_ns = super::modified_ns(&meta);
            stamp.len = meta.len();
        }
    }
    Ok(files)
}

pub fn write_scene(
    root: &Path,
    files: &SceneFiles,
    arena: &mut InstanceArena,
    verbatim: bool,
) -> Result<SceneFiles, LayoutError> {
    let plan = plan_save(
        root,
        files,
        arena,
        Changes::All,
        &SaveOptions {
            verbatim,
            ..SaveOptions::default()
        },
    )?;
    give_assigned_ids(arena, &plan.assigned);
    apply_plan(root, plan, &mut |_| {})
}

pub fn give_assigned_ids(arena: &mut InstanceArena, assigned: &[(InstanceId, u64)]) {
    for (id, uid) in assigned {
        let _ = arena.set_unique_id(*id, Some(*uid));
    }
}

pub fn ensure_scene_ids(arena: &mut InstanceArena) -> usize {
    let all: Vec<InstanceId> = arena.iter().map(|node| node.id).collect();
    ensure_scene_ids_of(arena, all)
}

pub fn ensure_new_scene_ids(arena: &mut InstanceArena, first: InstanceId) -> usize {
    let made: Vec<InstanceId> = (first..arena.next_id()).collect();
    ensure_scene_ids_of(arena, made)
}

fn ensure_scene_ids_of(arena: &mut InstanceArena, ids: Vec<InstanceId>) -> usize {
    let registry = crate::reflection::ReflectionRegistry::standard();
    let wanted: Vec<InstanceId> = ids
        .into_iter()
        .filter_map(|id| arena.get(id))
        .filter(|node| node.unique_id.is_none() && node.parent.is_some())
        .filter(|node| {
            !matches!(
                node.class,
                ClassId::Script
                    | ClassId::ModuleScript
                    | ClassId::ComponentDefinition
                    | ClassId::System
                    | ClassId::Folder
            ) && !registry
                .class(node.class.name())
                .is_some_and(|class| class.service)
        })
        .map(|node| node.id)
        .collect();
    for id in &wanted {
        arena.ensure_unique_id(*id);
    }
    wanted.len()
}

struct SceneText {
    text: String,
    blobs: Vec<(BlobKind, BlobHash, Arc<[u8]>)>,
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
