use super::*;

const BATCH_PREFIX: &str = "batch:";

impl<P: Policy> Document<P> {
    pub(super) fn history_snapshot(&mut self) -> Result<Snapshot> {
        self.arena.flush_poses();
        let previous = self.snapshot.as_ref().or_else(|| {
            self.history[..self.history_cursor]
                .iter()
                .rev()
                .flat_map(|entry| [&entry.after, &entry.before])
                .find_map(|state| match state {
                    HistoryState::Document(snapshot) => Some(snapshot),
                    _ => None,
                })
        });
        Ok(Snapshot::of(self.arena.share(), previous))
    }

    pub fn changes_since(&self, revision: u64) -> Option<Vec<&changes::ChangeRecord>> {
        self.change_log.since(revision, self.revision)
    }

    pub fn end_coalescing(&mut self) {
        if let Some(last) = self.history.last_mut() {
            last.coalesce_key = None;
        }
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    pub fn preview_end(&self) -> Option<&PreviewEnd> {
        self.preview_end.as_ref()
    }

    pub fn preview_begin(&mut self, label: &str, owner: &str) -> Result<u64> {
        if let Some(reason) = &self.locked {
            return Err(anyhow!("{reason}"));
        }
        if let Some(open) = &self.preview {
            if open.owner != owner {
                return Err(anyhow!(
                    "{}",
                    tr!(
                        P,
                        "document.messages.preview_progress_label_wait_completion",
                        label = open.label
                    )
                ));
            }
            self.end_preview_committing("a new session began")?;
        }
        let base = match &self.snapshot {
            Some(snapshot) => snapshot.clone(),
            None => {
                let snapshot = self.history_snapshot()?;
                self.snapshot = Some(snapshot.clone());
                snapshot
            }
        };
        self.preview_serial += 1;
        self.preview = Some(Preview {
            serial: self.preview_serial,
            label: label.to_owned(),
            owner: owner.to_owned(),
            base,
            base_selection: self.selection.clone(),
            changes: Default::default(),
            subjects: BTreeSet::new(),
            touched: false,
            view_only: false,
        });
        Ok(self.preview_serial)
    }

    pub fn preview_shows_only(&mut self) {
        if let Some(preview) = self.preview.as_mut() {
            preview.view_only = true;
        }
    }

    pub fn preview_apply<T>(
        &mut self,
        replace: bool,
        act: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if self.preview.is_none() {
            return Err(anyhow!(
                "{}",
                tr!(P, "document.labels.no_active_edit_session")
            ));
        }
        if replace {
            self.preview_rewind()?;
        }
        self.previewing = true;
        let result = act(self);
        self.previewing = false;
        result
    }

    pub(super) fn preview_rewind(&mut self) -> Result<()> {
        let Some(preview) = self.preview.as_ref() else {
            return Ok(());
        };
        if !preview.touched {
            return Ok(());
        }
        let (base, selection, label, undone) = (
            preview.base.clone(),
            preview.base_selection.clone(),
            preview.label.clone(),
            preview.changes.inverse(),
        );
        self.restore(&HistoryState::Document(base))?;
        let mut set = undone;
        self.settle_changes(&mut set, BTreeSet::new());
        self.change_log.push(changes::ChangeRecord {
            revision: self.revision,
            kind: changes::ChangeKind::Preview,
            label,
            set,
        });
        self.set_selection(selection);
        if let Some(preview) = self.preview.as_mut() {
            preview.changes = Default::default();
            preview.subjects.clear();
            preview.touched = false;
        }
        Ok(())
    }

    pub(crate) fn settle_preview(&mut self) -> Result<()> {
        if !self.previewing && self.preview.is_some() {
            self.end_preview_committing("another edit came first")?;
        }
        Ok(())
    }

    pub fn preview_commit(&mut self) -> Result<bool> {
        self.end_preview_committing("committed")
    }

    pub(super) fn end_preview_committing(&mut self, reason: &str) -> Result<bool> {
        let Some(preview) = self.preview.take() else {
            return Ok(false);
        };
        self.preview_end = Some(PreviewEnd {
            serial: preview.serial,
            owner: preview.owner.clone(),
            reason: reason.to_owned(),
        });
        if !preview.touched {
            return Ok(false);
        }
        let after = match &self.snapshot {
            Some(snapshot) => snapshot.clone(),
            None => self.history_snapshot()?,
        };
        self.snapshot = Some(after.clone());
        let before = HistoryState::Document(preview.base);
        let after = HistoryState::Document(after);
        let changed = before != after;
        self.record_edit(
            preview.label,
            None,
            before,
            after,
            preview.changes,
            preview.subjects,
        );
        Ok(changed)
    }

    pub fn preview_cancel(&mut self) -> Result<bool> {
        self.end_preview("cancelled")
    }

    pub fn preview_cancel_because(&mut self, reason: &str) -> Result<bool> {
        self.end_preview(reason)
    }

    pub(super) fn end_preview(&mut self, reason: &str) -> Result<bool> {
        if self.preview.is_none() {
            return Ok(false);
        }
        self.preview_rewind()?;
        let preview = self.preview.take().expect("checked above");
        self.preview_end = Some(PreviewEnd {
            serial: preview.serial,
            owner: preview.owner,
            reason: reason.to_owned(),
        });
        Ok(true)
    }

    pub fn follow_changes(&mut self) {
        if self.prints.is_none() {
            self.prints = Some(changes::Prints::of(&self.arena));
        }
    }

    pub(super) fn settle_changes(
        &mut self,
        set: &mut changes::ChangeSet,
        ids: BTreeSet<InstanceId>,
    ) {
        let Some(prints) = self.prints.as_mut() else {
            return;
        };
        if set.everything {
            prints.rebuild(&self.arena);
            return;
        }
        let mut ids = ids;
        ids.extend(set.added.keys().copied());
        ids.extend(set.removed.keys().copied());
        ids.extend(set.changed.keys().copied());
        prints.settle(&self.arena, &ids, set);
    }

    pub fn history(&self) -> &[HistoryEntry] {
        &self.history
    }

    pub fn can_undo(&self) -> bool {
        self.history_cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        self.history_cursor < self.history.len()
    }

    pub fn history_cursor(&self) -> usize {
        self.history_cursor
    }

    pub fn steps_recorded(&self) -> u64 {
        self.steps_recorded
    }

    pub fn undo_label(&self) -> Option<&str> {
        let mut index = self.history_cursor.checked_sub(1)?;
        while index > 0 && self.history[index].joined {
            index -= 1;
        }
        Some(self.history[index].label.as_str())
    }

    pub fn undo_subjects(&self) -> Vec<InstanceId> {
        let Some(entry) = self
            .history_cursor
            .checked_sub(1)
            .map(|index| &self.history[index])
        else {
            return Vec::new();
        };
        if entry.changes.everything {
            return Vec::new();
        }
        entry
            .subjects
            .iter()
            .copied()
            .filter(|id| self.arena.get(*id).is_some())
            .take(64)
            .collect()
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.history
            .get(self.history_cursor)
            .map(|entry| entry.label.as_str())
    }

    pub fn is_dirty(&self) -> bool {
        let place_steps = |from: usize, to: usize| {
            self.history[from.min(to)..from.max(to)]
                .iter()
                .any(|entry| !matches!(entry.after, HistoryState::External(_)))
        };
        let moved = match self.saved_cursor {
            Some(saved) => saved != self.history_cursor && place_steps(saved, self.history_cursor),
            None => true,
        };
        moved
            || self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.touched && !preview.view_only)
    }

