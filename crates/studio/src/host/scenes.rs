use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;
use crate::{SceneLoad, SceneSpec};

impl StudioHost {
    pub(super) fn scenes_digest(&self) -> String {
        use std::hash::Hasher;
        struct Into<'a>(&'a mut std::collections::hash_map::DefaultHasher);
        impl std::io::Write for Into<'_> {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.write(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let _ = serde_json::to_writer(Into(&mut hasher), &self.scenes_state());
        format!("{:016x}", hasher.finish())
    }

    pub(super) fn scenes_state(&self) -> Value {
        let project = self.project.borrow();
        let Some(game) = project.game() else {
            return Value::Null;
        };
        let parked = self.parked.borrow();
        let current = project.scene_key();
        let uses = self.scene_uses();
        let root = project.root();
        let held = |key: &str| current == Some(key) || parked.holds(key);
        let mut used_by: std::collections::HashMap<&str, Vec<&str>> =
            std::collections::HashMap::new();
        for (key, used) in uses.0.iter() {
            for scene in used {
                used_by
                    .entry(scene.as_str())
                    .or_default()
                    .push(key.as_str());
            }
        }
        let beside = self.beside_rows(&project);
        let beside_of = |key: &str| {
            beside
                .iter()
                .find(|(_, known, _)| known == key)
                .map(|(id, _, dirty)| json!({ "id": id, "dirty": dirty }))
        };
        let mut places: Vec<Value> = game
            .scenes
            .iter()
            .map(|place| {
                let open = current == Some(place.key.as_str());
                json!({
                    "kind": if place.is_prefab() { "prefab" } else { "scene" },
                    "class": place.root_class,
                    "package": Value::Null,
                    "editable": true,
                    "beside": beside_of(&place.key),
                    "picture": self.scene_pictures.of(root, &place.key),
                    "key": place.key,
                    "id": place.id,
                    "name": place.title,
                    "summary": place.summary,
                    "tags": place.tags,
                    "start": place.key == game.start,
                    "current": open,
                    "pending": open && project.is_pending(),
                    "loaded": (open && !project.is_pending()) || parked.holds(&place.key),
                    "dirty": if open { project.is_dirty() } else { parked.is_dirty(&place.key) },
                    "uses": uses.0.get(&place.key).cloned().unwrap_or_default(),
                    "usedBy": used_by.get(place.key.as_str()).cloned().unwrap_or_default(),
                    "cycle": uses.1.contains(&place.key),
                })
            })
            .collect();
        let mut packages = self.packages_tree.borrow_mut();
        super::packages::refresh(&mut packages, root);
        for (package, editable, scene) in packages.scenes() {
            let key = asterune_game_core::scene::package_key(package, &scene.key);
            let open = current == Some(key.as_str());
            places.push(json!({
                "kind": if scene.class == "Folder" { "scene" } else { "prefab" },
                "class": scene.class,
                "package": package,
                "editable": editable,
                "beside": beside_of(&key),
                "picture": self.scene_pictures.of(root, &key),
                "key": key,
                "id": Value::Null,
                "name": if scene.title.is_empty() { &scene.name } else { &scene.title },
                "summary": "",
                "tags": [],
                "start": false,
                "current": open,
                "pending": open && project.is_pending(),
                "loaded": held(&key) && !(open && project.is_pending()),
                "dirty": if open { project.is_dirty() } else { parked.is_dirty(&key) },
                "uses": [],
                "usedBy": [],
                "cycle": false,
            }));
        }
        drop(packages);
        let editing = self.in_context.get().and_then(|(id, _)| {
            let node = project.document().arena().get(id)?;
            let link = node.scene.as_deref()?;
            Some(json!({ "id": id, "name": node.name, "source": link.source }))
        });
        json!({
            "game": {
                "name": game.name,
                "projectId": game.project_id,
                "description": game.description,
                "start": game.start,
                "root": project.root().to_string_lossy(),
            },
            "current": current,
            "loading": self.loading.borrow().as_ref().map(|load| load.key().to_owned()),
            "scenes": places,
            "editing": editing,
        })
    }

    pub(super) fn begin_load(&self, key: &str) {
        let root = self.project.borrow().root().to_path_buf();
        let name = self.place_name(key).unwrap_or_else(|| key.to_owned());
        let task = self.tasks.borrow_mut().track(
            self.task("place.open", tr!("tasks.titles.opening_name", name = name))
                .icon("folder"),
        );
        if let Some(before) = self.loading_task.replace(Some(task)) {
            self.tasks
                .borrow_mut()
                .end(before, crate::tasks::State::Cancelled, None);
        }
        let leaving: Box<dyn FnOnce() + Send> =
            Box::new(self.project.borrow().shared_bytes_warmer());
        *self.loading.borrow_mut() = Some(SceneLoad::start(&root, key, Some(leaving)));
        *self.loading_told.borrow_mut() = None;
        self.pump_load();
    }

    pub(super) fn cancel_load(&self) -> bool {
        let Some(load) = self.loading.borrow_mut().take() else {
            return false;
        };
        let key = load.key().to_owned();
        let name = self.place_name(&key);
        drop(load);
        *self.loading_told.borrow_mut() = None;
        self.end_loading_task(crate::tasks::State::Cancelled, None);
        self.push(json!({
            "kind": "loading",
            "key": key,
            "name": name,
            "state": "cancelled",
        }));
        true
    }

    pub(super) fn loading_state(&self) -> Value {
        let mut loading = self.loading.borrow_mut();
        let Some(load) = loading.as_mut() else {
            return Value::Null;
        };
        if load.finished() {
            return json!({
                "kind": "loading",
                "key": load.key(),
                "name": self.place_name(load.key()),
                "state": "building",
                "fraction": 1.0,
                "elapsed": load.elapsed().as_secs_f64(),
            });
        }
        let progress = load.progress();
        self.loading_event(load, &progress)
    }

    fn loading_event(&self, load: &SceneLoad, progress: &crate::LoadProgress) -> Value {
        let build = &progress.build;
        let root = self.project.borrow().root().to_path_buf();
        let current = build
            .current
            .strip_prefix(&root)
            .unwrap_or(&build.current)
            .to_string_lossy()
            .into_owned();
        json!({
            "kind": "loading",
            "key": load.key(),
            "name": self.place_name(load.key()),
            "state": progress.stage,
            "filesDone": build.files_done,
            "filesTotal": build.files_total,
            "bytesDone": build.bytes_done,
            "bytesTotal": build.bytes_total,
            "fraction": build.fraction(),
            "current": current,
            "elapsed": load.elapsed().as_secs_f64(),
        })
    }

    fn end_loading_task(&self, state: crate::tasks::State, said: Option<String>) {
        if let Some(task) = self.loading_task.take() {
            self.tasks.borrow_mut().end(task, state, said);
        }
    }

    pub(super) fn is_loading_task(&self, task: crate::tasks::TaskId) -> bool {
        self.loading_task.get() == Some(task)
    }

    pub(super) fn place_name(&self, key: &str) -> Option<String> {
        let project = self.project.borrow();
        project
            .game()
            .and_then(|game| game.scene(key))
            .map(|place| place.title.clone())
    }

    pub(super) fn pump_load(&self) {
        {
            let mut loading = self.loading.borrow_mut();
            let Some(load) = loading.as_mut() else {
                return;
            };
            if !load.finished() {
                let progress = load.progress();
                let event = self.loading_event(load, &progress);
                let mut signature = event.clone();
                signature
                    .as_object_mut()
                    .map(|object| object.remove("elapsed"));
                let changed = self.loading_told.borrow().as_ref() != Some(&signature);
                if changed && let Some(task) = self.loading_task.get() {
                    let current = progress
                        .build
                        .current
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    self.tasks.borrow_mut().report(
                        task,
                        Some(progress.build.fraction() as f32),
                        current.or_else(|| Some(progress.stage.to_owned())),
                    );
                }
                if changed {
                    *self.loading_told.borrow_mut() = Some(signature);
                    self.push(event);
                }
                return;
            }
        }
        let load = self.loading.borrow_mut().take().expect("a load was polled");
        *self.loading_told.borrow_mut() = None;
        let key = load.key().to_owned();
        let name = self.place_name(&key);
        let elapsed = load.elapsed();
        match load.take() {
            Ok(loaded) => {
                let from = self.project.borrow().scene_key().map(str::to_owned);
                let replacing_stand_in = self.project.borrow().is_pending();
                self.parked
                    .borrow_mut()
                    .adopt(&mut self.project.borrow_mut(), loaded);
                self.push(json!({
                    "kind": "loading",
                    "key": key,
                    "name": name,
                    "state": "done",
                    "elapsed": elapsed.as_secs_f64(),
                }));
                let instances = self.project.borrow().document().arena().iter().count();
                self.end_loading_task(crate::tasks::State::Done, None);
                self.push(json!({
                    "kind": "output",
                    "text": tr!(
                        "project.messages.opened_place_count_seconds_s",
                        place = name.as_deref().unwrap_or(&key),
                        count = instances,
                        seconds = elapsed.as_secs_f64()
                    ),
                }));
                self.scene.frame.set(true);
                self.announce_scene(if replacing_stand_in {
                    None
                } else {
                    from.as_deref()
                });
            }
            Err(error) => {
                self.end_loading_task(crate::tasks::State::Failed, Some(format!("{error:#}")));
                self.push(json!({
                    "kind": "loading",
                    "key": key,
                    "name": name,
                    "state": "failed",
                    "error": format!("{error:#}"),
                }));
                self.push(json!({
                    "kind": "output",
                    "severity": "error",
                    "text": tr!("project.errors.failed_open_place_problem", place = name.as_deref().unwrap_or(&key), problem = format!("{error:#}")),
                }));
            }
        }
    }

    pub(super) fn announce_scene(&self, from: Option<&str>) {
        if let Some(from) = from
            && self.project.borrow().scene_key() != Some(from)
        {
            self.tasks.borrow_mut().leave_scene(from);
        }
        if let Some(from) = from {
            let mut parked = self.parked.borrow_mut();
            if let Some(previous) = parked.get_mut(from) {
                let mut current = self.project.borrow_mut();
                match current.adopt_shared_from(previous) {
                    Ok(true) => self.push(json!({
                        "kind": "output",
                        "text": tr!("project.messages.imported_shared_game_code_place", place = from),
                    })),
                    Ok(false) => {}
                    Err(error) => self.push(json!({
                        "kind": "output",
                        "severity": "error",
                        "text": tr!("project.errors.failed_import_shared_code_place_problem", place = from, problem = format!("{error:#}")),
                    })),
                }
            }
        }
        self.announce_document();
        let project = self.project.borrow();
        if let Some(key) = project.scene_key() {
            self.thumbnails
                .borrow_mut()
                .scene_opened(project.root(), key);
        }
        self.push(json!({
            "kind": "scene",
            "from": from,
            "key": project.scene_key(),
            "name": project.scene().map(|place| place.title.clone()),
            "title": project.manifest().name,
        }));
    }
}

