use asterune_platform::time::{Duration, Instant};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use asterune_game_core::layout::check;
use asterune_game_core::{HostFailure, Payload, assets};
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use asterune_update::client::studio;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::StudioHost;
use super::selection::InstanceRef;
use crate::i18n::tr;
use crate::session;
use crate::session::history;
use crate::session::lock::ProjectLock;
use crate::session::recovery::Recovery;
use crate::session::watch::DiskWatch;
use crate::tasks::{Commit, Spec, TaskContext, TaskId};

const TAKEOVER_CHECK: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct SessionState {
    lock: Option<ProjectLock>,
    tidy: bool,
    recovery: Option<Recovery>,
    orphans: BTreeSet<String>,
    offered: Option<String>,
    copied: BTreeMap<String, String>,
    disk: Option<DiskWatch>,
    reading: Option<crate::project::PendingPull>,
    read_again: bool,
    watching: Option<(u64, Option<String>)>,
    changed: BTreeSet<PathBuf>,
    takeover_told: bool,
    takeover_checked: Option<Instant>,
    finished: bool,
    unsaved_scripts: std::collections::HashSet<asterune_game_core::instance::InstanceId>,
}

impl StudioHost {
    pub(super) fn start_session(&self) {
        let root = self.project.borrow().root().to_path_buf();
        let recovery = Recovery::for_project(&root);
        let mut session = self.session.borrow_mut();
        if let Some(recovery) = &recovery {
            session.orphans = recovery
                .list()
                .into_iter()
                .filter(Recovery::is_orphan)
                .map(|meta| Recovery::slot(&meta.place))
                .collect();
        }
        session.recovery = recovery;
    }

    pub fn hold_lock(&self, lock: ProjectLock) {
        let mut session = self.session.borrow_mut();
        session.lock = Some(lock);
        session.tidy = true;
    }

    fn tidy_when_read(&self) {
        if !self.session.borrow().tidy || self.project.borrow().is_pending() {
            return;
        }
        self.session.borrow_mut().tidy = false;
        self.remove_old_import_images();
    }

    pub(super) fn remove_old_import_images(&self) -> Option<TaskId> {
        let root = self.project.borrow().root().to_path_buf();
        if crate::collaborate::folder::read_link(&root).is_some() {
            return None;
        }
        let seen = |host: &StudioHost| {
            let project = host.project.borrow();
            let document = project.document();
            (
                document.load_token(),
                document.revision(),
                assets::library_generation(),
            )
        };
        let before = seen(self);
        let task = self.tasks.borrow_mut().run(
            Spec::new("assets.tidy", tr!("tasks.titles.old_import_images"))
                .writes()
                .blocking()
                .quiet(),
            move |_: &StudioHost| {
                Ok(move |_: &TaskContext| {
                    let mut others = studio::recovery_directories(&root);
                    others.push(root.join(studio::HISTORY));
                    let unused = check::unused_imported_pictures(&root, &others);
                    Ok((root, unused))
                })
            },
            move |host: &StudioHost, (root, unused): (PathBuf, Vec<check::UnusedAsset>)| {
                if unused.is_empty() || seen(host) != before {
                    return Ok(Commit::done());
                }
                let count =
                    check::delete_imported(&root, &unused).map_err(|error| error.to_string())?;
                host.bump_asset_library();
                host.push(json!({
                    "kind": "output",
                    "source": "Studio",
                    "text": tr!("assets.counts.removed_old_images", count = count),
                }));
                Ok(Commit::done())
            },
        );
        Some(task)
    }

    fn discard_recovery(&self) {
        let slot = self.current_slot();
        let mut session = self.session.borrow_mut();
        session.orphans.remove(&slot);
        if let Some(recovery) = &session.recovery {
            recovery.discard(self.project.borrow().scene_key().unwrap_or_default());
        }
    }

    fn finish_when_free(&self) -> Result<(), String> {
        if self
            .tasks
            .borrow()
            .unfinished()
            .iter()
            .any(|record| record.must_finish())
        {
            return Err(tr!("tasks.errors.files_busy"));
        }
        self.finish_session();
        Ok(())
    }

