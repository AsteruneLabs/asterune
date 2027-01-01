use asterune_game_core::Payload;
use serde_json::{Value, json};

use super::{StudioHost, unknown_method};
use crate::i18n::tr;
use crate::playtest::{Begun, BuildEnd, Emulation, PlaySupervisor, PlayTopology};

impl StudioHost {
    pub(super) fn devtools_launch(payload: &Value) -> Result<Option<String>, String> {
        let mut launch = match payload.get("devtools") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(patch)) => patch.clone(),
            Some(_) => return Err("devtools must be an object".to_owned()),
        };
        if let Some(at) = payload.get("startAt").filter(|at| !at.is_null()) {
            launch.insert("startAt".to_owned(), at.clone());
        }
        let has_launch = !launch.is_empty();
        let launch = Value::Object(launch);
        asterune_game_core::devtools::validate(&launch)?;
        Ok(has_launch.then(|| launch.to_string()))
    }

    fn devtools_states(playtest: &crate::playtest::PlaySupervisor) -> Value {
        Value::Object(playtest.devtools().into_iter().collect())
    }

    pub(super) fn shell_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "shell.pointer" => {
                self.push(json!({
                    "kind": "pointer",
                    "x": payload.number("x").unwrap_or_default(),
                    "y": payload.number("y").unwrap_or_default(),
                    "button": payload.text("button").unwrap_or("left"),
                }));
                Ok(Value::Null)
            }
            "shell.closeRequested" => Ok(self.close_requested()),
            "shell.menu" => {
                self.push(json!({ "kind": "menu", "id": payload.text("id").unwrap_or_default() }));
                Ok(Value::Null)
            }
            "shell.fileDrop" => {
                let hovering = &self.model_import.hovering;
                match payload.text("stage") {
                    Some("hover") if !hovering.get() => {
                        hovering.set(true);
                        self.push(json!({ "kind": "fileHover", "over": true }));
                    }
                    Some("drop") => {
                        if let Some(path) = payload.text("path") {
                            self.model_import
                                .dropped
                                .borrow_mut()
                                .push(std::path::PathBuf::from(path));
                        }
                        if hovering.replace(false) {
                            self.push(json!({ "kind": "fileHover", "over": false }));
                        }
                    }
                    Some("cancel") if hovering.replace(false) => {
                        self.push(json!({ "kind": "fileHover", "over": false }));
                    }
                    _ => {}
                }
                Ok(Value::Null)
            }
            "shell.playFocus" => {
                self.push(json!({ "kind": "playFocus", "captured": payload.flag("captured") }));
                Ok(Value::Null)
            }
            "shell.revealed" => {
                self.splash_revealed();
                Ok(Value::Null)
            }
            "shell.deviceLost" => {
                self.device_lost(payload);
                Ok(Value::Null)
            }
            "shell.deviceRecovered" => {
                self.device_recovered();
                Ok(Value::Null)
            }
            "shell.key" => {
                if let Some(key) = payload.text("key") {
                    let held = |name: &str| payload.flag(name);
                    self.push(json!({
                        "kind": "key",
                        "key": key,
                        "pressed": held("pressed"),
                        "ctrl": held("ctrl"),
                        "shift": held("shift"),
                        "alt": held("alt"),
                        "viewport": held("viewport"),
                        "consumed": held("consumed"),
                        "meta": held("meta"),
                        "repeat": held("repeat"),
                        "text": payload.text("text"),
                    }));
                }
                Ok(Value::Null)
            }
            other => Err(unknown_method(other)),
        }
    }

    pub(super) fn process_invoke(&self, method: &str, payload: &Value) -> Result<Value, String> {
        match method {
            "process.playtest" => {
                let action = payload.text("action").unwrap_or("state");
                if action == "start" {
                    let debugged = payload.boolean("debug").unwrap_or(true);
                    self.prepare_debug_launch(debugged);
                    let launch = Self::devtools_launch(payload)?;
                    self.playtest.borrow_mut().set_devtools_launch(launch);
                    let size = self.embed_size(payload);
                    self.playtest.borrow_mut().set_embed_size(size);
                }
                let mut playtest = self.playtest.borrow_mut();
                match action {
                    "start" => {
                        if self.project.borrow().is_pending() {
                            return Err(tr!("common.labels.place_loading_progress"));
                        }
                        let topology = match payload.uint("connect") {
                            Some(port) => PlayTopology::joining(port as u16),
                            None => PlayTopology::new(
                                payload
                                    .uint("clients")
                                    .map_or(1, |clients| clients as usize),
                                payload.flag("server"),
                            ),
                        };
                        if let Some(unsaved) = self.unsaved_code_files(payload) {
                            return Err(tr!(
                                "shell.errors.failed_start_playtest_problem",
                                problem = format!(
                                    "unsaved Rust files would be excluded from the build: {}",
                                    unsaved.join(", ")
                                )
                            ));
                        }
                        let begun = playtest
                            .begin(
                                &self.project.borrow(),
                                &self.parked.borrow(),
                                topology,
                                &mut self.tasks.borrow_mut(),
                            )
                            .map_err(|error| {
                                tr!(
                                    "shell.errors.failed_start_playtest_problem",
                                    problem = format!("{error:#}")
                                )
                            })?;
                        match begun {
                            Begun::Playing => self.announce_started(&mut playtest, topology),
                            Begun::Building(_) => self.push(json!({
                                "kind": "output",
                                "text": tr!("playtest.messages.building"),
                                "source": "Play",
                            })),
                        }
                    }
                    "stop" => {
                        let building = playtest.building().is_some();
                        if playtest.stop().map_err(|error| {
                            tr!(
                                "shell.errors.failed_stop_playtest_problem",
                                problem = format!("{error:#}")
                            )
                        })? {
                            self.push(json!({
                                "kind": "output",
                                "text": if building {
                                    tr!("playtest.messages.build_cancelled")
                                } else {
                                    tr!("shell.labels.playtest_stopped")
                                },
                            }));
                        }
                    }
                    "state" => {}
                    other => return Err(format!("{other} is not a playtest action")),
                }
                let running = playtest.is_running();
                Ok(json!({
                    "running": running,
                    "building": self.playtest_building(&playtest),
                    "processes": playtest.labels(),
                    "network": playtest.server_metrics(),
                    "emulation": playtest.emulation().map(|emulation| emulation.id()),
                    "devtools": Self::devtools_states(&playtest),
                    "views": playtest.views_json(),
                }))
            }
            "process.showView" => {
                let label = payload.text("label").ok_or("showView takes a label")?;
                let mut playtest = self.playtest.borrow_mut();
                playtest.show_view(label);
                Ok(playtest.views_json())
            }
            "process.devtools" => {
                let mut playtest = self.playtest.borrow_mut();
                if let Some(patch) = payload.get("patch").filter(|patch| !patch.is_null()) {
                    asterune_game_core::devtools::validate(patch)?;
                    if !playtest.is_running() {
                        return Err(tr!("playtest.errors.not_running"));
                    }
                    playtest.send_devtools(payload.text("process"), patch);
                }
                Ok(json!({
                    "running": playtest.is_running(),
                    "devtools": Self::devtools_states(&playtest),
                }))
            }
            "process.vr" => Ok(Self::vr_state(&self.project.borrow())),
            "process.emulate" => {
                let wanted = payload.text("device").unwrap_or("none");
                let emulation = match wanted {
                    "none" | "" => None,
                    id => Some(
                        Emulation::parse(id)
                            .ok_or_else(|| format!("{id} is not a device Studio can emulate"))?,
                    ),
                };
                self.playtest.borrow_mut().set_emulation(emulation);
                Ok(json!({
                    "emulation": emulation.map(|emulation| emulation.id()),
                    "presets": Emulation::ALL
                        .iter()
                        .map(|emulation| {
                            let (width, height) = emulation.screen();
                            json!({ "id": emulation.id(), "label": emulation.label(), "width": width, "height": height })
                        })
                        .collect::<Vec<_>>(),
                }))
            }
            "process.network" => {
                let since = payload.uint("since").unwrap_or(u64::MAX);
                let playtest = self.playtest.borrow();
                match playtest.network(since) {
                    None => Ok(json!({ "revision": since })),
                    Some((revision, rows)) => Ok(json!({ "revision": revision, "calls": rows })),
                }
            }
            "process.networkCall" => {
                let key = payload.uint("key").ok_or("networkCall takes a key")?;
                Ok(self
                    .playtest
                    .borrow()
                    .network_detail(key)
                    .unwrap_or(Value::Null))
            }
            "process.clearNetwork" => {
                self.playtest.borrow().clear_network();
                Ok(Value::Null)
            }
            "process.schedule" => {
                let since = payload.uint("since").unwrap_or(0);
                let playtest = self.playtest.borrow();
                match playtest.schedules(since) {
                    None => Ok(json!({ "revision": since })),
                    Some((revision, schedules)) => Ok(json!({
                        "revision": revision,
                        "sources": schedules
                            .into_iter()
                            .map(|(label, schedule)| json!({
                                "source": if label.is_empty() { "Playtest".to_owned() } else { label },
                                "schedule": schedule,
                            }))
                            .collect::<Vec<_>>(),
                    })),
                }
            }
            other => Err(unknown_method(other)),
        }
    }
}