    pub fn record_external(&mut self, label: &str, token: u64) {
        if self.preview.is_some() {
            let _ = self.end_preview_committing("an external step");
        }
        if self
            .saved_cursor
            .is_some_and(|saved| saved > self.history_cursor)
        {
            self.saved_cursor = None;
        }
        self.history.truncate(self.history_cursor);
        self.history.push(HistoryEntry {
            label: label.to_owned(),
            coalesce_key: None,
            before: HistoryState::External(token),
            after: HistoryState::External(token),
            changes: changes::ChangeSet::default(),
            subjects: BTreeSet::new(),
            joined: false,
        });
        self.history_cursor = self.history.len();
        self.steps_recorded += 1;
        self.forget_oldest_past_budget();
    }

    pub fn last_external(&self) -> Option<u64> {
        if self.history_cursor != self.history.len() || self.preview.is_some() {
            return None;
        }
        match self.history.last().map(|entry| &entry.after) {
            Some(HistoryState::External(token)) => Some(*token),
            _ => None,
        }
    }

    pub fn take_external(&mut self) -> Option<(u64, bool)> {
        self.external_moved.take()
    }

    pub fn mark_saved(&mut self) {
        self.saved_cursor = Some(self.history_cursor);
    }

    pub fn save_mark(&self) -> SaveMark {
        SaveMark {
            document: self.load_token,
            cursor: self.history_cursor,
            revision: self.revision,
        }
    }

