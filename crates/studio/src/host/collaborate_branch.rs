use asterune_collaborate_protocol::merge::{ChangeKey, merge_ops};
use asterune_collaborate_protocol::presence::{colour, initials};
use asterune_collaborate_protocol::wire::{ClientMsg, valid_branch_name};
use asterune_collaborate_protocol::{DocKey, Field, Op, RecordId, RegionEvent, State};
use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Event, Nothing, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::StudioHost;
use crate::collaborate::folder;
use crate::i18n::tr;

const PREVIEW_OWNER: &str = "collaborate-merge";

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct BranchPersonView {
    pub name: String,
    pub initials: String,
    pub colour: String,
}

#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct BranchRow {
    pub name: String,
    pub parent: Option<String>,
    #[serde(rename = "forkSeq")]
    pub fork_seq: u64,
    pub seq: u64,
    #[serde(rename = "mergedSeq")]
    pub merged_seq: u64,
    /// Entries since the fork or the last merge.
    pub changes: u64,
    /// Milliseconds since 1970.
    pub created: f64,
    /// This folder is on it.
    pub here: bool,
    /// True if this branch was created from the current workspace and can merge back into it.
    #[serde(rename = "canMerge")]
    pub can_merge: bool,
    /// Only inactive branches with no users or child branches can be deleted.
    #[serde(rename = "canDelete")]
    pub can_delete: bool,
    pub people: Vec<BranchPersonView>,
}

