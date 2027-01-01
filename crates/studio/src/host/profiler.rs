use asterune_engine::diagnostics::utc_stamp;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use asterune_game_core::HostFailure;
use asterune_game_core::Payload;
use asterune_game_core::profiler::control::INTERVAL_RANGE;
use asterune_luau_contract::{AstraType, Domain, Event, operation, shape_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::StudioHost;
use super::tasks::Begun;
use crate::dialog::{Answer, Dialog};
use crate::i18n::tr;
use crate::profiler::{self, CAPTURE_EXTENSION, Control, Panel, Range, Snapshot};
use crate::tasks::{Commit, TaskContext, TaskId};
use crate::{atomic_file, dialog};

#[derive(Default)]
pub(super) struct ProfilerState {
    pub(super) control: Cell<ProfilerControl>,
    pub(super) chooser: RefCell<Option<PendingChooser>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ProfilerControl {
    pub recording: bool,
    pub astra: bool,
    pub scopes: bool,
    pub interval_us: u32,
}

impl Default for ProfilerControl {
    fn default() -> Self {
        Self {
            recording: false,
            astra: true,
            scopes: true,
            interval_us: 250,
        }
    }
}

impl ProfilerControl {
    fn record(self) -> String {
        json!({
            "profiler": {
                "streaming": self.recording,
                "astra": self.astra,
                "scopes": self.scopes,
                "intervalUs": self.interval_us,
            }
        })
        .to_string()
    }

    fn of(self, store: &profiler::Store) -> Control {
        Control::of(
            store,
            self.recording,
            self.astra,
            self.scopes,
            self.interval_us,
        )
    }
}

pub(super) enum Chooser {
    Open,
    Save {
        source: String,
        range: Option<Range>,
    },
    Trace {
        source: String,
        range: Option<Range>,
    },
}

pub(super) type PendingChooser = (Dialog<PathBuf>, Chooser);

fn file_safe(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "profile".to_owned()
    } else {
        trimmed.to_owned()
    }
}

impl StudioHost {
    fn profiler_folder(&self) -> PathBuf {
        self.project.borrow().root().join("profiles")
    }

    fn profiler_scene(&self) -> String {
        let project = self.project.borrow();
        project
            .scene()
            .map(|place| place.title.clone())
            .unwrap_or_else(|| project.manifest().name.clone())
    }

    fn apply_profiler(&self, next: ProfilerControl) {
        let previous = self.profiler.control.replace(next);
        let mut playtest = self.playtest.borrow_mut();
        playtest.set_profile_settings(next.recording.then(|| next.record()));
        if previous != next {
            playtest.send_profile_settings(&next.record());
            let profiles = playtest.profiles();
            if let Ok(mut store) = profiles.lock() {
                store.revision += 1;
            }
        }
    }

    fn profiler_state(&self) -> Result<Control, HostFailure> {
        let store = self.playtest.borrow().profiles();
        let store = store.lock().map_err(|_| unavailable())?;
        Ok(self.profiler.control.get().of(&store))
    }

    fn profiler_event(&self, event: &ProfilerEvent) {
        let mut event = serde_json::to_value(event).unwrap_or_default();
        event["kind"] = json!("profiler");
        self.push(event);
    }

    fn load_capture(&self, path: &Path, background: bool) -> Result<Begun<String>, String> {
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let spec = self
            .task(
                "profiler.open",
                tr!("tasks.titles.opening_name", name = name),
            )
            .icon("folder");
        let path = path.to_path_buf();
        self.now_or_in_background(
            background,
            spec.blocking(),
            {
                let path = path.clone();
                move |_: &TaskContext| Ok(profiler::read_capture(&path)?)
            },
            move |host: &StudioHost, capture: profiler::Capture| {
                let frames = capture.frame_count();
                let profiles = host.playtest.borrow().profiles();
                let mut store = profiles
                    .lock()
                    .map_err(|_| "the profiler's store is unavailable".to_owned())?;
                let label = capture.install(&mut store, &path.to_string_lossy());
                drop(store);
                let said = tr!(
                    "profiler.messages.opened_capture_path_frames",
                    path = path.display().to_string(),
                    frames = frames
                );
                host.push(json!({
                    "kind": "output",
                    "text": said,
                    "severity": "info",
                    "source": "Studio",
                }));
                host.profiler_event(&ProfilerEvent::Opened {
                    label: label.clone(),
                });
                Ok((label, Commit::said(said)))
            },
        )
    }

    fn profile_excerpt(
        &self,
        source: &str,
        range: Option<Range>,
    ) -> Result<profiler::Source, String> {
        let store = self.playtest.borrow().profiles();
        let store = store
            .lock()
            .map_err(|_| "the profiler's store is unavailable".to_owned())?;
        store
            .source(source)
            .map(|found| found.excerpt(range))
            .ok_or_else(|| tr!("profiler.errors.profile_source_not_found", source = source))
    }

    fn save_capture(
        &self,
        source: &str,
        range: Option<Range>,
        path: &Path,
        background: bool,
    ) -> Result<Begun<usize>, String> {
        if !background {
            self.require_task_resource("profiler.files")?;
        }
        let excerpt = self.profile_excerpt(source, range)?;
        let place = self.profiler_scene();
        let source = source.to_owned();
        let path = path.to_path_buf();
        let spec = self
            .task("profiler.save", tr!("tasks.titles.saving_profile"))
            .icon("save")
            .claim("profiler.files")
            .writes()
            .blocking();
        self.now_or_in_background(
            background,
            spec,
            {
                let path = path.clone();
                move |_: &TaskContext| {
                    Ok(profiler::write_capture(
                        &excerpt,
                        None,
                        Some(&place),
                        &path,
                    )?)
                }
            },
            move |host: &StudioHost, frames: usize| {
                host.push(json!({
                    "kind": "output",
                    "text": tr!(
                        "profiler.messages.frames_plural_one_saved_frame_source_path",
                        frames = frames,
                        source = source,
                        path = path.display().to_string()
                    ),
                    "severity": "info",
                    "source": "Studio",
                }));
                host.profiler_event(&ProfilerEvent::Saved {
                    path: path.to_string_lossy().into_owned(),
                });
                let said = tr!(
                    "profiler.messages.saved_path",
                    path = path.display().to_string()
                );
                Ok((frames, Commit::shown(said, path)))
            },
        )
    }

    fn export_trace(
        &self,
        source: &str,
        range: Option<Range>,
        path: &Path,
        background: bool,
    ) -> Result<Begun<()>, String> {
        if !background {
            self.require_task_resource("profiler.files")?;
        }
        let excerpt = self.profile_excerpt(source, range)?;
        let source = source.to_owned();
        let path = path.to_path_buf();
        let spec = self
            .task("profiler.trace", tr!("tasks.titles.exporting_trace"))
            .icon("export")
            .claim("profiler.files")
            .writes()
            .blocking();
        self.now_or_in_background(
            background,
            spec,
            {
                let path = path.clone();
                move |_: &TaskContext| {
                    let bytes = serde_json::to_vec(&profiler::chrome_trace(&excerpt, None))
                        .map_err(|error| error.to_string())?;
                    Ok(atomic_file::write(&path, &bytes)?)
                }
            },
            move |host: &StudioHost, ()| {
                let said = tr!(
                    "profiler.messages.exported_source_chrome_trace_path_open_ui",
                    source = source,
                    path = path.display().to_string()
                );
                host.push(json!({
                    "kind": "output",
                    "text": said,
                    "severity": "info",
                    "source": "Studio",
                }));
                Ok(((), Commit::shown(said, path)))
            },
        )
    }

    fn raise_profile_chooser(&self, purpose: Chooser) {
        if self.profiler.chooser.borrow().is_some() {
            return;
        }
        let folder = self.profiler_folder();
        let place = file_safe(&self.profiler_scene());
        let now = asterune_platform::time::SystemTime::now()
            .duration_since(asterune_platform::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let (title, name, filter, saving) = match &purpose {
            Chooser::Open => (
                tr!("profiler.actions.open_profiler_capture"),
                String::new(),
                CAPTURE_EXTENSION,
                false,
            ),
            Chooser::Save { source, .. } => (
                tr!("profiler.actions.save_profile"),
                format!(
                    "{place}-{}-{}.{CAPTURE_EXTENSION}",
                    file_safe(source),
                    utc_stamp(now)
                ),
                CAPTURE_EXTENSION,
                true,
            ),
            Chooser::Trace { source, .. } => (
                tr!("profiler.actions.export_chrome_trace_label"),
                format!("{place}-{}-{}.json", file_safe(source), utc_stamp(now)),
                "json",
                true,
            ),
        };
        let kind = if filter == "json" {
            tr!("profiler.labels.chrome_trace")
        } else {
            tr!("profiler.labels.profiler_capture")
        };
        let dialog = dialog::titled(title, Some(&folder)).add_filter(kind, &[filter]);
        let dialog = if saving {
            dialog.set_file_name(name).save_file()
        } else {
            dialog.pick_file()
        };
        *self.profiler.chooser.borrow_mut() = Some((dialog, purpose));
    }

    pub(super) fn pump_profile_chooser(&self) {
        let answer = match self
            .profiler
            .chooser
            .borrow_mut()
            .as_mut()
            .map(|(dialog, _)| dialog.poll())
        {
            None | Some(Answer::Waiting) => return,
            Some(answer) => answer,
        };
        let Some((_, purpose)) = self.profiler.chooser.borrow_mut().take() else {
            return;
        };
        let Answer::Chosen(path) = answer else {
            return;
        };
        let outcome = match purpose {
            Chooser::Open => self.load_capture(&path, true).map(drop),
            Chooser::Save { source, range } => {
                let path = if path.extension().is_none() {
                    path.with_extension(CAPTURE_EXTENSION)
                } else {
                    path
                };
                self.save_capture(&source, range, &path, true).map(drop)
            }
            Chooser::Trace { source, range } => {
                let path = if path.extension().is_none() {
                    path.with_extension("json")
                } else {
                    path
                };
                self.export_trace(&source, range, &path, true).map(drop)
            }
        };
        if let Err(error) = outcome {
            self.refuse(&error);
        }
    }

    fn profiler_snapshot(&self, request: &Snapshot) -> Result<Panel, HostFailure> {
        let store = self.playtest.borrow().profiles();
        let mut panel = {
            let store = store.lock().map_err(|_| unavailable())?;
            let mut panel = profiler::snapshot(&store, request);
            panel.control = self.profiler.control.get().of(&store);
            panel
        };
        panel.running = self.playtest.borrow_mut().is_running();
        Ok(panel)
    }

    fn profiler_configure(&self, request: Configure) -> Result<Control, HostFailure> {
        let mut next = self.profiler.control.get();
        if let Some(recording) = request.recording {
            next.recording = recording;
        }
        if let Some(astra) = request.astra {
            next.astra = astra;
        }
        if let Some(scopes) = request.scopes {
            next.scopes = scopes;
        }
        if let Some(interval) = request.interval_us {
            next.interval_us =
                interval.clamp(u64::from(INTERVAL_RANGE.0), u64::from(INTERVAL_RANGE.1)) as u32;
        }
        self.apply_profiler(next);
        if let Some(seconds) = request.history_seconds {
            let store = self.playtest.borrow().profiles();
            if let Ok(mut store) = store.lock() {
                store.set_history(seconds);
            }
        }
        self.profiler_state()
    }

    fn profiler_clear(&self, request: Clear) -> Result<Control, HostFailure> {
        let store = self.playtest.borrow().profiles();
        if let Ok(mut store) = store.lock() {
            store.clear(request.source.as_deref());
        }
        self.profiler_state()
    }

    fn profiler_save(&self, request: Save) -> Result<Saving, HostFailure> {
        let Save {
            source,
            range,
            quick,
            path,
            background,
        } = request;
        let path = match path {
            Some(path) => PathBuf::from(path),
            None if quick => {
                let now = asterune_platform::time::SystemTime::now()
                    .duration_since(asterune_platform::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs());
                self.profiler_folder().join(format!(
                    "{}-{}-{}.{CAPTURE_EXTENSION}",
                    file_safe(&self.profiler_scene()),
                    file_safe(&source),
                    utc_stamp(now)
                ))
            }
            None => {
                self.raise_profile_chooser(Chooser::Save { source, range });
                return Ok(Saving::Choosing);
            }
        };
        Ok(
            match self
                .save_capture(&source, range, &path, background)
                .map_err(failed)?
            {
                Begun::Pending(task) => Saving::Pending { task },
                Begun::Done(frames) => Saving::Saved {
                    path: path.to_string_lossy().into_owned(),
                    frames,
                },
            },
        )
    }

    fn profiler_export(&self, request: ExportTrace) -> Result<Exporting, HostFailure> {
        let Some(path) = request.path else {
            self.raise_profile_chooser(Chooser::Trace {
                source: request.source,
                range: request.range,
            });
            return Ok(Exporting::Choosing);
        };
        Ok(
            match self
                .export_trace(
                    &request.source,
                    request.range,
                    Path::new(&path),
                    request.background,
                )
                .map_err(failed)?
            {
                Begun::Pending(task) => Exporting::Pending { task },
                Begun::Done(()) => Exporting::Exported { path },
            },
        )
    }

    fn profiler_open(&self, request: Open) -> Result<Opening, HostFailure> {
        let Some(path) = request.path else {
            self.raise_profile_chooser(Chooser::Open);
            return Ok(Opening::Choosing);
        };
        Ok(
            match self
                .load_capture(Path::new(&path), request.background)
                .map_err(|error| failed(self.refuse(&error)))?
            {
                Begun::Pending(task) => Opening::Pending { task },
                Begun::Done(label) => Opening::Opened { label },
            },
        )
    }

    fn profiler_captures(&self) -> Captures {
        let folder = self.profiler_folder();
        let mut captures: Vec<(asterune_platform::time::SystemTime, CaptureFile)> =
            asterune_platform::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .and_then(|extension| extension.to_str())
                        == Some(CAPTURE_EXTENSION)
                })
                .filter_map(|entry| {
                    let metadata = entry.metadata().ok()?;
                    let modified = metadata.modified().ok()?;
                    let path = entry.path();
                    Some((
                        modified,
                        CaptureFile {
                            name: path.file_stem()?.to_string_lossy().into_owned(),
                            path: path.to_string_lossy().into_owned(),
                            bytes: metadata.len(),
                        },
                    ))
                })
                .collect();
        captures.sort_by_key(|capture| std::cmp::Reverse(capture.0));
        Captures {
            folder: folder.to_string_lossy().into_owned(),
            captures: captures
                .into_iter()
                .take(12)
                .map(|(_, capture)| capture)
                .collect(),
        }
    }
}