    pub(super) fn reload_scene_from_disk(&self) -> Result<(), String> {
        self.require_task_resource("save")?;
        self.project
            .borrow_mut()
            .reload_from_disk()
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.session.borrow_mut().changed.clear();
        self.push(json!({
            "kind": "output",
            "text": tr!("project.labels.reloaded_project_disk"),
        }));
        self.after_reload();
        Ok(())
    }

    fn refuse_takeover(&self) {
        let mut session = self.session.borrow_mut();
        session.takeover_told = false;
        if let Some(lock) = &session.lock {
            lock.refuse_takeover();
        }
    }

    pub(super) fn close_requested(&self) -> Value {
        self.push(json!({ "kind": "closeRequested" }));
        json!({ "handled": true })
    }

    pub(super) fn device_lost(&self, payload: &Value) {
        let written = self.write_recovery(BTreeMap::new(), "device", true);
        tracing::warn!(
            "{}; recovery copies written: {}",
            payload.text("reason").unwrap_or("Graphics device lost"),
            written.len()
        );
    }

    pub(super) fn device_recovered(&self) {
        self.session.borrow_mut().offered = None;
        self.push(json!({
            "kind": "output",
            "severity": "warning",
            "source": "Studio",
            "text": tr!("session.messages.device_recovered"),
        }));
        self.announce_document();
    }

    fn current_slot(&self) -> String {
        Recovery::slot(self.project.borrow().scene_key().unwrap_or_default())
    }

    fn dirty_scenes(&self) -> Vec<String> {
        let project = self.project.borrow();
        let mut places = Vec::new();
        if project.is_dirty() {
            places.push(
                project
                    .scene()
                    .map(|place| place.title.clone())
                    .unwrap_or_else(|| project.manifest().name.clone()),
            );
        }
        for (key, parked) in self.parked.borrow().iter() {
            if parked.is_dirty() {
                places.push(
                    parked
                        .scene()
                        .map(|place| place.title.clone())
                        .unwrap_or_else(|| key.to_owned()),
                );
            }
        }
        places
    }

    fn safety_state(&self) -> SafetyState {
        let session = self.session.borrow();
        let project = self.project.borrow();
        SafetyState {
            dirty_scenes: self.dirty_scenes(),
            dirty: project.is_dirty()
                || self
                    .parked
                    .borrow()
                    .iter()
                    .any(|(_, parked)| parked.is_dirty()),
            name: project.manifest().name.clone(),
            recovery: session.recovery.is_some(),
            locked: session.lock.is_some(),
            changed_on_disk: relative_names(project.root(), &session.changed),
        }
    }

    fn write_recovery(
        &self,
        buffers: BTreeMap<String, String>,
        reason: &str,
        forced: bool,
    ) -> Vec<String> {
        let Some((recovery, copies)) = self.recovery_copies(buffers, forced) else {
            return Vec::new();
        };
        let written = write_copies(&recovery, copies, reason, &TaskContext::detached());
        self.copies_written(written)
    }

    fn write_recovery_in_background(&self, buffers: BTreeMap<String, String>, reason: &str) {
        if self.tasks.borrow().busy("recovery") {
            return;
        }
        let Some((recovery, copies)) = self.recovery_copies(buffers, false) else {
            return;
        };
        if copies.is_empty() {
            return;
        }
        let reason = reason.to_owned();
        self.tasks.borrow_mut().run(
            Spec::new("session.autosave", tr!("tasks.titles.autosave"))
                .icon("save")
                .claim("recovery")
                .writes()
                .blocking()
                .quiet(),
            move |_: &StudioHost| {
                Ok(move |ctx: &TaskContext| Ok(write_copies(&recovery, copies, &reason, ctx)))
            },
            |host: &StudioHost, written: Vec<WrittenRecovery>| {
                if !host.copies_written(written).is_empty() {
                    host.push(json!({
                        "kind": "output",
                        "source": "Studio",
                        "text": tr!("settings.general.autosaved"),
                    }));
                }
                Ok(Commit::done())
            },
        );
    }

