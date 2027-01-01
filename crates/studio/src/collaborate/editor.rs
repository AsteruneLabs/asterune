use asterune_collaborate_protocol::text::{Splice, TextDoc, TextUndo, diff_splices, editor_client};

const ORIGIN: &str = "editor";

pub(crate) struct Shown {
    doc: TextDoc,
    undo: TextUndo,
    waiting: Vec<Vec<u8>>,
}

impl Shown {
    pub(crate) fn of(shared: &TextDoc) -> Self {
        static SLOT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
        let slot = (SLOT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % u8::MAX) + 1;
        let doc = TextDoc::new(editor_client(shared.client(), slot));
        let _ = doc.apply(&shared.encode());
        let undo = doc.undo_manager(ORIGIN);
        Self {
            doc,
            undo,
            waiting: Vec::new(),
        }
    }

    pub(crate) fn text(&self) -> String {
        self.doc.text()
    }

    pub(crate) fn hear(&mut self, update: Vec<u8>) {
        self.waiting.push(update);
    }

    pub(crate) fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(crate) fn edit(&mut self, splices: &[Splice]) -> Option<Vec<Vec<u8>>> {
        self.typed(splices)?;
        Some(
            splices
                .iter()
                .map(|splice| self.doc.splice(splice, ORIGIN))
                .collect(),
        )
    }

    fn typed(&self, splices: &[Splice]) -> Option<String> {
        let mut text = self.doc.text();
        for splice in splices {
            let (at, end) = (
                splice.at as usize,
                splice.at as usize + splice.removed as usize,
            );
            if end > text.len() || !text.is_char_boundary(at) || !text.is_char_boundary(end) {
                return None;
            }
            text.replace_range(at..end, &splice.inserted);
        }
        Some(text)
    }

    pub(crate) fn refuse(&self, splices: &[Splice]) -> Option<Vec<Splice>> {
        Some(diff_splices(&self.typed(splices)?, &self.doc.text()))
    }

    pub(crate) fn undo(&mut self, redo: bool) -> Option<(Vec<u8>, Vec<Splice>)> {
        let before = self.doc.text();
        let update = if redo {
            self.undo.redo()
        } else {
            self.undo.undo()
        }?;
        Some((update, diff_splices(&before, &self.doc.text())))
    }

    pub(crate) fn catch_up(&mut self, shared: &TextDoc) -> Vec<Splice> {
        let mut patches = Vec::new();
        let mut take = |doc: &TextDoc, update: &[u8]| {
            let before = doc.text();
            if doc.apply(update).is_ok() {
                patches.extend(diff_splices(&before, &doc.text()));
            }
        };
        for update in std::mem::take(&mut self.waiting) {
            take(&self.doc, &update);
        }
        if self.doc.text() != shared.text()
            && let Ok(rest) = shared.updates_since_encoded(&self.doc.state_vector())
        {
            take(&self.doc, &rest);
        }
        patches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn splice(at: u32, removed: u32, inserted: &str) -> Splice {
        Splice {
            at,
            removed,
            inserted: inserted.into(),
        }
    }

    fn patched(text: &str, patches: &[Splice]) -> String {
        let mut text = text.to_owned();
        for patch in patches {
            let at = patch.at as usize;
            text.replace_range(at..at + patch.removed as usize, &patch.inserted);
        }
        text
    }

    #[test]
    fn others_typing_arrives_as_small_patches() {
        let shared = TextDoc::new(1);
        shared.splice(&splice(0, 0, "local a = 1\nlocal b = 2\n"), "seed");
        let mut shown = Shown::of(&shared);
        let theirs = shared.splice(&splice(10, 1, "10"), "them");
        shown.hear(theirs);
        let updates = shown.edit(&[splice(22, 1, "20")]).unwrap();
        for update in &updates {
            shared.apply(update).unwrap();
        }
        let editor = "local a = 1\nlocal b = 20\n";
        let patches = shown.catch_up(&shared);
        assert_eq!(patches.len(), 1);
        assert!(patches[0].at + patches[0].removed <= 11, "{patches:?}");
        assert_eq!(patched(editor, &patches), "local a = 10\nlocal b = 20\n");
        assert_eq!(shown.text(), shared.text());
    }

    #[test]
    fn undo_reverts_only_local_typing() {
        let shared = TextDoc::new(1);
        shared.splice(&splice(0, 0, "abc"), "seed");
        let mut shown = Shown::of(&shared);
        for update in shown.edit(&[splice(3, 0, "X")]).unwrap() {
            shared.apply(&update).unwrap();
        }
        shown.hear(shared.splice(&splice(0, 0, "Y"), "them"));
        let _ = shown.catch_up(&shared);
        assert_eq!(shown.text(), "YabcX");
        let (update, patch) = shown.undo(false).unwrap();
        shared.apply(&update).unwrap();
        assert_eq!(shown.text(), "Yabc");
        assert_eq!(shared.text(), "Yabc");
        assert_eq!(patched("YabcX", &patch), "Yabc");
        let (update, _) = shown.undo(true).unwrap();
        shared.apply(&update).unwrap();
        assert_eq!(shared.text(), "YabcX");
    }

    #[test]
    fn edit_off_character_boundary_is_rejected() {
        let shared = TextDoc::new(1);
        shared.splice(&splice(0, 0, "é"), "seed");
        let mut shown = Shown::of(&shared);
        assert!(shown.edit(&[splice(1, 0, "x")]).is_none());
        assert!(shown.edit(&[splice(2, 0, "x")]).is_some());
    }

    #[test]
    fn invalid_splice_rolls_back_batch() {
        let shared = TextDoc::new(1);
        shared.splice(&splice(0, 0, "aé"), "seed");
        let mut shown = Shown::of(&shared);
        assert!(
            shown
                .edit(&[splice(0, 0, "x"), splice(3, 0, "y")])
                .is_none()
        );
        assert_eq!(shown.text(), "aé");
    }
}
