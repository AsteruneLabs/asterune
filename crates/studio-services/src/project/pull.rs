use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::mpsc::{Receiver, TryRecvError};

use anyhow::{Result, anyhow, bail};
use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};
use asterune_game_core::layout::{self, SceneFiles, Storage};
use asterune_game_core::serialize::json::alike_across;

use super::{Backing, StudioProject};
use crate::i18n::tr;

#[derive(Debug, Default)]
pub struct Pulled {
    pub applied: Vec<String>,
    pub conflicts: Vec<String>,
    pub replaced_buffers: Vec<InstanceId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Mine,
    Theirs,
}

struct Touched {
    old: Option<u64>,
    new: Option<u64>,
    storage: Storage,
    files: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Take {
        uid: u64,
        there: InstanceId,
        parent: u64,
    },
    Remove {
        uid: u64,
    },
}

impl Step {
    fn uid(self) -> u64 {
        match self {
            Self::Take { uid, .. } | Self::Remove { uid } => uid,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Same,
    Theirs,
    Mine,
    Conflict,
}

struct Incoming {
    arena: InstanceArena,
    files: SceneFiles,
    parents: HashMap<u64, u64>,
    only: Option<Vec<String>>,
}

impl Incoming {
    fn read(
        root: &std::path::Path,
        key: &str,
        files: &SceneFiles,
        changed: &[String],
    ) -> Result<Self> {
        let failed = |error: layout::LayoutError| {
            anyhow!(
                "{}",
                tr!(
                    "project.errors.failed_reload_value_error",
                    value = root.display().to_string(),
                    error = error.to_string()
                )
            )
        };
        if !changed.is_empty()
            && let Some(read) = layout::read_changed_scenes(root, files, changed).map_err(failed)?
        {
            return Ok(Self {
                arena: read.arena,
                files: read.files,
                parents: read.roots.into_iter().collect(),
                only: Some(changed.to_vec()),
            });
        }
        let (world, files, _) =
            layout::read_scene_world_with(root, key, &layout::ReadOptions::default())
                .map_err(failed)?;
        Ok(Self {
            arena: world.data_model.instances,
            files,
            parents: HashMap::new(),
            only: None,
        })
    }
}

pub struct PendingPull {
    document: u64,
    saved: Option<std::sync::Weak<InstanceArena>>,
    reading: Receiver<Result<Incoming>>,
    read: OnceCell<Option<Result<Incoming>>>,
}

impl PendingPull {
    pub fn finished(&self) -> bool {
        if self.read.get().is_none() {
            let read = match self.reading.try_recv() {
                Ok(read) => Some(read),
                Err(TryRecvError::Disconnected) => None,
                Err(TryRecvError::Empty) => return false,
            };
            let _ = self.read.set(read);
        }
        true
    }
}

impl StudioProject {
    pub fn pull_changes(&mut self, choices: &BTreeMap<String, Choice>) -> Result<Pulled> {
        self.pull_changed(&[], choices, &HashSet::new())
    }

    pub fn pull_changed(
        &mut self,
        changed: &[String],
        choices: &BTreeMap<String, Choice>,
        unsaved_scripts: &HashSet<InstanceId>,
    ) -> Result<Pulled> {
        let backing = self.pull_source()?;
        let read = Incoming::read(&self.root, &backing.location.key, &backing.files, changed)?;
        self.merge_pull(read, choices, unsaved_scripts)
    }

    fn pull_source(&self) -> Result<&super::backing::SceneBacking> {
        if self.is_pending() {
            bail!("{}", tr!("common.labels.place_loading_progress"));
        }
        let Backing::Place(backing) = &self.backing else {
            bail!(
                "{}",
                tr!("project.messages.reloading_disk_requires_source_backed_project")
            );
        };
        Ok(backing)
    }

    pub fn begin_pull(&self, changed: Vec<String>) -> Result<PendingPull> {
        let backing = self.pull_source()?;
        let root = self.root.clone();
        let key = backing.location.key.clone();
        let files = backing.files.clone();
        let (send, reading) = std::sync::mpsc::channel();
        asterune_platform::thread::start("studio-read-changes", move || {
            let _ = send.send(Incoming::read(&root, &key, &files, &changed));
        })?;
        Ok(PendingPull {
            document: self.document.load_token(),
            saved: backing.saved.as_ref().map(std::sync::Arc::downgrade),
            reading,
            read: OnceCell::new(),
        })
    }

    pub fn finish_pull(
        &mut self,
        pending: PendingPull,
        unsaved_scripts: &HashSet<InstanceId>,
    ) -> Result<Option<Pulled>> {
        let backing = self.pull_source()?;
        let same = match (&backing.saved, &pending.saved) {
            (Some(now), Some(before)) => std::sync::Arc::as_ptr(now) == before.as_ptr(),
            (None, None) => true,
            _ => false,
        };
        if pending.document != self.document.load_token() || !same {
            return Ok(None);
        }
        let read = pending
            .read
            .into_inner()
            .unwrap_or_else(|| pending.reading.recv().ok())
            .ok_or_else(|| anyhow!("Disk read worker panicked"))??;
        self.merge_pull(read, &BTreeMap::new(), unsaved_scripts)
            .map(Some)
    }

    fn merge_pull(
        &mut self,
        read: Incoming,
        choices: &BTreeMap<String, Choice>,
        unsaved_scripts: &HashSet<InstanceId>,
    ) -> Result<Pulled> {
        let Incoming {
            arena: incoming,
            files,
            parents,
            only,
        } = read;
        let Backing::Place(backing) = &mut self.backing else {
            unreachable!("checked above")
        };
        let Some(saved) = backing.saved.clone() else {
            if self.document.is_dirty() || !unsaved_scripts.is_empty() {
                return Ok(Pulled {
                    conflicts: files.files.keys().cloned().collect(),
                    ..Pulled::default()
                });
            }
            self.reload_from_disk()?;
            return Ok(Pulled::default());
        };
        let mut touched = touched(&backing.files, &files, only.as_deref());
        let sources = changed_sources(&backing.files, &files);
        if !sources.is_empty() {
            touch_copies(&mut touched, &sources, &saved, &incoming);
        }
        if touched.is_empty() {
            backing.files = files;
            return Ok(Pulled::default());
        }
        touched.sort_by_key(|entry| depth(&files, &backing.files, entry));

        let arena = self.document.arena();
        let edited = edited_here(arena, &saved);
        let buffers: HashSet<u64> = unsaved_scripts
            .iter()
            .filter_map(|id| arena.unique_id(*id))
            .filter(|uid| !edited.contains(uid))
            .collect();
        let mine: HashSet<u64> = edited.union(&buffers).copied().collect();
        let world = Sides {
            here: arena,
            base: &saved,
            incoming: &incoming,
            parents: &parents,
        };
        let mut steps: Vec<(usize, Step)> = Vec::new();
        let mut taken: HashSet<u64> = HashSet::new();
        let mut before: Vec<(usize, u64)> = Vec::new();
        for (index, entry) in touched.iter().enumerate() {
            let whole = matches!(entry.storage, Storage::Scene | Storage::Script);
            if let Some(there) = world.there_root(entry) {
                let parent = world.incoming_parent(there, entry);
                let Some(parent) = parent else { continue };
                let subtree = if whole {
                    std::iter::once(there)
                        .chain(incoming.descendants(there))
                        .collect()
                } else {
                    vec![there]
                };
                for at in subtree {
                    let Some(uid) = world.incoming_uid(at, entry) else {
                        continue;
                    };
                    let parent = if at == there {
                        parent
                    } else {
                        match incoming
                            .get(at)
                            .and_then(|node| node.parent)
                            .and_then(|parent| incoming.unique_id(parent))
                        {
                            Some(parent) => parent,
                            None => continue,
                        }
                    };
                    if !taken.insert(uid) {
                        continue;
                    }
                    steps.push((
                        index,
                        Step::Take {
                            uid,
                            there: at,
                            parent,
                        },
                    ));
                }
            }
            if let Some(base) = world.base_root(entry) {
                let subtree: Vec<InstanceId> = if whole {
                    std::iter::once(base)
                        .chain(saved.descendants(base))
                        .collect()
                } else {
                    vec![base]
                };
                for at in subtree {
                    if let Some(uid) = saved.unique_id(at) {
                        before.push((index, uid));
                    }
                }
            }
        }
        for (index, uid) in before {
            if !taken.contains(&uid) && !world.is_service_uid(uid) {
                steps.push((index, Step::Remove { uid }));
            }
        }

        let verdicts: Vec<Verdict> = steps
            .iter()
            .map(|(_, step)| world.verdict(*step, mine.contains(&step.uid())))
            .collect();
        let mut pulled = Pulled::default();
        let mut keep: HashSet<u64> = HashSet::new();
        let mut kept_files: BTreeSet<String> = BTreeSet::new();
        for ((index, step), verdict) in steps.iter().zip(&verdicts) {
            let entry = &touched[*index];
            match verdict {
                Verdict::Mine => {
                    keep.insert(step.uid());
                }
                Verdict::Conflict => {
                    let all = |choice: Choice| {
                        entry
                            .files
                            .iter()
                            .all(|file| choices.get(file) == Some(&choice))
                    };
                    let buffer = buffers.contains(&step.uid());
                    if all(Choice::Theirs) {
                        if buffer && let Some(id) = arena.find_by_unique_id(step.uid()) {
                            pulled.replaced_buffers.push(id);
                        }
                    } else if all(Choice::Mine) {
                        if !buffer {
                            keep.insert(step.uid());
                            kept_files.extend(entry.files.iter().cloned());
                        }
                    } else {
                        pulled.conflicts.extend(entry.files.iter().cloned());
                    }
                }
                Verdict::Same | Verdict::Theirs => {}
            }
        }
        pulled.conflicts.sort();
        pulled.conflicts.dedup();
        if !pulled.conflicts.is_empty() {
            pulled.replaced_buffers.clear();
            return Ok(pulled);
        }
        let mut held = keep.clone();
        for uid in &keep {
            let mut cursor = arena
                .find_by_unique_id(*uid)
                .and_then(|id| arena.get(id))
                .and_then(|node| node.parent);
            while let Some(at) = cursor {
                if let Some(uid) = arena.unique_id(at)
                    && !held.insert(uid)
                {
                    break;
                }
                cursor = arena.get(at).and_then(|node| node.parent);
            }
        }
        let here_steps: Vec<Step> = steps
            .iter()
            .zip(&verdicts)
            .filter(|((_, step), verdict)| {
                **verdict != Verdict::Same
                    && !keep.contains(&step.uid())
                    && !(matches!(step, Step::Remove { .. }) && held.contains(&step.uid()))
            })
            .map(|((_, step), _)| *step)
            .collect();
        for entry in &touched {
            pulled.applied.extend(
                entry
                    .files
                    .iter()
                    .filter(|file| !kept_files.contains(*file))
                    .cloned(),
            );
        }
        pulled.applied.sort();
        pulled.applied.dedup();

        let was_clean = !self.document.is_dirty();
        if !here_steps.is_empty() {
            let label = tr!("session.labels.pulled_changes");
            self.document.edit(label, |arena| {
                apply_steps(arena, &incoming, &here_steps);
                Ok(())
            })?;
        }
        let Backing::Place(backing) = &mut self.backing else {
            unreachable!("checked above")
        };
        let mut next = files;
        next.pending.extend(
            kept_files
                .into_iter()
                .filter(|file| !sources.values().any(|files| files.contains(file))),
        );
        if was_clean && keep.is_empty() {
            let now = self
                .document
                .shared_arena()
                .unwrap_or_else(|| std::sync::Arc::new(self.document.arena().share()));
            let old = backing.saved.replace(now);
            asterune_game_core::blobs::background(move || drop(old));
            self.document.mark_saved();
        } else {
            let mut baseline = saved.share();
            let all: Vec<Step> = steps
                .iter()
                .zip(&verdicts)
                .filter(|(_, verdict)| **verdict != Verdict::Same)
                .map(|((_, step), _)| *step)
                .collect();
            apply_steps(&mut baseline, &incoming, &all);
            backing.saved = Some(std::sync::Arc::new(baseline));
        }
        backing.files = next;
        Ok(pulled)
    }
}

struct Sides<'a> {
    here: &'a InstanceArena,
    base: &'a InstanceArena,
    incoming: &'a InstanceArena,
    parents: &'a HashMap<u64, u64>,
}

fn service_of(arena: &InstanceArena, class: ClassId) -> Option<InstanceId> {
    arena
        .iter()
        .find(|node| node.class == ClassId::DataModel && node.parent.is_none())
        .and_then(|root| {
            root.children
                .iter()
                .copied()
                .find(|child| arena.get(*child).is_some_and(|node| node.class == class))
        })
}

fn is_service(arena: &InstanceArena, id: InstanceId) -> bool {
    arena
        .get(id)
        .and_then(|node| node.parent)
        .and_then(|parent| arena.get(parent))
        .is_some_and(|parent| parent.class == ClassId::DataModel && parent.parent.is_none())
}

impl Sides<'_> {
    fn service_class(&self, entry: &Touched) -> Option<ClassId> {
        if entry.storage != Storage::Service {
            return None;
        }
        [entry.old, entry.new]
            .into_iter()
            .flatten()
            .find_map(|uid| {
                [self.here, self.base, self.incoming]
                    .into_iter()
                    .find_map(|arena| Some(arena.get(arena.find_by_unique_id(uid)?)?.class))
            })
    }

