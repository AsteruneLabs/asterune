use asterune_platform::time::{Duration, Instant, SystemTime};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use asterune_collaborate_protocol::{Op, RegionEvent};
use asterune_game_core::HostFailure;
use asterune_game_core::layout;
use asterune_studio_document::document::Applied;
use serde_json::json;

use super::StudioHost;
use crate::collaborate::folder::{self, CollaborateLink, JSON_FILES};
use crate::collaborate::live::{Incoming, Live, Status};
use crate::collaborate_contract::{
    self as contract, CollaborateState, CollaborateWindow, InviteRequest, Lock, Resolve, Share,
};
use crate::i18n::tr;

const MIRROR_AFTER: Duration = Duration::from_secs(1);
const JSON_EVERY: Duration = Duration::from_secs(1);

pub(super) struct CollaborateWindowState {
    hub: std::rc::Rc<std::cell::RefCell<crate::collaborate::CollaborateHub>>,
    pub(super) live: Option<Live>,
    started: Option<(u64, Option<String>)>,
    pub(super) looked: bool,
    problem: Option<String>,
    announced: (u64, u64),
    pub(super) revision: u64,
    json_checked: Option<Instant>,
    json_stamps: HashMap<&'static str, SystemTime>,
    scenes_on_disk: Option<BTreeSet<String>>,
    scenes_shared: Option<BTreeSet<String>>,
    pub(super) shown: HashMap<
        u64,
        (
            asterune_collaborate_protocol::DocKey,
            crate::collaborate::editor::Shown,
        ),
    >,
    #[cfg(test)]
    pub(super) playtest_forced: Option<(bool, Option<std::net::SocketAddr>)>,
}

impl Default for CollaborateWindowState {
    fn default() -> Self {
        Self {
            hub: crate::collaborate::hub(),
            live: None,
            started: None,
            looked: false,
            problem: None,
            announced: (0, 0),
            revision: 0,
            json_checked: None,
            json_stamps: HashMap::new(),
            scenes_on_disk: None,
            scenes_shared: None,
            shown: HashMap::new(),
            #[cfg(test)]
            playtest_forced: None,
        }
    }
}