    pub fn mark_saved_at(&mut self, mark: SaveMark) {
        if self.load_token != mark.document {
            return;
        }
        self.saved_cursor = if self.revision == mark.revision {
            Some(mark.cursor)
        } else {
            None
        };
    }

    pub fn mark_unsaved(&mut self) {
        self.saved_cursor = None;
    }

    pub fn transaction<T>(
        &mut self,
        label: &str,
        act: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.transaction_keyed(label, None, act)
    }

    pub fn transaction_keyed<T>(
        &mut self,
        label: &str,
        merge: Option<String>,
        act: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let mut staged = Self::from_arena(self.arena.share())?;
        staged.arena.drain_events();
        let ids: BTreeMap<InstanceId, InstanceId> =
            self.arena.iter().map(|node| (node.id, node.id)).collect();
        let selection: Vec<InstanceId> =
            self.selection().filter(|id| ids.contains_key(id)).collect();
        staged.staged_ids = Some(ids);
        staged.set_selection(selection);
        staged.arena.drain_events();
        let mark = staged.arena.mutation_mark();
        let result = act(&mut staged)?;
        if find_root::<P>(&staged.arena)? != self.root {
            return Err(anyhow!(
                "{}",
                tr!(
                    P,
                    "document.errors.automation_cannot_replace_data_model_root"
                )
            ));
        }
        let selection = staged.selection.clone();
        self.rebuild_mark = Some(mark);
        self.rebuild_changes = Some(staged.change_log.merged());
        self.edit_internal(label.to_owned(), merge, |arena| {
            *arena = staged.arena;
            Ok(())
        })?;
        self.set_selection(selection);
        Ok(result)
    }

    pub fn edit<T>(
        &mut self,
        label: impl Into<String>,
        mutate: impl FnOnce(&mut InstanceArena) -> Result<T>,
    ) -> Result<T> {
        self.edit_internal(label.into(), None, mutate)
    }

    pub fn edit_coalesced<T>(
        &mut self,
        label: impl Into<String>,
        mutate: impl FnOnce(&mut InstanceArena) -> Result<T>,
    ) -> Result<T> {
        let label = label.into();
        self.edit_internal(label.clone(), Some(label), mutate)
    }

    pub fn edit_coalesced_for<T>(
        &mut self,
        id: InstanceId,
        label: impl Into<String>,
        mutate: impl FnOnce(&mut InstanceArena) -> Result<T>,
    ) -> Result<T> {
        let label = label.into();
        self.edit_internal(label.clone(), Some(format!("{id}:{label}")), mutate)
    }

    pub fn edit_coalesced_on<T>(
        &mut self,
        id: InstanceId,
        what: &str,
        label: impl Into<String>,
        mutate: impl FnOnce(&mut InstanceArena) -> Result<T>,
    ) -> Result<T> {
        self.edit_internal(label.into(), Some(format!("{id}:{what}")), mutate)
    }

    pub fn batched<T>(&mut self, label: impl Into<String>, act: impl FnOnce(&mut Self) -> T) -> T {
        self.batch_serial += 1;
        let key = format!("{BATCH_PREFIX}{}:{}", self.batch_serial, label.into());
        let previous = self.batch.replace(key.clone());
        let result = act(self);
        self.batch = previous;
        self.end_batch(&key);
        result
    }

    pub(super) fn end_batch(&mut self, key: &str) {
        if self.history_cursor == self.history.len()
            && self.history.last().is_some_and(|entry| {
                entry.coalesce_key.as_deref() == Some(key) && entry.before == entry.after
            })
        {
            self.history.pop();
            self.history_cursor = self.history.len();
            if self
                .saved_cursor
                .is_some_and(|saved| saved > self.history_cursor)
            {
                self.saved_cursor = None;
            }
        }
    }

    pub fn lock(&mut self, reason: Option<String>) {
        self.locked = reason;
    }

    pub fn locked(&self) -> Option<&str> {
        self.locked.as_deref()
    }

