pub const MANIFEST_FILE: &str = "asterune.json";

pub mod content;
pub mod licenses;
pub mod modules;
pub mod native;
pub mod presets;
pub mod receipt;
pub mod runtime;
pub mod templates;

pub use modules::{Group, Module};
pub use presets::Preset;
pub use receipt::{Explanation, Reason, Receipt};
pub use runtime::{Language, ModuleEdits, Problem, Runtime, Target, TargetRuntime};
