use std::collections::{HashMap, HashSet, VecDeque};

use crate::Author;
use crate::clash::Clash;
use crate::model::{DocKey, RegionKey, State, StateDiff};
use crate::op::{self, Batch, Op};
use crate::sequencer::{LogEntry, Reject};
use crate::text::TextDoc;

pub const STALE_MS: u64 = 30_000;

#[derive(Clone, Debug)]
pub struct Pending {
    pub batch: Batch,
    pub sent: bool,
    pub made_offline: bool,
    pub created_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionEvent {
    Remote,
    Confirmed,
    Refused,
    Local,
}

#[derive(Debug, Default)]
pub struct Update {
    pub diff: StateDiff,
    pub texts: Vec<(DocKey, Vec<u8>)>,
    pub regions: Vec<(RegionKey, Vec<u8>, RegionEvent)>,
    pub rejected: Vec<(String, Reject)>,
    pub clashes: Vec<Clash>,
    pub reloaded: bool,
}

impl Update {
    pub fn is_empty(&self) -> bool {
        self.diff.is_empty()
            && self.texts.is_empty()
            && self.regions.is_empty()
            && self.rejected.is_empty()
            && self.clashes.is_empty()
            && !self.reloaded
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub have: u64,
    pub got: u64,
}

pub struct Session {
    me: Author,
    confirmed: State,
    seq: u64,
    view: State,
    pending: VecDeque<Pending>,
    next_number: u64,
    connected: bool,
    catching_up: Option<(u64, u64)>,
    texts: HashMap<DocKey, TextDoc>,
}

impl Session {
    pub fn new(me: Author, confirmed: State, seq: u64) -> Self {
        let mut texts = HashMap::new();
        for (key, text) in confirmed.texts() {
            texts.insert(key.clone(), text.clone());
        }
        Self {
            me,
            view: confirmed.clone(),
            confirmed,
            seq,
            pending: VecDeque::new(),
            next_number: 1,
            connected: false,
            catching_up: None,
            texts,
        }
    }

    pub fn restore(
        me: Author,
        confirmed: State,
        seq: u64,
        pending: Vec<Batch>,
        last_number: u64,
    ) -> Self {
        let mut session = Self::new(me, confirmed, seq);
        session.next_number = last_number + 1;
        for batch in pending {
            session.next_number = session.next_number.max(batch.number + 1);
            session.pending.push_back(Pending {
                made_offline: batch.offline,
                batch,
                sent: false,
                created_ms: 0,
            });
        }
        session.rebuild();
        session
    }