    pub(super) fn edit_internal<T>(
        &mut self,
        label: String,
        coalesce_key: Option<String>,
        mutate: impl FnOnce(&mut InstanceArena) -> Result<T>,
    ) -> Result<T> {
        if let Some(reason) = &self.locked {
            return Err(anyhow!("{reason}"));
        }
        let coalesce_key = self.batch.clone().or(coalesce_key);
        if !self.previewing && self.preview.is_some() {
            self.end_preview_committing("another edit came first")?;
        }
        let (rebuild_mark, rebuild_changes) =
            (self.rebuild_mark.take(), self.rebuild_changes.take());
        let before = match &self.snapshot {
            Some(snapshot) => snapshot.clone(),
            None => self.history_snapshot()?,
        };
        let before = HistoryState::Document(before);
        let first_new = self.arena.next_id();
        let mark = self.arena.mutation_mark();
        let result = match mutate(&mut self.arena) {
            Ok(result) => result,
            Err(error) => {
                self.restore(&before).with_context(|| {
                    tr!(
                        P,
                        "document.errors.failed_roll_back_unsuccessful_studio_command"
                    )
                })?;
                return Err(error);
            }
        };
        self.sync_definitions();
        let _ = asterune_game_core::instance::object::curve_mesh::sync(&mut self.arena);
        let _ = asterune_game_core::instance::object::curve_scatter::sync(&mut self.arena);
        self.sync_ground();
        asterune_game_core::layout::ensure_new_scene_ids(&mut self.arena, first_new);
        if self.collaborate.is_some() {
            for id in first_new..self.arena.next_id() {
                if self.arena.get(id).is_some() {
                    self.arena.ensure_unique_id(id);
                }
            }
        }
        if self.core_installed {
            core_scripts::sync_overlay(&mut self.arena, self.root);
        }
        let events = self.arena.drain_events();
        let mut changes = changes::ChangeSet::from_events(&self.arena, &events, first_new);
        if let Some(mut inner) = rebuild_changes {
            inner.merge(&changes);
            changes = inner;
        }
        let from_before = rebuild_mark.is_none();
        let mark = rebuild_mark.unwrap_or(mark);
        let touched: BTreeSet<InstanceId> = match &before {
            HistoryState::Document(snapshot)
                if from_before && self.arena.objects_written_since(mark).is_some() =>
            {
                let differences = self.arena.differences(&snapshot.arena);
                let written: Vec<InstanceId> = differences
                    .written
                    .into_iter()
                    .chain(differences.only_here)
                    .chain(self.arena.objects_written_since(mark).into_iter().flatten())
                    .collect();
                let parents: Vec<InstanceId> = written
                    .iter()
                    .chain(&differences.only_there)
                    .filter_map(|id| {
                        self.arena
                            .get(*id)
                            .or_else(|| snapshot.arena.get(*id))
                            .and_then(|node| node.parent)
                    })
                    .collect();
                written
                    .into_iter()
                    .chain(parents)
                    .filter(|id| {
                        self.arena
                            .get(*id)
                            .is_some_and(|node| node.mutation_revision() > mark)
                    })
                    .collect()
            }
            _ => self
                .arena
                .iter()
                .filter(|node| node.mutation_revision() > mark)
                .map(|node| node.id)
                .collect(),
        };
        let containing: BTreeSet<InstanceId> = touched
            .iter()
            .filter_map(|id| self.arena.get(*id).and_then(|node| node.parent))
            .collect();
        let subjects = touched.difference(&containing).copied().collect();
        if self.prints.is_some() {
            self.settle_changes(&mut changes, touched);
        }
        let after = match self.history_snapshot() {
            Ok(after) => after,
            Err(error) => {
                self.restore(&before).with_context(|| {
                    tr!(
                        P,
                        "document.errors.failed_roll_back_unsuccessful_studio_command"
                    )
                })?;
                return Err(error);
            }
        };
        self.snapshot = Some(after.clone());
        self.record_edit(
            label,
            coalesce_key,
            before,
            HistoryState::Document(after),
            changes,
            subjects,
        );
        Ok(result)
    }

