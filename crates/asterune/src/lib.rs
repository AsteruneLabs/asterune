#[cfg(any(
    all(feature = "client", feature = "server"),
    all(feature = "client", feature = "offline"),
    all(feature = "server", feature = "offline"),
))]
compile_error!(
    "a build of a game plays one role: enable exactly one of the features client, server and offline \
     (each role builds from its own root, so `asterune build` never asks for two)"
);

pub use asterune_game_core::native::{
    App, AppError, Chunk, ChunkError, ChunkOf, ChunkTime, ColumnSet, ConsoleCommand, CoreScript,
    Error, Events, Install, IntoSystems, Local, Message, NativeRuntime, Order, ProfileScope, Query,
    Read, Reads, Received, Remote, Res, ResMut, Resources, Result, Role, Stage, SystemId,
    SystemParam, Time, With, Without, WorldEvent, Write, Writes,
};
pub use asterune_game_core::remote;
pub use asterune_game_core::world::{
    MotionInterpolation, MotionReplication, PhysicsAuthority, SimulationSettings,
};
pub use asterune_game_core::world_api::{
    BuiltInUI, Class, Color, Folder, Frame, GuiObject, Handle, ImageButton, ImageLabel, Instance,
    Object, ObjectMut, ObjectRef, ObjectSpec, Quat, SceneId, ScreenGui, TextButton, TextLabel,
    Transform, Vec2, Vec3, WorldEdit, WorldError, WorldRead,
};
pub use asterune_game_core::world_api::{LoadOptions, SceneHandle, SceneRef, SceneSnapshot};
pub use asterune_macros::{state, test};

pub use asterune_game_core::{astrux, enums, input, native, vr, world_api};

pub mod entities {
    pub use asterune_entities::{
        Bundle, CommandBuffer, Component, Entity, FieldKey, OwnerId, component,
    };
    pub use asterune_game_core::entities::{
        Gravity, Lifetime, LodRange, Mesh, MeshAsset, MeshPart, MeshSource, NonUniformScale,
        Renderable, Transform, Velocity,
    };
    pub use asterune_game_core::world_api::{EntitiesMut, EntitiesRef};
}

pub mod core_scripts {
    pub use asterune_core_scripts::native::{
        ControlInputs, DEFAULTS, animate, character_camera, character_sounds, character_spawn,
        console_commands, control_module, default, defaults_except, hud, movement_presets,
        preferences, saves, shell, vr_controls,
    };
}

#[cfg(all(
    any(feature = "client", feature = "offline"),
    not(target_os = "android")
))]
pub mod render {
    pub use asterune_player::engine::render_graph::{
        Access, AppRender, BuiltinPass, Contract, Extracted, GraphError, PassContext,
        PrepareContext, RenderExtract, RenderGraph, RenderGraphBuilder, RenderPass, RenderPrepare,
        Resource, Scope, Stage, builtin_passes,
    };
    pub use asterune_player::engine::shaders;
    pub use asterune_player::engine::wgpu;
}

#[cfg(all(feature = "android", target_os = "android"))]
pub mod render {
    pub use asterune_android::engine::render_graph::{
        Access, AppRender, BuiltinPass, Contract, Extracted, GraphError, PassContext,
        PrepareContext, RenderExtract, RenderGraph, RenderGraphBuilder, RenderPass, RenderPrepare,
        Resource, Scope, Stage, builtin_passes,
    };
    pub use asterune_android::engine::shaders;
    pub use asterune_android::engine::wgpu;
}

#[cfg(all(feature = "android", target_os = "android"))]
pub mod android {
    pub use asterune_android::{AndroidApp, run};
}

#[cfg(all(feature = "android", target_os = "android", feature = "server"))]
compile_error!("a game's server does not run on Android: build the client or offline role for it");

#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => {
        $crate::native::log_line($crate::native::LogLevel::Info, ::std::format_args!($($arg)*), ::std::file!(), ::std::line!())
    };
}

#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => {
        $crate::native::log_line($crate::native::LogLevel::Warn, ::std::format_args!($($arg)*), ::std::file!(), ::std::line!())
    };
}

#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => {
        $crate::native::log_line($crate::native::LogLevel::Error, ::std::format_args!($($arg)*), ::std::file!(), ::std::line!())
    };
}

#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => {
        $crate::native::log_line($crate::native::LogLevel::Debug, ::std::format_args!($($arg)*), ::std::file!(), ::std::line!())
    };
}