    fn copies_written(&self, written: Vec<WrittenRecovery>) -> Vec<String> {
        let mut session = self.session.borrow_mut();
        written
            .into_iter()
            .filter_map(|copy| {
                let clean = |project: &crate::StudioProject| {
                    project.document().load_token() == copy.document && !project.is_dirty()
                };
                let saved = clean(&self.project.borrow())
                    || self
                        .parked
                        .borrow()
                        .iter()
                        .any(|(_, project)| clean(project));
                if saved
                    && !copy.buffers
                    && let Some(recovery) = &session.recovery
                    && recovery
                        .meta(&copy.place)
                        .is_some_and(|meta| meta.buffers.is_empty())
                {
                    recovery.discard(&copy.place);
                    session.copied.remove(&copy.slot);
                    return None;
                }
                session.copied.insert(copy.slot, copy.revision);
                Some(copy.name)
            })
            .collect()
    }

    fn recovery_copies(
        &self,
        buffers: BTreeMap<String, String>,
        forced: bool,
    ) -> Option<(Recovery, Vec<RecoveryCopy>)> {
        let recovery = self.session.borrow().recovery.clone()?;
        let mut copies = Vec::new();
        let mut take = |project: &crate::StudioProject, buffers: BTreeMap<String, String>| {
            if project.is_pending() || (!project.is_dirty() && buffers.is_empty()) {
                return;
            }
            let Some(key) = project.scene_key() else {
                return;
            };
            let slot = Recovery::slot(key);
            let revision = format!(
                "{}:{}:{}",
                project.document().load_token(),
                project.document().revision(),
                buffers.len()
            );
            {
                let session = self.session.borrow();
                if session.orphans.contains(&slot) {
                    return;
                }
                if !forced && session.copied.get(&slot) == Some(&revision) && buffers.is_empty() {
                    return;
                }
            }
            let name = project
                .scene()
                .map(|place| place.title.clone())
                .unwrap_or_else(|| project.manifest().name.clone());
            let overlay = match project.recovery_overlay() {
                Ok(overlay) => overlay,
                Err(error) => {
                    tracing::warn!("Failed to create recovery snapshot for {slot}: {error:#}");
                    return;
                }
            };
            let arena = project.document().arena();
            let root = project.document().root();
            let buffers = buffers
                .into_iter()
                .map(|(key, text)| {
                    match key.parse::<u64>().ok().and_then(|id| {
                        asterune_game_core::instance::paths::instance_path(arena, root, id)
                    }) {
                        Some(path) => (format!("path:{path}"), text),
                        None => (key, text),
                    }
                })
                .collect();
            copies.push(RecoveryCopy {
                slot,
                revision,
                name,
                document: project.document().load_token(),
                reservation: recovery.reserve(key),
                place: key.to_owned(),
                overlay,
                buffers,
            });
        };
        take(&self.project.borrow(), buffers);
        for (_, parked) in self.parked.borrow().iter() {
            take(parked, BTreeMap::new());
        }
        Some((recovery, copies))
    }

    fn recovery_offer(&self) -> Option<RecoveryOffer> {
        let slot = self.current_slot();
        let session = self.session.borrow();
        if !session.orphans.contains(&slot) {
            return None;
        }
        let project = self.project.borrow();
        if project.is_pending() {
            return None;
        }
        let meta = session.recovery.as_ref()?.meta(project.scene_key()?)?;
        Some(RecoveryOffer {
            place: meta.place.clone(),
            name: meta.name.clone(),
            saved_at: meta.saved_at,
            ago: session::now_seconds().saturating_sub(meta.saved_at),
            reason: meta.reason.clone(),
            scripts: meta.buffers.len(),
        })
    }