fn unavailable() -> HostFailure {
    HostFailure::new("unavailable", "the profiler's store is unavailable")
}

fn failed(message: String) -> HostFailure {
    HostFailure::new("failed", message)
}

/// What to collect; each field left out stays as it is.
#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct Configure {
    recording: Option<bool>,
    astra: Option<bool>,
    scopes: Option<bool>,
    interval_us: Option<u64>,
    history_seconds: Option<f64>,
}

#[derive(Deserialize, AstraType)]
struct Clear {
    source: Option<String>,
}

#[derive(Deserialize, AstraType)]
struct Save {
    source: String,
    range: Option<Range>,
    #[serde(default)]
    quick: bool,
    path: Option<String>,
    #[serde(default)]
    background: bool,
}

#[derive(Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
struct ExportTrace {
    source: String,
    range: Option<Range>,
    path: Option<String>,
    #[serde(default)]
    background: bool,
}

#[derive(Deserialize, AstraType)]
struct Open {
    path: Option<String>,
    #[serde(default)]
    background: bool,
}

/// A save: asking where, writing in the background, or written.
#[derive(Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Saving {
    Choosing,
    Pending {
        #[astra(id = "TaskId")]
        task: TaskId,
    },
    Saved {
        path: String,
        frames: usize,
    },
}

