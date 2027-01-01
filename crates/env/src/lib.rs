use std::ffi::OsString;
use std::path::PathBuf;
use std::str::FromStr;

#[cfg(target_family = "wasm")]
pub mod page {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    static GIVEN: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

    pub fn set(name: &str, value: &str) {
        if let Ok(mut given) = GIVEN.lock() {
            given.insert(name.to_owned(), value.to_owned());
        }
    }

    pub(super) fn get(name: &str) -> Option<String> {
        GIVEN.lock().ok()?.get(name).cloned()
    }
}

#[derive(Debug)]
pub struct Var {
    name: &'static str,
    doc: &'static str,
}

impl Var {
    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn doc(&self) -> &'static str {
        self.doc
    }

    pub fn os(&self) -> Option<OsString> {
        #[cfg(target_family = "wasm")]
        return page::get(self.name).map(OsString::from);
        #[cfg(not(target_family = "wasm"))]
        std::env::var_os(self.name)
    }

    pub fn is_set(&self) -> bool {
        self.os().is_some()
    }

    pub fn string(&self) -> Option<String> {
        let value = self.os()?.into_string().ok()?;
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.os()
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    }

    pub fn parse<T: FromStr>(&self) -> Option<T> {
        self.string()?.parse().ok()
    }

    pub fn toggle(&self) -> Option<bool> {
        let value = self.os()?;
        let value = value.to_string_lossy();
        let off = ["", "0", "false", "no", "off"]
            .iter()
            .any(|off| value.trim().eq_ignore_ascii_case(off));
        Some(!off)
    }

    pub fn flag(&self) -> bool {
        self.toggle().unwrap_or(false)
    }
}

#[derive(Debug)]
pub struct Family {
    pub prefix: &'static str,
    pub doc: &'static str,
}

#[derive(Debug)]
pub struct Section {
    pub title: &'static str,
    pub vars: &'static [&'static Var],
}