    fn restore_recovery(&self) -> Result<Restored, String> {
        let slot = self.current_slot();
        let recovery = self
            .session
            .borrow()
            .recovery
            .clone()
            .ok_or_else(|| tr!("session.errors.no_recovery_copy"))?;
        let place = self
            .project
            .borrow()
            .scene_key()
            .unwrap_or_default()
            .to_owned();
        let (meta, overlay) = recovery
            .read(&place)
            .ok_or_else(|| self.refuse(&tr!("session.errors.no_recovery_copy")))?;
        self.project
            .borrow_mut()
            .restore_document(&overlay)
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        let mut scripts = 0;
        for (key, text) in &meta.buffers {
            if let Some(path) = key.strip_prefix(CODE_BUFFER) {
                let root = self.project.borrow().root().to_path_buf();
                let id = self
                    .code
                    .borrow_mut()
                    .files
                    .as_mut()
                    .map(|files| files.id(&root.join(path)));
                if let Some(id) = id {
                    self.push(json!({ "kind": "codeRecovered", "id": id, "text": text }));
                    scripts += 1;
                }
                continue;
            }
            let id = match key.strip_prefix("path:") {
                Some(path) => match self.project.borrow().instance_at(path) {
                    Some(id) => id,
                    None => continue,
                },
                None => match key.parse::<u64>() {
                    Ok(id) => id,
                    Err(_) => continue,
                },
            };
            let restored = self.command(
                "setProperty",
                &json!({ "id": id, "name": "Source", "value": text }),
            );
            if restored.is_ok() {
                scripts += 1;
            }
        }
        {
            let mut session = self.session.borrow_mut();
            session.orphans.remove(&slot);
            session.copied.remove(&slot);
        }
        recovery.discard(&place);
        self.push(json!({
            "kind": "output",
            "source": "Studio",
            "text": tr!("session.messages.recovered_name", name = meta.name),
        }));
        self.after_reload();
        Ok(Restored { scripts })
    }

    fn after_reload(&self) {
        self.announce_document();
        self.rebaseline_disk();
        self.push(json!({ "kind": "scriptsChanged" }));
    }

    fn versions(&self) -> Versions {
        let project = self.project.borrow();
        let place = project.scene_key();
        let now = session::now_seconds();
        let versions = history::list(project.root())
            .into_iter()
            .filter(|version| version.place.as_deref() == place)
            .map(|version| Version {
                ago: now.saturating_sub(version.saved_at),
                id: version.id,
                saved_at: version.saved_at,
                files: version.files,
                reason: version.reason,
            })
            .collect();
        Versions {
            versions,
            dirty: project.is_dirty(),
        }
    }

    fn restore_version(&self, id: &str) -> Result<RestoredVersion, String> {
        self.require_task_resource("save")?;
        let root = self.project.borrow().root().to_path_buf();
        let written =
            history::restore(&root, id).map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.project
            .borrow_mut()
            .reload_from_disk()
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        self.session.borrow_mut().changed.clear();
        self.push(json!({
            "kind": "output",
            "source": "Studio",
            "text": tr!("session.messages.restored_version_count", count = written.len()),
        }));
        self.after_reload();
        Ok(RestoredVersion {
            files: written.len(),
        })
    }

    fn finish_session(&self) {
        let mut session = self.session.borrow_mut();
        session.finished = true;
        if let Some(recovery) = &session.recovery {
            for slot in session.copied.keys() {
                recovery.discard(slot);
            }
        }
        session.copied.clear();
    }

    pub(super) fn wrote_project_files(&self) {
        self.rebaseline_disk();
        let mut session = self.session.borrow_mut();
        let Some(recovery) = session.recovery.clone() else {
            return;
        };
        let clean: Vec<String> = {
            let project = self.project.borrow();
            let parked = self.parked.borrow();
            session
                .copied
                .keys()
                .filter(|slot| {
                    let open = Recovery::slot(project.scene_key().unwrap_or_default()) == **slot;
                    if open {
                        return !project.is_dirty();
                    }
                    !parked
                        .iter()
                        .any(|(key, place)| Recovery::slot(key) == **slot && place.is_dirty())
                })
                .cloned()
                .collect()
        };
        for slot in clean {
            recovery.discard(&slot);
            session.copied.remove(&slot);
        }
    }