/// A Chrome trace: asking where, writing in the background, or written.
#[derive(Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Exporting {
    Choosing,
    Pending {
        #[astra(id = "TaskId")]
        task: TaskId,
    },
    Exported {
        path: String,
    },
}

/// A capture opening: asking which, reading in the background, or in.
#[derive(Serialize, AstraType)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Opening {
    Choosing,
    Pending {
        #[astra(id = "TaskId")]
        task: TaskId,
    },
    Opened {
        label: String,
    },
}

/// The project's saved captures, newest first.
#[derive(Serialize, AstraType)]
pub(crate) struct Captures {
    pub folder: String,
    pub captures: Vec<CaptureFile>,
}

#[derive(Serialize, AstraType)]
pub(crate) struct CaptureFile {
    pub name: String,
    pub path: String,
    pub bytes: u64,
}

/// A capture finished opening or saving.
#[derive(Serialize, AstraType)]
#[serde(tag = "what", rename_all = "camelCase")]
pub(crate) enum ProfilerEvent {
    Opened { label: String },
    Saved { path: String },
}

pub(crate) static PROFILER: Domain<StudioHost, HostFailure> = Domain {
    name: "Profiler",
    doc: "Configures playtest profiling and records, exports or opens frame captures.",
    source: "crates/studio/src/host/profiler.rs",
    codes: &["malformed", "unavailable"],
    operations: &[
        operation!("profiler.state" => "state", "Collected metrics, history length and store revision.", () => Control,
            |host: &StudioHost, (): ()| host.profiler_state(), HostFailure::malformed),
        operation!("profiler.configure" => "configure", "Updates the collection settings and returns the new configuration.", Configure => Control,
            |host: &StudioHost, request: Configure| host.profiler_configure(request), HostFailure::malformed),
        operation!("profiler.snapshot" => "snapshot", "The panel's view of the frames.", Snapshot => Panel,
            |host: &StudioHost, request: Snapshot| host.profiler_snapshot(&request), HostFailure::malformed),
        operation!("profiler.clear" => "clear", "Forgets a source's frames (or every source's).", Clear => Control,
            |host: &StudioHost, request: Clear| host.profiler_clear(request), HostFailure::malformed),
        operation!("profiler.save" => "save", "Saves a source (or part of it) as a capture.", Save => Saving,
            |host: &StudioHost, request: Save| host.profiler_save(request), HostFailure::malformed),
        operation!("profiler.exportTrace" => "exportTrace", "Writes a source (or part of it) as a Chrome trace.", ExportTrace => Exporting,
            |host: &StudioHost, request: ExportTrace| host.profiler_export(request), HostFailure::malformed),
        operation!("profiler.open" => "open", "Opens a capture as a source.", Open => Opening,
            |host: &StudioHost, request: Open| host.profiler_open(request), HostFailure::malformed),
        operation!("profiler.captures" => "captures", "The project's saved captures.", () => Captures,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.profiler_captures()), HostFailure::malformed),
    ],
    events: &[Event {
        wire: "profiler",
        client: "onCapture",
        doc: "A capture finished opening or saving.",
        payload: shape_of::<ProfilerEvent>,
    }],
};

