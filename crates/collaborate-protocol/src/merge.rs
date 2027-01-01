use std::collections::BTreeSet;

use crate::model::{DocKey, Field, RecordId, RegionKey, State};
use crate::op::Op;
use crate::restore::text_op;
use crate::value::Value;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeKey {
    Created(RecordId),
    Deleted(RecordId),
    Moved(RecordId),
    Field(RecordId, Field),
    Text(DocKey),
    Json(String),
    File(String),
    Regions { owner: RecordId, kind: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub key: ChangeKey,
    pub clash: bool,
}

pub fn changes(base: &State, branch: &State, parent: &State) -> Vec<Change> {
    let mut out = Vec::new();
    let differs = |a: &State, b: &State, id: RecordId, field: &Field| {
        a.field(id, field) != b.field(id, field)
    };
    let parent_touched = |id: RecordId| {
        base.subtree(id)
            .into_iter()
            .any(|each| match (base.record(each), parent.record(each)) {
                (Some(then), Some(now)) => then != now,
                _ => true,
            })
    };
    for record in branch.records_parents_first() {
        if base.contains(record.id) {
            continue;
        }
        let top = record.parent.is_none_or(|up| base.contains(up));
        if top && !parent.contains(record.id) {
            out.push(Change {
                key: ChangeKey::Created(record.id),
                clash: record.parent.is_some_and(|up| !parent.contains(up)),
            });
        }
    }
    for record in base.records_parents_first() {
        let id = record.id;
        let Some(now) = branch.record(id) else {
            if record.parent.is_none_or(|up| branch.contains(up)) && parent.contains(id) {
                out.push(Change {
                    key: ChangeKey::Deleted(id),
                    clash: parent_touched(id),
                });
            }
            continue;
        };
        if now.parent != record.parent
            && parent
                .record(id)
                .is_none_or(|theirs| theirs.parent != now.parent)
        {
            out.push(Change {
                key: ChangeKey::Moved(id),
                clash: parent
                    .record(id)
                    .is_none_or(|theirs| theirs.parent != record.parent),
            });
        }
        let fields: BTreeSet<&Field> = record.fields.keys().chain(now.fields.keys()).collect();
        for field in fields {
            if differs(base, branch, id, field)
                && !(parent.contains(id) && !differs(parent, branch, id, field))
            {
                out.push(Change {
                    key: ChangeKey::Field(id, field.clone()),
                    clash: !parent.contains(id) || differs(base, parent, id, field),
                });
            }
        }
    }
    let mut keys: BTreeSet<DocKey> = base.texts().map(|(key, _)| key.clone()).collect();
    keys.extend(branch.texts().map(|(key, _)| key.clone()));
    let text = |state: &State, key: &DocKey| state.text(key).map(|doc| doc.text());
    for key in keys {
        if let DocKey::Script(id) = &key
            && !base.contains(*id)
        {
            continue;
        }
        if text(base, &key) != text(branch, &key) && text(parent, &key) != text(branch, &key) {
            out.push(Change {
                clash: text(base, &key) != text(parent, &key),
                key: ChangeKey::Text(key),
            });
        }
    }
    let mut docs: BTreeSet<String> = base.json_docs().map(|(doc, _)| doc.clone()).collect();
    docs.extend(branch.json_docs().map(|(doc, _)| doc.clone()));
    for doc in docs {
        if base.json(&doc) != branch.json(&doc) && parent.json(&doc) != branch.json(&doc) {
            out.push(Change {
                clash: base.json(&doc) != parent.json(&doc),
                key: ChangeKey::Json(doc),
            });
        }
    }
    let mut regions: BTreeSet<&RegionKey> = base.regions().map(|(key, _)| key).collect();
    regions.extend(branch.regions().map(|(key, _)| key));
    let mut owners: Vec<(RecordId, String, bool)> = Vec::new();
    for key in regions {
        if !base.contains(key.owner)
            || base.region(key) == branch.region(key)
            || parent.region(key) == branch.region(key)
        {
            continue;
        }
        let clash = base.region(key) != parent.region(key);
        match owners
            .iter_mut()
            .find(|(owner, kind, _)| *owner == key.owner && *kind == key.kind)
        {
            Some(found) => found.2 |= clash,
            None => owners.push((key.owner, key.kind.clone(), clash)),
        }
    }
    for (owner, kind, clash) in owners {
        out.push(Change {
            key: ChangeKey::Regions { owner, kind },
            clash,
        });
    }
    let mut paths: BTreeSet<String> = base.files().map(|(path, _)| path.clone()).collect();
    paths.extend(branch.files().map(|(path, _)| path.clone()));
    for path in paths {
        if base.file(&path) != branch.file(&path) && parent.file(&path) != branch.file(&path) {
            out.push(Change {
                clash: base.file(&path) != parent.file(&path),
                key: ChangeKey::File(path),
            });
        }
    }
    out
}

pub fn merge_ops(
    parent: &State,
    branch: &State,
    accepted: &[ChangeKey],
    deltas: &[(RegionKey, Vec<u8>)],
    client: u64,
) -> Vec<Op> {
    let mut creates = Vec::new();
    let mut cells: Vec<(RecordId, Option<&str>)> = Vec::new();
    let mut edits = Vec::new();
    let mut deletes = Vec::new();
    for key in accepted {
        match key {
            ChangeKey::Created(id) => {
                if parent.contains(*id) || !branch.contains(*id) {
                    continue;
                }
                let subtree: Vec<RecordId> = branch
                    .subtree(*id)
                    .into_iter()
                    .filter(|each| !parent.contains(*each))
                    .collect();
                let mut records: Vec<_> = subtree
                    .iter()
                    .filter_map(|each| branch.record(*each).map(|record| (**record).clone()))
                    .collect();
                if let Some(first) = records.first_mut()
                    && first.parent.is_some_and(|up| !parent.contains(up))
                {
                    first.parent = None;
                }
                creates.push(Op::Create { records });
                for each in subtree {
                    text_op(parent, branch, &DocKey::Script(each), client, &mut edits);
                    cells.push((each, None));
                }
            }
            ChangeKey::Deleted(id) => {
                if parent.contains(*id) {
                    deletes.push(Op::Delete { id: *id });
                }
            }
            ChangeKey::Moved(id) => {
                let target = branch.record(*id).and_then(|record| record.parent);
                if parent.contains(*id)
                    && target.is_none_or(|up| {
                        parent.contains(up) || branch_new(parent, branch, up, accepted)
                    })
                {
                    edits.push(Op::Move {
                        id: *id,
                        parent: target,
                    });
                }
            }
            ChangeKey::Field(id, field) => {
                if parent.contains(*id) {
                    edits.push(Op::Set {
                        id: *id,
                        field: field.clone(),
                        value: branch.field(*id, field).cloned(),
                    });
                }
            }
            ChangeKey::Text(key) => text_op(parent, branch, key, client, &mut edits),
            ChangeKey::Json(doc) => edits.push(Op::Json {
                doc: doc.clone(),
                path: Vec::new(),
                value: branch.json(doc).map(|then| Value::json(then.root())),
            }),
            ChangeKey::File(path) => edits.push(Op::File {
                path: path.clone(),
                entry: branch.file(path).cloned(),
            }),
            ChangeKey::Regions { owner, kind } => {
                if parent.contains(*owner) {
                    cells.push((*owner, Some(kind)));
                }
            }
        }
    }
    for (region, delta) in deltas {
        let taken = cells.iter().any(|(owner, kind)| {
            *owner == region.owner && kind.is_none_or(|kind| kind == region.kind)
        });
        if taken {
            edits.push(Op::Region {
                region: region.clone(),
                delta: delta.clone(),
            });
        }
    }
    creates.extend(edits);
    crate::op::order_moves(parent, &mut creates);
    creates.extend(deletes);
    creates
}

fn branch_new(parent: &State, branch: &State, id: RecordId, accepted: &[ChangeKey]) -> bool {
    !parent.contains(id)
        && branch
            .ancestors(id)
            .into_iter()
            .chain([id])
            .any(|each| accepted.contains(&ChangeKey::Created(each)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FileEntry, Record};
    use crate::op::apply;
    use crate::text::TextDoc;

    fn record(id: RecordId, parent: Option<RecordId>, class: &str, name: &str) -> Record {
        Record::new(id, class, parent).with(Field::Name, Value::string(name))
    }

    fn run(state: &mut State, ops: &[Op]) {
        for op in ops {
            apply(state, op).unwrap_or_else(|skip| panic!("{op:?} skipped: {skip}"));
        }
    }

    fn set_text(state: &mut State, key: DocKey, text: &str) {
        let doc = state.text(&key).cloned().unwrap_or_else(|| TextDoc::new(9));
        let update = doc.set_text(text, "test");
        run(
            state,
            &[Op::Text {
                doc: key,
                update: Some(update),
            }],
        );
    }

    fn name(state: &State, id: RecordId) -> Option<String> {
        state
            .field(id, &Field::Name)
            .and_then(|value| value.as_string())
    }

    fn base() -> State {
        let mut state = State::new(1);
        run(
            &mut state,
            &[Op::Create {
                records: vec![
                    record(1, None, "World", "World"),
                    record(2, Some(1), "Object", "Crate"),
                    record(3, Some(1), "Object", "Tree"),
                    record(4, Some(1), "Object", "Lamp"),
                    record(5, Some(1), "Script", "Rules"),
                ],
            }],
        );
        set_text(&mut state, DocKey::Script(5), "local a = 1\n");
        run(
            &mut state,
            &[Op::Json {
                doc: "settings.json".into(),
                path: Vec::new(),
                value: Some(Value::json(&serde_json::json!({ "gravity": 9.8 }))),
            }],
        );
        state
    }

    #[test]
    fn branch_changes_include_parent_conflicts() {
        let base = base();
        let mut branch = super::tests::base();
        run(
            &mut branch,
            &[
                Op::set(2, Field::Name, Value::string("Barrel")),
                Op::set(4, Field::Name, Value::string("Torch")),
                Op::Create {
                    records: vec![
                        record(6, Some(1), "Object", "Barn"),
                        record(7, Some(6), "Script", "Door"),
                    ],
                },
                Op::Delete { id: 3 },
                Op::Move {
                    id: 4,
                    parent: Some(6),
                },
                Op::File {
                    path: "art/barn.png".into(),
                    entry: Some(FileEntry {
                        blob: "ab".repeat(32),
                        size: 3,
                    }),
                },
            ],
        );
        set_text(&mut branch, DocKey::Script(7), "open()\n");
        set_text(&mut branch, DocKey::Script(5), "local a = 2\n");
        let mut parent = super::tests::base();
        run(
            &mut parent,
            &[
                Op::set(2, Field::Name, Value::string("Box")),
                Op::set(3, Field::Name, Value::string("Oak")),
            ],
        );

        let found = changes(&base, &branch, &parent);
        let keys: Vec<(ChangeKey, bool)> = found
            .iter()
            .map(|change| (change.key.clone(), change.clash))
            .collect();
        assert_eq!(
            keys,
            vec![
                (ChangeKey::Created(6), false),
                (ChangeKey::Field(2, Field::Name), true),
                (ChangeKey::Deleted(3), true),
                (ChangeKey::Moved(4), false),
                (ChangeKey::Field(4, Field::Name), false),
                (ChangeKey::Text(DocKey::Script(5)), false),
                (ChangeKey::File("art/barn.png".into()), false),
            ]
        );

        let accepted: Vec<ChangeKey> = found
            .into_iter()
            .map(|change| change.key)
            .filter(|key| *key != ChangeKey::Field(2, Field::Name))
            .collect();
        let ops = merge_ops(&parent, &branch, &accepted, &[], 3);
        let mut merged = parent;
        run(&mut merged, &ops);
        assert_eq!(name(&merged, 2).as_deref(), Some("Box"));
        assert!(
            !merged.contains(3),
            "the deletion taken, over the parent's rename"
        );
        assert_eq!(name(&merged, 6).as_deref(), Some("Barn"));
        assert_eq!(merged.record(7).and_then(|record| record.parent), Some(6));
        assert_eq!(
            merged
                .text(&DocKey::Script(7))
                .map(|doc| doc.text())
                .as_deref(),
            Some("open()\n")
        );
        assert_eq!(
            merged
                .text(&DocKey::Script(5))
                .map(|doc| doc.text())
                .as_deref(),
            Some("local a = 2\n")
        );
        assert_eq!(
            (
                name(&merged, 4).as_deref(),
                merged.record(4).and_then(|record| record.parent)
            ),
            (Some("Torch"), Some(6))
        );
        assert_eq!(merged.file("art/barn.png").map(|entry| entry.size), Some(3));
    }

    #[test]
    fn partial_merge_review_lists_skipped_changes() {
        let base = base();
        let mut branch = super::tests::base();
        run(
            &mut branch,
            &[
                Op::set(2, Field::Name, Value::string("Barrel")),
                Op::Delete { id: 3 },
            ],
        );
        let mut parent = super::tests::base();
        let ops = merge_ops(&parent, &branch, &[ChangeKey::Deleted(3)], &[], 3);
        run(&mut parent, &ops);
        let keys: Vec<ChangeKey> = changes(&base, &branch, &parent)
            .into_iter()
            .map(|change| change.key)
            .collect();
        assert_eq!(keys, vec![ChangeKey::Field(2, Field::Name)]);
    }

    #[test]
    fn merge_without_selected_changes_is_empty() {
        let base = base();
        let mut branch = base.clone();
        run(
            &mut branch,
            &[
                Op::set(2, Field::Name, Value::string("Barrel")),
                Op::Delete { id: 3 },
            ],
        );
        assert!(merge_ops(&base, &branch, &[], &[], 3).is_empty());
        assert_eq!(
            changes(&base, &base, &base),
            Vec::new(),
            "an untouched branch has no changes"
        );
    }

    #[test]
    fn merge_skips_edits_to_deleted_parent_items() {
        let base = base();
        let mut branch = base.clone();
        run(
            &mut branch,
            &[Op::set(2, Field::Name, Value::string("Barrel"))],
        );
        let mut parent = base.clone();
        run(&mut parent, &[Op::Delete { id: 2 }]);
        let found = changes(&base, &branch, &parent);
        assert_eq!(
            found,
            vec![Change {
                key: ChangeKey::Field(2, Field::Name),
                clash: true
            }]
        );
        assert!(
            merge_ops(
                &parent,
                &branch,
                &[ChangeKey::Field(2, Field::Name)],
                &[],
                3
            )
            .is_empty()
        );
    }

    #[test]
    fn terrain_strokes_merge_as_deltas() {
        let terrain = |id: RecordId, key: &str| RegionKey {
            owner: id,
            kind: "terrain".into(),
            key: key.into(),
        };
        let stroke = |state: &mut State, region: RegionKey, delta: &[u8]| {
            run(
                state,
                &[Op::Region {
                    region,
                    delta: delta.to_vec(),
                }],
            );
        };
        let mut base = base();
        stroke(&mut base, terrain(2, "0,0,0"), b"hill");
        let mut branch = base.clone();
        let mut parent = base.clone();
        stroke(&mut branch, terrain(2, "0,0,0"), b"dig");
        stroke(&mut branch, terrain(2, "1,0,0"), b"ridge");
        run(
            &mut branch,
            &[Op::Create {
                records: vec![record(8, Some(1), "Terrain", "Island")],
            }],
        );
        stroke(&mut branch, terrain(8, "0,0,0"), b"beach");
        stroke(&mut parent, terrain(2, "1,0,0"), b"path");
        let deltas = vec![
            (terrain(2, "0,0,0"), b"dig".to_vec()),
            (terrain(2, "1,0,0"), b"ridge".to_vec()),
            (terrain(8, "0,0,0"), b"beach".to_vec()),
        ];

        let found = changes(&base, &branch, &parent);
        assert_eq!(
            found,
            vec![
                Change {
                    key: ChangeKey::Created(8),
                    clash: false
                },
                Change {
                    key: ChangeKey::Regions {
                        owner: 2,
                        kind: "terrain".into()
                    },
                    clash: true
                },
            ]
        );
        let ops = merge_ops(&parent, &branch, &[ChangeKey::Created(8)], &deltas, 3);
        let regions: Vec<&[u8]> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Region { delta, .. } => Some(delta.as_slice()),
                _ => None,
            })
            .collect();
        assert_eq!(
            regions,
            vec![b"beach".as_slice()],
            "only the new island's cells, not the skipped terrain's"
        );
        let all = merge_ops(
            &parent,
            &branch,
            &found
                .iter()
                .map(|change| change.key.clone())
                .collect::<Vec<_>>(),
            &deltas,
            3,
        );
        let mut merged = parent.clone();
        run(&mut merged, &all);
        let mut expected = base.clone();
        stroke(&mut expected, terrain(2, "1,0,0"), b"path");
        stroke(&mut expected, terrain(2, "0,0,0"), b"dig");
        stroke(&mut expected, terrain(2, "1,0,0"), b"ridge");
        assert_eq!(
            merged.region(&terrain(2, "1,0,0")),
            expected.region(&terrain(2, "1,0,0"))
        );
        assert_eq!(
            merged.region(&terrain(2, "0,0,0")),
            expected.region(&terrain(2, "0,0,0"))
        );
        assert_eq!(
            merged.region(&terrain(8, "0,0,0")),
            branch.region(&terrain(8, "0,0,0"))
        );
    }

    #[test]
    fn parent_and_child_swapped_on_branch_merge() {
        let mut base = State::new(1);
        run(
            &mut base,
            &[Op::Create {
                records: vec![
                    record(1, None, "World", "World"),
                    record(9, Some(1), "Folder", "Outer"),
                    record(4, Some(9), "Folder", "Inner"),
                ],
            }],
        );
        let mut branch = base.clone();
        run(
            &mut branch,
            &[
                Op::Move {
                    id: 4,
                    parent: Some(1),
                },
                Op::Move {
                    id: 9,
                    parent: Some(4),
                },
            ],
        );
        let accepted: Vec<ChangeKey> = changes(&base, &branch, &base)
            .into_iter()
            .map(|change| change.key)
            .collect();
        let mut parent = base.clone();
        run(&mut parent, &merge_ops(&base, &branch, &accepted, &[], 2));
        assert_eq!(parent.hash(), branch.hash());
    }
}