impl StudioHost {
    fn embed_size(&self, payload: &Value) -> Option<crate::playtest::EmbedSize> {
        let wanted = payload
            .boolean("inViewport")
            .unwrap_or_else(|| crate::settings::enabled(crate::settings::PLAYTEST_IN_VIEWPORT));
        if !wanted && !cfg!(target_family = "wasm") {
            return None;
        }
        let (width, height) = match *self.scene.viewport.borrow() {
            Some([_, _, width, height]) if width >= 16.0 && height >= 16.0 => (width, height),
            _ => self.scene.last_viewport.get()?,
        };
        let pixels = self.scene.viewport_scale.get();
        (width >= 16.0 && height >= 16.0).then(|| crate::playtest::EmbedSize {
            width: (width * pixels).round() as u32,
            height: (height * pixels).round() as u32,
            scale: self.scene.interface_scale.get(),
        })
    }

    fn playtest_building(&self, playtest: &PlaySupervisor) -> Value {
        let Some(task) = playtest.building() else {
            return Value::Null;
        };
        let record = self.tasks.borrow().record(task);
        json!({
            "task": task,
            "progress": record.as_ref().and_then(|record| record.fraction),
            "stage": record.as_ref().and_then(|record| record.stage.clone()),
        })
    }

    fn announce_started(&self, playtest: &mut PlaySupervisor, topology: PlayTopology) {
        if let Some(text) = playtest.take_native_descriptor() {
            self.apply_native_descriptor(&text);
        }
        let project = self.project.borrow();
        let what = topology.label();
        let text = match (project.game(), project.scene()) {
            (Some(game), Some(place)) => tr!(
                "shell.messages.what_started_game_place",
                what = what,
                game = game.name.as_str(),
                place = place.title.as_str()
            ),
            _ => tr!("shell.messages.what_started", what = what),
        };
        drop(project);
        self.push(json!({ "kind": "output", "text": text }));
    }

