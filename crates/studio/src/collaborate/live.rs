use asterune_platform::time::{Duration, Instant};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Result, anyhow};
use asterune_collaborate_protocol::client::{Replica, ReplicaEvent, Target, TokenStore};
use asterune_collaborate_protocol::model::RecordDiff;
use asterune_collaborate_protocol::pending::PendingLog;
use asterune_collaborate_protocol::presence::Participant;
use asterune_collaborate_protocol::session::Update;
use asterune_collaborate_protocol::wire::{ClientMsg, Formats, ServerMsg};
use asterune_collaborate_protocol::{
    Author, Clash, DocKey, Op, RecordId, RegionEvent, RegionKey, Session, State, TextDoc,
};
use asterune_game_core::blobs::{BlobHash, BlobKind, BlobStore};
use asterune_studio_document::document::Captured;

use super::files::{self, Files, Outgoing};
use super::folder::{self, CollaborateBlobs, CollaborateLink};
use super::history::History;
use super::presence::{Others, Outbound};
use super::social::Social;

const FILES_EVERY: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Connecting,
    Live,
    Offline(String),
    Refused(String),
}

#[derive(Debug, Default)]
pub(crate) struct Incoming {
    pub all: bool,
    pub records: Vec<RecordId>,
    pub json: Vec<String>,
    pub texts: Vec<(DocKey, Vec<u8>)>,
    pub regions: bool,
    pub changed: bool,
    pub presence: bool,
    pub social: bool,
    pub history: bool,
    pub test: bool,
    pub branches: bool,
    pub members: bool,
}

pub(crate) fn formats() -> Formats {
    let version = asterune_studio_services::VERSION;
    let sdk = version.split('.').take(2).collect::<Vec<_>>().join(".");
    Formats {
        scene: asterune_game_core::layout::manifest::FORMAT as u32,
        region: 1,
        cell: 1,
        sdk,
    }
}

fn changed_ids(update: &Update) -> impl Iterator<Item = RecordId> + '_ {
    update.diff.records.iter().map(|change| match change {
        RecordDiff::Added(record) | RecordDiff::Removed(record) => record.id,
        RecordDiff::Changed { new, .. } => new.id,
    })
}

pub(crate) const TEXT_ORIGIN: &str = "me";

pub(crate) struct Live {
    pub root: PathBuf,
    pub link: CollaborateLink,
    replica: Replica,
    pub blobs: CollaborateBlobs,
    pub status: Status,
    pub joined: bool,
    pub retry: Vec<RecordId>,
    pub retry_at: Option<Instant>,
    pub retry_all: bool,
    pub clashes: Vec<Clash>,
    pub refused_edits: Vec<String>,
    pub captured: u64,
    pub capture_failed: Option<u64>,
    pub mirrored: u64,
    pub regions: std::collections::VecDeque<(RegionKey, Vec<u8>, RegionEvent)>,
    regions_loading: Option<Receiver<Result<Vec<(RegionKey, Vec<u8>, RegionEvent)>, String>>>,
    pub changed_at: Instant,
    pub outbound: Outbound,
    pub others: Others,
    pub social: Social,
    pub history: History,
    pub agents: super::agents::Agents,
    pub tests: super::test::CollaborateTests,
    pub branches: super::branches::Branches,
    pasts: Sender<u64>,
    pasts_fetched: Receiver<(u64, Result<State, String>)>,
    files: Files,
    json_synced: HashMap<String, serde_json::Value>,
    files_at: Option<Instant>,
    files_due: BTreeSet<String>,
    files_waiting: BTreeSet<String>,
    files_fetching: HashSet<String>,
    pub files_all: bool,
    file_fetches: Sender<Vec<String>>,
    files_fetched: Receiver<String>,
    files_held: std::collections::HashMap<u64, Vec<Op>>,
    tickets: u64,
    uploads: Sender<Upload>,
    upload_failures: Receiver<(String, Vec<(BlobHash, Arc<[u8]>)>)>,
    uploaded: Receiver<(u64, bool)>,
    upload_retry: Vec<(BlobHash, Arc<[u8]>)>,
    upload_retry_at: Instant,
    fetches: Sender<Vec<(BlobKind, BlobHash)>>,
    fetched: Receiver<()>,
}