/// One change of the branch, as the Merge review lists it.
#[derive(Serialize, Deserialize, AstraType, Clone, Debug)]
pub(crate) struct ChangeRow {
    /// Stable within the review: what `toggle` names.
    pub key: String,
    /// `created`, `deleted`, `moved`, `field`, `script`, `text`,
    /// `setting`, `file` or `terrain`.
    pub kind: String,
    pub label: String,
    /// The value before and after, a line count, or the path.
    pub detail: Option<String>,
    /// Both workspaces changed this item after branching.
    pub clash: bool,
    pub accepted: bool,
    /// The object here (a new one's only while the merged result shows).
    pub instance: Option<u64>,
    /// `added`, `removed` or `changed`: how the viewport tints it.
    pub tint: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct ReviewView {
    pub branch: String,
    /// `fetching`, `ready` or `failed`.
    pub state: String,
    pub error: Option<String>,
    /// The branch's entry the review is of.
    pub seq: u64,
    pub changes: Vec<ChangeRow>,
    /// The merged result is showing in the viewport.
    pub after: bool,
    pub accepted: u64,
    pub clashes: u64,
}

#[derive(Serialize, Deserialize, AstraType, Debug, Default)]
pub(crate) struct BranchesView {
    /// The workspace this folder is on.
    pub current: String,
    /// The workspace it was branched from, when it is a branch.
    pub parent: Option<String>,
    pub branches: Vec<BranchRow>,
    /// This person may make branches and merge.
    #[serde(rename = "canBranch")]
    pub can_branch: bool,
    /// A branch being made (waiting for edits here to be confirmed, or for
    /// the server).
    pub making: Option<String>,
    /// A branch being deleted.
    pub deleting: Option<String>,
    pub error: Option<String>,
    pub review: Option<ReviewView>,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct BranchName {
    pub name: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Switched {
    /// The folder to open again (the window closes and reopens on it).
    pub path: String,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Toggle {
    pub key: Option<String>,
    pub accepted: bool,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct Show {
    pub after: bool,
}

#[derive(Serialize, Deserialize, AstraType, Debug)]
pub(crate) struct MergedView {
    /// Objects changed here.
    pub objects: u64,
    /// Other changes sent (other scenes, files, settings, scripts' text,
    /// terrain).
    pub others: u64,
}

pub(crate) static COLLABORATE_BRANCH: Domain<StudioHost, HostFailure> = Domain {
    name: "CollaborateBranch",
    doc: "Creates and switches branch workspaces and reviews merges.",
    source: "crates/studio/src/host/collaborate_branch.rs",
    codes: &["malformed"],
    operations: &[
        operation!("collaborateBranch.state" => "state", "The project's workspaces, who is on each, and the Merge review.", () => BranchesView,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.collaborate_branches()), HostFailure::malformed),
        operation!("collaborateBranch.make" => "make", "Creates a branch from the current workspace after pending edits are confirmed.", BranchName => Nothing,
            |host: &StudioHost, request: BranchName| host.collaborate_branch_make(request.name).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateBranch.switch" => "switch", "Points this folder at another workspace; the window is then opened again on it.", BranchName => Switched,
            |host: &StudioHost, request: BranchName| host.collaborate_branch_switch(&request.name), HostFailure::malformed),
        operation!("collaborateBranch.review" => "review", "Starts the Merge review of a branch of this workspace (`fetching` until `onChanged`).", BranchName => Nothing,
            |host: &StudioHost, request: BranchName| host.collaborate_branch_review(&request.name).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateBranch.toggle" => "toggle", "Accepts or skips one change or the entire review.", Toggle => Nothing,
            |host: &StudioHost, request: Toggle| host.collaborate_branch_toggle(request).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateBranch.show" => "show", "Toggles the viewport between the merge preview and the current workspace.", Show => Nothing,
            |host: &StudioHost, request: Show| host.collaborate_branch_show(request.after).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateBranch.merge" => "merge", "Merges the changes taken as one undoable edit.", () => MergedView,
            |host: &StudioHost, (): ()| host.collaborate_branch_merge(), HostFailure::malformed),
        operation!("collaborateBranch.delete" => "delete", "Deletes an inactive branch and its contents. The main workspace and current workspace are protected.", BranchName => Nothing,
            |host: &StudioHost, request: BranchName| host.collaborate_branch_delete(&request.name).map(|()| Nothing), HostFailure::malformed),
        operation!("collaborateBranch.mergeIntoParent" => "mergeIntoParent", "From a branch: points this folder at the workspace it was branched from and opens the Merge review of this branch there.", () => Switched,
            |host: &StudioHost, (): ()| host.collaborate_branch_merge_into_parent(), HostFailure::malformed),
        operation!("collaborateBranch.close" => "close", "Ends the Merge review without merging.", () => Nothing,
            |host: &StudioHost, (): ()| host.collaborate_branch_close().map(|()| Nothing), HostFailure::malformed),
    ],
    events: &[Event {
        wire: "collaborateBranchChanged",
        client: "onChanged",
        doc: "The workspaces, who is on them, a branch being made or the Merge review changed: ask again.",
        payload: shape_of::<Nothing>,
    }],
};

fn malformed(problem: impl Into<String>) -> HostFailure {
    HostFailure::new("malformed", problem.into())
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn key_text(key: &ChangeKey) -> String {
    match key {
        ChangeKey::Created(id) => format!("created:{id:016x}"),
        ChangeKey::Deleted(id) => format!("deleted:{id:016x}"),
        ChangeKey::Moved(id) => format!("moved:{id:016x}"),
        ChangeKey::Field(id, field) => format!("field:{id:016x}:{field}"),
        ChangeKey::Text(doc) => format!("text:{doc}"),
        ChangeKey::Json(doc) => format!("json:{doc}"),
        ChangeKey::File(path) => format!("file:{path}"),
        ChangeKey::Regions { owner, kind } => format!("regions:{owner:016x}:{kind}"),
    }
}

fn shown(value: Option<&asterune_collaborate_protocol::Value>) -> String {
    let Some(value) = value else {
        return tr!("collaborate.branch.none");
    };
    let text = value
        .as_string()
        .unwrap_or_else(|| value.as_str().to_owned());
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 40 {
        format!("{}…", line.chars().take(39).collect::<String>())
    } else {
        line
    }
}

fn field_label(field: &Field) -> String {
    match field {
        Field::Name => tr!("collaborate.branch.field_name"),
        Field::Property(name) | Field::Attribute(name) => name.clone(),
        Field::Tag(name) => tr!("collaborate.branch.field_tag", tag = name.clone()),
        Field::Component(name) => name.clone(),
        Field::ComponentProperty(component, name) => format!("{component}.{name}"),
        other => other.to_string(),
    }
}

fn line_counts(before: &str, after: &str) -> (usize, usize) {
    let mut counts: std::collections::HashMap<&str, i64> = std::collections::HashMap::new();
    for line in before.lines() {
        *counts.entry(line).or_default() -= 1;
    }
    for line in after.lines() {
        *counts.entry(line).or_default() += 1;
    }
    let added = counts
        .values()
        .filter(|n| **n > 0)
        .map(|n| *n as usize)
        .sum();
    let removed = counts
        .values()
        .filter(|n| **n < 0)
        .map(|n| (-*n) as usize)
        .sum();
    (added, removed)
}

impl StudioHost {
    fn collaborate_branch_event(&self) {
        self.push(json!({ "kind": "collaborateBranchChanged" }));
    }

    pub(super) fn collaborate_branches(&self) -> BranchesView {
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = collaborate.live.as_mut() else {
            return BranchesView::default();
        };
        let current = live.link.workspace.clone();
        let can_branch = live.read_only().is_none() && live.view().json("asterune.json").is_some();
        let rows: Vec<BranchRow> = live
            .branches
            .list
            .iter()
            .map(|branch| BranchRow {
                name: branch.name.clone(),
                parent: branch.parent.clone(),
                fork_seq: branch.fork_seq,
                seq: branch.seq,
                merged_seq: branch.merged_seq,
                changes: branch
                    .seq
                    .saturating_sub(branch.fork_seq.max(branch.merged_seq)),
                created: branch.created_ms as f64,
                here: branch.name == current,
                can_merge: can_branch && branch.parent.as_deref() == Some(current.as_str()),
                can_delete: can_branch
                    && branch.parent.is_some()
                    && branch.name != current
                    && branch.people.is_empty()
                    && !live
                        .branches
                        .list
                        .iter()
                        .any(|other| other.parent.as_deref() == Some(branch.name.as_str())),
                people: branch
                    .people
                    .iter()
                    .map(|person| BranchPersonView {
                        name: person.name.clone(),
                        initials: initials(&person.name),
                        colour: hex(colour(person.colour, 0.0)),
                    })
                    .collect(),
            })
            .collect();
        let parent = live
            .branches
            .info(&current)
            .and_then(|info| info.parent.clone());
        let making = live
            .branches
            .making
            .clone()
            .or_else(|| live.branches.asked.clone());
        let error = live.branches.error.clone();
        let deleting = live.branches.deleting.clone();
        let revision = live.confirmed().1 * 1_000_003 + live.waiting() as u64;
        let view = live.view().clone();
        let review = live.branches.review.as_mut().map(|review| {
            let changes = review.changes(&view, revision).to_vec();
            (
                review.branch.clone(),
                review.after,
                review.skipped.clone(),
                changes,
                review.fetched().map(|f| f.seq),
                match &review.state {
                    crate::collaborate::branches::ReviewState::Fetching(_) => ("fetching", None),
                    crate::collaborate::branches::ReviewState::Ready(_) => ("ready", None),
                    crate::collaborate::branches::ReviewState::Failed(error) => {
                        ("failed", Some(error.clone()))
                    }
                },
            )
        });
        let fetched_branch = live.branches.review.as_ref().and_then(|review| {
            review
                .fetched()
                .map(|fetched| (fetched.base.clone(), fetched.branch.clone()))
        });
        drop(collaborate);
        let review = review.map(|(branch, after, skipped, changes, seq, (state, error))| {
            let rows: Vec<ChangeRow> = match &fetched_branch {
                Some((base, theirs)) => changes
                    .iter()
                    .map(|change| {
                        let accepted = !skipped.contains(&change.key);
                        self.collaborate_change_row(
                            &change.key,
                            change.clash,
                            accepted,
                            base,
                            theirs,
                            &view,
                        )
                    })
                    .collect(),
                None => Vec::new(),
            };
            ReviewView {
                branch,
                state: state.into(),
                error,
                seq: seq.unwrap_or_default(),
                accepted: rows.iter().filter(|row| row.accepted).count() as u64,
                clashes: rows.iter().filter(|row| row.clash).count() as u64,
                changes: rows,
                after,
            }
        });
        BranchesView {
            current,
            parent,
            branches: rows,
            can_branch,
            making,
            deleting,
            error,
            review,
        }
    }

    fn collaborate_change_row(
        &self,
        key: &ChangeKey,
        clash: bool,
        accepted: bool,
        base: &State,
        branch: &State,
        here: &State,
    ) -> ChangeRow {
        let project = self.project.borrow();
        let document = project.document();
        let name_in = |state: &State, id: RecordId| state.record(id).map(|record| record.name());
        let name = |id: RecordId| {
            name_in(branch, id)
                .or_else(|| name_in(here, id))
                .or_else(|| name_in(base, id))
                .unwrap_or_else(|| format!("{id:016x}"))
        };
        let instance = |id: RecordId| document.collaborate_instance_of(id);
        let (kind, label, detail, instance, tint) = match key {
            ChangeKey::Created(id) => {
                let class = branch
                    .record(*id)
                    .map(|record| record.class.clone())
                    .unwrap_or_default();
                let count = branch.subtree(*id).len().saturating_sub(1);
                (
                    "created",
                    tr!(
                        "collaborate.branch.created",
                        name = name(*id),
                        class = class
                    ),
                    (count > 0).then(|| tr!("collaborate.branch.with_inside", count = count)),
                    instance(*id),
                    "added",
                )
            }
            ChangeKey::Deleted(id) => (
                "deleted",
                tr!("collaborate.branch.deleted", name = name(*id)),
                None,
                instance(*id),
                "removed",
            ),
            ChangeKey::Moved(id) => {
                let into = branch
                    .record(*id)
                    .and_then(|record| record.parent)
                    .map(name)
                    .unwrap_or_else(|| tr!("collaborate.branch.top"));
                (
                    "moved",
                    tr!("collaborate.branch.moved", name = name(*id), into = into),
                    None,
                    instance(*id),
                    "changed",
                )
            }
            ChangeKey::Field(id, field) => (
                "field",
                format!("{} · {}", name(*id), field_label(field)),
                Some(format!(
                    "{} → {}",
                    shown(here.field(*id, field)),
                    shown(branch.field(*id, field))
                )),
                instance(*id),
                "changed",
            ),
            ChangeKey::Text(doc) => {
                let text =
                    |state: &State| state.text(doc).map(|text| text.text()).unwrap_or_default();
                let (added, removed) = line_counts(&text(base), &text(branch));
                let lines = Some(tr!(
                    "collaborate.branch.lines",
                    added = added,
                    removed = removed
                ));
                match doc {
                    DocKey::Script(id) => (
                        "script",
                        tr!("collaborate.branch.script", name = name(*id)),
                        lines,
                        instance(*id),
                        "changed",
                    ),
                    DocKey::File(path) => ("text", path.clone(), lines, None, "changed"),
                }
            }
            ChangeKey::Json(doc) => (
                "setting",
                tr!("collaborate.branch.setting", file = doc.clone()),
                None,
                None,
                "changed",
            ),
            ChangeKey::File(path) => {
                let what = match (base.file(path), branch.file(path)) {
                    (None, Some(_)) => tr!("collaborate.branch.file_added"),
                    (Some(_), None) => tr!("collaborate.branch.file_removed"),
                    _ => tr!("collaborate.branch.file_changed"),
                };
                ("file", path.clone(), Some(what), None, "changed")
            }
            ChangeKey::Regions { owner, kind } => (
                "terrain",
                if kind == "foliage" {
                    tr!("collaborate.branch.foliage", name = name(*owner))
                } else {
                    tr!("collaborate.branch.terrain", name = name(*owner))
                },
                None,
                instance(*owner),
                "changed",
            ),
        };
        ChangeRow {
            key: key_text(key),
            kind: kind.into(),
            label,
            detail,
            clash,
            accepted,
            instance,
            tint: tint.into(),
        }
    }

    fn collaborate_branch_make(&self, name: String) -> Result<(), HostFailure> {
        let name = name.trim().to_owned();
        if !valid_branch_name(&name) {
            return Err(malformed(tr!("collaborate.branch.bad_name", name = name)));
        }
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate
            .live
            .as_mut()
            .ok_or_else(|| malformed(tr!("collaborate.branch.not_collaborate")))?;
        if let Some(reason) = live.read_only() {
            return Err(malformed(reason));
        }
        if live.branches.info(&name).is_some() {
            return Err(malformed(tr!("collaborate.branch.taken", name = name)));
        }
        live.branches.making = Some(name);
        live.branches.error = None;
        live.branches.revision += 1;
        drop(collaborate);
        self.collaborate_branch_event();
        Ok(())
    }

    fn collaborate_branch_switch(&self, name: &str) -> Result<Switched, HostFailure> {
        self.capture_collaborate_edits();
        let (root, link, info) = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| malformed(tr!("collaborate.branch.not_collaborate")))?;
            if live.link.workspace == name {
                return Err(malformed(tr!(
                    "collaborate.branch.already_here",
                    name = name.to_owned()
                )));
            }
            let info = live.branches.info(name).cloned().ok_or_else(|| {
                malformed(tr!("collaborate.branch.unknown", name = name.to_owned()))
            })?;
            if !live.settled() {
                return Err(malformed(tr!("collaborate.branch.wait_to_switch")));
            }
            if live
                .branches
                .review
                .as_ref()
                .is_some_and(|review| review.after)
            {
                return Err(malformed(tr!("collaborate.branch.close_review_first")));
            }
            (live.root.clone(), live.link.clone(), info)
        };
        let link = folder::CollaborateLink {
            workspace: info.name.clone(),
            replica: asterune_collaborate_protocol::client::new_replica(),
            ..link
        };
        {
            let mut collaborate = self.collaborate.borrow_mut();
            collaborate.live = None;
            collaborate.looked = true;
            collaborate.revision += 1;
        }
        folder::forget_workspace(&root).map_err(|error| malformed(format!("{error:#}")))?;
        folder::write_link(&root, &link).map_err(|error| malformed(format!("{error:#}")))?;
        Ok(Switched {
            path: root.display().to_string(),
        })
    }

    fn collaborate_branch_delete(&self, name: &str) -> Result<(), HostFailure> {
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .ok_or_else(|| malformed(tr!("collaborate.branch.not_collaborate")))?;
            let info = live.branches.info(name).ok_or_else(|| {
                malformed(tr!("collaborate.branch.unknown", name = name.to_owned()))
            })?;
            if info.parent.is_none() {
                return Err(malformed(tr!("collaborate.branch.main_stays")));
            }
            if live.link.workspace == name {
                return Err(malformed(tr!(
                    "collaborate.branch.delete_switch_first",
                    name = name.to_owned()
                )));
            }
            if !info.people.is_empty() {
                return Err(malformed(tr!("collaborate.branch.delete_occupied")));
            }
            if live
                .branches
                .list
                .iter()
                .any(|other| other.parent.as_deref() == Some(name))
            {
                return Err(malformed(tr!(
                    "collaborate.branch.delete_has_branches",
                    name = name.to_owned()
                )));
            }
            if !live.say(ClientMsg::DeleteBranch {
                name: name.to_owned(),
            }) {
                return Err(malformed(tr!("collaborate.branch.offline")));
            }
            live.branches.deleting = Some(name.to_owned());
            live.branches.error = None;
            live.branches.revision += 1;
        }
        self.collaborate_branch_event();
        Ok(())
    }

    fn collaborate_branch_merge_into_parent(&self) -> Result<Switched, HostFailure> {
        let (root, here, parent) = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| malformed(tr!("collaborate.branch.not_collaborate")))?;
            let here = live.link.workspace.clone();
            let parent = live
                .branches
                .info(&here)
                .and_then(|info| info.parent.clone())
                .ok_or_else(|| {
                    malformed(tr!("collaborate.branch.not_a_branch", name = here.clone()))
                })?;
            (live.root.clone(), here, parent)
        };
        let switched = self.collaborate_branch_switch(&parent)?;
        folder::write_review_next(&root, &here).map_err(|error| malformed(format!("{error:#}")))?;
        Ok(switched)
    }

