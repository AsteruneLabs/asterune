use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::StudioHost;
use crate::dialog::{Answer, Dialog};
use crate::export::profiles::PROFILES_FILE;
use crate::export::{
    BuildReport, ExportOutcome, ExportProfile, ExportRequest, ExportSettings, ExportTarget,
    PlayerProfile, Product, Templates, describe, file_name, profiles, report, signing,
};
use crate::i18n::tr;
use crate::project::application;
use crate::tasks::{Commit, Spawned, TaskContext, TaskError};
use crate::workspace::ExportPreferences;
use crate::{dialog, doctor, export, workspace};

pub(super) struct ExportJob {
    starting: std::sync::mpsc::Receiver<export::Progress>,
    task: Spawned<ExportOutcome>,
    directory: PathBuf,
    product: Product,
    player: PlayerProfile,
    build: String,
}

const IN_PAGE: bool = cfg!(target_family = "wasm");

#[cfg(target_family = "wasm")]
pub(crate) fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    crate::web::export::download(path).map_err(std::io::Error::other)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    asterune_spawn::detached(
        std::process::Command::new(program).arg(asterune_fs::path::native(path)),
    )
}

fn play_url(folder: &Path) -> anyhow::Result<String> {
    static SERVED: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());
    let mut served = SERVED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(url) = served.get(folder) {
        return Ok(url.clone());
    }
    let site = export::local_site::LocalSite::open(folder, None)?;
    let url = site.url();
    asterune_platform::thread::Builder::new()
        .name("web-export".into())
        .spawn(move || site.run())?;
    served.insert(folder.to_owned(), url.clone());
    Ok(url)
}

impl StudioHost {
    fn export_preferences(&self) -> ExportPreferences {
        let project = self.project.borrow();
        workspace::project_state(project.project_id(), project.root()).export
    }

    fn remember_export(&self, change: impl FnOnce(&mut ExportPreferences)) {
        let (project_id, root) = {
            let project = self.project.borrow();
            (
                project.project_id().to_owned(),
                project.root().to_path_buf(),
            )
        };
        let mut state = workspace::project_state(&project_id, &root);
        change(&mut state.export);
        workspace::set_project_state(&project_id, &root, &state);
    }

    fn export_directory(&self) -> PathBuf {
        #[cfg(target_family = "wasm")]
        return crate::web::export::FOLDER.into();
        #[cfg(not(target_family = "wasm"))]
        self.chosen_export_directory()
    }

    #[cfg(not(target_family = "wasm"))]
    fn chosen_export_directory(&self) -> PathBuf {
        if let Some(chosen) = self.export.directory.borrow().clone() {
            return chosen;
        }
        self.export_preferences()
            .directory
            .filter(|directory| !directory.as_os_str().is_empty())
            .unwrap_or_else(|| self.project.borrow().root().join("export"))
    }

    fn export_settings(&self) -> (ExportSettings, Option<String>) {
        let root = self.project.borrow().root().to_path_buf();
        match profiles::read(&root) {
            Ok(settings) => (settings, None),
            Err(error) => (
                ExportSettings {
                    profiles: profiles::builtin(),
                    ..ExportSettings::default()
                },
                Some(format!("{error:#}")),
            ),
        }
    }

    fn export_build_profile(&self, settings: &ExportSettings) -> ExportProfile {
        let chosen = self.export.build_profile.borrow().clone();
        let remembered = self.export_preferences().build_profile;
        chosen
            .and_then(|id| settings.get(&id).cloned())
            .or_else(|| remembered.and_then(|id| settings.get(&id).cloned()))
            .or_else(|| {
                IN_PAGE
                    .then(|| settings.get(profiles::WEB_RELEASE).cloned())
                    .flatten()
            })
            .or_else(|| settings.default_profile().cloned())
            .unwrap_or_else(ExportProfile::ad_hoc)
    }

    fn export_options(&self) -> profiles::Overrides {
        if let Some(options) = self.export.options.borrow().clone() {
            return options;
        }
        self.export_preferences().options
    }

    fn set_export_options(&self, options: profiles::Overrides) {
        *self.export.options.borrow_mut() = Some(options.clone());
        self.remember_export(|export| export.options = options);
    }

