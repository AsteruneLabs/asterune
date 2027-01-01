#![recursion_limit = "512"]

pub(crate) use asterune_studio_services::atomic_file;
pub(crate) use asterune_studio_services::code;
pub(crate) use asterune_studio_services::core_scripts;
mod devices;
mod dialog;
pub use asterune_studio_services::doctor;
pub(crate) use asterune_studio_services::document;
pub mod export;
pub mod home;
mod host;
pub use asterune_studio_services::i18n;
mod insert;
mod inspector;
pub use asterune_studio_services::library;
pub mod logging;
pub use asterune_studio_services::mcp;
pub(crate) use asterune_studio_services::scenes;
mod playtest;
pub const PLAY_SCENE_FLAG: &str = "--place";

pub(crate) const UNTRUSTED_FLAG: &str = "--untrusted";
pub use asterune_studio_services::plugins;
use asterune_studio_services::profiler;
pub use asterune_studio_services::project;
pub mod session;
pub use asterune_studio_services::settings;
pub mod cli;
pub mod collaborate;
mod collaborate_contract;
pub mod splash;
mod studio_assets;
mod updates_contract;
#[cfg(target_family = "wasm")]
pub mod web;
pub use asterune_studio_services::git;
pub use asterune_studio_services::sdk_upgrade;
pub use asterune_studio_services::tasks;
pub use asterune_studio_services::telemetry;
pub use asterune_studio_services::updates;
#[cfg(test)]
mod astra_gate;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
pub use asterune_studio_services::workspace;

pub fn compress_textures() {
    if let Some(encoder) = asterune_texture::BC7_ENCODER {
        asterune_engine::set_texture_encoder(encoder);
    }
}

pub use asterune_studio_services::lighting::{HeadlessBake, HeadlessBakeReport};
pub use asterune_studio_services::plugins::testing::{
    TestOptions, TestOutcome, TestReport, TestResult,
};
pub use document::animation::{
    AnimationEdit, PosePath, PoseValue, TIME_EPSILON, mirrored_name, recorded_parent,
};
pub use document::{HistoryEntry, ScriptProperty, StudioDocument, TransformProperty};
pub use export::{ExportOutcome, ExportRequest, ExportTarget, Templates, export};
pub use host::headless_bake::bake_without_window;
pub use host::plugin_testing::run_plugin_tests;
pub use host::{
    StudioHost, run as run_astra_shell, run_window as run_studio_window, run_with_mcp,
    shell_config, window as studio_window,
};
pub use inspector::{CreatableClass, creatable_classes};
pub use project::{
    ApplicationSettings, PREVIEW_LIMIT, Preview, PreviewPart, ProjectManifest, StudioProject,
    preview_of, scene_preview, shared_roots,
};
pub use scenes::{
    LoadPoll, LoadProgress, OpenScenes, SceneLoad, SceneSpec, Switch, create_game_scene,
    key_from_name, pack_open_game, pack_open_game_authored, pack_open_game_local, set_start_scene,
};

pub use asterune_studio_services::VERSION;
