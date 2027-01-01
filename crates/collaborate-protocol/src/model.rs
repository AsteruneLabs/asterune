use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use imbl::{OrdMap, OrdSet};
use serde::{Deserialize, Serialize};

use crate::hash::{Acc, StateHash, digest};
use crate::json_doc::JsonDoc;
use crate::text::{BadUpdate, TextDoc};
use crate::value::Value;

pub type RecordId = u64;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Field {
    Name,
    Order,
    Scene,
    Locked,
    Property(String),
    Attribute(String),
    Tag(String),
    Component(String),
    ComponentProperty(String, String),
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Field::Name => f.write_str("name"),
            Field::Order => f.write_str("order"),
            Field::Scene => f.write_str("scene"),
            Field::Locked => f.write_str("locked"),
            Field::Property(name) => write!(f, "properties.{name}"),
            Field::Attribute(name) => write!(f, "attributes.{name}"),
            Field::Tag(name) => write!(f, "tags.{name}"),
            Field::Component(name) => write!(f, "components.{name}"),
            Field::ComponentProperty(name, prop) => write!(f, "components.{name}.{prop}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: RecordId,
    pub class: String,
    pub parent: Option<RecordId>,
    pub fields: BTreeMap<Field, Value>,
}

impl Record {
    pub fn new(id: RecordId, class: &str, parent: Option<RecordId>) -> Self {
        Self {
            id,
            class: class.to_owned(),
            parent,
            fields: BTreeMap::new(),
        }
    }

    pub fn with(mut self, field: Field, value: Value) -> Self {
        self.fields.insert(field, value);
        self
    }

    pub fn name(&self) -> String {
        self.fields
            .get(&Field::Name)
            .and_then(Value::as_string)
            .unwrap_or_else(|| self.class.clone())
    }

    fn digest(&self) -> [u8; 32] {
        let id = self.id.to_le_bytes();
        let parent = self.parent.map_or([0xff; 9], |parent| {
            let mut out = [0u8; 9];
            out[1..].copy_from_slice(&parent.to_le_bytes());
            out
        });
        let fields = bincode::serialize(&self.fields).expect("fields always encode");
        digest(
            "asterune collaborate record v1",
            &[&id, self.class.as_bytes(), &parent, &fields],
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DocKey {
    Script(RecordId),
    File(String),
}

impl fmt::Display for DocKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocKey::Script(id) => write!(f, "script:{id:016x}"),
            DocKey::File(path) => write!(f, "file:{path}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub blob: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RegionKey {
    pub owner: RecordId,
    pub kind: String,
    pub key: String,
}

impl PartialEq for TextDoc {
    fn eq(&self, other: &Self) -> bool {
        self.same_doc(other)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Sums {
    records: Acc,
    json: Acc,
    files: Acc,
    regions: Acc,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateError {
    Missing(RecordId),
    Exists(RecordId),
    ParentMissing(RecordId),
    Cycle(RecordId),
    Text(BadUpdate),
    Json(String, String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::Missing(id) => write!(f, "no record {id:016x}"),
            StateError::Exists(id) => write!(f, "record {id:016x} already exists"),
            StateError::ParentMissing(id) => write!(f, "no parent record {id:016x}"),
            StateError::Cycle(id) => write!(f, "moving {id:016x} there makes a cycle"),
            StateError::Text(error) => error.fmt(f),
            StateError::Json(doc, error) => write!(f, "bad JSON in {doc}: {error}"),
        }
    }
}

#[derive(Clone, Default)]
pub struct State {
    records: OrdMap<RecordId, Arc<Record>>,
    children: OrdMap<RecordId, OrdSet<RecordId>>,
    roots: OrdSet<RecordId>,
    json: OrdMap<String, JsonDoc>,
    texts: OrdMap<DocKey, TextDoc>,
    files: OrdMap<String, FileEntry>,
    regions: OrdMap<RegionKey, [u8; 32]>,
    sums: Sums,
    text_client: u64,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("records", &self.records.len())
            .field("json", &self.json.len())
            .field("texts", &self.texts.len())
            .field("files", &self.files.len())
            .field("regions", &self.regions.len())
            .finish()
    }
}

impl State {
    pub fn new(text_client: u64) -> Self {
        Self {
            text_client,
            ..Self::default()
        }
    }

    pub fn text_client(&self) -> u64 {
        self.text_client
    }

    pub fn record(&self, id: RecordId) -> Option<&Arc<Record>> {
        self.records.get(&id)
    }

    pub fn contains(&self, id: RecordId) -> bool {
        self.records.contains_key(&id)
    }

    pub fn records(&self) -> impl Iterator<Item = &Arc<Record>> {
        self.records.values()
    }

    pub fn record_count(&self) -> usize {
        self.records.len()
    }

    pub fn roots(&self) -> impl Iterator<Item = RecordId> + '_ {
        self.roots.iter().copied()
    }

    pub fn children(&self, id: RecordId) -> impl Iterator<Item = RecordId> + '_ {
        self.children
            .get(&id)
            .into_iter()
            .flat_map(|set| set.iter().copied())
    }

    pub fn has_children(&self, id: RecordId) -> bool {
        self.children.get(&id).is_some_and(|set| !set.is_empty())
    }

    pub fn ancestors(&self, id: RecordId) -> Vec<RecordId> {
        let mut out = Vec::new();
        let mut at = Some(id);
        while let Some(current) = at {
            if out.len() > self.records.len() {
                break;
            }
            out.push(current);
            at = self.records.get(&current).and_then(|record| record.parent);
        }
        out
    }

    pub fn subtree(&self, id: RecordId) -> Vec<RecordId> {
        let mut out = vec![id];
        let mut index = 0;
        while index < out.len() {
            out.extend(self.children(out[index]));
            index += 1;
        }
        out
    }

    pub fn field(&self, id: RecordId, field: &Field) -> Option<&Value> {
        self.records.get(&id)?.fields.get(field)
    }

    pub(crate) fn insert_record(&mut self, record: Record) -> Result<(), StateError> {
        let digest = record.digest();
        self.insert_digested(record, &digest)
    }

    fn insert_digested(&mut self, record: Record, digest: &[u8; 32]) -> Result<(), StateError> {
        if self.records.contains_key(&record.id) {
            return Err(StateError::Exists(record.id));
        }
        match record.parent {
            Some(parent) if !self.records.contains_key(&parent) => {
                return Err(StateError::ParentMissing(parent));
            }
            Some(parent) => {
                self.children.entry(parent).or_default().insert(record.id);
            }
            None => {
                self.roots.insert(record.id);
            }
        }
        self.sums.records.add(digest);
        self.records.insert(record.id, Arc::new(record));
        Ok(())
    }

    pub(crate) fn remove_subtree(&mut self, id: RecordId) -> Result<Vec<Arc<Record>>, StateError> {
        let Some(record) = self.records.get(&id).cloned() else {
            return Err(StateError::Missing(id));
        };
        let ids = self.subtree(id);
        match record.parent {
            Some(parent) => {
                if let Some(set) = self.children.get_mut(&parent) {
                    set.remove(&id);
                }
            }
            None => {
                self.roots.remove(&id);
            }
        }
        let mut removed = Vec::with_capacity(ids.len());
        for at in ids {
            self.children.remove(&at);
            if let Some(record) = self.records.remove(&at) {
                self.sums.records.remove(&record.digest());
                self.texts.remove(&DocKey::Script(at));
                removed.push(record);
            }
        }
        Ok(removed)
    }

    pub(crate) fn set_parent(
        &mut self,
        id: RecordId,
        parent: Option<RecordId>,
    ) -> Result<Option<RecordId>, StateError> {
        let Some(record) = self.records.get(&id).cloned() else {
            return Err(StateError::Missing(id));
        };
        if let Some(parent) = parent {
            if !self.records.contains_key(&parent) {
                return Err(StateError::ParentMissing(parent));
            }
            if self.ancestors(parent).contains(&id) {
                return Err(StateError::Cycle(id));
            }
        }
        let old = record.parent;
        if old == parent {
            return Ok(old);
        }
        match old {
            Some(old) => {
                if let Some(set) = self.children.get_mut(&old) {
                    set.remove(&id);
                }
            }
            None => {
                self.roots.remove(&id);
            }
        }
        match parent {
            Some(parent) => {
                self.children.entry(parent).or_default().insert(id);
            }
            None => {
                self.roots.insert(id);
            }
        }
        let mut next = (*record).clone();
        next.parent = parent;
        self.replace(record, next);
        Ok(old)
    }

    pub(crate) fn set_field(
        &mut self,
        id: RecordId,
        field: &Field,
        value: Option<&Value>,
    ) -> Result<Option<Value>, StateError> {
        let Some(record) = self.records.get(&id).cloned() else {
            return Err(StateError::Missing(id));
        };
        let old = record.fields.get(field).cloned();
        let strips = matches!((field, value), (Field::Component(name), None)
            if record.fields.keys().any(|key| matches!(key, Field::ComponentProperty(of, _) if of == name)));
        if old.as_ref() == value && !strips {
            return Ok(old);
        }
        let mut next = (*record).clone();
        match value {
            Some(value) => {
                next.fields.insert(field.clone(), value.clone());
            }
            None => {
                next.fields.remove(field);
            }
        }
        if let (Field::Component(name), None) = (field, value) {
            next.fields
                .retain(|key, _| !matches!(key, Field::ComponentProperty(of, _) if of == name));
        }
        self.replace(record, next);
        Ok(old)
    }

    fn replace(&mut self, old: Arc<Record>, new: Record) {
        self.sums.records.remove(&old.digest());
        self.sums.records.add(&new.digest());
        self.records.insert(new.id, Arc::new(new));
    }

    pub fn json(&self, doc: &str) -> Option<&JsonDoc> {
        self.json.get(doc)
    }

    pub fn json_docs(&self) -> impl Iterator<Item = (&String, &JsonDoc)> {
        self.json.iter()
    }

    pub(crate) fn set_json(
        &mut self,
        doc: &str,
        path: &[String],
        value: Option<&Value>,
    ) -> Option<Value> {
        let existing = self.json.get(doc).cloned();
        if let Some(existing) = &existing {
            self.sums.json.remove(&json_digest(doc, existing));
        }
        if path.is_empty() && value.is_none() {
            self.json.remove(doc);
            return existing.map(|doc| Value::json(doc.root()));
        }
        let mut next = existing.unwrap_or_default();
        let old = next.get(path);
        next.set(path, value);
        self.sums.json.add(&json_digest(doc, &next));
        self.json.insert(doc.to_owned(), next);
        old
    }

    pub fn text(&self, doc: &DocKey) -> Option<&TextDoc> {
        self.texts.get(doc)
    }

    pub fn texts(&self) -> impl Iterator<Item = (&DocKey, &TextDoc)> {
        self.texts.iter()
    }

    pub(crate) fn apply_text(&mut self, doc: &DocKey, update: &[u8]) -> Result<bool, StateError> {
        if let DocKey::Script(id) = doc
            && !self.records.contains_key(id)
        {
            return Err(StateError::Missing(*id));
        }
        let made = match self.texts.get(doc) {
            Some(text) => {
                text.apply(update).map_err(StateError::Text)?;
                false
            }
            None => {
                let text = TextDoc::new(self.text_client);
                text.apply(update).map_err(StateError::Text)?;
                self.texts.insert(doc.clone(), text);
                true
            }
        };
        Ok(made)
    }

    /// Whether [`Self::apply_text`] would take `update`, without changing
    /// the document (it may be shared with a state that must not see it).
    pub(crate) fn check_text(&self, doc: &DocKey, update: &[u8]) -> Result<(), StateError> {
        if let DocKey::Script(id) = doc
            && !self.records.contains_key(id)
        {
            return Err(StateError::Missing(*id));
        }
        TextDoc::check_update(update).map_err(StateError::Text)
    }

    pub(crate) fn remove_text(&mut self, doc: &DocKey) -> bool {
        self.texts.remove(doc).is_some()
    }

    pub(crate) fn put_text(&mut self, doc: DocKey, text: TextDoc) {
        self.texts.insert(doc, text);
    }

    pub fn file(&self, path: &str) -> Option<&FileEntry> {
        self.files.get(path)
    }

    pub fn files(&self) -> impl Iterator<Item = (&String, &FileEntry)> {
        self.files.iter()
    }

    pub(crate) fn set_file(&mut self, path: &str, entry: Option<&FileEntry>) -> Option<FileEntry> {
        let old = self.files.get(path).cloned();
        if let Some(old) = &old {
            self.sums.files.remove(&file_digest(path, old));
        }
        match entry {
            Some(entry) => {
                self.sums.files.add(&file_digest(path, entry));
                self.files.insert(path.to_owned(), entry.clone());
            }
            None => {
                self.files.remove(path);
            }
        }
        old
    }

    pub fn region(&self, key: &RegionKey) -> Option<&[u8; 32]> {
        self.regions.get(key)
    }

    pub fn regions(&self) -> impl Iterator<Item = (&RegionKey, &[u8; 32])> {
        self.regions.iter()
    }

    pub(crate) fn chain_region(&mut self, key: &RegionKey, delta: &[u8]) {
        let previous = self.regions.get(key).copied().unwrap_or([0; 32]);
        if self.regions.contains_key(key) {
            self.sums.regions.remove(&region_digest(key, &previous));
        }
        let next = digest("asterune collaborate region chain v1", &[&previous, delta]);
        self.sums.regions.add(&region_digest(key, &next));
        self.regions.insert(key.clone(), next);
    }

    pub fn hash(&self) -> StateHash {
        let mut texts = Acc::default();
        for (key, text) in &self.texts {
            let key = bincode::serialize(key).expect("keys encode");
            texts.add(&digest(
                "asterune collaborate text v1",
                &[&key, text.text().as_bytes()],
            ));
        }
        StateHash(digest(
            "asterune collaborate state v1",
            &[
                &self.sums.records.bytes(),
                &self.sums.json.bytes(),
                &texts.bytes(),
                &self.sums.files.bytes(),
                &self.sums.regions.bytes(),
            ],
        ))
    }

    pub fn diff(&self, other: &State) -> StateDiff {
        use imbl::ordmap::DiffItem;
        let mut out = StateDiff::default();
        for item in self.records.diff(&other.records) {
            out.records.push(match item {
                DiffItem::Add(_, new) => RecordDiff::Added(new.clone()),
                DiffItem::Remove(_, old) => RecordDiff::Removed(old.clone()),
                DiffItem::Update { old, new } => RecordDiff::Changed {
                    old: old.1.clone(),
                    new: new.1.clone(),
                },
            });
        }
        for item in self.json.diff(&other.json) {
            out.json.push(match item {
                DiffItem::Add(key, _) | DiffItem::Remove(key, _) => key.clone(),
                DiffItem::Update { new, .. } => new.0.clone(),
            });
        }
        for item in self.texts.diff(&other.texts) {
            match item {
                DiffItem::Add(key, _) => out.texts_added.push(key.clone()),
                DiffItem::Remove(key, _) => out.texts_removed.push(key.clone()),
                DiffItem::Update { new, .. } => out.texts_added.push(new.0.clone()),
            }
        }
        for item in self.files.diff(&other.files) {
            out.files.push(match item {
                DiffItem::Add(key, _) | DiffItem::Remove(key, _) => key.clone(),
                DiffItem::Update { new, .. } => new.0.clone(),
            });
        }
        out
    }

    pub fn to_snapshot(&self) -> Snapshot {
        Snapshot {
            records: self
                .records_parents_first()
                .into_iter()
                .map(|record| (*record).clone())
                .collect(),
            json: self
                .json
                .iter()
                .map(|(key, doc)| (key.clone(), doc.canonical()))
                .collect(),
            texts: self
                .texts
                .iter()
                .map(|(key, text)| (key.clone(), text.encode()))
                .collect(),
            files: self
                .files
                .iter()
                .map(|(key, entry)| (key.clone(), entry.clone()))
                .collect(),
            regions: self
                .regions
                .iter()
                .map(|(key, chain)| (key.clone(), *chain))
                .collect(),
        }
    }

    pub fn from_snapshot(snapshot: &Snapshot, text_client: u64) -> Result<Self, StateError> {
        Self::from_snapshot_owned(snapshot.clone(), text_client)
    }

    pub fn from_snapshot_owned(snapshot: Snapshot, text_client: u64) -> Result<Self, StateError> {
        use rayon::prelude::*;
        let mut state = State::new(text_client);
        let digests: Vec<[u8; 32]> = snapshot.records.par_iter().map(Record::digest).collect();
        for (record, digest) in snapshot.records.into_iter().zip(&digests) {
            state.insert_digested(record, digest)?;
        }
        for (key, text) in &snapshot.json {
            let root: serde_json::Value = serde_json::from_str(text)
                .map_err(|error| StateError::Json(key.clone(), error.to_string()))?;
            let doc = JsonDoc::new(root);
            state.sums.json.add(&json_digest(key, &doc));
            state.json.insert(key.clone(), doc);
        }
        for (key, update) in &snapshot.texts {
            let text = TextDoc::from_updates(text_client, [update.as_slice()])
                .map_err(StateError::Text)?;
            state.texts.insert(key.clone(), text);
        }
        for (path, entry) in &snapshot.files {
            state.set_file(path, Some(entry));
        }
        for (key, chain) in &snapshot.regions {
            state.sums.regions.add(&region_digest(key, chain));
            state.regions.insert(key.clone(), *chain);
        }
        Ok(state)
    }

    pub fn records_parents_first(&self) -> Vec<Arc<Record>> {
        let mut out = Vec::with_capacity(self.records.len());
        for root in &self.roots {
            for id in self.subtree(*root) {
                if let Some(record) = self.records.get(&id) {
                    out.push(record.clone());
                }
            }
        }
        out
    }

    pub fn with_text_client(mut self, client: u64) -> Self {
        self.text_client = client;
        let texts: Vec<(DocKey, Vec<u8>)> = self
            .texts
            .iter()
            .map(|(key, text)| (key.clone(), text.encode()))
            .collect();
        for (key, update) in texts {
            if let Ok(text) = TextDoc::from_updates(client, [update.as_slice()]) {
                self.texts.insert(key, text);
            }
        }
        self
    }
}

fn json_digest(doc: &str, value: &JsonDoc) -> [u8; 32] {
    digest(
        "asterune collaborate json v1",
        &[doc.as_bytes(), value.canonical().as_bytes()],
    )
}

fn file_digest(path: &str, entry: &FileEntry) -> [u8; 32] {
    digest(
        "asterune collaborate file v1",
        &[
            path.as_bytes(),
            entry.blob.as_bytes(),
            &entry.size.to_le_bytes(),
        ],
    )
}

fn region_digest(key: &RegionKey, chain: &[u8; 32]) -> [u8; 32] {
    let key = bincode::serialize(key).expect("keys encode");
    digest("asterune collaborate region v1", &[&key, chain])
}

#[derive(Clone, Debug)]
pub enum RecordDiff {
    Added(Arc<Record>),
    Removed(Arc<Record>),
    Changed { old: Arc<Record>, new: Arc<Record> },
}

#[derive(Clone, Debug, Default)]
pub struct StateDiff {
    pub records: Vec<RecordDiff>,
    pub json: Vec<String>,
    pub texts_added: Vec<DocKey>,
    pub texts_removed: Vec<DocKey>,
    pub files: Vec<String>,
}

impl StateDiff {
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
            && self.json.is_empty()
            && self.texts_added.is_empty()
            && self.texts_removed.is_empty()
            && self.files.is_empty()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub records: Vec<Record>,
    pub json: Vec<(String, String)>,
    pub texts: Vec<(DocKey, Vec<u8>)>,
    pub files: Vec<(String, FileEntry)>,
    pub regions: Vec<(RegionKey, [u8; 32])>,
}

impl Snapshot {
    pub fn encode(&self) -> Vec<u8> {
        bincode::serialize(self).expect("snapshots encode")
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        bincode::deserialize(bytes).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(text: &str) -> Value {
        Value::string(text)
    }

    fn tree() -> State {
        let mut state = State::new(1);
        state
            .insert_record(Record::new(1, "DataModel", None))
            .unwrap();
        state
            .insert_record(Record::new(2, "Folder", Some(1)).with(Field::Name, string("A")))
            .unwrap();
        state
            .insert_record(Record::new(3, "Part", Some(2)).with(Field::Name, string("B")))
            .unwrap();
        state
    }

    #[test]
    fn state_hash_ignores_construction_order() {
        let mut one = tree();
        one.set_field(
            3,
            &Field::Property("Size".into()),
            Some(&Value::parse("[1,2,3]").unwrap()),
        )
        .unwrap();
        one.set_json(
            "settings.json",
            &["a".into()],
            Some(&Value::parse("1").unwrap()),
        );

        let mut two = State::new(9);
        two.set_json(
            "settings.json",
            &["a".into()],
            Some(&Value::parse("2").unwrap()),
        );
        two.insert_record(Record::new(1, "DataModel", None))
            .unwrap();
        two.insert_record(Record::new(3, "Part", Some(1)).with(Field::Name, string("B")))
            .unwrap();
        two.insert_record(Record::new(2, "Folder", Some(1)).with(Field::Name, string("A")))
            .unwrap();
        two.set_parent(3, Some(2)).unwrap();
        two.set_field(
            3,
            &Field::Property("Size".into()),
            Some(&Value::parse("[1,2,3]").unwrap()),
        )
        .unwrap();
        two.set_json(
            "settings.json",
            &["a".into()],
            Some(&Value::parse("1").unwrap()),
        );
        assert_eq!(one.hash(), two.hash());
        two.set_field(3, &Field::Name, Some(&string("C"))).unwrap();
        assert_ne!(one.hash(), two.hash());
    }

    #[test]
    fn move_rejects_descendant_as_parent() {
        let mut state = tree();
        assert_eq!(state.set_parent(2, Some(3)), Err(StateError::Cycle(2)));
        assert_eq!(state.record(2).unwrap().parent, Some(1));
    }

    #[test]
    fn subtree_removal_deletes_descendants_and_scripts() {
        let mut state = tree();
        state
            .apply_text(&DocKey::Script(3), &TextDoc::new(5).encode())
            .unwrap();
        let removed = state.remove_subtree(2).unwrap();
        assert_eq!(removed.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 3]);
        assert!(state.text(&DocKey::Script(3)).is_none());
        assert_eq!(state.children(1).count(), 0);
    }

    #[test]
    fn removing_component_removes_properties() {
        let mut state = tree();
        let component = Field::Component("@Renderable".into());
        let prop = Field::ComponentProperty("@Renderable".into(), "Color".into());
        state
            .set_field(3, &component, Some(&Value::parse("{}").unwrap()))
            .unwrap();
        state
            .set_field(3, &prop, Some(&Value::parse("[1,0,0]").unwrap()))
            .unwrap();
        state.set_field(3, &component, None).unwrap();
        assert!(state.field(3, &prop).is_none());
    }

    #[test]
    fn snapshot_round_trip_keeps_hash() {
        let mut state = tree();
        state.set_json("asterune.json", &["name".into()], Some(&string("x")));
        state.set_file(
            "a.png",
            Some(&FileEntry {
                blob: "ab".into(),
                size: 3,
            }),
        );
        let text = TextDoc::new(4);
        text.splice(
            &crate::text::Splice {
                at: 0,
                removed: 0,
                inserted: "print(1)".into(),
            },
            "x",
        );
        state
            .apply_text(&DocKey::Script(3), &text.encode())
            .unwrap();
        state.chain_region(
            &RegionKey {
                owner: 2,
                kind: "terrain".into(),
                key: "0,0,0".into(),
            },
            b"d",
        );
        let back =
            State::from_snapshot(&Snapshot::decode(&state.to_snapshot().encode()).unwrap(), 8)
                .unwrap();
        assert_eq!(back.hash(), state.hash());
        assert_eq!(back.text(&DocKey::Script(3)).unwrap().text(), "print(1)");
    }

    #[test]
    fn diff_lists_only_changed_records() {
        let before = tree();
        let mut after = before.clone();
        after
            .set_field(3, &Field::Name, Some(&string("Z")))
            .unwrap();
        after
            .insert_record(Record::new(4, "Part", Some(1)))
            .unwrap();
        let diff = before.diff(&after);
        let mut ids: Vec<(char, RecordId)> = diff
            .records
            .iter()
            .map(|item| match item {
                RecordDiff::Added(r) => ('+', r.id),
                RecordDiff::Removed(r) => ('-', r.id),
                RecordDiff::Changed { new, .. } => ('~', new.id),
            })
            .collect();
        ids.sort();
        assert_eq!(ids, vec![('+', 4), ('~', 3)]);
    }

    #[test]
    fn snapshot_with_unreadable_json_is_rejected() {
        let mut snapshot = tree().to_snapshot();
        snapshot
            .json
            .push(("settings.json".into(), "{\"a\":".into()));
        assert!(matches!(
            State::from_snapshot(&snapshot, 1),
            Err(StateError::Json(doc, _)) if doc == "settings.json"
        ));
    }
}