pub(super) fn spec(payload: &Value) -> Result<SceneSpec, String> {
    let name = payload.text("name").unwrap_or_default().trim().to_owned();
    let key = match payload.text("key").map(str::trim) {
        Some(key) if !key.is_empty() => key.to_owned(),
        _ => crate::key_from_name(&name),
    };
    if key.is_empty() {
        return Err(tr!("project.labels.place_name_required"));
    }
    let tags: Vec<String> = match payload.get("tags") {
        Some(Value::Array(entries)) => entries
            .iter()
            .filter_map(Value::as_str)
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| !tag.is_empty())
            .collect(),
        Some(Value::String(text)) => text
            .split(',')
            .map(|tag| tag.trim().to_owned())
            .filter(|tag| !tag.is_empty())
            .collect(),
        _ => Vec::new(),
    };
    Ok(SceneSpec {
        key,
        name,
        summary: payload
            .text("summary")
            .unwrap_or_default()
            .trim()
            .to_owned(),
        tags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_spec_derives_key_and_tags() {
        let derived = spec(&json!({ "name": "Cold Storage", "tags": "map, chapter-2, " })).unwrap();
        assert_eq!(derived.key, "cold-storage");
        assert_eq!(derived.name, "Cold Storage");
        assert_eq!(derived.tags, vec!["map", "chapter-2"]);
        let given =
            spec(&json!({ "name": "Lobby II", "key": "lobby2", "tags": ["lobby"] })).unwrap();
        assert_eq!(given.key, "lobby2");
        assert!(spec(&json!({ "name": "   " })).is_err());
    }
}
