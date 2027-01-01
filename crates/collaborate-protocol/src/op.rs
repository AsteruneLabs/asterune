use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::{DocKey, Field, FileEntry, Record, RecordId, RegionKey, State, StateError};
use crate::value::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Create {
        records: Vec<Record>,
    },
    Delete {
        id: RecordId,
    },
    Move {
        id: RecordId,
        parent: Option<RecordId>,
    },
    Set {
        id: RecordId,
        field: Field,
        value: Option<Value>,
    },
    Text {
        doc: DocKey,
        update: Option<Vec<u8>>,
    },
    Json {
        doc: String,
        path: Vec<String>,
        value: Option<Value>,
    },
    File {
        path: String,
        entry: Option<FileEntry>,
    },
    Region {
        region: RegionKey,
        delta: Vec<u8>,
    },
}

impl Op {
    pub fn set(id: RecordId, field: Field, value: Value) -> Self {
        Op::Set {
            id,
            field,
            value: Some(value),
        }
    }

    pub fn record(&self) -> Option<RecordId> {
        match self {
            Op::Create { records } => records.first().map(|record| record.id),
            Op::Delete { id } | Op::Move { id, .. } | Op::Set { id, .. } => Some(*id),
            Op::Text {
                doc: DocKey::Script(id),
                ..
            } => Some(*id),
            Op::Region { region, .. } => Some(region.owner),
            _ => None,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Op::Create { records } => format!("create {} records", records.len()),
            Op::Delete { id } => format!("delete {id:016x}"),
            Op::Move { id, parent } => format!("move {id:016x} to {parent:?}"),
            Op::Set { id, field, .. } => format!("set {id:016x} {field}"),
            Op::Text { doc, .. } => format!("text {doc}"),
            Op::Json { doc, path, .. } => format!("json {doc} {}", path.join(".")),
            Op::File { path, .. } => format!("file {path}"),
            Op::Region { region, .. } => format!("region {}:{}", region.kind, region.key),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skip {
    Missing(RecordId),
    Exists(RecordId),
    ParentMissing(RecordId),
    Cycle(RecordId),
    BadText(String),
    BadCreate(String),
}

impl fmt::Display for Skip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Skip::Missing(id) => write!(f, "{id:016x} is gone"),
            Skip::Exists(id) => write!(f, "{id:016x} already exists"),
            Skip::ParentMissing(id) => write!(f, "parent {id:016x} is gone"),
            Skip::Cycle(id) => write!(f, "moving {id:016x} there makes a cycle"),
            Skip::BadText(error) => write!(f, "bad text update: {error}"),
            Skip::BadCreate(error) => write!(f, "bad create: {error}"),
        }
    }
}