    fn export_effective_profile(&self, settings: &ExportSettings) -> ExportProfile {
        let mut profile = self
            .export_options()
            .apply(self.export_build_profile(settings));
        if IN_PAGE {
            profile.package.clear();
        }
        profile
    }

    fn change_export_options(&self, changes: &Value) -> Result<(), String> {
        let mut options = self.export_options();
        options
            .merge(changes)
            .map_err(|error| self.refuse(&error))?;
        self.set_export_options(options);
        Ok(())
    }

    fn export_history(&self) -> Vec<Value> {
        let folder = self.export_directory().join(report::BUILD_INFO);
        let Ok(entries) = asterune_platform::fs::read_dir(&folder) else {
            return Vec::new();
        };
        let mut builds: Vec<(String, Value)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(".build.json"))
            })
            .filter_map(|path| {
                let report = BuildReport::read(&path).ok()?;
                let product = report::product_of_report(&path)?;
                let bytes: u64 = report.outputs.iter().map(|file| file.bytes).sum();
                let label = ExportTarget::from_key(&report.target)
                    .map(|target| target.label().to_owned())
                    .unwrap_or_else(|| report.target.clone());
                Some((
                    report.built_at.clone(),
                    json!({
                        "report": path.to_string_lossy(),
                        "product": product.to_string_lossy(),
                        "exists": asterune_platform::fs::exists(&product),
                        "target": report.target,
                        "label": label,
                        "buildId": report.build_id,
                        "builtAt": report.built_at,
                        "configuration": report.profile.configuration.key(),
                        "profile": report.profile.label,
                        "version": report.application.version,
                        "bytes": bytes,
                        "sealed": report.content.volume.as_ref().is_some_and(|volume| volume.sealed),
                        "warnings": report.warnings.len(),
                    }),
                ))
            })
            .collect();
        builds.sort_by(|left, right| right.0.cmp(&left.0));
        builds
            .into_iter()
            .take(40)
            .map(|(_, build)| build)
            .collect()
    }

    fn export_signing(
        &self,
        settings: &ExportSettings,
        profile: &ExportProfile,
    ) -> (Option<profiles::SigningEntry>, bool) {
        let Some(named) = profile.signing.as_deref() else {
            return (None, false);
        };
        match settings.signing.get(named) {
            Some(entry) => (Some(entry.clone()), false),
            None => (None, true),
        }
    }

    fn export_targets(
        &self,
        profile: &ExportProfile,
        templates: &Templates,
        ticked: &[ExportTarget],
    ) -> Vec<ExportTarget> {
        if !ticked.is_empty() {
            return ticked.to_vec();
        }
        if !profile.targets.is_empty() {
            return profile.targets.clone();
        }
        templates.available()
    }

    fn export_request(
        &self,
        targets: Vec<ExportTarget>,
        name: Option<String>,
    ) -> (ExportRequest, Option<String>) {
        let (settings, problem) = self.export_settings();
        let profile = self.export_effective_profile(&settings);
        let (signing, signing_missing) = self.export_signing(&settings, &profile);
        (
            ExportRequest {
                directory: self.export_directory(),
                targets,
                name,
                application: Default::default(),
                profile,
                signing,
                signing_missing,
            },
            problem,
        )
    }

    pub(super) fn export_state(&self) -> Value {
        #[cfg(target_family = "wasm")]
        let missing = crate::web::export::player_missing().or_else(|| {
            crate::web::materials::export_waits()
                .then(|| tr!("export.messages.materials_downloading"))
        });
        #[cfg(not(target_family = "wasm"))]
        let missing: Option<String> = None;
        let remembered = self.export_preferences();
        let (settings, problem) = self.export_settings();
        let build = self.export_effective_profile(&settings);
        let project = self.project.borrow();
        let runtime = application::read(project.root())
            .ok()
            .map(|manifest| manifest.runtime);
        let templates =
            Templates::locate_product(build.player, build.product).fitted(runtime.as_ref());
        let name = project
            .game()
            .map(|game| game.name.clone())
            .unwrap_or_else(|| project.manifest().name.clone());
        let targets: Vec<Value> = ExportTarget::ALL
            .into_iter()
            .filter(|target| target.runs(build.product))
            .filter(|target| !IN_PAGE || *target == ExportTarget::Web)
            .map(|target| {
                let template = templates.template(target);
                json!({
                    "key": target.key(),
                    "label": target.label(),
                    "available": templates.get(target).is_some(),
                    "template": template.map(|template| template.player.to_string_lossy().into_owned()),
                    "engine": template.map(|template| template.descriptor.engine_version.clone()),
                    "profile": template.map(|template| template.profile().key()),
                    "problem": template.and_then(|template| template.problem.clone()).or_else(|| missing.clone()),
                    "preset": template.map(|template| template.descriptor.preset.clone()),
                    "unused": template.and_then(crate::export::Template::unused_note),
                    "host": ExportTarget::host() == Some(target),
                    "inProfile": build.targets.contains(&target),
                })
            })
            .collect();
        let chosen: Vec<&str> = if build.targets.is_empty() {
            remembered
                .targets
                .iter()
                .filter_map(|key| ExportTarget::from_key(key))
                .filter(|target| templates.get(*target).is_some())
                .map(ExportTarget::key)
                .collect()
        } else {
            build
                .targets
                .iter()
                .filter(|target| templates.get(**target).is_some())
                .map(|target| target.key())
                .collect()
        };
        let signing = build
            .signing
            .as_deref()
            .map(|named| {
                json!({
                    "name": named,
                    "defined": settings.signing.contains_key(named),
                    "steps": settings
                        .signing
                        .get(named)
                        .map(|entry| entry.steps.len())
                        .unwrap_or(0),
                })
            })
            .unwrap_or(Value::Null);
        let base = self.export_build_profile(&settings);
        let root = project.root().to_path_buf();
        let key = match export::keys::source(&root) {
            export::keys::KeySource::Environment => "environment",
            export::keys::KeySource::Project => "project",
            export::keys::KeySource::New => "new",
        };
        let fingerprint = asterune_platform::fs::read_to_string(export::keys::key_file(&root))
            .ok()
            .and_then(|text| asterune_volume::Key::from_hex(&text).ok())
            .map(|key| key.fingerprint());
        json!({
            "name": name,
            "fileName": file_name(&name),
            "directory": self.export_directory().to_string_lossy(),
            "targets": targets,
            "chosen": chosen,
            "openFolder": IN_PAGE || remembered.open_folder,
            "downloads": IN_PAGE,
            "profile": build.player.key(),
            "options": {
                "configuration": build.configuration.key(),
                "layout": build.layout.key(),
                "encrypt": build.encrypt,
                "embed": build.embed,
                "network": build.network.key(),
                "textures": if build.textures == export::TextureCompression::Auto { "auto" } else { "off" },
                "materials": build.materials.key(),
                "audio": if build.audio == export::AudioCompression::Auto { "auto" } else { "off" },
                "cooking": build.cooking.key(),
                "package": build.package.iter().map(|format| format.key()).collect::<Vec<_>>(),
                "sealed": build.sealed(),
                "locked": build.locks_player(),
                "compiles": build.configuration.compiles_scripts(),
                "keepsNames": build.configuration.keeps_names(),
            },
            "changed": serde_json::to_value(self.export_options()).unwrap_or(Value::Null),
            "base": {
                "configuration": base.configuration.key(),
            },
            "key": { "source": key, "fingerprint": fingerprint },
            "history": self.export_history(),
            "game": project.game().is_some(),
            "scene": project.scene_key(),
            "pending": project.is_pending(),
            "vr": application::read(project.root())
                .map(|application| application.settings.vr)
                .unwrap_or_default()
                .key(),
            "templatesEnv": build.product.templates_var().name(),
            "templatesDirectory": build.product.templates_directory(),
            "build": {
                "id": build.id,
                "label": build.label,
                "product": build.product.key(),
                "productLabel": build.product.label(),
                "cooking": build.cooking.key(),
                "package": build.package.iter().map(|format| format.key()).collect::<Vec<_>>(),
                "icon": build.icon,
                "builtin": build.builtin,
                "signing": signing,
            },
            "builds": settings
                .profiles
                .iter()
                .map(|profile| json!({
                    "id": profile.id,
                    "label": profile.label,
                    "product": profile.product.key(),
                    "player": profile.player.key(),
                    "configuration": profile.configuration.key(),
                    "builtin": profile.builtin,
                    "targets": profile.targets.iter().map(|target| target.key()).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>(),
            "profilesFile": profiles::PROFILES_FILE,
            "profilesPath": root.join(profiles::PROFILES_FILE).to_string_lossy(),
            "version": application::read(&root)
                .ok()
                .and_then(|application| application.settings.version)
                .unwrap_or_else(|| "1.0.0".to_owned()),
            "profilesWritten": settings.written,
            "profilesProblem": problem,
            "profileWarnings": settings.warnings,
        })
    }

    pub(super) fn export_preflight(&self, payload: &Value) -> Result<Value, String> {
        let ticked = target_keys(payload);
        let name = payload
            .text("name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let (settings, problem) = self.export_settings();
        let profile = self.export_effective_profile(&settings);
        let templates = Templates::locate_product(profile.player, profile.product);
        let targets = self.export_targets(&profile, &templates, &ticked);
        let (request, _) = self.export_request(targets, name);
        if !payload.flag("background") {
            let source = export::ExportSource::take(&self.project.borrow(), &self.parked.borrow());
            return Ok(preflight_answer(source, &templates, &request, problem));
        }
        let spec = self
            .task("export.preflight", tr!("tasks.titles.checking_export"))
            .icon("export")
            .supersede("export.preflight");
        let id = std::rc::Rc::new(std::cell::Cell::new(0));
        let completed = std::rc::Rc::clone(&id);
        let task = self.tasks.borrow_mut().run(
            spec,
            move |host: &StudioHost| {
                let source =
                    export::ExportSource::take(&host.project.borrow(), &host.parked.borrow());
                Ok(move |_: &TaskContext| {
                    Ok(preflight_answer(source, &templates, &request, problem))
                })
            },
            move |host: &StudioHost, preflight: Value| {
                host.push(json!({ "kind": "exportPreflight", "task": completed.get(), "preflight": preflight }));
                Ok(Commit::done())
            },
        );
        id.set(task);
        Ok(json!({ "pending": true, "task": task }))
    }

    fn export_cli(&self, ticked: &[ExportTarget], name: Option<&str>) -> String {
        let (settings, _) = self.export_settings();
        let build = self.export_build_profile(&settings);
        let project = self.project.borrow();
        let quote = |value: &str| {
            if value
                .chars()
                .any(|character| character.is_whitespace() || character == '"')
            {
                format!("\"{}\"", value.replace('"', "\\\""))
            } else {
                value.to_owned()
            }
        };
        let mut parts = vec![
            "asterune-studio".to_owned(),
            "export".to_owned(),
            quote(&project.root().to_string_lossy()),
            quote(&self.export_directory().to_string_lossy()),
        ];
        if !build.is_ad_hoc() {
            parts.push("--profile".to_owned());
            parts.push(quote(&build.id));
        }
        if !ticked.is_empty() && ticked != build.targets.as_slice() {
            parts.push("--target".to_owned());
            parts.push(
                ticked
                    .iter()
                    .map(|target| target.key())
                    .collect::<Vec<_>>()
                    .join(","),
            );
        }
        let options = self.export_options();
        if let Some(configuration) = options.configuration.filter(|c| *c != build.configuration) {
            parts.push("--configuration".to_owned());
            parts.push(configuration.key().to_owned());
        }
        let effective = options.apply(build.clone());
        if effective.encrypt != build.encrypt {
            parts.push(
                if effective.encrypt {
                    "--encrypt"
                } else {
                    "--no-encrypt"
                }
                .to_owned(),
            );
        }
        if effective.embed != build.embed && effective.embed {
            parts.push("--embed".to_owned());
        }
        if effective.network != build.network {
            parts.push("--network".to_owned());
            parts.push(effective.network.key().to_owned());
        }
        if effective.layout != build.layout {
            parts.push("--layout".to_owned());
            parts.push(effective.layout.key().to_owned());
        }
        if effective.textures != build.textures || effective.audio != build.audio {
            let on = |on: bool| if on { "auto" } else { "off" };
            parts.push("--textures".to_owned());
            parts.push(on(effective.textures == export::TextureCompression::Auto).to_owned());
            parts.push("--audio".to_owned());
            parts.push(on(effective.audio == export::AudioCompression::Auto).to_owned());
        }
        if effective.materials != build.materials {
            parts.push("--materials".to_owned());
            parts.push(effective.materials.key().to_owned());
        }
        if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
            parts.push("--name".to_owned());
            parts.push(quote(name.trim()));
        }
        if let Some(place) = project.scene_key().filter(|_| project.game().is_some()) {
            parts.push("--scene".to_owned());
            parts.push(quote(place));
        }
        parts.join(" ")
    }

    fn export_finished(
        &self,
        outcome: &ExportOutcome,
        directory: &std::path::Path,
        product: Product,
        player: PlayerProfile,
        build: &str,
    ) -> Value {
        for warning in &outcome.warnings {
            self.push(json!({
                "kind": "output",
                "source": "Export",
                "severity": "warning",
                "text": warning.line(),
            }));
        }
        for line in describe(outcome) {
            self.push(json!({ "kind": "output", "source": "Export", "text": line }));
        }
        for (target, report) in &outcome.reports {
            let packaged: Vec<String> = report
                .packages
                .iter()
                .map(|package| {
                    tr!(
                        "export.messages.path_bytes",
                        path = package.path.as_str(),
                        bytes = package.bytes
                    )
                })
                .collect();
            if !packaged.is_empty() {
                self.push(json!({
                    "kind": "output",
                    "source": "Export",
                    "text": tr!("export.messages.packaged_target_files", target = target.label(), files = packaged.join(", ")),
                }));
            }
        }
        if player == PlayerProfile::Debug {
            self.push(json!({
                "kind": "output",
                "source": "Export",
                "severity": "warning",
                "text": "Debug builds are unoptimized, with assertions and development source overrides enabled. Use a release build for distribution.",
            }));
        }
        json!({
            "name": outcome.name,
            "directory": directory.to_string_lossy(),
            "profile": player.key(),
            "build": build,
            "written": outcome
                .written
                .iter()
                .map(|(target, path)| {
                    let report = outcome.report(*target);
                    json!({
                        "target": target.key(),
                        "path": path.to_string_lossy(),
                        "buildId": report.map(|report| report.build_id.clone()),
                        "report": report::report_path(
                            directory,
                            &outcome.name,
                            *target,
                            product,
                        )
                        .to_string_lossy(),
                        "packages": report
                            .map(|report| {
                                report.packages.iter().map(|package| package.path.clone()).collect::<Vec<_>>()
                            })
                            .unwrap_or_default(),
                        "signed": report
                            .map(|report| report.signing.iter().any(|stamp| stamp.status == report::SigningStatus::Signed))
                            .unwrap_or(false),
                        "bytes": report
                            .map(|report| report.outputs.iter().map(|file| file.bytes).sum::<u64>())
                            .unwrap_or(0),
                        "files": report.map(|report| report.outputs.len()).unwrap_or(0),
                        "volume": report.and_then(|report| report.content.volume.clone()),
                        "protection": report.map(|report| report.content.protection.clone()),
                        "cooking": report.and_then(|report| report.content.cooking.clone()),
                        "configuration": report.map(|report| report.profile.configuration.key()),
                    })
                })
                .collect::<Vec<_>>(),
            "skipped": outcome
                .skipped
                .iter()
                .map(|(target, reason)| json!({ "target": target.key(), "reason": reason }))
                .collect::<Vec<_>>(),
            "warnings": outcome.warnings,
        })
    }

    fn start_export_job(
        &self,
        templates: Templates,
        request: ExportRequest,
        player: PlayerProfile,
    ) -> Result<Value, String> {
        if self.export.job.borrow().is_some() {
            return Err(self.refuse(&tr!("export.actions.export_already_progress")));
        }
        let source = export::ExportSource::take(&self.project.borrow(), &self.parked.borrow())
            .map_err(|error| self.refuse(&format!("{error:#}")))?;
        let usable = request.targets.iter().any(|target| {
            templates
                .template(*target)
                .is_some_and(|template| template.is_usable())
        });
        if !usable {
            let reasons: Vec<String> = request
                .targets
                .iter()
                .map(|target| format!("{}: {}", target.label(), templates.refusal(*target)))
                .collect();
            return Err(self.refuse(&tr!(
                "export.actions.export_produced_no_output_reasons",
                reasons = reasons.join("; ")
            )));
        }
        let total = request.targets.len();
        let job_directory = request.directory.clone();
        let product = request.profile.product;
        let build = request.profile.id.clone();
        let (starting, started) = std::sync::mpsc::channel();
        let spec = self
            .task(
                "export",
                tr!("tasks.titles.exporting_name", name = build.as_str()),
            )
            .icon("export")
            .detail(tr!("tasks.details.export_targets", count = total))
            .blocking()
            .writes();
        let task = self
            .tasks
            .borrow_mut()
            .spawn(spec, move |ctx: &TaskContext| {
                let failed = |error: anyhow::Error| match ctx.cancelled() {
                    true => TaskError::Cancelled,
                    false => TaskError::failed(format!("{error:#}")),
                };
                ctx.stage(tr!("tasks.stages.preparing_export"));
                let prepared =
                    export::prepare_from(&source, &templates, &request).map_err(failed)?;
                if let Some(refusal) = prepared.preflight.refusal() {
                    return Err(TaskError::failed(refusal));
                }
                ctx.checkpoint()?;
                let building = ctx.part(0.1, 1.0);
                export::build_with_progress(
                    source.project_id(),
                    &request,
                    prepared,
                    |progress: export::Progress| {
                        match progress.target {
                            Some(target) => {
                                building.steps(progress.index, progress.total);
                                building.stage(target.label());
                            }
                            None => building.stage(match progress.step {
                                export::Step::Cook => tr!("export.states.cooking"),
                                _ => tr!("export.states.packing"),
                            }),
                        }
                        let _ = starting.send(progress);
                    },
                )
                .map_err(failed)
            });
        let id = task.id();
        *self.export.job.borrow_mut() = Some(ExportJob {
            starting: started,
            task,
            directory: job_directory,
            product,
            player,
            build,
        });
        Ok(json!({ "started": true, "total": total, "task": id }))
    }

    pub(super) fn pump_export_job(&self) {
        #[cfg(target_family = "wasm")]
        if crate::web::export::player_came() || crate::web::materials::export_pictures_came() {
            self.push(json!({ "kind": "exportPlayers" }));
        }
        let finished = {
            let mut slot = self.export.job.borrow_mut();
            let Some(job) = slot.as_mut() else {
                return;
            };
            for progress in job.starting.try_iter() {
                self.push(json!({
                    "kind": "exportProgress",
                    "task": job.task.id(),
                    "step": progress.step.key(),
                    "target": progress.target.map(|target| target.key()),
                    "label": progress.target.map(|target| target.label()),
                    "index": progress.index,
                    "total": progress.total,
                }));
            }
            let Some(result) = job.task.take() else {
                return;
            };
            (slot.take().expect("the job polled above"), result)
        };
        match finished {
            (job, Ok(outcome)) => {
                let outcome = self.export_finished(
                    &outcome,
                    &job.directory,
                    job.product,
                    job.player,
                    &job.build,
                );
                self.push(json!({ "kind": "exportDone", "outcome": outcome }));
            }
            (_, Err(error)) => {
                let error = self.refuse(&error);
                self.push(json!({ "kind": "exportFailed", "error": error }));
            }
        }
    }

    pub(super) fn raise_export_chooser(&self) {
        if self.export.chooser.borrow().is_some() {
            return;
        }
        let start = self.export_directory();
        let title = tr!("export.actions.choose_export_folder");
        *self.export.chooser.borrow_mut() = Some(dialog::titled(title, Some(&start)).pick_folder());
    }

    pub(super) fn pump_export_chooser(&self) {
        let answer = match self.export.chooser.borrow_mut().as_mut().map(Dialog::poll) {
            None | Some(Answer::Waiting) => return,
            Some(answer) => answer,
        };
        *self.export.chooser.borrow_mut() = None;
        let Answer::Chosen(folder) = answer else {
            return;
        };
        *self.export.directory.borrow_mut() = Some(folder.clone());
        let remembered = folder.clone();
        self.remember_export(|export| export.directory = Some(remembered));
        self.push(json!({ "kind": "exportFolder", "directory": folder.to_string_lossy() }));
    }

    pub(super) fn export_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "export.state" => {
                #[cfg(target_family = "wasm")]
                if let Ok(used) =
                    export::ExportSource::take(&self.project.borrow(), &self.parked.borrow())
                        .and_then(|source| export::materials_used(&source))
                {
                    crate::web::materials::export_needs(used);
                }
                Ok(self.export_state())
            }
            "export.build" => {
                let Some(id) = payload.text("id") else {
                    return Err(tr!(
                        "export.actions.export_build_requires_export_profile_id"
                    ));
                };
                let (settings, _) = self.export_settings();
                if settings.get(id).is_none() {
                    return Err(self.refuse(&tr!(
                        "export.errors.export_profile_profile_not_found_project",
                        profile = id
                    )));
                }
                *self.export.build_profile.borrow_mut() = Some(id.to_owned());
                let id = id.to_owned();
                self.remember_export(|export| export.build_profile = Some(id));
                self.set_export_options(Default::default());
                Ok(self.export_state())
            }
            "export.options" => {
                self.change_export_options(payload.get("options").unwrap_or(&Value::Null))?;
                Ok(self.export_state())
            }
            "export.resetOptions" => {
                self.set_export_options(Default::default());
                Ok(self.export_state())
            }
            "export.playerProfile" => {
                let Some(key) = payload.text("profile") else {
                    return Err("export.playerProfile needs release or debug".to_owned());
                };
                let player = PlayerProfile::from_key(key).ok_or_else(|| {
                    tr!(
                        "export.errors.unknown_player_profile_key",
                        key = format!("{:?}", key)
                    )
                })?;
                let configuration = match player {
                    PlayerProfile::Debug => export::Configuration::Debug,
                    PlayerProfile::Release => export::Configuration::Shipping,
                };
                self.change_export_options(&json!({ "configuration": configuration }))?;
                Ok(self.export_state())
            }
            "export.preflight" => self.export_preflight(payload),
            "export.cli" => {
                let name = payload.text("name").map(str::to_owned);
                Ok(json!({ "command": self.export_cli(&target_keys(payload), name.as_deref()) }))
            }
            "export.report" => {
                let Some(path) = payload.text("path") else {
                    return Err(tr!(
                        "export.actions.export_report_requires_build_report_path"
                    ));
                };
                match BuildReport::read(std::path::Path::new(path)) {
                    Ok(report) => Ok(serde_json::to_value(report).unwrap_or(Value::Null)),
                    Err(error) => Err(self.refuse(&format!("{error:#}"))),
                }
            }
            "export.doctor" => {
                let (settings, _) = self.export_settings();
                let player = self.export_effective_profile(&settings).player;
                let root = self.project.borrow().root().to_path_buf();
                let report = doctor::run(Some(&root), player);
                Ok(serde_json::to_value(report).unwrap_or(Value::Null))
            }
            "export.writeProfiles" => {
                let root = self.project.borrow().root().to_path_buf();
                if asterune_platform::fs::exists(root.join(PROFILES_FILE)) {
                    return Err(self.refuse(&tr!(
                        "export.messages.path_path_already_exists_edit_existing_file",
                        path = root.join(PROFILES_FILE).display().to_string()
                    )));
                }
                let mut file = profiles::starter();
                file.signing = signing::examples();
                match profiles::write(&root, &file) {
                    Ok(path) => {
                        self.push(json!({
                            "kind": "output",
                            "source": "Export",
                            "text": tr!("export.messages.wrote_path", path = path.display().to_string()),
                        }));
                        Ok(self.export_state())
                    }
                    Err(error) => Err(self.refuse(&format!("{error:#}"))),
                }
            }
            "export.pick" => {
                if let Some(folder) = payload.text("directory") {
                    let folder = PathBuf::from(folder);
                    *self.export.directory.borrow_mut() = Some(folder.clone());
                    self.remember_export(|export| export.directory = Some(folder));
                    return Ok(self.export_state());
                }
                self.raise_export_chooser();
                Ok(Value::Null)
            }
            "export.run" => self.run_export(payload),
            "export.play" => {
                let path = payload.text("path").map(PathBuf::from).unwrap_or_default();
                let url = play_url(&path).map_err(|error| self.refuse(&format!("{error:#}")))?;
                crate::collaborate::open_in_browser(&url);
                Ok(Value::Null)
            }
            "export.reveal" => {
                let path = payload
                    .text("path")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.export_directory());
                match reveal(&path) {
                    Ok(()) => Ok(Value::Null),
                    Err(error) => Err(self.refuse(&tr!(
                        "assets.errors.failed_open_path_problem",
                        path = path.display().to_string(),
                        problem = error.to_string()
                    ))),
                }
            }
            other => Err(tr!(
                "export.errors.unknown_export_action_other",
                other = other
            )),
        }
    }

    fn run_export(&self, payload: &Value) -> Result<Value, String> {
        if self.project.borrow().is_pending() {
            return Err(tr!("common.labels.place_loading_progress"));
        }
        if let Some(folder) = payload.text("directory") {
            let folder = folder.trim();
            if !folder.is_empty() {
                let folder = PathBuf::from(folder);
                *self.export.directory.borrow_mut() = Some(folder.clone());
                self.remember_export(|export| export.directory = Some(folder));
            }
        }
        if let Some(open) = payload.boolean("openFolder") {
            self.remember_export(|export| export.open_folder = open);
        }
        if let Some(id) = payload.text("build") {
            *self.export.build_profile.borrow_mut() = Some(id.to_owned());
        }
        if let Some(profile) = payload.text("profile") {
            let profile = PlayerProfile::from_key(profile).ok_or_else(|| {
                tr!(
                    "export.errors.profile_not_player_profile",
                    profile = format!("{:?}", profile)
                )
            })?;
            let configuration = match profile {
                PlayerProfile::Debug => export::Configuration::Debug,
                PlayerProfile::Release => export::Configuration::Shipping,
            };
            self.change_export_options(&json!({ "configuration": configuration }))?;
        }
        if let Some(options) = payload.get("options").filter(|options| options.is_object()) {
            self.change_export_options(options)?;
        }
        let (settings, problem) = self.export_settings();
        if let Some(problem) = problem {
            return Err(self.refuse(&problem));
        }
        for warning in &settings.warnings {
            self.push(json!({
                "kind": "output",
                "source": "Export",
                "severity": "warning",
                "text": warning,
            }));
        }
        let build = self.export_effective_profile(&settings);
        let templates = Templates::locate_product(build.player, build.product);
        let targets = target_keys(payload);
        if targets.is_empty() {
            return Err(self.refuse(&tr!(
                "export.messages.no_export_targets_selected_select_least_one"
            )));
        }
        let name = payload
            .text("name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let (request, _) = self.export_request(targets, name);
        let ticked: Vec<String> = request
            .targets
            .iter()
            .map(|target| target.key().to_owned())
            .collect();
        let build_id = build.id.clone();
        let player = build.player;
        self.remember_export(|export| {
            export.targets = ticked;
            export.profile = Some(player.key().to_owned());
            export.build_profile = Some(build_id.clone());
        });
        #[cfg(target_family = "wasm")]
        let _ = asterune_platform::fs::remove_dir_all(crate::web::export::FOLDER);
        let background = payload.flag("background");
        if background {
            return self.start_export_job(templates, request, player);
        }
        let outcome = export::export(
            &self.project.borrow(),
            &self.parked.borrow(),
            &templates,
            &request,
        )
        .map_err(|error| self.refuse(&format!("{error:#}")))?;
        Ok(self.export_finished(
            &outcome,
            &request.directory,
            request.profile.product,
            player,
            &request.profile.id,
        ))
    }
}

