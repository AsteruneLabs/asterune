#[cfg(feature = "audio")]
use asterune_audio::routing::{GroupSettings, StreamBuffer};
use asterune_game_core::game::GameBundle;
use asterune_game_core::instance::{BuildIdHasher, RenderVertex};
use asterune_game_core::schedule::SystemTimings;
use asterune_game_core::world::replica::ReplicaMirror;

use super::*;
use crate::app::presentation::preloads::Preloads;
use crate::app::presentation::surface_sync::SurfaceMapCache;
use crate::app::vr_sim::{SimPanel, VrSimulator};
use crate::camera::{BenchCamera, LodWalk};
use crate::render::{GpuSkinning, MeshLods, ParticleBatcher, SkinnedMesh};

pub(in crate::app) type IdMap<V> = HashMap<u64, V, BuildIdHasher>;

#[derive(Default)]
pub(in crate::app) struct NetSync {
    pub(in crate::app) replica_mirror: ReplicaMirror,
    pub(in crate::app) delivery: crate::app::networking::delivery::Staging,
    pub(in crate::app) owned_physics_sequence: u32,
    pub(in crate::app) owned_physics_rounds: u64,
    pub(in crate::app) owned_physics_sent:
        HashMap<u64, asterune_game_protocol::replication::MotionDelta>,
    pub(in crate::app) motion_inbox: asterune_game_core::world::MotionInbox,
    pub(in crate::app) schema: Option<SchemaManifest>,
    pub(in crate::app) inbound_invocations: IdMap<u64>,
    pub(in crate::app) shared_strings: SharedStringDictionary,
    pub(in crate::app) outbound_shared_strings: SharedStringDictionary,
    pub(in crate::app) send_accumulator: f32,
    pub(in crate::app) hover_sent: Option<u64>,
    pub(in crate::app) hover_wait: f32,
    pub(in crate::app) replicated: bool,
    pub(in crate::app) waiting_water: Vec<(u64, std::sync::Arc<[u8]>)>,
    pub(in crate::app) blobs: crate::app::networking::blobs::BlobGate,
}

#[cfg(feature = "audio")]
pub(in crate::app) struct Sound {
    pub(in crate::app) mixer: asterune_audio::AudioEngine,
    pub(in crate::app) generations: IdMap<(u64, u64, u64, u64)>,
    pub(in crate::app) groups: Vec<GroupSettings>,
    pub(in crate::app) streams: HashMap<usize, std::sync::Arc<StreamBuffer>>,
    pub(in crate::app) water: crate::water_sounds::WaterSounds,
}

#[derive(Default)]
pub(in crate::app) struct Videos {
    pub(in crate::app) players: IdMap<super::video_sync::VideoEntry>,
}

pub(in crate::app) struct Primitives {
    pub(in crate::app) cube: Rc<Geometry>,
    pub(in crate::app) ball: Rc<Geometry>,
    pub(in crate::app) ball_lods: [Rc<Geometry>; 2],
    pub(in crate::app) cylinder: Rc<Geometry>,
    pub(in crate::app) wedge: Rc<Geometry>,
    pub(in crate::app) corner_wedge: Rc<Geometry>,
    pub(in crate::app) blocks: RefCell<HashMap<[u8; 3], Rc<Geometry>>>,
    pub(in crate::app) trusses: RefCell<HashMap<[i32; 3], Rc<Geometry>>>,
    pub(in crate::app) prism: Rc<Geometry>,
    pub(in crate::app) pyramid: Rc<Geometry>,
    pub(in crate::app) ramp: Rc<Geometry>,
    pub(in crate::app) inverted_ramp: Rc<Geometry>,
    pub(in crate::app) water: [Rc<Geometry>; WATER_LOD_TIERS.len()],
}

#[derive(Default)]
pub(in crate::app) struct CustomMeshes {
    pub(in crate::app) meshes: IdMap<GpuMesh>,
    pub(in crate::app) sources: IdMap<(String, String, bool)>,
    pub(in crate::app) geometries: HashMap<String, CachedGeometry>,
}

pub(in crate::app) struct ImportedMeshes {
    pub(in crate::app) meshes: IdMap<GpuMesh>,
    pub(in crate::app) sources: IdMap<(u64, String, bool, u64)>,
    pub(in crate::app) geometries: IdMap<Rc<MeshLods>>,
    pub(in crate::app) parked: IdMap<(Rc<MeshLods>, u64)>,
    pub(in crate::app) posed: HashMap<u64, (Rc<Geometry>, u64, std::sync::Arc<Vec<RenderVertex>>)>,
    pub(in crate::app) skinning: Option<GpuSkinning>,
    pub(in crate::app) skinned: IdMap<SkinnedMesh>,
    pub(in crate::app) skin_sources: HashMap<u64, Rc<wgpu::Buffer>>,
    pub(in crate::app) edited: IdMap<EditedGeometry>,
    pub(in crate::app) lightmapped: HashMap<usize, Rc<Geometry>>,
    pub(in crate::app) lightmaps: usize,
    pub(in crate::app) far: IdMap<FarMesh>,
    pub(in crate::app) lod_workers: Option<Option<crate::app::lod_workers::LodWorkers>>,
    pub(in crate::app) lods_building: HashSet<u64>,
    pub(in crate::app) settled: Vec<SettledPart>,
}

