mod access;
mod analysis;
mod api_dump;
mod asset_preload;
mod bindings;
mod bytecode_cache;
mod camera_behaviours;
mod characters;
pub mod compiled;
pub(crate) mod components;
pub(crate) mod console;
mod constraints;
pub(crate) mod context;
pub mod debugger;
pub mod gamepads;
mod gui_instances;
mod host;
mod host_bridge;
mod http;
mod input;
mod input_actions;
mod instances;
#[doc(hidden)]
pub use self::instances::tree_field_scopes;
mod mouse;
mod objects;
mod packages;
mod parallel;

mod native_modules;
mod script_identity;
mod services;
mod signals;
mod system;
pub mod systems;
mod task_library;
mod values;
pub(crate) mod view_members;

mod service_requests;

#[cfg(feature = "dev-tools")]
pub(crate) mod dev_tools;

#[cfg(test)]
mod tests;

pub use analysis::{ScriptSyntaxDiagnostic, analyze_script_source};
pub use packages::{IMPLICIT as ASTERUNE_PACKAGES, install_asterune_packages};

pub use self::api_dump::build::dump;
pub use self::api_dump::signatures::reference_class;
pub use self::api_dump::types::serialize_surface;
use self::host::setup::script_stdio_echo;
pub use self::host::setup::{
    LogRecord, ScriptHost, ScriptLog, ScriptLogLevel, set_script_stdio_echo,
};
pub use self::host_bridge::{
    DocumentGhost, DocumentPath, DocumentScene, DocumentTerrain, DocumentTransform, HostBridge,
    HostFailure, LightingBakeEvent, LightingBakePace, LightingBakeTicket, LightingStatus, PlayView,
};
use self::instances::tree::instance_value;
pub use self::services::history::HistoryBackend;
pub use self::services::testing::{TestFailure, TestReport};

pub struct HeadlessHost<'a>(pub &'a ScriptHost);

impl crate::schedule::FrameHost for HeadlessHost<'_> {
    fn scripts(&self) -> Option<&dyn crate::schedule::ScriptRuntime> {
        Some(self.0)
    }

    fn world(&self) -> &crate::WorldRef {
        self.0.world_ref()
    }

    fn run(&mut self, system: crate::schedule::HostSystem, frame: &mut crate::schedule::Frame) {
        if system == crate::schedule::HostSystem::CameraBrain {
            let mut world = self.0.world_ref().borrow_mut();
            let player = world.local_player_id();
            world.step_camera_brain(frame.dt(), player);
            world.step_tracked_poses();
        }
    }
}