    fn there_root(&self, entry: &Touched) -> Option<InstanceId> {
        if let Some(class) = self.service_class(entry) {
            return service_of(self.incoming, class);
        }
        self.incoming.find_by_unique_id(entry.new?)
    }

    fn base_root(&self, entry: &Touched) -> Option<InstanceId> {
        if let Some(class) = self.service_class(entry) {
            return service_of(self.base, class);
        }
        self.base.find_by_unique_id(entry.old?)
    }

    fn incoming_uid(&self, at: InstanceId, entry: &Touched) -> Option<u64> {
        if entry.storage == Storage::Service {
            let class = self.incoming.get(at)?.class;
            let here = service_of(self.here, class)?;
            return self
                .here
                .unique_id(here)
                .or_else(|| self.incoming.unique_id(at));
        }
        self.incoming.unique_id(at)
    }

    fn incoming_parent(&self, there: InstanceId, entry: &Touched) -> Option<u64> {
        if entry.storage == Storage::Service {
            let root = self
                .here
                .iter()
                .find(|node| node.parent.is_none() && node.class == ClassId::DataModel)?;
            return self.here.unique_id(root.id).or(Some(0));
        }
        self.incoming
            .get(there)
            .and_then(|node| node.parent)
            .and_then(|parent| self.incoming.unique_id(parent))
            .or_else(|| entry.new.and_then(|uid| self.parents.get(&uid).copied()))
    }

