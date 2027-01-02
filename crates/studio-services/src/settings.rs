use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use asterune_game_core::Payload;
use serde_json::{Map, Value, json};

use crate::atomic_file;
use crate::i18n::catalog::LANGUAGE_CHOICES;
use crate::i18n::{PREFERENCE, tr};

pub const AGENTS: &str = "mcp.enabled";

pub const PLAYTEST_PREBUILD: &str = "playtest.prebuild";
pub const PLAYTEST_RESTART_ON_EDIT: &str = "playtest.restartOnEdit";
pub const PLAYTEST_INSPECT: &str = "playtest.inspect";
pub const PLAYTEST_IN_VIEWPORT: &str = "playtest.inViewport";

pub const LAYOUT: &str = "workspace.layout";

pub const SAVED_LAYOUTS: &str = "workspace.layouts";

pub const SEARCH_RECENT: &str = "search.recent";
pub const TOOLS: &str = "tools.settings";
pub const VIEWPORT: &str = "viewport.settings";

pub const PROFILER: &str = "profiler.settings";

pub const TERRAIN: &str = "terrain.settings";

pub const COLLABORATE: &str = "collaborate.settings";

pub const PROBLEMS: &str = "problems.settings";

pub const PLUGIN_PANELS: &str = "plugins.panels";

pub const KEY_BINDINGS: &str = "keys.bindings";
pub const STARTUP_PREFERENCE: &str = "general.startup";
pub const EXPERIMENTS: &str = "experiments.overrides";

pub const TELEMETRY_LEVEL: &str = "telemetry.level";
pub const UPDATES_CHECK: &str = "updates.check";
pub const UPDATES_DOWNLOAD: &str = "updates.download";
pub const SETUP_VERSION: &str = "setup.version";

pub const LOG_DETAIL: &str = "logging.detail";
pub const OUTPUT_ENGINE: &str = "output.engine";

pub const BAKE_QUALITIES: &[&str] = &["preview", "production"];
pub const EXPLORER_COMPONENTS: &[&str] = &["all", "selected", "off"];

const ACCENTS: &[&str] = &[
    "violet", "indigo", "blue", "cyan", "teal", "green", "lime", "amber", "orange", "red", "pink",
    "magenta",
];

pub const THEMES: &[&str] = &[
    "system", "ink", "graphite", "midnight", "paper", "contrast", "custom",
];
const STARTUP: &[&str] = &["home", "last"];
const DENSITIES: &[&str] = &["compact", "default", "roomy"];
const CORNERS: &[&str] = &["square", "default", "soft"];
const PANELS: &[&str] = &["ruled", "floating"];
const FONTS: &[&str] = &["plex", "system"];
const LABELS: &[&str] = &["mono", "sans"];
const VIEWPORT_BARS: &[&str] = &["glass", "solid"];
const LOG_DETAILS: &[&str] = &["normal", "verbose"];
const OUTPUT_ENGINE_LINES: &[&str] = &["off", "warnings", "all"];

const LAYOUT_LIMIT: usize = 64 * 1024;

pub enum Kind {
    Flag(bool),
    Number {
        default: f64,
        min: f64,
        max: f64,
        step: f64,
    },
    Choice {
        default: &'static str,
        choices: &'static [&'static str],
    },
    Layout,
}