macro_rules! vars {
    ($(
        section $title:literal {
            $( #[doc = $doc:literal] $(#[doc = $more:literal])* $ident:ident = $name:literal; )*
        }
    )*) => {
        $($(
            #[doc = $doc]
            $(#[doc = $more])*
            pub const $ident: Var = Var {
                name: $name,
                doc: concat!($doc $(, "\n", $more)*),
            };
        )*)*

        pub const SECTIONS: &[Section] = &[$(
            Section { title: $title, vars: &[$(&$ident),*] },
        )*];
    };
}

vars! {
    section "Logging" {
        /// Comma-separated `area=level` log filter directives (`debug`,
        /// `asterune=debug`, `engine.render=trace,net=debug`). Area names match
        /// those printed in log lines; `asterune` matches all Asterune areas.
        /// Overrides Studio and player log settings.
        LOG = "ASTERUNE_LOG";
        /// Directory for session logs and crash reports, overriding the default
        /// per-user logs directory.
        LOG_DIR = "ASTERUNE_LOG_DIR";
        /// Explicit file path for this process's log output instead of creating
        /// a session file in the logs directory; set to `off` to disable file
        /// logging.
        LOG_FILE = "ASTERUNE_LOG_FILE";
        /// Terminal log format: `text` (default) or `json` (one JSON object per
        /// line).
        LOG_FORMAT = "ASTERUNE_LOG_FORMAT";
    }

    section "Running a game" {
        /// Execution context for a standalone place without a server: `studio`,
        /// `client`, or `server` (default).
        CONTEXT = "ASTERUNE_CONTEXT";
        /// Astra script run as the place in a development build, overriding the
        /// supplied place argument.
        ENGINE_SCRIPT = "ASTERUNE_ENGINE_SCRIPT";
        /// Window size in pixels as `WIDTHxHEIGHT` (minimum 16×16; defaults to
        /// `1280x720`).
        RESOLUTION = "ASTERUNE_RESOLUTION";
        /// Opens the window hidden for automated captures and benchmarks.
        HEADLESS = "ASTERUNE_HEADLESS";
        /// Exits automatically after the specified number of seconds.
        EXIT_AFTER = "ASTERUNE_EXIT_AFTER";
        /// Advances simulation by a fixed delta in seconds per frame instead of
        /// wall-clock time for deterministic runs.
        FIXED_TIMESTEP = "ASTERUNE_FIXED_TIMESTEP";
        /// Frame index on which a solo client's local player joins (defaults to
        /// after a short warm-up).
        JOIN_FRAME = "ASTERUNE_JOIN_FRAME";
        /// Scripted input playback as `;`-separated `frame:action` entries:
        /// `key,W,down` (or `up`), `look,DX,DY` (relative mouse delta in pixels
        /// for camera rotation), `move,X,Y`, `click,X,Y`, `lclick,down`,
        /// `rclick,down`, and `scroll,LINES`. Works headless without a visible
        /// window.
        INPUT = "ASTERUNE_INPUT";
        /// Number of physics worker threads (defaults to CPU core count, capped
        /// at 4).
        PHYSICS_THREADS = "ASTERUNE_PHYSICS_THREADS";
        /// Comma-separated names of `Object`s with a `RigidBody` whose
        /// replicated motion the client logs as updates arrive.
        NET_TRACE = "ASTERUNE_NET_TRACE";
        /// When set to `1`, development builds reload bundled Astra scripts
        /// (core, character, and player scripts) on every install instead of
        /// once per process; when set to a directory path laid out like the
        /// repository checkout, reads scripts from that directory. Does not
        /// apply to trusted Studio editor scripts.
        LIVE_SCRIPTS = "ASTERUNE_LIVE_SCRIPTS";
        /// Absolute path to a project's `assets/` directory used to resolve
        /// `asset://` URIs in processes launched without opening the full
        /// project (playtests, exported games).
        PROJECT_ASSETS = "ASTERUNE_PROJECT_ASSETS";
        /// Absolute path to a project directory whose `blobs/` and
        /// `.asterune/cache/` are used to resolve meshes in processes launched
        /// without opening the full project (playtests, `asterune run`).
        PROJECT_DIR = "ASTERUNE_PROJECT_DIR";
        /// Path to a `natives.json` manifest listing native modules for a
        /// dedicated server, overriding the file beside the executable (used by
        /// Studio multiplayer playtests to point to the latest project build).
        NATIVES_LIST = "ASTERUNE_NATIVES_LIST";
        /// Content-addressed package cache directory, overriding the default
        /// user cache folder (`<cache>/asterune/packages`).
        PACKAGE_CACHE = "ASTERUNE_PACKAGE_CACHE";
        /// Directory for bundled engine packages (`@asterune/*`), overriding
        /// the installation directory.
        BUNDLED_PACKAGES = "ASTERUNE_BUNDLED_PACKAGES";
        /// Path to a developer shader overlay mapping built-in shader IDs to
        /// replacement files; applied after project overrides
        /// (`runtime.shaders`) and hot-reloaded on change.
        SHADER_OVERLAY = "ASTERUNE_SHADER_OVERLAY";
        /// Build-time flag: `1` embeds built-in shaders into development
        /// profiles (`dev`, `test`, `release`), which otherwise load them from
        /// the source tree on first use so shader edits do not trigger
        /// recompilation. Distributed profiles (`dist`, `shipping`) and
        /// non-desktop targets always embed shaders.
        EMBED_SHADERS = "ASTERUNE_EMBED_SHADERS";
        /// Build-time flag: `1` embeds bundled Astra packages and Studio
        /// translations into development profiles, which otherwise load them
        /// from the source tree like `ASTERUNE_EMBED_SHADERS`.
        EMBED_SCRIPTS = "ASTERUNE_EMBED_SCRIPTS";
        /// Frame index at which to rebuild the renderer (matching a shader
        /// reload); used by the gallery to verify reloads preserve visual
        /// output.
        RENDERER_RELOAD_AT = "ASTERUNE_RENDERER_RELOAD_AT";
        /// Project directory recorded by a running game (set by Studio Play or
        /// `asterune run`) so `asterune config --live` can associate the
        /// session with its project.
        PROJECT = "ASTERUNE_PROJECT";
        /// Path to the client settings file, overriding the default per-user
        /// location.
        SETTINGS_PATH = "ASTERUNE_SETTINGS_PATH";
        /// Set by Studio when launching a playtest in debug mode: any value
        /// other than `0` stops execution on script errors.
        DEBUG = "ASTERUNE_DEBUG";
        /// Set by Studio when launching a profiled playtest: JSON profiler
        /// sampling configuration.
        PROFILE = "ASTERUNE_PROFILE";
        /// Set by Studio for playtest child processes: token tagging structured
        /// log records read back into Studio's Output panel.
        LOG_PIPE = "ASTERUNE_LOG_PIPE";
        /// Set by Studio for playtests in development builds: enables in-game
        /// dev tools with initial JSON state
        /// (`{"overlays":["unit"],"debugView":3}`; pass `{"enabled":false}` to
        /// disable).
        DEV_TOOLS = "ASTERUNE_DEV_TOOLS";
        /// Output directory used by the in-game Explorer in development builds
        /// when saving snapshots.
        DEV_SAVE_DIR = "ASTERUNE_DEV_SAVE_DIR";
        /// Set by Studio when inspecting a playtest: directory where the game
        /// writes live snapshots for Studio's Live Explorer and accepts pause
        /// and step commands.
        INSPECT = "ASTERUNE_INSPECT";
        /// Set by Studio for viewport-embedded playtests: JSON configuration
        /// (`{"frames":path,"width","height","scale"}`) directing the game to
        /// render offscreen into shared memory and receive input from Studio.
        EMBED = "ASTERUNE_EMBED";
    }

    section "Display and input" {
        /// Forces window chrome theme (`dark` or `light`) regardless of OS
        /// preference, and sets the color scheme for `asterune` CLI output.
        THEME = "ASTERUNE_THEME";
        /// Overrides Studio's Wayland window decoration style (`kde`, `gnome`,
        /// or `plain`) regardless of the active desktop environment.
        WINDOW_FRAME = "ASTERUNE_WINDOW_FRAME";
        /// UI scale factor as a number, or `fit:WIDTHxHEIGHT` to compute the
        /// scale that fits that logical resolution inside the window.
        GUI_SCALE = "ASTERUNE_GUI_SCALE";
        /// Emulates touch input using the mouse pointer.
        EMULATE_TOUCH = "ASTERUNE_EMULATE_TOUCH";
        /// Enables 10-foot UI layout mode for television displays.
        TEN_FOOT = "ASTERUNE_TEN_FOOT";
        /// Logs GUI layout duration every N frames.
        GUI_TRACE = "ASTERUNE_GUI_TRACE";
        /// Displays the frame-statistics overlay.
        FRAME_OVERLAY = "ASTERUNE_FRAME_OVERLAY";
    }

    section "Rendering" {
        /// Graphics backend override: `vulkan`, `gl`, `metal`, or `dx12` (tries
        /// supported backends in platform order when unset).
        GPU_BACKEND = "ASTERUNE_GPU_BACKEND";
        /// Pins swapchain present mode (`fifo`, `mailbox`, or `immediate`),
        /// overriding the in-app VSync setting.
        PRESENT_MODE = "ASTERUNE_PRESENT_MODE";
        /// Anti-aliasing override: `taa`, `msaa_taa`, `msaa`, `smaa_t2x`,
        /// `smaa`, `fxaa`, or `off`.
        ANTI_ALIASING = "ASTERUNE_ANTI_ALIASING";
        /// Pins MSAA sample count (`1`, `2`, `4`, or `8`), overriding the
        /// quality profile.
        MSAA = "ASTERUNE_MSAA";
        /// Overrides the 3D viewport render scale.
        RENDER_SCALE = "ASTERUNE_RENDER_SCALE";
        /// Enables (`on`/`1`) or disables (`off`/`0`) dynamic resolution,
        /// overriding settings.
        DYNAMIC_RESOLUTION = "ASTERUNE_DYNAMIC_RESOLUTION";
        /// Target frame time in milliseconds for dynamic resolution scaling.
        DYNAMIC_RESOLUTION_BUDGET_MS = "ASTERUNE_DYNAMIC_RESOLUTION_BUDGET_MS";
        /// Pins shadow map quality (`low`, `medium`, `high`, `ultra`, or an
        /// explicit resolution), overriding the quality profile.
        SHADOW_QUALITY = "ASTERUNE_SHADOW_QUALITY";
        /// Maximum shadow draw distance in meters (must exceed 2.24).
        SHADOW_DISTANCE = "ASTERUNE_SHADOW_DISTANCE";
        /// Set to `0` to disable screen-space passes (SSAO and SSR).
        SCREEN_SPACE = "ASTERUNE_SCREEN_SPACE";
        /// Overrides GPU culling (`0` off, `1` on) regardless of quality
        /// profile.
        GPU_CULLING = "ASTERUNE_GPU_CULLING";
        /// Set to `0` to fall back to CPU character skinning for comparison.
        GPU_SKINNING = "ASTERUNE_GPU_SKINNING";
        /// Light culling algorithm: `tree` (or `bvh`) versus the default
        /// clustered grid.
        LIGHT_CULLING = "ASTERUNE_LIGHT_CULLING";
        /// Rebuilds the light culling grid every N frames (1 or more),
        /// overriding the quality profile.
        LIGHT_GRID_DUTY = "ASTERUNE_LIGHT_GRID_DUTY";
        /// Maximum simultaneous active particles, overriding the quality
        /// profile.
        PARTICLE_LIMIT = "ASTERUNE_PARTICLE_LIMIT";
        /// Disables BC texture compression for materials even when supported by
        /// the GPU.
        DISABLE_BC_MATERIALS = "ASTERUNE_DISABLE_BC_MATERIALS";
        /// Set to `0` to disable the on-disk graphics pipeline cache.
        PIPELINE_CACHE = "ASTERUNE_PIPELINE_CACHE";
        /// Set to `0` to disable caching compiled Astra bytecode in the
        /// temporary directory between runs of the same executable.
        ASTRA_CACHE = "ASTERUNE_ASTRA_CACHE";
        /// Submits GPU command buffers synchronously on the render thread
        /// instead of using a dedicated submission thread.
        SYNC_SUBMIT = "ASTERUNE_SYNC_SUBMIT";
        /// Controls world shader variant compilation: `0`/`off` uses only the
        /// general shader; `sync` compiles specialized variants synchronously
        /// before rendering.
        WORLD_VARIANTS = "ASTERUNE_WORLD_VARIANTS";
        /// `world,screen` feature bitmask forced off across all world shader
        /// variants for bisecting rendering bugs.
        WORLD_FORCE_OFF = "ASTERUNE_WORLD_FORCE_OFF";
        /// Set to `1` to time each labeled GPU pass individually and emit
        /// `gpu_scopes` in performance reports.
        GPU_SCOPES = "ASTERUNE_GPU_SCOPES";
        /// Selects a numeric renderer debug view (`0` is the normal scene
        /// render).
        DEBUG_VIEW = "ASTERUNE_DEBUG_VIEW";
        /// Overrides dynamic global illumination (`0` off, `1` on), ignoring
        /// the quality preset and place configuration.
        DYNAMIC_GI = "ASTERUNE_DYNAMIC_GI";
        /// Overrides hardware ray queries: `0` disables them (reflections fall
        /// back to screen-space tracing); `1` forces them on; unset follows
        /// settings (disabled by default on Apple M1/M2 without hardware RT).
        RAY_TRACING = "ASTERUNE_RAY_TRACING";
        /// Reflection rays per traced texel for glossy surfaces (1–4),
        /// overriding the quality preset.
        REFLECTION_RAYS = "ASTERUNE_REFLECTION_RAYS";
        /// Controls the sun's far shadow cascade past the view cascades: `0`
        /// disables it for A/B comparison; unset or `1` enables it.
        FAR_SHADOWS = "ASTERUNE_FAR_SHADOWS";
        /// Overrides place local exposure as `highlight,shadow[,detail]`
        /// contrast scales (`0.8,0.8` matches Unreal game templates; `1`
        /// disables local exposure).
        LOCAL_EXPOSURE = "ASTERUNE_LOCAL_EXPOSURE";
        /// Diagnostic dump for dynamic GI: `x,y,z;nx,ny,nz;ex,ey,ez[;cascade]`
        /// (surface point, normal, and eye position) logs the eight surrounding
        /// GI probes (position, state, visibility terms, weight, radiance) once
        /// per second.
        GI_PROBE_DUMP = "ASTERUNE_GI_PROBE_DUMP";
        /// Replaces the main render with a dynamic GI debug visualization:
        /// `voxels` (albedo), `light` (voxel radiance), `sdf` (distance field
        /// steps), or `probes` (light probes only).
        GI_DEBUG = "ASTERUNE_GI_DEBUG";
        /// Enables experimental screen-probe GI gathering (disabled by
        /// default).
        SCREEN_PROBES = "ASTERUNE_SCREEN_PROBES";
        /// Output directory for impostor comparison images generated by the
        /// editor foliage test.
        IMPOSTOR_PICTURES = "ASTERUNE_IMPOSTOR_PICTURES";
        /// Output directory where the editor tools demo test writes its
        /// generated place (used to build `tests/projects/editor-tools`).
        WRITE_DEMO = "ASTERUNE_WRITE_DEMO";
        /// Directory containing `*.astmat` files used as the material library
        /// instead of the installed library.
        MATERIAL_LIBRARY = "ASTERUNE_MATERIAL_LIBRARY";
    }

    section "Captures and benchmarks" {
        /// Output directory for UI, prompt, splash, and integration capture
        /// tests.
        CAPTURE = "ASTERUNE_CAPTURE";
        /// File path where the rendered frame is saved as a PNG on the capture
        /// frame (in web builds, files written under `/downloads` trigger a
        /// browser download).
        CAPTURE_PATH = "ASTERUNE_CAPTURE_PATH";
        /// Frame index to capture (defaults to `120`).
        CAPTURE_FRAME = "ASTERUNE_CAPTURE_FRAME";
        /// Comma-separated frame numbers and `first-last[/step]` ranges to
        /// capture. Writes numbered files beside `ASTERUNE_CAPTURE_PATH`
        /// (`shot.00120.png`) and exits after the final frame.
        CAPTURE_FRAMES = "ASTERUNE_CAPTURE_FRAMES";
        /// Hides UI in captures: `1` hides all UI, `screen` hides place UI, and
        /// `core` hides engine UI.
        CAPTURE_HIDE_UI = "ASTERUNE_CAPTURE_HIDE_UI";
        /// Leaves the Object the local player controls out of captures, with
        /// everything under it, whatever drives the camera.
        CAPTURE_HIDE_AVATAR = "ASTERUNE_CAPTURE_HIDE_AVATAR";
        /// Fixed camera pose as `ex,ey,ez:tx,ty,tz` (eye position and target
        /// point).
        CAPTURE_VIEW = "ASTERUNE_CAPTURE_VIEW";
        /// JSON payload passed by the client when joining a server (read in
        /// `Players.Joining` via `player:GetJoinPayload()`).
        JOIN_PAYLOAD = "ASTERUNE_JOIN_PAYLOAD";
        /// Benchmark camera path: `overview`, `orbit[:seconds]`,
        /// `ground[:seconds]`, or
        /// `track:eye:target:velocity[:target velocity]` (each vector `x,y,z`;
        /// velocities in meters per second) for linear motion.
        BENCH_CAMERA = "ASTERUNE_BENCH_CAMERA";
        /// `x,y,z[:seconds]`: after `seconds`, evaluates LODs and shadow maps
        /// for a virtual viewpoint moving at this velocity (meters per second)
        /// while the rendered camera stays fixed, isolating LOD popping.
        LOD_WALK = "ASTERUNE_LOD_WALK";
        /// Output file path for a performance report.
        PERF_PATH = "ASTERUNE_PERF_PATH";
        /// Measurement duration for a performance run in seconds (defaults to
        /// `10` when `ASTERUNE_PERF_PATH` is set).
        PERF_SECONDS = "ASTERUNE_PERF_SECONDS";
        /// Number of warm-up frames skipped before recording performance
        /// measurements (defaults to `60`).
        PERF_WARMUP_FRAMES = "ASTERUNE_PERF_WARMUP_FRAMES";
    }

    section "VR" {
        /// `1` launches in VR mode; `simulate` launches the desktop VR
        /// simulator instead of connecting to a headset.
        VR = "ASTERUNE_VR";
        /// Multiplier applied to the headset's recommended render resolution.
        VR_RESOLUTION = "ASTERUNE_VR_RESOLUTION";
        /// Requested headset refresh rate in Hz (defaults to `90`).
        VR_REFRESH = "ASTERUNE_VR_REFRESH";
        /// Desktop mirror window redraw rate in Hz (defaults to `60`).
        VR_MIRROR_HZ = "ASTERUNE_VR_MIRROR_HZ";
        /// Output directory for per-eye VR frame captures.
        VR_CAPTURE = "ASTERUNE_VR_CAPTURE";
    }

    section "Internal subprocesses and crash handling" {
        /// JSON prompt payload passed internally to a dialog helper process.
        PROMPT = "ASTERUNE_PROMPT";
        /// JSON splash configuration passed internally by Studio to its splash
        /// process.
        SPLASH = "ASTERUNE_SPLASH";
        /// Path to the crash report displayed by the crash-dialog subprocess.
        CRASH_REPORT = "ASTERUNE_CRASH_REPORT";
        /// Application display name shown in the crash dialog.
        CRASH_APP = "ASTERUNE_CRASH_APP";
        /// Recovery status message shown in the crash dialog describing saved
        /// work.
        CRASH_NOTE = "ASTERUNE_CRASH_NOTE";
        /// Command executed by the crash dialog's **Relaunch** button.
        CRASH_RELAUNCH = "ASTERUNE_CRASH_RELAUNCH";
        /// Suppresses the crash dialog while still writing the crash report.
        NO_CRASH_DIALOG = "ASTERUNE_NO_CRASH_DIALOG";
        /// Triggers an intentional crash (`panic`, `segfault`, or `abort`) for
        /// manual testing of crash reporting, dialogs, and recovery.
        TEST_CRASH = "ASTERUNE_TEST_CRASH";
        /// Simulates a single GPU device-loss event in Studio after the given
        /// number of seconds for manual recovery testing.
        TEST_LOSE_DEVICE_AFTER = "ASTERUNE_TEST_LOSE_DEVICE_AFTER";
        /// Output path set by the native crash test on its child process for
        /// writing the generated crash report.
        TEST_NATIVE_CRASH_REPORT = "ASTERUNE_TEST_NATIVE_CRASH_REPORT";
    }

    section "Studio" {
        /// Overrides Studio's display language regardless of system locale.
        STUDIO_LANGUAGE = "ASTERUNE_STUDIO_LANGUAGE";
        /// Directory containing custom user translation catalogs for Studio.
        STUDIO_LOCALES = "ASTERUNE_STUDIO_LOCALES";
        /// Path to Studio's preferences file.
        STUDIO_SETTINGS_PATH = "ASTERUNE_STUDIO_SETTINGS_PATH";
        /// Per-project cache budget in gigabytes before LRU eviction runs
        /// (fractional values allowed; defaults to `4`).
        CACHE_GB = "ASTERUNE_CACHE_GB";
        /// Directory for Studio state files (recent projects, recovery copies,
        /// lock files).
        STUDIO_STATE_DIR = "ASTERUNE_STUDIO_STATE_DIR";
        /// Set to `off` to disable Studio crash and performance telemetry
        /// regardless of preferences (`docs/technical/telemetry.md`).
        TELEMETRY = "ASTERUNE_TELEMETRY";
        /// Telemetry upload endpoint overriding
        /// `https://telemetry.asterune.com`.
        TELEMETRY_URL = "ASTERUNE_TELEMETRY_URL";
        /// Overrides update behavior (`off`, `notify`, or `auto`) for Studio
        /// and the CLI (`docs/guides/updates.md`; machine policy files still
        /// take precedence).
        UPDATES = "ASTERUNE_UPDATES";
        /// Update service URL overriding the built-in endpoint (manifests must
        /// still verify against the compiled public key).
        UPDATE_URL = "ASTERUNE_UPDATE_URL";
        /// Set internally by Studio during process handoffs (Home to project
        /// and back) so the new process continues the same run without
        /// re-triggering post-update startup behavior.
        STUDIO_CONTINUED = "ASTERUNE_STUDIO_CONTINUED";
        /// Path to Studio's saved window layout file.
        STUDIO_WORKSPACE_PATH = "ASTERUNE_STUDIO_WORKSPACE_PATH";
        /// Path to personal script-sync workspace settings.
        SYNC_PERSONAL_PATH = "ASTERUNE_SYNC_PERSONAL_PATH";
        /// External editor command used to open script files.
        EDITOR = "ASTERUNE_EDITOR";
        /// Disables the splash screen during Studio startup.
        NO_SPLASH = "ASTERUNE_NO_SPLASH";
        /// File path where `asterune_log::startup::mark` appends startup
        /// milestone timestamps (consumed by `tools/studio-bench/startup.py`).
        STARTUP_TRACE = "ASTERUNE_STARTUP_TRACE";
        /// Delay in milliseconds after which Home automatically opens the
        /// selected project for startup benchmarking.
        HOME_OPENS_AFTER = "ASTERUNE_HOME_OPENS_AFTER";
        /// Executable launched for playtests (defaults to Studio itself).
        PLAY_EXE = "ASTERUNE_PLAY_EXE";
        /// Path to the `rust-analyzer` binary used by Studio for Rust projects,
        /// overriding `rustup` and `PATH`.
        RUST_ANALYZER = "ASTERUNE_RUST_ANALYZER";
        /// Directory where active Studio MCP sessions are announced.
        STUDIO_MCP_DIR = "ASTERUNE_STUDIO_MCP_DIR";
        /// Authentication token presented by MCP clients connecting to Studio.
        STUDIO_MCP_TOKEN = "ASTERUNE_STUDIO_MCP_TOKEN";
        /// Path to the Blender executable used to import external 3D formats.
        BLENDER = "ASTERUNE_BLENDER";
        /// TCP port Studio listens on for mobile devices (Asterune Bridge).
        BRIDGE_PORT = "ASTERUNE_BRIDGE_PORT";
        /// Path to the Bridge `.apk` installed onto connected Android devices.
        BRIDGE_APK = "ASTERUNE_BRIDGE_APK";
        /// Directory of player export templates searched before packaged
        /// templates.
        PLAYER_TEMPLATES = "ASTERUNE_PLAYER_TEMPLATES";
        /// Directory of dedicated-server export templates searched before
        /// packaged templates.
        SERVER_TEMPLATES = "ASTERUNE_SERVER_TEMPLATES";
        /// 64-hex-digit signing key used for sealed exports instead of the
        /// project's local `.asterune/` key (for CI build machines).
        EXPORT_KEY = "ASTERUNE_EXPORT_KEY";
        /// Path to the Asterune SDK used when building Rust games. Defaults to
        /// the SDK inside a release build, unpacked to `<cache>/asterune/sdk`,
        /// or the source tree the tool was built from.
        SDK = "ASTERUNE_SDK";
        /// Cargo target directory used to cache Rust game builds (defaults to
        /// the SDK's `target/`).
        TARGET_DIR = "ASTERUNE_TARGET_DIR";
    }

    section "Releases" {
        /// Build-time version override (`26.1.3`, `26.2.0-beta.1`,
        /// `26.2.0-nightly.20261206`) replacing the workspace version. Set by
        /// release CI (`docs/technical/releasing.md`).
        VERSION = "ASTERUNE_VERSION";
        /// Build-time release channel (`stable`, `beta`, or `nightly`) verified
        /// against `ASTERUNE_VERSION`.
        CHANNEL = "ASTERUNE_CHANNEL";
        /// Build-time commit hash embedded in the binary. Defaults to querying
        /// Git, except in development builds which report `unknown`.
        BUILD_COMMIT = "ASTERUNE_BUILD_COMMIT";
        /// Build-time path to the SDK archive (`engine/scripts/pack-sdk.mjs`)
        /// compiled into Studio and the CLI for building Rust games.
        SDK_ARCHIVE = "ASTERUNE_SDK_ARCHIVE";
        /// Build-time UTC build date (`yyyy-mm-dd`).
        BUILD_DATE = "ASTERUNE_BUILD_DATE";
        /// Build-time flag: `1` marks an official Asterune build that checks
        /// `updates.asterune.com` using the public key in
        /// `crates/version/updates.pub` (`docs/guides/updates.md`).
        OFFICIAL = "ASTERUNE_OFFICIAL";
        /// Build-time update service URL for custom forks; paired with
        /// `ASTERUNE_BUILD_UPDATE_KEY` to enable the fork's updater.
        BUILD_UPDATE_URL = "ASTERUNE_BUILD_UPDATE_URL";
        /// Build-time minisign public key for custom forks; paired with
        /// `ASTERUNE_BUILD_UPDATE_URL` to enable the fork's updater.
        BUILD_UPDATE_KEY = "ASTERUNE_BUILD_UPDATE_KEY";
        /// Minisign secret key used by `asterune-release` to sign channel
        /// manifests and `SHA256SUMS` (release CI secret `UPDATE_SECRET_KEY`).
        UPDATE_SECRET_KEY = "ASTERUNE_UPDATE_SECRET_KEY";
    }

    section "Servers and devices" {
        /// Worker threads allocated to the dedicated server's async runtime
        /// (defaults to `4`).
        ASYNC_THREADS = "ASTERUNE_ASYNC_THREADS";
        /// Content directory read by a development server's `ContentProvider`.
        CONTENT_DIR = "ASTERUNE_CONTENT_DIR";
        /// Legacy alias for `ASTERUNE_CONTENT_DIR`.
        ASSET_DIR = "ASTERUNE_ASSET_DIR";
        /// Launch descriptor file read by an Android game process.
        ANDROID_LAUNCH = "ASTERUNE_ANDROID_LAUNCH";
        /// Fallback directory searched by an Android game process when no
        /// launch file is specified.
        ANDROID_FILES = "ASTERUNE_ANDROID_FILES";
    }

    section "Tests" {
        /// Regenerates expected snapshot/reference files (Studio English
        /// catalogs, the environment reference, and the component reference in
        /// `docs/guides/composition.md`) instead of asserting equality.
        BLESS = "ASTERUNE_BLESS";
        /// Regenerates the Astra behavior baseline instead of comparing against
        /// it.
        BLESS_BEHAVIOUR = "ASTERUNE_BLESS_BEHAVIOUR";
        /// Regenerates the reflection coverage report instead of comparing
        /// against it.
        BLESS_COVERAGE = "ASTERUNE_BLESS_COVERAGE";
        /// Updates Studio's Astra debt baseline
        /// (`crates/studio/src/astra_gate/debt.txt`) to current checker output
        /// instead of failing on regressions.
        UPDATE_ASTRA_DEBT = "ASTERUNE_UPDATE_ASTRA_DEBT";
        /// Regenerates Studio's Astra host client bindings
        /// (`engine/assets/studio/host/generated`) from Rust definitions.
        UPDATE_HOST_CONTRACT = "ASTERUNE_UPDATE_HOST_CONTRACT";
        /// Comma-separated Studio Astra module names (`Terrain,TerrainPanel`)
        /// whose current `astra_gate` diagnostics are printed instead of
        /// checked.
        ASTRA_DEBT_OF = "ASTERUNE_ASTRA_DEBT_OF";
        /// Output file path for the Astra behavior test report.
        BEHAVIOUR_DUMP = "ASTERUNE_BEHAVIOUR_DUMP";
        /// Prints detailed results for each API dump verification check.
        API_DUMP_REPORT = "ASTERUNE_API_DUMP_REPORT";
        /// Number of randomized action sequences executed by the ECS model test
        /// (defaults to `2500`).
        ECS_SEQUENCES = "ASTERUNE_ECS_SEQUENCES";
        /// Replays a single deterministic seed in the ECS model test.
        ECS_SEED = "ASTERUNE_ECS_SEED";
        /// Path to a rigged, animated `.glb` file for the imported-clip capture
        /// test.
        GLB = "ASTERUNE_GLB";
        /// Locale code selected by the i18n capture test (for example,
        /// `en-XA`).
        LANGUAGE = "ASTERUNE_LANGUAGE";
        /// Output PNG path for the editor-view shading test.
        SHADING_PNG = "ASTERUNE_SHADING_PNG";
        /// Comma-separated list of Settings pages visited by the settings
        /// capture test.
        SETTINGS_PAGES = "ASTERUNE_SETTINGS_PAGES";
        /// Configures the settings benchmark to open a script editor first.
        SETTINGS_BENCH_EDITOR = "ASTERUNE_SETTINGS_BENCH_EDITOR";
        /// Configures the settings benchmark to render on the GPU.
        SETTINGS_BENCH_GPU = "ASTERUNE_SETTINGS_BENCH_GPU";
        /// Project path opened by Studio's interaction benchmark.
        STUDIO_BENCH_PROJECT = "ASTERUNE_STUDIO_BENCH_PROJECT";
        /// Number of warm-up frames skipped by the interaction benchmark
        /// (defaults to `30`).
        STUDIO_BENCH_WARMUP = "ASTERUNE_STUDIO_BENCH_WARMUP";
        /// Prints every individual sample collected by the interaction
        /// benchmark.
        STUDIO_BENCH_TRACE = "ASTERUNE_STUDIO_BENCH_TRACE";
        /// Output path for the final rendered frame of the interaction
        /// benchmark.
        STUDIO_BENCH_CAPTURE = "ASTERUNE_STUDIO_BENCH_CAPTURE";
        /// Path to a writable project copy opened by Studio's ignored
        /// interaction-timing test.
        TIMING_PROJECT = "ASTERUNE_TIMING_PROJECT";
        /// Embedded viewport dimensions (`WIDTHxHEIGHT`, defaults to
        /// `1600x900`) for the play-in-viewport benchmark.
        PLAY_BENCH_SIZE = "ASTERUNE_PLAY_BENCH_SIZE";
        /// Measurement duration in seconds (defaults to `6`) for the
        /// play-in-viewport benchmark.
        PLAY_BENCH_SECONDS = "ASTERUNE_PLAY_BENCH_SECONDS";
        /// Simulated display refresh rate in Hz (defaults to `60`) pacing
        /// Studio during the play-in-viewport benchmark.
        PLAY_BENCH_HZ = "ASTERUNE_PLAY_BENCH_HZ";
        /// Audio file looped by the audio playback test.
        TEST_AUDIO_FILE = "ASTERUNE_TEST_AUDIO_FILE";
        /// Test secret referenced via `${env:…}` in the export signing test.
        TEST_SIGNING_SECRET = "ASTERUNE_TEST_SIGNING_SECRET";
        /// Path to Valve's `steam_api` library loaded by the offline Steam
        /// platform test without a running Steam client.
        TEST_STEAM_API = "ASTERUNE_TEST_STEAM_API";
        /// Path to the `asterune-collaborate` server binary launched by
        /// Studio's Collaborate tests (defaults to the sibling checkout's debug
        /// build; tests skip if unavailable).
        COLLABORATE_BIN = "ASTERUNE_COLLABORATE_BIN";
        /// Bind address passed to the test `asterune-collaborate` server.
        COLLABORATE_LISTEN = "ASTERUNE_COLLABORATE_LISTEN";
        /// Public URL passed to the test `asterune-collaborate` server.
        COLLABORATE_PUBLIC_URL = "ASTERUNE_COLLABORATE_PUBLIC_URL";
        /// Data directory passed to the test `asterune-collaborate` server.
        COLLABORATE_DATA_DIR = "ASTERUNE_COLLABORATE_DATA_DIR";
        /// Enables relay testing on the test `asterune-collaborate` server.
        COLLABORATE_RELAY = "ASTERUNE_COLLABORATE_RELAY";
    }

    section "Examples" {
        /// Initial scene key to load (`run_game`, `play_place`).
        START_PLACE = "ASTERUNE_START_PLACE";
        /// Astra snippet executed after the place loads (`run_place`).
        RUN_LUA = "ASTERUNE_RUN_LUA";
        /// Astra snippet executed on place startup (`play_place`).
        BOOT_LUA = "ASTERUNE_BOOT_LUA";
        /// Astra snippet executed by a player on `ASTERUNE_ACT_FRAME`
        /// (`run_game`, `run_place`).
        ACT_LUA = "ASTERUNE_ACT_LUA";
        /// Frame index on which `ASTERUNE_ACT_LUA` runs.
        ACT_FRAME = "ASTERUNE_ACT_FRAME";
        /// `;`-separated `frame=name` entries specifying GUI buttons to click.
        CLICK = "ASTERUNE_CLICK";
        /// GUI viewport dimensions as `WIDTHxHEIGHT` (`run_place`).
        VIEWPORT = "ASTERUNE_VIEWPORT";
        /// Place ID (`run_place`).
        PLACE_ID = "ASTERUNE_PLACE_ID";
        /// Place version (`run_place`).
        PLACE_VERSION = "ASTERUNE_PLACE_VERSION";
        /// Place name (`run_place`).
        PLACE_NAME = "ASTERUNE_PLACE_NAME";
        /// Runs client scripts in solo-client mode (`astra_probe`).
        PROBE_SOLO = "ASTERUNE_PROBE_SOLO";
        /// Spawns a player character in the probe session (`astra_probe`).
        PROBE_PLAYER = "ASTERUNE_PROBE_PLAYER";
        /// Script path reloaded after execution (`astra_probe`).
        PROBE_RELOAD = "ASTERUNE_PROBE_RELOAD";
        /// Shot identifier rendered by a gallery child process (`gallery`).
        GALLERY_SHOT = "ASTERUNE_GALLERY_SHOT";
        /// Scene file executed by the gallery (`gallery`).
        GALLERY_SCENE = "ASTERUNE_GALLERY_SCENE";
        /// Argument passed to the gallery scene (`gallery`).
        GALLERY_ARGUMENT = "ASTERUNE_GALLERY_ARGUMENT";
    }
}

pub const FAMILIES: &[Family] = &[Family {
    prefix: "ASTERUNE_SERVER_",
    doc: "Overrides any `asterune-server` CLI option using uppercase names with \
          underscores in place of hyphens (for example, `ASTERUNE_SERVER_MAX_PLAYERS`).",
}];

pub fn package_cache_root() -> Option<PathBuf> {
    PACKAGE_CACHE
        .path()
        .or_else(|| Some(cache_root()?.join("packages")))
}

pub fn cache_root() -> Option<PathBuf> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
    };
    let base = set("XDG_CACHE_HOME").or_else(|| {
        if cfg!(windows) {
            set("LOCALAPPDATA")
        } else {
            set("HOME").map(|home| home.join(".cache"))
        }
    })?;
    Some(base.join("asterune"))
}

