use std::path::{Path, PathBuf};

use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::StudioHost;
use crate::code::{CodeState, trust};
use crate::i18n::tr;
use crate::project::application;

impl StudioHost {
    pub(super) fn code(&self) -> std::cell::RefMut<'_, CodeState> {
        let root = self.project.borrow().root().to_path_buf();
        let mut code = self.code.borrow_mut();
        let gameplay = application::read(&root).ok().and_then(|manifest| {
            (manifest.runtime.language == asterune_build::Language::Rust)
                .then(|| manifest.runtime.gameplay.clone())
                .flatten()
        });
        code.follow(&root, gameplay.as_deref());
        code
    }

    pub(super) fn pump_code(&self) {
        let Ok(mut code) = self.code.try_borrow_mut() else {
            return;
        };
        if !code.is_rust() {
            return;
        }
        if let Some(check) = &mut code.role_check
            && let Some(result) = check.take()
        {
            code.role_check = None;
            match result {
                Ok(found) => code.role_diagnostics = found,
                Err(error) => tracing::warn!("Checking every role failed: {error}"),
            }
            code.revision += 1;
            let revision = code.revision;
            drop(code);
            self.push(json!({ "kind": "code", "revision": revision }));
            self.push(json!({ "kind": "problems" }));
            let Ok(again) = self.code.try_borrow_mut() else {
                return;
            };
            code = again;
        }
        if code.pump() {
            let revision = code.revision;
            drop(code);
            self.push(json!({ "kind": "code", "revision": revision }));
            let Ok(again) = self.code.try_borrow_mut() else {
                return;
            };
            code = again;
        }
        let root = self.project.borrow().root().to_path_buf();
        let crate::code::CodeState { files, watch, .. } = &mut *code;
        let Some(files) = files.as_mut() else {
            return;
        };
        let changes = watch.changes(|| {
            let mut list: Vec<PathBuf> =
                files.sources().into_iter().map(|(.., path)| path).collect();
            if let (Ok(project), Ok(sdk)) = (
                asterune_build::native::NativeProject::open(&root),
                asterune_build::native::Sdk::locate(),
            ) {
                list.extend(asterune_build::native::build_inputs(&project, &sdk));
            }
            list.sort();
            list.dedup();
            list
        });
        if changes.is_empty() {
            return;
        }
        tracing::debug!("Code files changed outside Studio: {}", changes.len());
        if changes.iter().any(|(path, _)| path.ends_with("Cargo.toml")) {
            files.rediscover();
        }
        if let Some(analyzer) = &code.analyzer {
            let events: Vec<Value> = changes
                .iter()
                .map(|(path, change)| {
                    json!({
                        "uri": crate::code::analyzer::uri(path),
                        "type": match change {
                            crate::code::Changed::Created => 1,
                            crate::code::Changed::Modified => 2,
                            crate::code::Changed::Deleted => 3,
                        },
                    })
                })
                .collect();
            analyzer.notify(
                "workspace/didChangeWatchedFiles",
                json!({ "changes": events }),
            );
        }
        let held: Vec<PathBuf> = code
            .live
            .keys()
            .filter_map(|id| {
                code.files
                    .as_ref()
                    .and_then(|files| files.path(*id))
                    .map(Path::to_path_buf)
            })
            .collect();
        if let Some(analyzer) = &mut code.analyzer {
            for (path, change) in &changes {
                if path.extension().is_none_or(|extension| extension != "rs") || held.contains(path)
                {
                    continue;
                }
                match change {
                    crate::code::Changed::Deleted => analyzer.close(path),
                    _ => {
                        if let Ok(text) = asterune_platform::fs::read_to_string(path) {
                            analyzer.sync(path, &text);
                        }
                    }
                }
            }
        }
        code.revision += 1;
        let revision = code.revision;
        drop(code);
        self.playtest.borrow_mut().want_prebuild();
        self.push(json!({ "kind": "code", "revision": revision }));
        self.push(json!({ "kind": "scriptsChanged" }));
    }

    fn code_step<T>(
        &self,
        code: &mut CodeState,
        label: &str,
        run: impl FnOnce(&mut CodeState) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = code
            .files
            .as_ref()
            .map(|files| files.snapshot())
            .unwrap_or_default();
        let result = run(code)?;
        let after = code
            .files
            .as_ref()
            .map(|files| files.snapshot())
            .unwrap_or_default();
        let step = crate::code::FileStep::between(&before, &after);
        if !step.is_empty() {
            let token = rand::random::<u64>();
            code.history.insert(token, step);
            self.project
                .borrow_mut()
                .document_mut()
                .record_external(label, token);
            self.scene.dirty.set(true);
        }
        Ok(result)
    }

    fn rename_code(&self, code: &mut CodeState, payload: &Value) -> Result<Value, String> {
        let id = payload.require().id("id")?;
        let name = payload.require().text("name")?;
        let files = code.files.as_mut().expect("rust");
        let path = files.path(id).ok_or("no such file")?.to_path_buf();
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let module = crate::code::files::is_module(&path)
            && !matches!(stem.as_str(), "lib" | "main" | "mod");
        let owner = files.owner(id);
        let mut analyzer_problem: Option<String> = None;
        if module
            && code.analyzer.is_some()
            && let Some(owner) = owner.clone()
        {
            let new = crate::code::files::module_name(name).map_err(|error| error.to_string())?;
            let owner_text =
                asterune_platform::fs::read_to_string(&owner).map_err(|error| error.to_string())?;
            let declared = owner_text.lines().enumerate().find_map(|(line, text)| {
                let at = text.find(&format!("mod {stem};"))?;
                Some((line as u64 + 1, (at + 4) as u64 + 1))
            });
            if let Some((line, column)) = declared {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                owner_text.hash(&mut hasher);
                let key = format!("{id}:{new}:{:x}", hasher.finish());
                let cached = code
                    .refactor
                    .take()
                    .filter(|(known, _)| *known == key)
                    .map(|(_, edit)| edit);
                let edit = match cached {
                    Some(edit) => Ok(edit),
                    None => match code.ask(
                        "textDocument/rename",
                        crate::code::analyzer::Analyzer::at_params(
                            &owner,
                            line,
                            column,
                            json!({ "newName": new }),
                        ),
                        key.clone(),
                    ) {
                        crate::code::Asked::Pending => return Ok(json!({ "pending": true })),
                        crate::code::Asked::Answer(answer) => answer,
                    },
                };
                if let Err(error) = &edit {
                    tracing::warn!(
                        "rust-analyzer could not rename {stem} ({error}). Using text replacement"
                    );
                    analyzer_problem = Some(error.clone());
                }
                if let Ok(edit) = edit {
                    let files = code.files.as_ref().expect("rust");
                    let changed = edited_files(&edit);
                    let renamed_file = path.with_file_name(format!("{new}.rs"));
                    let folders = [path.with_file_name(&stem), path.with_file_name(&new)];
                    let others: Vec<String> = changed
                        .iter()
                        .filter(|file| {
                            **file != path
                                && **file != owner
                                && **file != renamed_file
                                && !folders.iter().any(|folder| file.starts_with(folder))
                        })
                        .map(|file| files.relative(file))
                        .collect();
                    if !others.is_empty() && !payload.flag("confirm") {
                        code.refactor = Some((key, edit));
                        return Ok(json!({ "preview": {
                            "from": stem,
                            "to": new,
                            "files": changed.iter().map(|file| files.relative(file)).collect::<Vec<_>>(),
                        } }));
                    }
                    let renamed = self.code_step(code, &format!("Rename to {new}"), |code| {
                        apply_workspace_edit(&edit).map_err(|error| error.to_string())?;
                        let folder = path.with_file_name(&stem);
                        let to_folder = path.with_file_name(&new);
                        if asterune_platform::fs::is_dir(&folder)
                            && !asterune_platform::fs::exists(&to_folder)
                        {
                            asterune_platform::fs::rename(&folder, &to_folder)
                                .map_err(|error| error.to_string())?;
                        }
                        let files = code.files.as_mut().expect("rust");
                        files.moved(&path);
                        files.moved(&folder);
                        Ok(files.id(&path.with_file_name(format!("{new}.rs"))))
                    })?;
                    if let Some(text) = code.live.remove(&id) {
                        code.live.insert(renamed, text);
                    }
                    if let Some(analyzer) = &code.analyzer {
                        analyzer.saved(&owner);
                    }
                    self.playtest.borrow_mut().want_prebuild();
                    code.revision += 1;
                    self.push(json!({ "kind": "scriptsChanged" }));
                    return Ok(json!({ "id": renamed, "notFixed": [] }));
                }
            }
        }
        let (renamed, not_fixed) = self.code_step(code, &format!("Rename to {name}"), |code| {
            let files = code.files.as_mut().expect("rust");
            let renamed = files.rename(id, name).map_err(|error| error.to_string())?;
            let not_fixed = if module {
                let to = files
                    .path(renamed)
                    .map(Path::to_path_buf)
                    .unwrap_or_default();
                files
                    .rewrite_paths(&path, &to, owner, false)
                    .map_err(|error| error.to_string())?
            } else {
                Vec::new()
            };
            Ok((renamed, not_fixed))
        })?;
        if let Some(text) = code.live.remove(&id) {
            code.live.insert(renamed, text);
        }
        self.playtest.borrow_mut().want_prebuild();
        code.revision += 1;
        self.push(json!({ "kind": "scriptsChanged" }));
        Ok(json!({
            "id": renamed,
            "notFixed": not_fixed,
            "withoutAnalyzer": module,
            "analyzerProblem": analyzer_problem,
        }))
    }

    pub(super) fn code_history_moved(&self, token: u64, undone: bool) {
        let Ok(mut code) = self.code.try_borrow_mut() else {
            return;
        };
        let Some(step) = code.history.get(&token).cloned() else {
            return;
        };
        if let Err(error) = step.apply(undone) {
            tracing::error!("Failed to restore Rust files: {error}");
            self.push(json!({
                "kind": "output",
                "text": format!("Failed to restore Rust files: {error}"),
                "severity": "error",
                "source": "Code",
            }));
        }
        code.revision += 1;
        let revision = code.revision;
        drop(code);
        self.playtest.borrow_mut().want_prebuild();
        self.push(json!({ "kind": "code", "revision": revision }));
        self.push(json!({ "kind": "scriptsChanged" }));
    }

    fn code_status(&self, code: &mut CodeState) -> Value {
        let root = self.project.borrow().root().to_path_buf();
        let toolchain = code.toolchain();
        json!({
            "rust": code.is_rust(),
            "revision": code.revision,
            "trusted": trust::trusted(&root),
            "shared": trust::shared(&root),
            "toolchain": toolchain,
            "analyzer": match &code.analyzer {
                Some(analyzer) => json!(analyzer.status()),
                None if code.analyzer_starting() => json!({ "ready": false, "doing": "Starting", "running": true }),
                None => Value::Null,
            },
            "analyzerProblem": code.analyzer_problem,
            "analyzerOff": code.analyzer_off,
            "checking": self.playtest.borrow().prebuilding(),
            "installing": code.install.as_ref().map(|install| install.what),
            "installProblem": code.install_problem,
            "analysisRole": code.analysis_role.unwrap_or(asterune_build::native::Role::Offline).id(),
            "checkingRoles": code.role_check.is_some(),
        })
    }

    pub(super) fn code_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        if method == "code.save"
            && let Some(id) = payload.uint("id").filter(|id| super::packages::is_row(*id))
        {
            self.package_save(id, payload.require().text("text")?)?;
            return Ok(json!({ "ok": true }));
        }
        let mut code = self.code();
        if !code.is_rust() {
            return match method {
                "code.state" => Ok(json!({ "rust": false })),
                "code.trust" | "code.distrust" => {
                    let root = self.project.borrow().root().to_path_buf();
                    if method == "code.trust" {
                        trust::trust(&root)
                    } else {
                        trust::distrust(&root)
                    }
                    .map_err(|error| error.to_string())?;
                    Ok(json!({ "rust": false }))
                }
                _ => Err("project uses Astra gameplay scripts and has no Rust code".into()),
            };
        }
        match method {
            "code.state" => {
                code.ensure_analyzer();
                Ok(self.code_status(&mut code))
            }
            "code.select" => {
                self.scene.code_selected.set(payload.uint("id"));
                self.scene.code_dropped.set(false);
                Ok(Value::Null)
            }
            "code.tree" => {
                let open = payload.ids("open");
                let closed = payload.ids("closed");
                let files = code.files.as_mut().expect("rust");
                let rows = files.rows(&open, &closed);
                Ok(json!({ "rows": rows, "revision": code.revision }))
            }
            "code.create" => {
                let parent = payload.require().id("parent")?;
                let name = payload.require().text("name")?;
                let id = self.code_step(&mut code, &format!("New module {name}"), |code| {
                    let files = code.files.as_mut().expect("rust");
                    files
                        .create_module(parent, name)
                        .map_err(|error| error.to_string())
                })?;
                self.playtest.borrow_mut().want_prebuild();
                code.revision += 1;
                Ok(json!({ "id": id }))
            }
            "code.folder" => {
                let parent = payload.require().id("parent")?;
                let name = payload.require().text("name")?;
                let id = self.code_step(&mut code, &format!("New folder {name}"), |code| {
                    let files = code.files.as_mut().expect("rust");
                    files
                        .create_folder(parent, name)
                        .map_err(|error| error.to_string())
                })?;
                self.playtest.borrow_mut().want_prebuild();
                code.revision += 1;
                Ok(json!({ "id": id }))
            }
            "code.rename" => self.rename_code(&mut code, payload),
            "code.move" | "code.moveInto" => {
                let id = payload.require().id("id")?;
                let files = code.files.as_mut().expect("rust");
                let parent = if method == "code.move" {
                    let side = match payload.require().text("side")? {
                        "server" => crate::code::files::Side::Server,
                        "client" => crate::code::files::Side::Client,
                        "shared" => crate::code::files::Side::Shared,
                        other => {
                            return Err(format!(
                                "invalid target side {other:?}: expected server, client, or shared"
                            ));
                        }
                    };
                    files
                        .side_module(id, side)
                        .map_err(|error| error.to_string())?
                } else {
                    payload.require().id("parent")?
                };
                let from = files.path(id).ok_or("no such module")?.to_path_buf();
                let old_owner = files.owner(id);
                let (moved, not_fixed) = self.code_step(&mut code, "Move module", |code| {
                    let files = code.files.as_mut().expect("rust");
                    let moved = files
                        .move_into(id, parent)
                        .map_err(|error| error.to_string())?;
                    let to = files.path(moved).map(Path::to_path_buf).unwrap_or_default();
                    let not_fixed = files
                        .rewrite_paths(&from, &to, old_owner, true)
                        .map_err(|error| error.to_string())?;
                    Ok((moved, not_fixed))
                })?;
                if let Some(text) = code.live.remove(&id) {
                    code.live.insert(moved, text);
                }
                self.playtest.borrow_mut().want_prebuild();
                code.revision += 1;
                drop(code);
                self.push(json!({ "kind": "scriptsChanged" }));
                Ok(json!({ "id": moved, "notFixed": not_fixed }))
            }
            "code.delete" => {
                let id = payload.require().id("id")?;
                let path = code
                    .files
                    .as_ref()
                    .and_then(|files| files.path(id))
                    .map(Path::to_path_buf);
                if let (Some(path), Some(analyzer)) = (&path, &mut code.analyzer) {
                    analyzer.close(path);
                }
                let aside = self.code_step(&mut code, "Delete", |code| {
                    let files = code.files.as_mut().expect("rust");
                    files.delete(id).map_err(|error| error.to_string())
                })?;
                code.live.remove(&id);
                self.playtest.borrow_mut().want_prebuild();
                code.revision += 1;
                Ok(json!({ "movedTo": aside }))
            }
            "code.save" => {
                let id = payload.require().id("id")?;
                let text = payload.require().text("text")?;
                let files = code.files.as_ref().expect("rust");
                let path = files.save(id, text).map_err(|error| error.to_string())?;
                code.watch.own(&path);
                code.live.insert(id, text.to_owned());
                if let Some(analyzer) = &code.analyzer {
                    analyzer.saved(&path);
                }
                let mut playtest = self.playtest.borrow_mut();
                playtest.want_prebuild();
                if !crate::settings::enabled(crate::settings::PLAYTEST_RESTART_ON_EDIT) {
                    playtest.note_edit_while_playing();
                }
                drop(playtest);
                code.revision += 1;
                Ok(json!({ "ok": true }))
            }
            "code.find" => {
                let path = payload.require().text("path")?;
                let files = code.files.as_mut().expect("rust");
                let id = files
                    .locate(Path::new(path))
                    .ok_or("no such file in the game")?;
                Ok(json!({ "id": id }))
            }
            "code.reveal" => {
                let id = payload.require().id("id")?;
                let path = code
                    .files
                    .as_ref()
                    .and_then(|files| files.path(id))
                    .map(Path::to_path_buf)
                    .ok_or("no such file")?;
                super::export::reveal(&path).map_err(|error| error.to_string())?;
                Ok(Value::Null)
            }
            "code.trust" => {
                let root = self.project.borrow().root().to_path_buf();
                trust::trust(&root).map_err(|error| error.to_string())?;
                code.analyzer_problem = None;
                code.revision += 1;
                code.ensure_analyzer();
                self.playtest.borrow_mut().want_prebuild();
                Ok(self.code_status(&mut code))
            }
            "code.distrust" => {
                let root = self.project.borrow().root().to_path_buf();
                trust::distrust(&root).map_err(|error| error.to_string())?;
                code.untrusted();
                Ok(self.code_status(&mut code))
            }
            "code.install" => {
                let what = code.install()?;
                Ok(json!({ "installing": what }))
            }
            "code.analyzer" => {
                if payload.flag("on") {
                    code.allow_analyzer();
                    code.ensure_analyzer();
                } else {
                    code.stop_analyzer();
                }
                Ok(self.code_status(&mut code))
            }
            "code.check" => {
                self.playtest.borrow_mut().want_prebuild();
                Ok(Value::Null)
            }
            "code.role" => {
                let role = asterune_build::native::Role::parse(payload.require().text("role")?)
                    .ok_or("Invalid build role. Use client, server, or offline")?;
                code.set_analysis_role(role);
                Ok(self.code_status(&mut code))
            }
            "code.checkRoles" => {
                if code.role_check.is_some() {
                    return Ok(self.code_status(&mut code));
                }
                let root = self.project.borrow().root().to_path_buf();
                let spec =
                    crate::tasks::Spec::new("code.checkRoles", tr!("editor.tasks.check_roles"))
                        .icon("class/hammer")
                        .supersede("code.checkRoles");
                let spawned =
                    self.tasks
                        .borrow_mut()
                        .spawn(spec, move |ctx: &crate::tasks::TaskContext| {
                            use asterune_build::native::{
                                self, BuildError, BuildOptions, CargoStatus, Role,
                            };
                            let project = native::NativeProject::open(&root).map_err(|error| {
                                crate::tasks::TaskError::from(anyhow::anyhow!("{error}"))
                            })?;
                            let sdk = native::Sdk::locate().map_err(|error| {
                                crate::tasks::TaskError::from(anyhow::anyhow!("{error}"))
                            })?;
                            let options = BuildOptions {
                                status: CargoStatus::Events,
                                cancel: Some(ctx.cancel().flag()),
                                background: true,
                                ..BuildOptions::default()
                            };
                            let mut found = Vec::new();
                            for (index, role) in Role::ALL.into_iter().enumerate() {
                                ctx.checkpoint()?;
                                let part = ctx.part(index as f32 / 3.0, (index + 1) as f32 / 3.0);
                                part.stage(role.id().to_owned());
                                let said = native::check(&project, &sdk, role, &options, |event| {
                                    if let asterune_build::native::BuildEvent::Progress {
                                        done,
                                        total,
                                        ..
                                    } = event
                                    {
                                        part.steps(done, total);
                                    }
                                });
                                match said {
                                    Ok(list)
                                    | Err(BuildError::Failed {
                                        diagnostics: list, ..
                                    }) => {
                                        found.extend(
                                            list.into_iter().map(|diagnostic| (role, diagnostic)),
                                        );
                                    }
                                    Err(BuildError::Cancelled) => {
                                        return Err(crate::tasks::TaskError::Cancelled);
                                    }
                                    Err(error) => {
                                        return Err(crate::tasks::TaskError::from(
                                            anyhow::anyhow!("{error}"),
                                        ));
                                    }
                                }
                            }
                            Ok(found)
                        });
                code.role_check = Some(spawned);
                code.revision += 1;
                Ok(self.code_status(&mut code))
            }
            other => Err(super::unknown_method(other)),
        }
    }

    pub(super) fn code_source(&self, id: u64) -> Value {
        let mut code = self.code();
        let Some(path) = code
            .files
            .as_ref()
            .and_then(|files| files.path(id))
            .map(Path::to_path_buf)
        else {
            return Value::Null;
        };
        let Some(text) = code.text(id) else {
            return Value::Null;
        };
        let inside = path.starts_with(self.project.borrow().root());
        let language = match path.extension().and_then(|extension| extension.to_str()) {
            Some("rs") => "rust",
            Some("toml") => "toml",
            Some("wgsl") => "wgsl",
            _ => "text",
        };
        code.ensure_analyzer();
        json!({
            "id": id,
            "name": display_name(&path),
            "class": code_class(&path),
            "source": text,
            "disk": asterune_platform::fs::read_to_string(&path).ok(),
            "disabled": false,
            "language": language,
            "path": code.files.as_ref().map(|files| files.relative(&path)),
            "readOnly": !inside,
        })
    }

    pub(super) fn code_lang(
        &self,
        method: &str,
        id: u64,
        payload: &Value,
    ) -> Result<Value, String> {
        let mut held = self.code();
        let code = &mut *held;
        let Some(path) = code
            .files
            .as_ref()
            .and_then(|files| files.path(id))
            .map(Path::to_path_buf)
        else {
            return Ok(Value::Null);
        };
        let rust = path.extension().is_some_and(|extension| extension == "rs");
        match method {
            "lang.sync" => {
                match payload.text("source") {
                    Some(text) => {
                        code.live.insert(id, text.to_owned());
                        if rust && let Some(analyzer) = &mut code.analyzer {
                            analyzer.sync(&path, text);
                        }
                    }
                    None => {
                        code.live.remove(&id);
                    }
                }
                return Ok(json!({ "ok": true }));
            }
            "lang.close" => {
                code.live.remove(&id);
                code.semantic.remove(&id);
                if let Some(analyzer) = &mut code.analyzer {
                    analyzer.close(&path);
                }
                return Ok(Value::Null);
            }
            _ => {}
        }
        if rust && method == "lang.format" {
            let text = code.text(id).unwrap_or_default();
            return Ok(match crate::code::toolchain::format_rust(&path, &text) {
                Ok(text) => json!({ "text": text }),
                Err(error) => json!({ "error": error }),
            });
        }
        if !rust {
            return Ok(match method {
                "lang.diagnostics" => json!({ "diagnostics": [] }),
                "lang.highlights" => json!({ "lines": {} }),
                "lang.definition" | "lang.references" | "lang.occurrences" | "lang.symbols"
                | "lang.folds" => json!([]),
                _ => Value::Null,
            });
        }
        let text = code.text(id).unwrap_or_default();
        if let Some(analyzer) = &mut code.analyzer
            && !analyzer.is_open(&path)
        {
            analyzer.sync(&path, &text);
        }
        let line = payload.uint("line").unwrap_or(1);
        let column = payload.uint("column").unwrap_or(1);
        let text_hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            text.hash(&mut hasher);
            hasher.finish()
        };
        let key = |extra: &str| format!("{id}:{line}:{column}:{text_hash:x}:{extra}");
        let at =
            |extra: Value| crate::code::analyzer::Analyzer::at_params(&path, line, column, extra);
        let document = json!({ "textDocument": { "uri": crate::code::analyzer::uri(&path) } });
        macro_rules! asked {
            ($method:literal, $params:expr, $key:expr) => {
                match code.ask($method, $params, $key) {
                    crate::code::Asked::Pending => return Ok(json!({ "kind": "pending" })),
                    crate::code::Asked::Answer(answer) => answer,
                }
            };
        }
        match method {
            "lang.diagnostics" => {
                let role = code
                    .analysis_role
                    .unwrap_or(asterune_build::native::Role::Offline);
                let rows: Vec<Value> = match &code.analyzer {
                    Some(analyzer) => analyzer
                        .diagnostics(&path)
                        .iter()
                        .map(|diagnostic| labelled(lsp_diagnostic(diagnostic), role))
                        .collect(),
                    None => {
                        let built = self.playtest.borrow().native_diagnostics();
                        let files = code.files.as_mut().expect("rust");
                        let mut rows = Vec::new();
                        for diagnostic in &built {
                            if let Some((file, ..)) = &diagnostic.location
                                && files.locate(file) == Some(id)
                            {
                                rows.push(rustc_diagnostic(diagnostic));
                            }
                        }
                        rows
                    }
                };
                Ok(json!({ "mode": "rust", "diagnostics": rows }))
            }
            "lang.highlights" => Ok(semantic_highlights(code, id, &path, &text, payload)),
            "lang.complete" => {
                if code.analyzer.is_none() {
                    return Ok(Value::Null);
                }
                let answer = asked!("textDocument/completion", at(json!({})), key(""));
                Ok(answer
                    .map(|answer| completions(&answer, line, column))
                    .unwrap_or(Value::Null))
            }
            "lang.hover" => {
                if code.analyzer.is_none() {
                    return Ok(Value::Null);
                }
                let answer = asked!("textDocument/hover", at(json!({})), key(""));
                Ok(answer.map(|answer| hover(&answer)).unwrap_or(Value::Null))
            }
            "lang.signature" => {
                if code.analyzer.is_none() {
                    return Ok(Value::Null);
                }
                let answer = asked!("textDocument/signatureHelp", at(json!({})), key(""));
                Ok(answer
                    .map(|answer| signature(&answer, line, column))
                    .unwrap_or(Value::Null))
            }
            "lang.definition" => {
                if code.analyzer.is_none() {
                    return Ok(json!([]));
                }
                let answer = asked!("textDocument/definition", at(json!({})), key(""))
                    .unwrap_or(Value::Null);
                let root = self.project.borrow().root().to_path_buf();
                let files = code.files.as_mut().expect("rust");
                let mut targets = Vec::new();
                for (path, range) in locations(&answer) {
                    let inside = path.starts_with(&root);
                    let id = files.id(&path);
                    targets.push(merge(
                        range,
                        json!({
                            "kind": "source",
                            "id": id,
                            "script": path.file_name().map(|name| name.to_string_lossy().into_owned()),
                            "readOnly": !inside,
                        }),
                    ));
                }
                Ok(json!(targets))
            }
            "lang.references" | "lang.occurrences" => {
                if code.analyzer.is_none() {
                    return Ok(json!([]));
                }
                let found = if method == "lang.references" {
                    asked!(
                        "textDocument/references",
                        at(json!({ "context": { "includeDeclaration": true } })),
                        key("")
                    )
                } else {
                    asked!("textDocument/documentHighlight", at(json!({})), key("")).map(
                        |highlights| {
                            let here = crate::code::analyzer::uri(&path);
                            json!(
                                highlights
                                    .as_array()
                                    .cloned()
                                    .unwrap_or_default()
                                    .into_iter()
                                    .map(|mut highlight| {
                                        highlight["uri"] = json!(here);
                                        highlight
                                    })
                                    .collect::<Vec<_>>()
                            )
                        },
                    )
                };
                let found = found.unwrap_or(Value::Null);
                let mut rows = Vec::new();
                for item in found.as_array().cloned().unwrap_or_default() {
                    let Some(file) = item["uri"]
                        .as_str()
                        .and_then(crate::code::analyzer::path_of)
                    else {
                        continue;
                    };
                    let range = lsp_range(&item["range"]);
                    let start_line = range["line"].as_u64().unwrap_or(1);
                    let file_id = code.files.as_mut().expect("rust").id(&file);
                    let text = code
                        .text(file_id)
                        .and_then(|text| {
                            text.lines().nth(start_line as usize - 1).map(str::to_owned)
                        })
                        .unwrap_or_default();
                    rows.push(merge(
                        range,
                        json!({
                            "id": file_id,
                            "script": file.file_name().map(|name| name.to_string_lossy().into_owned()),
                            "write": item["kind"].as_u64() == Some(3),
                            "declaration": false,
                            "text": text,
                        }),
                    ));
                }
                Ok(json!(rows))
            }
            "lang.prepareRename" => {
                if code.analyzer.is_none() {
                    return Ok(json!({ "error": "Start rust-analyzer to rename this symbol" }));
                }
                match asked!("textDocument/prepareRename", at(json!({})), key("")) {
                    Ok(Value::Null) => Ok(json!({ "error": "Nothing to rename here" })),
                    Ok(found) => {
                        let range = if found.get("range").is_some() {
                            &found["range"]
                        } else {
                            &found
                        };
                        let shown = lsp_range(range);
                        let name = found["placeholder"]
                            .as_str()
                            .map(str::to_owned)
                            .or_else(|| {
                                text.lines()
                                    .nth(shown["line"].as_u64().unwrap_or(1) as usize - 1)
                                    .and_then(|row| {
                                        row.get(
                                            shown["column"].as_u64().unwrap_or(1) as usize - 1
                                                ..shown["endColumn"].as_u64().unwrap_or(1) as usize
                                                    - 1,
                                        )
                                    })
                                    .map(str::to_owned)
                            });
                        Ok(merge(shown, json!({ "text": name })))
                    }
                    Err(error) => Ok(json!({ "error": error })),
                }
            }
            "lang.rename" => {
                let name = payload.text("name").unwrap_or_default();
                if code.analyzer.is_none() {
                    return Ok(json!({ "error": "Start rust-analyzer to rename this symbol" }));
                }
                let edit = match asked!(
                    "textDocument/rename",
                    at(json!({ "newName": name })),
                    key(name)
                ) {
                    Ok(edit) => edit,
                    Err(error) => return Ok(json!({ "error": error })),
                };
                let mut scripts = Vec::new();
                for (file, edits) in workspace_edits(&edit) {
                    let file_id = code.files.as_mut().expect("rust").id(&file);
                    let Some(source) = code.text(file_id) else {
                        continue;
                    };
                    let applied = apply_edits(&source, &edits);
                    scripts.push(json!({
                        "id": file_id,
                        "script": file.file_name().map(|name| name.to_string_lossy().into_owned()),
                        "edits": edits.iter().map(|(range, text)| merge(lsp_range(range), json!({ "text": text }))).collect::<Vec<_>>(),
                        "source": applied,
                    }));
                }
                Ok(json!({ "scripts": scripts }))
            }
            "lang.symbols" => {
                if code.analyzer.is_none() {
                    return Ok(json!([]));
                }
                let found = asked!(
                    "textDocument/documentSymbol",
                    document.clone(),
                    format!("{id}:{text_hash:x}")
                )
                .unwrap_or(Value::Null);
                Ok(json!(
                    found
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(symbol)
                        .collect::<Vec<_>>()
                ))
            }
            "lang.folds" => {
                if code.analyzer.is_none() {
                    return Ok(json!(brace_folds(&text)));
                }
                let found = asked!(
                    "textDocument/foldingRange",
                    document.clone(),
                    format!("{id}:{text_hash:x}")
                )
                .unwrap_or(Value::Null);
                Ok(json!(
                    found
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|fold| {
                            let start = fold["startLine"].as_u64()?;
                            let end = fold["endLine"].as_u64()?;
                            (end > start).then(|| json!({ "start": start + 1, "endLine": end + 1, "kind": fold["kind"] }))
                        })
                        .collect::<Vec<_>>()
                ))
            }
            "lang.actions" | "lang.organizeImports" => {
                if code.analyzer.is_none() {
                    return Ok(if method == "lang.actions" {
                        json!([])
                    } else {
                        json!({ "error": "Start rust-analyzer to organize imports" })
                    });
                }
                let organize = method == "lang.organizeImports";
                let end_line = payload.uint("endLine").unwrap_or(line);
                let end_column = payload.uint("endColumn").unwrap_or(column);
                let (from, to) = if organize {
                    ((0, 0), (text.lines().count() as u64, 0))
                } else {
                    ((line - 1, column - 1), (end_line - 1, end_column - 1))
                };
                let diagnostics: Vec<Value> = code
                    .analyzer
                    .as_ref()
                    .map(|analyzer| analyzer.diagnostics(&path))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|diagnostic| {
                        let start = diagnostic["range"]["start"]["line"].as_u64().unwrap_or(0);
                        let end = diagnostic["range"]["end"]["line"].as_u64().unwrap_or(start);
                        start <= to.0 && end >= from.0
                    })
                    .collect();
                let mut params = json!({
                    "textDocument": { "uri": crate::code::analyzer::uri(&path) },
                    "range": {
                        "start": { "line": from.0, "character": from.1 },
                        "end": { "line": to.0, "character": to.1 },
                    },
                    "context": { "diagnostics": diagnostics },
                });
                if organize {
                    params["context"]["only"] = json!(["source.organizeImports"]);
                }
                let found = asked!(
                    "textDocument/codeAction",
                    params,
                    format!("{}:{}", key(&format!("{end_line}:{end_column}")), method)
                )
                .unwrap_or(Value::Null);
                let list: Vec<Value> = found
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|item| item.get("edit").is_some() || item.get("data").is_some())
                    .collect();
                if organize {
                    let Some(first) = list.into_iter().next() else {
                        return Ok(json!({ "text": Value::Null }));
                    };
                    code.actions = vec![first];
                    return self.apply_code_action(code, id, &path, 0);
                }
                let rows: Vec<Value> = list
                    .iter()
                    .enumerate()
                    .map(|(index, item)| {
                        json!({
                            "title": item["title"],
                            "kind": "resolve",
                            "category": item["kind"],
                            "preferred": item["isPreferred"],
                            "index": index,
                        })
                    })
                    .collect();
                code.actions = list;
                Ok(json!(rows))
            }
            "lang.inlays" => {
                if code.analyzer.is_none() {
                    return Ok(json!({ "lines": {} }));
                }
                let from = payload.uint("from").unwrap_or(1).max(1) - 1;
                let to = payload
                    .uint("to")
                    .unwrap_or(u64::MAX)
                    .min(text.lines().count() as u64);
                let found = asked!(
                    "textDocument/inlayHint",
                    json!({
                        "textDocument": { "uri": crate::code::analyzer::uri(&path) },
                        "range": { "start": { "line": from, "character": 0 }, "end": { "line": to, "character": 0 } },
                    }),
                    format!("{id}:{from}:{to}:{text_hash:x}")
                )
                .unwrap_or(Value::Null);
                let rows: Vec<&str> = text.lines().collect();
                let mut types: std::collections::BTreeMap<u64, Vec<String>> = Default::default();
                let mut names: std::collections::BTreeMap<u64, Vec<String>> = Default::default();
                for hint in found.as_array().cloned().unwrap_or_default() {
                    let line = hint["position"]["line"].as_u64().unwrap_or(0);
                    let at = hint["position"]["character"].as_u64().unwrap_or(0) as usize;
                    let label = match &hint["label"] {
                        Value::String(text) => text.clone(),
                        Value::Array(parts) => parts
                            .iter()
                            .filter_map(|part| part["value"].as_str())
                            .collect(),
                        _ => continue,
                    };
                    let label = label.trim().to_owned();
                    if hint["kind"].as_u64() == Some(2) {
                        names
                            .entry(line + 1)
                            .or_default()
                            .push(label.trim_end_matches(':').to_owned());
                    } else if let Some(ty) = label.strip_prefix(':') {
                        let before = rows
                            .get(line as usize)
                            .and_then(|row| row.get(..at))
                            .unwrap_or_default();
                        let name: String = before
                            .chars()
                            .rev()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        if !name.is_empty() && !ty.trim().is_empty() {
                            types
                                .entry(line + 1)
                                .or_default()
                                .push(format!("{name}: {}", ty.trim()));
                        }
                    }
                }
                let mut out = serde_json::Map::new();
                let lines: std::collections::BTreeSet<u64> =
                    types.keys().chain(names.keys()).copied().collect();
                for line in lines {
                    let mut shown = types.remove(&line).unwrap_or_default().join("  ");
                    if let Some(names) = names.remove(&line) {
                        if !shown.is_empty() {
                            shown.push_str("  ");
                        }
                        shown.push_str(&format!("({})", names.join(", ")));
                    }
                    out.insert(line.to_string(), json!(shown));
                }
                Ok(json!({ "lines": out }))
            }
            "lang.applyAction" => {
                let index = payload.uint("index").unwrap_or(0) as usize;
                self.apply_code_action(code, id, &path, index)
            }
            "lang.excerpt" => {
                let line = payload.uint("line").unwrap_or(1).max(1) as usize - 1;
                let before = payload.uint("before").unwrap_or(2).min(40) as usize;
                let after = payload.uint("after").unwrap_or(2).min(40) as usize;
                let lines: Vec<&str> = text.lines().collect();
                let from = line.saturating_sub(before);
                let to = (line + after).min(lines.len().saturating_sub(1));
                let rows: Vec<Value> = (from..=to)
                    .filter_map(|at| Some(json!({ "line": at + 1, "text": lines.get(at)? })))
                    .collect();
                Ok(json!({ "lines": rows, "count": lines.len() }))
            }
            _ => Ok(Value::Null),
        }
    }

    fn apply_code_action(
        &self,
        code: &mut CodeState,
        id: u64,
        path: &Path,
        index: usize,
    ) -> Result<Value, String> {
        let Some(mut action) = code.actions.get(index).cloned() else {
            return Ok(json!({ "error": "Code action expired. Request code actions again" }));
        };
        if action.get("edit").is_none() {
            let key = format!("resolve:{id}:{index}:{}", action["title"]);
            match code.ask("codeAction/resolve", action.clone(), key) {
                crate::code::Asked::Pending => return Ok(json!({ "kind": "pending" })),
                crate::code::Asked::Answer(Ok(resolved)) => {
                    action = resolved;
                    if let Some(slot) = code.actions.get_mut(index) {
                        *slot = action.clone();
                    }
                }
                crate::code::Asked::Answer(Err(error)) => return Ok(json!({ "error": error })),
            }
        }
        let edit = &action["edit"];
        let mut here = Vec::new();
        let mut elsewhere = json!({ "documentChanges": [] });
        for (file, edits) in workspace_edits(edit) {
            if file == path {
                here.extend(
                    edits
                        .iter()
                        .map(|(range, text)| merge(lsp_range(range), json!({ "text": text }))),
                );
            } else if let Some(list) = elsewhere["documentChanges"].as_array_mut() {
                list.push(json!({
                    "textDocument": { "uri": crate::code::analyzer::uri(&file) },
                    "edits": edits.iter().map(|(range, text)| json!({ "range": range, "newText": text })).collect::<Vec<_>>(),
                }));
            }
        }
        for change in edit["documentChanges"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            if change.get("kind").is_some()
                && let Some(list) = elsewhere["documentChanges"].as_array_mut()
            {
                list.push(change);
            }
        }
        if elsewhere["documentChanges"]
            .as_array()
            .is_some_and(|list| !list.is_empty())
        {
            let title = action["title"].as_str().unwrap_or("Code action").to_owned();
            self.code_step(code, &title, |_| {
                apply_workspace_edit(&elsewhere).map_err(|error| error.to_string())
            })?;
            code.revision += 1;
            self.push(json!({ "kind": "scriptsChanged" }));
        }
        Ok(json!({ "edits": here, "title": action["title"] }))
    }

    pub(super) fn code_problem_groups(&self) -> Option<Vec<Value>> {
        let mut held = self.code();
        let code = &mut *held;
        if !code.is_rust() {
            return None;
        }
        let mut by_file: std::collections::BTreeMap<String, (u64, Vec<Value>)> =
            std::collections::BTreeMap::new();
        let role = code
            .analysis_role
            .unwrap_or(asterune_build::native::Role::Offline);
        if let Some(analyzer) = &code.analyzer {
            let all = analyzer.all_diagnostics();
            let files = code.files.as_mut().expect("rust");
            for (path, list) in all {
                let Some(id) = files.locate(&path) else {
                    continue;
                };
                let entry = by_file
                    .entry(files.relative(&path))
                    .or_insert_with(|| (id, Vec::new()));
                entry.1.extend(
                    list.iter()
                        .map(|diagnostic| labelled(lsp_diagnostic(diagnostic), role)),
                );
            }
        } else {
            let mut diagnostics = self.playtest.borrow().native_diagnostics();
            if let Ok(exported) = crate::export::build::native_diagnostics().lock() {
                for diagnostic in exported.iter() {
                    if !diagnostics.contains(diagnostic) {
                        diagnostics.push(diagnostic.clone());
                    }
                }
            }
            let files = code.files.as_mut().expect("rust");
            for diagnostic in &diagnostics {
                let Some((file, ..)) = &diagnostic.location else {
                    continue;
                };
                if !matches!(
                    diagnostic.level,
                    asterune_build::native::Level::Error | asterune_build::native::Level::Warning
                ) {
                    continue;
                }
                let (id, path) = match files.locate(file) {
                    Some(id) => (id, files.relative(files.path(id).unwrap_or(file))),
                    None => (0, file.display().to_string()),
                };
                by_file
                    .entry(path)
                    .or_insert_with(|| (id, Vec::new()))
                    .1
                    .push(rustc_diagnostic(diagnostic));
            }
        }
        let shown_role = if code.analyzer.is_some() {
            role
        } else {
            asterune_build::native::Role::Offline
        };
        let files = code.files.as_mut().expect("rust");
        for (checked, diagnostic) in &code.role_diagnostics {
            if *checked == shown_role
                || !matches!(
                    diagnostic.level,
                    asterune_build::native::Level::Error | asterune_build::native::Level::Warning
                )
            {
                continue;
            }
            let Some((file, ..)) = &diagnostic.location else {
                continue;
            };
            let Some(id) = files.locate(file) else {
                continue;
            };
            let entry = by_file
                .entry(files.relative(files.path(id).unwrap_or(file)))
                .or_insert_with(|| (id, Vec::new()));
            let problem = labelled(rustc_diagnostic(diagnostic), *checked);
            if !entry.1.iter().any(|known| {
                known["line"] == problem["line"] && known["message"] == problem["message"]
            }) {
                entry.1.push(problem);
            }
        }
        let groups = by_file
            .into_iter()
            .filter_map(|(path, (id, problems))| {
                let problems: Vec<Value> = problems
                    .into_iter()
                    .filter(|problem| {
                        matches!(problem["severity"].as_str(), Some("error" | "warning"))
                    })
                    .map(|mut problem| {
                        let line = problem["line"].as_u64().unwrap_or(1) as usize;
                        problem["text"] = problem["message"].clone();
                        if id != 0
                            && let Some(text) = code.text(id)
                        {
                            problem["lineText"] =
                                json!(text.lines().nth(line.saturating_sub(1)).unwrap_or_default());
                        }
                        problem
                    })
                    .collect();
                if problems.is_empty() {
                    return None;
                }
                let errors = problems
                    .iter()
                    .filter(|problem| problem["severity"] == "error")
                    .count();
                let warnings = problems.len() - errors;
                let name = display_name(Path::new(&path));
                Some(json!({
                    "id": id,
                    "script": name,
                    "class": code_class(Path::new(&path)),
                    "path": path,
                    "mode": "rust",
                    "errors": errors,
                    "warnings": warnings,
                    "infos": 0,
                    "hints": 0,
                    "problems": problems,
                }))
            })
            .collect();
        Some(groups)
    }
}