impl Live {
    pub(crate) fn open(
        root: &Path,
        link: CollaborateLink,
        tokens: Arc<TokenStore>,
    ) -> Result<Self> {
        let account = tokens
            .account()
            .ok_or_else(|| anyhow!("Sign in to {} to collaborate on this project", link.server))?;
        let me = Author {
            account: account.id as u64,
            device: link.replica,
            agent: None,
        };
        let (log, waiting, last) = PendingLog::open(&folder::pending_path(root))?;
        let (confirmed, seq) =
            folder::read_cache(root, link.replica).unwrap_or_else(|| (State::new(link.replica), 0));
        let session = Session::restore(me, confirmed, seq, waiting, last);
        let target = Target {
            project: link.project.clone(),
            workspace: link.workspace.clone(),
            formats: formats(),
            studio_version: asterune_studio_services::VERSION.to_owned(),
            replica: link.replica,
        };
        let replica = Replica::open(Arc::clone(&tokens), target, session, Some(log));
        let blobs = CollaborateBlobs::new(
            BlobStore::of_project(root),
            Arc::clone(&tokens),
            link.project.clone(),
            false,
        );
        let (uploads, failures, uploaded) = uploader(Arc::clone(&tokens), link.project.clone());
        let (file_fetches, files_fetched) =
            file_fetcher(root, Arc::clone(&tokens), link.project.clone());
        let (pasts, pasts_fetched) = past_fetcher(Arc::clone(&tokens), &link);
        let (fetches, fetched) = fetcher(CollaborateBlobs::new(
            BlobStore::of_project(root),
            Arc::clone(&tokens),
            link.project.clone(),
            true,
        ));
        Ok(Self {
            root: root.to_path_buf(),
            link,
            replica,
            blobs,
            status: Status::Connecting,
            joined: false,
            retry: Vec::new(),
            retry_at: None,
            retry_all: false,
            capture_failed: None,
            clashes: Vec::new(),
            refused_edits: Vec::new(),
            captured: 0,
            mirrored: 0,
            regions: std::collections::VecDeque::new(),
            regions_loading: None,
            changed_at: Instant::now(),
            outbound: Outbound::default(),
            others: Others::default(),
            social: Social::default(),
            history: History::default(),
            agents: super::agents::Agents::default(),
            tests: super::test::CollaborateTests::default(),
            branches: super::branches::Branches {
                review_next: super::folder::take_review_next(root),
                ..Default::default()
            },
            pasts,
            pasts_fetched,
            files: Files::open(root),
            json_synced: folder::read_json_synced(root),
            files_at: None,
            files_due: BTreeSet::new(),
            files_waiting: BTreeSet::new(),
            files_fetching: HashSet::new(),
            files_all: false,
            file_fetches,
            files_fetched,
            files_held: std::collections::HashMap::new(),
            tickets: 0,
            uploads,
            upload_failures: failures,
            uploaded,
            upload_retry: Vec::new(),
            upload_retry_at: Instant::now(),
            fetches,
            fetched,
        })
    }

    pub(crate) fn view(&self) -> &State {
        self.replica.session().view()
    }

    pub(crate) fn participants(&self) -> &[Participant] {
        self.replica.participants()
    }

    pub(crate) fn me(&self) -> Option<&Participant> {
        self.replica.me()
    }

    pub(crate) fn log_failure(&self) -> Option<&str> {
        self.replica.log_failure()
    }

    pub(crate) fn waiting(&self) -> usize {
        self.replica.session().pending_ops() + self.files_held.values().map(Vec::len).sum::<usize>()
    }

    pub(crate) fn text(&mut self, key: &DocKey) -> TextDoc {
        self.replica.session_mut().new_text(key)
    }

    pub(crate) fn send_text(&mut self, key: DocKey, update: Vec<u8>) {
        self.replica.edit(
            vec![Op::Text {
                doc: key,
                update: Some(update),
            }],
            "Typing",
            None,
        );
        self.changed_at = Instant::now();
    }

