pub use asterune_runtime::*;

#[cfg(feature = "navigation")]
extern crate asterune_navigation as _;

#[cfg(feature = "models")]
extern crate asterune_models as _;

#[cfg(feature = "models")]
pub mod instance {
    pub use asterune_models::model_import;
    pub use asterune_runtime::instance::*;
}

#[cfg(feature = "foliage")]
extern crate asterune_foliage as _;

#[cfg(feature = "terrain")]
extern crate asterune_terrain as _;
#[cfg(feature = "terrain")]
pub use asterune_terrain as terrain;

#[cfg(feature = "physics")]
extern crate asterune_physics as _;

#[cfg(feature = "ui")]
extern crate asterune_text as _;
#[cfg(feature = "ui")]
pub use asterune_text as text_metrics;

#[cfg(feature = "astra")]
pub use asterune_scripting::scripting;
#[cfg(feature = "astra")]
extern crate asterune_scripting as _;
#[cfg(feature = "astra")]
pub use scripting::{
    DocumentGhost, DocumentPath, DocumentScene, DocumentTerrain, DocumentTransform, HistoryBackend,
    HostBridge, HostFailure, LightingBakeEvent, LightingBakePace, LightingBakeTicket,
    LightingStatus, LogRecord, PlayView, ScriptHost, ScriptLog, ScriptLogLevel,
    ScriptSyntaxDiagnostic, TestFailure, TestReport, analyze_script_source,
};

pub mod simulation_trace;
pub use simulation_trace::SimulationScenario;
#[cfg(feature = "astra")]
pub use simulation_trace::{DistributedTrace, EntityReplicaReport};

pub mod reflection {
    pub use asterune_runtime::reflection::*;
    #[cfg(feature = "astra")]
    pub use asterune_scripting::scripting::reference_class;
}

#[cfg(feature = "audio")]
inventory::submit! { asterune_runtime::modules::LinkedModule::Audio }

#[cfg(feature = "animation")]
inventory::submit! { asterune_runtime::modules::LinkedModule::Animation }

#[cfg(feature = "dev-tools")]
inventory::submit! { asterune_runtime::modules::LinkedModule::DevTools }