const DEFAULTS: &[(&str, Kind)] = &[
    (AGENTS, Kind::Flag(true)),
    ("agents.follow", Kind::Flag(false)),
    ("general.autosave", Kind::Flag(true)),
    (
        "general.autosaveMinutes",
        Kind::Number {
            default: 5.0,
            min: 1.0,
            max: 60.0,
            step: 1.0,
        },
    ),
    (
        "tasks.workers",
        Kind::Number {
            default: 0.0,
            min: 0.0,
            max: 64.0,
            step: 1.0,
        },
    ),
    ("tasks.toasts", Kind::Flag(true)),
    (
        TELEMETRY_LEVEL,
        Kind::Number {
            default: 0.0,
            min: 0.0,
            max: 3.0,
            step: 1.0,
        },
    ),
    (
        SETUP_VERSION,
        Kind::Number {
            default: 0.0,
            min: 0.0,
            max: 1000.0,
            step: 1.0,
        },
    ),
    (UPDATES_CHECK, Kind::Flag(true)),
    (UPDATES_DOWNLOAD, Kind::Flag(false)),
    ("tasks.taskbar", Kind::Flag(true)),
    ("notifications.doNotDisturb", Kind::Flag(false)),
    ("general.splash", Kind::Flag(true)),
    (
        STARTUP_PREFERENCE,
        Kind::Choice {
            default: "home",
            choices: STARTUP,
        },
    ),
    (
        "general.saveHistory",
        Kind::Number {
            default: 10.0,
            min: 0.0,
            max: 50.0,
            step: 1.0,
        },
    ),
    (
        "appearance.accent",
        Kind::Choice {
            default: "violet",
            choices: ACCENTS,
        },
    ),
    (
        "appearance.scale",
        Kind::Number {
            default: 1.0,
            min: 0.75,
            max: 2.0,
            step: 0.05,
        },
    ),
    (
        "appearance.theme",
        Kind::Choice {
            default: "ink",
            choices: THEMES,
        },
    ),
    ("appearance.customTheme", Kind::Layout),
    (
        "appearance.font",
        Kind::Choice {
            default: "plex",
            choices: FONTS,
        },
    ),
    (
        "appearance.density",
        Kind::Choice {
            default: "default",
            choices: DENSITIES,
        },
    ),
    (
        "appearance.corners",
        Kind::Choice {
            default: "default",
            choices: CORNERS,
        },
    ),
    (
        "appearance.panels",
        Kind::Choice {
            default: "floating",
            choices: PANELS,
        },
    ),
    (
        "appearance.labels",
        Kind::Choice {
            default: "mono",
            choices: LABELS,
        },
    ),
    (
        "appearance.viewportBars",
        Kind::Choice {
            default: "glass",
            choices: VIEWPORT_BARS,
        },
    ),
    (
        PREFERENCE,
        Kind::Choice {
            default: "system",
            choices: LANGUAGE_CHOICES,
        },
    ),
    ("lighting.autoBake", Kind::Flag(false)),
    (
        "lighting.quality",
        Kind::Choice {
            default: "production",
            choices: BAKE_QUALITIES,
        },
    ),
    ("editor.grid", Kind::Flag(true)),
    ("editor.markers", Kind::Flag(true)),
    ("editor.guis", Kind::Flag(true)),
    ("editor.selectGroups", Kind::Flag(true)),
    ("editor.surfaceSnap", Kind::Flag(true)),
    ("editor.collisions", Kind::Flag(true)),
    ("editor.colliders", Kind::Flag(false)),
    ("editor.points", Kind::Flag(false)),
    ("editor.selectionHud", Kind::Flag(true)),
    ("editor.meshStats", Kind::Flag(true)),
    (
        "explorer.components",
        Kind::Choice {
            default: "all",
            choices: EXPLORER_COMPONENTS,
        },
    ),
    (
        "editor.snapMove",
        Kind::Number {
            default: 0.25,
            min: 0.0,
            max: 18.0,
            step: 0.01,
        },
    ),
    (
        "editor.snapRotate",
        Kind::Number {
            default: 15.0,
            min: 0.0,
            max: 180.0,
            step: 1.0,
        },
    ),
    (
        "editor.snapScale",
        Kind::Number {
            default: 0.05,
            min: 0.0,
            max: 18.0,
            step: 0.01,
        },
    ),
    (
        "camera.speed",
        Kind::Number {
            default: 6.72,
            min: 0.14,
            max: 1146.88,
            step: 1.0,
        },
    ),
    (
        "camera.turnRate",
        Kind::Number {
            default: 1.0,
            min: 0.1,
            max: 8.0,
            step: 0.05,
        },
    ),
    ("camera.invertY", Kind::Flag(false)),
    ("devices.network", Kind::Flag(false)),
    ("playtest.devTools", Kind::Flag(true)),
    ("playtest.stats", Kind::Flag(false)),
    ("playtest.devPanel", Kind::Flag(false)),
    (PLAYTEST_PREBUILD, Kind::Flag(true)),
    (PLAYTEST_RESTART_ON_EDIT, Kind::Flag(false)),
    (PLAYTEST_INSPECT, Kind::Flag(true)),
    (PLAYTEST_IN_VIEWPORT, Kind::Flag(true)),
    (
        "camera.boost",
        Kind::Number {
            default: 5.0,
            min: 1.0,
            max: 64.0,
            step: 0.5,
        },
    ),
    (
        "camera.crawl",
        Kind::Number {
            default: 0.2,
            min: 0.01,
            max: 1.0,
            step: 0.05,
        },
    ),
    ("camera.zoomToPointer", Kind::Flag(true)),
    (
        "camera.near",
        Kind::Number {
            default: 0.001,
            min: 0.001,
            max: 10.0,
            step: 0.001,
        },
    ),
    (
        "camera.far",
        Kind::Number {
            default: 0.0,
            min: 0.0,
            max: 100_000.0,
            step: 10.0,
        },
    ),
    (
        "camera.fov",
        Kind::Number {
            default: 50.0,
            min: 30.0,
            max: 100.0,
            step: 1.0,
        },
    ),
    (
        "script.fontSize",
        Kind::Number {
            default: 13.0,
            min: 9.0,
            max: 24.0,
            step: 1.0,
        },
    ),
    ("script.lineNumbers", Kind::Flag(true)),
    (
        "script.tabSize",
        Kind::Number {
            default: 4.0,
            min: 1.0,
            max: 8.0,
            step: 1.0,
        },
    ),
    ("script.insertSpaces", Kind::Flag(false)),
    ("script.autoClose", Kind::Flag(true)),
    ("script.autoEnd", Kind::Flag(true)),
    ("script.autoComplete", Kind::Flag(true)),
    ("script.indentGuides", Kind::Flag(true)),
    ("script.whitespace", Kind::Flag(false)),
    ("script.overview", Kind::Flag(true)),
    ("script.caretBlink", Kind::Flag(true)),
    ("script.tabMovesFocus", Kind::Flag(false)),
    ("script.smoothCaret", Kind::Flag(true)),
    ("script.matchBrackets", Kind::Flag(true)),
    ("script.highlightOccurrences", Kind::Flag(true)),
    ("script.formatOnSave", Kind::Flag(false)),
    ("script.inlayHints", Kind::Flag(false)),
    (
        "output.fontSize",
        Kind::Number {
            default: 12.0,
            min: 9.0,
            max: 20.0,
            step: 1.0,
        },
    ),
    (
        "output.maxLines",
        Kind::Number {
            default: 2000.0,
            min: 100.0,
            max: 20000.0,
            step: 100.0,
        },
    ),
    ("output.timestamps", Kind::Flag(false)),
    ("output.clearOnRun", Kind::Flag(false)),
    ("output.collapse", Kind::Flag(false)),
    ("output.showOutput", Kind::Flag(true)),
    ("output.showErrors", Kind::Flag(true)),
    ("output.showWarnings", Kind::Flag(true)),
    ("output.showStudio", Kind::Flag(true)),
    (
        OUTPUT_ENGINE,
        Kind::Choice {
            default: "warnings",
            choices: OUTPUT_ENGINE_LINES,
        },
    ),
    (
        LOG_DETAIL,
        Kind::Choice {
            default: "normal",
            choices: LOG_DETAILS,
        },
    ),
    ("assets.listView", Kind::Flag(false)),
    (
        "assets.tileSize",
        Kind::Number {
            default: 104.0,
            min: 72.0,
            max: 192.0,
            step: 1.0,
        },
    ),
    (LAYOUT, Kind::Layout),
    (SAVED_LAYOUTS, Kind::Layout),
    (SEARCH_RECENT, Kind::Layout),
    (TOOLS, Kind::Layout),
    (VIEWPORT, Kind::Layout),
    (PROFILER, Kind::Layout),
    (TERRAIN, Kind::Layout),
    (COLLABORATE, Kind::Layout),
    (PROBLEMS, Kind::Layout),
    (PLUGIN_PANELS, Kind::Layout),
    (KEY_BINDINGS, Kind::Layout),
    (EXPERIMENTS, Kind::Layout),
];

