use asterune_engine::player::VrSupport;
use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::dialog::{Answer, Dialog};
use crate::host::scenes;
use crate::i18n::tr;
use crate::project::{APPLICATION_FILE, PendingSave, SaveStage, SavedFiles, application};
use crate::tasks::{Commit, TaskContext, TaskError};
use crate::{Switch, dialog};

impl StudioHost {
    pub(super) fn project_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        if matches!(method, "project.reload" | "project.setManifest")
            || (method == "project.save" && !payload.flag("background"))
        {
            self.require_task_resource("save")?;
        }
        match method {
            "project.manifest" => {
                let project = self.project.borrow();
                Ok(json!({
                    "name": project.manifest().name,
                    "path": project.root().to_string_lossy(),
                    "projectId": project.manifest().project_id,
                    "dirty": project.is_dirty(),
                    "scene": project.scene_key(),
                    "sceneName": project.scene().map(|place| place.title.clone()),
                    "game": project.game().map(|game| game.name.clone()),
                    "sources": !project.sources().is_empty(),
                }))
            }
            "project.scenes" => Ok(self.scenes_state()),
            "project.makeScene" => self.make_scene(payload),
            "project.sceneOverrides" => {
                let id = payload
                    .uint("id")
                    .ok_or("sceneOverrides requires an instance ID")?;
                self.scene_overrides(id)
            }
            "project.revertOverride" | "project.applyOverride" => {
                let id = payload
                    .uint("id")
                    .ok_or("Scene override requires an instance ID")?;
                let property = payload
                    .text("property")
                    .ok_or("Scene override requires a property name")?;
                if method == "project.revertOverride" {
                    self.revert_override(id, property)
                } else {
                    self.apply_override(id, property)
                }
            }
            "project.sceneDependencies" => self.scene_dependencies(),
            "project.findReferences" => {
                let key = payload
                    .text("key")
                    .ok_or("findReferences requires a scene key or an asset:// reference")?;
                self.find_references(key)
            }
            "project.renameScene" => {
                let from = payload
                    .text("from")
                    .ok_or("renameScene requires the current scene key in 'from'")?;
                let to = payload
                    .text("to")
                    .ok_or("renameScene requires the new scene key in 'to'")?;
                self.rename_scene(from, to)
            }
            "project.renameScenes" => {
                let moves = payload
                    .get("moves")
                    .and_then(Value::as_array)
                    .ok_or("renameScenes requires a moves array of {from, to} pairs")?
                    .iter()
                    .map(|entry| match (entry.text("from"), entry.text("to")) {
                        (Some(from), Some(to)) => Ok((from.to_owned(), to.to_owned())),
                        _ => Err("Each scene move requires both 'from' and 'to' keys".to_owned()),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                self.rename_scenes(&moves).map(Value::from)
            }
            "project.editInContext" => {
                let id = payload
                    .uint("id")
                    .or_else(|| self.project.borrow().document().selection().next())
                    .ok_or("select the instance to edit in context")?;
                self.edit_in_context(id)
            }
            "project.finishInContext" => self.finish_in_context(payload.flag("apply")),
            "project.setSceneAbout" => {
                let key = payload
                    .text("key")
                    .ok_or("setSceneAbout requires a scene key")?;
                let tags: Vec<String> = payload
                    .get("tags")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_owned)
                    .collect();
                self.set_scene_about(
                    key,
                    payload.text("title").unwrap_or_default(),
                    payload.text("summary").unwrap_or_default(),
                    &tags,
                )
            }
            "project.deleteScene" => {
                let key = payload
                    .text("key")
                    .ok_or("deleteScene requires a scene key")?;
                self.delete_scene(key)
            }
            "project.openBeside" => {
                let key = payload
                    .text("key")
                    .ok_or("openBeside requires a scene key")?;
                self.open_beside(key)
            }
            "project.closeBeside" => {
                let key = payload
                    .text("key")
                    .ok_or("closeBeside requires a scene key")?;
                self.close_beside(key)
            }
            "project.openScene" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| "openScene requires a scene key".to_owned())?;
                if self
                    .loading
                    .borrow()
                    .as_ref()
                    .is_some_and(|load| load.key() == key)
                {
                    return Ok(json!({ "switched": false, "loading": true }));
                }
                self.capture_collaborate_edits();
                let from = self.project.borrow().scene_key().map(str::to_owned);
                let outcome = self
                    .parked
                    .borrow_mut()
                    .switch(&mut self.project.borrow_mut(), key)
                    .map_err(|error| format!("{error:#}"))?;
                match outcome {
                    Switch::Same => {
                        self.cancel_load();
                        Ok(json!({ "switched": false, "loading": false }))
                    }
                    Switch::Swapped => {
                        self.cancel_load();
                        self.announce_scene(from.as_deref());
                        Ok(json!({ "switched": true, "loading": false }))
                    }
                    Switch::Load => {
                        self.begin_load(key);
                        Ok(json!({ "switched": false, "loading": true }))
                    }
                }
            }
            "project.closeScene" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| "closeScene requires a scene key".to_owned())?;
                if self.project.borrow().scene_key() == Some(key) {
                    return Err(format!("Switch to another scene before closing '{key}'"));
                }
                if self.parked.borrow_mut().forget(key) {
                    self.push(json!({ "kind": "scenesChanged", "key": key }));
                }
                Ok(Value::Null)
            }
            "project.cancelLoad" => {
                let cancelled = self.cancel_load();
                Ok(json!({ "cancelled": cancelled }))
            }
            "project.loading" => Ok(self.loading_state()),
            "project.addScene" => {
                let spec = scenes::spec(payload)?;
                self.capture_collaborate_edits();
                let from = self.project.borrow().scene_key().map(str::to_owned);
                let directory = {
                    let project = self.project.borrow();
                    if project.game().is_none() {
                        return Err(tr!("project.messages.adding_places_requires_game_project"));
                    }
                    crate::create_game_scene(project.root(), &spec)
                        .map_err(|error| format!("{error:#}"))?
                };
                self.push(json!({
                    "kind": "output",
                    "text": tr!("project.messages.created_place_place_path", place = spec.key.as_str(), path = directory.display().to_string()),
                }));
                self.cancel_load();
                self.parked
                    .borrow_mut()
                    .switch_blocking(&mut self.project.borrow_mut(), &spec.key)
                    .map_err(|error| format!("{error:#}"))?;
                self.scene.frame.set(true);
                self.announce_scene(from.as_deref());
                Ok(json!({ "key": spec.key }))
            }
            "project.setStartScene" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| "setStartScene requires a scene key".to_owned())?;
                {
                    let mut project = self.project.borrow_mut();
                    if project.game().is_none() {
                        return Err(tr!("common.labels.game_project_required"));
                    }
                    crate::set_start_scene(project.root(), key)
                        .map_err(|error| format!("{error:#}"))?;
                    project
                        .refresh_game()
                        .map_err(|error| format!("{error:#}"))?;
                }
                self.push(json!({
                    "kind": "output",
                    "text": tr!("project.actions.start_place_set_place", place = key),
                }));
                self.announce_document();
                Ok(Value::Null)
            }
            "project.save" => {
                if payload.flag("background") {
                    return Ok(self.save_in_background());
                }
                let saving = asterune_platform::time::Instant::now();
                self.save_beside().map_err(|problem| {
                    tr!(
                        "project.errors.failed_save_project_problem",
                        problem = problem
                    )
                })?;
                asterune_telemetry::during("saving", || self.project.borrow_mut().save()).map_err(
                    |error| {
                        tr!(
                            "project.errors.failed_save_project_problem",
                            problem = format!("{error:#}")
                        )
                    },
                )?;
                asterune_telemetry::timing("save", saving.elapsed());
                let mut written = {
                    let project = self.project.borrow();
                    project
                        .last_written()
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect::<Vec<_>>()
                };
                let parked = self.parked.borrow_mut().save_dirty().map_err(|error| {
                    tr!(
                        "project.errors.failed_save_project_problem",
                        problem = format!("{error:#}")
                    )
                })?;
                written.extend(parked.iter().map(|path| path.display().to_string()));
                let left_alone = self.project.borrow().last_left_alone().to_vec();
                self.after_save(&written, &left_alone);
                Ok(Value::Null)
            }
            "project.scenePreview" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("project.labels.asset_preview_path_required"))?;
                self.scene_preview(key)
            }
            "project.storeAs" => {
                let folder = payload.text("as") == Some("folder");
                let ids: Vec<u64> = self.project.borrow().document().selection().collect();
                let mut project = self.project.borrow_mut();
                for id in ids {
                    project
                        .store_as_folder(id, folder)
                        .map_err(|error| format!("{error:#}"))?;
                }
                drop(project);
                self.announce_document_state();
                Ok(Value::Null)
            }
            "project.reload" => {
                self.project
                    .borrow_mut()
                    .reload()
                    .map_err(|error| format!("{error:#}"))?;
                self.scene_previews.changed(None);
                self.push(json!({
                    "kind": "output",
                    "text": tr!("project.labels.reloaded_project_disk"),
                }));
                self.announce_document();
                Ok(Value::Null)
            }
            "project.serverProfiles" => {
                use asterune_server_core::profiles;
                let project = self.project.borrow();
                if project.game().is_none() {
                    return Err(
                        "Server profiles require a game project. Convert this scene project to a game first"
                            .to_owned(),
                    );
                }
                let entries = payload
                    .get("profiles")
                    .ok_or_else(|| "project.serverProfiles expects profiles".to_owned())?;
                let profiles: std::collections::BTreeMap<String, profiles::ProfileEntry> =
                    serde_json::from_value(entries.clone())
                        .map_err(|error| format!("invalid server profiles payload: {error}"))?;
                if let Some(game) = project.game() {
                    for (id, entry) in &profiles {
                        for place in entry.places.iter().flatten() {
                            if game.scene(place).is_none() {
                                return Err(tr!(
                                    "export.messages.profile_id_references_missing_game_place_place",
                                    id = format!("{:?}", id),
                                    place = format!("{:?}", place)
                                ));
                            }
                        }
                    }
                }
                let file = profiles::ProfileFile {
                    format_version: profiles::FORMAT_VERSION,
                    profiles,
                };
                profiles::write(project.root(), &file).map_err(|error| {
                    tr!(
                        "project.errors.failed_save_server_profiles_problem",
                        problem = format!("{error:#}")
                    )
                })?;
                drop(project);
                Ok(self.settings_state())
            }
            "project.setVr" => {
                let mode = payload
                    .text("mode")
                    .and_then(VrSupport::parse)
                    .ok_or_else(|| {
                        "project.setVr expects a mode: off, supported or required".to_owned()
                    })?;
                let project = self.project.borrow();
                application::set_vr(project.root(), mode).map_err(|error| {
                    tr!(
                        "project.errors.failed_save_vr_setting_problem",
                        problem = format!("{error:#}")
                    )
                })?;
                drop(project);
                self.push(json!({
                    "kind": "output",
                    "text": match mode {
                        VrSupport::Off => {
                            tr!("project.messages.desktop_only_mode_enabled_file", file = APPLICATION_FILE)
                        }
                        VrSupport::Supported => {
                            tr!("project.messages.vr_support_enabled_file", file = APPLICATION_FILE)
                        }
                        VrSupport::Required => {
                            tr!("project.messages.vr_only_mode_enabled_file", file = APPLICATION_FILE)
                        }
                    },
                }));
                Ok(self.settings_state())
            }
            "project.setApplication" => {
                let project = self.project.borrow();
                application::set_fields(project.root(), payload).map_err(|error| {
                    tr!(
                        "project.errors.failed_save_application_settings_problem",
                        problem = format!("{error:#}")
                    )
                })?;
                drop(project);
                Ok(self.settings_state())
            }
            "project.shader" => {
                let root = self.project.borrow().root().to_path_buf();
                let action = payload.text("action").unwrap_or_default();
                let id = payload.text("id").unwrap_or_default();
                let answer = super::rendering::shader_action(&root, action, id)?;
                if action == "compare" {
                    tracing::info!("{}", answer.text("text").unwrap_or_default());
                    return Ok(answer);
                }
                let mut state = self.settings_state();
                state["shaderAnswer"] = answer;
                Ok(state)
            }
            "project.setSetting" => {
                let id = payload.text("id").unwrap_or_default().to_owned();
                let value = payload.get("value").cloned().unwrap_or(Value::Null);
                let root = self.project.borrow().root().to_path_buf();
                super::game_settings::set_game_setting(&root, &id, &value)?;
                Ok(self.settings_state())
            }
            "project.setRuntime" => {
                let project = self.project.borrow();
                let module = payload
                    .text("module")
                    .map(|module| (module, payload.flag("on")));
                application::set_runtime(project.root(), payload.text("preset"), module)
                    .map_err(|error| format!("{error:#}"))?;
                drop(project);
                self.code.borrow_mut().analyzer = None;
                Ok(self.settings_state())
            }
            "project.chooseIcon" => {
                if self.icon_chooser.borrow().is_some() {
                    return Ok(json!(false));
                }
                let root = self.project.borrow().root().to_path_buf();
                let title = tr!("common.actions.choose_icon");
                let filter = tr!("project.labels.png_image");
                *self.icon_chooser.borrow_mut() = Some(
                    dialog::titled(title, Some(&root))
                        .add_filter(filter, &["png"])
                        .pick_file(),
                );
                Ok(json!(true))
            }
            "project.iconChosen" => {
                let answer = match self.icon_chooser.borrow_mut().as_mut().map(Dialog::poll) {
                    None => return Ok(json!({ "done": true })),
                    Some(Answer::Waiting) => return Ok(json!({ "done": false })),
                    Some(answer) => answer,
                };
                self.icon_chooser.borrow_mut().take();
                let Answer::Chosen(path) = answer else {
                    return Ok(json!({ "done": true }));
                };
                let root = self.project.borrow().root().to_path_buf();
                let written = path
                    .strip_prefix(&root)
                    .map(|inside| inside.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| path.to_string_lossy().into_owned());
                application::set_fields(&root, &json!({ "icon": written })).map_err(|error| {
                    tr!(
                        "project.errors.failed_save_icon_problem",
                        problem = format!("{error:#}")
                    )
                })?;
                Ok(json!({ "done": true, "icon": written, "settings": self.settings_state() }))
            }
            "project.setManifest" => {
                let mut project = self.project.borrow_mut();
                if let Some(name) = payload.text("name") {
                    let name = name.trim();
                    if name.is_empty() || name.chars().count() > 100 {
                        return Err(tr!("project.errors.project_name_must_1_100_characters"));
                    }
                    project.manifest_mut().name = name.to_owned();
                }
                let written = project
                    .write_manifest()
                    .map_err(|error| format!("{error:#}"))?;
                drop(project);
                self.push(json!({
                    "kind": "output",
                    "text": tr!("export.messages.wrote_path", path = written.display().to_string()),
                }));
                self.announce_document();
                Ok(self.settings_state())
            }
            other => Err(unknown_method(other)),
        }
    }
}