pub use asterune_game_core::instance::ClassId as Service;

pub mod ui {
    pub use crate::astrux::*;

    pub mod prelude {
        pub use crate::astrux::*;
    }
}

pub mod prelude {
    pub use crate::entities::{CommandBuffer, Entity, Velocity};
    pub use crate::entities::{Mesh, MeshAsset, component};
    pub use crate::serde_json::json;
    pub use crate::world_api::{
        BodyMode, ChildSpec, Collider, ColliderShape, Corner, DecalProjector, EntitySpawner,
        FogVolume, Geometry, Layout, LightProbeVolume, Padding, ParticleAttractor, ProximityPrompt,
        ReflectionProbe, Renderable, RigidBody, Shape, Stroke, Trigger, Volume,
    };
    pub use crate::world_api::{DataStoreResponse, DataStoreResult, Variant};
    pub use crate::world_api::{
        Folder, HttpRequest, HttpResult, HttpStreamEvent, HttpStreamEventKind, Material,
        NamedClass, Notice, PlayerEvent, RemoteEvent, RemoteEventReceived, WebSocketEvent,
        WebSocketEventKind, WebSocketRequest,
    };
    pub use crate::{
        App, Chunk, ChunkTime, Class, Color, Events, Handle, Instance, Local, Object, ObjectSpec,
        Order, Quat, Query, Read, Res, ResMut, Result, Role, Service, Stage, Time, Transform, Vec2,
        Vec3, WorldEdit, WorldError, WorldRead, Write,
    };
    pub use crate::{ChunkOf, Message, Reads, Received, Remote, With, Without, Writes};
    pub use crate::{MotionInterpolation, MotionReplication, PhysicsAuthority, SimulationSettings};
    pub use crate::{debug, error, info, remote, warn};
}

pub use serde;

pub mod paths {
    use std::path::PathBuf;

    fn folders() -> Option<&'static asterune_game_core::providers::files::GameFolders> {
        asterune_game_core::providers::files::game_folders()
    }

    pub fn saves() -> Option<PathBuf> {
        folders().map(|folders| folders.saves.clone())
    }

    pub fn cache() -> Option<PathBuf> {
        folders().map(|folders| folders.cache.clone())
    }

    pub fn config() -> Option<PathBuf> {
        folders().map(|folders| folders.config.clone())
    }
}

pub mod providers {
    pub use asterune_game_core::providers::*;
}

pub use serde_json;

#[cfg(all(
    any(feature = "client", feature = "server", feature = "offline"),
    not(target_os = "android")
))]
pub fn run(install: Install) -> Result {
    run_identified(
        install,
        None,
        #[cfg(feature = "server")]
        server::ServerHooks::default(),
    )
}

#[cfg(all(feature = "server", not(target_os = "android")))]
pub mod server {
    pub use asterune_server::ServerHooks;
    pub use asterune_server::core::plugins::PLUGIN_TICK;
    pub use asterune_server::core::{
        Admission, ControlError, JoinAttempt, JoinPolicy, JoinedPlayer, PlayerEntry, PlayerInfo,
        PluginContext, Refusal, RemoteValue, Reply, ServerControl, ServerInfo, ServerPlugin,
        TokenAuthority,
    };

    pub fn run_with_plugins(
        install: crate::Install,
        plugins: Vec<Box<dyn ServerPlugin>>,
    ) -> crate::Result {
        run_with_hooks(
            install,
            ServerHooks {
                plugins,
                ..Default::default()
            },
        )
    }

    pub fn run_with_hooks(install: crate::Install, hooks: ServerHooks) -> crate::Result {
        crate::run_identified(install, None, hooks)
    }
}

#[cfg(all(
    any(feature = "client", feature = "server", feature = "offline"),
    not(target_os = "android")
))]
pub fn run_build(install: Install, code_id: &'static str) -> Result {
    run_identified(
        install,
        Some(code_id),
        #[cfg(feature = "server")]
        server::ServerHooks::default(),
    )
}

