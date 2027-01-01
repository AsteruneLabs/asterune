use std::cell::RefCell;
use std::path::{Path, PathBuf};

use asterune_engine::HostBridge;
use asterune_engine::splash::Splash;
use asterune_game_core::{HostFailure, Payload};
use serde_json::{Value, json};

use super::contract::{
    self, Build, Destination, Folder, FolderPurpose, HOME, Job, Key, Look, Setup, SetupEdit, Size,
    State, Template, event,
};
use super::launch::{Launch, set_next};
use super::{manage, projects, thumbnails};
use crate::dialog::{Answer, Dialog};
use crate::i18n::tr;
use crate::splash::SplashHold;
use crate::{host, i18n, session, settings, splash};

pub struct HomeHost {
    new_project: bool,
    notice: RefCell<Option<String>>,
    chooser: RefCell<Option<(FolderPurpose, Dialog<PathBuf>)>>,
    pub(super) splash: RefCell<SplashHold>,
    pub(super) events: RefCell<Vec<Value>>,
    finished: (
        std::sync::mpsc::Sender<Value>,
        std::sync::mpsc::Receiver<Value>,
    ),
    measuring: RefCell<std::collections::HashSet<PathBuf>>,
    duplicating: std::cell::Cell<bool>,
    upgrading: std::cell::Cell<bool>,
    upgrade: RefCell<Option<PathBuf>>,
    collaborate_revision: std::cell::Cell<u64>,
    opens_at: std::cell::Cell<Option<asterune_platform::time::Instant>>,
}

impl HomeHost {
    pub fn new(new_project: bool) -> Self {
        Self {
            new_project,
            notice: RefCell::new(None),
            chooser: RefCell::new(None),
            splash: RefCell::new(SplashHold::default()),
            events: RefCell::new(Vec::new()),
            finished: std::sync::mpsc::channel(),
            measuring: RefCell::new(std::collections::HashSet::new()),
            duplicating: std::cell::Cell::new(false),
            upgrading: std::cell::Cell::new(false),
            upgrade: RefCell::new(None),
            collaborate_revision: std::cell::Cell::new(0),
            opens_at: std::cell::Cell::new(asterune_env::HOME_OPENS_AFTER.parse().map(|after| {
                asterune_platform::time::Instant::now()
                    + asterune_platform::time::Duration::from_millis(after)
            })),
        }
    }

    pub fn with_upgrade(self, path: Option<PathBuf>) -> Self {
        *self.upgrade.borrow_mut() = path;
        self
    }

    pub fn hold_splash(&self, splash: Option<Splash>) {
        self.splash.borrow_mut().hold(splash);
    }

    pub fn with_notice(self, notice: Option<String>) -> Self {
        *self.notice.borrow_mut() = notice.filter(|notice| !notice.trim().is_empty());
        self
    }

    pub(super) fn state(&self) -> State {
        let preferences = settings::resolved();
        let in_page = cfg!(target_family = "wasm");
        let templates = asterune_game_core::layout::templates::TEMPLATES
            .iter()
            .filter(|template| !(in_page && template.id == "vr"))
            .map(|template| {
                let (title, summary, icon) = match template.id {
                    "baseplate" => (
                        tr!("home.templates.baseplate_title"),
                        tr!("home.templates.baseplate_summary"),
                        "grid",
                    ),
                    "first-person" => (
                        tr!("home.templates.first_person_title"),
                        tr!("home.templates.first_person_summary"),
                        "camera",
                    ),
                    "vr" => (
                        tr!("home.templates.vr_title"),
                        tr!("home.templates.vr_summary"),
                        "vr",
                    ),
                    _ => (
                        tr!("home.templates.empty_title"),
                        tr!("home.templates.empty_summary"),
                        "box",
                    ),
                };
                Template {
                    id: template.id.to_owned(),
                    title,
                    summary,
                    icon: icon.to_owned(),
                    image: None,
                    languages: if in_page {
                        vec!["astra".to_owned()]
                    } else {
                        vec!["astra".to_owned(), "rust".to_owned()]
                    },
                }
            })
            .collect();
        State {
            version: crate::VERSION.to_owned(),
            channel: splash::channel(),
            build: Build {
                engine: asterune_engine::VERSION.to_owned(),
                os: if in_page { "web" } else { std::env::consts::OS }.to_owned(),
                arch: std::env::consts::ARCH.to_owned(),
                profile: if cfg!(debug_assertions) {
                    "debug"
                } else {
                    "release"
                }
                .to_owned(),
                executable: std::env::current_exe().ok(),
            },
            now: session::now_seconds(),
            directory: projects::directory(),
            recent: self.recent(),
            view: projects::view(),
            templates,
            look: Look::resolved(&preferences),
            reduce_motion: asterune_engine::player_settings::resolved()["reduceMotion"]
                .as_bool()
                .unwrap_or(false),
            experiments: contract::string_map(&preferences[settings::EXPERIMENTS]),
            new_project: self.new_project,
            notice: self.notice.borrow_mut().take(),
            home_folder: std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok(),
            setup: setup(&preferences),
            upgrade: self.upgrade.borrow_mut().take(),
        }
    }