pub fn kinds() -> impl Iterator<Item = (&'static str, &'static Kind)> {
    DEFAULTS.iter().map(|(name, kind)| (*name, kind))
}

pub fn resolved() -> Map<String, Value> {
    cached(|cache| cache.resolved.clone())
}

pub fn experiment(id: &str) -> Option<String> {
    cached(|cache| {
        cache.resolved[EXPERIMENTS]
            .get(id)
            .and_then(Value::as_str)
            .map(str::to_owned)
    })
}

pub fn defaults() -> Map<String, Value> {
    resolved_from(&Map::new())
}

fn resolved_from(stored: &Map<String, Value>) -> Map<String, Value> {
    let mut settings = Map::new();
    for (name, kind) in DEFAULTS {
        settings.insert((*name).to_owned(), kind.resolve(stored.get(*name)));
    }
    settings
}

impl Kind {
    fn resolve(&self, stored: Option<&Value>) -> Value {
        match (self, stored) {
            (Self::Flag(_), Some(Value::Bool(stored))) => json!(stored),
            (Self::Flag(default), _) => json!(default),
            (Self::Number { min, max, .. }, Some(value)) if value.as_f64().is_some() => {
                json!(value.as_f64().expect("a number").clamp(*min, *max))
            }
            (Self::Number { default, .. }, _) => json!(default),
            (Self::Choice { choices, .. }, Some(Value::String(stored)))
                if choices.contains(&stored.as_str()) =>
            {
                json!(stored)
            }
            (Self::Choice { default, .. }, _) => json!(default),
            (Self::Layout, Some(value)) if Self::fits(value) => value.clone(),
            (Self::Layout, _) => Value::Null,
        }
    }