    pub(super) fn pump_playtest(&self) {
        self.keep_built();
        let mut playtest = self.playtest.borrow_mut();
        playtest.pump_views();
        playtest.pump(&self.project.borrow(), &mut self.tasks.borrow_mut());
        playtest.watch_scripts(&self.project.borrow(), &self.parked.borrow());
        playtest.note_activity();
        if playtest.take_edit_hint() {
            self.push(json!({
                "kind": "output",
                "text": tr!("playtest.messages.restart_on_edit_off"),
                "source": "Play",
            }));
        }
        if let Some(rebuilt) = playtest.take_restarted() {
            self.push(json!({
                "kind": "output",
                "text": if rebuilt {
                    tr!("playtest.messages.restarted_rebuilt")
                } else {
                    tr!("playtest.messages.restarted_scripts")
                },
                "source": "Play",
            }));
        }
        let Some(end) = playtest.finish_build(&self.project.borrow(), &self.parked.borrow()) else {
            return;
        };
        match end {
            BuildEnd::Started(topology) => self.announce_started(&mut playtest, topology),
            BuildEnd::Cancelled => self.push(json!({
                "kind": "output",
                "text": tr!("playtest.messages.build_cancelled"),
                "source": "Play",
            })),
            BuildEnd::Failed(problem) => self.push(json!({
                "kind": "output",
                "text": tr!("shell.errors.failed_start_playtest_problem", problem = problem),
                "severity": "error",
                "source": "Play",
            })),
        }
    }

    fn keep_built(&self) {
        let root = self.project.borrow().root().to_path_buf();
        if !self.playtest.borrow().prebuild_due(&root) {
            return;
        }
        let Ok(mut code) = self.code.try_borrow_mut() else {
            return;
        };
        let allowed = code.is_rust()
            && crate::settings::enabled(crate::settings::PLAYTEST_PREBUILD)
            && crate::code::trust::trusted(&root)
            && code.toolchain().cargo.is_some();
        drop(code);
        self.playtest.borrow_mut().prebuild(
            &self.project.borrow(),
            &mut self.tasks.borrow_mut(),
            allowed,
        );
    }

    fn unsaved_code_files(&self, payload: &Value) -> Option<Vec<String>> {
        let unsaved = payload.object("unsaved")?;
        let code = self.code.borrow();
        let files = code.files.as_ref()?;
        let mut paths: Vec<String> = unsaved
            .keys()
            .filter_map(|key| key.parse::<u64>().ok())
            .filter(|id| crate::code::files::is_code(*id))
            .filter_map(|id| files.path(id).map(|path| files.relative(path)))
            .collect();
        paths.sort();
        (!paths.is_empty()).then_some(paths)
    }
}

impl StudioHost {
    pub(super) fn apply_native_descriptor(&self, text: &str) {
        match asterune_game_core::instance::ecs::cooked::read_described(text) {
            Ok(definitions) => {
                let problems = self
                    .project
                    .borrow_mut()
                    .document_mut()
                    .define_native_components(definitions);
                for problem in problems {
                    tracing::warn!("{problem}");
                }
            }
            Err(error) => tracing::warn!("Failed to read game descriptor: {error}"),
        }
    }
}
