#![cfg_attr(
    not(feature = "astra"),
    allow(dead_code, unused_imports, unused_variables, unreachable_code)
)]

#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub(crate) fn configure_allocator() {
    #[cfg(all(feature = "mimalloc", any(target_os = "linux", target_os = "android")))]
    if std::env::var_os("MIMALLOC_ALLOW_THP").is_none() {
        // SAFETY: a flag on this process's memory, as mimalloc sets it.
        unsafe { libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0) };
    }
    #[cfg(feature = "mimalloc")]
    if std::env::var_os("MIMALLOC_PURGE_DELAY").is_none() {
        // SAFETY: sets one of mimalloc's options, which it reads afresh at
        // each purge.
        unsafe { libmimalloc_sys::mi_option_set(PURGE_DELAY, RETURN_FREED_MS) };
    }
}

#[cfg(feature = "mimalloc")]
const PURGE_DELAY: libmimalloc_sys::mi_option_t = 15;
#[cfg(feature = "mimalloc")]
const RETURN_FREED_MS: std::ffi::c_long = 300;

pub(crate) fn return_freed_memory() {
    #[cfg(feature = "mimalloc")]
    {
        static RETURNING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let returning = *RETURNING.get_or_init(|| {
            let every = asterune_platform::time::Duration::from_millis(RETURN_FREED_MS as u64);
            std::env::var_os("MIMALLOC_PURGE_DELAY").is_none()
                && asterune_platform::thread::Builder::new()
                    .name("asterune-memory".into())
                    .spawn(move || {
                        loop {
                            asterune_platform::thread::sleep(every);
                            // SAFETY: may be called from any thread at any time.
                            unsafe { libmimalloc_sys::mi_collect(true) };
                        }
                    })
                    .is_ok()
        });
        if returning {
            // SAFETY: as in `configure_allocator`. Long enough that the
            // thread always comes first.
            unsafe { libmimalloc_sys::mi_option_set(PURGE_DELAY, 10 * RETURN_FREED_MS) };
        }
    }
}

#[cfg(all(feature = "mimalloc", any(target_os = "linux", target_os = "android")))]
#[used]
#[unsafe(link_section = ".init_array")]
static CONFIGURE_ALLOCATOR: extern "C" fn() = {
    extern "C" fn configure() {
        configure_allocator();
    }
    configure
};

pub(crate) mod app;
#[cfg(not(feature = "astra"))]
mod no_astra;

#[cfg(feature = "astra")]
pub(crate) use asterune_game_core::ScriptHost;
#[cfg(not(feature = "astra"))]
pub(crate) use no_astra::ScriptHost;
mod camera;
mod config;
#[cfg(not(target_family = "wasm"))]
pub mod desktop_system;
#[cfg(not(target_family = "wasm"))]
use desktop_system::DesktopSystem as LocalSystem;
#[cfg(target_family = "wasm")]
use web::system::PageSystem as LocalSystem;
mod gui_host;
mod http;
mod network;
#[cfg(desktop)]
mod screen_reader;
#[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
pub mod steam_platform;
pub use asterune_player_meta::player;
#[cfg(feature = "render-atmosphere")]
mod fog_textures;
#[cfg(feature = "particles")]
mod particle_sim;
mod settings;
#[cfg(feature = "audio")]
mod water_sounds;
#[cfg(feature = "particles")]
mod water_spray;
#[cfg(feature = "render-water")]
mod water_wakes;
#[doc(hidden)]
pub use settings::store_requested;
mod telemetry;
use asterune_render::{color, mesh, render, text_geometry};
pub mod xr;

pub mod assets;
pub mod core_scripts;
pub mod lightmaps;
pub mod project_assets;

#[cfg(feature = "astra")]
mod editor_view;
pub mod prompt;
#[cfg(feature = "astra")]
pub mod shell;
pub mod splash;

mod automation;
pub mod diagnostics;
pub mod opened_links;
pub mod remote;
#[cfg(target_family = "wasm")]
pub mod web;

pub use app::window_chrome::{STUDIO_APP_ID, STUDIO_HEADER};
pub use app::{EngineApplication, NextSession, SessionSwitching};
#[cfg(feature = "astra")]
pub use asterune_game_core::HostBridge;
use asterune_game_core::profiler;
pub use asterune_game_core::providers;
pub use asterune_project_assets::builtin_content::{BuiltinContent, BuiltinKind, builtin_content};
pub(crate) use asterune_render::fixed_timestep;
pub use automation::{LOG_PIPE_MARKER, log_pipe_prefix};
pub(crate) use automation::{log_pipe, shutdown_after};
pub use config::{
    AppIcon, ApplicationMetadata, ChannelBinding, ConnectionAuth, EngineConfig, GameLaunch,
    JoinToken, LocalPlayer, NetworkConfig, SystemOptions,
};