    pub(super) fn set_preference(&self, edit: SetupEdit) -> Result<State, HostFailure> {
        let (name, value) = match edit {
            SetupEdit::Language { value } => (i18n::PREFERENCE, json!(value)),
            SetupEdit::Theme { value } => ("appearance.theme", json!(value)),
            SetupEdit::Accent { value } => ("appearance.accent", json!(value)),
            SetupEdit::Scale { value } => ("appearance.scale", json!(value)),
            SetupEdit::Startup { value } => (settings::STARTUP_PREFERENCE, json!(value)),
            SetupEdit::Autosave { value } => ("general.autosave", json!(value)),
            SetupEdit::Agents { value } => (settings::AGENTS, json!(value)),
            SetupEdit::Telemetry { value } => (settings::TELEMETRY_LEVEL, json!(value.min(4))),
            SetupEdit::Updates { value } => (settings::UPDATES_CHECK, json!(value)),
        };
        settings::set_deferred(name, &value)
            .map_err(|problem| HostFailure::new("malformed", problem))?;
        if name == i18n::PREFERENCE {
            i18n::apply_preference();
        }
        if name == settings::TELEMETRY_LEVEL {
            crate::telemetry::apply();
        }
        Ok(self.state())
    }

    pub(super) fn finish_setup(&self) -> Result<State, HostFailure> {
        settings::set_deferred(
            settings::SETUP_VERSION,
            &json!(crate::telemetry::SETUP_VERSION),
        )
        .map_err(|problem| HostFailure::new("malformed", problem))?;
        Ok(self.state())
    }

    fn recent(&self) -> Vec<projects::RecentProject> {
        let mut recent = projects::recent();
        for project in &mut recent {
            if project.available {
                project.image = self.picture(&project.path);
            }
        }
        recent
    }

    fn picture(&self, root: &Path) -> Option<String> {
        thumbnails::published(&thumbnails::path(root), "home/project")
    }

    fn open(&self, root: &Path) -> Result<Value, String> {
        if projects::kind_of(root).is_none() {
            return Err(tr!(
                "home.errors.not_a_project",
                folder = root.display().to_string()
            ));
        }
        set_next(Some(Launch::Open {
            path: root.to_path_buf(),
        }));
        Ok(json!({ "path": root }))
    }

    fn details(&self, root: &Path) -> Value {
        let details = manage::details(root);
        if details.available && self.measuring.borrow_mut().insert(root.to_path_buf()) {
            let finished = self.finished.0.clone();
            let root = root.to_path_buf();
            let _ = asterune_platform::thread::start("home-size", move || {
                let bytes = manage::size(&root);
                let _ = finished.send(event("homeSize", Size { path: root, bytes }));
            });
        }
        json!(details)
    }

    fn duplicate(&self, root: &Path, name: &str) -> Result<Value, String> {
        if self.duplicating.get() {
            return Err(tr!("home.errors.already_duplicating"));
        }
        match manage::duplicate_destination(root, name) {
            None => return Err(tr!("home.errors.name_needed")),
            Some((path, true)) => {
                return Err(tr!(
                    "home.errors.folder_taken",
                    folder = path.display().to_string()
                ));
            }
            Some(_) => {}
        }
        self.duplicating.set(true);
        let finished = self.finished.0.clone();
        let root = root.to_path_buf();
        let name = name.trim().to_owned();
        #[cfg(test)]
        let state = crate::session::state_directory();
        asterune_platform::thread::start("home-duplicate", move || {
            #[cfg(test)]
            crate::session::pin_state_for_test(state);
            let outcome = match manage::duplicate(&root, &name) {
                Ok(path) => Job::Duplicated { name, path },
                Err(error) => Job::DuplicateFailed {
                    name,
                    error: format!("{error:#}"),
                },
            };
            let _ = finished.send(event("homeJob", outcome));
        })
        .map_err(|error| {
            self.duplicating.set(false);
            error.to_string()
        })?;
        Ok(Value::Null)
    }

    pub(super) fn upgrade(&self, root: PathBuf, backup: bool) -> Result<(), String> {
        if self.upgrading.replace(true) {
            return Err("A project upgrade is already running".to_owned());
        }
        let finished = self.finished.0.clone();
        #[cfg(test)]
        let state = crate::session::state_directory();
        asterune_platform::thread::start("home-upgrade", move || {
            #[cfg(test)]
            crate::session::pin_state_for_test(state);
            let outcome = upgrade_unshared(&root, backup);
            let done = match outcome {
                Ok(done) => super::contract::Upgraded {
                    path: root,
                    backup: done.backup,
                    changed: done.changed,
                    problem: None,
                },
                Err(problem) => super::contract::Upgraded {
                    path: root,
                    backup: None,
                    changed: Vec::new(),
                    problem: Some(problem),
                },
            };
            let _ = finished.send(event("homeUpgrade", done));
        })
        .map_err(|error| {
            self.upgrading.set(false);
            error.to_string()
        })?;
        Ok(())
    }

