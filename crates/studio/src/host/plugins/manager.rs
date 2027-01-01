use std::path::{Path, PathBuf};

use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::PluginHost;
use crate::host::{StudioHost, plugins_contract::tag_permission_rows, unknown_method};
use crate::i18n::tr;
use crate::plugins::{self, DocumentAccess, Found, Loaded, Origin, Permissions, store};

fn reveal(path: &Path) -> Result<(), String> {
    let launcher = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let path = &asterune_fs::path::native(path);
    asterune_spawn::detached(std::process::Command::new(launcher).arg(path)).map_err(|error| {
        tr!(
            "plugins.errors.failed_open_path_error",
            path = path.display().to_string(),
            error = error.to_string()
        )
    })
}

fn open_in_editor(path: &Path, line: u64) -> Result<String, String> {
    let editors = if cfg!(windows) {
        [
            ("code.cmd", "VS Code"),
            ("cursor.cmd", "Cursor"),
            ("codium.cmd", "VSCodium"),
        ]
    } else {
        [
            ("code", "VS Code"),
            ("cursor", "Cursor"),
            ("codium", "VSCodium"),
        ]
    };
    for (program, label) in editors {
        let mut command = std::process::Command::new(program);
        command
            .arg("-g")
            .arg(format!("{}:{line}", path.display()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let spawned = asterune_spawn::detached(&mut command);
        if spawned.is_ok() {
            return Ok(label.to_owned());
        }
    }
    reveal(path)?;
    Ok("the default app".to_owned())
}

impl StudioHost {
    fn found_plugins(&self) -> Vec<Found> {
        let root = self.project_root();
        let mut host = self.plugins.borrow_mut();
        let store = host.hub.store().clone();
        plugins::discover(Some(&root), &store)
    }

    fn plugin_list(&self) -> Value {
        let found = self.found_plugins();
        let mut host = self.plugins.borrow_mut();
        let store = host.hub.store().clone();
        let rows: Vec<Value> = found
            .iter()
            .map(|entry| plugins::describe(entry, &store))
            .collect();
        json!({
            "plugins": rows,
            "projectDir": format!("{}/", asterune_game_core::packages::authoring::LOCAL_PACKAGES),
            "userDir": store::user_dir().map(|dir| dir.display().to_string()),
            "packagesDir": store::packages_dir().map(|dir| dir.display().to_string()),
            "linked": store.linked.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
        })
    }

    fn preview_summary(&self, serial: u64) -> Option<Value> {
        let host = self.plugins.borrow();
        let (origin, preview) = host.hub.previews.get(&serial)?;
        let id = preview.manifest.id.clone();
        let current = self
            .found_plugins_in(&host)
            .into_iter()
            .find(|found| found.id == id && found.origin == *origin);
        let current_manifest = current
            .as_ref()
            .and_then(|found| found.manifest.clone().ok());
        let current_commit = host
            .hub
            .store
            .package(&id)
            .map(|package| package.commit.clone());
        let wanted = preview.manifest.permissions;
        let had = current_manifest
            .as_ref()
            .map(|manifest| manifest.permissions)
            .unwrap_or_default();
        let before = had.describe();
        let added: Vec<Value> = wanted
            .describe()
            .into_iter()
            .filter(|row| !before.contains(row))
            .collect();
        let mut summary = json!({
            "preview": serial,
            "id": id,
            "origin": { "kind": origin.name() },
            "name": preview.manifest.name,
            "version": preview.manifest.version,
            "commit": preview.commit,
            "currentVersion": current_manifest.map(|manifest| manifest.version),
            "currentCommit": current_commit,
            "same": current_commit.as_deref() == Some(preview.commit.as_str()),
            "asksMore": !had.covers(&wanted),
            "added": added,
        });
        tag_permission_rows(&mut summary, "added");
        Some(summary)
    }

    fn found_plugins_in(&self, host: &PluginHost) -> Vec<Found> {
        plugins::discover(Some(&self.project_root()), &host.hub.store)
    }

    fn winning(&self, id: &str) -> Result<Found, String> {
        self.found_plugins()
            .into_iter()
            .find(|entry| entry.id == id && entry.shadowed_by.is_none() && entry.manifest.is_ok())
            .ok_or_else(|| tr!("plugins.errors.plugin_id_not_found", id = id))
    }

    fn by_key(&self, key: &str) -> Result<Found, String> {
        self.found_plugins()
            .into_iter()
            .find(|entry| entry.key == key)
            .ok_or_else(|| tr!("plugins.labels.plugin_no_longer_exists"))
    }

    fn load_plugin(&self, id: &str) -> Result<Value, String> {
        let loaded = self.read_plugin(id);
        match &loaded {
            Ok(plugin) => tracing::info!(
                "Loaded plugin '{}' ({}) from {}",
                plugin
                    .get("manifest")
                    .and_then(|manifest| manifest.get("name"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(id),
                plugin
                    .get("origin")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("?"),
                plugin
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("?")
            ),
            Err(problem) => tracing::warn!("Plugin {id} not loaded: {problem}"),
        }
        loaded
    }

    fn read_plugin(&self, id: &str) -> Result<Value, String> {
        let found = self.winning(id)?;
        let manifest = found.manifest.clone()?;
        let state = self.plugins.borrow_mut().hub.store().state(&found.key);
        if !state.enabled {
            return Err(tr!("plugins.messages.name_disabled", name = manifest.name));
        }
        if plugins::needs_approval(&manifest.permissions, state.approved.as_deref()) {
            return Err(tr!(
                "plugins.messages.name_waiting_permission_approval",
                name = manifest.name
            ));
        }
        let mut sources = plugins::read_sources(&found.root)?;
        let testing = self
            .testing_plugin()
            .filter(|plugin| plugin == id)
            .map(|_| {
                plugins::read_tests(&found.root).map(|tests| {
                    let specs: Vec<String> = tests
                        .keys()
                        .filter(|path| plugins::is_spec(path))
                        .cloned()
                        .collect();
                    sources.extend(tests);
                    specs
                })
            });
        let testing = testing.transpose()?;
        let main = manifest.main.replace('\\', "/");
        if !sources.contains_key(&main) {
            return Err(tr!(
                "plugins.messages.entry_module_main_missing_name_defined_plugin",
                name = manifest.name,
                main = main
            ));
        }
        if manifest.permissions.document >= DocumentAccess::Read {
            self.project.borrow_mut().document_mut().follow_changes();
        }
        self.plugins.borrow_mut().hub.loaded.insert(
            id.to_owned(),
            Loaded {
                name: manifest.name.clone(),
                root: found.root.clone(),
                origin: found.origin,
                permissions: manifest.permissions,
                fingerprint: plugins::fingerprint(&found.root),
            },
        );
        Ok(json!({
            "manifest": manifest.to_json(),
            "origin": found.origin.name(),
            "path": found.root.display().to_string(),
            "main": main,
            "sources": sources,
            "testing": testing.map(|specs| json!({ "specs": specs })),
        }))
    }

    pub(super) fn plugin_manager_invoke(
        &self,
        method: &str,
        payload: &Value,
    ) -> Result<Value, String> {
        match method {
            "plugins.list" => Ok(self.plugin_list()),
            "plugins.load" => self.load_plugin(payload.text("id").unwrap_or_default()),
            "plugins.unload" => {
                let id = payload.text("id").unwrap_or_default();
                self.cancel_session(Some(id), "the plugin stopped");
                let mut host = self.plugins.borrow_mut();
                host.hub.loaded.remove(id);
                host.files.close(id);
                Ok(Value::Null)
            }
            "plugins.setEnabled" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                let enabled = payload.flag("enabled");
                let mut host = self.plugins.borrow_mut();
                let store = host.hub.store();
                store.update(key, |state| state.enabled = enabled);
                store.save()?;
                drop(host);
                Ok(self.plugin_list())
            }
            "plugins.approve" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                let found = self.by_key(key)?;
                let manifest = found.manifest.clone()?;
                let mut host = self.plugins.borrow_mut();
                let store = host.hub.store();
                store.update(key, |state| {
                    state.approved = Some(manifest.permissions.digest());
                    state.enabled = true;
                });
                store.save()?;
                drop(host);
                Ok(self.plugin_list())
            }
            "plugins.install" | "plugins.update" => {
                let (url, reference, expected) =
                    if method == "plugins.update" {
                        let id = payload
                            .text("id")
                            .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                        let mut host = self.plugins.borrow_mut();
                        let package =
                            host.hub.store().package(id).cloned().ok_or_else(|| {
                                tr!("plugins.messages.id_not_installed_git", id = id)
                            })?;
                        (package.url, package.reference, Some(id.to_owned()))
                    } else {
                        (
                            payload.text("url").unwrap_or_default().to_owned(),
                            payload.text("reference").map(str::to_owned),
                            None,
                        )
                    };
                let mut host = self.plugins.borrow_mut();
                let serial = host.next();
                let job = plugins::git::install(
                    serial,
                    &url,
                    reference.as_deref(),
                    expected.as_deref(),
                    None,
                    None,
                )?;
                host.hub.jobs.push(job);
                Ok(json!({ "job": serial }))
            }
            "plugins.checkUpdate" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                let found = self.by_key(key)?;
                let (url, reference, staging) = match found.origin {
                    Origin::Package => {
                        let package = self
                            .plugins
                            .borrow_mut()
                            .hub
                            .store()
                            .package(&found.id)
                            .cloned()
                            .ok_or_else(|| tr!("plugins.messages.plugin_not_installed_git"))?;
                        (package.url, package.reference, store::packages_dir())
                    }
                    _ => return Err(tr!("plugins.actions.update_checks_require_git_plugin")),
                };
                let staging =
                    staging.ok_or_else(|| tr!("plugins.labels.settings_folder_unavailable"))?;
                let mut host = self.plugins.borrow_mut();
                let serial = host.next();
                let job =
                    plugins::git::preview(serial, &url, reference.as_deref(), &found.id, staging)?;
                host.hub.jobs.push(job);
                host.hub.checking.insert(serial, found.origin);
                Ok(json!({ "job": serial }))
            }
            "plugins.preview" => {
                let serial = payload
                    .uint("preview")
                    .ok_or_else(|| tr!("plugins.actions.update_required"))?;
                self.preview_summary(serial)
                    .ok_or_else(|| tr!("plugins.actions.update_no_longer_available"))
            }
            "plugins.applyUpdate" => {
                let serial = payload
                    .uint("preview")
                    .ok_or_else(|| tr!("plugins.actions.update_required"))?;
                let (_, preview) = self
                    .plugins
                    .borrow_mut()
                    .hub
                    .previews
                    .remove(&serial)
                    .ok_or_else(|| tr!("plugins.actions.update_no_longer_available"))?;
                let packages = store::packages_dir()
                    .ok_or_else(|| tr!("plugins.labels.settings_folder_unavailable"))?;
                let package = plugins::git::apply_preview(&preview, &packages)?;
                let mut host = self.plugins.borrow_mut();
                let store = host.hub.store();
                store.packages.retain(|existing| existing.id != package.id);
                store.packages.push(package);
                store.save()?;
                Ok(self.plugin_list())
            }
            "plugins.discardPreview" => {
                let serial = payload
                    .uint("preview")
                    .ok_or_else(|| tr!("plugins.actions.update_required"))?;
                if let Some((_, preview)) = self.plugins.borrow_mut().hub.previews.remove(&serial) {
                    let _ = asterune_platform::fs::remove_dir_all(&preview.dir);
                }
                Ok(Value::Null)
            }
            "plugins.rollback" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                let found = self.by_key(key)?;
                match found.origin {
                    Origin::Package => {
                        let packages = store::packages_dir()
                            .ok_or_else(|| tr!("plugins.labels.settings_folder_unavailable"))?;
                        let mut host = self.plugins.borrow_mut();
                        let package = host
                            .hub
                            .store()
                            .package(&found.id)
                            .cloned()
                            .ok_or_else(|| tr!("plugins.messages.plugin_not_installed_git"))?;
                        let back = plugins::git::roll_back(&package, &packages)?;
                        let store = host.hub.store();
                        store.packages.retain(|existing| existing.id != back.id);
                        store.packages.push(back);
                        store.save()?;
                    }
                    _ => {
                        return Err(tr!("plugins.messages.version_rollback_requires_git_plugin"));
                    }
                }
                Ok(self.plugin_list())
            }
            "plugins.uninstall" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                let found = self.by_key(key)?;
                let mut host = self.plugins.borrow_mut();
                host.hub.loaded.remove(&found.id);
                let store = host.hub.store();
                match found.origin {
                    Origin::Package => {
                        let dir = store::packages_dir()
                            .ok_or_else(|| tr!("plugins.labels.plugin_folder_unavailable"))?
                            .join(&found.id);
                        if asterune_platform::fs::is_dir(&dir) {
                            asterune_platform::fs::remove_dir_all(&dir).map_err(|error| {
                                format!("{} could not be removed: {error}", dir.display())
                            })?;
                        }
                        store.packages.retain(|package| package.id != found.id);
                    }
                    Origin::Linked => store.linked.retain(|path| *path != found.root),
                    Origin::Project | Origin::User => {
                        return Err(tr!(
                            "plugins.messages.linked_plugin_folder_found_delete_folder_remove",
                            found = found.root.display().to_string()
                        ));
                    }
                }
                store.plugins.remove(key);
                store.save()?;
                drop(host);
                Ok(self.plugin_list())
            }
            "plugins.link" => {
                let path = PathBuf::from(
                    payload
                        .text("path")
                        .ok_or_else(|| tr!("plugins.labels.folder_required"))?,
                );
                if !asterune_platform::fs::is_file(path.join(plugins::manifest::FILE)) {
                    return Err(tr!(
                        "plugins.errors.invalid_plugin_folder_path_plugin_toml_missing",
                        path = path.display().to_string()
                    ));
                }
                let mut host = self.plugins.borrow_mut();
                let store = host.hub.store();
                if !store.linked.contains(&path) {
                    store.linked.push(path);
                }
                store.save()?;
                drop(host);
                Ok(self.plugin_list())
            }
            "plugins.create" => {
                let name = payload.text("name").unwrap_or_default();
                let publisher = payload.text("publisher").unwrap_or("me");
                let mut permissions = Permissions {
                    document: match payload.text("document") {
                        Some("none") => DocumentAccess::None,
                        Some("read") => DocumentAccess::Read,
                        _ => DocumentAccess::Write,
                    },
                    scripts: payload.flag("scripts"),
                    files: payload.flag("files"),
                    assets: match payload.text("assets") {
                        Some("read") => DocumentAccess::Read,
                        Some("write") => DocumentAccess::Write,
                        _ => DocumentAccess::None,
                    },
                };
                if permissions.scripts {
                    permissions.document = DocumentAccess::Write;
                }
                let (origin, root, id) = match payload.text("location") {
                    Some("user") => {
                        let parent = store::user_dir()
                            .ok_or_else(|| tr!("plugins.labels.settings_folder_unavailable"))?;
                        asterune_platform::fs::create_dir_all(&parent)
                            .map_err(|error| error.to_string())?;
                        let (root, id) =
                            plugins::scaffold::create(&parent, name, publisher, &permissions)?;
                        (Origin::User, root, id)
                    }
                    _ => {
                        let (root, id) = plugins::scaffold::create_package(
                            &self.project_root(),
                            name,
                            publisher,
                            &permissions,
                        )?;
                        (Origin::Project, root, id)
                    }
                };
                let key = store::state_key(origin, &id, Some(&self.project_root()));
                let mut host = self.plugins.borrow_mut();
                let store = host.hub.store();
                store.update(&key, |state| state.approved = Some(permissions.digest()));
                store.save()?;
                drop(host);
                Ok(json!({ "id": id, "key": key, "path": root.display().to_string() }))
            }
            "plugins.reveal" => {
                let path = PathBuf::from(
                    payload
                        .text("path")
                        .ok_or_else(|| tr!("plugins.labels.folder_required"))?,
                );
                if !asterune_platform::fs::exists(&path) {
                    asterune_platform::fs::create_dir_all(&path)
                        .map_err(|error| error.to_string())?;
                }
                reveal(&path)?;
                Ok(Value::Null)
            }
            "plugins.validate" => {
                let found = self.by_key(payload.text("key").unwrap_or_default())?;
                Ok(plugins::validate::validate(&found.root).to_json())
            }
            "plugins.updateTypes" => {
                let key = payload
                    .text("key")
                    .ok_or_else(|| tr!("plugins.labels.plugin_required"))?;
                let found = self.by_key(key)?;
                if !found.origin.watched() {
                    return Err(tr!("plugins.messages.installed_package_files_read_only"));
                }
                plugins::scaffold::write_types(&found.root)?;
                Ok(Value::Null)
            }
            "plugins.openSource" => {
                let chunk = payload
                    .text("chunk")
                    .ok_or_else(|| tr!("plugins.labels.file_required"))?;
                let line = payload.uint("line").unwrap_or(1);
                let (id, file) = chunk
                    .match_indices('/')
                    .nth(1)
                    .map(|(at, _)| (&chunk[..at], &chunk[at + 1..]))
                    .ok_or_else(|| tr!("plugins.labels.file_outside_plugin"))?;
                let found = self.winning(id)?;
                let root = found
                    .root
                    .canonicalize()
                    .map(asterune_fs::path::simplified)
                    .map_err(|error| error.to_string())?;
                let path = root
                    .join(file)
                    .canonicalize()
                    .map(asterune_fs::path::simplified)
                    .map_err(|_| format!("{file} is not in {}", found.root.display()))?;
                if !path.starts_with(&root) {
                    return Err(format!("{file} is not in the plugin's folder"));
                }
                Ok(json!({ "editor": open_in_editor(&path, line)? }))
            }
            other => Err(unknown_method(other)),
        }
    }

    fn track_plugin_job(&self, event: &Value) {
        if event["kind"] != "plugins.job" {
            return;
        }
        let Some(serial) = event.uint("job") else {
            return;
        };
        let message = event.text("message").map(str::to_owned);
        let mut tracked = self.plugin_tasks.borrow_mut();
        let task = *tracked.entry(serial).or_insert_with(|| {
            self.tasks.borrow_mut().track(
                self.task("plugins.git", tr!("tasks.titles.fetching_plugin"))
                    .icon("download")
                    .writes()
                    .uncancellable(),
            )
        });
        let mut hub = self.tasks.borrow_mut();
        match event.text("stage") {
            Some("failed") => {
                hub.end(task, crate::tasks::State::Failed, message);
                tracked.remove(&serial);
            }
            Some("done" | "preview" | "current") => {
                hub.end(task, crate::tasks::State::Done, message);
                tracked.remove(&serial);
            }
            _ => hub.report(task, None, message),
        }
    }

    pub(in crate::host) fn pump_plugins(&self) {
        let root = self.project_root();
        let events = {
            let mut host = self.plugins.borrow_mut();
            let mut events = host.hub.pump_jobs();
            events.extend(host.hub.watch(Some(&root)));
            events
        };
        for mut event in events {
            if event["stage"] == "preview"
                && let Some(serial) = event.uint("job")
                && let Some(summary) = self.preview_summary(serial)
            {
                if summary["same"] == json!(true) {
                    if let Some((_, preview)) =
                        self.plugins.borrow_mut().hub.previews.remove(&serial)
                    {
                        let _ = asterune_platform::fs::remove_dir_all(&preview.dir);
                    }
                    event["stage"] = json!("current");
                    event["message"] = json!(format!(
                        "{} is up to date ({})",
                        summary.text("name").unwrap_or_default(),
                        summary.text("version").unwrap_or_default()
                    ));
                }
                event["preview"] = summary;
            }
            self.track_plugin_job(&event);
            self.push(event);
        }
    }
}
