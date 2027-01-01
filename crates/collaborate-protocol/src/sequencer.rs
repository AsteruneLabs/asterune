use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::Author;
use crate::clash::{self, Clash, ClashKind, Key, Stamp};
use crate::model::State;
use crate::op::{self, Batch, Op, Skip};
use crate::perm::{Denied, Permissions};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub batch_bytes: usize,
    pub text_update_bytes: usize,
    pub region_delta_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            batch_bytes: 4 << 20,
            text_update_bytes: 1 << 20,
            region_delta_bytes: 2 << 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: u64,
    pub author: Author,
    pub time_ms: u64,
    pub label: String,
    pub batch: u64,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reject {
    Denied(Denied),
    IdCollision(Vec<u64>),
    TooLarge(String),
}

impl std::fmt::Display for Reject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reject::Denied(denied) => denied.fmt(f),
            Reject::IdCollision(ids) => write!(f, "{} ids already exist", ids.len()),
            Reject::TooLarge(what) => write!(f, "too large: {what}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Accepted {
        entry: Option<LogEntry>,
        skipped: Vec<u32>,
        clashes: Vec<Clash>,
    },
    Duplicate,
    Rejected(Reject),
}

#[derive(Clone)]
pub struct Sequencer {
    state: State,
    seq: u64,
    last_write: HashMap<Key, Stamp>,
    batches: HashMap<(u64, u64), u64>,
    pub limits: Limits,
}