    pub(super) fn choose_folder(&self, purpose: FolderPurpose, start: Option<PathBuf>) {
        if self.chooser.borrow().is_some() {
            return;
        }
        let title = match purpose {
            FolderPurpose::Open => tr!("home.actions.open_project_title"),
            FolderPurpose::Scan => tr!("home.actions.add_folder_title"),
            FolderPurpose::Location | FolderPurpose::Directory => {
                tr!("home.actions.choose_location_title")
            }
        };
        *self.chooser.borrow_mut() = Some((purpose, super::choose_folder(title, start)));
    }

    fn pump_chooser(&self) {
        let answer = match self
            .chooser
            .borrow_mut()
            .as_mut()
            .map(|(_, dialog)| dialog.poll())
        {
            None | Some(Answer::Waiting) => return,
            Some(Answer::Chosen(path)) => Some(path),
            Some(Answer::Cancelled) => None,
        };
        let Some((purpose, _)) = self.chooser.borrow_mut().take() else {
            return;
        };
        self.events.borrow_mut().push(event(
            "homeFolder",
            Folder {
                purpose,
                path: answer,
            },
        ));
    }
}

fn upgrade_unshared(
    root: &Path,
    backup: bool,
) -> Result<asterune_studio_services::sdk_upgrade::Upgraded, String> {
    use crate::session::lock::{Acquire, acquire};
    let _lock = match acquire(root) {
        Ok(Some(Acquire::Held(holder))) => {
            return Err(tr!(
                "session.messages.project_open_elsewhere",
                pid = holder.pid,
                since = crate::session::lock::readable_utc(holder.since)
            ));
        }
        Ok(Some(Acquire::Acquired(lock))) => Some(lock),
        Ok(None) => None,
        Err(error) => return Err(format!("{error:#}")),
    };
    asterune_studio_services::sdk_upgrade::upgrade(root, backup)
        .map_err(|error| format!("{error:#}"))
}

fn path_of(payload: &Value) -> Result<PathBuf, String> {
    payload
        .text("path")
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "Project path required".to_owned())
}

impl HostBridge for HomeHost {
    fn invoke(
        &self,
        method: &str,
        payload: &Value,
    ) -> Result<Value, asterune_game_core::HostFailure> {
        HOME.dispatch(self, method, payload)
            .or_else(|| crate::updates_contract::HOME_UPDATES.dispatch(self, method, payload))
            .or_else(|| {
                crate::collaborate_contract::HOME_COLLABORATE.dispatch(self, method, payload)
            })
            .unwrap_or_else(|| self.answer(method, payload).map_err(Into::into))
    }

    fn poll(&self) -> Vec<Value> {
        self.take_events()
    }
}