    pub(super) fn record_edit(
        &mut self,
        label: String,
        coalesce_key: Option<String>,
        before: HistoryState,
        after: HistoryState,
        changes: changes::ChangeSet,
        touched: BTreeSet<InstanceId>,
    ) {
        let mut subjects = touched;
        if !changes.everything {
            subjects.extend(changes.changed.keys().chain(changes.added.keys()).copied());
        }
        if self.previewing
            && let Some(preview) = self.preview.as_mut()
        {
            if after != before {
                self.revision += 1;
                preview.touched = true;
                preview.changes.merge(&changes);
                preview.subjects.extend(subjects);
                self.change_log.push(changes::ChangeRecord {
                    revision: self.revision,
                    kind: changes::ChangeKind::Preview,
                    label: preview.label.clone(),
                    set: changes,
                });
            }
            return;
        }
        if after != before {
            self.revision += 1;
            self.change_log.push(changes::ChangeRecord {
                revision: self.revision,
                kind: changes::ChangeKind::Edit,
                label: label.clone(),
                set: changes.clone(),
            });
            if coalesce_key.is_some()
                && self.history_cursor == self.history.len()
                && self.history.last().is_some_and(|entry| {
                    entry.coalesce_key == coalesce_key
                        && match (&entry.after, &before) {
                            (HistoryState::Document(_), HistoryState::Document(_)) => true,
                            (HistoryState::Transforms(a), HistoryState::Transforms(b)) => {
                                a.iter().map(|(id, _)| id).eq(b.iter().map(|(id, _)| id))
                            }
                            _ => false,
                        }
                })
            {
                let batch = coalesce_key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(BATCH_PREFIX));
                if !batch && self.history.last().unwrap().before == after {
                    self.history.pop();
                    self.history_cursor = self.history.len();
                    if self
                        .saved_cursor
                        .is_some_and(|saved| saved > self.history_cursor)
                    {
                        self.saved_cursor = None;
                    }
                } else {
                    if self.saved_cursor == Some(self.history_cursor) {
                        self.saved_cursor = None;
                    }
                    let last = self.history.last_mut().unwrap();
                    last.after = after;
                    last.changes.merge(&changes);
                    last.subjects.extend(subjects);
                }
            } else {
                if self
                    .saved_cursor
                    .is_some_and(|saved| saved > self.history_cursor)
                {
                    self.saved_cursor = None;
                }
                self.history.truncate(self.history_cursor);
                self.history.push(HistoryEntry {
                    label,
                    coalesce_key,
                    before,
                    after,
                    changes,
                    subjects,
                    joined: false,
                });
                self.history_cursor = self.history.len();
            }
            self.steps_recorded += 1;
            self.forget_oldest_past_budget();
            self.prune_selection();
        }
    }

    pub fn history_bytes(&self) -> usize {
        self.history_bytes_from(0)
    }

    pub(super) fn forget_oldest_past_budget(&mut self) {
        self.forget_oldest_past_limits(MAX_HISTORY_ENTRIES, MAX_HISTORY_BYTES);
    }

    pub(super) fn forget_oldest_past_limits(&mut self, max_entries: usize, max_bytes: usize) {
        let mut dropped = 0;
        while self.history.len() - dropped > 1
            && (self.history.len() - dropped > max_entries
                || self.history_bytes_from(dropped) > max_bytes)
        {
            dropped += 1;
        }
        if dropped == 0 {
            return;
        }
        self.history.drain(..dropped);
        self.history_cursor = self.history_cursor.saturating_sub(dropped);
        self.saved_cursor = match self.saved_cursor {
            Some(saved) if saved >= dropped => Some(saved - dropped),
            _ => None,
        };
    }

    pub(super) fn history_bytes_from(&self, skip: usize) -> usize {
        let mut total = 0;
        let mut previous: Option<&Snapshot> = None;
        for entry in &self.history[skip..] {
            for state in [&entry.before, &entry.after] {
                if let HistoryState::Document(snapshot) = state {
                    if !previous.is_some_and(|last| Arc::ptr_eq(&last.arena, &snapshot.arena)) {
                        total += snapshot.unshared_bytes;
                    }
                    previous = Some(snapshot);
                }
                if let HistoryState::Terrain(patch) = state {
                    total += patch.bytes();
                }
                if let HistoryState::Foliage(patch) = state {
                    total += patch.bytes();
                }
                if let HistoryState::Transforms(poses) = state {
                    total += poses.capacity() * std::mem::size_of::<(usize, TransformPose)>();
                }
            }
        }
        total
    }

    pub fn join_last_to(&mut self, label: &str) {
        let end = self.history.len();
        if self.history_cursor == end && end >= 2 && self.history[end - 2].label == label {
            self.history[end - 1].joined = true;
        }
    }

    fn at_joined_step(&self) -> bool {
        self.history
            .get(self.history_cursor)
            .is_some_and(|entry| entry.joined)
    }

    pub fn undo(&mut self) -> Result<bool> {
        let undone = self.undo_step()?;
        while undone && self.at_joined_step() && self.undo_step()? {}
        Ok(undone)
    }

    fn undo_step(&mut self) -> Result<bool> {
        self.external_moved = None;
        if self.preview.is_some() {
            return self.end_preview("cancelled by undo").map(|_| true);
        }
        if !self.can_undo() {
            return Ok(false);
        }
        let index = self.history_cursor - 1;
        let snapshot = self.history[index].before.clone();
        if let HistoryState::External(token) = snapshot {
            self.history_cursor = index;
            self.external_moved = Some((token, true));
            return Ok(true);
        }
        if self.collaborate_step(index, true)?.is_none() {
            self.restore(&snapshot)?;
        }
        self.history_cursor = index;
        self.prune_selection();
        let entry = &self.history[index];
        let (label, mut set) = (entry.label.clone(), entry.changes.inverse());
        self.settle_changes(&mut set, BTreeSet::new());
        self.change_log.push(changes::ChangeRecord {
            revision: self.revision,
            kind: changes::ChangeKind::Undo,
            label,
            set,
        });
        Ok(true)
    }

    pub fn redo(&mut self) -> Result<bool> {
        let redone = self.redo_step()?;
        while redone && self.at_joined_step() && self.redo_step()? {}
        Ok(redone)
    }

    fn redo_step(&mut self) -> Result<bool> {
        self.external_moved = None;
        if self.preview.is_some() {
            self.end_preview("cancelled by redo")?;
        }
        if !self.can_redo() {
            return Ok(false);
        }
        let snapshot = self.history[self.history_cursor].after.clone();
        if let HistoryState::External(token) = snapshot {
            self.history_cursor += 1;
            self.external_moved = Some((token, false));
            return Ok(true);
        }
        if self.collaborate_step(self.history_cursor, false)?.is_none() {
            self.restore(&snapshot)?;
        }
        let entry = &self.history[self.history_cursor];
        let (label, mut set) = (entry.label.clone(), entry.changes.clone());
        self.settle_changes(&mut set, BTreeSet::new());
        self.change_log.push(changes::ChangeRecord {
            revision: self.revision,
            kind: changes::ChangeKind::Redo,
            label,
            set,
        });
        self.history_cursor += 1;
        self.prune_selection();
        Ok(true)
    }

    pub(super) fn restore(&mut self, snapshot: &HistoryState) -> Result<()> {
        match snapshot {
            HistoryState::External(_) => {}
            HistoryState::Terrain(patch) => self.restore_terrain(patch)?,
            HistoryState::Foliage(patch) => self.restore_foliage(patch)?,
            HistoryState::Transforms(poses) => {
                let ids: Vec<_> = self
                    .arena
                    .iter()
                    .filter(|node| node.archivable)
                    .map(|node| node.id)
                    .collect();
                let mut writes = Vec::with_capacity(poses.len());
                for (reference, pose) in poses {
                    let id = *ids.get(*reference).ok_or_else(|| {
                        anyhow!(
                            "{}",
                            tr!(P, "document.labels.transform_history_target_missing")
                        )
                    })?;
                    let node = self.arena.get(id).ok_or_else(|| {
                        anyhow!(
                            "{}",
                            tr!(P, "document.labels.transform_history_target_missing")
                        )
                    })?;
                    let fits = matches!(
                        (pose, TransformPose::read_node(&node.component)),
                        (
                            TransformPose::Object { .. },
                            Some(TransformPose::Object { .. })
                        ) | (TransformPose::Placed(_), Some(TransformPose::Placed(_)))
                    );
                    if !fits {
                        return Err(anyhow!(
                            "{}",
                            tr!(
                                P,
                                "document.messages.transform_history_target_not_match_moved_instance"
                            )
                        ));
                    }
                    writes.push((id, pose));
                }
                for (id, pose) in writes {
                    if let Some(node) = self.arena.get_mut(id) {
                        pose.write(&mut node.component);
                    }
                }
                self.sync_ground();
                self.snapshot = None;
            }
            HistoryState::Document(snapshot) => {
                let mut arena = snapshot.arena.share();
                arena.reserve_ids(self.arena.next_id());
                let root = find_root::<P>(&arena)?;
                self.arena = arena;
                self.root = root;
                self.snapshot = Some(snapshot.clone());
                self.sync_definitions();
                self.sync_ground();
                self.arena.drain_events();
            }
        }
        self.revision += 1;
        Ok(())
    }
}
