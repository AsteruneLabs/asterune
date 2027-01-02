use asterune_platform::time::Instant;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ScriptHost;
use anyhow::{Context, Result};
use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::{World, game, serialize};
use glam::Vec3;
use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;

use crate::app::asset_loader::AssetLoader;
use crate::app::asset_loader::sources::decode_square_rgba;
#[cfg(feature = "audio")]
use crate::app::client_scripts::open_audio;
use crate::app::client_scripts::{install_client_shell, install_native};
use crate::app::gamepads::Gamepads;
use crate::app::performance::PerformanceMonitor;
use crate::app::presentation::lod_sync::PartLods;
use crate::app::presentation::ribbon_sync::ParticleTextureIds;
use crate::app::presentation::scene_sync::WATER_LOD_TIERS;
use crate::app::scripted_input::scripted_inputs;
use crate::app::state::input::PointerMotion;
use crate::app::state::{EngineState, RejoinPlan};
use crate::app::static_batch::PartRenderCache;
use crate::app::vr::{PANEL_GUI_SCALE, PANEL_PIXELS};
use crate::app::vr_sim::{SimPanel, VrSimulator};
use crate::app::{SANDBOX_PLAYER_ID, renderer_build, vr, window_chrome, window_placement};
use crate::assets::scripts::DEFAULT_PLACE;
use crate::assets::textures::particles::SHEETS;
use crate::camera::{BenchCamera, LodWalk, ViewCamera};
use crate::gui_host::{GuiRouter, SystemClipboard};
use crate::mesh::{
    BALL_LODS, BALL_RINGS, BALL_SEGMENTS, CYLINDER_SEGMENTS, Vertex, billboard_quad, corner_wedge,
    cuboid, cylinder, pyramid, ramp, sphere, triangular_prism, water_plane, wedge,
};
use crate::network::NetworkClient;
#[cfg(feature = "render-terrain")]
use crate::render::TerrainScene;
use crate::render::{Geometry, Gfx, GpuSkinning, ParticleBatcher};
use crate::{EngineConfig, camera, settings};

fn script_override_from_env() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let path = asterune_env::ENGINE_SCRIPT.string()?;
    if path.trim().is_empty() {
        return None;
    }
    match asterune_platform::fs::read_to_string(&path) {
        Ok(source) => Some(source),
        Err(error) => {
            tracing::error!("Cannot read ASTERUNE_ENGINE_SCRIPT {path}: {error}");
            None
        }
    }
}

fn benchmark_resolution() -> (u32, u32) {
    asterune_env::RESOLUTION
        .string()
        .and_then(|value| {
            let (width, height) = value.trim().split_once(['x', 'X'])?;
            Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
        })
        .filter(|(width, height)| *width >= 16 && *height >= 16)
        .unwrap_or((1280, 720))
}

pub(crate) struct ReusedWindow {
    pub(crate) window: Arc<winit::window::Window>,
    #[cfg(desktop)]
    pub(crate) screen_reader: Option<crate::screen_reader::ScreenReader>,
}

pub(crate) fn window_title(config: &EngineConfig, place: Option<&str>) -> String {
    let application = config.application.as_ref();
    let head = match application {
        Some(application) if !application.is_asterune_client() => application.display_name.clone(),
        _ => format!("Asterune \u{2014} {}", config.launch.game_name),
    };
    match place {
        Some(place) => format!("{head} \u{2014} {place}"),
        None => head,
    }
}

impl EngineState {
    pub(crate) fn new(event_loop: &ActiveEventLoop, config: EngineConfig) -> Result<Self> {
        Self::new_in(event_loop, config, None)
    }