impl HomeHost {
    pub(super) fn answer(&self, method: &str, payload: &Value) -> Result<Value, String> {
        let failed = |error: anyhow::Error| format!("{error:#}");
        match method {
            "i18n.state" => Ok(i18n::current().shell_state()),
            "shell.splash" => Ok(json!({ "show": self.splash.borrow().state() })),
            "splash.status" => Ok(json!({
                "shownFor": self.splash.borrow_mut().status(
                    payload.text("status").unwrap_or_default().to_owned(),
                    payload.float("fraction"),
                )
            })),
            "shell.revealed" => {
                self.splash.borrow_mut().revealed();
                Ok(Value::Null)
            }
            "shell.key" => {
                if let Some(key) = payload.text("key") {
                    let held = |name: &str| payload.flag(name);
                    self.events.borrow_mut().push(event(
                        "key",
                        Key {
                            key: key.to_owned(),
                            pressed: held("pressed"),
                            ctrl: held("ctrl"),
                            shift: held("shift"),
                            alt: held("alt"),
                            meta: held("meta"),
                            consumed: held("consumed"),
                            repeated: held("repeat"),
                        },
                    ));
                }
                Ok(Value::Null)
            }
            "home.destination" => {
                let location = payload
                    .text("location")
                    .map(PathBuf::from)
                    .unwrap_or_else(projects::directory);
                Ok(json!(Destination::from(projects::destination(
                    payload.text("name").unwrap_or_default(),
                    &location,
                ))))
            }
            "home.create" => {
                let location = payload
                    .text("location")
                    .map(PathBuf::from)
                    .unwrap_or_else(projects::directory);
                let template = payload.text("template").unwrap_or_default();
                let rust = payload.text("language") == Some("rust");
                let root = projects::create(
                    payload.text("name").unwrap_or_default(),
                    &location,
                    template,
                    if rust {
                        asterune_build::Language::Rust
                    } else {
                        asterune_build::Language::Astra
                    },
                )
                .map_err(failed)?;
                self.open(&root)
            }
            "home.open" => self.open(&path_of(payload)?),
            "home.forget" => {
                projects::forget(&path_of(payload)?).map_err(failed)?;
                Ok(json!(self.state()))
            }
            "home.pin" => {
                let pinned = payload.flag("pinned");
                projects::pin(&path_of(payload)?, pinned).map_err(failed)?;
                Ok(json!(self.state()))
            }
            "home.reveal" => {
                let path = path_of(payload)?;
                host::reveal(&path).map_err(|error| error.to_string())?;
                Ok(Value::Null)
            }
            "home.setView" => {
                projects::set_view(payload.text("layout"), payload.text("sort")).map_err(failed)?;
                Ok(json!(self.state()))
            }
            "home.details" => Ok(self.details(&path_of(payload)?)),
            "home.rename" => {
                manage::rename(&path_of(payload)?, payload.text("name").unwrap_or_default())
                    .map_err(failed)?;
                Ok(json!(self.state()))
            }
            "home.duplicateDestination" => {
                Ok(json!(Destination::from(manage::duplicate_destination(
                    &path_of(payload)?,
                    payload.text("name").unwrap_or_default(),
                ),)))
            }
            "home.duplicate" => {
                self.duplicate(&path_of(payload)?, payload.text("name").unwrap_or_default())
            }
            "home.scan" => {
                let found = manage::scan(&path_of(payload)?);
                let added = projects::add(&found).map_err(failed)?;
                Ok(json!({ "found": found.len(), "added": added, "state": self.state() }))
            }
            "home.setDirectory" => {
                projects::set_directory(&path_of(payload)?).map_err(failed)?;
                Ok(json!(self.state()))
            }
            _ => Err(format!("unknown home host method {method:?}")),
        }
    }

    fn open_for_timing(&self) {
        let Some(due) = self.opens_at.get() else {
            return;
        };
        if asterune_platform::time::Instant::now() < due {
            return;
        }
        self.opens_at.set(None);
        asterune_log::startup::mark("project chosen");
        let _ = self.answer("shell.key", &json!({ "key": "Enter", "pressed": true }));
    }

    fn take_events(&self) -> Vec<Value> {
        self.open_for_timing();
        self.pump_chooser();
        for link in asterune_engine::opened_links::take() {
            if !crate::collaborate::is_link(&link) {
                continue;
            }
            if let Err(problem) = crate::collaborate::open_link(&link) {
                tracing::warn!("Failed to handle Collaborate link: {problem}");
            }
        }
        if crate::collaborate::enabled() {
            let hub = crate::collaborate::hub();
            let mut hub = hub.borrow_mut();
            hub.pump();
            if self.collaborate_revision.get() != hub.revision {
                self.collaborate_revision.set(hub.revision);
                self.events.borrow_mut().push(
                    serde_json::json!({ "kind": "collaborateChanged", "revision": hub.revision }),
                );
            }
        }
        while let Ok(event) = self.finished.1.try_recv() {
            match event.get("kind").and_then(Value::as_str) {
                Some("homeSize") => {
                    if let Some(path) = event.get("path").and_then(Value::as_str) {
                        self.measuring.borrow_mut().remove(Path::new(path));
                    }
                }
                Some("homeJob") => self.duplicating.set(false),
                Some("homeUpgrade") => self.upgrading.set(false),
                _ => {}
            }
            self.events.borrow_mut().push(event);
        }
        std::mem::take(&mut self.events.borrow_mut())
    }
}

impl Drop for HomeHost {
    fn drop(&mut self) {
        settings::flush();
    }
}

fn setup(preferences: &serde_json::Map<String, Value>) -> Setup {
    let text = |name: &str| preferences[name].as_str().unwrap_or_default().to_owned();
    let flag = |name: &str| preferences[name].as_bool().unwrap_or_default();
    Setup {
        needed: crate::telemetry::setup_needed(),
        language: text(i18n::PREFERENCE),
        startup: text(settings::STARTUP_PREFERENCE),
        autosave: flag("general.autosave"),
        agents: flag(settings::AGENTS),
        telemetry: crate::telemetry::level().number(),
        telemetry_disabled: asterune_telemetry::status().disabled,
        updates: preferences
            .get(settings::UPDATES_CHECK)
            .and_then(Value::as_bool)
            .unwrap_or(true),
        updates_fixed: {
            let status = crate::updates::snapshot();
            crate::updates::managed(&status.policy) || status.unavailable.is_some()
        },
    }
}