    fn fits(value: &Value) -> bool {
        value.is_object()
            && serde_json::to_string(value).is_ok_and(|text| text.len() <= LAYOUT_LIMIT)
    }

    fn accept(&self, value: &Value) -> Result<Value, &'static str> {
        match self {
            Self::Flag(_) => value
                .as_bool()
                .map(|value| json!(value))
                .ok_or("a true/false preference"),
            Self::Number { min, max, .. } => value
                .as_f64()
                .filter(|number| number.is_finite())
                .map(|number| json!(number.clamp(*min, *max)))
                .ok_or("a number"),
            Self::Choice { choices, .. } => value
                .as_str()
                .filter(|chosen| choices.contains(chosen))
                .map(|chosen| json!(chosen))
                .ok_or("a named-choice"),
            Self::Layout => Self::fits(value)
                .then(|| value.clone())
                .ok_or("a layout object (at most 64 KiB)"),
        }
    }
}

pub fn set(name: &str, value: &Value) -> Result<(), String> {
    let (name, value) = accepted(name, value)?;
    cached(|cache| {
        cache.flush();
        cache.stored.insert(name.to_owned(), value.clone());
        cache.resolved.insert(name.to_owned(), value);
        atomic_file::write_json_object(cache.path.clone(), &cache.stored);
    });
    Ok(())
}

pub fn set_deferred(name: &str, value: &Value) -> Result<(), String> {
    let (name, value) = accepted(name, value)?;
    cached(|cache| {
        if cache.resolved.get(name) == Some(&value) {
            return;
        }
        cache.stored.insert(name.to_owned(), value.clone());
        cache.resolved.insert(name.to_owned(), value);
        if let Some(path) = &cache.path {
            let writer = cache
                .writer
                .get_or_insert_with(|| PreferenceWriter::new(path.clone()));
            writer.queue(cache.stored.clone());
        }
    });
    Ok(())
}

pub fn flush() {
    CACHE.with(|cache| {
        if let Some(cache) = cache.borrow_mut().as_mut() {
            cache.flush();
        }
    });
}

fn accepted(name: &str, value: &Value) -> Result<(&'static str, Value), String> {
    let Some((name, kind)) = DEFAULTS.iter().find(|(known, _)| *known == name) else {
        return Err(tr!(
            "settings.general.name_not_studio_preference",
            name = name
        ));
    };
    match kind.accept(value) {
        Ok(value) => Ok((name, value)),
        Err(shape) => Err(tr!(
            "settings.general.name_shape_preference",
            name = name,
            shape = shape
        )),
    }
}

pub fn enabled(name: &str) -> bool {
    resolved().boolean(name).unwrap_or(true)
}

pub fn log_filter() -> Option<String> {
    (resolved().text(LOG_DETAIL) == Some("verbose")).then(asterune_log::filter::verbose_spec)
}

pub fn output_engine_lines() -> String {
    resolved()
        .text(OUTPUT_ENGINE)
        .unwrap_or("warnings")
        .to_owned()
}

pub fn agents_enabled() -> bool {
    enabled(AGENTS)
}

pub fn set_agents_enabled(enabled: bool) {
    let _ = set(AGENTS, &json!(enabled));
}

pub fn location() -> Option<PathBuf> {
    path()
}

fn path() -> Option<PathBuf> {
    if let Some(pinned) = pinned() {
        return Some(pinned);
    }
    if let Some(pinned) = asterune_env::STUDIO_SETTINGS_PATH.os() {
        let path = PathBuf::from(pinned);
        return (!path.as_os_str().is_empty()).then_some(path);
    }
    if cfg!(any(test, feature = "test-support")) {
        return None;
    }
    Some(config_root()?.join("studio.json"))
}

pub fn config_root() -> Option<PathBuf> {
    asterune_update::client::config_dir(&asterune_version::BUILD)
}