impl StudioHost {
    fn after_save(&self, written: &[String], left_alone: &[String]) {
        self.collect_unused_bakes();
        self.wrote_project_files();
        self.thumbnails.borrow_mut().saved();
        if !written.is_empty() {
            self.push(json!({
                "kind": "output",
                "text": tr!("project.messages.saved_files", files = written.join(", ")),
            }));
        }
        if !left_alone.is_empty() {
            self.push(json!({
                "kind": "output",
                "text": tr!(
                    "project.messages.count_plural_one_names_no_longer_exists",
                    count = left_alone.len(),
                    names = left_alone.join(", ")
                ),
            }));
        }
        self.announce_document();
    }

    pub(super) fn save_in_background(&self) -> Value {
        if let Some(waiting) = self.tasks.borrow().queued_of("project.save") {
            return json!({ "pending": true, "task": waiting });
        }
        let name = {
            let project = self.project.borrow();
            project
                .scene()
                .map(|place| place.title.clone())
                .unwrap_or_else(|| project.manifest().name.clone())
        };
        let spec = self
            .task("project.save", tr!("tasks.titles.saving_name", name = name))
            .icon("save")
            .claim("save")
            .precious()
            .blocking()
            .retry("project.saveInBackground", &Value::Null);
        let id = self.tasks.borrow_mut().run(
            spec,
            |host: &StudioHost| {
                let failed = |error: anyhow::Error| {
                    TaskError::failed(tr!(
                        "project.errors.failed_save_project_problem",
                        problem = format!("{error:#}")
                    ))
                };
                host.save_beside()
                    .map_err(|problem| failed(anyhow::anyhow!(problem)))?;
                let key = host.project.borrow().scene_key().map(str::to_owned);
                let current = host.project.borrow_mut().begin_save().map_err(failed)?;
                let parked = host.parked.borrow_mut().begin_dirty().map_err(failed)?;
                Ok(move |ctx: &TaskContext| {
                    let total = 1 + parked.len();
                    let write = |index: usize, save: PendingSave| {
                        let part = ctx.part(
                            index as f32 / total as f32,
                            (index + 1) as f32 / total as f32,
                        );
                        save.write(&|fraction, stage| {
                            part.stage(match stage {
                                SaveStage::Serializing => tr!("tasks.stages.serializing"),
                                SaveStage::KeepingHistory => tr!("tasks.stages.keeping_history"),
                                SaveStage::Writing => tr!("tasks.stages.writing_files"),
                            });
                            part.progress(fraction);
                        })
                    };
                    let current = (key, write(0, current));
                    let parked: Vec<(String, SavedFiles)> = parked
                        .into_iter()
                        .enumerate()
                        .map(|(index, (key, save))| (key, write(index + 1, save)))
                        .collect();
                    Ok((current, parked))
                })
            },
            |host: &StudioHost,
             ((key, current), parked): (
                (Option<String>, SavedFiles),
                Vec<(String, SavedFiles)>,
            )| {
                let mut written: Vec<String> = Vec::new();
                let mut problems: Vec<String> = Vec::new();
                let mut finish = |key: Option<&str>, saved: SavedFiles| {
                    written.extend(
                        saved
                            .written()
                            .iter()
                            .map(|path| path.display().to_string()),
                    );
                    let here = host.project.borrow().scene_key() == key;
                    let outcome = if here {
                        host.note_saved_view(&host.project.borrow(), true, &saved);
                        Some(host.project.borrow_mut().finish_save(saved))
                    } else {
                        let parked = host.parked.borrow();
                        if let Some(project) = key.and_then(|key| parked.get(key)) {
                            host.note_saved_view(project, false, &saved);
                        }
                        drop(parked);
                        key.and_then(|key| host.parked.borrow_mut().finish_save(key, saved))
                    };
                    if let Some(Err(error)) = outcome {
                        problems.push(format!("{error:#}"));
                    }
                };
                finish(key.as_deref(), current);
                for (key, saved) in parked {
                    finish(Some(&key), saved);
                }
                let left_alone = host.project.borrow().last_left_alone().to_vec();
                host.after_save(&written, &left_alone);
                if !problems.is_empty() {
                    let problem = problems.join("; ");
                    host.refuse(&tr!(
                        "project.errors.failed_save_project_problem",
                        problem = problem.as_str()
                    ));
                    return Err(TaskError::failed(tr!(
                        "project.errors.failed_save_project_problem",
                        problem = problem
                    )));
                }
                Ok(Commit::said(tr!(
                    "tasks.messages.saved_files",
                    count = written.len()
                )))
            },
        );
        json!({ "pending": true, "task": id })
    }

    fn note_saved_view(&self, project: &crate::StudioProject, current: bool, saved: &SavedFiles) {
        let _ = (project, current, saved);
    }
}