#[derive(Clone, Copy, Default)]
pub(in crate::app) struct SettledPart {
    pub(in crate::app) id: u64,
    pub(in crate::app) revision: u64,
    pub(in crate::app) center: glam::Vec3,
    pub(in crate::app) reach: (f32, f32),
    pub(in crate::app) stationary: bool,
}

pub(in crate::app) struct FarMesh {
    pub(in crate::app) mesh: GpuMesh,
    pub(in crate::app) revision: u64,
    pub(in crate::app) settled: bool,
}

pub(in crate::app) struct EditedGeometry {
    pub(in crate::app) geometry: Rc<Geometry>,
    pub(in crate::app) topology: u64,
    pub(in crate::app) key: u64,
    pub(in crate::app) stable: u32,
}

#[derive(Default)]
pub(in crate::app) struct Decals {
    pub(in crate::app) geometries: HashMap<(u8, u8), Rc<Geometry>>,
    pub(in crate::app) textures: HashMap<String, CachedTexture>,
    pub(in crate::app) meshes: IdMap<GpuMesh>,
    pub(in crate::app) sources: IdMap<String>,
}

pub(in crate::app) struct Effects {
    #[cfg(feature = "particles")]
    pub(in crate::app) sim: crate::particle_sim::ParticleSim,
    #[cfg(feature = "render-water")]
    pub(in crate::app) wakes: crate::water_wakes::WaterWakes,
    pub(in crate::app) batcher: ParticleBatcher,
    pub(in crate::app) custom_texture_keys: HashSet<u32>,
    pub(in crate::app) particle_mesh_keys: HashSet<u32>,
    pub(in crate::app) texture_ids: ParticleTextureIds,
    pub(in crate::app) trails: IdMap<TrailHistory>,
    pub(in crate::app) ribbon_clock: f32,
}

#[derive(Default)]
pub(in crate::app) struct Scenery {
    pub(in crate::app) resources: super::frame_scene::resources::SceneResources,
    pub(in crate::app) lighting: super::frame_scene::lighting::SceneLighting,
    pub(in crate::app) bakes: super::frame_scene::lighting::RuntimeBakes,
    pub(in crate::app) sky: crate::app::sky::SkyState,
    pub(in crate::app) grading_source: Option<String>,
    pub(in crate::app) grading_loaded: bool,
    #[cfg(feature = "render-atmosphere")]
    pub(in crate::app) fog_textures: crate::fog_textures::FogDensityTextures,
}

pub(in crate::app) struct Automation {
    pub(in crate::app) gui_trace_frames: Option<u64>,
    pub(in crate::app) shutdown_after: Option<Instant>,
    pub(in crate::app) scripted_input: Vec<ScriptedInput>,
    pub(in crate::app) scripted_input_next: usize,
    pub(in crate::app) capture_hide_ui: bool,
    pub(in crate::app) capture_hide_screen_ui: bool,
    pub(in crate::app) capture_hide_core_ui: bool,
    pub(in crate::app) capture_hide_avatar: bool,
    pub(in crate::app) bench_camera: Option<BenchCamera>,
    pub(in crate::app) lod_walk: Option<LodWalk>,
    pub(in crate::app) bench_bounds: Option<(Vec3, Vec3)>,
}

pub(in crate::app) struct Controls {
    pub(in crate::app) cursor_locked: bool,
    pub(in crate::app) pointer: PointerMotion,
    pub(in crate::app) modifiers: winit::keyboard::ModifiersState,
    pub(in crate::app) touches: touch::Touches,
    pub(in crate::app) emulated_finger_down: bool,
    pub(in crate::app) emulated_finger_at: (f32, f32),
    pub(in crate::app) held_turning: bool,
    pub(in crate::app) held_locked: bool,
    pub(in crate::app) keyboard_cover: (u32, (u32, u32)),
}

pub(in crate::app) struct Xr {
    #[cfg(openxr)]
    pub(in crate::app) headset: Option<crate::app::vr::VrRuntime>,
    pub(in crate::app) sim: Option<VrSimulator>,
    pub(in crate::app) sim_panel: Option<SimPanel>,
    #[cfg(openxr)]
    pub(in crate::app) pointer_on_gui: bool,
}