#[cfg(all(
    any(feature = "client", feature = "server", feature = "offline"),
    not(target_os = "android")
))]
fn run_identified(
    install: Install,
    code_id: Option<&'static str>,
    #[cfg(feature = "server")] hooks: server::ServerHooks,
) -> Result {
    #[cfg(feature = "client")]
    const ROLE: Role = Role::Client;
    #[cfg(feature = "server")]
    const ROLE: Role = Role::Server;
    #[cfg(feature = "offline")]
    const ROLE: Role = Role::Solo;
    if let Some(path) = describe_path(std::env::args().skip(1)) {
        return describe(install, ROLE, &path);
    }
    wait_for_debugger();
    if let Some(session) = HeadlessSession::from_args(std::env::args().skip(1))? {
        return session.run(install, ROLE);
    }
    #[cfg(feature = "client")]
    return asterune_player::main_built(
        Some(install),
        asterune_player::PlayerRole::Client,
        code_id,
    )
    .map_err(Into::into);
    #[cfg(feature = "offline")]
    return asterune_player::main_built(
        Some(install),
        asterune_player::PlayerRole::Offline,
        code_id,
    )
    .map_err(Into::into);
    #[cfg(feature = "server")]
    {
        let _ = code_id;
        asterune_server::main_with_hooks(Some(install), hooks);
    }
}

#[cfg(all(
    any(feature = "client", feature = "server", feature = "offline"),
    not(target_os = "android")
))]
fn wait_for_debugger() {
    const RUST_FILE: u64 = 1 << 62;
    let Some(settings) = asterune_env::DEBUG.string() else {
        return;
    };
    let rust = serde_json::from_str::<serde_json::Value>(&settings)
        .ok()
        .and_then(|settings| {
            settings["breakpoints"].as_object().map(|files| {
                files.iter().any(|(uid, lines)| {
                    uid.parse::<u64>().is_ok_and(|uid| uid & RUST_FILE != 0)
                        && lines.as_array().is_some_and(|lines| !lines.is_empty())
                })
            })
        })
        .unwrap_or(false);
    if !rust {
        return;
    }
    let patience = std::time::Duration::from_secs(10);
    #[cfg(windows)]
    {
        wait_for_windows_debugger(patience);
    }
    #[cfg(not(windows))]
    {
        let started = std::time::Instant::now();
        while !debugger_attached() && started.elapsed() < patience {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(all(
    windows,
    any(feature = "client", feature = "server", feature = "offline")
))]
fn wait_for_windows_debugger(patience: std::time::Duration) {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            attributes: *const c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let name: Vec<u16> = format!(r"Local\AsteruneDebuggerReady-{}", std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: `name` is NUL-terminated; the handle is closed once.
    unsafe {
        let event = CreateEventW(std::ptr::null(), 1, 0, name.as_ptr());
        if event.is_null() {
            return;
        }
        WaitForSingleObject(event, patience.as_millis() as u32);
        CloseHandle(event);
    }
}

#[cfg(all(
    any(feature = "client", feature = "server", feature = "offline"),
    not(target_os = "android"),
    not(windows)
))]
fn debugger_attached() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/self/status").is_ok_and(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("TracerPid:"))
                .is_some_and(|pid| pid.trim() != "0")
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

#[cfg(all(
    any(feature = "client", feature = "server", feature = "offline"),
    not(target_os = "android")
))]
fn describe_path(args: impl IntoIterator<Item = String>) -> Option<std::path::PathBuf> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--describe" {
            return args.next().map(Into::into);
        }
    }
    None
}

pub fn describe(install: Install, role: Role, path: &std::path::Path) -> Result {
    let mut app = App::new(role);
    install(&mut app)?;
    let text = asterune_game_core::instance::ecs::cooked::describe(app.components());
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}

