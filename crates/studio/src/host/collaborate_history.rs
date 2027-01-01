use std::collections::{BTreeSet, HashMap};

use asterune_collaborate_protocol::clash::Key;
use asterune_collaborate_protocol::restore::{Scope, restore_ops, revert_ops};
use asterune_collaborate_protocol::wire::{ClientMsg, HistoryQuery};
use asterune_collaborate_protocol::{Author, DocKey, Op, RecordId, State};
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize};

use super::StudioHost;
use crate::collaborate::history::{Filter, PAGE, Past, line_clients};
use crate::i18n::tr;

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Label {
    pub label: String,
    pub count: u64,
}

/// A burst of one person's edits.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Row {
    #[serde(rename = "firstSeq")]
    pub first_seq: u64,
    #[serde(rename = "lastSeq")]
    pub last_seq: u64,
    pub account: u64,
    pub name: String,
    pub colour: String,
    /// Milliseconds since 1970.
    pub start: f64,
    #[serde(rename = "last")]
    pub finish: f64,
    pub labels: Vec<Label>,
    /// Affected items visible in this window.
    pub instances: Vec<u64>,
    /// Total number of affected records.
    pub records: u64,
    pub ops: u64,
    /// An agent's edits.
    pub agent: bool,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct VersionRow {
    pub id: u64,
    pub name: String,
    pub seq: u64,
    pub who: String,
    pub time: f64,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug, Default)]
pub(crate) struct FilterView {
    pub account: Option<u64>,
    pub instance: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct PastView {
    pub seq: u64,
    /// `fetching`, `ready` or `failed`.
    pub state: String,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct HistoryView {
    pub rows: Vec<Row>,
    pub versions: Vec<VersionRow>,
    pub more: bool,
    pub asking: bool,
    pub filter: FilterView,
    pub pasts: Vec<PastView>,
    /// The entry the open scene previews the project after (read-only).
    pub previewing: Option<u64>,
}

/// Last editor of an object field.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct FieldBlame {
    /// `name`, `parent`, a property's name, …
    pub field: String,
    pub account: u64,
    pub name: String,
    pub colour: String,
    pub time: f64,
    pub seq: u64,
}

/// Primary author of a script line. Line numbers start at 1.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct LineBlame {
    pub line: u64,
    pub account: Option<u64>,
    pub name: String,
    pub colour: String,
}

/// A record of a past state, as its tree shows it.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct TreeRow {
    pub record: String,
    pub name: String,
    pub class: String,
    pub depth: u64,
    /// The instance here, when it still is.
    pub instance: Option<u64>,
    /// `same`, `changed`, `removed` (gone since) or `added` (made since:
    /// not in the version).
    pub change: String,
}