    pub(crate) fn new_in(
        event_loop: &ActiveEventLoop,
        mut config: EngineConfig,
        reused: Option<ReusedWindow>,
    ) -> Result<Self> {
        crate::app::performance::note_engine_start();
        let embedded = if vr::headset_requested(&config) {
            None
        } else {
            crate::app::embedded::Embedded::from_environment()
        };
        let headless = asterune_env::HEADLESS.flag()
            || (embedded.is_some() && crate::app::embedded::Embedded::OFFSCREEN);
        window_chrome::set_in_dock(!headless);
        let (width, height) = match &embedded {
            Some((embedded, config, _)) => embedded.fit(config.width, config.height),
            None => benchmark_resolution(),
        };
        let attributes =
            window_chrome::attributes(window_title(&config, None), config.application.as_ref())
                .with_inner_size(LogicalSize::new(f64::from(width), f64::from(height)));
        let remember_window = config.system.remember_window
            && window_placement::allowed(
                headless,
                embedded.is_some(),
                vr::headset_requested(&config),
            );
        let restored = (remember_window && reused.is_none()).then(|| {
            window_placement::restore(
                window_placement::saved(window_placement::GAME_KEY).as_ref(),
                &window_placement::monitors(event_loop),
                [f64::from(width), f64::from(height)],
            )
        });
        let wayland = super::super::system_window::on_wayland(event_loop);
        let attributes = match &restored {
            Some(restored) => window_placement::apply_to_attributes(attributes, restored, wayland),
            None => attributes,
        };
        #[cfg(desktop)]
        let (window, screen_reader) = match reused {
            Some(reused) => {
                reused.window.set_title(&window_title(&config, None));
                (reused.window, reused.screen_reader)
            }
            None => {
                // Shown once its screen-reader bridge is made: the bridge
                // must come first. A hidden or embedded game has none.
                let window = Arc::new(
                    event_loop
                        .create_window(attributes.with_visible(false))
                        .context("failed to create engine window")?,
                );
                let reader = (!headless)
                    .then(|| crate::screen_reader::ScreenReader::new(event_loop, &window));
                (window, reader)
            }
        };
        #[cfg(target_family = "wasm")]
        let attributes = crate::web::in_page(attributes);
        #[cfg(not(desktop))]
        let window = match reused {
            Some(reused) => reused.window,
            None => Arc::new(
                event_loop
                    .create_window(attributes.with_visible(false))
                    .context("failed to create engine window")?,
            ),
        };
        if !headless {
            window.set_visible(true);
        }
        if let Some(restored) = &restored {
            window_placement::apply_after_creation(&window, restored, wayland);
        }
        let placement = remember_window
            .then(|| window_placement::PlacementMemory::new(window_placement::GAME_KEY, &window));
        let theme_watch = window_chrome::ThemeWatch::spawn(&window);
        let surface = window.inner_size();
        tracing::info!(
            "Window {}x{} px, scale factor {:.2}{}",
            surface.width,
            surface.height,
            window.scale_factor(),
            if headless { ", hidden" } else { "" }
        );
        let shader_set = std::sync::Arc::new(crate::shaders::ShaderSet::new(
            crate::shaders::with_overlay(config.shaders.clone()),
        ));
        for problem in shader_set.problems() {
            tracing::error!("shader override: {problem}");
        }
        if !shader_set.is_empty() {
            tracing::info!("shader overrides: {}", shader_set.ids().join(", "));
        }
        crate::shaders::install(shader_set);
        let shader_reload = super::shader_reload::ShaderReload::new(crate::shaders::with_overlay(
            config.shaders.clone(),
        ));
        let started = renderer_build::responsive(|| {
            vr::start(
                &window,
                &config,
                headless,
                (width, height),
                &window_title(&config, None),
            )
        })?;
        let mut gfx = started.gfx;
        if embedded.is_some() && !headless {
            gfx.resize(width, height);
        }
        crate::telemetry::note_gpu();
        crate::telemetry::note_display(&window);
        crate::telemetry::note_graphics(&crate::settings::current());
        #[cfg(feature = "xr")]
        let simulate = started.simulate;
        #[cfg(openxr)]
        let vr = started.runtime;
        #[cfg(openxr)]
        let headset = vr.is_some();
        #[cfg(not(openxr))]
        let headset = false;
        #[cfg(feature = "xr")]
        let simulated_panel = (!headset && simulate).then(|| SimPanel::new(&gfx));
        #[cfg(not(feature = "xr"))]
        let simulated_panel: Option<SimPanel> = None;
        if simulated_panel.is_some() {
            gfx.set_gui_target_size(Some(PANEL_PIXELS));
        }
        gfx.set_gui_scale(if headset || simulated_panel.is_some() {
            PANEL_GUI_SCALE
        } else if let Some((embedded, _, _)) = &embedded {
            embedded.scale * settings::current().ui_scale.max(0.1)
        } else {
            super::input::gui_scale_for(&window, settings::current().ui_scale)
        });
        let embedded = embedded.map(|(embedded, _, sink)| {
            gfx.stream_frames(sink);
            embedded
        });
        let networked = config.networking.is_networked();
        let game_bundle = match config.launch.game_astg.as_deref() {
            Some(bytes) => Some(
                game::load_bundle(bytes)
                    .map_err(|error| anyhow::anyhow!("failed to load game bundle: {error}"))?,
            ),
            None => None,
        };
        let start_entry = game_bundle.as_ref().map(|bundle| {
            match config
                .launch
                .start_place
                .as_deref()
                .and_then(|key| bundle.by_key(key))
            {
                Some(place) => place,
                None => {
                    if let Some(key) = &config.launch.start_place {
                        tracing::warn!(
                            "No place '{key}' in this game; starting at {}",
                            bundle.manifest.start
                        );
                    }
                    bundle.start()
                }
            }
        });
        let start_place = config
            .launch
            .place_astx
            .clone()
            .map(std::sync::Arc::from)
            .or_else(|| start_entry.and_then(|place| place.bytes().ok()));
        let hosting_place = start_place.is_some();
        let context = if networked {
            RuntimeContext::Client
        } else {
            RuntimeContext::from_env()
        };
        let place_started = asterune_platform::time::Instant::now();
        let role = if networked {
            asterune_game_core::schedule::Role::Client
        } else {
            asterune_game_core::schedule::Role::Solo
        };
        let restored = match (&config.restore, config.native) {
            (Some(bytes), Some(install)) => {
                let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(bytes)
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
                let (world, report) = asterune_game_core::World::restore_with(
                    snapshot,
                    role,
                    crate::app::client_scripts::native_core_scripts,
                    install,
                )
                .map_err(|error| anyhow::anyhow!("{error}"))?;
                for line in report.lines() {
                    tracing::info!("Restore: {line}");
                }
                tracing::info!(
                    "Restored {} declared values in {:.1} ms",
                    report.restored.len(),
                    place_started.elapsed().as_secs_f64() * 1000.0
                );
                Some((world, true))
            }
            (Some(bytes), None) => {
                let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(bytes)
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
                let place = match start_place.as_deref() {
                    Some(bytes) => serialize::load_astx(bytes).map_err(|error| {
                        anyhow::anyhow!("failed to load the edited place: {error}")
                    })?,
                    None => asterune_game_core::instance::InstanceArena::default(),
                };
                let (world, updated) =
                    asterune_game_core::World::restore_scripted(snapshot, &place)
                        .map_err(|error| anyhow::anyhow!("{error}"))?;
                tracing::info!(
                    "Restored the session with {updated} edited script(s) in {:.1} ms",
                    place_started.elapsed().as_secs_f64() * 1000.0
                );
                Some((world, false))
            }
            (None, _) => None,
        };
        let native_installed = matches!(restored, Some((_, true)));
        let world = if let Some((world, _)) = restored {
            WorldRef::new(world)
        } else if let Some(bytes) = start_place.as_deref() {
            let arena = serialize::load_astx(bytes).map_err(|error| {
                anyhow::anyhow!("failed to load Studio playtest place: {error}")
            })?;
            WorldRef::new(
                World::from_instance_arena(context, arena)
                    .context("failed to construct world from Studio playtest place")?,
            )
        } else {
            WorldRef::new(World::new_with_context(context))
        };
        if let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        {
            world.borrow_mut().set_locale(&locale);
        }
        if hosting_place {
            let name = start_entry
                .map(|place| place.entry.key.as_str())
                .unwrap_or(config.launch.game_name.as_str());
            tracing::info!(
                "Place '{name}' loaded in {:.2} s ({} instances, {} KiB)",
                place_started.elapsed().as_secs_f64(),
                world.borrow().instances().len(),
                start_place.as_deref().map_or(0, <[u8]>::len) / 1024
            );
        }
        if networked {
            world.borrow_mut().instances_mut().use_client_ids();
        }
        let mut services = std::mem::take(&mut config.providers);
        if services.http.is_none() {
            let transport = match config.system.shipped {
                asterune_game_core::capabilities::ShippedScripts::Untrusted => {
                    asterune_http::Transport::new(Default::default())
                }
                _ => asterune_http::Transport::local(),
            };
            services.http = Some(Box::new(
                transport.with_allowed_hosts(&config.system.capabilities.allowed_hosts),
            ));
        }
        services.attach(&mut world.borrow_mut());
        crate::app::system_window::attach_system(
            &mut world.borrow_mut(),
            &config.system,
            (embedded.is_none() && !headless).then_some(&*window),
        );
        {
            let mut world = world.borrow_mut();
            world.set_gui_viewport(gfx.gui_viewport());
            world.input_mut().set_devices(super::touch::input_devices());
        }
        #[cfg(feature = "astra")]
        let script = if networked {
            let host = ScriptHost::new_client(world.clone(), &config.launch.game_name)?;
            host.hold_place_scripts();
            Some(host)
        } else {
            let host = ScriptHost::new(world.clone(), &config.launch.game_name)?;
            if hosting_place {
                host.allow_early_scripts();
            } else {
                host.allow_local_scripts();
            }
            Some(host)
        };
        #[cfg(not(feature = "astra"))]
        let script: Option<ScriptHost> = {
            let _ = hosting_place;
            None
        };
        world
            .borrow_mut()
            .set_material_library(gfx.material_library());
        if !native_installed {
            install_native(&mut world.borrow_mut(), networked, config.native)?;
        }
        gfx.set_render_graph(crate::app::client_scripts::take_render_graph(
            &mut world.borrow_mut(),
        )?);
        let join_payload = match &config.launch.join_payload {
            asterune_game_protocol::RemoteValue::Nil => asterune_env::JOIN_PAYLOAD
                .string()
                .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
                .map(|json| join_payload_from_json(&json))
                .unwrap_or_default(),
            offered => offered.clone(),
        };
        let rejoin = config
            .networking
            .endpoint
            .as_deref()
            .map(|address| RejoinPlan {
                address: address.to_owned(),
                join: match &config.networking.auth {
                    crate::ConnectionAuth::None => {
                        crate::JoinToken::opaque(config.player.resolve().0)
                    }
                    crate::ConnectionAuth::Token(join) => join.clone(),
                },
                join_payload: join_payload.clone(),
                timing: crate::network::Timing::default(),
            });
        let net_timing = {
            let settings = world.borrow().data_model.network_settings();
            crate::network::Timing::sane(
                asterune_platform::time::Duration::from_secs_f32(settings.connection_timeout),
                asterune_platform::time::Duration::from_secs_f32(settings.keepalive_interval),
            )
        };
        let rejoin = rejoin.map(|plan| RejoinPlan {
            timing: net_timing,
            ..plan
        });
        let network = match &rejoin {
            Some(plan) => Some({
                tracing::info!("Connecting to {}", plan.address);
                NetworkClient::connect(
                    &plan.address,
                    plan.join.clone(),
                    plan.join_payload.clone(),
                    net_timing,
                )?
            }),
            None => None,
        };

        let (local_username, local_user_id) = config.player.resolve();
        let local_player_id = local_user_id.unwrap_or(SANDBOX_PLAYER_ID);
        world
            .borrow_mut()
            .set_local_player_id(Some(local_player_id));
        if let Some(bundle) = &game_bundle {
            let mut world = world.borrow_mut();
            match start_entry {
                Some(entry) => {
                    asterune_game_core::game::begin_session(&mut world, bundle, &entry.entry.key)
                }
                None => world
                    .places_mut()
                    .set_project_id(bundle.manifest.project_id.clone()),
            }
        }
        if game_bundle.is_none()
            && let Some(packages) = &config.launch.packages
        {
            world.borrow_mut().set_used_packages(packages);
        }
        let has_player = world
            .borrow()
            .data_model
            .player_instance(local_player_id)
            .is_some();
        if !networked && !has_player {
            world
                .borrow_mut()
                .add_player(local_player_id, &local_username);
        }

        let script_source = config
            .launch
            .script_source
            .clone()
            .or_else(script_override_from_env)
            .or_else(|| (!hosting_place).then(|| DEFAULT_PLACE.to_owned()));
        if !networked
            && let Some(script) = &script
            && let Some(source) = &script_source
            && let Err(error) = script.run(source, "game")
        {
            tracing::error!("Place script failed to start: {error:#}");
        }

        let particle_batcher = particle_batcher(&gfx);

        let core_ui = install_client_shell(&mut world.borrow_mut(), networked)?;
        if let Some(script) = &script {
            script.precompile_scripts();
        }
        let capture_hide = asterune_env::CAPTURE_HIDE_UI.os();
        let capture_hide_screen_ui =
            capture_hide.as_deref() == Some(std::ffi::OsStr::new("screen"));
        let capture_hide_core_ui = capture_hide.as_deref() == Some(std::ffi::OsStr::new("core"));
        let capture_hide_ui =
            capture_hide.is_some() && !capture_hide_screen_ui && !capture_hide_core_ui;
        let camera = ViewCamera::new();
        if let Some(value) = asterune_env::CAPTURE_VIEW.os() {
            let value = value.to_string_lossy();
            match camera::parse_fixed_view(&value) {
                Some(view) => world.borrow_mut().set_capture_view(Some(view)),
                None => tracing::warn!(
                    "Invalid ASTERUNE_CAPTURE_VIEW {value:?}; expected ex,ey,ez:tx,ty,tz"
                ),
            }
        }

        let game_name = config.launch.game_name.clone();
        let window_title_head = window_title(&config, None);
        let skinning = GpuSkinning::supported(&gfx.device).then(|| GpuSkinning::new(&gfx.device));
        let primitives = super::sections::Primitives::new(&gfx);
        let state = Self {
            #[cfg(desktop)]
            screen_reader,
            clipboard: SystemClipboard::new(),
            window,
            placement,
            system_options: config.system.clone(),
            dropped_files: Vec::new(),
            later_window_images: Vec::new(),
            theme_watch,
            gfx,
            headless,
            world,
            script,
            network,
            local_player_id,
            local_username: local_username.clone(),
            controlled_prediction: None,
            prediction_clock: 0.0,
            predicted_from: None,
            world_view_state: Default::default(),
            camera,
            gui: GuiRouter::default(),
            live_settings: services.announce(asterune_game_core::live_settings::SessionInfo {
                pid: asterune_platform::process_id(),
                role: if networked { "client" } else { "offline" }.to_owned(),
                project: asterune_env::PROJECT.path(),
                place: String::new(),
            }),
            services,
            world_layer_occlusion: RefCell::new(HashMap::new()),
            shader_reload,
            core_ui,
            replicated_lights: Vec::new(),
            gamepads: Gamepads::new(),
            asset_loader: AssetLoader::new(),
            #[cfg(feature = "render-terrain")]
            terrain_scene: TerrainScene::new(),
            performance: PerformanceMonitor::from_env(),
            profile: Default::default(),
            settings: settings::current(),
            window_focused: true,
            suspended: false,
            net_sync: Default::default(),
            #[cfg(feature = "audio")]
            sound: super::sections::Sound {
                mixer: open_audio(),
                generations: Default::default(),
                groups: Vec::new(),
                streams: HashMap::new(),
                water: Default::default(),
            },
            video: Default::default(),
            primitives,
            custom_meshes: Default::default(),
            imported: super::sections::ImportedMeshes {
                settled: Vec::new(),
                meshes: Default::default(),
                sources: Default::default(),
                geometries: Default::default(),
                parked: Default::default(),
                posed: HashMap::new(),
                skinning,
                skinned: Default::default(),
                skin_sources: Default::default(),
                edited: Default::default(),
                lightmapped: HashMap::new(),
                lightmaps: 0,
                far: Default::default(),
                lod_workers: None,
                lods_building: HashSet::new(),
            },
            decals: Default::default(),
            effects: super::sections::Effects {
                #[cfg(feature = "particles")]
                sim: Default::default(),
                #[cfg(feature = "render-water")]
                wakes: Default::default(),
                batcher: particle_batcher,
                custom_texture_keys: HashSet::new(),
                particle_mesh_keys: HashSet::new(),
                texture_ids: ParticleTextureIds::default(),
                trails: Default::default(),
                ribbon_clock: 0.0,
            },
            scenery: Default::default(),
            dev: Default::default(),
            inspector: crate::app::inspector::Inspector::from_environment(),
            embedded,
            automation: super::sections::Automation {
                gui_trace_frames: asterune_env::GUI_TRACE.parse::<u64>()
                .filter(|period| *period > 0),
                shutdown_after: None,
                scripted_input: scripted_inputs(),
                scripted_input_next: 0,
                capture_hide_ui,
                capture_hide_screen_ui,
                capture_hide_core_ui,
                capture_hide_avatar: asterune_env::CAPTURE_HIDE_AVATAR.flag(),
                bench_camera: asterune_env::BENCH_CAMERA.string()
                .and_then(|value| {
                    let parsed = BenchCamera::parse(&value);
                    if parsed.is_none() {
                        tracing::warn!("Invalid ASTERUNE_BENCH_CAMERA {value:?}; expected overview, orbit[:seconds], ground[:seconds] or track:eye:target:velocity");
                    }
                    parsed
                }),
                bench_bounds: None,
                lod_walk: asterune_env::LOD_WALK
                    .string()
                    .and_then(|value| LodWalk::parse(&value)),
            },
            controls: super::sections::Controls {
                modifiers: winit::keyboard::ModifiersState::empty(),
                cursor_locked: false,
                held_turning: false,
                held_locked: false,
                pointer: PointerMotion::default(),
                touches: Default::default(),
                emulated_finger_down: false,
                emulated_finger_at: (0.0, 0.0),
                keyboard_cover: (0, (0, 0)),
            },
            xr: super::sections::Xr {
                #[cfg(openxr)]
                pointer_on_gui: false,
                #[cfg(feature = "xr")]
                sim: (!headset && simulate).then(VrSimulator::new),
                #[cfg(not(feature = "xr"))]
                sim: None::<VrSimulator>,
                sim_panel: simulated_panel,
                #[cfg(openxr)]
                headset: vr,
            },
            clock: super::sections::Clock {
                schedule_sent: None,
                frame_index: 0,
                last_render_ms: 0.0,
                last_frame: Instant::now(),
                elapsed_time: 0.0,
                simulation_accumulator: 0.0,
                frame_timings: Default::default(),
                frame_error: None,
                pending_world_dt: 0.0,
                next_frame_at: None,
            },
            session: super::sections::Session {
                game_name,
                native: config.native,
                snapshot_request: config.snapshot_request.clone(),
                window_title_head,
                networked,
                listen_port: config.networking.listen_port.filter(|_| networked),
                place_id: 0,
                place_key: start_entry
                .map(|place| place.entry.key.clone())
                .unwrap_or_default(),
                game_bundle,
                connected: false,
                join_loaded: !networked,
                join_started: Instant::now(),
                place_epoch: 0,
                shut_down: false,
                place_progress: None,
                disconnected_reason: None,
                rejoin,
                leave_requested: false,
                switch: None,
                local_join: (!networked && hosting_place).then(|| {
                asterune_env::JOIN_FRAME.parse()
                    .map_or_else(|| super::LocalJoin::after_warm_up(0), super::LocalJoin::at_frame)
            }),
            },
            parts_view: super::sections::PartsView {
                entity_surfaces: Default::default(),
                surfaces_worn: Vec::new(),
                tinted: Default::default(),
                meshes: Default::default(),
                render_cache: PartRenderCache::default(),
                lods: PartLods::default(),
                textures: HashMap::new(),
                surface_maps: Default::default(),
                preloads: Default::default(),
                bundle: None,
                bundle_signature: Vec::new(),
                bundle_lightmaps: 0,
                bundle_static_count: 0,
                last_count: 0,
            },
        };
        state.apply_output_volume();
        if state.automation.gui_trace_frames.is_some() {
            state
                .world
                .borrow_mut()
                .instances_mut()
                .trace_gui_writes(true);
        }
        Ok(state)
    }
}

