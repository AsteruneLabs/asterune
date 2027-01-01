use asterune_platform::time::Instant;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::ScriptHost;
use asterune_game_core::WorldRef;
use asterune_game_core::providers::Providers;
use asterune_game_protocol::SchemaManifest;
use asterune_game_protocol::replication::SharedStringDictionary;
use glam::Vec3;
pub(in crate::app) use sections::{EditedGeometry, FarMesh, IdMap, SettledPart};
use winit::window::Window;

use crate::app::asset_loader::AssetLoader;
use crate::app::core_ui::CoreUi;
use crate::app::gamepads::Gamepads;
use crate::app::performance::PerformanceMonitor;
use crate::app::presentation::lod_sync::PartLods;
use crate::app::presentation::ribbon_sync::{ParticleTextureIds, TrailHistory};
use crate::app::presentation::scene_sync::WATER_LOD_TIERS;
use crate::app::profile_stream::ClientProfile;
use crate::app::scripted_input::ScriptedInput;
use crate::app::state::frame_gui::WorldViewState;
use crate::app::state::input::PointerMotion;
use crate::app::static_batch::{PartRenderCache, StaticPartSignature};
use crate::app::{CachedGeometry, CachedTexture, window_chrome};
use crate::camera::ViewCamera;
use crate::gui_host::{GuiRouter, SystemClipboard};
use crate::network::NetworkClient;
#[cfg(feature = "render-terrain")]
use crate::render::TerrainScene;
use crate::render::{Geometry, Gfx, GpuMesh, WorldRenderBundle};
use crate::settings::ClientSettings;

#[derive(Clone)]
pub(in crate::app) struct RejoinPlan {
    address: String,
    join: crate::JoinToken,
    join_payload: asterune_game_protocol::RemoteValue,
    timing: crate::network::Timing,
}

macro_rules! gui_frame {
    ($state:expr) => {
        crate::gui_host::GuiFrame {
            world: &$state.world,
            script: $state.script.as_ref(),
            viewport: $state.gfx.gui_viewport(),
            inset: $state
                .script
                .as_ref()
                .map_or((0.0, 0.0, 0.0, 0.0), crate::ScriptHost::gui_inset),
            window: Some(&$state.window),
            cursor_locked: $state.controls.cursor_locked,
            clipboard: Some(&$state.clipboard),
        }
    };
}

pub(super) struct EngineState {
    pub(super) window: Arc<Window>,
    pub(super) placement: Option<super::window_placement::PlacementMemory>,
    pub(super) system_options: crate::config::SystemOptions,
    pub(super) dropped_files: Vec<std::path::PathBuf>,
    pub(super) later_window_images: Vec<(asterune_game_core::world::WindowRequest, u64)>,
    pub(super) theme_watch: window_chrome::ThemeWatch,
    pub(super) xr: sections::Xr,
    pub(super) gfx: Gfx,
    pub(super) headless: bool,
    window_focused: bool,
    pub(super) suspended: bool,
    settings: ClientSettings,
    performance: PerformanceMonitor,
    profile: ClientProfile,
    pub(super) clock: sections::Clock,

    pub(super) world: WorldRef,
    pub(super) script: Option<ScriptHost>,
    pub(super) services: Providers,
    pub(super) session: sections::Session,
    pub(super) network: Option<NetworkClient>,
    pub(super) net_sync: sections::NetSync,
    pub(super) asset_loader: AssetLoader,

    pub(super) local_player_id: i64,
    pub(super) local_username: String,
    pub(super) controlled_prediction: Option<asterune_game_core::world::PredictionClient>,
    pub(super) prediction_clock: f32,
    pub(super) predicted_from: Option<asterune_game_core::instance::object::Pose>,
    pub(super) camera: ViewCamera,

    pub(super) controls: sections::Controls,
    pub(super) gamepads: Gamepads,
    pub(super) gui: GuiRouter,
    #[cfg(desktop)]
    pub(super) screen_reader: Option<crate::screen_reader::ScreenReader>,
    pub(super) core_ui: CoreUi,
    clipboard: SystemClipboard,

    pub(super) primitives: sections::Primitives,
    pub(super) parts_view: sections::PartsView,
    pub(super) custom_meshes: sections::CustomMeshes,
    pub(super) imported: sections::ImportedMeshes,
    pub(super) decals: sections::Decals,
    pub(super) effects: sections::Effects,
    pub(super) scenery: sections::Scenery,
    #[cfg(feature = "render-terrain")]
    pub(super) terrain_scene: TerrainScene,
    pub(super) replicated_lights: Vec<u64>,
    world_view_state: WorldViewState,
    world_layer_occlusion: RefCell<HashMap<u64, (u64, bool)>>,
    shader_reload: shader_reload::ShaderReload,
    live_settings: Option<asterune_game_core::live_settings::SessionChannel>,
    #[cfg(feature = "audio")]
    pub(super) sound: sections::Sound,
    pub(super) video: sections::Videos,

    pub(super) automation: sections::Automation,
    pub(super) dev: super::dev_tools::DevRuntime,
    pub(crate) inspector: super::inspector::Inspector,
    pub(crate) embedded: Option<super::embedded::Embedded>,
}

mod frame;
mod frame_camera;
mod frame_gui;
mod frame_render;
mod frame_scene;
mod frame_stats;
mod input;
pub(super) mod place_change;
mod pointer;
mod sections;
mod shader_reload;

pub(super) mod setup;
#[cfg(feature = "audio")]
pub(super) mod sound_sync;
pub(super) mod touch;
pub(super) mod video_sync;

impl Drop for EngineState {
    fn drop(&mut self) {
        self.stop_vr();
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LocalJoin {
    pub frame: u64,
    pub after: Option<Instant>,
}

impl LocalJoin {
    pub const WARM_UP: asterune_platform::time::Duration =
        asterune_platform::time::Duration::from_millis(1500);
    pub const MIN_FRAMES: u64 = 2;

    pub(crate) fn after_warm_up(frame_index: u64) -> Self {
        Self {
            frame: frame_index + Self::MIN_FRAMES,
            after: Some(Instant::now() + Self::WARM_UP),
        }
    }

    pub(crate) fn at_frame(frame: u64) -> Self {
        Self { frame, after: None }
    }

    pub(crate) fn due(&self, frame_index: u64, now: Instant) -> bool {
        frame_index >= self.frame && self.after.is_none_or(|after| now >= after)
    }
}

macro_rules! drawn_terrain {
    ($state:expr) => {{
        #[cfg(feature = "render-terrain")]
        {
            Some(&$state.terrain_scene)
        }
        #[cfg(not(feature = "render-terrain"))]
        {
            None::<&crate::render::TerrainScene>
        }
    }};
}
pub(super) use drawn_terrain;

#[cfg(test)]
mod local_join_tests {
    use asterune_platform::time::{Duration, Instant};

    use super::LocalJoin;

    #[test]
    fn warmup_uses_elapsed_time() {
        let join = LocalJoin::after_warm_up(10);
        let now = Instant::now();
        assert!(!join.due(11, now), "the server's scripts run first");
        assert!(!join.due(500, now), "frames alone don't end the warm-up");
        assert!(join.due(12, now + LocalJoin::WARM_UP + Duration::from_millis(1)));

        let exact = LocalJoin::at_frame(90);
        assert!(!exact.due(89, now + Duration::from_secs(60)));
        assert!(exact.due(90, now));
    }
}