thread_local! {
    static PINNED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static CACHE: std::cell::RefCell<Option<PreferenceCache>> = const { std::cell::RefCell::new(None) };
}

pub fn pin_for_test(path: Option<PathBuf>) {
    flush();
    CACHE.with(|cache| *cache.borrow_mut() = None);
    PINNED.with(|pinned| *pinned.borrow_mut() = path);
}

fn pinned() -> Option<PathBuf> {
    PINNED.with(|pinned| pinned.borrow().clone())
}

struct PreferenceCache {
    path: Option<PathBuf>,
    stored: Map<String, Value>,
    resolved: Map<String, Value>,
    writer: Option<PreferenceWriter>,
}

impl PreferenceCache {
    fn flush(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.finish();
        }
    }
}

fn cached<R>(read: impl FnOnce(&mut PreferenceCache) -> R) -> R {
    let path = path();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_none_or(|cached| cached.path != path) {
            if let Some(previous) = cache.as_mut() {
                previous.flush();
            }
            let stored = atomic_file::read_json_object(path.clone());
            *cache = Some(PreferenceCache {
                path,
                resolved: resolved_from(&stored),
                stored,
                writer: None,
            });
        }
        read(cache.as_mut().expect("initialized preferences"))
    })
}

struct PreferenceWriter {
    path: PathBuf,
    pending: Arc<Mutex<Option<Map<String, Value>>>>,
    wake: mpsc::SyncSender<()>,
    threads: Vec<asterune_platform::thread::JoinHandle<()>>,
}

fn write_pending(path: &Path, pending: &Mutex<Option<Map<String, Value>>>) {
    let store = pending.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(store) = store {
        atomic_file::write_json_object(Some(path.to_path_buf()), &store);
    }
}

impl PreferenceWriter {
    fn new(path: PathBuf) -> Self {
        let pending = Arc::new(Mutex::new(None));
        let (wake, receiver) = mpsc::sync_channel(1);
        let threads = asterune_platform::thread::serve("studio-preferences", 1, receiver, {
            let (path, pending) = (path.clone(), Arc::clone(&pending));
            move |()| {
                write_pending(&path, &pending);
                true
            }
        });
        Self {
            path,
            pending,
            wake,
            threads,
        }
    }

    fn queue(&self, store: Map<String, Value>) {
        *self.pending.lock().unwrap_or_else(|p| p.into_inner()) = Some(store);
        let _ = self.wake.try_send(());
    }