    pub(super) fn rebaseline_disk(&self) {
        let target = self.project.borrow().watch_target();
        let token = {
            let project = self.project.borrow();
            (
                project.document().load_token(),
                project.scene_key().map(str::to_owned),
            )
        };
        let mut session = self.session.borrow_mut();
        if session.watching.as_ref() != Some(&token) {
            session.reading = None;
            session.read_again = false;
        }
        session.watching = Some(token);
        session
            .disk
            .get_or_insert_with(DiskWatch::start)
            .rebaseline(target);
    }

    pub(super) fn pump_session(&self) {
        let (pending, token) = {
            let project = self.project.borrow();
            (
                project.is_pending(),
                (
                    project.document().load_token(),
                    project.scene_key().map(str::to_owned),
                ),
            )
        };
        if !pending {
            let watched = self.session.borrow().watching.clone();
            if watched.as_ref() != Some(&token) {
                if watched.as_ref().map(|(_, place)| place) != Some(&token.1) {
                    self.session.borrow_mut().changed.clear();
                }
                self.rebaseline_disk();
            }
            self.offer_recovery();
            self.report_disk_changes();
            if let Err(problem) = self.poll_disk_read() {
                tracing::warn!("Failed to reload external disk changes: {problem}");
            }
        }
        self.check_takeover();
        self.tidy_when_read();
    }

    fn offer_recovery(&self) {
        let slot = self.current_slot();
        if self.session.borrow().offered.as_ref() == Some(&slot) {
            return;
        }
        let Some(offer) = self.recovery_offer() else {
            return;
        };
        self.session.borrow_mut().offered = Some(slot);
        let mut event = asterune_luau_contract::encode_reply(&offer);
        event["kind"] = json!("recovery");
        self.push(event);
    }

    fn report_disk_changes(&self) {
        let found = match &self.session.borrow().disk {
            Some(disk) => disk.poll(),
            None => return,
        };
        if found.is_empty() {
            return;
        }
        self.disk_looks.forget();
        let (place, packages): (Vec<_>, Vec<_>) = {
            let project = self.project.borrow();
            let sources = project.sources();
            let folders = project.folder_packages();
            found.into_iter().partition(|path| {
                sources.iter().any(|source| path.starts_with(source))
                    || !folders.iter().any(|folder| path.starts_with(folder))
            })
        };
        if !packages.is_empty() {
            self.packages_tree.borrow_mut().invalidate();
            self.announce_document();
            self.push(json!({ "kind": "scriptsChanged", "replace": [] }));
        }
        if place.is_empty() {
            return;
        }
        let mut session = self.session.borrow_mut();
        session.changed.extend(place);
        session.read_again = true;
    }

    fn poll_disk_read(&self) -> Result<(), String> {
        let mut session = self.session.borrow_mut();
        if session
            .reading
            .as_ref()
            .is_some_and(|read| !read.finished())
        {
            return Ok(());
        }
        let pending = session.reading.take();
        if !session.read_again {
            let Some(pending) = pending else {
                return Ok(());
            };
            let unsaved = session.unsaved_scripts.clone();
            drop(session);
            let result = self.project.borrow_mut().finish_pull(pending, &unsaved);
            if let Some(pulled) = result.map_err(|error| self.refuse(&format!("{error:#}")))? {
                self.report_pull(pulled);
                return Ok(());
            }
            session = self.session.borrow_mut();
        }
        session.read_again = false;
        let project = self.project.borrow();
        let changed = relative_names(project.root(), &session.changed);
        let pending = project.begin_pull(changed);
        drop(project);
        drop(session);
        self.session.borrow_mut().reading =
            Some(pending.map_err(|error| self.refuse(&format!("{error:#}")))?);
        Ok(())
    }