pub fn read_description(text: &str) -> std::result::Result<Vec<world_api::ComponentDef>, String> {
    asterune_game_core::instance::ecs::cooked::read_described(text)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeadlessSession {
    pub ticks: u32,
    pub dt: f32,
    pub restore: Option<std::path::PathBuf>,
    pub snapshot: Option<std::path::PathBuf>,
    pub game: Option<std::path::PathBuf>,
    pub log: Option<String>,
}

impl HeadlessSession {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Option<Self>> {
        let mut session = Self {
            ticks: 600,
            dt: 1.0 / 60.0,
            ..Self::default()
        };
        let mut headless = false;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
            match arg.as_str() {
                "--headless" => headless = true,
                "--ticks" => {
                    session.ticks = value("--ticks")?
                        .parse()
                        .map_err(|_| "--ticks needs a number")?
                }
                "--restore" => session.restore = Some(value("--restore")?.into()),
                "--snapshot" => session.snapshot = Some(value("--snapshot")?.into()),
                "--game" => session.game = Some(value("--game")?.into()),
                "--log" => session.log = Some(value("--log")?),
                "--verbose" => session.log = Some("debug".to_owned()),
                _ => {}
            }
        }
        Ok(headless.then_some(session))
    }

    pub fn run(&self, install: Install, role: Role) -> Result {
        let started = std::time::Instant::now();
        asterune_log::init(asterune_log::Config {
            program: "headless".into(),
            product: format!("Asterune {} headless ({role:?})", asterune_version::VERSION),
            directory: None,
            header: Vec::new(),
            filter: self.log.clone(),
            console: asterune_log::Console::Auto,
        });
        let mut providers = headless_providers();
        let world = match &self.restore {
            Some(path) => {
                let bytes =
                    std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
                let snapshot = asterune_game_core::restore::WorldSnapshot::from_bytes(&bytes)?;
                let (world, report) = asterune_game_core::World::restore(
                    snapshot,
                    role,
                    &asterune_core_scripts::native::all(),
                    install,
                )?;
                for line in report.lines() {
                    println!("asterune: {line}");
                }
                println!(
                    "asterune: restored {} declared values in {:.1} ms",
                    report.restored.len(),
                    started.elapsed().as_secs_f64() * 1000.0
                );
                world
            }
            None => {
                let mut world = match &self.game {
                    Some(path) => place_world(path, role)?,
                    None => asterune_game_core::World::new(),
                };
                providers.attach(&mut world);
                world.install_game(role, &asterune_core_scripts::native::all(), install)?;
                world
            }
        };
        let channel = providers.announce(asterune_game_core::live_settings::SessionInfo {
            pid: std::process::id(),
            role: format!("{role:?}").to_lowercase(),
            project: asterune_env::PROJECT.path(),
            place: String::new(),
        });
        let world = run_frames(world, role, self.ticks, self.dt, channel, &mut providers)?;
        if let Some(path) = &self.snapshot {
            std::fs::write(path, world.capture()?.to_bytes()?)
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
        println!(
            "asterune: ran {} ticks headless in {:.2} s ({} instances, {} entities)",
            self.ticks,
            started.elapsed().as_secs_f64(),
            world.instances().len(),
            world.entities().len()
        );
        Ok(())
    }
}

fn place_world(path: &std::path::Path, role: Role) -> Result<asterune_game_core::World> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let bundled = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("astg"));
    let astx = if bundled {
        let bundle = asterune_game_core::game::load_bundle(&bytes)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        bundle
            .start()
            .bytes()
            .map_err(|error| format!("{}: {error}", path.display()))?
    } else {
        bytes.into()
    };
    let arena = asterune_game_core::serialize::load_astx(&astx)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let context = if role == Role::Client {
        asterune_game_core::datamodel::RuntimeContext::Client
    } else {
        asterune_game_core::datamodel::RuntimeContext::Server
    };
    Ok(
        asterune_game_core::World::from_instance_arena(context, arena)
            .map_err(|error| format!("{}: {error}", path.display()))?,
    )
}

pub fn run_headless(
    install: Install,
    role: Role,
    frames: u32,
    dt: f32,
) -> Result<asterune_game_core::World> {
    run_headless_with(install, role, frames, dt, headless_providers())
}

pub fn run_headless_with(
    install: Install,
    role: Role,
    frames: u32,
    dt: f32,
    mut providers: providers::Providers,
) -> Result<asterune_game_core::World> {
    let mut world = asterune_game_core::World::new();
    providers.attach(&mut world);
    world.install_game(role, &asterune_core_scripts::native::all(), install)?;
    run_frames(world, role, frames, dt, None, &mut providers)
}

pub mod testing {
    use super::*;

    pub struct TestGame {
        world: Option<asterune_game_core::World>,
        role: Role,
        dt: f32,
        providers: providers::Providers,
        next_player: i64,
    }

    pub fn build_role() -> Role {
        if cfg!(feature = "server") {
            Role::Server
        } else if cfg!(feature = "client") {
            Role::Client
        } else {
            Role::Solo
        }
    }

    impl TestGame {
        pub fn new(install: Install) -> Self {
            Self::with_role(install, build_role())
        }

        pub fn with_role(install: Install, role: Role) -> Self {
            Self::start(install, role, asterune_game_core::World::new())
        }

        pub fn with_place(install: Install, place: &[u8]) -> Self {
            let arena = asterune_game_core::serialize::load_astx(place)
                .unwrap_or_else(|error| panic!("the place does not load: {error}"));
            Self::in_arena(install, arena)
        }

