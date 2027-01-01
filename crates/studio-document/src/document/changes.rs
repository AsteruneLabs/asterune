use std::collections::{BTreeMap, BTreeSet, VecDeque};

use asterune_game_core::instance::{
    InstanceArena, InstanceEvent, InstanceEventKind, InstanceId, InstanceNode,
};
use asterune_game_core::{place, reflection};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ghost {
    pub name: String,
    pub class: &'static str,
    pub ancestors: Vec<InstanceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeSet {
    pub added: BTreeMap<InstanceId, Ghost>,
    pub removed: BTreeMap<InstanceId, Ghost>,
    pub changed: BTreeMap<InstanceId, (Ghost, BTreeSet<String>)>,
    pub everything: bool,
}

const DETAIL_LIMIT: usize = 20_000;

fn ancestors(arena: &InstanceArena, id: InstanceId) -> Vec<InstanceId> {
    let mut out = Vec::new();
    let mut cursor = arena
        .get(id)
        .or_else(|| arena.departed(id))
        .and_then(|node| node.parent);
    while let Some(parent) = cursor {
        if out.len() > 512 || out.contains(&parent) {
            break;
        }
        out.push(parent);
        cursor = arena
            .get(parent)
            .or_else(|| arena.departed(parent))
            .and_then(|node| node.parent);
    }
    out
}

fn ghost(arena: &InstanceArena, id: InstanceId) -> Option<Ghost> {
    let node = arena.get(id).or_else(|| arena.departed(id))?;
    node.archivable.then(|| Ghost {
        name: node.name.clone(),
        class: node.class.name(),
        ancestors: ancestors(arena, id),
    })
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        !self.everything
            && self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
    }

    pub fn everything() -> Self {
        Self {
            everything: true,
            ..Self::default()
        }
    }

    fn len(&self) -> usize {
        self.added.len() + self.removed.len() + self.changed.len()
    }

    fn capped(mut self) -> Self {
        if self.len() > DETAIL_LIMIT {
            self = Self::everything();
        }
        self
    }

    pub fn from_events(
        arena: &InstanceArena,
        events: &[InstanceEvent],
        first_new: InstanceId,
    ) -> Self {
        let mut set = Self::default();
        let mut destroyed: BTreeSet<InstanceId> = BTreeSet::new();
        let mut touched: BTreeMap<InstanceId, BTreeSet<String>> = BTreeMap::new();
        let mut made: BTreeSet<InstanceId> = BTreeSet::new();
        fn note(
            touched: &mut BTreeMap<InstanceId, BTreeSet<String>>,
            id: InstanceId,
            what: String,
        ) {
            touched.entry(id).or_default().insert(what);
        }
        for event in events {
            let target = event.target;
            if target >= first_new {
                made.insert(target);
            }
            match &event.kind {
                InstanceEventKind::Destroyed => {
                    destroyed.insert(target);
                }
                InstanceEventKind::Changed(property) => {
                    note(&mut touched, target, property.to_string())
                }
                InstanceEventKind::AncestryChanged { .. } => {
                    note(&mut touched, target, "Parent".into())
                }
                InstanceEventKind::AttributeChanged(name) => {
                    note(&mut touched, target, format!("@{name}"))
                }
                InstanceEventKind::TagAdded(tag) | InstanceEventKind::TagRemoved(tag) => {
                    note(&mut touched, target, format!("#{tag}"))
                }
                InstanceEventKind::ChildAdded(child) if *child >= first_new => {
                    made.insert(*child);
                }
                InstanceEventKind::DescendantsAdded(ids) => {
                    made.extend(ids.iter().copied().filter(|id| *id >= first_new));
                }
                InstanceEventKind::ComponentAdded(_)
                | InstanceEventKind::ComponentRemoved(_)
                | InstanceEventKind::ComponentChanged(..) => {
                    note(&mut touched, target, "Components".into())
                }
                _ => {}
            }
            if made.len() + destroyed.len() + touched.len() > DETAIL_LIMIT * 2 {
                return Self::everything();
            }
        }
        for id in made {
            if destroyed.contains(&id) || arena.get(id).is_none() {
                continue;
            }
            if let Some(ghost) = ghost(arena, id) {
                set.added.insert(id, ghost);
            }
        }
        for id in destroyed {
            if id >= first_new || arena.get(id).is_some() {
                continue;
            }
            if let Some(ghost) = ghost(arena, id) {
                set.removed.insert(id, ghost);
            }
        }
        for (id, what) in touched {
            if set.added.contains_key(&id) || set.removed.contains_key(&id) || id >= first_new {
                continue;
            }
            if arena.get(id).is_none() {
                continue;
            }
            if let Some(ghost) = ghost(arena, id) {
                set.changed.insert(id, (ghost, what));
            }
        }
        set.capped()
    }

    pub fn touched(arena: &InstanceArena, ids: &[InstanceId], what: &[&str]) -> Self {
        let mut set = Self::default();
        for id in ids {
            if let Some(ghost) = ghost(arena, *id) {
                set.changed.insert(
                    *id,
                    (ghost, what.iter().map(|name| (*name).to_owned()).collect()),
                );
            }
        }
        set.capped()
    }

    pub fn merge(&mut self, later: &ChangeSet) {
        if self.everything || later.everything {
            *self = Self::everything();
            return;
        }
        for (id, ghost) in &later.added {
            if let Some(gone) = self.removed.remove(id) {
                let _ = gone;
                self.changed
                    .entry(*id)
                    .or_insert_with(|| (ghost.clone(), BTreeSet::new()))
                    .1
                    .insert("Parent".into());
            } else {
                self.added.insert(*id, ghost.clone());
            }
        }
        for (id, ghost) in &later.removed {
            if self.added.remove(id).is_none() {
                self.changed.remove(id);
                self.removed.insert(*id, ghost.clone());
            }
        }
        for (id, (ghost, what)) in &later.changed {
            if let Some(made) = self.added.get_mut(id) {
                *made = ghost.clone();
                continue;
            }
            let entry = self
                .changed
                .entry(*id)
                .or_insert_with(|| (ghost.clone(), BTreeSet::new()));
            entry.0 = ghost.clone();
            entry.1.extend(what.iter().cloned());
        }
        let capped = std::mem::take(self).capped();
        *self = capped;
    }

    pub fn inverse(&self) -> ChangeSet {
        ChangeSet {
            added: self.removed.clone(),
            removed: self.added.clone(),
            changed: self.changed.clone(),
            everything: self.everything,
        }
    }

    pub fn to_json(&self) -> Value {
        let item = |id: &InstanceId, ghost: &Ghost| {
            json!({
                "id": id,
                "name": ghost.name,
                "class": ghost.class,
                "ancestors": ghost.ancestors,
            })
        };
        json!({
            "everything": self.everything,
            "added": self.added.iter().map(|(id, ghost)| item(id, ghost)).collect::<Vec<_>>(),
            "removed": self.removed.iter().map(|(id, ghost)| item(id, ghost)).collect::<Vec<_>>(),
            "changed": self.changed.iter().map(|(id, (ghost, what))| {
                let mut entry = item(id, ghost);
                entry["what"] = json!(what);
                entry
            }).collect::<Vec<_>>(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Edit,
    Undo,
    Redo,
    Preview,
    Remote,
}

impl ChangeKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Preview => "preview",
            Self::Remote => "remote",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChangeRecord {
    pub revision: u64,
    pub kind: ChangeKind,
    pub label: String,
    pub set: ChangeSet,
}

#[derive(Clone, Debug, Default)]
pub struct ChangeLog {
    records: VecDeque<ChangeRecord>,
}

const LOG_LENGTH: usize = 256;

impl ChangeLog {
    pub fn merged(&self) -> ChangeSet {
        let mut set = ChangeSet::default();
        for record in &self.records {
            set.merge(&record.set);
        }
        set
    }

    pub fn push(&mut self, record: ChangeRecord) {
        self.records.push_back(record);
        while self.records.len() > LOG_LENGTH {
            self.records.pop_front();
        }
    }

    pub fn since(&self, revision: u64, current: u64) -> Option<Vec<&ChangeRecord>> {
        if revision >= current {
            return Some(Vec::new());
        }
        let found: Vec<&ChangeRecord> = self
            .records
            .iter()
            .filter(|record| record.revision > revision)
            .collect();
        let complete = found
            .first()
            .is_some_and(|first| first.revision == revision + 1)
            && found.len() as u64 == current - revision;
        complete.then_some(found)
    }
}

#[derive(Default)]
pub struct Prints {
    nodes: std::collections::HashMap<InstanceId, NodePrint>,
}

#[derive(Clone, PartialEq, Eq)]
struct NodePrint {
    name: u64,
    parent: Option<InstanceId>,
    fields: Vec<(String, u64)>,
    attributes: Vec<(String, u64)>,
    tags: Vec<String>,
}

fn hash_of(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn api_names(name: &str) -> Vec<String> {
    match name {
        "Transform" | "LocalTransform" | "Position" | "Rotation" | "Orientation" => [
            "Transform",
            "Position",
            "Rotation",
            "Orientation",
            "LocalTransform",
            "LocalPosition",
        ]
        .map(str::to_owned)
        .to_vec(),
        "Color" => vec!["Color".to_owned()],
        _ => {
            let mut chars = name.chars();
            match chars.next() {
                Some(first) if first.is_lowercase() => {
                    vec![first.to_uppercase().chain(chars).collect()]
                }
                _ => vec![name.to_owned()],
            }
        }
    }
}

fn print(node: &InstanceNode) -> NodePrint {
    let mut fields: Vec<(String, u64)> = place::saved_properties(node)
        .into_iter()
        .filter(|(key, _)| key != "Name")
        .map(|(key, value)| (key, hash_of(&value)))
        .collect();
    fields.sort();
    let mut attributes: Vec<(String, u64)> = reflection::attributes_to_wire(&node.attributes)
        .iter()
        .map(|(key, value)| (key.clone(), hash_of(&format!("{value:?}"))))
        .collect();
    attributes.sort();
    let mut tags: Vec<String> = node.tags.iter().cloned().collect();
    tags.sort();
    NodePrint {
        name: hash_of(&node.name),
        parent: node.parent,
        fields,
        attributes,
        tags,
    }
}

fn differences(old: &NodePrint, new: &NodePrint) -> BTreeSet<String> {
    let mut what = BTreeSet::new();
    if old.name != new.name {
        what.insert("Name".to_owned());
    }
    if old.parent != new.parent {
        what.insert("Parent".to_owned());
    }
    let olds: BTreeMap<&str, u64> = old.fields.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let news: BTreeMap<&str, u64> = new.fields.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    for key in olds.keys().chain(news.keys()) {
        if olds.get(key) != news.get(key) {
            what.extend(api_names(key));
        }
    }
    let olds: BTreeMap<&str, u64> = old
        .attributes
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    let news: BTreeMap<&str, u64> = new
        .attributes
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    for key in olds.keys().chain(news.keys()) {
        if olds.get(key) != news.get(key) {
            what.insert(format!("@{key}"));
        }
    }
    for tag in old.tags.iter().filter(|tag| !new.tags.contains(tag)) {
        what.insert(format!("#{tag}"));
    }
    for tag in new.tags.iter().filter(|tag| !old.tags.contains(tag)) {
        what.insert(format!("#{tag}"));
    }
    what
}

impl Prints {
    pub fn of(arena: &InstanceArena) -> Self {
        Self {
            nodes: arena
                .iter()
                .filter(|node| node.archivable)
                .map(|node| (node.id, print(node)))
                .collect(),
        }
    }

    pub fn settle(
        &mut self,
        arena: &InstanceArena,
        ids: &BTreeSet<InstanceId>,
        set: &mut ChangeSet,
    ) {
        for id in ids {
            let Some(node) = arena.get(*id).filter(|node| node.archivable) else {
                self.nodes.remove(id);
                continue;
            };
            let new = print(node);
            let old = self.nodes.insert(*id, new.clone());
            if set.everything || set.added.contains_key(id) {
                continue;
            }
            let Some(old) = old else {
                continue;
            };
            let what = differences(&old, &new);
            if what.is_empty() {
                continue;
            }
            match set.changed.get_mut(id) {
                Some((_, known)) => known.extend(what),
                None => {
                    if let Some(ghost) = ghost(arena, *id) {
                        set.changed.insert(*id, (ghost, what));
                    }
                }
            }
        }
    }

    pub fn rebuild(&mut self, arena: &InstanceArena) {
        *self = Self::of(arena);
    }
}