    fn pull_from_disk(
        &self,
        choices: &BTreeMap<String, crate::project::Choice>,
    ) -> Result<Pulled, String> {
        {
            let mut session = self.session.borrow_mut();
            session.reading = None;
            session.read_again = false;
        }
        let changed = {
            let root = self.project.borrow().root().to_path_buf();
            relative_names(&root, &self.session.borrow().changed)
        };
        let unsaved = self.session.borrow().unsaved_scripts.clone();
        let pulled = self
            .project
            .borrow_mut()
            .pull_changed(&changed, choices, &unsaved)
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        Ok(self.report_pull(pulled))
    }

    fn report_pull(&self, pulled: crate::project::Pulled) -> Pulled {
        if !pulled.applied.is_empty() {
            self.push(json!({
                "kind": "output",
                "text": tr!("session.messages.pulled_files_count", count = pulled.applied.len()),
            }));
            self.announce_document();
            self.push(json!({ "kind": "scriptsChanged", "replace": pulled.replaced_buffers }));
        }
        if pulled.conflicts.is_empty() {
            self.session.borrow_mut().changed.clear();
        } else {
            self.push(json!({
                "kind": "diskChanged",
                "files": pulled.conflicts,
                "dirty": true,
            }));
        }
        Pulled {
            applied: pulled.applied,
            conflicts: pulled.conflicts,
        }
    }

    fn check_takeover(&self) {
        let now = Instant::now();
        let mut session = self.session.borrow_mut();
        if session.lock.is_none()
            || session
                .takeover_checked
                .is_some_and(|checked| now.duration_since(checked) < TAKEOVER_CHECK)
        {
            return;
        }
        session.takeover_checked = Some(now);
        let requested = session
            .lock
            .as_ref()
            .is_some_and(ProjectLock::takeover_requested);
        if requested && !session.takeover_told {
            session.takeover_told = true;
            drop(session);
            self.push(json!({ "kind": "takeover" }));
        } else if !requested {
            session.takeover_told = false;
        }
    }

    pub(super) fn keep_unsaved_on_exit(&self) {
        if self.session.borrow().finished {
            return;
        }
        let reason = if asterune_platform::thread::panicking() {
            "crash"
        } else {
            "exit"
        };
        let written = self.write_recovery(BTreeMap::new(), reason, true);
        if !written.is_empty() {
            tracing::info!(
                "Saved recovery snapshots for unsaved changes: {}",
                written.join(", ")
            );
        }
    }
}

const CODE_BUFFER: &str = "file:";

impl StudioHost {
    fn keep_code_by_path(&self, buffers: BTreeMap<String, String>) -> BTreeMap<String, String> {
        let code = self.code.borrow();
        buffers
            .into_iter()
            .filter_map(|(key, text)| match key.parse::<u64>() {
                Ok(id) if crate::code::files::is_code(id) => {
                    let files = code.files.as_ref()?;
                    let path = files.path(id)?;
                    Some((format!("{CODE_BUFFER}{}", files.relative(path)), text))
                }
                _ => Some((key, text)),
            })
            .collect()
    }
}