    pub(crate) fn send(&mut self, captured: Captured, label: &str) -> Vec<(DocKey, Vec<u8>)> {
        if !captured.blobs.is_empty() {
            let blobs = captured
                .blobs
                .into_iter()
                .map(|(_, hash, bytes)| (hash, bytes));
            let _ = self.uploads.send(Upload {
                blobs: blobs.collect(),
                ticket: None,
            });
        }
        let mut ops = captured.ops;
        let texts = captured
            .texts
            .into_iter()
            .map(|(id, text)| (DocKey::Script(id), text));
        let text_ops = self.replica.session_mut().text_ops(texts, TEXT_ORIGIN);
        let made = text_ops
            .iter()
            .filter_map(|op| match op {
                Op::Text {
                    doc,
                    update: Some(update),
                } => Some((doc.clone(), update.clone())),
                _ => None,
            })
            .collect();
        ops.extend(text_ops);
        for batch in folder::batches(ops) {
            self.replica.edit(batch, label, self.agents.acting);
        }
        self.changed_at = Instant::now();
        made
    }

    fn send_files(&mut self, out: Outgoing) {
        let mut ops = self.replica.session_mut().text_ops(out.texts, TEXT_ORIGIN);
        if out.blobs.is_empty() {
            ops.extend(out.ops);
        } else {
            self.tickets += 1;
            self.files_held.insert(self.tickets, out.ops);
            let _ = self.uploads.send(Upload {
                blobs: out.blobs,
                ticket: Some(self.tickets),
            });
        }
        self.edit_files(ops);
    }

    fn edit_files(&mut self, ops: Vec<Op>) {
        for batch in folder::batches(ops) {
            self.replica.edit(batch, "Files", None);
        }
        self.changed_at = Instant::now();
    }

    fn release_files(&mut self) {
        while let Ok((ticket, sent)) = self.uploaded.try_recv() {
            let Some(ops) = self.files_held.remove(&ticket) else {
                continue;
            };
            if sent {
                self.edit_files(ops);
            } else {
                for op in &ops {
                    if let Op::File { path, .. } = op {
                        self.files.forget(path);
                    }
                }
            }
        }
    }

    pub(crate) fn send_presence(&mut self) {
        if !self.replica.is_live() {
            return;
        }
        let due = self.outbound.due(Instant::now());
        if !due.is_empty() {
            self.replica.send(ClientMsg::Presence(due));
        }
    }

    pub(crate) fn file_due(&mut self, path: &str) {
        self.files_due.insert(path.to_owned());
    }

    pub(crate) fn share_files(&mut self) {
        let out = self.files.capture(self.replica.session().view());
        self.send_files(out);
        self.files.save();
    }