impl From<StateError> for Skip {
    fn from(error: StateError) -> Self {
        match error {
            StateError::Missing(id) => Skip::Missing(id),
            StateError::Exists(id) => Skip::Exists(id),
            StateError::ParentMissing(id) => Skip::ParentMissing(id),
            StateError::Cycle(id) => Skip::Cycle(id),
            StateError::Text(error) => Skip::BadText(error.0),
            StateError::Json(doc, error) => Skip::BadText(format!("{doc}: {error}")),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Created(RecordId),
    Removed(std::sync::Arc<Record>),
    Moved {
        id: RecordId,
        from: Option<RecordId>,
    },
    Field {
        id: RecordId,
        field: Field,
        old: Option<Value>,
    },
    Text(DocKey),
    TextRemoved(DocKey),
    Json {
        doc: String,
        path: Vec<String>,
        old: Option<Value>,
    },
    File {
        path: String,
        old: Option<FileEntry>,
    },
    Region(RegionKey),
}

fn cut_create(op: Op, max: usize) -> Vec<Op> {
    let Op::Create { records } = op else {
        return vec![op];
    };
    let mut out = Vec::new();
    let mut part = Vec::new();
    let mut size = 0;
    for record in records {
        let bytes = bincode::serialized_size(&record).unwrap_or(0) as usize;
        if !part.is_empty() && size + bytes > max {
            out.push(Op::Create {
                records: std::mem::take(&mut part),
            });
            size = 0;
        }
        size += bytes;
        part.push(record);
    }
    if !part.is_empty() {
        out.push(Op::Create { records: part });
    }
    out
}

pub const SPLIT_BYTES: usize = 1 << 20;

pub fn split(ops: Vec<Op>, max: usize) -> Vec<Vec<Op>> {
    let mut runs = Vec::new();
    let mut run = Vec::new();
    let mut size = 0;
    for op in ops.into_iter().flat_map(|op| cut_create(op, max)) {
        let bytes = bincode::serialized_size(&op).unwrap_or(0) as usize;
        if !run.is_empty() && size + bytes > max {
            runs.push(std::mem::take(&mut run));
            size = 0;
        }
        size += bytes;
        run.push(op);
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

pub fn apply(state: &mut State, op: &Op) -> Result<Vec<Change>, Skip> {
    match op {
        Op::Create { records } => {
            validate_create(state, records)?;
            for record in records {
                state.insert_record(record.clone())?;
            }
            Ok(records
                .iter()
                .map(|record| Change::Created(record.id))
                .collect())
        }
        Op::Delete { id } => Ok(state
            .remove_subtree(*id)?
            .into_iter()
            .map(Change::Removed)
            .collect()),
        Op::Move { id, parent } => {
            let from = state.set_parent(*id, *parent)?;
            Ok(vec![Change::Moved { id: *id, from }])
        }
        Op::Set { id, field, value } => {
            let mut changes: Vec<Change> = match (field, value) {
                (Field::Component(name), None) => state
                    .record(*id)
                    .map(|record| {
                        record
                            .fields
                            .iter()
                            .filter(|(key, _)| {
                                matches!(key, Field::ComponentProperty(of, _) if of == name)
                            })
                            .map(|(key, old)| Change::Field {
                                id: *id,
                                field: key.clone(),
                                old: Some(old.clone()),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let old = state.set_field(*id, field, value.as_ref())?;
            changes.push(Change::Field {
                id: *id,
                field: field.clone(),
                old,
            });
            Ok(changes)
        }
        Op::Text {
            doc,
            update: Some(update),
        } => {
            state.apply_text(doc, update)?;
            Ok(vec![Change::Text(doc.clone())])
        }
        Op::Text { doc, update: None } => Ok(if state.remove_text(doc) {
            vec![Change::TextRemoved(doc.clone())]
        } else {
            Vec::new()
        }),
        Op::Json { doc, path, value } => {
            let old = state.set_json(doc, path, value.as_ref());
            Ok(vec![Change::Json {
                doc: doc.clone(),
                path: path.clone(),
                old,
            }])
        }
        Op::File { path, entry } => {
            let old = state.set_file(path, entry.as_ref());
            Ok(vec![Change::File {
                path: path.clone(),
                old,
            }])
        }
        Op::Region { region, delta } => {
            if !state.contains(region.owner) {
                return Err(Skip::Missing(region.owner));
            }
            state.chain_region(region, delta);
            Ok(vec![Change::Region(region.clone())])
        }
    }
}

pub fn order_moves(state: &State, ops: &mut [Op]) {
    let slots: Vec<usize> = (0..ops.len())
        .filter(|index| matches!(ops[*index], Op::Move { .. }))
        .collect();
    let Some(first) = slots.first().copied() else {
        return;
    };
    if slots.len() < 2 {
        return;
    }
    let mut tree = state.clone();
    for op in &ops[..first] {
        if let Op::Create { .. } = op {
            let _ = apply(&mut tree, op);
        }
    }
    let mut waiting: Vec<Op> = slots.iter().map(|index| ops[*index].clone()).collect();
    let mut ordered = Vec::with_capacity(waiting.len());
    loop {
        let before = waiting.len();
        waiting.retain(|op| {
            let Op::Move { id, parent } = op else {
                unreachable!("only moves are gathered");
            };
            if parent.is_some_and(|parent| tree.ancestors(parent).contains(id)) {
                return true;
            }
            let _ = apply(&mut tree, op);
            ordered.push(op.clone());
            false
        });
        if waiting.is_empty() || waiting.len() == before {
            break;
        }
    }
    ordered.extend(waiting);
    for (slot, op) in slots.into_iter().zip(ordered) {
        ops[slot] = op;
    }
}

fn validate_create(state: &State, records: &[Record]) -> Result<(), Skip> {
    let Some(first) = records.first() else {
        return Err(Skip::BadCreate("no records".into()));
    };
    if let Some(parent) = first.parent
        && !state.contains(parent)
    {
        return Err(Skip::ParentMissing(parent));
    }
    let mut seen = std::collections::HashSet::new();
    for (index, record) in records.iter().enumerate() {
        if record.class.is_empty() {
            return Err(Skip::BadCreate(format!("{:016x} has no class", record.id)));
        }
        if state.contains(record.id) || !seen.insert(record.id) {
            return Err(Skip::Exists(record.id));
        }
        if index > 0 {
            let fits = match record.parent {
                Some(parent) => seen.contains(&parent) || state.contains(parent),
                None => true,
            };
            if !fits {
                return Err(Skip::BadCreate(format!(
                    "{:016x}'s parent comes after it or is missing",
                    record.id
                )));
            }
        }
    }
    Ok(())
}

pub fn inverse(changes: &[Change]) -> Vec<Op> {
    let mut out = Vec::new();
    let mut removed: Vec<Record> = Vec::new();
    for change in changes.iter().rev() {
        match change {
            Change::Created(id) => out.push(Op::Delete { id: *id }),
            Change::Removed(record) => removed.push((**record).clone()),
            Change::Moved { id, from } => out.push(Op::Move {
                id: *id,
                parent: *from,
            }),
            Change::Field { id, field, old } => out.push(Op::Set {
                id: *id,
                field: field.clone(),
                value: old.clone(),
            }),
            Change::Json { doc, path, old } => out.push(Op::Json {
                doc: doc.clone(),
                path: path.clone(),
                value: old.clone(),
            }),
            Change::File { path, old } => out.push(Op::File {
                path: path.clone(),
                entry: old.clone(),
            }),
            Change::Text(_) | Change::TextRemoved(_) | Change::Region(_) => {}
        }
    }
    if !removed.is_empty() {
        removed.reverse();
        out.push(Op::Create { records: removed });
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub number: u64,
    pub base_seq: u64,
    pub offline: bool,
    pub agent: Option<u32>,
    pub label: String,
    pub ops: Vec<Op>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> State {
        let mut state = State::new(1);
        apply(
            &mut state,
            &Op::Create {
                records: vec![
                    Record::new(1, "DataModel", None),
                    Record::new(2, "Workspace", Some(1)),
                    Record::new(3, "Part", Some(2)),
                ],
            },
        )
        .unwrap();
        state
    }

    #[test]
    fn split_keeps_order_and_bounds_runs() {
        let ops: Vec<Op> = (1..=100)
            .map(|id| Op::set(id, Field::Name, Value::string(&"n".repeat(1000))))
            .collect();
        let size = |run: &[Op]| -> usize {
            run.iter()
                .map(|op| bincode::serialized_size(op).unwrap() as usize)
                .sum()
        };
        let runs = split(ops.clone(), 10_000);
        assert!(runs.len() >= 10);
        assert!(runs.iter().all(|run| size(run) <= 10_000));
        assert_eq!(runs.concat(), ops);
        let big = Op::set(1, Field::Name, Value::string(&"n".repeat(50_000)));
        let runs = split(vec![ops[0].clone(), big.clone(), ops[1].clone()], 10_000);
        assert_eq!(
            runs,
            vec![vec![ops[0].clone()], vec![big], vec![ops[1].clone()]]
        );
        assert_eq!(split(ops[..3].to_vec(), 10_000).len(), 1);

        let records: Vec<Record> = (1..=2_000u64)
            .map(|id| Record::new(id, "Part", if id == 1 { None } else { Some(id / 2) }))
            .collect();
        let runs = split(
            vec![Op::Create {
                records: records.clone(),
            }],
            10_000,
        );
        assert!(runs.len() > 1);
        let mut state = State::new(1);
        let mut applied = Vec::new();
        for op in runs.concat() {
            let Op::Create { records } = &op else {
                panic!("{op:?}")
            };
            applied.extend(records.iter().cloned());
            apply(&mut state, &op).unwrap();
        }
        assert_eq!(applied, records);
        assert_eq!(state.record_count(), 2_000);
    }

    #[test]
    fn create_rejects_duplicate_id_and_preserves_state() {
        let mut state = base();
        let before = state.hash();
        let error = apply(
            &mut state,
            &Op::Create {
                records: vec![
                    Record::new(9, "Part", Some(2)),
                    Record::new(3, "Part", Some(9)),
                ],
            },
        );
        assert_eq!(error, Err(Skip::Exists(3)));
        assert_eq!(state.hash(), before);
        assert!(!state.contains(9));
    }

    #[test]
    fn create_under_missing_parent_is_skipped() {
        let mut state = base();
        let error = apply(
            &mut state,
            &Op::Create {
                records: vec![Record::new(9, "Part", Some(77))],
            },
        );
        assert_eq!(error, Err(Skip::ParentMissing(77)));
    }

    #[test]
    fn inverse_restores_state() {
        let mut state = base();
        let before = state.hash();
        let ops = [
            Op::set(3, Field::Name, Value::string("Crate")),
            Op::Move {
                id: 3,
                parent: Some(1),
            },
            Op::Delete { id: 2 },
            Op::Create {
                records: vec![Record::new(10, "Folder", Some(1))],
            },
            Op::Json {
                doc: "settings.json".into(),
                path: vec!["a".into()],
                value: Some(Value::parse("1").unwrap()),
            },
        ];
        let mut undo = Vec::new();
        for op in &ops {
            let changes = apply(&mut state, op).unwrap();
            undo.push(inverse(&changes));
        }
        for ops in undo.iter().rev() {
            for op in ops {
                apply(&mut state, op).unwrap();
            }
        }
        apply(
            &mut state,
            &Op::Json {
                doc: "settings.json".into(),
                path: vec![],
                value: None,
            },
        )
        .unwrap();
        assert_eq!(state.hash(), before);
    }

    #[test]
    fn region_on_missing_owner_is_skipped() {
        let mut state = base();
        let op = Op::Region {
            region: RegionKey {
                owner: 99,
                kind: "terrain".into(),
                key: "0,0,0".into(),
            },
            delta: vec![1],
        };
        assert_eq!(apply(&mut state, &op), Err(Skip::Missing(99)));
    }

    #[test]
    fn inverse_restores_removed_component_properties() {
        let mut state = base();
        let component = Field::Component("@Renderable".into());
        let colour = Field::ComponentProperty("@Renderable".into(), "Color".into());
        apply(
            &mut state,
            &Op::set(3, component.clone(), Value::parse("{}").unwrap()),
        )
        .unwrap();
        apply(
            &mut state,
            &Op::set(3, colour.clone(), Value::parse("[1,0,0]").unwrap()),
        )
        .unwrap();
        let before = state.clone();
        let changes = apply(
            &mut state,
            &Op::Set {
                id: 3,
                field: component,
                value: None,
            },
        )
        .unwrap();
        assert!(state.field(3, &colour).is_none());
        for op in inverse(&changes) {
            apply(&mut state, &op).unwrap();
        }
        assert_eq!(state.hash(), before.hash());
    }

    #[test]
    fn move_order_allows_parent_child_swap() {
        let mut state = base();
        let mut ops = vec![
            Op::Move {
                id: 2,
                parent: Some(3),
            },
            Op::set(2, Field::Name, Value::string("n")),
            Op::Move {
                id: 3,
                parent: Some(1),
            },
        ];
        order_moves(&state, &mut ops);
        for op in &ops {
            apply(&mut state, op).unwrap_or_else(|skip| panic!("{op:?}: {skip}"));
        }
        assert_eq!(state.record(2).unwrap().parent, Some(3));
        assert_eq!(state.record(3).unwrap().parent, Some(1));
        assert_eq!(ops[1], Op::set(2, Field::Name, Value::string("n")));
    }
}