/// Another difference between a version and now.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct OtherChange {
    /// `file`, `setting` or `text`.
    pub kind: String,
    pub label: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct VersionView {
    pub seq: u64,
    /// `fetching`, `ready` or `failed`.
    pub state: String,
    pub error: Option<String>,
    pub tree: Vec<TreeRow>,
    pub others: Vec<OtherChange>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Ask {
    pub older: Option<bool>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Named {
    pub name: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Of {
    pub id: u64,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct At {
    pub seq: u64,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Restore {
    pub seq: u64,
    pub records: Option<Vec<String>>,
    pub label: String,
}

/// One burst of edits to take back: the entries `firstSeq..=lastSeq`.
#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Revert {
    #[serde(rename = "firstSeq")]
    pub first_seq: u64,
    #[serde(rename = "lastSeq")]
    pub last_seq: u64,
    pub label: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct Reverted {
    /// `fetching` (the states around it are on their way: ask again once
    /// `onChanged` says so) or `done`.
    pub state: String,
    pub objects: u64,
    pub others: u64,
    /// Fields preserved because later edits changed them.
    pub kept: Vec<String>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Preview {
    pub seq: Option<u64>,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct Restored {
    /// Objects brought back or changed.
    pub objects: u64,
    /// Files, settings and texts outside scenes.
    pub others: u64,
}

pub(crate) static COLLABORATE_HISTORY: Domain<StudioHost, HostFailure> = Domain {
    name: "CollaborateHistory",
    doc: "Browses project history, attributes edits and restores versions.",
    source: "crates/studio/src/host/collaborate_history.rs",
    codes: &["malformed"],
    operations: &[
        operation!("collaborateHistory.state" => "state", "The timeline and versions as last heard.", () => HistoryView,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.collaborate_history()), HostFailure::malformed),
        operation!("collaborateHistory.ask" => "ask", "Requests the latest timeline page or the preceding page of older entries.", Ask => Nothing,
            |host: &StudioHost, request: Ask| host.collaborate_history_ask(request.older == Some(true)).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateHistory.filter" => "filter", "Shows one person's edits, or one object's (none: everyone's).", FilterView => Nothing,
            |host: &StudioHost, request: FilterView| host.collaborate_history_filter(request).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateHistory.saveVersion" => "saveVersion", "Names the current project version.", Named => Nothing,
            |host: &StudioHost, request: Named| host.collaborate_send(ClientMsg::History(HistoryQuery::SaveVersion { name: request.name })).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateHistory.blame" => "blame", "Returns the last editor of each field. Missing data arrives through `onChanged`.", Of => Option<Vec<FieldBlame>>,
            |host: &StudioHost, request: Of| host.collaborate_blame(request.id), HostFailure::malformed),
        operation!("collaborateHistory.lines" => "lines", "Returns line authorship for a shared script.", Of => Vec<LineBlame>,
            |host: &StudioHost, request: Of| host.collaborate_line_blame(request.id), HostFailure::malformed),
        operation!("collaborateHistory.version" => "version", "The project after entry `seq`, as a tree marked against now (fetched once: `fetching` until `onChanged`).", At => VersionView,
            |host: &StudioHost, request: At| Ok::<_, HostFailure>(host.collaborate_version(request.seq)), HostFailure::malformed),
        operation!("collaborateHistory.restore" => "restore", "Restores a version or selected objects from it in one undo step.", Restore => Restored,
            |host: &StudioHost, request: Restore| host.collaborate_restore(request), HostFailure::malformed),
        operation!("collaborateHistory.revert" => "revert", "Reverts a group of edits in one undo step and preserves subsequent changes.", Revert => Reverted,
            |host: &StudioHost, request: Revert| host.collaborate_revert(request), HostFailure::malformed),
        operation!("collaborateHistory.preview" => "preview", "Toggles a read-only preview of the scene after entry `seq`. The state remains `fetching` until `onChanged`.", Preview => PastView,
            |host: &StudioHost, request: Preview| host.collaborate_preview(request.seq), HostFailure::malformed),
    ],
    events: &[Event {
        wire: "collaborateHistoryChanged",
        client: "onChanged",
        doc: "The timeline, versions, blame or a fetched version changed: ask again.",
        payload: shape_of::<Nothing>,
    }],
};

const PREVIEW_OWNER: &str = "collaborate-history";

fn malformed(problem: impl Into<String>) -> HostFailure {
    HostFailure::new("malformed", problem.into())
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn tint(colour: &str) -> String {
    let channel =
        |at: usize| u8::from_str_radix(colour.get(at..at + 2).unwrap_or("88"), 16).unwrap_or(0x88);
    hex([1, 3, 5].map(|at| {
        let value = f32::from(channel(at));
        (value + (255.0 - value) * 0.35).round() as u8
    }))
}

fn field_name(key: &Key) -> Option<String> {
    match key {
        Key::Field(_, field) => Some(field.to_string()),
        Key::Parent(_) => Some("parent".into()),
        Key::Record(_) => Some("created".into()),
        _ => None,
    }
}

fn record_hex(id: RecordId) -> String {
    format!("{id:016x}")
}

impl StudioHost {
    fn collaborate_known_people(&self) -> (HashMap<u64, (String, String)>, HashMap<u64, u64>) {
        let collaborate = self.collaborate.borrow();
        let mut names = HashMap::new();
        let mut devices = HashMap::new();
        let Some(live) = collaborate.live.as_ref() else {
            return (names, devices);
        };
        for who in live
            .participants()
            .iter()
            .filter(|who| who.author.agent.is_none())
        {
            names
                .entry(who.author.account)
                .or_insert_with(|| (who.name.clone(), hex(who.rgb())));
            devices.insert(who.author.device, who.author.account);
        }
        let colour = |account: u64| {
            hex(asterune_collaborate_protocol::presence::colour(
                (account % 12) as u8,
                0.0,
            ))
        };
        for message in &live.social.chat {
            names
                .entry(message.author.account)
                .or_insert_with(|| (message.name.clone(), colour(message.author.account)));
            devices.insert(message.author.device, message.author.account);
        }
        for thread in live.social.threads.values() {
            for comment in &thread.comments {
                names
                    .entry(comment.author.account)
                    .or_insert_with(|| (comment.name.clone(), colour(comment.author.account)));
            }
        }
        for burst in &live.history.bursts {
            devices.insert(burst.author.device, burst.author.account);
        }
        for version in &live.history.versions {
            devices.insert(version.author.device, version.author.account);
        }
        (names, devices)
    }

    fn collaborate_send(&self, message: ClientMsg) -> Result<(), HostFailure> {
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate
            .live
            .as_mut()
            .ok_or_else(|| malformed("this project is not shared with a team"))?;
        if live.say(message) {
            Ok(())
        } else {
            Err(malformed(
                "Reconnect to the Collaborate server and try again",
            ))
        }
    }

    fn collaborate_author(
        &self,
        names: &HashMap<u64, (String, String)>,
        author: &Author,
    ) -> (String, String) {
        let account = author.account;
        let (name, colour) = names.get(&account).cloned().unwrap_or_else(|| {
            (
                format!("#{account}"),
                hex(asterune_collaborate_protocol::presence::colour(
                    (account % 12) as u8,
                    0.0,
                )),
            )
        });
        let Some(number) = author.agent else {
            return (name, colour);
        };
        let collaborate = self.collaborate.borrow();
        let agent = collaborate
            .live
            .as_ref()
            .and_then(|live| live.agents.name(account, number).map(str::to_owned));
        (
            agent.unwrap_or_else(|| tr!("collaborate.agents.unknown", name = name.as_str())),
            tint(&colour),
        )
    }

    pub(super) fn collaborate_history(&self) -> HistoryView {
        let (names, _) = self.collaborate_known_people();
        let name_of = |author: &Author| self.collaborate_author(&names, author);
        let project = self.project.borrow();
        let document = project.document();
        let collaborate = self.collaborate.borrow();
        let Some(live) = collaborate.live.as_ref() else {
            return HistoryView::default();
        };
        let history = &live.history;
        let rows = history
            .bursts
            .iter()
            .map(|burst| {
                let (name, colour) = name_of(&burst.author);
                Row {
                    first_seq: burst.first_seq,
                    last_seq: burst.last_seq,
                    account: burst.author.account,
                    name,
                    colour,
                    start: burst.start_ms as f64,
                    finish: burst.end_ms as f64,
                    labels: burst
                        .labels
                        .iter()
                        .map(|(label, count)| Label {
                            label: label.clone(),
                            count: u64::from(*count),
                        })
                        .collect(),
                    instances: burst
                        .records
                        .iter()
                        .filter_map(|record| document.collaborate_instance_of(*record))
                        .collect(),
                    records: burst.records.len() as u64,
                    ops: u64::from(burst.ops),
                    agent: burst.author.agent.is_some(),
                }
            })
            .collect();
        let versions = history
            .versions
            .iter()
            .map(|version| VersionRow {
                id: version.id,
                name: version.name.clone(),
                seq: version.seq,
                who: name_of(&version.author).0,
                time: version.time_ms as f64,
            })
            .collect();

        let pasts = history
            .pasts
            .iter()
            .map(|(seq, past)| PastView {
                seq: *seq,
                state: match past {
                    Past::Fetching => "fetching",
                    Past::Ready(_) => "ready",
                    Past::Failed(_) => "failed",
                }
                .into(),
                error: match past {
                    Past::Failed(error) => Some(error.clone()),
                    _ => None,
                },
            })
            .collect();
        HistoryView {
            rows,
            versions,
            more: history.more,
            asking: history.asking,
            filter: FilterView {
                account: history.filter.account,
                instance: history
                    .filter
                    .record
                    .and_then(|record| document.collaborate_instance_of(record)),
            },
            pasts,
            previewing: history.previewing,
        }
    }

    pub(super) fn collaborate_history_ask(&self, older: bool) -> Result<(), HostFailure> {
        let query = {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            let history = &mut live.history;
            if history.asking {
                return Ok(());
            }
            let before = if older { history.oldest() } else { None };
            if older && before.is_none() {
                return Ok(());
            }
            history.asked();
            HistoryQuery::Timeline {
                before,
                limit: PAGE,
                account: history.filter.account,
                record: history.filter.record,
            }
        };
        let sent = self.collaborate_send(ClientMsg::History(query));
        if sent.is_err()
            && let Some(live) = self.collaborate.borrow_mut().live.as_mut()
        {
            live.history.not_asked();
        }
        sent?;
        self.collaborate_send(ClientMsg::History(HistoryQuery::Versions))
    }

    pub(super) fn collaborate_history_filter(
        &self,
        request: FilterView,
    ) -> Result<(), HostFailure> {
        let record = match request.instance {
            Some(instance) => Some(
                self.project
                    .borrow()
                    .document()
                    .collaborate_record_of(instance)
                    .ok_or_else(|| malformed("This item is outside the shared project"))?,
            ),
            None => None,
        };
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            live.history.refilter(Filter {
                account: request.account,
                record,
            });
        }
        self.collaborate_history_ask(false)
    }

    pub(super) fn collaborate_blame(
        &self,
        instance: u64,
    ) -> Result<Option<Vec<FieldBlame>>, HostFailure> {
        let record = self
            .project
            .borrow()
            .document()
            .collaborate_record_of(instance)
            .ok_or_else(|| malformed("This item is outside the shared project"))?;
        let known = {
            let collaborate = self.collaborate.borrow();
            collaborate
                .live
                .as_ref()
                .and_then(|live| live.history.blame.get(&record).cloned())
        };
        let Some(fields) = known else {
            self.collaborate_send(ClientMsg::History(HistoryQuery::Blame { id: record }))?;
            return Ok(None);
        };
        let (names, _) = self.collaborate_known_people();
        let mut out: Vec<FieldBlame> = fields
            .iter()
            .filter_map(|(key, stamp)| {
                let field = field_name(key)?;
                let (name, colour) = self.collaborate_author(&names, &stamp.author);
                Some(FieldBlame {
                    field,
                    account: stamp.author.account,
                    name,
                    colour,
                    time: stamp.time_ms as f64,
                    seq: stamp.seq,
                })
            })
            .collect();
        out.sort_by(|a, b| b.seq.cmp(&a.seq).then_with(|| a.field.cmp(&b.field)));
        Ok(Some(out))
    }

    pub(super) fn collaborate_line_blame(
        &self,
        script: u64,
    ) -> Result<Vec<LineBlame>, HostFailure> {
        let key = self
            .collaborate_script_key(script)
            .ok_or_else(|| malformed("This script is outside the shared project"))?;
        let (text, runs) = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            match live.view().text(&key) {
                Some(doc) => (doc.text(), doc.attribution()),
                None => return Ok(Vec::new()),
            }
        };
        let (names, devices) = self.collaborate_known_people();
        let mut by_client: HashMap<u64, Option<u64>> = HashMap::new();
        Ok(line_clients(&text, &runs)
            .into_iter()
            .enumerate()
            .map(|(index, client)| {
                let account = *by_client.entry(client).or_insert_with(|| {
                    asterune_collaborate_protocol::text::replica_of(client, devices.keys().copied())
                        .and_then(|device| devices.get(&device).copied())
                });
                let (name, colour) = match account.and_then(|account| names.get(&account)) {
                    Some(known) => known.clone(),
                    None => (String::new(), "#888888".into()),
                };
                LineBlame {
                    line: index as u64 + 1,
                    account,
                    name,
                    colour,
                }
            })
            .collect())
    }

    pub(super) fn collaborate_past(
        &self,
        seq: u64,
    ) -> Option<Result<std::sync::Arc<State>, String>> {
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate.live.as_mut()?;
        match live.history.past(seq).cloned() {
            None => {
                live.fetch_past(seq);
                None
            }
            Some(Past::Fetching) => None,
            Some(Past::Ready(state)) => Some(Ok(state)),
            Some(Past::Failed(error)) => Some(Err(error)),
        }
    }

    pub(super) fn collaborate_version(&self, seq: u64) -> VersionView {
        let past = match self.collaborate_past(seq) {
            None => {
                return VersionView {
                    seq,
                    state: "fetching".into(),
                    ..VersionView::default()
                };
            }
            Some(Err(error)) => {
                return VersionView {
                    seq,
                    state: "failed".into(),
                    error: Some(error),
                    ..VersionView::default()
                };
            }
            Some(Ok(past)) => past,
        };
        let project = self.project.borrow();
        let document = project.document();
        let collaborate = self.collaborate.borrow();
        let Some(live) = collaborate.live.as_ref() else {
            return VersionView::default();
        };
        let present = live.view();
        let mut tree = Vec::new();
        let walk = |id: RecordId,
                    depth: u64,
                    tree: &mut Vec<TreeRow>,
                    from: &State,
                    change: Option<&str>| {
            let Some(record) = from.record(id) else {
                return;
            };
            let now = present.record(id);
            let change = change.map(str::to_owned).unwrap_or_else(|| match now {
                None => "removed".into(),
                Some(now) if now != record => "changed".into(),
                Some(_) => "same".into(),
            });
            tree.push(TreeRow {
                record: record_hex(id),
                name: record.name(),
                class: record.class.clone(),
                depth,
                instance: document.collaborate_instance_of(id),
                change,
            });
        };
        fn visit(id: RecordId, depth: u64, from: &State, out: &mut Vec<(RecordId, u64)>) {
            out.push((id, depth));
            let mut children: Vec<RecordId> = from.children(id).collect();
            children.sort_by_key(|child| from.record(*child).map(|record| record.name()));
            for child in children {
                visit(child, depth + 1, from, out);
            }
        }
        let mut order = Vec::new();
        let mut roots: Vec<RecordId> = past.roots().collect();
        roots.sort_by_key(|root| past.record(*root).map(|record| record.name()));
        for root in roots {
            visit(root, 0, &past, &mut order);
        }
        for (id, depth) in order {
            walk(id, depth, &mut tree, &past, None);
        }
        for record in present.records() {
            if past.contains(record.id) {
                continue;
            }
            let top = record.parent.is_none_or(|parent| past.contains(parent));
            if top {
                walk(record.id, 0, &mut tree, present, Some("added"));
            }
        }
        let diff = past.diff(present);
        let mut others = Vec::new();
        for doc in diff.json {
            others.push(OtherChange {
                kind: "setting".into(),
                label: doc,
            });
        }
        for path in diff.files {
            others.push(OtherChange {
                kind: "file".into(),
                label: path,
            });
        }
        let texts: BTreeSet<DocKey> = diff
            .texts_added
            .into_iter()
            .chain(diff.texts_removed)
            .collect();
        for key in texts {
            if let DocKey::File(path) = key {
                others.push(OtherChange {
                    kind: "text".into(),
                    label: path,
                });
            }
        }
        VersionView {
            seq,
            state: "ready".into(),
            error: None,
            tree,
            others,
        }
    }

    pub(super) fn collaborate_restore(&self, request: Restore) -> Result<Restored, HostFailure> {
        let past = match self.collaborate_past(request.seq) {
            Some(Ok(past)) => past,
            Some(Err(error)) => return Err(malformed(error)),
            None => {
                return Err(malformed("Wait for the revision to load, then try again"));
            }
        };
        let scope = match &request.records {
            None => Scope::Everything,
            Some(records) => Scope::Records(
                records
                    .iter()
                    .map(|record| {
                        u64::from_str_radix(record, 16).map_err(|_| malformed("not a record"))
                    })
                    .collect::<Result<_, _>>()?,
            ),
        };
        self.collaborate_preview_end();
        self.capture_collaborate_edits();
        let ops = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            let present = live.view();
            restore_ops(present, &past, &scope, present.text_client())
        };
        let (objects, other_count) = self
            .collaborate_edit_ops(ops, &request.label)
            .map_err(malformed)?;
        Ok(Restored {
            objects: objects as u64,
            others: other_count,
        })
    }

    pub(super) fn collaborate_revert(&self, request: Revert) -> Result<Reverted, HostFailure> {
        if request.first_seq == 0 || request.last_seq < request.first_seq {
            return Err(malformed("not a burst of entries"));
        }
        self.collaborate_preview_end();
        let before = self.collaborate_past(request.first_seq - 1);
        let after = self.collaborate_past(request.last_seq);
        let (before, after) = match (before, after) {
            (Some(Err(error)), _) | (_, Some(Err(error))) => return Err(malformed(error)),
            (Some(Ok(before)), Some(Ok(after))) => (before, after),
            _ => {
                return Ok(Reverted {
                    state: "fetching".into(),
                    ..Reverted::default()
                });
            }
        };
        self.capture_collaborate_edits();
        let revert = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            let present = live.view();
            revert_ops(&before, &after, present, present.text_client())
        };
        let (objects, others) = self
            .collaborate_edit_ops(revert.ops, &request.label)
            .map_err(malformed)?;
        Ok(Reverted {
            state: "done".into(),
            objects: objects as u64,
            others,
            kept: revert.kept,
        })
    }

    pub(super) fn collaborate_preview(&self, seq: Option<u64>) -> Result<PastView, HostFailure> {
        let Some(seq) = seq else {
            self.collaborate_preview_end();
            return Ok(PastView {
                seq: 0,
                state: "ready".into(),
                error: None,
            });
        };
        let past = match self.collaborate_past(seq) {
            None => {
                return Ok(PastView {
                    seq,
                    state: "fetching".into(),
                    error: None,
                });
            }
            Some(Err(error)) => return Err(malformed(error)),
            Some(Ok(past)) => past,
        };
        self.collaborate_preview_end();
        self.capture_collaborate_edits();
        let label = tr!("collaborate.history.preview_label");
        let ops = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| malformed("this project is not shared with a team"))?;
            let present = live.view();
            restore_ops(present, &past, &Scope::Everything, present.text_client())
        };
        {
            let collaborate = self.collaborate.borrow();
            let live = collaborate.live.as_ref().expect("checked above");
            let present = live.view();
            let mut target = present.clone();
            let mut records = BTreeSet::new();
            for op in &ops {
                match op {
                    Op::Text { .. } | Op::Region { .. } => {}
                    op => {
                        let _ = asterune_collaborate_protocol::op::apply(&mut target, op);
                    }
                }
                match op {
                    Op::Create { records: made } => {
                        records.extend(made.iter().map(|record| record.id))
                    }
                    Op::Delete { id } => records.extend(present.subtree(*id)),
                    Op::Move { id, .. } | Op::Set { id, .. } => {
                        records.insert(*id);
                    }
                    _ => {}
                }
            }
            let source = |id: RecordId| {
                past.text(&DocKey::Script(id))
                    .or_else(|| present.text(&DocKey::Script(id)))
                    .map(|text| text.text())
            };
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            let held: Vec<RecordId> = records
                .into_iter()
                .filter(|id| {
                    document.collaborate_holds(&target, *id)
                        || document.collaborate_holds(present, *id)
                })
                .collect();
            document
                .preview_begin(&label, PREVIEW_OWNER)
                .map_err(|error| malformed(format!("{error:#}")))?;
            document.preview_shows_only();
            let shown = document.preview_apply(true, |document| {
                document.collaborate_restore(
                    &target,
                    held.iter().copied(),
                    &live.blobs,
                    &source,
                    &label,
                )
            });
            if let Err(error) = shown {
                let _ = document.preview_cancel();
                return Err(malformed(format!("{error:#}")));
            }
            let before = document.locked().map(str::to_owned);
            document.lock(Some(tr!("collaborate.history.previewing_locked")));
            let place = project.scene_key().map(str::to_owned);
            drop(project);
            drop(collaborate);
            let mut collaborate = self.collaborate.borrow_mut();
            if let Some(live) = collaborate.live.as_mut() {
                live.history.previewing = Some(seq);
                live.history.lock_before = Some(before);
                live.history.preview_scene = place;
                live.history.revision += 1;
            }
        }
        self.announce_document();
        self.push(serde_json::json!({ "kind": "collaborateHistoryChanged" }));
        Ok(PastView {
            seq,
            state: "ready".into(),
            error: None,
        })
    }

    pub(super) fn pump_collaborate_preview(&self) {
        let (previewing, shown_in) = self
            .collaborate
            .borrow()
            .live
            .as_ref()
            .map(|live| (live.history.previewing, live.history.preview_scene.clone()))
            .unwrap_or_default();
        let Some(seq) = previewing else {
            return;
        };
        let (ours, here) = {
            let project = self.project.borrow();
            let ours = project
                .document()
                .preview()
                .is_some_and(|preview| preview.owner == PREVIEW_OWNER);
            (ours, project.scene_key().map(str::to_owned))
        };
        if ours {
            return;
        }
        if here != shown_in {
            if let Some(live) = self.collaborate.borrow_mut().live.as_mut() {
                live.history.previewing = None;
                live.history.lock_before = None;
                live.history.preview_scene = None;
            }
            if self.collaborate_preview(Some(seq)).is_ok() {
                return;
            }
        }
        self.collaborate_preview_end();
    }

    pub(super) fn collaborate_preview_end(&self) {
        let lock_before = {
            let mut collaborate = self.collaborate.borrow_mut();
            let Some(live) = collaborate.live.as_mut() else {
                return;
            };
            if live.history.previewing.take().is_none() {
                return;
            }
            live.history.revision += 1;
            live.history.lock_before.take().flatten()
        };
        {
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            document.lock(lock_before);
            if document
                .preview()
                .is_some_and(|preview| preview.owner == PREVIEW_OWNER)
            {
                let _ = document.preview_cancel();
            }
        }
        self.announce_document();
        self.push(serde_json::json!({ "kind": "collaborateHistoryChanged" }));
    }

    pub(super) fn collaborate_edit_ops(
        &self,
        ops: Vec<Op>,
        label: &str,
    ) -> Result<(usize, u64), String> {
        self.capture_collaborate_edits();
        let (target, records, others, texts) = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or("this project is not shared with a team")?;
            let present = live.view();
            let project = self.project.borrow();
            let document = project.document();
            let (target, texts) = collaborate_target(present, &ops);
            let held = |id: RecordId| {
                document.collaborate_holds(&target, id) || document.collaborate_holds(present, id)
            };
            let mut records = BTreeSet::new();
            let mut others = Vec::new();
            for op in ops {
                match op {
                    Op::Create { records: made } => {
                        let (ours, theirs): (Vec<_>, Vec<_>) =
                            made.into_iter().partition(|record| held(record.id));
                        records.extend(ours.iter().map(|record| record.id));
                        if !theirs.is_empty() {
                            others.push(Op::Create { records: theirs });
                        }
                    }
                    Op::Delete { id } if held(id) => records.extend(present.subtree(id)),
                    Op::Move { id, .. } | Op::Set { id, .. } if held(id) => {
                        records.insert(id);
                    }
                    Op::Text {
                        doc: DocKey::Script(id),
                        ..
                    } if held(id) => {
                        records.insert(id);
                    }
                    Op::Region { .. } => {}
                    op => others.push(op),
                }
            }
            (target, records, others, texts)
        };
        let objects = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate.live.as_ref().expect("checked above");
            let mut project = self.project.borrow_mut();
            let present = live.view();
            let source = |id: RecordId| {
                texts
                    .get(&id)
                    .cloned()
                    .or_else(|| present.text(&DocKey::Script(id)).map(|text| text.text()))
            };
            project
                .document_mut()
                .collaborate_restore(
                    &target,
                    records.iter().copied(),
                    &live.blobs,
                    &source,
                    label,
                )
                .map_err(|error| format!("{error:#}"))?
        };
        let other_count = others.len() as u64;
        let json_docs: Vec<String> = others
            .iter()
            .filter_map(|op| match op {
                Op::Json { doc, .. } => Some(doc.clone()),
                _ => None,
            })
            .collect();
        let files: Vec<String> = others
            .iter()
            .filter_map(|op| match op {
                Op::File { path, .. }
                | Op::Text {
                    doc: DocKey::File(path),
                    ..
                } => Some(path.clone()),
                _ => None,
            })
            .collect();
        if let Some(live) = self.collaborate.borrow_mut().live.as_mut() {
            live.edit(others, label);
            for path in &files {
                live.file_due(path);
            }
        }
        if !json_docs.is_empty() {
            self.write_json_files(&json_docs);
        }
        self.capture_collaborate_edits();
        if objects > 0 {
            self.announce_document();
        }
        Ok((objects, other_count))
    }
}

pub(super) fn collaborate_target(
    present: &State,
    ops: &[Op],
) -> (State, HashMap<RecordId, String>) {
    let mut target = present.clone();
    let mut texts = HashMap::new();
    for op in ops {
        match op {
            Op::Text {
                doc: DocKey::Script(id),
                update: Some(update),
            } => {
                let now = present.text(&DocKey::Script(*id)).map(|text| text.encode());
                let mut updates: Vec<&[u8]> = now.as_deref().into_iter().collect();
                updates.push(update);
                if let Ok(text) = asterune_collaborate_protocol::TextDoc::from_updates(
                    present.text_client(),
                    updates,
                ) {
                    texts.insert(*id, text.text());
                }
            }
            Op::Text { .. } | Op::Region { .. } => {}
            op => {
                let _ = asterune_collaborate_protocol::op::apply(&mut target, op);
            }
        }
    }
    (target, texts)
}