fn status_word(status: &Status) -> (&'static str, Option<String>) {
    match status {
        Status::Connecting => ("connecting", None),
        Status::Live => ("live", None),
        Status::Offline(reason) => ("offline", Some(reason.clone())),
        Status::Refused(reason) => ("refused", Some(reason.clone())),
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    asterune_platform::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

impl StudioHost {
    pub(super) fn pump_collaborate(&self) {
        if !crate::collaborate::enabled() && self.collaborate.borrow().live.is_none() {
            return;
        }
        let hub = self.collaborate_hub();
        hub.borrow_mut().pump();
        self.take_created_share();
        self.open_collaborate_link();
        if self.collaborate.borrow().live.is_some() && !self.project.borrow().is_pending() {
            self.start_collaborate_mode();
            self.capture_collaborate_edits();
            self.apply_collaborate_changes();
            self.apply_collaborate_regions();
            self.capture_json_files();
            let own = self.collaborate_own_presence();
            if let Some(live) = &mut self.collaborate.borrow_mut().live {
                live.sync_files();
                if live.joined {
                    live.outbound.want(&own);
                }
                live.send_presence();
            }
            self.mirror_collaborate_state();
            self.pump_collaborate_branches();
            self.pump_collaborate_preview();
            self.pump_collaborate_agents();
            self.pump_collaborate_test();
        }
        let revision = (hub.borrow().revision, self.collaborate.borrow().revision);
        if revision != self.collaborate.borrow().announced {
            self.collaborate.borrow_mut().announced = revision;
            self.push(json!({ "kind": "collaborateChanged", "revision": revision.0 + revision.1 }));
        }
    }

    fn changed_collaborate(&self) {
        self.collaborate.borrow_mut().revision += 1;
    }

    fn take_created_share(&self) {
        let root = self.project.borrow().root().to_path_buf();
        let created = {
            let hub = self.collaborate_hub();
            let mut hub = hub.borrow_mut();
            match &hub.created {
                Some((_, folder, _)) if folder == &root => hub.created.take(),
                _ => None,
            }
        };
        let Some((server, _, project)) = created else {
            return;
        };
        let link = CollaborateLink {
            server,
            project: project.slug,
            workspace: folder::WORKSPACE.to_owned(),
            replica: asterune_collaborate_protocol::client::new_replica(),
        };
        if let Err(error) = self.share_into(&root, link) {
            self.collaborate.borrow_mut().problem = Some(format!("{error:#}"));
            self.push(json!({
                "kind": "output",
                "severity": "error",
                "text": tr!("collaborate.messages.share_failed", problem = format!("{error:#}")),
            }));
        }
        self.changed_collaborate();
    }

    fn share_into(&self, root: &Path, link: CollaborateLink) -> anyhow::Result<()> {
        let tokens = {
            let hub = self.collaborate_hub();
            let hub = hub.borrow();
            let server = hub
                .server(&link.server)
                .ok_or_else(|| anyhow::anyhow!("Unknown Collaborate server: {}", link.server))?;
            std::sync::Arc::clone(&server.tokens)
        };
        let mut live = Live::open(root, link.clone(), tokens)?;
        let captured = {
            let mut project = self.project.borrow_mut();
            let project_id = project.project_id().to_owned();
            let key = project.scene_key().map(str::to_owned);
            let load = project.document().load_token();
            let document = project.document_mut();
            document.collaborate_start(&project_id, key.as_deref());
            let records = document.collaborate_records()?;
            self.collaborate.borrow_mut().started = Some((load, key.clone()));
            folder::share_ops(root, &project_id, key.as_deref(), records)?
        };
        live.send(captured, "Share");
        live.share_files();
        live.captured = self.project.borrow().document().revision();
        folder::write_link(root, &link)?;
        if !crate::code::trust::trusted(root) {
            self.code().untrusted();
        }
        let mut collaborate = self.collaborate.borrow_mut();
        collaborate.live = Some(live);
        collaborate.looked = true;
        collaborate.problem = None;
        Ok(())
    }

    fn open_collaborate_link(&self) {
        if self.collaborate.borrow().live.is_some() || self.collaborate.borrow().looked {
            return;
        }
        let root = self.project.borrow().root().to_path_buf();
        let Some(link) = folder::read_link(&root) else {
            self.collaborate.borrow_mut().looked = true;
            return;
        };
        let tokens = {
            let hub = self.collaborate_hub();
            let mut hub = hub.borrow_mut();
            if hub.server(&link.server).is_none() {
                let _ = hub.add_server(&link.server);
            }
            hub.server(&link.server)
                .map(|server| std::sync::Arc::clone(&server.tokens))
        };
        let Some(tokens) = tokens.filter(|tokens| tokens.account().is_some()) else {
            let problem = tr!(
                "collaborate.messages.sign_in_to",
                server = link.server.clone()
            );
            let mut collaborate = self.collaborate.borrow_mut();
            if collaborate.problem.as_deref() != Some(problem.as_str()) {
                collaborate.problem = Some(problem);
                collaborate.revision += 1;
            }
            return;
        };
        self.collaborate.borrow_mut().looked = true;
        match Live::open(&root, link, tokens) {
            Ok(live) => {
                let mut collaborate = self.collaborate.borrow_mut();
                collaborate.live = Some(live);
                collaborate.problem = None;
                collaborate.revision += 1;
            }
            Err(error) => {
                let mut collaborate = self.collaborate.borrow_mut();
                collaborate.problem = Some(format!("{error:#}"));
                collaborate.revision += 1;
            }
        }
    }

    fn start_collaborate_mode(&self) {
        let token = {
            let project = self.project.borrow();
            (
                project.document().load_token(),
                project.scene_key().map(str::to_owned),
            )
        };
        if self.collaborate.borrow().started.as_ref() == Some(&token) {
            return;
        }
        {
            let mut project = self.project.borrow_mut();
            let project_id = project.project_id().to_owned();
            project
                .document_mut()
                .collaborate_start(&project_id, token.1.as_deref());
        }
        let mut collaborate = self.collaborate.borrow_mut();
        collaborate.started = Some(token);
        if let Some(live) = &mut collaborate.live {
            live.captured = self.project.borrow().document().revision();
            if live.joined {
                live.try_later(Vec::new(), true);
                live.retry_at = Some(Instant::now());
            }
        }
    }

    fn send_new_scene(&self) {
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = collaborate.live.as_mut() else {
            return;
        };
        let mut project = self.project.borrow_mut();
        let Some(key) = project.scene_key().map(str::to_owned) else {
            return;
        };
        if folder::has_scene(live.view(), &key) {
            return;
        }
        let root = project.root().to_path_buf();
        let captured = match project.document_mut().collaborate_records() {
            Ok(captured) => captured,
            Err(error) => {
                tracing::warn!(%error, "Failed to send scene {key}");
                return;
            }
        };
        let ops = folder::scene_ops(&root, &key, live.view(), captured);
        live.send(ops, &tr!("collaborate.scenes.added"));
    }

    fn capture_scene_folders(&self, root: &Path) {
        let Ok(keys) = layout::scene_keys(root) else {
            return;
        };
        let now: BTreeSet<String> = keys.into_iter().collect();
        let before = self
            .collaborate
            .borrow_mut()
            .scenes_on_disk
            .replace(now.clone());
        let Some(before) = before else {
            return;
        };
        let (project_id, open) = {
            let project = self.project.borrow();
            (
                project.project_id().to_owned(),
                project.scene_key().map(str::to_owned),
            )
        };
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = collaborate.live.as_mut().filter(|live| live.joined) else {
            return;
        };
        let mut ops = Vec::new();
        let mut blobs = Vec::new();
        let mut texts = Vec::new();
        for key in before.difference(&now) {
            if folder::has_scene(live.view(), key) && open.as_deref() != Some(key.as_str()) {
                ops.push(Op::Json {
                    doc: folder::SCENES_DOC.to_owned(),
                    path: vec![key.clone()],
                    value: None,
                });
            }
        }
        for key in now.difference(&before) {
            if folder::has_scene(live.view(), key) {
                continue;
            }
            let captured = layout::read_scene_world(root, key)
                .map_err(anyhow::Error::from)
                .and_then(|(world, _)| {
                    let mut document =
                        crate::StudioDocument::from_arena(world.instances().share())?;
                    document.collaborate_start(&project_id, Some(key));
                    document.collaborate_records()
                });
            match captured {
                Ok(captured) => {
                    let scene = folder::scene_ops(root, key, live.view(), captured);
                    ops.extend(scene.ops);
                    blobs.extend(scene.blobs);
                    texts.extend(scene.texts);
                }
                Err(error) => tracing::warn!(%error, "Failed to send scene {key}"),
            }
        }
        if !ops.is_empty() {
            let captured = asterune_studio_document::document::Captured { ops, blobs, texts };
            live.send(captured, &tr!("collaborate.scenes.changed"));
        }
    }

    fn make_collaborate_scenes(&self) {
        let keys: Vec<(String, String)> = {
            let collaborate = self.collaborate.borrow();
            let Some(live) = collaborate.live.as_ref() else {
                return;
            };
            let Some(scenes) = live.view().json(folder::SCENES_DOC) else {
                return;
            };
            scenes
                .root()
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, scene)| {
                    let title = scene.get("title").and_then(|title| title.as_str());
                    (key.clone(), title.unwrap_or_default().to_owned())
                })
                .collect()
        };
        let shared: BTreeSet<String> = keys.iter().map(|(key, _)| key.clone()).collect();
        let before = self
            .collaborate
            .borrow_mut()
            .scenes_shared
            .replace(shared.clone());
        let mut project = self.project.borrow_mut();
        let root = project.root().to_path_buf();
        let Ok(known) = layout::scene_keys(&root) else {
            return;
        };
        let mut made = false;
        let open = project.scene_key().map(str::to_owned);
        for key in before.iter().flat_map(|before| before.difference(&shared)) {
            if open.as_deref() == Some(key.as_str()) || !known.contains(key) {
                continue;
            }
            self.parked.borrow_mut().forget(key);
            let _ = asterune_platform::fs::remove_dir_all(
                root.join(layout::SCENES_DIRECTORY).join(key),
            );
            let _ = asterune_platform::fs::remove_file(layout::scene_root_file(&root, key));
            if let Some(seen) = &mut self.collaborate.borrow_mut().scenes_on_disk {
                seen.remove(key);
            }
            made = true;
        }
        for (key, title) in keys {
            if known.contains(&key) {
                continue;
            }
            let about = asterune_game_core::scene::SceneAbout {
                title,
                ..Default::default()
            };
            match layout::create_scene(&root, &key, about) {
                Ok(_) => {
                    if let Some(seen) = &mut self.collaborate.borrow_mut().scenes_on_disk {
                        seen.insert(key.clone());
                    }
                    made = true;
                }
                Err(error) => tracing::warn!(%error, "Failed to create scene {key}"),
            }
        }
        if made {
            let _ = project.refresh_game();
            drop(project);
            self.announce_document();
        }
    }

    pub(super) fn capture_collaborate_edits(&self) {
        let _ = self.capture_collaborate_edits_held(None);
    }

    pub(super) fn capture_collaborate_edits_held(
        &self,
        rules: Option<&asterune_collaborate_protocol::perm::Rules>,
    ) -> Option<String> {
        let revision = self.project.borrow().document().revision();
        if self
            .collaborate
            .borrow()
            .live
            .as_ref()
            .is_none_or(|live| live.captured == revision)
        {
            return None;
        }
        let (captured, label) = {
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            if document.preview().is_some() {
                return None;
            }
            let label = document.undo_label().unwrap_or("Edit").to_owned();
            (document.collaborate_capture(), label)
        };
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = &mut collaborate.live else {
            return None;
        };
        let captured = match captured {
            Ok(captured) => captured,
            Err(error) => {
                if live.capture_failed != Some(revision) {
                    tracing::warn!("Failed to capture Collaborate edits: {error:#}");
                    live.capture_failed = Some(revision);
                }
                return None;
            }
        };
        live.capture_failed = None;
        live.captured = revision;
        if let Some(rules) = rules
            && let Err((denied, records)) =
                super::collaborate_agents::check_captured(rules, live.view(), &captured)
        {
            live.take_back(records);
            return Some(denied.reason);
        }
        if !captured.ops.is_empty() || !captured.texts.is_empty() {
            let made = live.send(captured, &label);
            drop(collaborate);
            for (key, update) in made {
                self.hear_collaborate_text(&key, &update);
            }
        }
        None
    }

    fn apply_collaborate_changes(&self) {
        let incoming = {
            let mut collaborate = self.collaborate.borrow_mut();
            let Some(live) = &mut collaborate.live else {
                return;
            };
            live.poll()
        };
        let Incoming {
            all,
            records,
            json: json_docs,
            texts,
            regions: _,
            changed,
            presence,
            social,
            history,
            test,
            branches,
            members,
        } = incoming;
        if members {
            let server = self
                .collaborate
                .borrow()
                .live
                .as_ref()
                .map(|live| live.link.server.clone());
            if let Some(server) = server {
                let hub = self.collaborate_hub();
                let mut hub = hub.borrow_mut();
                if hub.members.contains_key(&server) {
                    let _ = hub.fetch_members(&server);
                }
            }
        }
        if branches {
            self.push(json!({ "kind": "collaborateBranchChanged" }));
            self.changed_collaborate();
        }
        if test {
            self.push(json!({ "kind": "collaborateTestChanged" }));
        }
        if history {
            self.push(json!({ "kind": "collaborateHistoryChanged" }));
        }
        if presence {
            self.push(json!({ "kind": "collaboratePresenceChanged" }));
        }
        if social {
            self.push(json!({ "kind": "collaborateSocialChanged" }));
        }
        for (key, update) in &texts {
            self.hear_collaborate_text(key, update);
        }
        if changed {
            self.changed_collaborate();
        }
        if all {
            self.write_json_files(&JSON_FILES.map(str::to_owned));
            if let Some(live) = &mut self.collaborate.borrow_mut().live {
                live.files_all = true;
            }
        } else if !json_docs.is_empty() {
            self.write_json_files(&json_docs);
        }
        if all || json_docs.iter().any(|doc| doc == folder::SCENES_DOC) {
            self.make_collaborate_scenes();
        }
        let waiting = self.project.borrow().document().collaborate_waiting();
        if !all && records.is_empty() && !waiting {
            return;
        }
        if all {
            self.send_new_scene();
        }
        let applied = {
            let collaborate = self.collaborate.borrow();
            let Some(live) = &collaborate.live else {
                return;
            };
            let mut project = self.project.borrow_mut();
            let document = project.document_mut();
            if all {
                document.collaborate_apply_all(live.view(), &live.blobs)
            } else {
                document.collaborate_apply(live.view(), records.iter().copied(), &live.blobs)
            }
        };
        let revision = self.project.borrow().document().revision();
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = &mut collaborate.live else {
            return;
        };
        match applied {
            Ok(applied) if applied.deferred => {}
            Ok(applied) => {
                live.captured = revision;
                drop(collaborate);
                if let Some(reason) = applied.cancelled {
                    self.push(json!({ "kind": "output", "severity": "warning", "text": reason }));
                }
                if applied.changed > 0 {
                    self.announce_document();
                }
                if applied.all {
                    self.rebuild_collaborate_regions();
                }
            }
            Err(error) => {
                tracing::debug!("Deferring Collaborate changes: {error:#}");
                live.try_later(records, all);
            }
        }
    }

    fn rebuild_collaborate_regions(&self) {
        if let Some(live) = &mut self.collaborate.borrow_mut().live {
            live.load_all_regions();
        }
    }

    fn take_all_collaborate_regions(&self) -> bool {
        let fetched = match &mut self.collaborate.borrow_mut().live {
            Some(live) if live.regions_loading() => match live.all_regions() {
                Some(fetched) => fetched,
                None => return false,
            },
            _ => return true,
        };
        let applied = fetched.map_err(anyhow::Error::msg).and_then(|regions| {
            let collaborate = self.collaborate.borrow();
            let Some(live) = &collaborate.live else {
                return Ok((Applied::default(), Vec::new()));
            };
            let applied = self
                .project
                .borrow_mut()
                .document_mut()
                .collaborate_reset_regions(live.view(), &regions)?;
            Ok((applied, regions))
        });
        let revision = self.project.borrow().document().revision();
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = &mut collaborate.live else {
            return true;
        };
        match applied {
            Ok((applied, regions)) if !applied.deferred => {
                live.captured = revision;
                for entry in regions.into_iter().skip(applied.taken).rev() {
                    live.regions.push_front(entry);
                }
                drop(collaborate);
                if applied.changed > 0 {
                    self.announce_document();
                }
            }
            Ok(_) => live.try_later(Vec::new(), true),
            Err(error) => {
                tracing::warn!("Failed to rebuild Collaborate terrain: {error:#}");
                live.try_later(Vec::new(), true);
            }
        }
        true
    }

    fn apply_collaborate_regions(&self) {
        if !self.take_all_collaborate_regions() {
            return;
        }
        loop {
            let run: Vec<(
                asterune_collaborate_protocol::RegionKey,
                Vec<u8>,
                RegionEvent,
            )>;
            {
                let collaborate = self.collaborate.borrow();
                let Some(live) = &collaborate.live else {
                    return;
                };
                if live.regions.is_empty() {
                    return;
                }
                run = live.regions.iter().cloned().collect();
            }
            let applied = {
                let collaborate = self.collaborate.borrow();
                let Some(live) = &collaborate.live else {
                    return;
                };
                self.project
                    .borrow_mut()
                    .document_mut()
                    .collaborate_apply_regions(live.view(), &run)
            };
            let revision = self.project.borrow().document().revision();
            match applied {
                Ok(applied) if applied.deferred => return,
                Ok(applied) => {
                    let mut collaborate = self.collaborate.borrow_mut();
                    let Some(live) = &mut collaborate.live else {
                        return;
                    };
                    live.regions.drain(..applied.taken);
                    live.captured = revision;
                    drop(collaborate);
                    if applied.changed > 0 {
                        self.announce_document();
                    }
                    if applied.taken < run.len() {
                        return;
                    }
                }
                Err(error) => {
                    tracing::debug!("Deferring Collaborate terrain changes: {error:#}");
                    return;
                }
            }
        }
    }

    pub(super) fn pump_opened_links(&self) {
        for link in asterune_engine::opened_links::take() {
            if !crate::collaborate::is_link(&link) {
                continue;
            }
            let started = std::env::current_exe().and_then(|studio| {
                asterune_spawn::detached(std::process::Command::new(studio).arg(&link))
            });
            if let Err(error) = started {
                tracing::warn!(%error, "Failed to launch Studio for Collaborate link");
            }
        }
    }

    pub(super) fn write_json_files(&self, docs: &[String]) {
        let root = self.project.borrow().root().to_path_buf();
        let mut collaborate = self.collaborate.borrow_mut();
        let Some(live) = &mut collaborate.live else {
            return;
        };
        let mut stamps = Vec::new();
        for name in JSON_FILES {
            if !docs.iter().any(|doc| doc == name) {
                continue;
            }
            let path = root.join(name);
            let on_disk = asterune_platform::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
            if let Some(on_disk) = &on_disk
                && live.joined
                && live.read_only().is_none()
                && live.json_edited(name, on_disk)
            {
                let ops = live.json_edits(name, on_disk.clone());
                if !ops.is_empty() {
                    live.send(
                        asterune_studio_document::document::Captured {
                            ops,
                            ..Default::default()
                        },
                        "Settings",
                    );
                }
            }
            let Some(shared) = live
                .view()
                .json(name)
                .map(|document| document.root().clone())
            else {
                continue;
            };
            if on_disk.as_ref() == Some(&shared) {
                live.json_synced_as(name, shared);
                continue;
            }
            let text = serde_json::to_string_pretty(&shared).unwrap_or_default() + "\n";
            match asterune_fs::atomic::write(&path, text.as_bytes()) {
                Ok(()) => {
                    stamps.extend(modified(&path).map(|stamp| (name, stamp)));
                    live.json_synced_as(name, shared);
                }
                Err(error) => tracing::warn!(%error, "Failed to write {name}"),
            }
        }
        collaborate.json_stamps.extend(stamps);
    }

    pub(super) fn capture_json_files(&self) {
        let root = self.project.borrow().root().to_path_buf();
        let mut collaborate = self.collaborate.borrow_mut();
        if collaborate
            .json_checked
            .is_some_and(|at| at.elapsed() < JSON_EVERY)
        {
            return;
        }
        collaborate.json_checked = Some(Instant::now());
        drop(collaborate);
        self.capture_scene_folders(&root);
        let mut collaborate = self.collaborate.borrow_mut();
        let collaborate = &mut *collaborate;
        let Some(live) = &mut collaborate.live else {
            return;
        };
        if !live.joined || live.read_only().is_some() {
            return;
        }
        let mut ops = Vec::new();
        for name in JSON_FILES {
            let path = root.join(name);
            let stamp = modified(&path);
            if stamp.is_none() || stamp == collaborate.json_stamps.get(name).copied() {
                continue;
            }
            collaborate
                .json_stamps
                .insert(name, stamp.unwrap_or(SystemTime::UNIX_EPOCH));
            let Some(on_disk) = asterune_platform::fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            else {
                continue;
            };
            ops.extend(live.json_edits(name, on_disk));
        }
        if !ops.is_empty() {
            live.send(
                asterune_studio_document::document::Captured {
                    ops,
                    ..Default::default()
                },
                "Settings",
            );
        }
    }

    fn mirror_collaborate_state(&self) {
        let revision = {
            let project = self.project.borrow();
            let document = project.document();
            if document.preview().is_some() {
                return;
            }
            document.revision()
        };
        {
            let collaborate = self.collaborate.borrow();
            let Some(live) = &collaborate.live else {
                return;
            };
            if live.mirrored == revision || live.changed_at.elapsed() < MIRROR_AFTER {
                return;
            }
        }
        if let Some(live) = &mut self.collaborate.borrow_mut().live {
            live.mirrored = revision;
        }
        self.save_in_background();
    }

    pub(super) fn collaborate_read_only(&self) -> Option<String> {
        self.collaborate.borrow().live.as_ref()?.read_only()
    }

    pub(super) fn is_collaborate_project(&self) -> bool {
        self.collaborate.borrow().live.is_some()
    }

    fn collaborate_live_view(&self) -> Option<contract::Live> {
        let collaborate = self.collaborate.borrow();
        let live = collaborate.live.as_ref()?;
        let me = live.me().map(|me| me.id);
        let names: HashMap<u64, String> = live
            .participants()
            .iter()
            .map(|person| (person.author.account, person.name.clone()))
            .collect();
        let name_of = |account: u64| {
            names
                .get(&account)
                .cloned()
                .unwrap_or_else(|| tr!("collaborate.labels.someone"))
        };
        let (status, reason) = status_word(&live.status);
        let role = live.me().map(|me| me.role);
        let read_only = live.read_only();
        Some(contract::Live {
            server: live.link.server.clone(),
            project: live.link.project.clone(),
            status: status.to_owned(),
            reason,
            waiting: live.waiting() as u64,
            role: role.map(contract::role_name),
            read_only,
            locked: live
                .branches
                .info(&live.link.workspace)
                .and_then(|info| info.locked.clone()),
            workspace: live.link.workspace.clone(),
            people: live
                .participants()
                .iter()
                .map(|person| contract::Person {
                    id: person.id,
                    name: person.name.clone(),
                    initials: person.initials(),
                    colour: contract::hex(person.rgb()),
                    role: contract::role_name(person.role),
                    agent: person.with.is_some(),
                    me: Some(person.id) == me,
                })
                .collect(),
            clashes: live
                .clashes
                .iter()
                .enumerate()
                .map(|(index, clash)| contract::clash_row(index, clash, live.view(), &name_of))
                .collect(),
            refused: live.refused_edits.clone(),
        })
    }
}