    fn collaborate_branch_review(&self, name: &str) -> Result<(), HostFailure> {
        self.collaborate_branch_end_preview();
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate
            .live
            .as_mut()
            .ok_or_else(|| malformed(tr!("collaborate.branch.not_collaborate")))?;
        let info =
            live.branches.info(name).cloned().ok_or_else(|| {
                malformed(tr!("collaborate.branch.unknown", name = name.to_owned()))
            })?;
        if info.parent.as_deref() != Some(live.link.workspace.as_str()) {
            return Err(malformed(tr!(
                "collaborate.branch.merge_from_parent",
                name = name.to_owned(),
                parent = info.parent.clone().unwrap_or_default()
            )));
        }
        let tokens = live.tokens();
        let project = live.link.project.clone();
        let client = live.view().text_client();
        live.branches.review(tokens, &project, &info, client);
        drop(collaborate);
        self.collaborate_branch_event();
        Ok(())
    }

    fn collaborate_branch_toggle(&self, request: Toggle) -> Result<(), HostFailure> {
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let review = collaborate
                .live
                .as_mut()
                .and_then(|live| live.branches.review.as_mut())
                .ok_or_else(|| malformed(tr!("collaborate.branch.no_review")))?;
            let keys: Vec<ChangeKey> = review
                .listed
                .iter()
                .map(|change| change.key.clone())
                .filter(|key| {
                    request
                        .key
                        .as_ref()
                        .is_none_or(|wanted| key_text(key) == *wanted)
                })
                .collect();
            if keys.is_empty() {
                return Err(malformed(tr!("collaborate.branch.no_change")));
            }
            for key in keys {
                if request.accepted {
                    review.skipped.remove(&key);
                } else {
                    review.skipped.insert(key);
                }
            }
        }
        let after = self
            .collaborate
            .borrow()
            .live
            .as_ref()
            .and_then(|live| live.branches.review.as_ref())
            .is_some_and(|review| review.after);
        if after {
            self.collaborate_branch_show(true)?;
        }
        self.collaborate_branch_event();
        Ok(())
    }

    fn collaborate_merge_ops(&self) -> Result<(String, u64, Vec<Op>), HostFailure> {
        self.capture_collaborate_edits();
        let mut collaborate = self.collaborate.borrow_mut();
        let live = collaborate
            .live
            .as_mut()
            .ok_or_else(|| malformed(tr!("collaborate.branch.not_collaborate")))?;
        let view = live.view().clone();
        let review = live
            .branches
            .review
            .as_mut()
            .ok_or_else(|| malformed(tr!("collaborate.branch.no_review")))?;
        review.changes(&view, u64::MAX - 1);
        review.listed_at = u64::MAX;
        let fetched = review
            .fetched()
            .ok_or_else(|| malformed(tr!("collaborate.branch.still_fetching")))?;
        let accepted = review.accepted();
        let ops = merge_ops(
            &view,
            &fetched.branch,
            &accepted,
            &fetched.deltas,
            view.text_client(),
        );
        let (branch, whole) = (review.branch.clone(), accepted.len() == review.listed.len());
        let seq = match whole {
            true => fetched.seq,
            false => live
                .branches
                .info(&branch)
                .map_or(0, |info| info.merged_seq.max(info.fork_seq)),
        };
        Ok((branch, seq, ops))
    }

    fn collaborate_branch_show(&self, after: bool) -> Result<(), HostFailure> {
        self.collaborate_branch_end_preview();
        if after {
            let (branch, _, ops) = self.collaborate_merge_ops()?;
            let label = tr!("collaborate.branch.merge_label", name = branch);
            let (target, records, texts) = self.collaborate_merge_target(&ops);
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .expect("checked by collaborate_merge_ops");
            let present = live.view();
            let source = |id: RecordId| {
                texts
                    .get(&id)
                    .cloned()
                    .or_else(|| present.text(&DocKey::Script(id)).map(|text| text.text()))
            };
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            document
                .preview_begin(&label, PREVIEW_OWNER)
                .map_err(|error| malformed(format!("{error:#}")))?;
            let shown = document.preview_apply(true, |document| {
                document.collaborate_restore(
                    &target,
                    records.iter().copied(),
                    &live.blobs,
                    &source,
                    &label,
                )
            });
            if let Err(error) = shown {
                let _ = document.preview_cancel();
                return Err(malformed(format!("{error:#}")));
            }
        }
        if let Some(review) = self
            .collaborate
            .borrow_mut()
            .live
            .as_mut()
            .and_then(|live| live.branches.review.as_mut())
        {
            review.after = after;
        }
        self.announce_document();
        self.collaborate_branch_event();
        Ok(())
    }

    fn collaborate_merge_target(
        &self,
        ops: &[Op],
    ) -> (
        State,
        Vec<RecordId>,
        std::collections::HashMap<RecordId, String>,
    ) {
        let collaborate = self.collaborate.borrow();
        let live = collaborate.live.as_ref().expect("a Collaborate project");
        let present = live.view();
        let project = self.project.borrow();
        let document = project.document();
        let (target, texts) = super::collaborate_history::collaborate_target(present, ops);
        let mut records = std::collections::BTreeSet::new();
        for op in ops {
            match op {
                Op::Create { records: made } => records.extend(made.iter().map(|record| record.id)),
                Op::Delete { id } => records.extend(present.subtree(*id)),
                Op::Move { id, .. } | Op::Set { id, .. } => {
                    records.insert(*id);
                }
                Op::Text {
                    doc: DocKey::Script(id),
                    ..
                } => {
                    records.insert(*id);
                }
                _ => {}
            }
        }
        let held: Vec<RecordId> = records
            .into_iter()
            .filter(|id| {
                document.collaborate_holds(&target, *id) || document.collaborate_holds(present, *id)
            })
            .collect();
        (target, held, texts)
    }

    fn collaborate_branch_end_preview(&self) {
        let ours = self
            .project
            .borrow()
            .document()
            .preview()
            .is_some_and(|preview| preview.owner == PREVIEW_OWNER);
        if ours {
            let _ = self.project.borrow_mut().document_mut().preview_cancel();
            self.announce_document();
        }
        if let Some(review) = self
            .collaborate
            .borrow_mut()
            .live
            .as_mut()
            .and_then(|live| live.branches.review.as_mut())
        {
            review.after = false;
        }
    }

    fn collaborate_branch_merge(&self) -> Result<MergedView, HostFailure> {
        self.collaborate_branch_end_preview();
        let (branch, seq, ops) = self.collaborate_merge_ops()?;
        let label = tr!("collaborate.branch.merge_label", name = branch.clone());
        let (regions, ops): (Vec<Op>, Vec<Op>) = ops
            .into_iter()
            .partition(|op| matches!(op, Op::Region { .. }));
        let (objects, others) = self.collaborate_edit_ops(ops, &label).map_err(malformed)?;
        let region_count = regions.len() as u64;
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .expect("checked by collaborate_merge_ops");
            for op in &regions {
                if let Op::Region { region, delta } = op {
                    live.regions
                        .push_back((region.clone(), delta.clone(), RegionEvent::Local));
                }
            }
            live.edit(regions, &label);
            live.branches.review = None;
            live.branches.merged = Some((branch, seq));
            live.branches.revision += 1;
        }
        self.collaborate_branch_event();
        Ok(MergedView {
            objects: objects as u64,
            others: others + region_count,
        })
    }

    fn collaborate_branch_close(&self) -> Result<(), HostFailure> {
        self.collaborate_branch_end_preview();
        if let Some(live) = self.collaborate.borrow_mut().live.as_mut() {
            live.branches.review = None;
            live.branches.revision += 1;
        }
        self.collaborate_branch_event();
        Ok(())
    }

    pub(super) fn pump_collaborate_branches(&self) {
        let mut changed = false;
        let review_next = {
            let mut collaborate = self.collaborate.borrow_mut();
            let Some(live) = collaborate.live.as_mut() else {
                return;
            };
            match live.branches.review_next.clone() {
                Some(name) if live.branches.info(&name).is_some() => {
                    live.branches.review_next.take()
                }
                _ => None,
            }
        };
        if let Some(name) = review_next {
            if let Err(error) = self.collaborate_branch_review(&name) {
                self.push(
                    json!({ "kind": "output", "severity": "warning", "text": error.message }),
                );
            }
            changed = true;
        }
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let Some(live) = collaborate.live.as_mut() else {
                return;
            };
            if live.branches.making.is_some() && live.settled() {
                let name = live.branches.making.take().expect("checked above");
                if live.say(ClientMsg::Branch { name: name.clone() }) {
                    live.branches.asked = Some(name);
                } else {
                    live.branches.making = Some(name);
                }
                changed = true;
            }
            if let Some((branch, seq)) = live.branches.merged.clone()
                && live.settled()
                && live.say(ClientMsg::Merged { branch, seq })
            {
                live.branches.merged = None;
                changed = true;
            }
        }
        let ended = {
            let project = self.project.borrow();
            let document = project.document();
            document
                .preview()
                .is_none_or(|preview| preview.owner != PREVIEW_OWNER)
        };
        let showing = self
            .collaborate
            .borrow()
            .live
            .as_ref()
            .and_then(|live| live.branches.review.as_ref())
            .is_some_and(|review| review.after);
        if showing && ended {
            if let Some(review) = self
                .collaborate
                .borrow_mut()
                .live
                .as_mut()
                .and_then(|live| live.branches.review.as_mut())
            {
                review.after = false;
            }
            self.push(json!({
                "kind": "output",
                "severity": "warning",
                "text": tr!("collaborate.branch.preview_became_edit"),
            }));
            changed = true;
        }
        if changed {
            self.collaborate_branch_event();
        }
    }
}