fn take(list: &Value, limit: usize, keep: &[&str]) -> Value {
    Value::Array(
        list.as_array()
            .into_iter()
            .flatten()
            .take(limit)
            .map(|row| {
                let mut kept = serde_json::Map::new();
                for key in keep {
                    if let Some(value) = row.get(*key).filter(|value| !value.is_null()) {
                        kept.insert((*key).to_owned(), value.clone());
                    }
                }
                Value::Object(kept)
            })
            .collect(),
    )
}

impl StudioHost {
    pub(super) fn profile_for_agent(&self, args: &Value) -> Result<Value, String> {
        let action = args.text("action").unwrap_or("state");
        match action {
            "record" | "stop" => {
                let mut next = self.profiler.control.get();
                next.recording = action == "record";
                self.apply_profiler(next);
                let running = self.playtest.borrow_mut().is_running();
                return Ok(json!({
                    "recording": next.recording,
                    "playtestRunning": running,
                    "note": if next.recording && !running {
                        "Recording: start a playtest and it is profiled from its first frame."
                    } else if next.recording {
                        "Recording the running playtest."
                    } else {
                        "Stopped. Recorded frames remain available via report and frame."
                    },
                }));
            }
            "clear" => {
                let store = self.playtest.borrow().profiles();
                if let Ok(mut store) = store.lock() {
                    store.clear(None);
                }
                return Ok(json!({ "cleared": true }));
            }
            _ => {}
        }
        let store = self.playtest.borrow().profiles();
        let store = store
            .lock()
            .map_err(|_| "the profiler's store is unavailable".to_owned())?;
        let budget = args["budgetFps"]
            .as_f64()
            .unwrap_or(60.0)
            .clamp(10.0, 500.0);
        let seconds = args.number("seconds").unwrap_or(store.history_seconds);
        let ask = |detail: Value| -> Result<Value, String> {
            let request: Snapshot = serde_json::from_value(json!({
                "source": args["source"],
                "view": {
                    "follow": true,
                    "seconds": seconds,
                    "buckets": 16,
                    "budgetMs": 1000.0 / budget,
                },
                "frame": args["frame"],
                "detail": detail,
            }))
            .map_err(|error| error.to_string())?;
            serde_json::to_value(profiler::snapshot(&store, &request))
                .map_err(|error| error.to_string())
        };
        let first = ask(json!({ "kind": "breakdown", "expandAll": true, "sort": "time" }))?;
        let control = self.profiler.control.get();
        if action == "state" || first["summary"].is_null() {
            return Ok(json!({
                "recording": control.recording,
                "astraSampling": control.astra,
                "scopes": control.scopes,
                "sources": take(&first["sources"], 16, &["label", "role", "live", "capture", "frames", "seconds", "fps"]),
                "note": if first["summary"].is_null() {
                    "Nothing recorded yet: profile record, then playtest start."
                } else {
                    "Recorded frames are available: profile report or profile frame."
                },
            }));
        }
        if action == "frame" {
            let answer = ask(json!({ "kind": "frame" }))?;
            let detail = &answer["detail"]["view"];
            let mut spans: Vec<Value> = detail["cpu"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|span| {
                    json!({
                        "stage": span["label"], "category": span["category"], "startMs": span["start"],
                        "ms": span["ms"], "depth": span["depth"],
                    })
                })
                .collect();
            spans.sort_by(|left, right| {
                let ms = |span: &Value| span.number("ms").unwrap_or_default();
                ms(right).total_cmp(&ms(left))
            });
            spans.truncate(30);
            let categories: serde_json::Map<String, Value> = answer["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .zip(detail.array("cats").into_iter().flatten())
                .filter(|(_, ms)| ms.as_f64().unwrap_or_default() >= 0.005)
                .map(|(name, ms)| (name.as_str().unwrap_or_default().to_owned(), ms.clone()))
                .collect();
            return Ok(json!({
                "source": answer["source"],
                "frame": detail["seq"],
                "frameMs": detail["dt"],
                "cpuMs": detail["cpuMs"],
                "gpuMs": detail["gpuMs"],
                "budgetMs": detail["budget"],
                "byCategoryMs": categories,
                "costliestStages": spans,
                "gpuPasses": detail["gpu"],
                "scopes": detail["scopes"],
                "astraFunctions": take(&detail["functions"], 12, &["name", "source", "line", "kind", "own", "total"]),
                "previousFrame": detail["previous"],
                "nextFrame": detail["next"],
            }));
        }
        let summary = &first["summary"];
        let breakdown = &first["detail"]["view"];
        let stages: Vec<Value> = breakdown["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row.number("mean").unwrap_or_default() >= 0.01)
            .take(40)
            .map(|row| {
                json!({
                    "stage": row["label"], "depth": row["depth"], "category": row["category"],
                    "meanMs": row["mean"], "p95Ms": row["p95"], "maxMs": row["max"], "shareOfCpu": row["share"],
                })
            })
            .collect();
        let scripts = ask(json!({ "kind": "scripts" }))?;
        let calls = ask(json!({ "kind": "calltree" }))?;
        let scopes = ask(json!({ "kind": "scopes" }))?;
        let counters = ask(json!({ "kind": "counters", "buckets": 4 }))?;
        let categories: Vec<Value> = summary["categories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry.number("mean").unwrap_or_default() >= 0.005)
            .cloned()
            .collect();
        Ok(json!({
            "source": first["source"],
            "recording": control.recording,
            "frames": summary["frames"],
            "seconds": summary["seconds"],
            "fps": summary["fps"],
            "fpsLow1Percent": summary["fpsLow"],
            "frameMs": summary["interval"],
            "cpuMs": summary["cpu"],
            "gpuMs": summary["gpu"],
            "budgetMs": 1000.0 / budget,
            "framesOverBudget": summary["overBudget"],
            "hitches": summary["hitches"],
            "worstFrame": summary["worst"],
            "astraMsPerFrame": summary["astraMs"],
            "astraSampled": summary.uint("samples").unwrap_or_default() > 0,
            "byCategoryMsPerFrame": categories,
            "stages": stages,
            "gpuPasses": breakdown["gpu"],
            "scripts": take(&scripts["detail"]["view"]["scripts"], 10, &["source", "perFrame", "total", "native", "share"]),
            "hotLines": take(&scripts["detail"]["view"]["lines"], 10, &["source", "line", "functionName", "perFrame", "share"]),
            "functions": take(&calls["detail"]["view"]["functions"], 15, &["name", "source", "line", "kind", "perFrame", "ownShare", "share"]),
            "scopes": take(&scopes["detail"]["view"]["rows"], 10, &["label", "perFrame", "perCall", "callsPerFrame", "max"]),
            "counters": take(&counters["detail"]["view"]["counters"], 24, &["label", "unit", "latest", "min", "max"]),
        }))
    }
}

#[cfg(test)]
mod agent_tests {
    use super::*;

    #[test]
    fn agent_reads_recording() {
        let root = asterune_testkit::scratch_path("profile-agent");
        let _ = asterune_platform::fs::remove_dir_all(&root);
        let host = StudioHost::new(crate::StudioProject::create(&root, "Agent").unwrap());
        let empty = host
            .profile_for_agent(&json!({ "action": "report" }))
            .unwrap();
        assert!(
            empty["note"].as_str().unwrap().contains("Nothing recorded"),
            "{empty}"
        );
        let started = host
            .profile_for_agent(&json!({ "action": "record" }))
            .unwrap();
        assert_eq!(started["recording"], true);
        host.force_profile("Client", 300);
        let report = host
            .profile_for_agent(&json!({ "action": "report", "seconds": 60 }))
            .unwrap();
        assert_eq!(report["source"], "Client");
        assert!(report["fps"].as_f64().unwrap() > 50.0);
        assert!(
            report["stages"].as_array().unwrap().len() > 10,
            "{}",
            report["stages"]
        );
        assert!(
            report["stages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|stage| stage["stage"] == "physics"),
            "stages open all the way down"
        );
        assert_eq!(report["functions"][0]["name"], "steer");
        assert_eq!(report["hotLines"][0]["line"], 9);
        assert_eq!(report["scopes"][0]["label"], "AI tick");
        let frame = host
            .profile_for_agent(&json!({ "action": "frame" }))
            .unwrap();
        assert!(
            frame["frameMs"].as_f64().unwrap() > 30.0,
            "the worst frame: {frame}"
        );
        assert_eq!(frame["costliestStages"][0]["stage"], "Update");
        let stopped = host
            .profile_for_agent(&json!({ "action": "stop" }))
            .unwrap();
        assert_eq!(stopped["recording"], false);
        let _ = asterune_platform::fs::remove_dir_all(&root);
    }
}