impl CollaborateWindow for StudioHost {
    fn collaborate_hub(
        &self,
    ) -> std::rc::Rc<std::cell::RefCell<crate::collaborate::CollaborateHub>> {
        std::rc::Rc::clone(&self.collaborate.borrow().hub)
    }

    fn collaborate_view(&self) -> CollaborateState {
        let mut state = contract::hub_state(&self.collaborate_hub().borrow());
        state.live = self.collaborate_live_view();
        let collaborate = self.collaborate.borrow();
        state.can_share =
            collaborate.live.is_none() && folder::read_link(self.project.borrow().root()).is_none();
        if state.problem.is_none() {
            state.problem = collaborate.problem.clone();
        }
        if state.problem.is_none()
            && let Some(error) = collaborate
                .live
                .as_ref()
                .and_then(|live| live.log_failure())
        {
            state.problem = Some(tr!("collaborate.messages.edits_not_saved", problem = error));
        }
        state.revision += collaborate.revision;
        state
    }

    fn collaborate_share(&self, request: Share) -> Result<CollaborateState, HostFailure> {
        let root = self.project.borrow().root().to_path_buf();
        if self.is_collaborate_project() || folder::read_link(&root).is_some() {
            return Err(contract::failed(tr!("collaborate.errors.already_shared")));
        }
        contract::with_hub(self, |hub| {
            hub.create_project(&request.url, &request.name, root)
        })
    }