fn merge(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
    }
    base
}

fn lsp_range(range: &Value) -> Value {
    let at = |side: &str, key: &str| range[side][key].as_u64().unwrap_or(0) + 1;
    json!({
        "line": at("start", "line"),
        "column": at("start", "character"),
        "endLine": at("end", "line"),
        "endColumn": at("end", "character"),
    })
}

fn lsp_diagnostic(diagnostic: &Value) -> Value {
    let severity = match diagnostic["severity"].as_u64() {
        Some(1) => "error",
        Some(2) => "warning",
        Some(3) => "info",
        _ => "hint",
    };
    let tags = diagnostic["tags"].as_array().cloned().unwrap_or_default();
    let tag = if tags.iter().any(|tag| tag.as_u64() == Some(1)) {
        Some("unnecessary")
    } else if tags.iter().any(|tag| tag.as_u64() == Some(2)) {
        Some("deprecated")
    } else {
        None
    };
    let code = match &diagnostic["code"] {
        Value::String(code) => code.clone(),
        Value::Number(code) => code.to_string(),
        _ => diagnostic["source"].as_str().unwrap_or("rust").to_owned(),
    };
    merge(
        lsp_range(&diagnostic["range"]),
        json!({
            "severity": severity,
            "code": code,
            "message": diagnostic["message"],
            "tag": tag,
        }),
    )
}

