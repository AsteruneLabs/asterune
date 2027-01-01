use std::path::PathBuf;

use asterune_telemetry::schema::{End, Language, Product, Surface};
use asterune_telemetry::{Config, Level};

use crate::settings;

pub const SETUP_VERSION: f64 = 1.0;

pub fn level() -> Level {
    Level::from_number(
        settings::resolved()
            .get(settings::TELEMETRY_LEVEL)
            .and_then(|value| value.as_f64())
            .unwrap_or_default()
            .round() as i64,
    )
}

pub fn directory() -> Option<PathBuf> {
    Some(crate::session::state_directory()?.join("telemetry"))
}

pub fn setup_needed() -> bool {
    settings::location().is_some()
        && settings::resolved()
            .get(settings::SETUP_VERSION)
            .and_then(|value| value.as_f64())
            .unwrap_or_default()
            < SETUP_VERSION
}

pub fn start(surface: Surface, logs: Option<PathBuf>) {
    let Some(directory) = directory() else {
        return;
    };
    asterune_telemetry::start(Config {
        surface,
        product: Product {
            name: "studio".to_owned(),
            version: crate::VERSION.to_owned(),
            commit: asterune_version::COMMIT.to_owned(),
            profile: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
            .to_owned(),
            channel: Some(asterune_version::BUILD.channel.id().to_owned()),
        },
        directory,
        logs,
        level: level(),
        endpoint: None,
    });
    asterune_game_core::scripting::debugger::around_pauses(|pause| {
        asterune_telemetry::waiting(pause)
    });
}

pub fn apply() {
    asterune_telemetry::set_level(level());
}

pub fn note_project(root: &std::path::Path) {
    let language =
        asterune_platform::fs::read(root.join(asterune_game_core::layout::MANIFEST_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|manifest| manifest["runtime"]["language"].as_str().map(str::to_owned));
    asterune_telemetry::set_language(match language.as_deref() {
        Some("rust") => Language::Rust,
        _ => Language::Astra,
    });
}

pub fn finish() {
    asterune_telemetry::finish(End::Clean);
}