    fn is_service_uid(&self, uid: u64) -> bool {
        [self.here, self.base].into_iter().any(|arena| {
            arena
                .find_by_unique_id(uid)
                .is_some_and(|id| is_service(arena, id))
        })
    }

    fn parent_uid(arena: &InstanceArena, id: InstanceId) -> Option<u64> {
        arena
            .get(id)
            .and_then(|node| node.parent)
            .and_then(|parent| arena.unique_id(parent))
    }

    fn find(
        arena: &InstanceArena,
        uid: u64,
        class_of_service: Option<ClassId>,
    ) -> Option<InstanceId> {
        arena
            .find_by_unique_id(uid)
            .or_else(|| class_of_service.and_then(|class| service_of(arena, class)))
    }

    fn verdict(&self, step: Step, edited_here: bool) -> Verdict {
        match step {
            Step::Take { uid, there, parent } => {
                let service = is_service(self.incoming, there)
                    .then(|| self.incoming.get(there).map(|node| node.class))
                    .flatten();
                let as_there = |arena: &InstanceArena, id: InstanceId| {
                    alike_across(arena, id, self.incoming, there)
                        && (service.is_some() || Self::parent_uid(arena, id) == Some(parent))
                };
                let here = Self::find(self.here, uid, service);
                if !edited_here {
                    return Verdict::Theirs;
                }
                if here.is_some_and(|here| as_there(self.here, here)) {
                    return Verdict::Same;
                }
                let base = Self::find(self.base, uid, service);
                if base.is_some_and(|base| as_there(self.base, base)) {
                    Verdict::Mine
                } else {
                    Verdict::Conflict
                }
            }
            Step::Remove { uid } => match self.here.find_by_unique_id(uid) {
                None => Verdict::Same,
                Some(_) if edited_here => Verdict::Conflict,
                Some(_) => Verdict::Theirs,
            },
        }
    }
}