fn labelled(mut problem: Value, role: asterune_build::native::Role) -> Value {
    if role != asterune_build::native::Role::Offline {
        let code = problem["code"].as_str().unwrap_or("rust").to_owned();
        problem["code"] = json!(format!("{code} · {}", role.id()));
    }
    problem["role"] = json!(role.id());
    problem
}

fn rustc_diagnostic(diagnostic: &asterune_build::native::Diagnostic) -> Value {
    use asterune_build::native::Level;
    let (line, column) = diagnostic
        .location
        .as_ref()
        .map_or((1, 1), |(_, line, column)| (*line, *column));
    let (end_line, end_column) = diagnostic.end.unwrap_or((line, column + 1));
    json!({
        "line": line,
        "column": column,
        "endLine": end_line,
        "endColumn": end_column,
        "severity": match diagnostic.level {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Note | Level::Help => "info",
            Level::Other => "hint",
        },
        "code": diagnostic.code.clone().unwrap_or_else(|| "rustc".to_owned()),
        "message": diagnostic.message,
        "tag": Value::Null,
    })
}

pub(super) fn display_name(path: &Path) -> String {
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !crate::code::files::is_module(path) {
        return file;
    }
    match file.strip_suffix(".rs") {
        Some("mod") => path
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or(file),
        Some(stem) => stem.to_owned(),
        None => file,
    }
}