        pub fn from_project(install: Install, root: impl AsRef<std::path::Path>) -> Self {
            let root = root.as_ref();
            let manifest = asterune_game_core::game::read_manifest(root)
                .unwrap_or_else(|error| panic!("{} is not a project: {error}", root.display()));
            Self::from_project_place(install, root, &manifest.start)
        }

        pub fn from_project_place(
            install: Install,
            root: impl AsRef<std::path::Path>,
            key: &str,
        ) -> Self {
            let root = root.as_ref();
            asterune_game_core::blobs::set_project_dir(Some(root.to_path_buf()));
            let built = asterune_game_core::game::build_scene_world(root, key)
                .unwrap_or_else(|error| panic!("place '{key}' does not load: {error}"));
            Self::in_arena_with(install, built.instances().share(), |world| {
                world.set_scene_source(std::sync::Arc::new(
                    asterune_game_core::scene::live::ProjectScenes::new(root),
                ));
                world.adopt_main_scene(key);
            })
        }

        fn in_arena(install: Install, arena: asterune_game_core::instance::InstanceArena) -> Self {
            Self::in_arena_with(install, arena, |_| {})
        }

        fn in_arena_with(
            install: Install,
            arena: asterune_game_core::instance::InstanceArena,
            prepare: impl FnOnce(&mut asterune_game_core::World),
        ) -> Self {
            let context = if build_role() == Role::Client {
                asterune_game_core::datamodel::RuntimeContext::Client
            } else {
                asterune_game_core::datamodel::RuntimeContext::Server
            };
            let mut world = asterune_game_core::World::from_instance_arena(context, arena)
                .unwrap_or_else(|error| panic!("the place does not load: {error}"));
            prepare(&mut world);
            Self::start(install, build_role(), world)
        }

        fn start(install: Install, role: Role, mut world: asterune_game_core::World) -> Self {
            let providers = providers::Providers::doubles();
            providers.attach(&mut world);
            if let Err(error) =
                world.install_game(role, &asterune_core_scripts::native::all(), install)
            {
                panic!("the game's install failed: {error}");
            }
            Self {
                world: Some(world),
                role,
                dt: 1.0 / 60.0,
                providers,
                next_player: 1,
            }
        }

        pub fn role(&self) -> Role {
            self.role
        }

        pub fn step(&mut self, frames: u32) -> &mut Self {
            if let Err(error) = self.try_step(frames) {
                panic!("{error}");
            }
            self
        }

        pub fn try_step(&mut self, frames: u32) -> Result {
            let world = self.world.take().expect("a world");
            let mut kept = None;
            let result = run_frames_keeping(
                world,
                self.role,
                frames,
                self.dt,
                &mut self.providers,
                &mut kept,
            );
            self.world = kept;
            result
        }

        pub fn join(&mut self, name: &str) -> i64 {
            let id = self.next_player;
            self.next_player += 1;
            let world = self.world.as_mut().expect("a world");
            world.data_model.on_player_join(id, name);
            if self.role == Role::Solo && world.local_player_id().is_none() {
                world.set_local_player_id(Some(id));
            }
            world.note_player_joined(id);
            id
        }

        pub fn send<R: Remote>(&mut self, _remote: R, from: Option<i64>, args: R::Args) {
            let world = self.world.as_mut().expect("a world");
            let remote = {
                let scene = world_api::WorldRead::new(world);
                let shared = scene.shared().ok();
                shared.and_then(|shared| {
                    scene
                        .find_first_child::<world_api::RemoteEvent>(shared, R::NAME)
                        .ok()
                        .flatten()
                })
            };
            let Some(remote) = remote else {
                panic!(
                    "the remote {} is not declared (the game declares it with scene.declare_remote)",
                    R::NAME
                );
            };
            world.receive_remote_event(
                remote.id(),
                from,
                asterune_game_core::world_api::IntoRemoteArgs::into_remote_args(args),
            );
        }

        pub fn read(&self) -> WorldRead<'_> {
            WorldRead::new(self.world.as_ref().expect("a world"))
        }

        pub fn scene(&mut self) -> WorldEdit<'_> {
            WorldEdit::new(self.world.as_mut().expect("a world"))
        }

        pub fn world(&mut self) -> &mut asterune_game_core::World {
            self.world.as_mut().expect("a world")
        }

        pub fn resource<T: Send + Sync + 'static>(&mut self) -> Option<&T> {
            self.world
                .as_mut()
                .and_then(|world| world.native_mut())
                .and_then(|native| native.resources().get::<T>())
        }
    }
}