    fn collaborate_invite(&self, request: InviteRequest) -> Result<CollaborateState, HostFailure> {
        let role = contract::parse_role(&request.role).map_err(contract::failed)?;
        let uses = request.uses.unwrap_or(1);
        if let Some(url) = request.url {
            return contract::with_hub(self, |hub| {
                hub.create_invite(&url, None, role, uses, request.hours)
            });
        }
        let (server, slug) = {
            let collaborate = self.collaborate.borrow();
            let live = collaborate
                .live
                .as_ref()
                .ok_or_else(|| contract::failed(tr!("collaborate.errors.not_shared")))?;
            (live.link.server.clone(), live.link.project.clone())
        };
        contract::with_hub(self, |hub| {
            let id = hub
                .projects
                .get(&server)
                .and_then(|projects| projects.iter().find(|project| project.slug == slug))
                .map(|project| project.id);
            match id {
                Some(id) => hub.create_invite(&server, Some(id), role, uses, request.hours),
                None => {
                    let _ = hub.list_projects(&server);
                    Err(tr!("collaborate.errors.try_again"))
                }
            }
        })
    }

    fn collaborate_resolve(&self, request: Resolve) -> Result<CollaborateState, HostFailure> {
        let (records, json_docs) = {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .ok_or_else(|| contract::failed(tr!("collaborate.errors.not_shared")))?;
            let chosen: Vec<_> = request
                .clashes
                .iter()
                .filter_map(|index| live.clashes.get(*index as usize).cloned())
                .collect();
            if request.mine {
                live.keep_mine(&chosen)
            } else {
                live.keep_theirs(&chosen);
                (Vec::new(), Vec::new())
            }
        };
        if !json_docs.is_empty() {
            self.write_json_files(&json_docs);
        }
        if !records.is_empty() {
            let applied = {
                let collaborate = self.collaborate.borrow();
                let live = collaborate.live.as_ref().expect("checked above");
                self.project.borrow_mut().document_mut().collaborate_apply(
                    live.view(),
                    records.iter().copied(),
                    &live.blobs,
                )
            };
            match applied {
                Ok(_) => self.announce_document(),
                Err(error) => {
                    if let Some(live) = &mut self.collaborate.borrow_mut().live {
                        tracing::debug!("Deferring conflict resolution updates: {error:#}");
                        live.try_later(records, false);
                    }
                }
            }
        }
        self.changed_collaborate();
        Ok(self.collaborate_view())
    }

    fn collaborate_lock(&self, request: Lock) -> Result<CollaborateState, HostFailure> {
        {
            let mut collaborate = self.collaborate.borrow_mut();
            let live = collaborate
                .live
                .as_mut()
                .ok_or_else(|| contract::failed(tr!("collaborate.errors.not_shared")))?;
            let reason = request
                .reason
                .map(|reason| reason.trim().to_owned())
                .filter(|reason| !reason.is_empty());
            if !live.say(asterune_collaborate_protocol::wire::ClientMsg::Admin(
                asterune_collaborate_protocol::wire::AdminAction::Lock { reason },
            )) {
                return Err(contract::failed(tr!("collaborate.errors.offline")));
            }
        }
        self.changed_collaborate();
        Ok(self.collaborate_view())
    }

    fn collaborate_reconnect(&self) -> Result<CollaborateState, HostFailure> {
        {
            let mut collaborate = self.collaborate.borrow_mut();
            collaborate.looked = false;
            if let Some(live) = &mut collaborate.live {
                live.reconnect();
            }
        }
        self.changed_collaborate();
        Ok(self.collaborate_view())
    }
}
