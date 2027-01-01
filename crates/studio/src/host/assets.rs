use asterune_platform::time::Instant;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use asterune_game_core::Payload;
use asterune_game_core::assets::{self, AssetKind, AssetPath, MaterialTuning};
use asterune_game_core::enums::MATERIALS;
use asterune_game_core::instance::InstanceId;
use serde_json::{Value, json};

use super::StudioHost;
use crate::i18n::tr;
use crate::library::{self, Conflict, MaterialRequest, Prepared};
use crate::tasks::{Commit, TaskContext};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Purpose {
    Files,
    Material,
}

impl Purpose {
    fn from(payload: &Value) -> Self {
        match payload.text("purpose") {
            Some("material") => Self::Material,
            _ => Self::Files,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Material => "material",
        }
    }
}

const MAX_FILES: usize = 500;

const AUDITION_SOUND: u64 = u64::MAX - 0x5A;
const MAX_USERS: usize = 200;

pub(super) struct Audition {
    engine: asterune_audio::AudioEngine,
    playing: Option<(String, Instant, Option<f64>)>,
}
const MAX_HELD_BYTES: usize = 1024 * 1024 * 1024;

pub(super) struct Item {
    source: PathBuf,
    result: Result<Prepared, String>,
}

pub(super) struct AssetImport {
    pub(super) purpose: Purpose,
    pub(super) started: Instant,
    pub(super) total: usize,
    pub(super) receiver: Receiver<(usize, Item)>,
    pub(super) items: Vec<Option<Item>>,
    pub(super) task: crate::tasks::Spawned<()>,
}

fn batch(payload: &Value) -> String {
    payload.text("batch").unwrap_or("").to_owned()
}

fn extensions(kinds: &[AssetKind]) -> Vec<String> {
    kinds
        .iter()
        .flat_map(|kind| kind.extensions().iter().map(|e| (*e).to_owned()))
        .collect()
}

pub(super) fn asset_filters() -> Vec<(String, Vec<String>)> {
    let images: Vec<String> = library::IMPORT_IMAGE_EXTENSIONS
        .iter()
        .map(|extension| (*extension).to_owned())
        .collect();
    vec![
        (tr!("assets.labels.images"), images),
        (tr!("common.labels.audio"), extensions(&[AssetKind::Audio])),
        (tr!("assets.labels.fonts"), extensions(&[AssetKind::Font])),
        (tr!("assets.labels.videos"), extensions(&[AssetKind::Video])),
        (
            tr!("assets.labels.volume_textures"),
            extensions(&[AssetKind::VolumeTexture]),
        ),
        (
            tr!("assets.import.lighting_files"),
            extensions(&[AssetKind::LightProfile, AssetKind::ColorGrade]),
        ),
    ]
}

