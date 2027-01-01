use serde::{Deserialize, Serialize};

use crate::Author;
use crate::model::{Field, RecordId, State};
use crate::op::{Change, Op};
use crate::value::Value;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Key {
    Record(RecordId),
    Field(RecordId, Field),
    Parent(RecordId),
    Json(String, Vec<String>),
    JsonUnder(String, Vec<String>),
    File(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub seq: u64,
    pub author: Author,
    pub time_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClashKind {
    Field,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clash {
    pub batch: u64,
    pub op: u32,
    pub kind: ClashKind,
    pub key: Key,
    pub held: Op,
    pub mine: Option<Value>,
    pub theirs: Option<Value>,
    pub by: Author,
    pub seq: u64,
    pub time_ms: u64,
}

pub fn check_keys(state: &State, op: &Op) -> Vec<Key> {
    match op {
        Op::Set { id, field, value } => {
            let mut keys = vec![Key::Field(*id, field.clone())];
            match (field, value) {
                (Field::Component(name), None) => {
                    if let Some(record) = state.record(*id) {
                        keys.extend(
                            record
                                .fields
                                .keys()
                                .filter(|key| {
                                    matches!(key, Field::ComponentProperty(of, _) if of == name)
                                })
                                .map(|key| Key::Field(*id, key.clone())),
                        );
                    }
                }
                (Field::ComponentProperty(of, _), Some(_)) => {
                    keys.push(Key::Field(*id, Field::Component(of.clone())));
                }
                _ => {}
            }
            keys
        }
        Op::Move { id, .. } => vec![Key::Parent(*id)],
        Op::Delete { id } => state.subtree(*id).into_iter().map(Key::Record).collect(),
        Op::Json { doc, path, .. } => (0..=path.len())
            .map(|end| Key::Json(doc.clone(), path[..end].to_vec()))
            .chain([Key::JsonUnder(doc.clone(), path.clone())])
            .collect(),
        Op::File { path, .. } => vec![Key::File(path.clone())],
        Op::Create { .. } | Op::Text { .. } | Op::Region { .. } => Vec::new(),
    }
}

pub fn needs(op: &Op) -> Option<RecordId> {
    match op {
        Op::Set { id, .. } | Op::Move { id, .. } => Some(*id),
        Op::Create { records } => records.first().and_then(|record| record.parent),
        _ => None,
    }
}

pub fn written_keys(changes: &[Change]) -> Vec<Key> {
    let mut out = Vec::new();
    for change in changes {
        match change {
            Change::Created(id) => out.push(Key::Record(*id)),
            Change::Removed(record) => out.push(Key::Record(record.id)),
            Change::Moved { id, .. } => {
                out.push(Key::Parent(*id));
                out.push(Key::Record(*id));
            }
            Change::Field { id, field, .. } => {
                out.push(Key::Field(*id, field.clone()));
                out.push(Key::Record(*id));
            }
            Change::Json { doc, path, .. } => {
                out.push(Key::Json(doc.clone(), path.clone()));
                out.extend(
                    (0..path.len()).map(|end| Key::JsonUnder(doc.clone(), path[..end].to_vec())),
                );
            }
            Change::File { path, .. } => out.push(Key::File(path.clone())),
            Change::Text(_) | Change::TextRemoved(_) | Change::Region(_) => {}
        }
    }
    out
}

pub fn written_value(op: &Op) -> Option<Value> {
    match op {
        Op::Set { value, .. } | Op::Json { value, .. } => value.clone(),
        Op::Move { parent, .. } => parent.map(|id| Value::string(&format!("{id:016x}"))),
        Op::File { entry, .. } => entry.as_ref().map(|entry| Value::string(&entry.blob)),
        _ => None,
    }
}

pub fn current_value(state: &State, key: &Key) -> Option<Value> {
    match key {
        Key::Field(id, field) => state.field(*id, field).cloned(),
        Key::Parent(id) => state
            .record(*id)?
            .parent
            .map(|parent| Value::string(&format!("{parent:016x}"))),
        Key::Record(id) => state.contains(*id).then(|| Value::bool(true)),
        Key::Json(doc, path) | Key::JsonUnder(doc, path) => state.json(doc)?.get(path),
        Key::File(path) => state.file(path).map(|entry| Value::string(&entry.blob)),
    }
}