    pub(crate) fn sync_files(&mut self) {
        self.release_files();
        if !self.joined {
            return;
        }
        let mut arrived = false;
        while let Ok(hash) = self.files_fetched.try_recv() {
            self.files_fetching.remove(&hash);
            arrived = true;
        }
        let due = self.files_all || !self.files_due.is_empty() || arrived;
        if !due && self.files_at.is_some_and(|at| at.elapsed() < FILES_EVERY) {
            return;
        }
        self.files_at = Some(Instant::now());
        if self.read_only().is_none() {
            let out = self.files.capture(self.replica.session().view());
            if !out.is_empty() {
                self.send_files(out);
            }
        }
        let mut paths: BTreeSet<String> = if std::mem::take(&mut self.files_all) {
            self.files.every_path(self.replica.session().view())
        } else {
            let mut paths = std::mem::take(&mut self.files_due);
            paths.extend(self.files_waiting.iter().cloned());
            paths
        };
        for held in self.held_paths() {
            if paths.remove(&held) {
                self.files_due.insert(held);
            }
        }
        if !paths.is_empty() {
            let root = self.root.clone();
            let fetched = |hash: &str| {
                files::fetched_path(&root, hash)
                    .and_then(|path| asterune_platform::fs::read(path).ok())
            };
            let missing = self
                .files
                .write(self.replica.session().view(), paths, &fetched);
            let wanted: HashSet<&String> = missing.iter().map(|(_, hash)| hash).collect();
            if let Ok(entries) = asterune_platform::fs::read_dir(files::fetched_dir(&root)) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !wanted.contains(&name) && !self.files_fetching.contains(&name) {
                        let _ = asterune_platform::fs::remove_file(entry.path());
                    }
                }
            }
            self.files_waiting = missing.iter().map(|(path, _)| path.clone()).collect();
            let fetch: Vec<String> = missing
                .into_iter()
                .map(|(_, hash)| hash)
                .filter(|hash| self.files_fetching.insert(hash.clone()))
                .collect();
            if !fetch.is_empty() {
                let _ = self.file_fetches.send(fetch);
            }
        }
        self.files.save();
    }

    pub(crate) fn keep_mine(&mut self, clashes: &[Clash]) -> (Vec<RecordId>, Vec<String>) {
        self.clashes.retain(|held| !clashes.contains(held));
        let update = self.replica.keep_mine(clashes);
        self.files_changed(&update);
        self.regions.extend(update.regions.iter().cloned());
        (changed_ids(&update).collect(), update.diff.json.to_vec())
    }

    fn files_changed(&mut self, update: &Update) {
        self.files_due.extend(update.diff.files.iter().cloned());
        for key in update
            .diff
            .texts_added
            .iter()
            .chain(&update.diff.texts_removed)
        {
            if let DocKey::File(path) = key {
                self.files_due.insert(path.clone());
            }
        }
    }

    fn held_paths(&self) -> BTreeSet<String> {
        self.files_held
            .values()
            .flatten()
            .filter_map(|op| match op {
                Op::File { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn keep_theirs(&mut self, clashes: &[Clash]) {
        self.clashes.retain(|held| !clashes.contains(held));
        self.replica.keep_theirs(clashes);
    }

    pub(crate) fn poll(&mut self) -> Incoming {
        let mut incoming = Incoming::default();
        while let Ok((problem, blobs)) = self.upload_failures.try_recv() {
            self.refused_edits.push(problem);
            incoming.changed = true;
            if self.upload_retry.is_empty() {
                self.upload_retry_at = Instant::now() + UPLOAD_RETRY;
            }
            self.upload_retry.extend(blobs);
        }
        if !self.upload_retry.is_empty()
            && Instant::now() >= self.upload_retry_at
            && self.replica.is_live()
        {
            let _ = self.uploads.send(Upload {
                blobs: std::mem::take(&mut self.upload_retry),
                ticket: None,
            });
        }
        while let Ok((seq, result)) = self.pasts_fetched.try_recv() {
            self.history.fetched(seq, result);
            incoming.history = true;
        }
        self.send_test_frames();
        let tested = self.tests.revision;
        let branched = self.branches.revision;
        self.branches.poll();
        let unsaved = self.replica.log_failure().is_some();
        for event in self.replica.poll(Duration::ZERO) {
            match event {
                ReplicaEvent::Message(ServerMsg::CollaborateTest(message)) => {
                    let me = self.replica.me().map(|me| me.id);
                    self.tests.take(message, me);
                }
                ReplicaEvent::Update(update) => {
                    incoming.all |= update.reloaded && self.joined;
                    if !update.diff.is_empty() {
                        self.history.stale();
                        incoming.history = true;
                    }
                    incoming.records.extend(changed_ids(&update));
                    incoming.json.extend(update.diff.json.iter().cloned());
                    self.regions.extend(update.regions.iter().cloned());
                    incoming.regions |= !update.regions.is_empty();
                    self.files_changed(&update);
                    for (key, bytes) in &update.texts {
                        match key {
                            DocKey::Script(id) => incoming.records.push(*id),
                            DocKey::File(path) => {
                                self.files_due.insert(path.clone());
                            }
                        }
                        incoming.texts.push((key.clone(), bytes.clone()));
                    }
                    for (_, reason) in &update.rejected {
                        self.refused_edits.push(format!("{reason:?}"));
                        incoming.changed = true;
                    }
                    if !update.clashes.is_empty() {
                        for clash in update.clashes {
                            if !self.clashes.contains(&clash) {
                                self.clashes.push(clash);
                            }
                        }
                        incoming.changed = true;
                    }
                }
                ReplicaEvent::Welcome(welcome) => {
                    self.agents.welcome(&welcome);
                    self.others.welcome(&welcome.presence, Instant::now());
                    self.outbound.reset();
                    incoming.changed = true;
                    incoming.presence = true;
                    self.replica.send(ClientMsg::ChatHistory {
                        before: None,
                        limit: 100,
                    });
                    self.replica.send(ClientMsg::Comments);
                    self.replica.send(ClientMsg::Inbox);
                    self.replica.send(ClientMsg::Branches);
                }
                ReplicaEvent::Message(ServerMsg::Joined(participant)) => {
                    self.agents.learn(std::slice::from_ref(&participant));
                    incoming.changed = true;
                }
                ReplicaEvent::Message(ServerMsg::Left(person)) => {
                    self.others.left(person);
                    incoming.changed = true;
                    incoming.presence = true;
                }
                ReplicaEvent::Message(ServerMsg::Presence(presence)) => {
                    self.others.merge(&presence, Instant::now());
                    incoming.presence = true;
                }
                ReplicaEvent::Message(message) => {
                    self.agents.take(&message);
                    if matches!(message, ServerMsg::MembersChanged | ServerMsg::Rules(_)) {
                        incoming.members = true;
                        incoming.changed = true;
                    } else if self.branches.take(&message) {
                    } else if self.social.take(&message, Instant::now()) {
                        incoming.social = true;
                    } else if self.history.take(&message) {
                        incoming.history = true;
                    }
                }
                ReplicaEvent::Disconnected(reason) => {
                    self.status = Status::Offline(reason);
                    self.tests.disconnected();
                    self.history.disconnected();
                    incoming.changed = true;
                }
                ReplicaEvent::Refused { code, message } => {
                    self.status = Status::Refused(format!("{code:?}: {message}"));
                    incoming.changed = true;
                }
            }
        }
        let live = self.replica.is_live() && !self.replica.session().is_catching_up();
        if live && self.status != Status::Live {
            self.status = Status::Live;
            incoming.changed = true;
        }
        if live && !self.joined {
            self.joined = true;
            incoming.all = true;
            incoming.records.clear();
            self.retry.clear();
        }
        if !self.joined {
            incoming.records.clear();
        }
        if self.fetched.try_recv().is_ok() {
            while self.fetched.try_recv().is_ok() {}
            self.retry_at = Some(Instant::now());
        }
        if self.retry_at.is_some_and(|at| at <= Instant::now()) {
            self.retry_at = None;
            incoming.records.append(&mut self.retry);
            incoming.all |= std::mem::take(&mut self.retry_all);
        }
        if !incoming.records.is_empty() || incoming.all {
            self.changed_at = Instant::now();
        }
        self.send_test_frames();
        incoming.test = self.tests.revision != tested;
        incoming.branches = self.branches.revision != branched;
        if self.replica.log_failure().is_some() != unsaved {
            incoming.changed = true;
        }
        incoming
    }

    fn send_test_frames(&mut self) {
        if !self.replica.is_live() {
            return;
        }
        for message in self.tests.outgoing() {
            self.replica.send(message);
        }
    }

    pub(crate) fn take_back(&mut self, records: Vec<RecordId>) {
        self.retry.extend(records);
        self.retry_at = Some(Instant::now());
    }

    pub(crate) fn try_later(&mut self, records: Vec<RecordId>, all: bool) {
        self.retry_all |= all;
        self.retry.extend(records);
        let missing = self.blobs.take_missing();
        if missing.is_empty() {
            self.retry_at = Some(Instant::now() + Duration::from_secs(2));
        } else {
            let _ = self.fetches.send(missing);
            self.retry_at = Some(Instant::now() + Duration::from_secs(10));
        }
    }

    pub(crate) fn load_all_regions(&mut self) {
        let fetch = self.replica.all_regions();
        let (done, loaded) = std::sync::mpsc::channel();
        let failed = done.clone();
        let spawned = asterune_platform::thread::Builder::new()
            .name("collaborate-regions".into())
            .spawn(move || {
                let _ = done.send(fetch().map_err(|error| error.to_string()));
            });
        if let Err(error) = spawned {
            let _ = failed.send(Err(error.to_string()));
        }
        self.regions.clear();
        self.regions_loading = Some(loaded);
    }

    pub(crate) fn regions_loading(&self) -> bool {
        self.regions_loading.is_some()
    }

    pub(crate) fn all_regions(
        &mut self,
    ) -> Option<Result<Vec<(RegionKey, Vec<u8>, RegionEvent)>, String>> {
        let loaded = match self.regions_loading.as_ref()?.try_recv() {
            Ok(loaded) => loaded,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("the terrain fetch ended".to_owned())
            }
        };
        self.regions_loading = None;
        Some(loaded)
    }

    pub(crate) fn json_edits(&mut self, name: &str, on_disk: serde_json::Value) -> Vec<Op> {
        use asterune_collaborate_protocol::json_doc::JsonDoc;
        let base = match self.json_synced.get(name) {
            Some(synced) => JsonDoc::new(synced.clone()),
            None => self.view().json(name).cloned().unwrap_or_default(),
        };
        let ops = base
            .diff(&JsonDoc::new(on_disk.clone()))
            .into_iter()
            .map(|(path, value)| Op::Json {
                doc: name.to_owned(),
                path,
                value,
            })
            .collect();
        self.json_synced_as(name, on_disk);
        ops
    }

    pub(crate) fn json_edited(&self, name: &str, on_disk: &serde_json::Value) -> bool {
        self.json_synced
            .get(name)
            .is_some_and(|synced| synced != on_disk)
    }

    pub(crate) fn json_synced_as(&mut self, name: &str, value: serde_json::Value) {
        if self.json_synced.get(name) != Some(&value) {
            self.json_synced.insert(name.to_owned(), value);
            folder::write_json_synced(&self.root, &self.json_synced);
        }
    }

    pub(crate) fn say(&mut self, message: ClientMsg) -> bool {
        if !self.replica.is_live() {
            return false;
        }
        self.replica.send(message);
        true
    }

    pub(crate) fn fetch_past(&mut self, seq: u64) {
        self.history.want_past(seq);
        if self.history.past(seq).is_none() {
            self.history
                .pasts
                .insert(seq, super::history::Past::Fetching);
            let _ = self.pasts.send(seq);
        }
    }

    pub(crate) fn edit(&mut self, ops: Vec<Op>, label: &str) {
        if !ops.is_empty() {
            self.replica.edit(ops, label, self.agents.acting);
            self.changed_at = Instant::now();
        }
    }

    pub(crate) fn settled(&self) -> bool {
        let session = self.replica.session();
        self.joined
            && self.replica.is_live()
            && !session.is_catching_up()
            && session.pending_ops() == 0
            && self.clashes.is_empty()
            && self.files_held.is_empty()
    }

    pub(crate) fn read_only(&self) -> Option<String> {
        self.agents.rules.as_ref()?.read_only.clone()
    }

    pub(crate) fn confirmed(&self) -> (&State, u64) {
        let session = self.replica.session();
        (session.confirmed(), session.seq())
    }

    pub(crate) fn tokens(&self) -> Arc<TokenStore> {
        Arc::clone(&self.blobs.tokens)
    }

    pub(crate) fn reconnect(&mut self) {
        self.status = Status::Connecting;
        self.replica.retry();
    }

    pub(crate) fn keep(&mut self) {
        let session = self.replica.session();
        if let Err(error) = folder::write_cache(&self.root, session.confirmed(), session.seq()) {
            tracing::warn!(%error, "Failed to write Collaborate cache");
        }
        self.replica.compact_log();
        for path in self.held_paths() {
            self.files.forget(&path);
        }
        self.files.save();
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.keep();
    }
}

struct Upload {
    blobs: Vec<(BlobHash, Arc<[u8]>)>,
    ticket: Option<u64>,
}

const UPLOAD_RETRY: Duration = Duration::from_secs(30);

fn uploader(
    tokens: Arc<TokenStore>,
    project: String,
) -> (
    Sender<Upload>,
    Receiver<(String, Vec<(BlobHash, Arc<[u8]>)>)>,
    Receiver<(u64, bool)>,
) {
    let (sender, lists) = channel::<Upload>();
    let (failed, failures) = channel();
    let (done, finished) = channel();
    asterune_platform::thread::Builder::new()
        .name("collaborate-blobs".into())
        .spawn(move || {
            for list in lists {
                let mut tries = 0;
                let sent = loop {
                    match folder::upload_blobs(&tokens, &project, &list.blobs) {
                        Ok(()) => break true,
                        Err(error) if tries < 5 => {
                            tries += 1;
                            tracing::warn!(%error, "Failed to upload Collaborate blobs; retrying");
                            asterune_platform::thread::sleep(Duration::from_secs(2 << tries));
                        }
                        Err(error) => {
                            let again = match list.ticket {
                                Some(_) => Vec::new(),
                                None => list.blobs.clone(),
                            };
                            let _ = failed.send((format!("{error:#}"), again));
                            break false;
                        }
                    }
                };
                if let Some(ticket) = list.ticket {
                    let _ = done.send((ticket, sent));
                }
            }
        })
        .expect("a thread for Collaborate blobs");
    (sender, failures, finished)
}

fn file_fetcher(
    root: &Path,
    tokens: Arc<TokenStore>,
    project: String,
) -> (Sender<Vec<String>>, Receiver<String>) {
    let (sender, lists) = channel::<Vec<String>>();
    let (done, finished) = channel();
    let root = root.to_path_buf();
    asterune_platform::thread::Builder::new()
        .name("collaborate-files".into())
        .spawn(move || {
            for list in lists {
                for hash in list {
                    let fetched = tokens
                        .access()
                        .map_err(anyhow::Error::from)
                        .and_then(|token| {
                            let path = files::fetched_path(&root, &hash)
                                .ok_or_else(|| anyhow::anyhow!("invalid blob hash"))?;
                            let bytes = tokens.api().download_blob(&token, &project, &hash)?;
                            if let Some(parent) = path.parent() {
                                asterune_platform::fs::create_dir_all(parent)?;
                            }
                            asterune_fs::atomic::write(&path, &bytes)?;
                            Ok(())
                        });
                    if let Err(error) = fetched {
                        tracing::warn!(%error, %hash, "Failed to fetch Collaborate file");
                        asterune_platform::thread::sleep(Duration::from_secs(2));
                    }
                    let _ = done.send(hash);
                }
            }
        })
        .expect("a thread for Collaborate files");
    (sender, finished)
}

fn past_fetcher(
    tokens: Arc<TokenStore>,
    link: &CollaborateLink,
) -> (Sender<u64>, Receiver<(u64, Result<State, String>)>) {
    let (sender, asked) = channel::<u64>();
    let (done, finished) = channel();
    let (project, workspace, client) = (link.project.clone(), link.workspace.clone(), link.replica);
    asterune_platform::thread::Builder::new()
        .name("collaborate-history".into())
        .spawn(move || {
            for seq in asked {
                let result = tokens
                    .access()
                    .map_err(|error| error.to_string())
                    .and_then(|token| {
                        tokens
                            .api()
                            .state_at(&token, &project, &workspace, seq, client)
                            .map(|(state, _)| state)
                            .map_err(|error| error.to_string())
                    });
                let _ = done.send((seq, result));
            }
        })
        .expect("a thread for Collaborate history");
    (sender, finished)
}

fn fetcher(blobs: CollaborateBlobs) -> (Sender<Vec<(BlobKind, BlobHash)>>, Receiver<()>) {
    let (sender, lists) = channel::<Vec<(BlobKind, BlobHash)>>();
    let (done, finished) = channel();
    asterune_platform::thread::Builder::new()
        .name("collaborate-fetch".into())
        .spawn(move || {
            for list in lists {
                let mut failed = false;
                for (kind, hash) in list {
                    if !blobs.store.contains(kind, hash) {
                        failed |= blobs.fetch(kind, hash).is_err();
                    }
                }
                if failed {
                    asterune_platform::thread::sleep(Duration::from_secs(1));
                }
                let _ = done.send(());
            }
        })
        .expect("a thread for Collaborate blobs");
    (sender, finished)
}