fn touched(old: &SceneFiles, new: &SceneFiles, only: Option<&[String]>) -> Vec<Touched> {
    let differs = |path: &String| match (old.files.get(path), new.files.get(path)) {
        (Some(was), Some(now)) => was.hash != now.hash,
        (None, None) => false,
        _ => true,
    };
    let changed: BTreeSet<&String> = match only {
        Some(only) => only
            .iter()
            .filter(|path| differs(path))
            .filter_map(|path| {
                old.files
                    .get_key_value(path)
                    .or_else(|| new.files.get_key_value(path))
                    .map(|(path, _)| path)
            })
            .collect(),
        None => old
            .files
            .iter()
            .filter(|(path, stamp)| {
                new.files
                    .get(*path)
                    .is_none_or(|now| now.hash != stamp.hash)
            })
            .map(|(path, _)| path)
            .chain(
                new.files
                    .keys()
                    .filter(|path| !old.files.contains_key(*path)),
            )
            .collect(),
    };
    let mut by_uid: HashMap<u64, Touched> = HashMap::new();
    for (files, is_new) in [(old, false), (new, true)] {
        for (uid, stored) in &files.stored {
            let owned: BTreeSet<String> = changed
                .iter()
                .filter(|file| owns(&stored.path, stored.storage, file))
                .map(|file| (*file).clone())
                .collect();
            if owned.is_empty() {
                continue;
            }
            let entry = by_uid.entry(*uid).or_insert_with(|| Touched {
                old: None,
                new: None,
                storage: stored.storage,
                files: BTreeSet::new(),
            });
            if is_new {
                entry.new = Some(*uid);
                entry.storage = stored.storage;
            } else {
                entry.old = Some(*uid);
            }
            entry.files.extend(owned);
        }
    }
    if only.is_none() {
        for (files, other) in [(old, new), (new, old)] {
            for (uid, stored) in &files.stored {
                if stored.storage != Storage::Directory
                    || other
                        .stored
                        .get(uid)
                        .is_some_and(|there| there.path == stored.path)
                {
                    continue;
                }
                let entry = by_uid.entry(*uid).or_insert_with(|| Touched {
                    old: None,
                    new: None,
                    storage: stored.storage,
                    files: BTreeSet::new(),
                });
                entry.files.insert(stored.path.clone());
            }
        }
    }
    for (uid, entry) in by_uid.iter_mut() {
        if entry.old.is_none() && old.stored.contains_key(uid) {
            entry.old = Some(*uid);
        }
        if entry.new.is_none() && new.stored.contains_key(uid) {
            entry.new = Some(*uid);
        }
    }
    by_uid.into_values().collect()
}