pub(in crate::app) struct Clock {
    pub(in crate::app) schedule_sent: Option<Instant>,
    pub(in crate::app) frame_index: u64,
    pub(in crate::app) last_render_ms: f32,
    pub(in crate::app) last_frame: Instant,
    pub(in crate::app) elapsed_time: f32,
    pub(in crate::app) simulation_accumulator: f32,
    pub(in crate::app) frame_timings: SystemTimings,
    pub(in crate::app) frame_error: Option<anyhow::Error>,
    pub(in crate::app) pending_world_dt: f32,
    pub(in crate::app) next_frame_at: Option<Instant>,
}

pub(in crate::app) struct Session {
    pub(in crate::app) game_name: String,
    pub(in crate::app) native: Option<asterune_game_core::native::Install>,
    pub(in crate::app) snapshot_request: Option<std::path::PathBuf>,
    pub(in crate::app) window_title_head: String,
    pub(in crate::app) networked: bool,
    pub(in crate::app) listen_port: Option<u16>,
    pub(in crate::app) game_bundle: Option<GameBundle>,
    pub(in crate::app) place_id: i64,
    pub(in crate::app) place_key: String,
    pub(in crate::app) connected: bool,
    pub(in crate::app) join_loaded: bool,
    pub(in crate::app) join_started: Instant,
    pub(in crate::app) place_epoch: u64,
    pub(in crate::app) shut_down: bool,
    pub(in crate::app) place_progress: Option<(u16, u16)>,
    pub(in crate::app) disconnected_reason: Option<String>,
    pub(in crate::app) rejoin: Option<RejoinPlan>,
    pub(in crate::app) leave_requested: bool,
    pub(in crate::app) switch: Option<asterune_game_core::SessionSwitch>,
    pub(in crate::app) local_join: Option<LocalJoin>,
}

pub(in crate::app) struct PartsView {
    pub(in crate::app) meshes: IdMap<GpuMesh>,
    pub(in crate::app) render_cache: PartRenderCache,
    pub(in crate::app) lods: PartLods,
    pub(in crate::app) textures: HashMap<String, CachedTexture>,
    pub(in crate::app) surface_maps: SurfaceMapCache,
    pub(in crate::app) preloads: Preloads,
    pub(in crate::app) bundle: Option<WorldRenderBundle>,
    pub(in crate::app) bundle_signature: Vec<StaticPartSignature>,
    pub(in crate::app) bundle_lightmaps: usize,
    pub(in crate::app) bundle_static_count: usize,
    pub(in crate::app) last_count: usize,
    pub(in crate::app) surfaces_worn: Vec<(u64, u64, u64)>,
    pub(in crate::app) entity_surfaces: crate::app::EntitySurfaces,
    pub(in crate::app) tinted: std::cell::Cell<bool>,
}

// What a place fills, emptied when it ends (`EngineState::forget_place_instances`).
// Caches keyed by content rather than by instance (CSG and decal geometry,
// outfit textures, limbs) outlive the place on purpose.

impl PartsView {
    pub(in crate::app) fn forget_place(&mut self) {
        self.meshes.clear();
        self.render_cache = PartRenderCache::default();
        self.lods.clear();
        self.textures.clear();
        self.surface_maps = Default::default();
        self.preloads = Default::default();
        self.surfaces_worn.clear();
        self.bundle = None;
        self.bundle_signature.clear();
        self.bundle_static_count = 0;
    }
}

impl CustomMeshes {
    pub(in crate::app) fn forget_place(&mut self) {
        self.meshes.clear();
        self.sources.clear();
        self.geometries.clear();
    }
}

impl ImportedMeshes {
    pub(in crate::app) fn forget_place(&mut self) {
        self.meshes.clear();
        self.far.clear();
        self.settled.clear();
        self.sources.clear();
        self.geometries.clear();
        self.posed.clear();
        self.skinned.clear();
        self.skin_sources.clear();
    }
}

impl Decals {
    pub(in crate::app) fn forget_place(&mut self) {
        self.textures.clear();
        self.meshes.clear();
        self.sources.clear();
    }
}

impl Effects {
    pub(in crate::app) fn forget_place(&mut self) {
        #[cfg(feature = "particles")]
        self.sim.clear();
        #[cfg(feature = "render-water")]
        {
            self.wakes = Default::default();
        }
        self.batcher.forget_textures(&self.custom_texture_keys);
        self.custom_texture_keys.clear();
        #[cfg(feature = "particles")]
        self.batcher.forget_meshes(&self.particle_mesh_keys);
        self.particle_mesh_keys.clear();
        self.texture_ids.clear();
        self.trails.clear();
    }
}

impl Scenery {
    pub(in crate::app) fn forget_place(&mut self) {
        self.resources = Default::default();
        self.lighting.forget_place();
        self.bakes = Default::default();
        self.sky = Default::default();
    }
}

#[cfg(feature = "audio")]
impl Sound {
    pub(in crate::app) fn forget_place(&mut self) {
        self.generations.clear();
        self.streams.clear();
    }
}