pub fn headless_providers() -> providers::Providers {
    providers::Providers::in_memory().with_sessions(providers::LocalSessions)
}

fn run_frames_keeping(
    world: asterune_game_core::World,
    role: Role,
    frames: u32,
    dt: f32,
    providers: &mut providers::Providers,
    kept: &mut Option<asterune_game_core::World>,
) -> Result {
    let shared = std::rc::Rc::new(std::cell::RefCell::new(None));
    let result = run_frames_into(
        world,
        role,
        frames,
        dt,
        None,
        providers,
        Some(shared.clone()),
    );
    *kept = shared.borrow_mut().take();
    result.map(|_| ())
}

fn run_frames(
    world: asterune_game_core::World,
    role: Role,
    frames: u32,
    dt: f32,
    channel: Option<asterune_game_core::live_settings::SessionChannel>,
    providers: &mut providers::Providers,
) -> Result<asterune_game_core::World> {
    run_frames_into(world, role, frames, dt, channel, providers, None)
        .map(|world| world.expect("kept"))
}

type Kept = std::rc::Rc<std::cell::RefCell<Option<asterune_game_core::World>>>;

fn run_frames_into(
    world: asterune_game_core::World,
    role: Role,
    frames: u32,
    dt: f32,
    mut channel: Option<asterune_game_core::live_settings::SessionChannel>,
    providers: &mut providers::Providers,
    keep: Option<Kept>,
) -> Result<Option<asterune_game_core::World>> {
    use asterune_game_core::WorldRef;
    use asterune_game_core::schedule::{Frame, FrameHost, HostSystem, run_frame};
    use asterune_game_core::world::SimulationAuthority;

    struct Headless(WorldRef);

    impl FrameHost for Headless {
        fn scripts(&self) -> Option<&dyn asterune_game_core::schedule::ScriptRuntime> {
            None
        }

        fn world(&self) -> &WorldRef {
            &self.0
        }

        fn run(&mut self, _: HostSystem, _: &mut Frame) {}
    }

    let mut host = Headless(WorldRef::new(world));
    for _ in 0..frames {
        if let Some(channel) = &mut channel {
            channel.poll(&mut host.0.borrow_mut());
        }
        let mut frame = Frame::new(dt, role).with_world_step(dt, SimulationAuthority::Standalone);
        run_frame(&mut host, &mut frame);
        let side = if role == Role::Client {
            providers::Side::Client
        } else {
            providers::Side::Authority
        };
        providers.settle(&mut host.0.borrow_mut(), side);
        if role == Role::Solo {
            let mut world = host.0.borrow_mut();
            let local = world.local_player_id();
            world.deliver_local_remotes(local);
        }
        let failed = host
            .0
            .borrow_mut()
            .native_mut()
            .and_then(|native| native.take_errors().into_iter().next());
        if let Some((_, error)) = failed {
            if let Some(keep) = &keep {
                *keep.borrow_mut() = Some(std::mem::replace(
                    &mut *host.0.borrow_mut(),
                    asterune_game_core::World::new(),
                ));
            }
            return Err(error.into());
        }
    }
    let world = std::mem::replace(&mut *host.0.borrow_mut(), asterune_game_core::World::new());
    match keep {
        Some(keep) => {
            *keep.borrow_mut() = Some(world);
            Ok(None)
        }
        None => Ok(Some(world)),
    }
}

#[cfg(test)]
mod headless_tests {
    use super::HeadlessSession;

    #[test]
    fn headless_run_accepts_place_and_log_filter() {
        let args = [
            "--game",
            "world.astx",
            "--headless",
            "--ticks",
            "30",
            "--log",
            "info",
        ]
        .map(String::from);
        let session = HeadlessSession::from_args(args).unwrap().expect("headless");
        assert_eq!(session.ticks, 30);
        assert_eq!(
            session.game.as_deref(),
            Some(std::path::Path::new("world.astx"))
        );
        assert_eq!(session.log.as_deref(), Some("info"));
        let verbose = HeadlessSession::from_args(["--headless", "--verbose"].map(String::from))
            .unwrap()
            .unwrap();
        assert_eq!(verbose.log.as_deref(), Some("debug"));
        assert!(
            HeadlessSession::from_args(["--game", "world.astx"].map(String::from))
                .unwrap()
                .is_none()
        );
    }
}