fn preflight_answer(
    source: anyhow::Result<export::ExportSource>,
    templates: &Templates,
    request: &ExportRequest,
    problem: Option<String>,
) -> Value {
    let root = source
        .as_ref()
        .map(|source| source.root().to_string_lossy().into_owned())
        .unwrap_or_default();
    match source.and_then(|source| export::prepare_from(&source, templates, request)) {
        Ok(prepared) => json!({
            "clear": prepared.preflight.is_clear() && problem.is_none(),
            "findings": prepared.preflight.findings,
            "problem": problem,
        }),
        Err(error) => json!({
            "clear": false,
            "findings": [{
                "severity": "error",
                "code": "export-not-ready",
                "subject": root,
                "message": format!("{error:#}"),
                "repair": "",
            }],
            "problem": problem,
        }),
    }
}

fn target_keys(payload: &Value) -> Vec<ExportTarget> {
    payload
        .array("targets")
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .filter_map(ExportTarget::from_key)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Default)]
pub(in crate::host) struct ExportState {
    pub(super) chooser: std::cell::RefCell<Option<Dialog<std::path::PathBuf>>>,
    pub(super) directory: std::cell::RefCell<Option<std::path::PathBuf>>,
    pub(super) job: std::cell::RefCell<Option<ExportJob>>,
    pub(super) build_profile: std::cell::RefCell<Option<String>>,
    pub(super) options: std::cell::RefCell<Option<profiles::Overrides>>,
}