pub fn local_providers(
    application: Option<&ApplicationMetadata>,
    local_saves: bool,
) -> providers::Providers {
    let game = application.map_or_else(|| "Asterune".to_owned(), |app| app.display_name.clone());
    let mut providers = providers::Providers::none()
        .with_sessions(providers::LocalSessions)
        .with_system(LocalSystem::new(game));
    #[cfg(not(target_family = "wasm"))]
    {
        providers = providers.with_sockets(providers::sockets::LocalSockets);
    }
    let folder = application
        .and_then(asterune_player_meta::directory_for)
        .or_else(settings::application_directory);
    if let Some(base) = folder {
        providers = providers.with_local_files(&base);
    }
    if local_saves {
        match settings::application_directory() {
            Some(base) => {
                providers = providers.with_storage(providers::LocalStorage::new(
                    providers::LocalStorage::directory_for(&base),
                ));
            }
            None => tracing::warn!(
                "Game requests local saves but no application directory is available; Storage disabled"
            ),
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_arch = "wasm32")))]
    if let Some(path) = steam_platform::library_path() {
        match steam_platform::SteamPlatform::open(&path) {
            Ok(steam) => providers = providers.with_platform(std::sync::Arc::new(steam)),
            Err(why) => tracing::warn!("{why}; GamePlatform runs without a store platform"),
        }
    }
    providers
}
pub use asterune_video::Frame as VideoFrame;
#[cfg(feature = "astra")]
pub use editor_view::{
    EditorAxis, EditorFrame, EditorLook, EditorViewPreset, EditorViewport, GuiDrop, rest_on_surface,
};
pub use render::builtin_shaders as shaders;
pub use render::compressed::{Effort as TextureEffort, set_encoder as set_texture_encoder};
pub use render::gpu_lease::GpuLease;
pub use render::graph as render_graph;
pub use render::gui_images::{
    GENERATED_SCHEME, generated_image, publish_generated_image, retire_generated_image,
};
pub use render::schedule::{FramePass, frame_passes};
pub use render::shader_reports::compile_result as shader_compile_result;
pub use render::video_frames;
pub use settings::{player as player_settings, profile as local_profile};
pub use wgpu;
#[cfg(target_os = "android")]
pub use winit::platform::android::activity::AndroidApp;

pub use asterune_player_meta::ENGINE_ABI;
pub use asterune_version::{COMMIT, VERSION};

pub fn installed_material_library() -> asterune_game_core::materials::MaterialLibrary {
    let library = render::installed_material_library();
    if library.is_empty() {
        render::material_library()
    } else {
        (*library).clone()
    }
}

pub fn run(config: EngineConfig) -> anyhow::Result<()> {
    configure_allocator();
    prepare(&config);
    let result = app::run(config);
    if result.is_ok() {
        asterune_log::finish();
    }
    result
}

pub fn run_session(
    config: EngineConfig,
    switching: SessionSwitching,
    next: Option<NextSession>,
) -> anyhow::Result<Option<asterune_game_core::SessionSwitch>> {
    configure_allocator();
    prepare(&config);
    app::run_switching(
        winit::event_loop::EventLoop::new()
            .map_err(|error| anyhow::anyhow!("failed to create event loop: {error}"))?,
        config,
        switching,
        next,
    )
}

#[cfg(target_os = "android")]
pub fn run_android(app: AndroidApp, config: EngineConfig) -> anyhow::Result<()> {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    prepare(&config);
    let event_loop = winit::event_loop::EventLoop::builder()
        .with_android_app(app)
        .build()
        .map_err(|error| anyhow::anyhow!("failed to create the Android event loop: {error}"))?;
    let result = app::run_on(event_loop, config);
    if result.is_ok() {
        asterune_log::finish();
    }
    result
}

fn prepare(config: &EngineConfig) {
    return_freed_memory();
    asterune_game_core::set_console_access(
        config
            .console
            .unwrap_or(asterune_game_core::ConsoleAccess::Full),
    );
    profiler::listen();
    let application = config
        .application
        .clone()
        .unwrap_or_else(ApplicationMetadata::asterune_client);
    settings::set_application(application.clone());
    diagnostics::install(application);
    diagnostics::open_console_lines();
}

#[cfg(all(test, feature = "astra"))]
mod gui_showcase_tests {
    use asterune_game_core::{ScriptHost, World, WorldRef};
    use asterune_render::render::GuiRenderData;
    use asterune_render::render::gui_input::collect_gui_layouts;

    #[test]
    fn showcase_emits_frame_border_and_text() {
        let world = WorldRef::new(World::new());
        world
            .borrow_mut()
            .add_player_standing(101, "GuiTester", glam::Vec3::ZERO);
        let host = ScriptHost::new(world.clone(), "GUI Foundation").unwrap();
        host.run(
            include_str!("../../../tests/places/gui-foundation-showcase.astra"),
            "gui-foundation-showcase",
        )
        .unwrap();

        let world = world.borrow();
        let arena = world.instances();
        let layouts = collect_gui_layouts(arena, (1280, 720), (0.0, 0.0, 0.0, 0.0));
        let data =
            GuiRenderData::from_screen_and_world_layouts(arena, &layouts, &[], Default::default());
        let text = data.run_texts();
        assert_eq!(text.len(), 3);
        assert_eq!(data.quads.len(), 2);
        assert!(text.contains(&"ASTERUNE GUI"));
        assert!(text.contains(&"TEXTURED QUADS GuiTester"));
    }
}
