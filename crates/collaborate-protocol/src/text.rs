use std::fmt;

use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Assoc, GetString, IndexedSequence, Options, ReadTxn, StateVector, StickyIndex, Text, TextRef,
    Transact, Update,
};

const ROOT: &str = "text";

pub const CLIENT_MASK: u64 = (1 << 53) - 1;

pub fn editor_client(shared: u64, slot: u8) -> u64 {
    let shared = shared & CLIENT_MASK;
    let mixed = (shared.rotate_left(17) ^ u64::from(slot).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        & CLIENT_MASK;
    if mixed == 0 || mixed == shared {
        mixed ^ 1
    } else {
        mixed
    }
}

pub fn replica_of(client: u64, replicas: impl IntoIterator<Item = u64>) -> Option<u64> {
    replicas.into_iter().find(|replica| {
        let shared = replica & CLIENT_MASK;
        shared == client || (1..=u8::MAX).any(|slot| editor_client(shared, slot) == client)
    })
}

fn floor_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

#[derive(Clone)]
pub struct TextDoc {
    doc: yrs::Doc,
    text: TextRef,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadUpdate(pub String);

impl fmt::Display for BadUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad text update: {}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: u32,
    pub removed: u32,
    pub inserted: String,
}

impl TextDoc {
    pub fn new(client: u64) -> Self {
        let doc = yrs::Doc::with_options(Options {
            client_id: yrs::block::ClientID::new(client & CLIENT_MASK),
            offset_kind: yrs::OffsetKind::Bytes,
            skip_gc: false,
            ..Options::default()
        });
        let text = doc.get_or_insert_text(ROOT);
        Self { doc, text }
    }

    pub fn from_updates<'a>(
        client: u64,
        updates: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<Self, BadUpdate> {
        let doc = Self::new(client);
        for update in updates {
            doc.apply(update)?;
        }
        Ok(doc)
    }

    pub fn same_doc(&self, other: &Self) -> bool {
        self.doc.guid() == other.doc.guid()
    }

    pub fn client(&self) -> u64 {
        self.doc.client_id().get()
    }

    pub fn text(&self) -> String {
        self.text.get_string(&self.doc.transact())
    }

    pub fn len(&self) -> u32 {
        self.text.len(&self.doc.transact())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn apply(&self, update: &[u8]) -> Result<(), BadUpdate> {
        let update = Update::decode_v1(update).map_err(|error| BadUpdate(error.to_string()))?;
        self.doc
            .transact_mut()
            .apply_update(update)
            .map_err(|error| BadUpdate(error.to_string()))
    }

    pub fn check_update(update: &[u8]) -> Result<(), BadUpdate> {
        Update::decode_v1(update)
            .map(|_| ())
            .map_err(|error| BadUpdate(error.to_string()))
    }

    pub fn splice(&self, splice: &Splice, origin: &str) -> Vec<u8> {
        let before = self.doc.transact().state_vector();
        {
            let mut txn = self.doc.transact_mut_with(origin);
            let text = self.text.get_string(&txn);
            let at = floor_boundary(&text, splice.at as usize);
            let end = if splice.removed == 0 {
                at
            } else {
                ceil_boundary(
                    &text,
                    (splice.at as usize).saturating_add(splice.removed as usize),
                )
                .max(at)
            };
            let (at, removed) = (at as u32, (end - at) as u32);
            if removed > 0 {
                self.text.remove_range(&mut txn, at, removed);
            }
            if !splice.inserted.is_empty() {
                self.text.insert(&mut txn, at, &splice.inserted);
            }
        }
        self.updates_since(&before)
    }

    pub fn set_text(&self, new: &str, origin: &str) -> Vec<u8> {
        let old = self.text();
        let splices = line_splices(&old, new);
        let before = self.doc.transact().state_vector();
        for splice in splices.iter().rev() {
            let _ = self.splice(splice, origin);
        }
        self.updates_since(&before)
    }

    pub fn state_vector(&self) -> Vec<u8> {
        self.doc.transact().state_vector().encode_v1()
    }

    pub fn updates_since_encoded(&self, state_vector: &[u8]) -> Result<Vec<u8>, BadUpdate> {
        let vector =
            StateVector::decode_v1(state_vector).map_err(|error| BadUpdate(error.to_string()))?;
        Ok(self.updates_since(&vector))
    }

    fn updates_since(&self, vector: &StateVector) -> Vec<u8> {
        self.doc.transact().encode_state_as_update_v1(vector)
    }

    pub fn encode(&self) -> Vec<u8> {
        self.updates_since(&StateVector::default())
    }

    pub fn anchor(&self, index: u32, after: bool) -> Option<Vec<u8>> {
        let assoc = if after { Assoc::After } else { Assoc::Before };
        let txn = self.doc.transact();
        Some(self.text.sticky_index(&txn, index, assoc)?.encode_v1())
    }

    pub fn resolve(&self, anchor: &[u8]) -> Option<u32> {
        let index = StickyIndex::decode_v1(anchor).ok()?;
        Some(index.get_offset(&self.doc.transact())?.index)
    }

    pub fn attribution(&self) -> Vec<(u32, u64)> {
        let mut txn = self.doc.transact_mut();
        let now = txn.snapshot();
        let empty = yrs::Snapshot::default();
        let chunks = self.text.diff_range(
            &mut txn,
            Some(&now),
            Some(&empty),
            yrs::types::text::YChange::identity,
        );
        let mut runs: Vec<(u32, u64)> = Vec::new();
        for chunk in chunks {
            let length = match &chunk.insert {
                yrs::Out::Any(yrs::Any::String(text)) => text.len() as u32,
                _ => continue,
            };
            let client = chunk.ychange.map_or(0, |change| change.id.client.get());
            match runs.last_mut() {
                Some((run, last)) if *last == client => *run += length,
                _ => runs.push((length, client)),
            }
        }
        runs
    }

    pub fn undo_manager(&self, origin: &str) -> TextUndo {
        let mut manager = yrs::UndoManager::with_options(yrs::undo::Options {
            capture_timeout_millis: 500,
            tracked_origins: Default::default(),
            capture_transaction: None,
            timestamp: std::sync::Arc::new(crate::now_ms),
            init_undo_stack: Vec::new(),
            init_redo_stack: Vec::new(),
        });
        manager.expand_scope(&self.doc, &self.text);
        manager.include_origin(origin);
        TextUndo {
            manager,
            doc: self.clone(),
        }
    }
}

impl fmt::Debug for TextDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TextDoc({:?})", self.text())
    }
}

