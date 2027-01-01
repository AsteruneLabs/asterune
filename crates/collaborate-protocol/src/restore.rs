use std::collections::BTreeSet;

use crate::model::{Record, RecordId, State};
use crate::op::Op;
use crate::text::TextDoc;
use crate::value::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Everything,
    Records(Vec<RecordId>),
}

pub fn restore_ops(present: &State, past: &State, scope: &Scope, client: u64) -> Vec<Op> {
    let mut ops = Vec::new();
    let wanted: Option<BTreeSet<RecordId>> = match scope {
        Scope::Everything => None,
        Scope::Records(roots) => {
            let mut all = BTreeSet::new();
            for root in roots {
                all.extend(past.subtree(*root));
                all.extend(present.subtree(*root));
            }
            Some(all)
        }
    };
    let within = |id: RecordId| wanted.as_ref().is_none_or(|set| set.contains(&id));

    let missing: Vec<&std::sync::Arc<Record>> = past
        .records_parents_first()
        .iter()
        .filter(|record| within(record.id) && !present.contains(record.id))
        .map(|record| past.record(record.id).expect("listed"))
        .collect();
    let missing_ids: BTreeSet<RecordId> = missing.iter().map(|record| record.id).collect();
    let mut made = BTreeSet::new();
    for record in &missing {
        if made.contains(&record.id) {
            continue;
        }
        if record
            .parent
            .is_some_and(|parent| missing_ids.contains(&parent))
        {
            continue;
        }
        let mut subtree: Vec<Record> = Vec::new();
        for id in past.subtree(record.id) {
            if missing_ids.contains(&id) && within(id) {
                made.insert(id);
                subtree.push((**past.record(id).expect("in the past")).clone());
            }
        }
        if let Some(first) = subtree.first_mut()
            && first
                .parent
                .is_some_and(|parent| !present.contains(parent) && !missing_ids.contains(&parent))
        {
            first.parent = None;
        }
        ops.push(Op::Create { records: subtree });
    }

    for record in past.records() {
        if !within(record.id) {
            continue;
        }
        let Some(now) = present.record(record.id) else {
            continue;
        };
        if now == record {
            continue;
        }
        if now.parent != record.parent
            && record
                .parent
                .is_none_or(|parent| present.contains(parent) || missing_ids.contains(&parent))
        {
            ops.push(Op::Move {
                id: record.id,
                parent: record.parent,
            });
        }
        for (field, value) in &record.fields {
            if now.fields.get(field) != Some(value) {
                ops.push(Op::set(record.id, field.clone(), value.clone()));
            }
        }
        for field in now.fields.keys() {
            if !record.fields.contains_key(field) {
                ops.push(Op::Set {
                    id: record.id,
                    field: field.clone(),
                    value: None,
                });
            }
        }
    }

    crate::op::order_moves(present, &mut ops);

    for record in present.records() {
        if !within(record.id) || past.contains(record.id) {
            continue;
        }
        let parent_new = record.parent.is_some_and(|parent| {
            !past.contains(parent) && within(parent) && present.contains(parent)
        });
        if !parent_new {
            ops.push(Op::Delete { id: record.id });
        }
    }

    if wanted.is_some() {
        for id in made.iter().chain(
            past.records()
                .map(|record| &record.id)
                .filter(|id| within(**id)),
        ) {
            let key = crate::DocKey::Script(*id);
            text_op(present, past, &key, client, &mut ops);
        }
        dedup_text(&mut ops);
        return ops;
    }

    let mut docs: BTreeSet<String> = past.json_docs().map(|(doc, _)| doc.clone()).collect();
    docs.extend(present.json_docs().map(|(doc, _)| doc.clone()));
    for doc in docs {
        match (past.json(&doc), present.json(&doc)) {
            (Some(then), now) if now != Some(then) => ops.push(Op::Json {
                doc,
                path: Vec::new(),
                value: Some(Value::json(then.root())),
            }),
            (None, Some(_)) => ops.push(Op::Json {
                doc,
                path: Vec::new(),
                value: None,
            }),
            _ => {}
        }
    }

    let mut keys: BTreeSet<crate::DocKey> = past.texts().map(|(key, _)| key.clone()).collect();
    keys.extend(present.texts().map(|(key, _)| key.clone()));
    for key in keys {
        text_op(present, past, &key, client, &mut ops);
    }

    let mut paths: BTreeSet<String> = past.files().map(|(path, _)| path.clone()).collect();
    paths.extend(present.files().map(|(path, _)| path.clone()));
    for path in paths {
        let (then, now) = (past.file(&path), present.file(&path));
        if then != now {
            ops.push(Op::File {
                path,
                entry: then.cloned(),
            });
        }
    }
    ops
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Revert {
    pub ops: Vec<Op>,
    pub kept: Vec<String>,
}

pub fn revert_ops(before: &State, after: &State, present: &State, client: u64) -> Revert {
    let mut out = Revert::default();
    let label = |id: RecordId| {
        present
            .record(id)
            .or_else(|| after.record(id))
            .or_else(|| before.record(id))
            .map_or_else(|| format!("{id:x}"), |record| record.name())
    };

    let gone: BTreeSet<RecordId> = before
        .records()
        .filter(|record| !after.contains(record.id) && !present.contains(record.id))
        .map(|record| record.id)
        .collect();
    let mut made = BTreeSet::new();
    for record in before.records_parents_first() {
        if !gone.contains(&record.id) || made.contains(&record.id) {
            continue;
        }
        if record.parent.is_some_and(|parent| gone.contains(&parent)) {
            continue;
        }
        let mut subtree = Vec::new();
        for id in before.subtree(record.id) {
            if gone.contains(&id) {
                made.insert(id);
                subtree.push((**before.record(id).expect("in before")).clone());
            }
        }
        if let Some(first) = subtree.first_mut()
            && first.parent.is_some_and(|parent| !present.contains(parent))
        {
            first.parent = None;
        }
        out.ops.push(Op::Create { records: subtree });
    }
    for id in &made {
        text_op(
            present,
            before,
            &crate::DocKey::Script(*id),
            client,
            &mut out.ops,
        );
    }

    for record in after.records() {
        if before.contains(record.id) {
            continue;
        }
        let Some(now) = present.record(record.id) else {
            continue;
        };
        let parent_new = record
            .parent
            .is_some_and(|parent| !before.contains(parent) && after.contains(parent));
        if parent_new {
            continue;
        }
        let untouched = after.subtree(record.id).iter().all(|id| {
            present.record(*id) == after.record(*id)
                && after.text(&crate::DocKey::Script(*id)).map(TextDoc::text)
                    == present.text(&crate::DocKey::Script(*id)).map(TextDoc::text)
        }) && present.subtree(record.id).len() == after.subtree(record.id).len();
        if untouched {
            out.ops.push(Op::Delete { id: record.id });
        } else {
            out.kept.push(format!("{} (edited since)", now.name()));
        }
    }

    for then in before.records() {
        let (Some(changed), Some(now)) = (after.record(then.id), present.record(then.id)) else {
            continue;
        };
        if changed == then {
            continue;
        }
        if then.parent != changed.parent {
            if now.parent != changed.parent {
                out.kept.push(format!("{} place", label(then.id)));
            } else if then.parent.is_none_or(|parent| present.contains(parent)) {
                out.ops.push(Op::Move {
                    id: then.id,
                    parent: then.parent,
                });
            }
        }
        let mut fields: BTreeSet<&crate::Field> = then.fields.keys().collect();
        fields.extend(changed.fields.keys());
        for field in fields {
            let (old, new) = (then.fields.get(field), changed.fields.get(field));
            if old == new {
                continue;
            }
            if now.fields.get(field) != new {
                out.kept.push(format!("{} {field}", label(then.id)));
                continue;
            }
            out.ops.push(Op::Set {
                id: then.id,
                field: field.clone(),
                value: old.cloned(),
            });
        }
    }

    crate::op::order_moves(present, &mut out.ops);

    let mut docs: BTreeSet<&String> = before.json_docs().map(|(doc, _)| doc).collect();
    docs.extend(after.json_docs().map(|(doc, _)| doc));
    for doc in docs {
        let root = |state: &State| state.json(doc).map(|json| json.root().clone());
        revert_json(
            doc,
            &mut Vec::new(),
            root(before).as_ref(),
            root(after).as_ref(),
            root(present).as_ref(),
            &mut out,
        );
    }

    let mut keys: BTreeSet<&crate::DocKey> = before.texts().map(|(key, _)| key).collect();
    keys.extend(after.texts().map(|(key, _)| key));
    for key in keys {
        if let crate::DocKey::Script(id) = key
            && (made.contains(id) || !present.contains(*id))
        {
            continue;
        }
        revert_text(key, before, after, present, client, &label, &mut out);
    }

    let mut paths: BTreeSet<&String> = before.files().map(|(path, _)| path).collect();
    paths.extend(after.files().map(|(path, _)| path));
    for path in paths {
        let (old, new, now) = (before.file(path), after.file(path), present.file(path));
        if old == new {
            continue;
        }
        if now != new {
            out.kept.push(path.clone());
            continue;
        }
        out.ops.push(Op::File {
            path: path.clone(),
            entry: old.cloned(),
        });
    }
    out
}

fn revert_json(
    doc: &str,
    path: &mut Vec<String>,
    old: Option<&serde_json::Value>,
    new: Option<&serde_json::Value>,
    now: Option<&serde_json::Value>,
    out: &mut Revert,
) {
    if old == new {
        return;
    }
    if now == new {
        out.ops.push(Op::Json {
            doc: doc.to_owned(),
            path: path.clone(),
            value: old.map(Value::json),
        });
        return;
    }
    if let (
        Some(serde_json::Value::Object(old)),
        Some(serde_json::Value::Object(new)),
        Some(serde_json::Value::Object(now)),
    ) = (old, new, now)
    {
        let mut keys: BTreeSet<&String> = old.keys().collect();
        keys.extend(new.keys());
        for key in keys {
            path.push(key.clone());
            revert_json(doc, path, old.get(key), new.get(key), now.get(key), out);
            path.pop();
        }
        return;
    }
    let mut what = doc.to_owned();
    for key in path.iter() {
        what.push(' ');
        what.push_str(key);
    }
    out.kept.push(what);
}

fn revert_text(
    key: &crate::DocKey,
    before: &State,
    after: &State,
    present: &State,
    client: u64,
    label: &dyn Fn(RecordId) -> String,
    out: &mut Revert,
) {
    let old = before.text(key).map(TextDoc::text).unwrap_or_default();
    let (Some(changed), Some(now)) = (after.text(key), present.text(key)) else {
        return;
    };
    let new = changed.text();
    if old == new {
        return;
    }
    let what = || match key {
        crate::DocKey::Script(id) => label(*id),
        crate::DocKey::File(path) => path.clone(),
    };
    let Ok(copy) = TextDoc::from_updates(client, [now.encode().as_slice()]) else {
        return;
    };
    let mut found = Vec::new();
    let mut kept = 0;
    for splice in crate::text::line_splices(&new, &old) {
        let start = changed.anchor(splice.at, true);
        let end = changed.anchor(splice.at + splice.removed, false);
        let place = start
            .zip(end)
            .and_then(|(start, end)| Some((copy.resolve(&start)?, copy.resolve(&end)?)));
        let same = |from: u32, to: u32| {
            to - from == splice.removed
                && (0..splice.removed.max(1)).all(|offset| {
                    copy.anchor(from + offset, true) == changed.anchor(splice.at + offset, true)
                })
        };
        match place {
            Some((from, to)) if from <= to && same(from, to) => {
                found.push(crate::text::Splice {
                    at: from,
                    removed: to - from,
                    inserted: splice.inserted,
                });
            }
            _ => kept += 1,
        }
    }
    if kept > 0 {
        out.kept.push(format!("{} text", what()));
    }
    if found.is_empty() {
        return;
    }
    let vector = copy.state_vector();
    found.sort_by_key(|splice| std::cmp::Reverse(splice.at));
    for splice in &found {
        copy.splice(splice, "revert");
    }
    if let Ok(update) = copy.updates_since_encoded(&vector) {
        out.ops.push(Op::Text {
            doc: key.clone(),
            update: Some(update),
        });
    }
}

pub(crate) fn text_op(
    present: &State,
    past: &State,
    key: &crate::DocKey,
    client: u64,
    ops: &mut Vec<Op>,
) {
    let then = past.text(key).map(|text| text.text());
    let now = present.text(key);
    match (then, now) {
        (Some(then), Some(now)) if now.text() != then => {
            let Ok(copy) = crate::TextDoc::from_updates(client, [now.encode().as_slice()]) else {
                return;
            };
            ops.push(Op::Text {
                doc: key.clone(),
                update: Some(copy.set_text(&then, "restore")),
            });
        }
        (Some(then), None) => {
            let doc = crate::TextDoc::new(client);
            ops.push(Op::Text {
                doc: key.clone(),
                update: Some(doc.set_text(&then, "restore")),
            });
        }
        (None, Some(_)) if !matches!(key, crate::DocKey::Script(_)) => {
            ops.push(Op::Text {
                doc: key.clone(),
                update: None,
            });
        }
        _ => {}
    }
}

fn dedup_text(ops: &mut Vec<Op>) {
    let mut seen = BTreeSet::new();
    ops.retain(|op| match op {
        Op::Text { doc, .. } => seen.insert(doc.clone()),
        _ => true,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocKey, Field, FileEntry};
    use crate::op::apply;

    fn record(id: RecordId, parent: Option<RecordId>, name: &str) -> Record {
        Record::new(id, "Object", parent).with(Field::Name, Value::string(name))
    }

    fn run(state: &mut State, ops: &[Op]) {
        for op in ops {
            apply(state, op).unwrap_or_else(|skip| panic!("{op:?} skipped: {skip}"));
        }
    }

    fn then_and_now() -> (State, State) {
        let mut past = State::new(1);
        run(
            &mut past,
            &[
                Op::Create {
                    records: vec![
                        record(1, None, "Lobby"),
                        record(2, Some(1), "Crate"),
                        record(3, Some(2), "Lid"),
                    ],
                },
                Op::Create {
                    records: vec![record(4, None, "Arena")],
                },
                Op::Create {
                    records: vec![
                        Record::new(5, "Script", Some(1)).with(Field::Name, Value::string("Rules")),
                    ],
                },
                Op::Json {
                    doc: "settings.json".into(),
                    path: vec!["gravity".into()],
                    value: Some(Value::json(&serde_json::json!(9.8))),
                },
                Op::File {
                    path: "assets/a.png".into(),
                    entry: Some(FileEntry {
                        blob: "aa".into(),
                        size: 3,
                    }),
                },
            ],
        );
        let script = TextDoc::new(1);
        let update = script.set_text("local a = 1\n", "me");
        run(
            &mut past,
            &[Op::Text {
                doc: DocKey::Script(5),
                update: Some(update),
            }],
        );

        let mut present = past.clone().with_text_client(2);
        let typed = present
            .text(&DocKey::Script(5))
            .unwrap()
            .set_text("local a = 2\n", "them");
        run(
            &mut present,
            &[
                Op::set(4, Field::Name, Value::string("Stadium")),
                Op::Delete { id: 2 },
                Op::Create {
                    records: vec![record(6, Some(1), "Tree")],
                },
                Op::Move {
                    id: 5,
                    parent: Some(4),
                },
                Op::Text {
                    doc: DocKey::Script(5),
                    update: Some(typed),
                },
                Op::Json {
                    doc: "settings.json".into(),
                    path: vec!["gravity".into()],
                    value: Some(Value::json(&serde_json::json!(3.0))),
                },
                Op::File {
                    path: "assets/b.png".into(),
                    entry: Some(FileEntry {
                        blob: "bb".into(),
                        size: 3,
                    }),
                },
            ],
        );
        (past, present)
    }

    #[test]
    fn whole_restore_matches_past() {
        let (past, mut present) = then_and_now();
        let ops = restore_ops(&present, &past, &Scope::Everything, 9);
        run(&mut present, &ops);
        assert_eq!(present.hash(), past.hash(), "the same state again");
        assert_eq!(
            present.record(3).unwrap().parent,
            Some(2),
            "the Lid back under the Crate"
        );
    }

    #[test]
    fn object_restore_preserves_other_objects() {
        let (past, mut present) = then_and_now();
        let ops = restore_ops(&present, &past, &Scope::Records(vec![2]), 9);
        run(&mut present, &ops);
        assert!(
            present.contains(2) && present.contains(3),
            "the Crate and its Lid are back"
        );
        assert_eq!(
            present.record(4).unwrap().name(),
            "Stadium",
            "other edits stay"
        );
        assert!(present.contains(6), "the Tree stays");
        assert_eq!(
            present.text(&DocKey::Script(5)).unwrap().text(),
            "local a = 2\n"
        );
    }

    #[test]
    fn script_restore_recovers_text_and_location() {
        let (past, mut present) = then_and_now();
        let ops = restore_ops(&present, &past, &Scope::Records(vec![5]), 9);
        run(&mut present, &ops);
        assert_eq!(
            present.text(&DocKey::Script(5)).unwrap().text(),
            "local a = 1\n"
        );
        assert_eq!(present.record(5).unwrap().parent, Some(1), "moved back");
        assert!(present.contains(6), "nothing else changed");
    }

    fn change_and_later_work() -> (State, State, State) {
        let mut before = State::new(1);
        run(
            &mut before,
            &[
                Op::Create {
                    records: vec![record(1, None, "Lobby"), record(2, Some(1), "Door")],
                },
                Op::Create {
                    records: vec![Record::new(5, "Script", Some(1))],
                },
                Op::Json {
                    doc: "settings.json".into(),
                    path: vec!["gravity".into()],
                    value: Some(Value::json(&serde_json::json!(9.8))),
                },
            ],
        );
        let text = TextDoc::new(1).set_text("a\nb\nc\nd\n", "me");
        run(
            &mut before,
            &[Op::Text {
                doc: DocKey::Script(5),
                update: Some(text),
            }],
        );
        let mut after = before.clone().with_text_client(2);
        let typed = after
            .text(&DocKey::Script(5))
            .unwrap()
            .set_text("a\nB\nc\nD\n", "them");
        run(
            &mut after,
            &[
                Op::set(2, Field::Name, Value::string("Gate")),
                Op::set(1, Field::Name, Value::string("Hall")),
                Op::Create {
                    records: vec![record(6, Some(1), "Lamp")],
                },
                Op::Text {
                    doc: DocKey::Script(5),
                    update: Some(typed),
                },
                Op::Json {
                    doc: "settings.json".into(),
                    path: vec!["gravity".into()],
                    value: Some(Value::json(&serde_json::json!(3.0))),
                },
                Op::Json {
                    doc: "settings.json".into(),
                    path: vec!["wind".into()],
                    value: Some(Value::json(&serde_json::json!(1))),
                },
            ],
        );
        let mut present = after.clone().with_text_client(3);
        let later = present
            .text(&DocKey::Script(5))
            .unwrap()
            .set_text("top\na\nB\nc\nDD\n", "later");
        run(
            &mut present,
            &[
                Op::set(1, Field::Name, Value::string("Atrium")),
                Op::Text {
                    doc: DocKey::Script(5),
                    update: Some(later),
                },
                Op::Json {
                    doc: "settings.json".into(),
                    path: vec!["wind".into()],
                    value: Some(Value::json(&serde_json::json!(2))),
                },
            ],
        );
        (before, after, present)
    }

    #[test]
    fn revert_preserves_later_edits() {
        let (before, after, mut present) = change_and_later_work();
        let revert = revert_ops(&before, &after, &present, 9);
        run(&mut present, &revert.ops);
        assert_eq!(present.record(2).unwrap().name(), "Door", "rename undone");
        assert_eq!(
            present.record(1).unwrap().name(),
            "Atrium",
            "later rename kept"
        );
        assert!(!present.contains(6), "the Lamp it added is gone");
        assert_eq!(
            present.text(&DocKey::Script(5)).unwrap().text(),
            "top\na\nb\nc\nDD\n",
            "line b back, line d and the new top line kept"
        );
        let json = present.json("settings.json").unwrap().root().clone();
        assert_eq!(json, serde_json::json!({ "gravity": 9.8, "wind": 2 }));
        let mut kept = revert.kept.clone();
        kept.sort();
        assert_eq!(
            kept,
            vec!["Atrium name", "Script text", "settings.json wind"],
            "each thing edited since is named"
        );
    }

    #[test]
    fn revert_restores_deleted_items() {
        let (before, mut present) = then_and_now();
        let after = present.clone();
        let revert = revert_ops(&before, &after, &present, 9);
        run(&mut present, &revert.ops);
        assert!(revert.kept.is_empty(), "{:?}", revert.kept);
        assert!(
            present.contains(2) && present.contains(3),
            "Crate and Lid back"
        );
        assert_eq!(present.record(4).unwrap().name(), "Arena");
        assert_eq!(
            present.text(&DocKey::Script(5)).unwrap().text(),
            "local a = 1\n"
        );
    }

    #[test]
    fn restore_without_changes_emits_no_ops() {
        let (past, _) = then_and_now();
        assert!(restore_ops(&past, &past, &Scope::Everything, 9).is_empty());
    }

    #[test]
    fn restore_swaps_parent_and_child() {
        let make = |pairs: &[(RecordId, Option<RecordId>)]| {
            let mut state = State::new(1);
            for (id, parent) in pairs {
                crate::op::apply(
                    &mut state,
                    &Op::Create {
                        records: vec![Record::new(*id, "Folder", *parent)],
                    },
                )
                .unwrap();
            }
            state
        };
        let past = make(&[(1, None), (9, Some(1)), (4, Some(9))]);
        let mut present = make(&[(1, None), (4, Some(1)), (9, Some(4))]);
        for op in restore_ops(&present, &past, &Scope::Everything, 2) {
            crate::op::apply(&mut present, &op).unwrap_or_else(|skip| panic!("{op:?}: {skip}"));
        }
        assert_eq!(present.hash(), past.hash());
    }
}