    fn finish(self) {
        drop(self.wake);
        for thread in self.threads {
            let _ = thread.join();
        }
        write_pending(&self.path, &self.pending);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_preferences_apply_immediately_and_flush_latest_snapshot() {
        let path = asterune_testkit::scratch_path("deferred-prefs").with_extension("json");
        let _ = asterune_platform::fs::remove_file(&path);
        pin_for_test(Some(path.clone()));
        for index in 0..100 {
            set_deferred("editor.grid", &json!(index % 2 == 0)).unwrap();
            set_deferred("camera.speed", &json!(10 + index % 5)).unwrap();
        }
        assert_eq!(resolved()["editor.grid"], json!(false));
        assert_eq!(resolved()["camera.speed"], json!(14.0));
        flush();
        let written = crate::atomic_file::read_json_object(Some(path.clone()));
        assert_eq!(written["editor.grid"], json!(false));
        assert_eq!(written["camera.speed"], json!(14.0));
        pin_for_test(None);
        let _ = asterune_platform::fs::remove_file(path);
    }

    #[test]
    fn flush_retires_writer_and_allows_later_writes() {
        let path = asterune_testkit::scratch_path("flush-prefs").with_extension("json");
        pin_for_test(Some(path.clone()));
        for grid in [false, true] {
            set_deferred("editor.grid", &json!(grid)).unwrap();
            flush();
            assert!(cached(|cache| cache.writer.is_none()));
            assert_eq!(
                atomic_file::read_json_object(Some(path.clone()))["editor.grid"],
                grid
            );
        }
        pin_for_test(None);
        asterune_platform::fs::remove_file(path).unwrap();
    }

    #[test]
    fn synchronous_write_and_shutdown_drain_deferred_preferences() {
        let path = asterune_testkit::scratch_path("drain-prefs").with_extension("json");
        let _ = asterune_platform::fs::remove_file(&path);
        pin_for_test(Some(path.clone()));
        set_deferred("editor.grid", &json!(false)).unwrap();
        set("editor.grid", &json!(true)).unwrap();
        assert_eq!(
            crate::atomic_file::read_json_object(Some(path.clone()))["editor.grid"],
            json!(true)
        );
        set_deferred("camera.invertY", &json!(true)).unwrap();
        pin_for_test(None);
        assert_eq!(
            crate::atomic_file::read_json_object(Some(path.clone()))["camera.invertY"],
            json!(true)
        );
        assert_eq!(
            resolved()["camera.invertY"],
            json!(false),
            "a new path has its own cache"
        );
        let _ = asterune_platform::fs::remove_file(path);
    }

    #[test]
    fn preference_read_and_invalid_ignored() {
        let path = asterune_testkit::scratch_path("studio-prefs").with_extension("json");
        let _ = asterune_platform::fs::remove_file(&path);
        assert_eq!(
            resolved_from(&crate::atomic_file::read_json_object(Some(path.clone())))[AGENTS],
            json!(true),
            "no file at all is every default"
        );

        let mut store = Map::new();
        store.insert(AGENTS.to_owned(), json!(false));
        store.insert("editor.grid".to_owned(), json!("yes, please"));
        store.insert("editor.somethingElse".to_owned(), json!(true));
        store.insert("camera.turnRate".to_owned(), json!(500));
        crate::atomic_file::write_json_object(Some(path.clone()), &store);
        let settings = resolved_from(&crate::atomic_file::read_json_object(Some(path.clone())));
        assert_eq!(settings[AGENTS], json!(false), "what was stored");
        assert_eq!(
            settings["editor.grid"],
            json!(true),
            "a value of the wrong type is the default instead"
        );
        assert_eq!(
            settings["camera.turnRate"],
            json!(8.0),
            "and a number past the end of its range is that end"
        );
        assert!(
            !settings.contains_key("editor.somethingElse"),
            "and a preference nobody declared is not one: {settings:?}"
        );

        asterune_platform::fs::write(&path, "{ this is not json").unwrap();
        assert_eq!(
            resolved_from(&crate::atomic_file::read_json_object(Some(path.clone()))).len(),
            DEFAULTS.len(),
            "an unreadable file is an editor with ordinary behaviour"
        );
        let _ = asterune_platform::fs::remove_file(&path);
    }

    #[test]
    fn layout_preference_accepts_bounded_objects() {
        let layout = json!({ "version": 1, "root": { "kind": "document" }, "floating": [] });
        assert_eq!(
            accepted(LAYOUT, &layout).unwrap().1,
            layout,
            "layout object must be preserved"
        );
        assert!(
            accepted(LAYOUT, &json!("left")).is_err(),
            "string layout must be rejected"
        );
        assert!(
            accepted(LAYOUT, &json!([1, 2])).is_err(),
            "array layout must be rejected"
        );
        let huge = json!({ "root": "x".repeat(LAYOUT_LIMIT + 1) });
        assert!(
            accepted(LAYOUT, &huge).is_err(),
            "oversized layout must be rejected"
        );

        let mut store = Map::new();
        assert_eq!(
            resolved_from(&store)[LAYOUT],
            Value::Null,
            "missing layout must resolve to null"
        );
        store.insert(LAYOUT.to_owned(), json!(7));
        assert_eq!(
            resolved_from(&store)[LAYOUT],
            Value::Null,
            "invalid stored layout must resolve to null"
        );
        store.insert(LAYOUT.to_owned(), layout.clone());
        assert_eq!(resolved_from(&store)[LAYOUT], layout);
    }

    #[test]
    fn undeclared_preference_write_rejected() {
        assert!(accepted(AGENTS, &json!(true)).is_ok());
        assert!(accepted("editor.grid", &json!(false)).is_ok());
        assert!(accepted("editor.grid", &json!("off")).is_err());
        assert!(accepted("camera.speed", &json!(true)).is_err());
        assert!(accepted("mcp.port", &json!(true)).is_err());
        assert!(accepted("appearance.accent", &json!("teal")).is_ok());
        assert!(
            accepted("appearance.accent", &json!("chartreuse")).is_err(),
            "a choice is one of its names"
        );
        assert_eq!(
            resolved_from(&Map::from_iter([(
                "appearance.accent".to_owned(),
                json!("plaid")
            )]))["appearance.accent"],
            json!("violet"),
            "and a stored name it does not know is the default"
        );
        assert_eq!(
            accepted("camera.crawl", &json!(0.0)).unwrap().1,
            json!(0.01),
            "a number is clamped rather than refused: the page's slider and the \
             camera's range are two lists that can drift"
        );
    }
}
