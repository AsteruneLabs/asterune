#![recursion_limit = "512"]

#[doc(hidden)]
pub mod atomic_file;
pub mod cli;
#[doc(hidden)]
pub mod code;
#[doc(hidden)]
pub mod core_scripts;
pub mod doctor;
#[doc(hidden)]
pub mod document;
pub mod export;
pub mod git;
pub mod i18n;
pub mod library;
pub mod lighting;
pub mod mcp;
pub mod plugins;
pub mod profiler;
pub mod project;
#[doc(hidden)]
#[path = "host/reference_check.rs"]
pub mod reference_check;
#[doc(hidden)]
pub mod scenes;
pub mod sdk_upgrade;
pub mod session;
pub mod settings;
pub mod tasks;
pub mod telemetry;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
pub mod text_merge;
pub mod updates;
pub mod workspace;

pub use document::{ScriptProperty, StudioDocument, TransformProperty};
pub use export::{ExportRequest, ExportTarget, Templates};
pub use project::{ApplicationSettings, StudioProject};
pub use scenes::OpenScenes;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