pub(super) fn code_class(path: &Path) -> &'static str {
    if !crate::code::files::is_module(path) {
        "File"
    } else if is_entry(path) {
        "Script"
    } else {
        "ModuleScript"
    }
}

fn is_entry(path: &Path) -> bool {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let in_src = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "src");
    in_src && matches!(stem, "lib" | "main" | "server" | "client" | "shared")
}

fn completion_kind(kind: Option<u64>) -> &'static str {
    match kind {
        Some(2) => "method",
        Some(3 | 4) => "function",
        Some(5) => "field",
        Some(6) => "local",
        Some(7 | 22) => "class",
        Some(8 | 25) => "type",
        Some(9 | 17 | 19) => "module",
        Some(10) => "property",
        Some(13) => "enum",
        Some(14) => "keyword",
        Some(15) => "snippet",
        Some(20) => "enumItem",
        Some(23) => "event",
        _ => "value",
    }
}

pub(crate) fn snippet(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut caret: Option<usize> = None;
    let mut first: Option<usize> = None;
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '\\' && index + 1 < chars.len() {
            out.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if c == '$' && index + 1 < chars.len() {
            if chars[index + 1].is_ascii_digit() {
                let mut end = index + 1;
                while end < chars.len() && chars[end].is_ascii_digit() {
                    end += 1;
                }
                let number: String = chars[index + 1..end].iter().collect();
                if number == "0" {
                    caret = Some(out.len());
                } else if first.is_none() {
                    first = Some(out.len());
                }
                index = end;
                continue;
            }
            if chars[index + 1] == '{' {
                let mut end = index + 2;
                while end < chars.len() && chars[end].is_ascii_digit() {
                    end += 1;
                }
                let number: String = chars[index + 2..end].iter().collect();
                if end < chars.len() && chars[end] == ':' {
                    let mut depth = 1;
                    let mut stop = end + 1;
                    while stop < chars.len() {
                        match chars[stop] {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        stop += 1;
                    }
                    if number == "0" {
                        caret = Some(out.len());
                    } else if first.is_none() {
                        first = Some(out.len());
                    }
                    let inner: String = chars[end + 1..stop.min(chars.len())].iter().collect();
                    out.push_str(&snippet(&inner).replace("$0", ""));
                    index = stop + 1;
                    continue;
                }
                if end < chars.len() && chars[end] == '}' {
                    if number == "0" {
                        caret = Some(out.len());
                    } else if first.is_none() {
                        first = Some(out.len());
                    }
                    index = end + 1;
                    continue;
                }
            }
        }
        out.push(c);
        index += 1;
    }
    match caret.or(first) {
        Some(at) => {
            out.insert_str(at, "$0");
            out
        }
        None => out,
    }
}

fn documentation(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Object(markup) => markup
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    }
    .filter(|text| !text.trim().is_empty())
}