impl Sequencer {
    pub fn new(state: State, seq: u64) -> Self {
        Self {
            state,
            seq,
            last_write: HashMap::new(),
            batches: HashMap::new(),
            limits: Limits::default(),
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn last_batch(&self, author: Author) -> u64 {
        self.batches.get(&author.writer()).copied().unwrap_or(0)
    }

    pub fn replicas(&self) -> &HashMap<(u64, u64), u64> {
        &self.batches
    }

    pub fn last_write(&self, key: &Key) -> Option<&Stamp> {
        self.last_write.get(key)
    }

    pub fn restore_index(
        &mut self,
        batches: HashMap<(u64, u64), u64>,
        last_write: HashMap<Key, Stamp>,
    ) {
        self.batches = batches;
        self.last_write = last_write;
    }

    pub fn index(&self) -> (&HashMap<(u64, u64), u64>, &HashMap<Key, Stamp>) {
        (&self.batches, &self.last_write)
    }

    pub fn submit(
        &mut self,
        author: Author,
        batch: &Batch,
        permissions: &dyn Permissions,
        now_ms: u64,
    ) -> Outcome {
        let last = self.last_batch(author);
        if batch.number <= last {
            return Outcome::Duplicate;
        }
        if let Err(reject) = self.check_size(batch) {
            return Outcome::Rejected(reject);
        }
        let author = Author {
            agent: batch.agent,
            ..author
        };
        let mut next = self.state.clone();
        let mut applied: Vec<Op> = Vec::new();
        let mut written: Vec<Key> = Vec::new();
        let mut skipped = Vec::new();
        let mut clashes = Vec::new();
        let mut collisions = Vec::new();
        let mut texts = Vec::new();
        for (index, op) in batch.ops.iter().enumerate() {
            let index = index as u32;
            if batch.offline
                && let Some(mut clash) = self.clash(&next, author, batch.base_seq, index, op)
            {
                clash.batch = batch.number;
                clashes.push(clash);
                continue;
            }
            if let Err(denied) = permissions.check(&next, op) {
                return Outcome::Rejected(Reject::Denied(denied));
            }
            if let Op::Text {
                doc,
                update: Some(update),
            } = op
                && let (Some(trial), Some(live)) = (next.text(doc), self.state.text(doc))
                && trial.same_doc(live)
            {
                match next.check_text(doc, update) {
                    Ok(()) => {
                        texts.push((doc.clone(), live.clone(), update));
                        applied.push(op.clone());
                    }
                    Err(_) => skipped.push(index),
                }
                continue;
            }
            match op::apply(&mut next, op) {
                Ok(changes) => {
                    written.extend(clash::written_keys(&changes));
                    applied.push(op.clone());
                }
                Err(Skip::Exists(id)) => collisions.push(id),
                Err(_) => skipped.push(index),
            }
        }
        if !collisions.is_empty() {
            return Outcome::Rejected(Reject::IdCollision(collisions));
        }
        self.batches.insert(author.writer(), batch.number);
        if applied.is_empty() {
            return Outcome::Accepted {
                entry: None,
                skipped,
                clashes,
            };
        }
        for (doc, live, update) in texts {
            if next.text(&doc).is_some_and(|text| text.same_doc(&live)) {
                let _ = live.apply(update);
            }
        }
        self.seq += 1;
        self.state = next;
        let stamp = Stamp {
            seq: self.seq,
            author,
            time_ms: now_ms,
        };
        for key in written {
            self.last_write.insert(key, stamp);
        }
        Outcome::Accepted {
            entry: Some(LogEntry {
                seq: self.seq,
                author,
                time_ms: now_ms,
                label: batch.label.clone(),
                batch: batch.number,
                ops: applied,
            }),
            skipped,
            clashes,
        }
    }

    pub fn replay(&mut self, entry: &LogEntry) -> Result<(), u64> {
        if entry.seq != self.seq + 1 {
            return Err(self.seq + 1);
        }
        let stamp = Stamp {
            seq: entry.seq,
            author: entry.author,
            time_ms: entry.time_ms,
        };
        for op in &entry.ops {
            if let Ok(changes) = op::apply(&mut self.state, op) {
                for key in clash::written_keys(&changes) {
                    self.last_write.insert(key, stamp);
                }
            }
        }
        self.seq = entry.seq;
        let last = self.batches.entry(entry.author.writer()).or_insert(0);
        *last = (*last).max(entry.batch);
        Ok(())
    }

    pub fn note_batch(&mut self, author: Author, number: u64) {
        let last = self.batches.entry(author.writer()).or_insert(0);
        *last = (*last).max(number);
    }

    fn check_size(&self, batch: &Batch) -> Result<(), Reject> {
        let size = bincode::serialized_size(batch).unwrap_or(u64::MAX) as usize;
        if size > self.limits.batch_bytes {
            return Err(Reject::TooLarge(format!("batch of {size} bytes")));
        }
        for op in &batch.ops {
            match op {
                Op::Text {
                    update: Some(update),
                    ..
                } if update.len() > self.limits.text_update_bytes => {
                    return Err(Reject::TooLarge(format!(
                        "text update of {} bytes",
                        update.len()
                    )));
                }
                Op::Region { delta, .. } if delta.len() > self.limits.region_delta_bytes => {
                    return Err(Reject::TooLarge(format!(
                        "region delta of {} bytes",
                        delta.len()
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn clash(
        &self,
        state: &State,
        author: Author,
        base: u64,
        index: u32,
        op: &Op,
    ) -> Option<Clash> {
        let other = |stamp: &Stamp| stamp.seq > base && stamp.author.writer() != author.writer();
        if let Some(id) = clash::needs(op)
            && !state.contains(id)
        {
            let stamp = self
                .last_write
                .get(&Key::Record(id))
                .copied()
                .filter(other)?;
            return Some(Clash {
                batch: 0,
                op: index,
                kind: ClashKind::Deleted,
                key: Key::Record(id),
                held: op.clone(),
                mine: clash::written_value(op),
                theirs: None,
                by: stamp.author,
                seq: stamp.seq,
                time_ms: stamp.time_ms,
            });
        }
        for key in clash::check_keys(state, op) {
            if let Some(stamp) = self.last_write.get(&key).filter(|stamp| other(stamp)) {
                let current = clash::current_value(state, &key);
                if !matches!(op, Op::Delete { .. }) && current == clash::written_value(op) {
                    continue;
                }
                return Some(Clash {
                    batch: 0,
                    op: index,
                    kind: ClashKind::Field,
                    key,
                    held: op.clone(),
                    mine: clash::written_value(op),
                    theirs: current,
                    by: stamp.author,
                    seq: stamp.seq,
                    time_ms: stamp.time_ms,
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Field, Record};
    use crate::perm::{AllowAll, Role, Rules};
    use crate::value::Value;

    const ANA: Author = Author {
        account: 1,
        device: 10,
        agent: None,
    };
    const MIA: Author = Author {
        account: 2,
        device: 20,
        agent: None,
    };

    fn batch(number: u64, base_seq: u64, offline: bool, ops: Vec<Op>) -> Batch {
        Batch {
            number,
            base_seq,
            offline,
            agent: None,
            label: "Edit".into(),
            ops,
        }
    }

    fn seeded() -> Sequencer {
        let mut sequencer = Sequencer::new(State::new(0), 0);
        let outcome = sequencer.submit(
            ANA,
            &batch(
                1,
                0,
                false,
                vec![Op::Create {
                    records: vec![
                        Record::new(1, "DataModel", None),
                        Record::new(2, "Part", Some(1)),
                        Record::new(3, "Part", Some(1)),
                    ],
                }],
            ),
            &AllowAll,
            1,
        );
        assert!(matches!(outcome, Outcome::Accepted { entry: Some(_), .. }));
        sequencer
    }

    fn name(id: u64, text: &str) -> Op {
        Op::set(id, Field::Name, Value::string(text))
    }

    #[test]
    fn skipped_batches_consume_no_sequence_numbers() {
        let mut sequencer = seeded();
        let outcome = sequencer.submit(MIA, &batch(1, 1, false, vec![name(99, "x")]), &AllowAll, 2);
        assert_eq!(
            outcome,
            Outcome::Accepted {
                entry: None,
                skipped: vec![0],
                clashes: vec![]
            }
        );
        let outcome = sequencer.submit(MIA, &batch(2, 1, false, vec![name(2, "x")]), &AllowAll, 3);
        let Outcome::Accepted {
            entry: Some(entry), ..
        } = outcome
        else {
            panic!()
        };
        assert_eq!(entry.seq, 2);
    }

    #[test]
    fn resend_is_duplicate() {
        let mut sequencer = seeded();
        let one = batch(2, 1, false, vec![name(2, "x")]);
        assert!(matches!(
            sequencer.submit(ANA, &one, &AllowAll, 2),
            Outcome::Accepted { .. }
        ));
        assert_eq!(
            sequencer.submit(ANA, &one, &AllowAll, 3),
            Outcome::Duplicate
        );
        assert_eq!(sequencer.seq(), 2);
    }

    #[test]
    fn live_edits_are_last_writer_wins() {
        let mut sequencer = seeded();
        sequencer.submit(MIA, &batch(1, 1, false, vec![name(2, "mia")]), &AllowAll, 2);
        sequencer.submit(ANA, &batch(2, 1, false, vec![name(2, "ana")]), &AllowAll, 3);
        assert_eq!(
            sequencer.state().field(2, &Field::Name),
            Some(&Value::string("ana"))
        );
    }

    #[test]
    fn offline_edit_conflicts_with_changed_field() {
        let mut sequencer = seeded();
        sequencer.submit(MIA, &batch(1, 1, false, vec![name(2, "mia")]), &AllowAll, 2);
        let outcome = sequencer.submit(
            ANA,
            &batch(2, 1, true, vec![name(2, "ana"), name(3, "ana3")]),
            &AllowAll,
            3,
        );
        let Outcome::Accepted {
            entry: Some(entry),
            clashes,
            ..
        } = outcome
        else {
            panic!()
        };
        assert_eq!(entry.ops, vec![name(3, "ana3")]);
        assert_eq!(clashes.len(), 1);
        assert_eq!(clashes[0].by, MIA);
        assert_eq!(clashes[0].theirs, Some(Value::string("mia")));
        assert_eq!(clashes[0].mine, Some(Value::string("ana")));
        assert_eq!(
            sequencer.state().field(2, &Field::Name),
            Some(&Value::string("mia"))
        );
    }

    #[test]
    fn offline_edit_after_own_write_has_no_conflict() {
        let mut sequencer = seeded();
        sequencer.submit(ANA, &batch(2, 1, false, vec![name(2, "a1")]), &AllowAll, 2);
        let outcome = sequencer.submit(ANA, &batch(3, 1, true, vec![name(2, "a2")]), &AllowAll, 3);
        let Outcome::Accepted { clashes, .. } = outcome else {
            panic!()
        };
        assert!(clashes.is_empty());
    }

    #[test]
    fn offline_edit_to_deleted_record_is_deleted_clash() {
        let mut sequencer = seeded();
        sequencer.submit(
            MIA,
            &batch(1, 1, false, vec![Op::Delete { id: 2 }]),
            &AllowAll,
            2,
        );
        let outcome = sequencer.submit(ANA, &batch(2, 1, true, vec![name(2, "a")]), &AllowAll, 3);
        let Outcome::Accepted { clashes, .. } = outcome else {
            panic!()
        };
        assert_eq!(clashes[0].kind, ClashKind::Deleted);
        assert_eq!(clashes[0].by, MIA);
    }

    #[test]
    fn offline_delete_of_record_changed_since_clashes() {
        let mut sequencer = seeded();
        sequencer.submit(MIA, &batch(1, 1, false, vec![name(2, "mia")]), &AllowAll, 2);
        let outcome = sequencer.submit(
            ANA,
            &batch(2, 1, true, vec![Op::Delete { id: 2 }]),
            &AllowAll,
            3,
        );
        let Outcome::Accepted { entry, clashes, .. } = outcome else {
            panic!()
        };
        assert!(entry.is_none());
        assert_eq!(clashes[0].key, Key::Record(2));
        assert!(sequencer.state().contains(2));
    }

    #[test]
    fn denied_op_rejects_whole_batch() {
        let mut sequencer = seeded();
        let mut locked = Rules::new(2, Role::Member);
        locked.read_only = Some("locked".into());
        let outcome = sequencer.submit(MIA, &batch(1, 1, false, vec![name(2, "x")]), &locked, 2);
        assert!(matches!(outcome, Outcome::Rejected(Reject::Denied(_))));
        assert_eq!(sequencer.seq(), 1);
        assert_eq!(sequencer.last_batch(MIA), 0);
    }

    #[test]
    fn id_collision_rejects() {
        let mut sequencer = seeded();
        let outcome = sequencer.submit(
            MIA,
            &batch(
                1,
                1,
                false,
                vec![Op::Create {
                    records: vec![Record::new(2, "Part", Some(1))],
                }],
            ),
            &AllowAll,
            2,
        );
        assert_eq!(outcome, Outcome::Rejected(Reject::IdCollision(vec![2])));
    }

    #[test]
    fn replay_reaches_same_state() {
        let mut live = seeded();
        let mut log = Vec::new();
        for (number, op) in [
            (2, name(2, "a")),
            (
                3,
                Op::Move {
                    id: 3,
                    parent: Some(2),
                },
            ),
            (4, Op::Delete { id: 2 }),
        ] {
            if let Outcome::Accepted {
                entry: Some(entry), ..
            } = live.submit(
                ANA,
                &batch(number, live.seq(), false, vec![op]),
                &AllowAll,
                number,
            ) {
                log.push(entry);
            }
        }
        let mut replayed = seeded();
        for entry in &log {
            replayed.replay(entry).unwrap();
        }
        assert_eq!(replayed.state().hash(), live.state().hash());
        assert_eq!(replayed.last_batch(ANA), 4);

        let mut gapped = seeded();
        let at = gapped.seq();
        assert_eq!(
            gapped.replay(&log[1]),
            Err(at + 1),
            "the next entry was due"
        );
        assert_eq!(gapped.seq(), at);
    }

    #[test]
    fn refused_batch_leaves_text_untouched() {
        let mut sequencer = seeded();
        let key = crate::DocKey::Script(2);
        let doc = crate::TextDoc::new(5);
        let made = doc.splice(
            &crate::text::Splice {
                at: 0,
                removed: 0,
                inserted: "local a = 1".into(),
            },
            "x",
        );
        let text = |doc: Vec<u8>| Op::Text {
            doc: key.clone(),
            update: Some(doc),
        };
        sequencer.submit(ANA, &batch(2, 1, false, vec![text(made)]), &AllowAll, 2);
        let before = sequencer.state().hash();
        let typed = doc.splice(
            &crate::text::Splice {
                at: 11,
                removed: 0,
                inserted: "0".into(),
            },
            "x",
        );
        let outcome = sequencer.submit(
            MIA,
            &batch(
                1,
                2,
                false,
                vec![
                    text(typed),
                    Op::Create {
                        records: vec![Record::new(3, "Part", Some(1))],
                    },
                ],
            ),
            &AllowAll,
            3,
        );
        assert_eq!(outcome, Outcome::Rejected(Reject::IdCollision(vec![3])));
        assert_eq!(sequencer.state().text(&key).unwrap().text(), "local a = 1");
        assert_eq!(sequencer.state().hash(), before);
    }

    #[test]
    fn batch_numbers_are_scoped_to_replica() {
        let mut sequencer = seeded();
        let first = Author { device: 11, ..ANA };
        let second = Author { device: 12, ..ANA };
        for (author, text) in [(first, "a"), (second, "b")] {
            let outcome = sequencer.submit(
                author,
                &batch(1, 1, false, vec![name(2, text)]),
                &AllowAll,
                2,
            );
            assert!(matches!(outcome, Outcome::Accepted { entry: Some(_), .. }));
        }
        assert_eq!(sequencer.seq(), 3);
    }

    #[test]
    fn offline_property_write_clashes_with_component_removal() {
        let mut sequencer = seeded();
        let component = Field::Component("@Renderable".into());
        let colour = Field::ComponentProperty("@Renderable".into(), "Color".into());
        sequencer.submit(
            ANA,
            &batch(
                2,
                1,
                false,
                vec![
                    Op::set(2, component.clone(), Value::parse("{}").unwrap()),
                    Op::set(2, colour.clone(), Value::parse("[1,0,0]").unwrap()),
                ],
            ),
            &AllowAll,
            2,
        );
        sequencer.submit(
            ANA,
            &batch(
                3,
                2,
                false,
                vec![Op::Set {
                    id: 2,
                    field: component,
                    value: None,
                }],
            ),
            &AllowAll,
            3,
        );
        let Outcome::Accepted { clashes, entry, .. } = sequencer.submit(
            MIA,
            &batch(
                1,
                2,
                true,
                vec![Op::set(2, colour.clone(), Value::parse("[0,1,0]").unwrap())],
            ),
            &AllowAll,
            4,
        ) else {
            panic!("refused");
        };
        assert!(entry.is_none());
        assert_eq!(clashes.len(), 1);
        assert!(sequencer.state().field(2, &colour).is_none());
    }

    #[test]
    fn offline_json_leaf_write_clashes_with_parent_replaced() {
        let mut sequencer = seeded();
        let json = |path: &[&str], value: &str| Op::Json {
            doc: "settings.json".into(),
            path: path.iter().map(|part| part.to_string()).collect(),
            value: Some(Value::parse(value).unwrap()),
        };
        sequencer.submit(
            ANA,
            &batch(2, 1, false, vec![json(&["a"], r#"{"b":1,"c":1}"#)]),
            &AllowAll,
            2,
        );
        sequencer.submit(
            ANA,
            &batch(3, 2, false, vec![json(&["a"], r#"{"c":2}"#)]),
            &AllowAll,
            3,
        );
        sequencer.submit(
            ANA,
            &batch(4, 3, false, vec![json(&["d", "e"], "1")]),
            &AllowAll,
            4,
        );
        let held = |sequencer: &mut Sequencer, number: u64, op: Op| {
            let Outcome::Accepted { clashes, .. } =
                sequencer.submit(MIA, &batch(number, 2, true, vec![op]), &AllowAll, 5)
            else {
                panic!("refused");
            };
            clashes.len()
        };
        assert_eq!(held(&mut sequencer, 1, json(&["a", "b"], "5")), 1);
        assert_eq!(held(&mut sequencer, 2, json(&["d"], "{}")), 1);
        assert_eq!(held(&mut sequencer, 3, json(&["d", "f"], "2")), 0);
    }
}