fn relative_names(root: &std::path::Path, files: &BTreeSet<PathBuf>) -> Vec<String> {
    files
        .iter()
        .map(|file| {
            file.strip_prefix(root)
                .unwrap_or(file)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

struct RecoveryCopy {
    slot: String,
    revision: String,
    name: String,
    document: u64,
    reservation: u64,
    place: String,
    overlay: asterune_studio_services::session::recovery::Overlay,
    buffers: BTreeMap<String, String>,
}

struct WrittenRecovery {
    slot: String,
    revision: String,
    name: String,
    document: u64,
    place: String,
    buffers: bool,
}

fn write_copies(
    recovery: &Recovery,
    copies: Vec<RecoveryCopy>,
    reason: &str,
    ctx: &TaskContext,
) -> Vec<WrittenRecovery> {
    let mut written = Vec::new();
    for copy in copies {
        if ctx.cancelled() {
            break;
        }
        let buffers = !copy.buffers.is_empty();
        match recovery.write_if(
            &copy.place,
            &copy.name,
            &copy.overlay,
            copy.buffers,
            reason,
            Some(copy.reservation),
            || !ctx.cancelled(),
        ) {
            Ok(Some(_)) => written.push(WrittenRecovery {
                slot: copy.slot,
                revision: copy.revision,
                name: copy.name,
                document: copy.document,
                place: copy.place,
                buffers,
            }),
            Ok(None) => {}
            Err(error) => tracing::warn!(
                "Failed to write recovery snapshot for {}: {error:#}",
                copy.slot
            ),
        }
    }
    written
}

/// Project recovery and save status.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SafetyState {
    pub dirty: bool,
    pub dirty_scenes: Vec<String>,
    pub name: String,
    /// Recovery copies are kept.
    pub recovery: bool,
    /// This Studio holds the project's lock.
    pub locked: bool,
    /// Files changed outside Studio, waiting for a choice.
    pub changed_on_disk: Vec<String>,
}

/// A recovery copy a Studio that stopped left behind.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecoveryOffer {
    pub place: String,
    pub name: String,
    pub saved_at: u64,
    /// Seconds since.
    pub ago: u64,
    pub reason: String,
    /// Scripts with unsaved text in it.
    pub scripts: usize,
}

/// A recovery copy restored.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct Restored {
    pub scripts: usize,
}

/// One saved version of the place.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Version {
    pub id: String,
    pub saved_at: u64,
    pub ago: u64,
    pub files: Vec<String>,
    pub reason: String,
}

/// The place's saved versions, newest first.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct Versions {
    pub versions: Vec<Version>,
    /// Unsaved changes would be lost by restoring one.
    pub dirty: bool,
}

/// A version restored: how many files it wrote.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct RestoredVersion {
    pub files: usize,
}

/// Files changed outside Studio, brought in.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct Pulled {
    pub applied: Vec<String>,
    /// Files edited here too, waiting for a choice.
    pub conflicts: Vec<String>,
}

/// Recovery copies written.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct Written {
    /// The places written (none yet when it is written in the background).
    pub written: Vec<String>,
    pub pending: bool,
}

#[derive(Deserialize, AstraType)]
struct Snapshot {
    #[serde(default, deserialize_with = "asterune_luau_contract::map")]
    buffers: BTreeMap<String, String>,
    reason: Option<String>,
    #[serde(default)]
    background: bool,
}

#[derive(Deserialize, AstraType)]
struct ById {
    id: String,
}

#[derive(Deserialize, AstraType)]
struct Unsaved {
    ids: Vec<InstanceRef>,
}

/// Conflict resolution policy for files changed both locally and on disk.
#[derive(Clone, Copy, Debug, Deserialize, AstraType)]
#[serde(rename_all = "lowercase")]
enum PullChoice {
    Mine,
    Theirs,
}

#[derive(Deserialize, AstraType)]
struct Pull {
    #[serde(default, deserialize_with = "asterune_luau_contract::map")]
    choices: BTreeMap<String, PullChoice>,
}