fn completions(answer: &Value, line: u64, column: u64) -> Value {
    let items = match answer {
        Value::Array(items) => items.clone(),
        Value::Object(list) => list
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => return Value::Null,
    };
    let mut range = json!({ "line": line, "column": column, "endLine": line, "endColumn": column });
    let rows: Vec<Value> = items
        .iter()
        .take(200)
        .enumerate()
        .map(|(index, item)| {
            let edit = &item["textEdit"];
            let edit_range = if edit.get("range").is_some() {
                &edit["range"]
            } else {
                &edit["replace"]
            };
            if index == 0 && edit_range.is_object() {
                range = lsp_range(edit_range);
            }
            let raw = edit["newText"]
                .as_str()
                .or_else(|| item["insertText"].as_str())
                .or_else(|| item["label"].as_str())
                .unwrap_or_default();
            let insert = if item["insertTextFormat"].as_u64() == Some(2) {
                snippet(raw)
            } else {
                raw.to_owned()
            };
            let detail = item["detail"]
                .as_str()
                .or_else(|| item["labelDetails"]["description"].as_str())
                .map(|detail| detail.trim().to_owned())
                .filter(|detail| !detail.is_empty());
            let origin = item["labelDetails"]["detail"]
                .as_str()
                .map(str::trim)
                .filter(|origin| !origin.is_empty());
            let edits: Vec<Value> = item["additionalTextEdits"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|edit| merge(lsp_range(&edit["range"]), json!({ "text": edit["newText"] })))
                .collect();
            let mut row = json!({
                "label": item["label"],
                "kind": completion_kind(item["kind"].as_u64()),
                "insert": insert,
                "sort": item["sortText"].as_str().unwrap_or(&format!("{index:05}")),
                "deprecated": item["deprecated"].as_bool().unwrap_or(false)
                    || item["tags"].as_array().is_some_and(|tags| tags.iter().any(|tag| tag.as_u64() == Some(1))),
            });
            if let Some(detail) = detail {
                row["detail"] = json!(detail);
            }
            if let Some(origin) = origin {
                row["origin"] = json!(origin);
            }
            if let Some(docs) = documentation(&item["documentation"]) {
                row["documentation"] = json!(docs);
            }
            if let Some(filter) = item["filterText"].as_str() {
                row["filter"] = json!(filter);
            }
            if !edits.is_empty() {
                row["edits"] = json!(edits);
            }
            row
        })
        .collect();
    if rows.is_empty() {
        return Value::Null;
    }
    merge(
        range,
        json!({ "items": rows, "context": "name", "language": "rust" }),
    )
}