fn changed_sources(old: &SceneFiles, new: &SceneFiles) -> HashMap<String, BTreeSet<String>> {
    let mut changed = HashMap::new();
    for key in old.templates.keys().chain(new.templates.keys()) {
        let [was, now] = [old, new].map(|files| files.templates.get(key).map(|it| &it.files));
        let hash = |of: Option<&BTreeMap<String, layout::Stamp>>, file: &String| {
            of.and_then(|files| files.get(file)).map(|stamp| stamp.hash)
        };
        let files: BTreeSet<String> = was
            .into_iter()
            .chain(now)
            .flat_map(|files| files.keys())
            .filter(|file| hash(was, file) != hash(now, file))
            .cloned()
            .collect();
        if !files.is_empty() {
            changed.insert(key.clone(), files);
        }
    }
    changed
}

fn touch_copies(
    touched: &mut Vec<Touched>,
    sources: &HashMap<String, BTreeSet<String>>,
    saved: &InstanceArena,
    incoming: &InstanceArena,
) {
    let mut by_uid: HashMap<u64, usize> = touched
        .iter()
        .enumerate()
        .flat_map(|(index, entry)| [entry.old, entry.new].map(|uid| uid.map(|uid| (uid, index))))
        .flatten()
        .collect();
    for (arena, is_new) in [(saved, false), (incoming, true)] {
        for node in arena.iter() {
            let Some(files) = node
                .scene
                .as_deref()
                .and_then(|link| sources.get(&link.source))
            else {
                continue;
            };
            let Some(uid) = arena.unique_id(node.id) else {
                continue;
            };
            let index = *by_uid.entry(uid).or_insert_with(|| {
                touched.push(Touched {
                    old: None,
                    new: None,
                    storage: Storage::Scene,
                    files: BTreeSet::new(),
                });
                touched.len() - 1
            });
            let entry = &mut touched[index];
            if is_new {
                entry.new = Some(uid);
            } else {
                entry.old = Some(uid);
            }
            entry.storage = Storage::Scene;
            entry.files.extend(files.iter().cloned());
        }
    }
}