pub(crate) static SESSION: Domain<StudioHost, HostFailure> = Domain {
    name: "Session",
    doc: "Manages recovery copies, save history, external file changes and project ownership across Studio sessions.",
    source: "crates/studio/src/host/session.rs",
    codes: &["malformed"],
    operations: &[
        operation!("session.state" => "state", "Project recovery and save status.", () => SafetyState,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.safety_state()), HostFailure::malformed),
        operation!("session.snapshot" => "snapshot", "Writes recovery copies (with unsaved editor text): the places written.", Snapshot => Written,
            |host: &StudioHost, request: Snapshot| {
                let buffers = host.keep_code_by_path(request.buffers);
                let reason = request.reason.as_deref().unwrap_or("autosave");
                if request.background {
                    host.write_recovery_in_background(buffers, reason);
                    return Ok::<_, HostFailure>(Written { written: Vec::new(), pending: true });
                }
                Ok(Written { written: host.write_recovery(buffers, reason, false), pending: false })
            }, HostFailure::malformed),
        operation!("session.recovery" => "recovery", "The recovery copy a stopped Studio left for this place.", () => Option<RecoveryOffer>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.recovery_offer()), HostFailure::malformed),
        operation!("session.restoreRecovery" => "restoreRecovery", "Restores the recovery copy.", () => Restored,
            |host: &StudioHost, (): ()| host.restore_recovery().map_err(HostFailure::from), HostFailure::malformed),
        operation!("session.discardRecovery" => "discardRecovery", "Lets the recovery copy go.", () => Nothing,
            |host: &StudioHost, (): ()| {
                host.discard_recovery();
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("session.finish" => "finish", "Ends the session (refused while files are being written).", () => Nothing,
            |host: &StudioHost, (): ()| host.finish_when_free().map(|()| Nothing).map_err(HostFailure::from), HostFailure::malformed),
        operation!("session.versions" => "versions", "The place's saved versions.", () => Versions,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.versions()), HostFailure::malformed),
        operation!("session.restoreVersion" => "restoreVersion", "Restores a saved version.", ById => RestoredVersion,
            |host: &StudioHost, request: ById| host.restore_version(&request.id).map_err(HostFailure::from), HostFailure::malformed),
        operation!("session.reloadFromDisk" => "reloadFromDisk", "Reads the place again from its files.", () => Nothing,
            |host: &StudioHost, (): ()| host.reload_scene_from_disk().map(|()| Nothing).map_err(HostFailure::from), HostFailure::malformed),
        operation!("session.unsavedScripts" => "unsavedScripts", "The scripts with unsaved editor text.", Unsaved => Nothing,
            |host: &StudioHost, request: Unsaved| {
                host.session.borrow_mut().unsaved_scripts = request.ids.into_iter().map(|id| id.0).collect();
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
        operation!("session.pull" => "pull", "Imports external changes and resolves conflicts with local edits.", Pull => Pulled,
            |host: &StudioHost, request: Pull| {
                let choices = request
                    .choices
                    .into_iter()
                    .map(|(file, choice)| (file, match choice {
                        PullChoice::Mine => crate::project::Choice::Mine,
                        PullChoice::Theirs => crate::project::Choice::Theirs,
                    }))
                    .collect();
                host.pull_from_disk(&choices).map_err(HostFailure::from)
            }, HostFailure::malformed),
        operation!("session.refuseTakeover" => "refuseTakeover", "Keeps the project when another Studio asks for it.", () => Nothing,
            |host: &StudioHost, (): ()| {
                host.refuse_takeover();
                Ok::<_, HostFailure>(Nothing)
            }, HostFailure::malformed),
    ],
    events: &[],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_read_coalesces_same_file_changes() {
        let project = crate::test_support::scratch_project("disk-coalesce", "Scratch");
        let root = project.root().to_path_buf();
        let file = root.join("scenes/main/Watched.server.astra");
        let host = StudioHost::new(project);
        let change = |source| {
            asterune_platform::fs::write(&file, source).unwrap();
            let mut session = host.session.borrow_mut();
            session.changed.insert(file.clone());
            session.read_again = true;
        };
        let wait = || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !host.session.borrow().reading.as_ref().unwrap().finished() {
                assert!(Instant::now() < deadline);
                asterune_platform::thread::sleep(Duration::from_millis(1));
            }
        };
        change("print(1)");
        host.poll_disk_read().unwrap();
        wait();
        change("print(2)");
        host.poll_disk_read().unwrap();
        wait();
        host.poll_disk_read().unwrap();
        assert!(host.session.borrow().changed.is_empty());
        let project = host.project.borrow();
        let node = project
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Watched")
            .unwrap();
        let asterune_game_core::instance::InstanceComponent::Script(script) = &node.component
        else {
            panic!("expected script")
        };
        assert_eq!(script.source, "print(2)");
        assert_eq!(project.document().history().len(), 1);
        drop(project);
        drop(host);
        asterune_platform::fs::remove_dir_all(root).unwrap();
    }
}