fn hover(answer: &Value) -> Value {
    if answer.is_null() {
        return Value::Null;
    }
    let contents = &answer["contents"];
    let text = match contents {
        Value::String(text) => text.clone(),
        Value::Object(markup)
            if markup.contains_key("value") && !markup.contains_key("language") =>
        {
            markup["value"].as_str().unwrap_or_default().to_owned()
        }
        Value::Object(marked) => format!(
            "```{}\n{}\n```",
            marked["language"].as_str().unwrap_or("rust"),
            marked["value"].as_str().unwrap_or_default()
        ),
        Value::Array(parts) => parts
            .iter()
            .map(|part| match part {
                Value::String(text) => text.clone(),
                other => format!(
                    "```rust\n{}\n```",
                    other["value"].as_str().unwrap_or_default()
                ),
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => return Value::Null,
    };
    let (code, docs) = split_hover(&text);
    if code.is_empty() && docs.is_empty() {
        return Value::Null;
    }
    let mut out = json!({
        "kind": "rust",
        "code": code,
        "language": "rust",
    });
    if !docs.is_empty() {
        out["documentation"] = json!(docs);
    }
    if answer["range"].is_object() {
        out = merge(out, lsp_range(&answer["range"]));
    }
    out
}

fn split_hover(text: &str) -> (String, String) {
    let mut code = Vec::new();
    let mut docs = Vec::new();
    let mut in_code = false;
    let mut block = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            if in_code {
                code.push(block.join("\n"));
                block.clear();
            }
            in_code = !in_code;
            continue;
        }
        if in_code {
            block.push(line);
        } else if line.trim() != "---" {
            docs.push(line);
        }
    }
    let code = match code.len() {
        0 => String::new(),
        1 => code.remove(0),
        _ => code.last().cloned().unwrap_or_default(),
    };
    (code.trim().to_owned(), docs.join("\n").trim().to_owned())
}