fn read(
    tasks: &super::import::Tasks,
    purpose: Purpose,
    paths: Vec<PathBuf>,
    owner: crate::tasks::Owner,
) -> AssetImport {
    let (sender, receiver) = mpsc::channel();
    let total = paths.len();
    let title = match paths.as_slice() {
        [one] => tr!(
            "tasks.titles.reading_name",
            name = one
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        _ => tr!("tasks.titles.reading_files", count = total),
    };
    let spec = crate::tasks::Spec::new("assets.read", title)
        .icon("import")
        .owner(owner);
    let task = tasks
        .borrow_mut()
        .spawn(spec, move |ctx: &crate::tasks::TaskContext| {
            let mut held = 0usize;
            for (index, source) in paths.into_iter().enumerate() {
                ctx.steps(index, total);
                ctx.checkpoint()?;
                if let Some(name) = source.file_name() {
                    ctx.stage(name.to_string_lossy().into_owned());
                }
                let result = if held >= MAX_HELD_BYTES {
                    Err(tr!(
                        "assets.messages.import_batch_exceeds_limits_import_remaining_files"
                    ))
                } else {
                    match purpose {
                        Purpose::Files => library::prepare(&source),
                        Purpose::Material => library::prepare_map(&source),
                    }
                    .map_err(|error| format!("{error:#}"))
                };
                let result = match (purpose, result) {
                    (Purpose::Material, Ok(prepared)) if prepared.kind != AssetKind::Image => {
                        Err(tr!("assets.errors.material_map_must_image"))
                    }
                    (_, result) => result,
                };
                let result = match result {
                    Ok(prepared) if held.saturating_add(prepared.bytes.len()) > MAX_HELD_BYTES => {
                        Err(
                            "Import limit reached. Import the remaining files separately"
                                .to_owned(),
                        )
                    }
                    Ok(prepared) => {
                        held += prepared.bytes.len();
                        Ok(prepared)
                    }
                    Err(error) => Err(error),
                };
                if sender.send((index, Item { source, result })).is_err() {
                    return Ok(());
                }
            }
            Ok(())
        });
    AssetImport {
        purpose,
        started: Instant::now(),
        total,
        receiver,
        items: (0..total).map(|_| None).collect(),
        task,
    }
}

fn describe(index: usize, item: &Item, purpose: Purpose) -> Value {
    let file = item
        .source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match &item.result {
        Ok(prepared) => json!({
            "index": index,
            "file": file,
            "ok": true,
            "kind": prepared.kind,
            "format": prepared.format,
            "extension": prepared.extension,
            "name": prepared.suggested_name,
            "bytes": if prepared.copy_from.is_some() {
                prepared.source_bytes
            } else {
                prepared.bytes.len() as u64
            },
            "sourceBytes": prepared.source_bytes,
            "width": prepared.size.map(|size| size.0),
            "height": prepared.size.map(|size| size.1),
            "originalWidth": prepared.original_size.map(|size| size.0),
            "originalHeight": prepared.original_size.map(|size| size.1),
            "seconds": prepared.seconds,
            "channels": prepared.channels,
            "sampleRate": prepared.sample_rate,
            "notes": prepared.notes,
            "role": (purpose == Purpose::Material)
                .then(|| library::guess_map_role(&item.source))
                .flatten(),
        }),
        Err(error) => json!({
            "index": index,
            "file": file,
            "ok": false,
            "error": error,
        }),
    }
}

fn conflict(payload: &Value) -> Conflict {
    match payload.text("conflict") {
        Some("replace") => Conflict::Replace,
        _ => Conflict::KeepBoth,
    }
}

fn folder_segments(root: &Path, payload: &Value, kind: AssetKind) -> Result<Vec<String>, String> {
    if let Some(at) = payload.text("at") {
        return assets::parse_folder(at).map_err(|error| error.to_string());
    }
    let folder = payload.text("folder").unwrap_or("");
    let segments = library::home_folder(root, kind, folder);
    assets::parse_folder(&segments.join("/")).map_err(|error| error.to_string())
}

fn kind_at(path: &str) -> Option<AssetKind> {
    AssetPath::parse(path).ok().map(|path| path.kind())
}

fn tuning_from(payload: &Value, base: MaterialTuning) -> MaterialTuning {
    let number =
        |name: &str, fallback: f32| payload.number(name).map_or(fallback, |value| value as f32);
    MaterialTuning {
        tiling: number("tiling", base.tiling),
        normal_strength: number("normalStrength", base.normal_strength),
        roughness: number("roughness", base.roughness),
        metallic: number("metallic", base.metallic),
        color_influence: number("colorInfluence", base.color_influence),
        brightness: number("brightness", base.brightness),
    }
    .clamped()
}

impl StudioHost {
    pub(super) fn assets_root(&self) -> PathBuf {
        library::root(&self.project.borrow())
    }

    pub(super) fn follow_asset_root(&self) {
        let root = self.assets_root();
        if self.assets.root.borrow().as_deref() == Some(root.as_path()) {
            return;
        }
        assets::set_project_root(Some(root.clone()));
        #[cfg(test)]
        assets::set_thread_project_root(Some(root.clone()));
        *self.assets.root.borrow_mut() = Some(root);
        self.assets_changed(None);
    }

    fn bump_materials(&self) {
        self.assets
            .material_generation
            .set(self.assets.material_generation.get() + 1);
        self.scene.dirty.set(true);
    }

    pub(super) fn bump_asset_library(&self) {
        self.assets_changed(None);
    }

    pub(super) fn assets_changed(&self, kind: Option<AssetKind>) {
        if kind.is_none() || kind == Some(AssetKind::Material) {
            self.bump_materials();
        }
        self.push(json!({ "kind": "assets" }));
    }

    fn asset_state(&self, batch: &str) -> Value {
        let mut imports = self.assets.imports.borrow_mut();
        let Some(import) = imports.get_mut(batch) else {
            return json!({ "stage": "idle" });
        };
        let AssetImport {
            purpose,
            started,
            total,
            receiver,
            items,
            task,
        } = import;
        while let Ok((index, item)) = receiver.try_recv() {
            if let Some(entry) = items.get_mut(index) {
                *entry = Some(item);
            }
        }
        if items.iter().any(Option::is_none) && !self.tasks.borrow().is_live(task.id()) {
            let why = self
                .tasks
                .borrow()
                .record(task.id())
                .and_then(|record| record.error)
                .unwrap_or_else(|| tr!("tasks.states.cancelled"));
            for entry in items.iter_mut().filter(|entry| entry.is_none()) {
                *entry = Some(Item {
                    source: PathBuf::new(),
                    result: Err(why.clone()),
                });
            }
        }
        let done = items.iter().filter(|item| item.is_some()).count();
        let described: Vec<Value> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| item.as_ref().map(|item| describe(index, item, *purpose)))
            .collect();
        let mut state = json!({
            "stage": if done == *total { "ready" } else { "reading" },
            "purpose": purpose.name(),
            "done": done,
            "total": total,
            "seconds": started.elapsed().as_secs_f32(),
            "items": described,
        });
        if *purpose == Purpose::Material && done == *total {
            let sources: Vec<PathBuf> = items
                .iter()
                .flatten()
                .filter(|item| item.result.is_ok())
                .map(|item| item.source.clone())
                .collect();
            let guessed = library::guess_material_maps(&sources);
            let roles: serde_json::Map<String, Value> = guessed
                .into_iter()
                .filter_map(|(role, path)| {
                    let index = items
                        .iter()
                        .position(|item| item.as_ref().is_some_and(|item| item.source == path))?;
                    Some((role.to_owned(), json!(index)))
                })
                .collect();
            state["maps"] = Value::Object(roles);
            let name = material_name(&sources);
            state["base"] = json!(guess_base(&name));
            state["name"] = json!(name);
        }
        state
    }

    fn tell_about_the_index(&self, listing: &library::Listing) {
        let mut said = Vec::new();
        if let Some(problem) = &listing.index_problem {
            said.push(tr!(
                "assets.errors.unable_read_asset_index_asset_ids_unavailable",
                problem = problem.reason.as_str()
            ));
        }
        for (path, reason) in &listing.entry_problems {
            said.push(tr!(
                "assets.errors.unable_read_index_entry_path_reason_entry",
                path = path.as_str(),
                reason = reason.as_str()
            ));
        }
        for (path, reason) in &listing.conflicts {
            said.push(format!("{path} {reason}."));
        }
        for reason in &listing.partial {
            said.push(tr!(
                "assets.messages.incomplete_library_scan_reason_some_assets_may",
                reason = reason.as_str()
            ));
        }
        let said = (!said.is_empty()).then(|| said.join("\n"));
        if *self.assets.index_told.borrow() == said {
            return;
        }
        *self.assets.index_told.borrow_mut() = said.clone();
        if let Some(text) = said {
            self.push(json!({
                "kind": "output",
                "text": text,
                "severity": "warning",
            }));
        }
    }

    fn picked_name(&self, batch: &str, index: usize) -> Value {
        let imports = self.assets.imports.borrow();
        let Some(AssetImport { items, .. }) = imports.get(batch) else {
            return Value::Null;
        };
        items
            .get(index)
            .and_then(Option::as_ref)
            .and_then(|item| item.source.file_name())
            .map(|name| json!(name.to_string_lossy().into_owned()))
            .unwrap_or(Value::Null)
    }

    fn import_is_ready(&self, batch: &str) -> bool {
        self.assets
            .imports
            .borrow()
            .get(batch)
            .is_some_and(|import| import.items.iter().all(Option::is_some))
    }

    fn take_prepared(&self, batch: &str, index: usize) -> Result<(PathBuf, Prepared), String> {
        let imports = self.assets.imports.borrow();
        let Some(AssetImport { items, .. }) = imports.get(batch) else {
            return Err(tr!("assets.labels.no_files_selected_import_label"));
        };
        match items.get(index).and_then(Option::as_ref) {
            Some(Item {
                source,
                result: Ok(prepared),
            }) => Ok((source.clone(), prepared.clone())),
            Some(Item {
                result: Err(error), ..
            }) => Err(error.clone()),
            None => Err(tr!("assets.labels.file_not_loaded")),
        }
    }

    pub(super) fn assets_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "assets.list" => {
                let listing = library::list(&self.assets_root());
                self.tell_about_the_index(&listing);
                serde_json::to_value(listing).map_err(|error| error.to_string())
            }
            "assets.open" => {
                let purpose = Purpose::from(payload);
                let paths: Vec<PathBuf> = payload
                    .array("paths")
                    .map(|paths| {
                        paths
                            .iter()
                            .filter_map(Value::as_str)
                            .map(PathBuf::from)
                            .collect()
                    })
                    .unwrap_or_default();
                if paths.is_empty() {
                    return Err("assets.open expects paths".to_owned());
                }
                if paths.len() > MAX_FILES {
                    return Err(tr!(
                        "assets.actions.import_limit_count_files_per_batch",
                        count = MAX_FILES
                    ));
                }
                let batch = batch(payload);
                self.assets.imports.borrow_mut().insert(
                    batch.clone(),
                    read(&self.tasks, purpose, paths, self.task_owner()),
                );
                Ok(self.asset_state(&batch))
            }
            "assets.state" => Ok(self.asset_state(&batch(payload))),
            "assets.close" => {
                let mut imports = self.assets.imports.borrow_mut();
                match payload.text("batch") {
                    Some(batch) => {
                        imports.remove(batch);
                    }
                    None => imports.clear(),
                }
                Ok(Value::Null)
            }
            "assets.commit" => self
                .commit_files(payload)
                .map_err(|error| self.refuse(&error)),
            "assets.commitMaterial" => self
                .commit_material(payload)
                .map_err(|error| self.refuse(&error)),
            "assets.createFolder" => {
                let folder = payload
                    .text("folder")
                    .ok_or_else(|| "assets.createFolder expects a folder".to_owned())?;
                let made = library::create_folder(&self.assets_root(), folder)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.push(json!({ "kind": "assets" }));
                Ok(json!({ "folder": made }))
            }
            "assets.styleFolder" => {
                let folder = payload
                    .text("folder")
                    .ok_or_else(|| "assets.styleFolder expects a folder".to_owned())?;
                library::set_folder_style(
                    &self.assets_root(),
                    folder,
                    payload.text("icon"),
                    payload.text("color"),
                )
                .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.push(json!({ "kind": "assets" }));
                Ok(Value::Null)
            }
            "assets.seedFolders" => {
                let made = library::seed_default_folders(&self.assets_root())
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                if !made.is_empty() {
                    self.push(json!({ "kind": "assets" }));
                }
                Ok(json!({ "folders": made }))
            }
            "assets.builtins" => Ok(super::references::builtins()),
            "assets.references" => {
                let path = payload
                    .text("path")
                    .ok_or_else(|| "assets.references expects a path".to_owned())?;
                let project = self.project.borrow();
                let uses = self
                    .references
                    .index_of(project.document())
                    .tally(project.document().arena(), &[path.to_owned()])
                    .remove(0);
                Ok(json!({
                    "count": uses.properties,
                    "scripts": uses.scripts,
                    "otherScenes": project.game().is_some_and(|game| game.scenes.len() > 1),
                }))
            }
            "assets.move" => {
                let from = payload.text("from").unwrap_or("");
                let to = payload.text("to").unwrap_or("");
                let root = self.assets_root();
                library::relocate(&root, from, to)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                let changed = {
                    let mut project = self.project.borrow_mut();
                    library::rewrite_references(project.document_mut(), from, to)
                        .map_err(|error| format!("{error:#}"))
                };
                let changed = match changed {
                    Ok(changed) => changed,
                    Err(error) => {
                        let error = match library::relocate(&root, to, from) {
                            Ok(()) => error,
                            Err(undo) => {
                                tr!(
                                    "assets.errors.problem_failed_restore_path_undo",
                                    problem = error.as_str(),
                                    path = from,
                                    undo = format!("{undo:#}")
                                )
                            }
                        };
                        return Err(self.refuse(&error));
                    }
                };
                if changed > 0 {
                    self.announce_document();
                }
                self.assets_changed(kind_at(from));
                Ok(json!({ "references": changed, "to": to }))
            }
            "assets.delete" => {
                let path = payload
                    .text("path")
                    .ok_or_else(|| "assets.delete expects a path".to_owned())?;
                library::delete(&self.assets_root(), path)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.assets_changed(kind_at(path));
                Ok(Value::Null)
            }
            "assets.tune" => {
                let path = payload
                    .text("path")
                    .and_then(|path| AssetPath::parse(path).ok())
                    .ok_or_else(|| "assets.tune expects a material path".to_owned())?;
                let root = self.assets_root();
                let directory = assets::resolve(&root, &path).map_err(|error| error.to_string())?;
                let current =
                    assets::MaterialAsset::read(&directory).map_err(|error| error.to_string())?;
                let tuning = tuning_from(&payload["tuning"], current.tuning);
                let base = payload.text("base");
                library::tune_material(&root, &path, base, tuning)
                    .map_err(|error| self.refuse(&format!("{error:#}")))?;
                self.assets_changed(Some(AssetKind::Material));
                Ok(Value::Null)
            }
            "assets.usage" => {
                let paths: Vec<String> = payload
                    .array("paths")
                    .map(|paths| {
                        paths
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let project = self.project.borrow();
                let tally = self
                    .references
                    .index_of(project.document())
                    .tally(project.document().arena(), &paths);
                let counts: serde_json::Map<String, Value> = paths
                    .into_iter()
                    .zip(tally)
                    .map(|(path, uses)| {
                        (
                            path,
                            json!({ "properties": uses.properties, "scripts": uses.scripts }),
                        )
                    })
                    .collect();
                Ok(Value::Object(counts))
            }
            "assets.users" => {
                let path = payload
                    .text("path")
                    .ok_or_else(|| "assets.users expects a path".to_owned())?;
                let project = self.project.borrow();
                let arena = project.document().arena();
                let (properties, scripts) = self
                    .references
                    .index_of(project.document())
                    .users(arena, path);
                let describe = |id: InstanceId| {
                    arena
                        .get(id)
                        .map(|node| (node.name.clone(), node.class.name().to_owned()))
                };
                let total = properties.len() + scripts.len();
                let mut users: Vec<Value> = properties
                    .into_iter()
                    .filter_map(|(id, property)| {
                        let (name, class) = describe(id)?;
                        Some(
                            json!({ "id": id, "name": name, "class": class, "property": property }),
                        )
                    })
                    .chain(scripts.into_iter().filter_map(|id| {
                        let (name, class) = describe(id)?;
                        Some(json!({ "id": id, "name": name, "class": class, "script": true }))
                    }))
                    .collect();
                users.truncate(MAX_USERS);
                Ok(json!({ "path": path, "users": users, "total": total }))
            }
            "assets.reveal" => {
                let root = self.assets_root();
                let path = payload.text("path").unwrap_or("");
                let target = if path.is_empty() {
                    root.clone()
                } else if let Ok(asset) = AssetPath::parse(path) {
                    let file = assets::resolve(&root, &asset).map_err(|error| error.to_string())?;
                    if asset.kind() == AssetKind::Material {
                        file
                    } else {
                        file.parent().map(Path::to_path_buf).unwrap_or(root.clone())
                    }
                } else {
                    assets::parse_folder(path)
                        .map_err(|error| self.refuse(&error.to_string()))?
                        .iter()
                        .fold(root.clone(), |folder, segment| folder.join(segment))
                };
                if !target.starts_with(&root) {
                    return Err(self.refuse(&tr!("assets.messages.path_outside_asset_library")));
                }
                asterune_platform::fs::create_dir_all(&target).ok();
                super::export::reveal(&target).map_err(|error| {
                    self.refuse(&tr!(
                        "assets.errors.failed_open_path_problem",
                        path = target.display().to_string(),
                        problem = error.to_string()
                    ))
                })?;
                Ok(Value::Null)
            }
            "assets.audition" => self.audition(payload),
            "assets.waveform" => {
                let path = payload
                    .text("path")
                    .and_then(|path| AssetPath::parse(path).ok())
                    .filter(|path| path.kind() == AssetKind::Audio)
                    .ok_or_else(|| "assets.waveform expects a sound".to_owned())?;
                let buckets = payload.uint("buckets").unwrap_or(48) as usize;
                let file = assets::resolve(&self.assets_root(), &path)
                    .map_err(|error| error.to_string())?;
                let peaks = asterune_audio::peaks_of_file(&file, buckets)?;
                Ok(json!({ "peaks": peaks }))
            }
            other => Err(tr!(
                "assets.errors.unknown_asset_library_action_other",
                other = other
            )),
        }
    }

    fn audition_state(&self) -> Value {
        let slot = self.assets.audition.borrow();
        match slot.as_ref().and_then(|audition| audition.playing.as_ref()) {
            Some((path, started, seconds)) => json!({
                "path": path,
                "playing": seconds.is_none_or(|seconds| started.elapsed().as_secs_f64() < seconds),
                "elapsed": started.elapsed().as_secs_f64(),
                "seconds": seconds,
            }),
            None => json!({ "playing": false }),
        }
    }

    fn audition(&self, payload: &Value) -> Result<Value, String> {
        let path = payload.text("path");
        if let Some(audition) = self.assets.audition.borrow_mut().as_mut() {
            audition.engine.stop_sound(AUDITION_SOUND);
            audition.playing = None;
        }
        let Some(path) = path else {
            return Ok(self.audition_state());
        };
        let asset = AssetPath::parse(path).map_err(|error| error.to_string())?;
        if asset.kind() != AssetKind::Audio {
            return Err(tr!("assets.errors.path_not_sound", path = path));
        }
        let file =
            assets::resolve(&self.assets_root(), &asset).map_err(|error| error.to_string())?;
        let seconds = asterune_audio::probe_file(&file)
            .map_err(|error| self.refuse(&error))?
            .duration_seconds;
        let mut slot = self.assets.audition.borrow_mut();
        if slot.is_none() {
            let engine = asterune_audio::AudioEngine::new();
            if !engine.available() {
                drop(slot);
                return Err(self.refuse(&tr!("assets.labels.no_audio_output_available")));
            }
            *slot = Some(Audition {
                engine,
                playing: None,
            });
        }
        let audition = slot.as_mut().expect("the audition was just opened");
        audition.engine.play_sound(asterune_audio::SoundPlayback {
            id: AUDITION_SOUND,
            source: asterune_audio::SoundSource::Path(file),
            volume: 1.0,
            pitch: 1.0,
            looped: false,
            time_position: 0.0,
            emitter_position: None,
            emitter_velocity: [0.0; 3],
            min_distance: 10.0,
            max_distance: 10_000.0,
            rolloff_mode: 0,
            group_volume: 1.0,
            effects: Vec::new(),
            group: None,
            start_at: None,
        });
        audition.playing = Some((path.to_owned(), Instant::now(), seconds));
        drop(slot);
        Ok(self.audition_state())
    }

    fn commit_files(&self, payload: &Value) -> Result<Value, String> {
        let batch = batch(payload);
        let total = match self.assets.imports.borrow().get(&batch) {
            Some(AssetImport {
                purpose: Purpose::Files,
                items,
                ..
            }) => items.len(),
            _ => return Err(tr!("assets.labels.no_files_selected_import")),
        };
        if !self.import_is_ready(&batch) {
            return Err(tr!("assets.messages.file_loading_progress_wait_completion"));
        }
        let root = self.assets_root();
        let conflict = conflict(payload);
        let names = payload["names"].clone();
        let skip: Vec<usize> = payload
            .array("skip")
            .map(|skip| {
                skip.iter()
                    .filter_map(Value::as_u64)
                    .map(|index| index as usize)
                    .collect()
            })
            .unwrap_or_default();
        let mut failed = Vec::new();
        let mut writes = Vec::new();
        for index in (0..total).filter(|index| !skip.contains(index)) {
            let (source, prepared) = match self.take_prepared(&batch, index) {
                Ok(prepared) => prepared,
                Err(error) => {
                    failed.push(json!({ "file": self.picked_name(&batch, index), "error": error }));
                    continue;
                }
            };
            let folder = match folder_segments(&self.assets_root(), payload, prepared.kind) {
                Ok(folder) => folder,
                Err(refusal) => {
                    failed.push(json!({
                        "file": source.file_name().map(|name| name.to_string_lossy().into_owned()),
                        "error": refusal,
                    }));
                    continue;
                }
            };
            let name = names
                .get(index.to_string())
                .and_then(Value::as_str)
                .map(str::to_owned);
            writes.push(PendingWrite {
                source,
                prepared,
                folder,
                name,
            });
        }
        self.assets.imports.borrow_mut().remove(&batch);
        if !payload.flag("background") {
            let written = write_assets(&root, writes, conflict, &TaskContext::detached());
            return Ok(self.assets_written(written, failed));
        }
        let title = match writes.as_slice() {
            [one] => tr!(
                "tasks.titles.adding_name",
                name = one
                    .source
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            _ => tr!("tasks.titles.adding_assets", count = writes.len()),
        };
        let spec = self
            .task("assets.write", title)
            .icon("folder")
            .claim("assets")
            .writes()
            .blocking();
        let id = self.tasks.borrow_mut().run(
            spec,
            move |_: &StudioHost| {
                Ok(move |ctx: &TaskContext| Ok(write_assets(&root, writes, conflict, ctx)))
            },
            move |host: &StudioHost, written: Written| {
                let count = written.imported.len();
                let answer = host.assets_written(written, failed);
                if let Some(first) = answer["imported"]
                    .get(0)
                    .and_then(|first| first.text("path"))
                {
                    host.push(json!({ "kind": "assetsLanded", "path": first }));
                }
                if let Some(failed) = answer["failed"]
                    .as_array()
                    .filter(|failed| !failed.is_empty())
                {
                    return Err(crate::tasks::TaskError::Failed {
                        message: tr!(
                            "assets.messages.count_failed",
                            count = count,
                            failed = failed.len()
                        ),
                        detail: Some(serde_json::to_string_pretty(failed).unwrap_or_default()),
                    });
                }
                Ok(Commit::said(tr!(
                    "assets.counts.imported_assets",
                    count = count
                )))
            },
        );
        Ok(json!({ "pending": true, "task": id, "imported": [], "failed": [] }))
    }

    fn assets_written(&self, written: Written, mut failed: Vec<Value>) -> Value {
        failed.extend(written.failed);
        let imported = written.imported;
        let count = imported.len();
        self.push(json!({
            "kind": "output",
            "text": if failed.is_empty() {
                tr!("assets.counts.imported_assets", count = count)
            } else {
                tr!(
                    "assets.messages.count_failed",
                    count = count,
                    failed = failed.len()
                )
            },
            "severity": if failed.is_empty() { "info" } else { "warning" },
        }));
        self.assets_changed(None);
        json!({ "imported": imported, "failed": failed })
    }

    fn commit_material(&self, payload: &Value) -> Result<Value, String> {
        let batch = batch(payload);
        let prepared: Vec<Option<Prepared>> = match self.assets.imports.borrow().get(&batch) {
            Some(AssetImport {
                purpose: Purpose::Material,
                items,
                ..
            }) => items
                .iter()
                .map(|item| {
                    item.as_ref()
                        .and_then(|item| item.result.as_ref().ok())
                        .cloned()
                })
                .collect(),
            _ => return Err(tr!("assets.messages.no_material_maps_selected_import")),
        };
        if !self.import_is_ready(&batch) {
            return Err(tr!("assets.messages.material_maps_loading_wait_completion"));
        }
        let mut maps = std::collections::BTreeMap::new();
        if let Some(roles) = payload.object("maps") {
            for (role, index) in roles {
                let Some(index) = index.as_u64() else {
                    continue;
                };
                let map = prepared
                    .get(index as usize)
                    .cloned()
                    .flatten()
                    .ok_or_else(|| {
                        tr!(
                            "assets.errors.unable_read_role_map",
                            role = role.to_string()
                        )
                    })?;
                maps.insert(role.clone(), map);
            }
        }
        let request = MaterialRequest {
            name: payload.text("name").unwrap_or("Material").to_owned(),
            folder: folder_segments(&self.assets_root(), payload, AssetKind::Material)?,
            base: payload.text("base").unwrap_or("Plastic").to_owned(),
            maps,
            tuning: tuning_from(&payload["tuning"], MaterialTuning::default()),
        };
        let root = self.assets_root();
        let imported = library::import_material(&root, &request, conflict(payload))
            .map_err(|error| format!("{error:#}"))?;
        self.assets.imports.borrow_mut().remove(&batch);
        self.push(json!({
            "kind": "output",
            "text": tr!("assets.messages.imported_material_id", id = imported.path.content_id().to_string()),
            "severity": "info",
        }));
        self.assets_changed(Some(AssetKind::Material));
        Ok(json!({
            "path": imported.path.relative(),
            "contentId": imported.path.content_id(),
            "notes": imported.notes,
        }))
    }
}

fn material_name(sources: &[PathBuf]) -> String {
    let stems: Vec<String> = sources
        .iter()
        .filter_map(|source| {
            source
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect();
    let Some(first) = stems.first() else {
        return "Material".to_owned();
    };
    let mut common: String = first.clone();
    for stem in &stems[1..] {
        let shared = common
            .chars()
            .zip(stem.chars())
            .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
            .count();
        common = common.chars().take(shared).collect();
    }
    if stems.len() == 1 {
        common = library::guess_map_role(Path::new(first))
            .map(|_| {
                first
                    .rsplit_once(['_', '-', ' '])
                    .map_or(first.clone(), |(head, _)| head.to_owned())
            })
            .unwrap_or_else(|| first.clone());
    }
    let words: Vec<&str> = common
        .split(['_', '-', ' ', '.'])
        .filter(|word| !word.is_empty())
        .filter(|word| {
            let lower = word.to_ascii_lowercase();
            !(matches!(lower.as_str(), "png" | "jpg" | "jpeg")
                || (lower.ends_with('k')
                    && lower[..lower.len() - 1].chars().all(|c| c.is_ascii_digit())
                    && lower.len() > 1))
        })
        .collect();
    let name = assets::sanitize_name(&words.join(" "));
    if name == "asset" {
        "Material".to_owned()
    } else {
        name
    }
}

fn guess_base(name: &str) -> &'static str {
    let squashed: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    let mut candidates: Vec<&'static str> = MATERIALS
        .iter()
        .map(|(material, _)| *material)
        .filter(|material| *material != "Air")
        .collect();
    candidates.sort_by_key(|material| std::cmp::Reverse(material.len()));
    candidates
        .into_iter()
        .find(|material| material.len() >= 3 && squashed.contains(&material.to_lowercase()))
        .unwrap_or("Plastic")
}

#[derive(Default)]
pub(in crate::host) struct AssetsState {
    pub(super) imports: std::cell::RefCell<std::collections::HashMap<String, AssetImport>>,
    pub(super) root: std::cell::RefCell<Option<std::path::PathBuf>>,
    pub(super) index_told: std::cell::RefCell<Option<String>>,
    pub(super) audition: std::cell::RefCell<Option<Audition>>,
    pub(super) material_generation: std::cell::Cell<u64>,
}

struct PendingWrite {
    source: PathBuf,
    prepared: library::Prepared,
    folder: Vec<String>,
    name: Option<String>,
}

struct Written {
    imported: Vec<Value>,
    failed: Vec<Value>,
}

fn write_assets(
    root: &std::path::Path,
    writes: Vec<PendingWrite>,
    conflict: Conflict,
    ctx: &TaskContext,
) -> Written {
    let mut written = Written {
        imported: Vec::new(),
        failed: Vec::new(),
    };
    let total = writes.len();
    for (index, write) in writes.into_iter().enumerate() {
        if ctx.cancelled() {
            break;
        }
        ctx.steps(index, total);
        if let Some(name) = write.source.file_name() {
            ctx.stage(name.to_string_lossy().into_owned());
        }
        match library::write(
            root,
            &write.prepared,
            &write.folder,
            write.name.as_deref(),
            conflict,
        ) {
            Ok(done) => written.imported.push(json!({
                "path": done.path.relative(),
                "contentId": done.path.content_id(),
                "kind": done.path.kind(),
                "replaced": done.replaced,
                "notes": done.notes,
            })),
            Err(error) => written.failed.push(json!({
                "file": write.source.file_name().map(|name| name.to_string_lossy().into_owned()),
                "error": format!("{error:#}"),
            })),
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guess_base_from_name() {
        assert_eq!(guess_base("Bricks076"), "Brick");
        assert_eq!(guess_base("old wood planks"), "WoodPlanks");
        assert_eq!(guess_base("Mossy Cobblestone"), "Cobblestone");
        assert_eq!(guess_base("Something"), "Plastic");
    }

    #[test]
    fn material_name_from_common_prefix() {
        let sources: Vec<PathBuf> = [
            "Bricks076_1K-PNG_Color.png",
            "Bricks076_1K-PNG_NormalGL.png",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(material_name(&sources), "Bricks076");
        assert_eq!(
            material_name(&[PathBuf::from("mossy_wall_diff.jpg")]),
            "mossy wall"
        );
        assert_eq!(material_name(&[]), "Material");
    }
}