impl super::sections::Primitives {
    pub(super) fn new(gfx: &Gfx) -> Self {
        let upload =
            |(vertices, indices): (Vec<Vertex>, Vec<u32>)| Geometry::new(gfx, &vertices, &indices);
        Self {
            cube: upload(cuboid(Vec3::ONE)),
            ball: upload(sphere(BALL_SEGMENTS, BALL_RINGS)),
            ball_lods: BALL_LODS.map(|(segments, rings)| upload(sphere(segments, rings))),
            cylinder: upload(cylinder(CYLINDER_SEGMENTS)),
            wedge: upload(wedge()),
            corner_wedge: upload(corner_wedge()),
            blocks: RefCell::new(HashMap::new()),
            trusses: RefCell::new(HashMap::new()),
            prism: upload(triangular_prism()),
            pyramid: upload(pyramid()),
            ramp: upload(ramp(false)),
            inverted_ramp: upload(ramp(true)),
            water: WATER_LOD_TIERS.map(|subdivisions| upload(water_plane(subdivisions))),
        }
    }
}

pub(crate) fn particle_batcher(gfx: &Gfx) -> ParticleBatcher {
    let billboard = {
        let (vertices, indices) = billboard_quad();
        Geometry::new(gfx, &vertices, &indices)
    };
    let mut batcher = ParticleBatcher::new(billboard);
    for (index, (_, bytes)) in SHEETS.iter().enumerate() {
        let (rgba, size) = decode_square_rgba(bytes);
        batcher.insert_texture(gfx, 1 + index as u32, &rgba, size);
    }
    batcher
}

fn join_payload_from_json(json: &serde_json::Value) -> asterune_game_protocol::RemoteValue {
    use asterune_game_protocol::RemoteValue;
    match json {
        serde_json::Value::Null => RemoteValue::Nil,
        serde_json::Value::Bool(value) => RemoteValue::Bool(*value),
        serde_json::Value::Number(number) => RemoteValue::Number(number.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(text) => RemoteValue::text(text.clone()),
        serde_json::Value::Array(items) => {
            RemoteValue::Array(items.iter().map(join_payload_from_json).collect())
        }
        serde_json::Value::Object(fields) => RemoteValue::Map(
            fields
                .iter()
                .map(|(key, value)| {
                    (
                        RemoteValue::text(key.clone()),
                        join_payload_from_json(value),
                    )
                })
                .collect(),
        ),
    }
}