fn signature(answer: &Value, line: u64, column: u64) -> Value {
    let signatures = answer["signatures"].as_array().cloned().unwrap_or_default();
    if signatures.is_empty() {
        return Value::Null;
    }
    let rows: Vec<Value> = signatures
        .iter()
        .map(|signature| {
            let label = signature["label"].as_str().unwrap_or_default();
            let parameters: Vec<Value> = signature["parameters"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|parameter| match &parameter["label"] {
                    Value::Array(span) => Some(json!([span.first()?, span.get(1)?])),
                    Value::String(text) => {
                        let start = label.find(text.as_str())?;
                        Some(json!([start, start + text.len()]))
                    }
                    _ => None,
                })
                .collect();
            let mut row = json!({ "label": label, "parameters": parameters });
            if let Some(docs) = documentation(&signature["documentation"]) {
                row["documentation"] = json!(docs);
            }
            row
        })
        .collect();
    json!({
        "signatures": rows,
        "activeSignature": answer["activeSignature"].as_u64().unwrap_or(0),
        "activeParameter": answer["activeParameter"].as_u64()
            .or_else(|| signatures.first().and_then(|first| first["activeParameter"].as_u64()))
            .unwrap_or(0),
        "anchorLine": line,
        "anchorColumn": column,
        "language": "rust",
    })
}

fn locations(answer: &Value) -> Vec<(PathBuf, Value)> {
    let list = match answer {
        Value::Array(list) => list.clone(),
        Value::Object(_) => vec![answer.clone()],
        _ => Vec::new(),
    };
    list.iter()
        .filter_map(|item| {
            let (uri, range) = if item.get("targetUri").is_some() {
                (&item["targetUri"], &item["targetSelectionRange"])
            } else {
                (&item["uri"], &item["range"])
            };
            Some((
                crate::code::analyzer::path_of(uri.as_str()?)?,
                lsp_range(range),
            ))
        })
        .collect()
}