pub fn all() -> impl Iterator<Item = &'static Var> {
    SECTIONS
        .iter()
        .flat_map(|section| section.vars.iter().copied())
}

pub fn by_name(name: &str) -> Option<&'static Var> {
    all().find(|var| var.name == name)
}

pub fn reference() -> String {
    let mut out = String::from(
        "# Environment variables\n\n\
         Asterune binaries, tests, and examples read the following `ASTERUNE_*` variables.\n\n\
         Edit the definitions in `crates/env` and regenerate this page with\n\
         `ASTERUNE_BLESS=1 cargo test -p asterune-env`.\n\n\
         Boolean flags evaluate to true unless unset, empty, or set to `0`, `false`, `no`, or `off`.\n",
    );
    for section in SECTIONS {
        out.push_str(&format!("\n## {}\n\n", section.title));
        out.push_str("| Variable | Description |\n| --- | --- |\n");
        for var in section.vars {
            let doc = var.doc.split_whitespace().collect::<Vec<_>>().join(" ");
            let doc = doc.replace('|', "\\|");
            out.push_str(&format!("| `{}` | {} |\n", var.name, doc));
        }
    }
    out.push_str("\n## Families\n\n| Prefix | Description |\n| --- | --- |\n");
    for family in FAMILIES {
        out.push_str(&format!("| `{}*` | {} |\n", family.prefix, family.doc));
    }
    out
}

#[cfg(test)]
mod tests;