pub struct TextUndo {
    manager: yrs::UndoManager,
    doc: TextDoc,
}

impl TextUndo {
    pub fn undo(&mut self) -> Option<Vec<u8>> {
        let before = self.doc.doc.transact().state_vector();
        self.manager
            .undo_blocking()
            .then(|| self.doc.updates_since(&before))
    }

    pub fn redo(&mut self) -> Option<Vec<u8>> {
        let before = self.doc.doc.transact().state_vector();
        self.manager
            .redo_blocking()
            .then(|| self.doc.updates_since(&before))
    }

    pub fn stop(&mut self) {
        self.manager.reset();
    }
}

pub fn diff_splices(old: &str, new: &str) -> Vec<Splice> {
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = old.as_bytes()[prefix..]
        .iter()
        .rev()
        .zip(new.as_bytes()[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let removed = old.len() - prefix - suffix;
    let inserted = new[prefix..new.len() - suffix].to_owned();
    if removed == 0 && inserted.is_empty() {
        return Vec::new();
    }
    vec![Splice {
        at: prefix as u32,
        removed: removed as u32,
        inserted,
    }]
}

pub fn line_splices(old: &str, new: &str) -> Vec<Splice> {
    let split = |text: &str| -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        let mut start = 0;
        for (at, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                lines.push((start, at + 1));
                start = at + 1;
            }
        }
        if start < text.len() {
            lines.push((start, text.len()));
        }
        lines
    };
    let (a, b) = (split(old), split(new));
    fn line(text: &str, range: (usize, usize)) -> &str {
        &text[range.0..range.1]
    }
    let mut head = 0;
    while head < a.len() && head < b.len() && line(old, a[head]) == line(new, b[head]) {
        head += 1;
    }
    let mut tail = 0;
    while tail < a.len() - head
        && tail < b.len() - head
        && line(old, a[a.len() - 1 - tail]) == line(new, b[b.len() - 1 - tail])
    {
        tail += 1;
    }
    let (am, bm) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    if am.len() * bm.len() > 4_000_000 {
        return diff_splices(old, new);
    }
    let (n, m) = (am.len(), bm.len());
    let mut lcs = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * (m + 1) + j] = if line(old, am[i]) == line(new, bm[j]) {
                lcs[(i + 1) * (m + 1) + j + 1] + 1
            } else {
                lcs[(i + 1) * (m + 1) + j].max(lcs[i * (m + 1) + j + 1])
            };
        }
    }
    let start_of = |lines: &[(usize, usize)], at: usize, len: usize| {
        lines.get(at).map_or(len, |range| range.0)
    };
    let mut splices = Vec::new();
    let (mut i, mut j) = (0, 0);
    let (mut hunk_i, mut hunk_j) = (None::<usize>, 0);
    let mut flush = |i: usize, j: usize, hunk_i: &mut Option<usize>, hunk_j: usize| {
        if let Some(from) = hunk_i.take() {
            let at = start_of(&a, head + from, old.len());
            let end = start_of(&a, head + i, old.len());
            let ins_from = start_of(&b, head + hunk_j, new.len());
            let ins_end = start_of(&b, head + j, new.len());
            splices.push(Splice {
                at: at as u32,
                removed: (end - at) as u32,
                inserted: new[ins_from..ins_end].to_owned(),
            });
        }
    };
    while i < n || j < m {
        if i < n && j < m && line(old, am[i]) == line(new, bm[j]) {
            flush(i, j, &mut hunk_i, hunk_j);
            i += 1;
            j += 1;
            continue;
        }
        if hunk_i.is_none() {
            hunk_i = Some(i);
            hunk_j = j;
        }
        if j < m && (i == n || lcs[i * (m + 1) + j + 1] >= lcs[(i + 1) * (m + 1) + j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
    flush(i, j, &mut hunk_i, hunk_j);
    splices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spliced(old: &str, splices: &[Splice]) -> String {
        let mut text = old.to_owned();
        for splice in splices.iter().rev() {
            let at = splice.at as usize;
            text.replace_range(at..at + splice.removed as usize, &splice.inserted);
        }
        text
    }

    #[test]
    fn line_splices_separate_distant_edits() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\nd\nE\nf\n";
        let splices = line_splices(old, new);
        assert_eq!(splices.len(), 2, "{splices:?}");
        assert_eq!(spliced(old, &splices), new);
        for (old, new) in [("", "x\n"), ("x\n", ""), ("a\nb", "a\nc"), ("same", "same")] {
            assert_eq!(
                spliced(old, &line_splices(old, new)),
                new,
                "{old:?} → {new:?}"
            );
        }
    }

    fn exchange(a: &TextDoc, b: &TextDoc) {
        let to_b = a.updates_since_encoded(&b.state_vector()).unwrap();
        let to_a = b.updates_since_encoded(&a.state_vector()).unwrap();
        b.apply(&to_b).unwrap();
        a.apply(&to_a).unwrap();
    }

    #[test]
    fn concurrent_typing_converges() {
        let a = TextDoc::new(1);
        a.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "local x = 1\n".into(),
            },
            "a",
        );
        let b = TextDoc::from_updates(2, [a.encode().as_slice()]).unwrap();
        a.splice(
            &Splice {
                at: 6,
                removed: 1,
                inserted: "speed".into(),
            },
            "a",
        );
        b.splice(
            &Splice {
                at: 10,
                removed: 1,
                inserted: "42".into(),
            },
            "b",
        );
        exchange(&a, &b);
        assert_eq!(a.text(), "local speed = 42\n");
        assert_eq!(b.text(), a.text());
    }

    #[test]
    fn undo_removes_only_own_characters() {
        let a = TextDoc::new(1);
        let mut undo = a.undo_manager("me");
        a.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "mine ".into(),
            },
            "me",
        );
        let b = TextDoc::from_updates(2, [a.encode().as_slice()]).unwrap();
        b.splice(
            &Splice {
                at: 5,
                removed: 0,
                inserted: "theirs".into(),
            },
            "them",
        );
        exchange(&a, &b);
        let update = undo.undo().expect("undid");
        b.apply(&update).unwrap();
        assert_eq!(a.text(), "theirs");
        assert_eq!(b.text(), "theirs");
    }

    #[test]
    fn anchor_follows_character() {
        let a = TextDoc::new(1);
        a.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "abcdef".into(),
            },
            "a",
        );
        let anchor = a.anchor(3, true).unwrap();
        a.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "XY".into(),
            },
            "a",
        );
        assert_eq!(a.resolve(&anchor), Some(5));
    }

    #[test]
    fn attribution_names_each_writer() {
        let a = TextDoc::new(7);
        a.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "aaa".into(),
            },
            "a",
        );
        let b = TextDoc::from_updates(9, [a.encode().as_slice()]).unwrap();
        b.splice(
            &Splice {
                at: 3,
                removed: 0,
                inserted: "bb".into(),
            },
            "b",
        );
        assert_eq!(b.attribution(), vec![(3, 7), (2, 9)]);
    }

    #[test]
    fn set_text_keeps_concurrent_edits() {
        let a = TextDoc::new(1);
        a.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "one\ntwo\nthree\n".into(),
            },
            "a",
        );
        let b = TextDoc::from_updates(2, [a.encode().as_slice()]).unwrap();
        a.set_text("ONE\ntwo\nthree\n", "disk");
        b.splice(
            &Splice {
                at: 13,
                removed: 0,
                inserted: "!".into(),
            },
            "b",
        );
        exchange(&a, &b);
        assert_eq!(a.text(), "ONE\ntwo\nthree!\n");
        assert_eq!(b.text(), a.text());
    }

    #[test]
    fn diff_splices_counts_characters() {
        assert_eq!(
            diff_splices("héllo", "hélp"),
            vec![Splice {
                at: 4,
                removed: 2,
                inserted: "p".into()
            }]
        );
        assert!(diff_splices("same", "same").is_empty());
        assert_eq!(
            diff_splices("aé", "aè"),
            vec![Splice {
                at: 1,
                removed: 2,
                inserted: "è".into()
            }]
        );
    }

    #[test]
    fn editor_client_ids_resolve_to_replica() {
        let (ana, mia) = (0x1234_5678_9abc_u64, 0x0fed_cba9_8765_u64);
        for slot in [1, 2, 200, 255] {
            let client = super::editor_client(ana, slot);
            assert_ne!(client, ana);
            assert_eq!(super::replica_of(client, [mia, ana]), Some(ana));
        }
        assert_eq!(
            super::replica_of(mia, [ana, mia]),
            Some(mia),
            "the shared document's client"
        );
        assert_eq!(super::replica_of(42, [ana, mia]), None);
        assert_ne!(super::editor_client(ana, 1), super::editor_client(ana, 2));
    }

    #[test]
    fn splice_expands_to_character_boundaries() {
        let doc = TextDoc::new(1);
        doc.splice(
            &Splice {
                at: 0,
                removed: 0,
                inserted: "aéb".into(),
            },
            "x",
        );
        doc.splice(
            &Splice {
                at: 2,
                removed: 0,
                inserted: "X".into(),
            },
            "x",
        );
        assert_eq!(doc.text(), "aXéb");
        doc.splice(
            &Splice {
                at: 3,
                removed: 1,
                inserted: String::new(),
            },
            "x",
        );
        assert_eq!(doc.text(), "aXb");
    }
}