fn owns(path: &str, storage: Storage, file: &str) -> bool {
    match storage {
        Storage::Scene => {
            file == path
                || path
                    .strip_suffix(".json")
                    .is_some_and(|stem| file.starts_with(&format!("{stem}.data/")))
        }
        Storage::Script => file == path || file == layout::names::meta_of(path),
        Storage::Directory | Storage::Service => file
            .strip_prefix(path)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| !name.contains('/') && name.starts_with("init.")),
    }
}

fn edited_here(arena: &InstanceArena, saved: &InstanceArena) -> HashSet<u64> {
    let differences = arena.differences(saved);
    let mut edited = HashSet::new();
    for id in differences
        .written
        .iter()
        .filter(|id| !asterune_game_core::place::saved_alike(arena, saved, **id))
        .chain(&differences.only_here)
    {
        if let Some(uid) = arena.unique_id(*id) {
            edited.insert(uid);
        }
        if let Some(uid) = saved.get(*id).and_then(|_| saved.unique_id(*id)) {
            edited.insert(uid);
        }
    }
    for id in &differences.only_there {
        if let Some(uid) = saved.unique_id(*id) {
            edited.insert(uid);
        }
    }
    edited
}

fn depth(new: &SceneFiles, old: &SceneFiles, entry: &Touched) -> (bool, usize) {
    match entry.new.and_then(|uid| new.stored(uid)) {
        Some(stored) => (false, stored.path.matches('/').count()),
        None => (
            true,
            usize::MAX
                - entry
                    .old
                    .and_then(|uid| old.stored(uid))
                    .map_or(0, |stored| stored.path.matches('/').count()),
        ),
    }
}

fn incoming_service_here(
    arena: &InstanceArena,
    incoming: &InstanceArena,
    uid: u64,
) -> Option<InstanceId> {
    let there = incoming.find_by_unique_id(uid)?;
    if !is_service(incoming, there) {
        return None;
    }
    service_of(arena, incoming.get(there)?.class)
}

fn apply_steps(arena: &mut InstanceArena, incoming: &InstanceArena, steps: &[Step]) {
    let mut filled: Vec<(InstanceId, InstanceId)> = Vec::new();
    for step in steps {
        let Step::Take { uid, there, parent } = *step else {
            continue;
        };
        let Some(source) = incoming.get(there) else {
            continue;
        };
        let class = source.class;
        let service = is_service(incoming, there);
        let here = arena
            .find_by_unique_id(uid)
            .or_else(|| service.then(|| service_of(arena, class)).flatten());
        if service {
            if let Some(here) = here {
                let uid = incoming.unique_id(there);
                if uid.is_some() && arena.unique_id(here) != uid {
                    let _ = arena.set_unique_id(here, uid);
                }
                filled.push((here, there));
            }
            continue;
        }
        let Some(parent) = arena
            .find_by_unique_id(parent)
            .or_else(|| incoming_service_here(arena, incoming, parent))
        else {
            continue;
        };
        let id = match here {
            Some(here) if arena.get(here).is_some_and(|node| node.class == class) => {
                if arena.get(here).and_then(|node| node.parent) != Some(parent)
                    && arena.set_parent(here, Some(parent)).is_err()
                {
                    continue;
                }
                here
            }
            here => {
                let children = here.map(|here| arena.children(here)).unwrap_or_default();
                if let Some(here) = here {
                    for child in &children {
                        let _ = arena.set_parent(*child, None);
                    }
                    let _ = arena.destroy(here);
                }
                let Ok(made) = arena.graft_node_keeping_identity(incoming, there, parent) else {
                    continue;
                };
                for child in children {
                    let _ = arena.set_parent(child, Some(made));
                }
                made
            }
        };
        filled.push((id, there));
    }
    for (id, there) in filled {
        if let Err(error) = arena.take_node_from(id, incoming, there) {
            tracing::warn!(%error, "Failed to apply changed instance");
            continue;
        }
        let uid = incoming.unique_id(there);
        if uid.is_some() && arena.unique_id(id) != uid {
            let _ = arena.set_unique_id(id, uid);
        }
    }
    for step in steps {
        if let Step::Remove { uid } = *step
            && let Some(id) = arena.find_by_unique_id(uid)
            && !is_service(arena, id)
        {
            let _ = arena.destroy(id);
        }
    }
}