    pub fn me(&self) -> Author {
        self.me
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn view(&self) -> &State {
        &self.view
    }

    pub fn confirmed(&self) -> &State {
        &self.confirmed
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn pending(&self) -> impl Iterator<Item = &Pending> {
        self.pending.iter()
    }

    pub fn pending_ops(&self) -> usize {
        self.pending
            .iter()
            .map(|pending| pending.batch.ops.len())
            .sum()
    }

    pub fn last_number(&self) -> u64 {
        self.next_number - 1
    }

    pub fn text(&self, key: &DocKey) -> Option<TextDoc> {
        self.view.text(key).cloned()
    }

    pub fn new_text(&mut self, key: &DocKey) -> TextDoc {
        if let Some(text) = self.view.text(key) {
            return text.clone();
        }
        let text = TextDoc::new(self.view.text_client());
        self.texts.insert(key.clone(), text.clone());
        text
    }

    pub fn text_ops(
        &mut self,
        texts: impl IntoIterator<Item = (DocKey, String)>,
        origin: &str,
    ) -> Vec<Op> {
        let mut ops = Vec::new();
        for (key, text) in texts {
            let doc = self.new_text(&key);
            if doc.text() == text {
                continue;
            }
            let update = doc.set_text(&text, origin);
            ops.push(Op::Text {
                doc: key,
                update: Some(update),
            });
        }
        ops
    }

    pub fn edit(
        &mut self,
        ops: Vec<Op>,
        label: &str,
        agent: Option<u32>,
        now_ms: u64,
    ) -> Option<&Batch> {
        let mut kept = Vec::with_capacity(ops.len());
        for op in ops {
            if apply_shared(&mut self.texts, &mut self.view, &op).is_ok()
                || matches!(op, Op::Text { .. })
            {
                kept.push(op);
            }
        }
        if kept.is_empty() {
            return None;
        }
        let batch = Batch {
            number: self.next_number,
            base_seq: self.seq,
            offline: !self.connected,
            agent,
            label: label.to_owned(),
            ops: kept,
        };
        self.next_number += 1;
        self.pending.push_back(Pending {
            made_offline: !self.connected,
            batch,
            sent: false,
            created_ms: now_ms,
        });
        self.pending.back().map(|pending| &pending.batch)
    }

    pub fn outgoing(&mut self, now_ms: u64) -> Vec<Batch> {
        if !self.connected {
            return Vec::new();
        }
        let mut out = Vec::new();
        for pending in self.pending.iter_mut().filter(|pending| !pending.sent) {
            pending.sent = true;
            pending.batch.offline = pending.made_offline
                || (pending.created_ms > 0 && now_ms.saturating_sub(pending.created_ms) > STALE_MS);
            out.push(pending.batch.clone());
        }
        out
    }

    pub fn disconnected(&mut self) {
        self.connected = false;
        self.catching_up = None;
        for pending in &mut self.pending {
            pending.sent = false;
        }
    }

    pub fn welcome(&mut self, server_seq: u64, acked: u64) -> Update {
        self.catching_up = Some((server_seq, acked));
        let old = self.view.clone();
        self.finish_catch_up();
        self.rebuild();
        Update {
            diff: old.diff(&self.view),
            ..Update::default()
        }
    }

    pub fn catch_up(
        &mut self,
        server_seq: u64,
        acked: u64,
        entries: &[LogEntry],
    ) -> Result<Update, Gap> {
        let old = self.view.clone();
        self.catching_up = Some((server_seq, acked));
        let mut update = Update::default();
        for entry in entries {
            if entry.seq <= self.seq {
                continue;
            }
            if entry.seq != self.seq + 1 {
                return Err(Gap {
                    have: self.seq,
                    got: entry.seq,
                });
            }
            self.take_entry(entry, &mut update);
        }
        self.finish_catch_up();
        self.rebuild();
        update.diff = old.diff(&self.view);
        Ok(update)
    }

    pub fn is_catching_up(&self) -> bool {
        self.catching_up.is_some()
    }

    fn finish_catch_up(&mut self) {
        if let Some((target, acked)) = self.catching_up
            && self.seq >= target
        {
            self.catching_up = None;
            self.pending.retain(|pending| pending.batch.number > acked);
            self.connected = true;
        }
    }

    pub fn reset(&mut self, confirmed: State, seq: u64, acked: u64) -> Update {
        let old = self.view.clone();
        for (key, text) in confirmed.texts() {
            self.texts.insert(key.clone(), text.clone());
        }
        self.confirmed = confirmed;
        self.seq = seq;
        self.pending.retain(|pending| pending.batch.number > acked);
        for pending in &mut self.pending {
            pending.sent = false;
        }
        self.catching_up = None;
        self.connected = true;
        self.rebuild();
        Update {
            diff: old.diff(&self.view),
            ..Update::default()
        }
    }

    pub fn receive(&mut self, entry: &LogEntry) -> Result<Update, Gap> {
        if entry.seq <= self.seq {
            return Ok(Update::default());
        }
        if entry.seq != self.seq + 1 {
            return Err(Gap {
                have: self.seq,
                got: entry.seq,
            });
        }
        let old = self.view.clone();
        let mut update = Update::default();
        self.take_entry(entry, &mut update);
        self.finish_catch_up();
        self.rebuild();
        update.diff = old.diff(&self.view);
        Ok(update)
    }

    pub fn receive_all(&mut self, entries: &[LogEntry]) -> (Update, Option<Gap>) {
        let old = self.view.clone();
        let mut update = Update::default();
        let mut gap = None;
        let mut rebuild = false;
        for entry in entries {
            if entry.seq <= self.seq {
                continue;
            }
            if entry.seq != self.seq + 1 {
                gap = Some(Gap {
                    have: self.seq,
                    got: entry.seq,
                });
                break;
            }
            rebuild |= !self.take_entry(entry, &mut update);
        }
        let caught_up = self.catching_up.is_some();
        self.finish_catch_up();
        if rebuild || caught_up && self.catching_up.is_none() {
            self.rebuild();
            update.diff = old.diff(&self.view);
        }
        (update, gap)
    }

    fn take_entry(&mut self, entry: &LogEntry, update: &mut Update) -> bool {
        let ours = if entry.author.writer() == self.me.writer() {
            self.pending
                .iter()
                .position(|pending| pending.batch.number == entry.batch)
        } else {
            None
        };
        for op in &entry.ops {
            let _ = apply_confirmed(&mut self.texts, &mut self.confirmed, op);
            if ours.is_some() {
                if let Op::Region { region, delta } = op {
                    update
                        .regions
                        .push((region.clone(), delta.clone(), RegionEvent::Confirmed));
                }
                continue;
            }
            match op {
                Op::Text {
                    doc,
                    update: Some(bytes),
                } => update.texts.push((doc.clone(), bytes.clone())),
                Op::Region { region, delta } => {
                    update
                        .regions
                        .push((region.clone(), delta.clone(), RegionEvent::Remote))
                }
                _ => {}
            }
        }
        let mut same = false;
        if let Some(index) = ours {
            let pending = self.pending.remove(index).expect("found above");
            same = index == 0 && pending.batch.ops == entry.ops;
            for op in &pending.batch.ops {
                if let Op::Region { region, delta } = op
                    && !entry.ops.contains(op)
                {
                    update
                        .regions
                        .push((region.clone(), delta.clone(), RegionEvent::Refused));
                }
            }
        }
        self.seq = entry.seq;
        same
    }

    pub fn ack(
        &mut self,
        number: u64,
        seq: Option<u64>,
        skipped: &[u32],
        clashes: Vec<Clash>,
    ) -> Result<Update, Gap> {
        let mut update = Update::default();
        let Some(front) = self.pending.front() else {
            return Ok(update);
        };
        if front.batch.number != number {
            if self
                .pending
                .iter()
                .any(|pending| pending.batch.number == number)
            {
                return Err(Gap {
                    have: self.seq,
                    got: seq.unwrap_or(self.seq),
                });
            }
            return Ok(update);
        }
        if let Some(seq) = seq
            && seq != self.seq + 1
        {
            return Err(Gap {
                have: self.seq,
                got: seq,
            });
        }
        let old = self.view.clone();
        let pending = self.pending.pop_front().expect("front checked above");
        let held: HashSet<u32> = skipped
            .iter()
            .copied()
            .chain(clashes.iter().map(|clash| clash.op))
            .collect();
        for (index, op) in pending.batch.ops.iter().enumerate() {
            let taken = seq.is_some() && !held.contains(&(index as u32));
            if let Op::Region { region, delta } = op {
                let event = if taken {
                    RegionEvent::Confirmed
                } else {
                    RegionEvent::Refused
                };
                update.regions.push((region.clone(), delta.clone(), event));
            }
            if taken {
                let _ = apply_confirmed(&mut self.texts, &mut self.confirmed, op);
            }
        }
        if let Some(seq) = seq {
            self.seq = seq;
        }
        update.clashes = clashes;
        if !(held.is_empty() && seq.is_some()) {
            self.rebuild();
            update.diff = old.diff(&self.view);
        }
        Ok(update)
    }

    pub fn reject(&mut self, number: u64, reason: Reject) -> Update {
        let mut update = Update::default();
        let Some(index) = self
            .pending
            .iter()
            .position(|pending| pending.batch.number == number)
        else {
            return update;
        };
        let old = self.view.clone();
        let pending = self.pending.remove(index).expect("index found above");
        for op in &pending.batch.ops {
            if let Op::Region { region, delta } = op {
                update
                    .regions
                    .push((region.clone(), delta.clone(), RegionEvent::Refused));
            }
        }
        update.rejected.push((pending.batch.label.clone(), reason));
        self.rebuild();
        update.diff = old.diff(&self.view);
        update
    }

    pub fn keep_mine(&mut self, clashes: &[Clash], now_ms: u64) -> (Update, Option<Batch>) {
        let old = self.view.clone();
        let ops = clashes.iter().map(|clash| clash.held.clone()).collect();
        let connected = self.connected;
        self.connected = true;
        let batch = self.edit(ops, "Keep mine", None, now_ms).cloned();
        self.connected = connected;
        if let Some(pending) = self.pending.back_mut()
            && batch
                .as_ref()
                .is_some_and(|batch| batch.number == pending.batch.number)
        {
            pending.made_offline = false;
            pending.batch.offline = false;
        }
        let regions = batch
            .iter()
            .flat_map(|batch| &batch.ops)
            .filter_map(|op| match op {
                Op::Region { region, delta } => {
                    Some((region.clone(), delta.clone(), RegionEvent::Local))
                }
                _ => None,
            })
            .collect();
        (
            Update {
                diff: old.diff(&self.view),
                regions,
                ..Update::default()
            },
            batch,
        )
    }

    fn rebuild(&mut self) {
        let mut view = self.confirmed.clone();
        for pending in &self.pending {
            for op in &pending.batch.ops {
                let _ = apply_shared(&mut self.texts, &mut view, op);
            }
        }
        self.view = view;
    }
}

fn apply_confirmed(
    texts: &mut HashMap<DocKey, TextDoc>,
    state: &mut State,
    op: &Op,
) -> Result<(), op::Skip> {
    let removed: Vec<(DocKey, TextDoc)> = match op {
        Op::Text { doc, update: None } => state
            .text(doc)
            .map(|text| (doc.clone(), text.clone()))
            .into_iter()
            .collect(),
        Op::Delete { id } => state
            .subtree(*id)
            .into_iter()
            .filter_map(|id| {
                let key = DocKey::Script(id);
                state.text(&key).map(|text| (key, text.clone()))
            })
            .collect(),
        _ => Vec::new(),
    };
    apply_shared(texts, state, op)?;
    for (key, text) in removed {
        if state.text(&key).is_none() && texts.get(&key).is_some_and(|kept| kept.same_doc(&text)) {
            texts.remove(&key);
        }
    }
    Ok(())
}

fn apply_shared(
    texts: &mut HashMap<DocKey, TextDoc>,
    state: &mut State,
    op: &Op,
) -> Result<(), op::Skip> {
    if let Op::Text {
        doc,
        update: Some(_),
    } = op
        && state.text(doc).is_none()
        && let Some(text) = texts.get(doc)
        && (!matches!(doc, DocKey::Script(id) if !state.contains(*id)))
    {
        state.put_text(doc.clone(), text.clone());
    }
    op::apply(state, op)?;
    if let Op::Text {
        doc,
        update: Some(_),
    } = op
        && let Some(text) = state.text(doc)
    {
        texts.entry(doc.clone()).or_insert_with(|| text.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Field, Record, RecordDiff};
    use crate::perm::AllowAll;
    use crate::sequencer::{Outcome, Sequencer};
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

    fn base() -> State {
        let mut state = State::new(0);
        op::apply(
            &mut state,
            &Op::Create {
                records: vec![
                    Record::new(1, "DataModel", None),
                    Record::new(2, "Part", Some(1)),
                ],
            },
        )
        .unwrap();
        state
    }

    fn name(id: u64, text: &str) -> Op {
        Op::set(id, Field::Name, Value::string(text))
    }

    fn connected(me: Author) -> Session {
        let mut session = Session::new(me, base(), 0);
        session.catch_up(0, 0, &[]).unwrap();
        session
    }

    fn entry(seq: u64, author: Author, batch: u64, ops: Vec<Op>) -> LogEntry {
        LogEntry {
            seq,
            author,
            time_ms: 0,
            label: String::new(),
            batch,
            ops,
        }
    }

    #[test]
    fn remote_write_hidden_under_pending_local_write() {
        let mut ana = connected(ANA);
        ana.edit(vec![name(2, "ana")], "Rename", None, 1);
        let update = ana
            .receive(&entry(1, MIA, 1, vec![name(2, "mia")]))
            .unwrap();
        assert!(update.diff.is_empty());
        assert_eq!(
            ana.view().field(2, &Field::Name),
            Some(&Value::string("ana"))
        );
        assert_eq!(
            ana.confirmed().field(2, &Field::Name),
            Some(&Value::string("mia"))
        );
    }

    #[test]
    fn reject_falls_back_to_remote_value() {
        let mut ana = connected(ANA);
        ana.edit(vec![name(2, "ana")], "Rename", None, 1);
        let batch = ana.outgoing(1).remove(0);
        ana.receive(&entry(1, MIA, 1, vec![name(2, "mia")]))
            .unwrap();
        let update = ana.reject(
            batch.number,
            Reject::Denied(crate::perm::Denied {
                reason: "the workspace is locked".into(),
            }),
        );
        assert_eq!(
            ana.view().field(2, &Field::Name),
            Some(&Value::string("mia"))
        );
        assert!(matches!(
            &update.diff.records[..],
            [RecordDiff::Changed { .. }]
        ));
        assert_eq!(update.rejected[0].1.to_string(), "the workspace is locked");
    }

    #[test]
    fn ack_confirms_and_keeps_view() {
        let mut server = Sequencer::new(base(), 0);
        let mut ana = connected(ANA);
        ana.edit(vec![name(2, "ana")], "Rename", None, 1);
        let batch = ana.outgoing(1).remove(0);
        let Outcome::Accepted {
            entry: Some(entry),
            skipped,
            clashes,
        } = server.submit(ANA, &batch, &AllowAll, 1)
        else {
            panic!()
        };
        let update = ana
            .ack(batch.number, Some(entry.seq), &skipped, clashes)
            .unwrap();
        assert!(update.diff.is_empty());
        assert_eq!(ana.pending().count(), 0);
        assert_eq!(ana.confirmed().hash(), server.state().hash());
    }

    #[test]
    fn disconnected_edits_are_queued_and_marked_offline() {
        let mut ana = Session::new(ANA, base(), 0);
        ana.edit(vec![name(2, "x")], "Rename", None, 1);
        assert!(ana.outgoing(2).is_empty());
        ana.catch_up(0, 0, &[]).unwrap();
        let batches = ana.outgoing(3);
        assert_eq!(batches.len(), 1);
        assert!(batches[0].offline);
    }

    #[test]
    fn unsent_batch_replays_as_offline_edit() {
        let mut ana = connected(ANA);
        ana.edit(vec![name(2, "x")], "Rename", None, 1_000);
        ana.disconnected();
        ana.catch_up(0, 0, &[]).unwrap();
        let batches = ana.outgoing(1_000 + STALE_MS + 1);
        assert!(batches[0].offline);
    }

    #[test]
    fn catch_up_acknowledges_own_entry() {
        let mut ana = connected(ANA);
        ana.edit(vec![name(2, "ana")], "Rename", None, 1);
        ana.outgoing(1);
        ana.disconnected();
        let update = ana
            .catch_up(1, 1, &[entry(1, ANA, 1, vec![name(2, "ana")])])
            .unwrap();
        assert!(update.diff.is_empty());
        assert_eq!(ana.pending().count(), 0);
        assert!(ana.outgoing(2).is_empty());
    }

    #[test]
    fn ack_out_of_order_is_gap() {
        let mut ana = connected(ANA);
        ana.edit(vec![name(2, "a")], "Rename", None, 1);
        ana.edit(vec![name(2, "b")], "Rename", None, 2);
        ana.outgoing(3);
        assert!(ana.ack(2, Some(2), &[], Vec::new()).is_err());
        assert_eq!(ana.pending().count(), 2);
    }

    #[test]
    fn gap_is_reported() {
        let mut ana = connected(ANA);
        let gap = ana.receive(&entry(3, MIA, 1, vec![])).unwrap_err();
        assert_eq!(gap, Gap { have: 0, got: 3 });
    }

    #[test]
    fn local_text_id_survives_rebuild() {
        let mut ana = connected(ANA);
        let key = DocKey::File("notes.md".into());
        let text = ana.new_text(&key);
        let update = text.splice(
            &crate::text::Splice {
                at: 0,
                removed: 0,
                inserted: "hi".into(),
            },
            "me",
        );
        ana.edit(
            vec![Op::Text {
                doc: key.clone(),
                update: Some(update),
            }],
            "Type",
            None,
            1,
        );
        ana.receive(&entry(1, MIA, 1, vec![name(2, "mia")]))
            .unwrap();
        assert!(ana.text(&key).unwrap().same_doc(&text));
    }

    #[test]
    fn recreated_file_matches_server_state() {
        use crate::text::Splice;
        let mut server = Sequencer::new(base(), 0);
        let mut ana = connected(ANA);
        let key = DocKey::File("notes.txt".into());
        let write = |client: u64, text: &str| {
            TextDoc::new(client).splice(
                &Splice {
                    at: 0,
                    removed: 0,
                    inserted: text.into(),
                },
                "x",
            )
        };
        let ops = [Some(write(77, "old")), None, Some(write(78, "new"))];
        for (number, update) in ops.into_iter().enumerate() {
            let batch = Batch {
                number: number as u64 + 1,
                base_seq: server.seq(),
                offline: false,
                agent: None,
                label: String::new(),
                ops: vec![Op::Text {
                    doc: key.clone(),
                    update,
                }],
            };
            let Outcome::Accepted {
                entry: Some(entry), ..
            } = server.submit(MIA, &batch, &AllowAll, 0)
            else {
                panic!("not taken");
            };
            ana.receive(&entry).unwrap();
        }
        assert_eq!(server.state().text(&key).unwrap().text(), "new");
        assert_eq!(ana.confirmed().text(&key).unwrap().text(), "new");
        assert_eq!(ana.confirmed().hash(), server.state().hash());
    }

    #[test]
    fn empty_batch_skips_duplicate_local_update() {
        let mut ana = connected(ANA);
        let region = RegionKey {
            owner: 2,
            kind: "terrain".into(),
            key: "0,0,0".into(),
        };
        let stroke = Op::Region {
            region: region.clone(),
            delta: b"hill".to_vec(),
        };
        ana.edit(vec![name(2, "held")], "Rename", None, 1);
        ana.edit(vec![stroke.clone()], "Paint terrain", None, 1);
        ana.outgoing(1);
        let update = ana
            .receive(&entry(1, ANA, 2, vec![stroke.clone()]))
            .unwrap();
        assert_eq!(
            update.regions,
            vec![(region.clone(), b"hill".to_vec(), RegionEvent::Confirmed)]
        );
        let mut once = base();
        op::apply(&mut once, &stroke).unwrap();
        assert_eq!(ana.confirmed().region(&region), once.region(&region));
        assert_eq!(ana.view().region(&region), once.region(&region));
    }
}