fn workspace_edits(edit: &Value) -> Vec<(PathBuf, Vec<(Value, String)>)> {
    let mut out: Vec<(PathBuf, Vec<(Value, String)>)> = Vec::new();
    let mut add = |uri: &str, edits: &Value| {
        let Some(path) = crate::code::analyzer::path_of(uri) else {
            return;
        };
        let list: Vec<(Value, String)> = edits
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|edit| {
                (
                    edit["range"].clone(),
                    edit["newText"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        out.push((path, list));
    };
    if let Some(changes) = edit["changes"].as_object() {
        for (uri, edits) in changes {
            add(uri, edits);
        }
    }
    for change in edit["documentChanges"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        if let Some(uri) = change["textDocument"]["uri"].as_str() {
            add(uri, &change["edits"]);
        }
    }
    out
}

fn edited_files(edit: &Value) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = workspace_edits(edit)
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    for change in edit["documentChanges"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        if change["kind"] == "rename" {
            for key in ["oldUri", "newUri"] {
                if let Some(path) = change[key]
                    .as_str()
                    .and_then(crate::code::analyzer::path_of)
                {
                    files.push(path);
                }
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

fn apply_workspace_edit(edit: &Value) -> std::io::Result<()> {
    let text_edit = |path: &Path, edits: &Value| -> std::io::Result<()> {
        let list: Vec<(Value, String)> = edits
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|edit| {
                (
                    edit["range"].clone(),
                    edit["newText"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        let source = asterune_platform::fs::read_to_string(path)?;
        let applied = apply_edits(&source, &list);
        if applied != source {
            crate::atomic_file::write(path, applied.as_bytes()).map_err(std::io::Error::other)?;
        }
        Ok(())
    };
    if let Some(changes) = edit["changes"].as_object() {
        for (uri, edits) in changes {
            if let Some(path) = crate::code::analyzer::path_of(uri) {
                text_edit(&path, edits)?;
            }
        }
    }
    for change in edit["documentChanges"]
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let path = |key: &str| {
            change[key]
                .as_str()
                .and_then(crate::code::analyzer::path_of)
        };
        match change["kind"].as_str() {
            Some("rename") => {
                if let (Some(from), Some(to)) = (path("oldUri"), path("newUri")) {
                    if let Some(parent) = to.parent() {
                        asterune_platform::fs::create_dir_all(parent)?;
                    }
                    asterune_platform::fs::rename(from, to)?;
                }
            }
            Some("create") => {
                if let Some(file) = path("uri") {
                    if let Some(parent) = file.parent() {
                        asterune_platform::fs::create_dir_all(parent)?;
                    }
                    asterune_platform::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(file)?;
                }
            }
            Some("delete") => {
                if let Some(file) = path("uri") {
                    let _ = asterune_platform::fs::remove_file(file);
                }
            }
            _ => {
                if let Some(file) = change["textDocument"]["uri"]
                    .as_str()
                    .and_then(crate::code::analyzer::path_of)
                {
                    text_edit(&file, &change["edits"])?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn apply_edits(source: &str, edits: &[(Value, String)]) -> String {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let offset = |position: &Value| -> usize {
        let line = position["line"].as_u64().unwrap_or(0) as usize;
        let column = position["character"].as_u64().unwrap_or(0) as usize;
        let start = starts.get(line).copied().unwrap_or(source.len());
        (start + column).min(source.len())
    };
    let mut spans: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|(range, text)| {
            (
                offset(&range["start"]),
                offset(&range["end"]),
                text.as_str(),
            )
        })
        .collect();
    spans.sort_by_key(|span| std::cmp::Reverse(span.0));
    let mut out = source.to_owned();
    for (start, end, text) in spans {
        if start <= end && out.is_char_boundary(start) && out.is_char_boundary(end) {
            out.replace_range(start..end, text);
        }
    }
    out
}

fn symbol_kind(kind: Option<u64>) -> &'static str {
    match kind {
        Some(6) => "method",
        Some(12) => "function",
        Some(13) => "variable",
        Some(14) => "constant",
        Some(2..=4) => "module",
        Some(5 | 23) => "class",
        Some(8 | 22) => "field",
        _ => "type",
    }
}

fn symbol(symbol: &Value) -> Value {
    let range = &symbol["range"];
    merge(
        lsp_range(&symbol["selectionRange"]),
        json!({
            "name": symbol["name"],
            "kind": symbol_kind(symbol["kind"].as_u64()),
            "detail": symbol["detail"],
            "startLine": range["start"]["line"].as_u64().unwrap_or(0) + 1,
            "endLine": range["end"]["line"].as_u64().unwrap_or(0) + 1,
            "children": symbol["children"].as_array().cloned().unwrap_or_default().iter().map(self::symbol).collect::<Vec<_>>(),
        }),
    )
}

fn brace_folds(text: &str) -> Vec<Value> {
    let mut open: Vec<usize> = Vec::new();
    let mut folds = Vec::new();
    let mut in_string = false;
    for (line, row) in text.lines().enumerate() {
        let code = row.split("//").next().unwrap_or_default();
        for c in code.chars() {
            match c {
                '"' => in_string = !in_string,
                '{' if !in_string => open.push(line),
                '}' if !in_string => {
                    if let Some(start) = open.pop()
                        && line > start
                    {
                        folds.push(
                            json!({ "start": start + 1, "endLine": line + 1, "kind": "region" }),
                        );
                    }
                }
                _ => {}
            }
        }
    }
    folds.sort_by_key(|fold| fold["start"].as_u64());
    folds
}

fn semantic_highlights(
    code: &mut crate::code::CodeState,
    id: u64,
    path: &Path,
    text: &str,
    payload: &Value,
) -> Value {
    use std::hash::{Hash, Hasher};
    let Some(analyzer) = &code.analyzer else {
        return json!({ "lines": {} });
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let hash = hasher.finish();
    let entry = code
        .semantic
        .entry(id)
        .or_insert_with(|| crate::code::Semantic {
            text: hash.wrapping_add(1),
            revision: 0,
            tokens: None,
            pending: None,
        });
    let revision = analyzer.revision();
    if entry.text != hash || (entry.revision != revision && entry.pending.is_none()) {
        if entry.text != hash {
            entry.tokens = None;
        }
        entry.text = hash;
        entry.revision = revision;
        entry.pending = analyzer.semantic_tokens(path);
    }
    if let Some(pending) = &entry.pending {
        match pending.try_recv() {
            Ok(Ok(answer)) => {
                entry.tokens = Some(analyzer.tokens(&answer));
                entry.pending = None;
            }
            Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                entry.pending = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                return json!({ "kind": "pending" });
            }
        }
    }
    let Some(tokens) = &entry.tokens else {
        return json!({ "lines": {} });
    };
    let from = payload.uint("from").unwrap_or(1).max(1);
    let to = payload.uint("to").unwrap_or(u64::MAX);
    let mut lines = serde_json::Map::new();
    for token in tokens {
        let line = u64::from(token.line) + 1;
        if line < from || line > to {
            continue;
        }
        let row = lines
            .entry(line.to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(row) = row {
            row.push(json!({
                "column": token.column + 1,
                "length": token.length,
                "kind": token.kind,
                "modifiers": token.modifiers,
            }));
        }
    }
    json!({ "lines": lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_become_text_with_caret() {
        assert_eq!(snippet("foo($0)"), "foo($0)");
        assert_eq!(snippet("foo(${1:a}, ${2:b})$0"), "foo(a, b)$0");
        assert_eq!(snippet("foo(${1:a})"), "foo($0a)");
        assert_eq!(snippet("vec![$0]"), "vec![$0]");
        assert_eq!(snippet("plain"), "plain");
        assert_eq!(snippet(r"a\$b"), "a$b");
    }

    #[test]
    fn edits_apply_from_end() {
        let source = "let a = 1;\nlet b = a;\n";
        let edits = vec![
            (
                json!({ "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 5 } }),
                "speed".to_owned(),
            ),
            (
                json!({ "start": { "line": 1, "character": 8 }, "end": { "line": 1, "character": 9 } }),
                "speed".to_owned(),
            ),
        ];
        assert_eq!(
            apply_edits(source, &edits),
            "let speed = 1;\nlet b = speed;\n"
        );
    }

    #[test]
    fn hover_is_signature_and_docs() {
        let (code, docs) = split_hover(
            "```rust\ngame::server\n```\n\n```rust\npub fn install(app: &mut App) -> Result\n```\n\n---\n\nWhat the server runs.",
        );
        assert_eq!(code, "pub fn install(app: &mut App) -> Result");
        assert_eq!(docs, "What the server runs.");
    }

    #[test]
    fn rust_completion_keeps_signature_and_origin() {
        let answer = json!([
            {
                "label": "into()", "kind": 2, "filterText": "into",
                "detail": "fn(self) -> T",
                "labelDetails": { "detail": "(as Into)", "description": "fn(self) -> T" },
                "documentation": { "kind": "markdown", "value": "Converts this type." },
                "textEdit": { "range": { "start": { "line": 22, "character": 9 }, "end": { "line": 22, "character": 9 } }, "newText": "into()$0" },
            },
            {
                "label": "width", "kind": 5,
                "labelDetails": { "description": "u32" },
                "textEdit": { "range": { "start": { "line": 22, "character": 9 }, "end": { "line": 22, "character": 9 } }, "newText": "width" },
            },
        ]);
        let rows = completions(&answer, 23, 10);
        let into = &rows["items"][0];
        assert_eq!(into["kind"], "method");
        assert_eq!(into["detail"], "fn(self) -> T");
        assert_eq!(into["origin"], "(as Into)");
        assert_eq!(into["documentation"], "Converts this type.");
        let width = &rows["items"][1];
        assert_eq!(width["detail"], "u32");
        assert!(width.get("origin").is_none());
    }

    #[test]
    fn braces_fold() {
        let folds = brace_folds("fn a() {\n    if x {\n        y();\n    }\n}\n");
        assert_eq!(folds.len(), 2);
        assert_eq!(folds[0]["start"], 1);
        assert_eq!(folds[0]["endLine"], 5);
    }
}
