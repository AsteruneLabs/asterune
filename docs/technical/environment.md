# Environment variables

Asterune binaries, tests, and examples read the following `ASTERUNE_*` variables.

Edit the definitions in `crates/env` and regenerate this page with
`ASTERUNE_BLESS=1 cargo test -p asterune-env`.

Boolean flags evaluate to true unless unset, empty, or set to `0`, `false`, `no`, or `off`.

## Logging

| Variable | Description |
| --- | --- |
| `ASTERUNE_LOG` | Comma-separated `area=level` log filter directives (`debug`, `asterune=debug`, `engine.render=trace,net=debug`). Area names match those printed in log lines; `asterune` matches all Asterune areas. Overrides Studio and player log settings. |
| `ASTERUNE_LOG_DIR` | Directory for session logs and crash reports, overriding the default per-user logs directory. |
| `ASTERUNE_LOG_FILE` | Explicit file path for this process's log output instead of creating a session file in the logs directory; set to `off` to disable file logging. |
| `ASTERUNE_LOG_FORMAT` | Terminal log format: `text` (default) or `json` (one JSON object per line). |

## Running a game

| Variable | Description |
| --- | --- |
| `ASTERUNE_CONTEXT` | Execution context for a standalone place without a server: `studio`, `client`, or `server` (default). |
| `ASTERUNE_ENGINE_SCRIPT` | Astra script run as the place in a development build, overriding the supplied place argument. |
| `ASTERUNE_RESOLUTION` | Window size in pixels as `WIDTHxHEIGHT` (minimum 16×16; defaults to `1280x720`). |
| `ASTERUNE_HEADLESS` | Opens the window hidden for automated captures and benchmarks. |
| `ASTERUNE_EXIT_AFTER` | Exits automatically after the specified number of seconds. |
| `ASTERUNE_FIXED_TIMESTEP` | Advances simulation by a fixed delta in seconds per frame instead of wall-clock time for deterministic runs. |
| `ASTERUNE_JOIN_FRAME` | Frame index on which a solo client's local player joins (defaults to after a short warm-up). |
| `ASTERUNE_INPUT` | Scripted input playback as `;`-separated `frame:action` entries: `key,W,down` (or `up`), `look,DX,DY` (relative mouse delta in pixels for camera rotation), `move,X,Y`, `click,X,Y`, `lclick,down`, `rclick,down`, and `scroll,LINES`. Works headless without a visible window. |
| `ASTERUNE_PHYSICS_THREADS` | Number of physics worker threads (defaults to CPU core count, capped at 4). |
| `ASTERUNE_NET_TRACE` | Comma-separated names of `Object`s with a `RigidBody` whose replicated motion the client logs as updates arrive. |
| `ASTERUNE_LIVE_SCRIPTS` | When set to `1`, development builds reload bundled Astra scripts (core, character, and player scripts) on every install instead of once per process; when set to a directory path laid out like the repository checkout, reads scripts from that directory. Does not apply to trusted Studio editor scripts. |
| `ASTERUNE_PROJECT_ASSETS` | Absolute path to a project's `assets/` directory used to resolve `asset://` URIs in processes launched without opening the full project (playtests, exported games). |
| `ASTERUNE_PROJECT_DIR` | Absolute path to a project directory whose `blobs/` and `.asterune/cache/` are used to resolve meshes in processes launched without opening the full project (playtests, `asterune run`). |
| `ASTERUNE_NATIVES_LIST` | Path to a `natives.json` manifest listing native modules for a dedicated server, overriding the file beside the executable (used by Studio multiplayer playtests to point to the latest project build). |
| `ASTERUNE_PACKAGE_CACHE` | Content-addressed package cache directory, overriding the default user cache folder (`<cache>/asterune/packages`). |
| `ASTERUNE_BUNDLED_PACKAGES` | Directory for bundled engine packages (`@asterune/*`), overriding the installation directory. |
| `ASTERUNE_SHADER_OVERLAY` | Path to a developer shader overlay mapping built-in shader IDs to replacement files; applied after project overrides (`runtime.shaders`) and hot-reloaded on change. |
| `ASTERUNE_EMBED_SHADERS` | Build-time flag: `1` embeds built-in shaders into development profiles (`dev`, `test`, `release`), which otherwise load them from the source tree on first use so shader edits do not trigger recompilation. Distributed profiles (`dist`, `shipping`) and non-desktop targets always embed shaders. |
| `ASTERUNE_EMBED_SCRIPTS` | Build-time flag: `1` embeds bundled Astra packages and Studio translations into development profiles, which otherwise load them from the source tree like `ASTERUNE_EMBED_SHADERS`. |
| `ASTERUNE_RENDERER_RELOAD_AT` | Frame index at which to rebuild the renderer (matching a shader reload); used by the gallery to verify reloads preserve visual output. |
| `ASTERUNE_PROJECT` | Project directory recorded by a running game (set by Studio Play or `asterune run`) so `asterune config --live` can associate the session with its project. |
| `ASTERUNE_SETTINGS_PATH` | Path to the client settings file, overriding the default per-user location. |
| `ASTERUNE_DEBUG` | Set by Studio when launching a playtest in debug mode: any value other than `0` stops execution on script errors. |
| `ASTERUNE_PROFILE` | Set by Studio when launching a profiled playtest: JSON profiler sampling configuration. |
| `ASTERUNE_LOG_PIPE` | Set by Studio for playtest child processes: token tagging structured log records read back into Studio's Output panel. |
| `ASTERUNE_DEV_TOOLS` | Set by Studio for playtests in development builds: enables in-game dev tools with initial JSON state (`{"overlays":["unit"],"debugView":3}`; pass `{"enabled":false}` to disable). |
| `ASTERUNE_DEV_SAVE_DIR` | Output directory used by the in-game Explorer in development builds when saving snapshots. |
| `ASTERUNE_INSPECT` | Set by Studio when inspecting a playtest: directory where the game writes live snapshots for Studio's Live Explorer and accepts pause and step commands. |
| `ASTERUNE_EMBED` | Set by Studio for viewport-embedded playtests: JSON configuration (`{"frames":path,"width","height","scale"}`) directing the game to render offscreen into shared memory and receive input from Studio. |

## Display and input

| Variable | Description |
| --- | --- |
| `ASTERUNE_THEME` | Forces window chrome theme (`dark` or `light`) regardless of OS preference, and sets the color scheme for `asterune` CLI output. |
| `ASTERUNE_WINDOW_FRAME` | Overrides Studio's Wayland window decoration style (`kde`, `gnome`, or `plain`) regardless of the active desktop environment. |
| `ASTERUNE_GUI_SCALE` | UI scale factor as a number, or `fit:WIDTHxHEIGHT` to compute the scale that fits that logical resolution inside the window. |
| `ASTERUNE_EMULATE_TOUCH` | Emulates touch input using the mouse pointer. |
| `ASTERUNE_TEN_FOOT` | Enables 10-foot UI layout mode for television displays. |
| `ASTERUNE_GUI_TRACE` | Logs GUI layout duration every N frames. |
| `ASTERUNE_FRAME_OVERLAY` | Displays the frame-statistics overlay. |

## Rendering

| Variable | Description |
| --- | --- |
| `ASTERUNE_GPU_BACKEND` | Graphics backend override: `vulkan`, `gl`, `metal`, or `dx12` (tries supported backends in platform order when unset). |
| `ASTERUNE_PRESENT_MODE` | Pins swapchain present mode (`fifo`, `mailbox`, or `immediate`), overriding the in-app VSync setting. |
| `ASTERUNE_ANTI_ALIASING` | Anti-aliasing override: `taa`, `msaa_taa`, `msaa`, `smaa_t2x`, `smaa`, `fxaa`, or `off`. |
| `ASTERUNE_MSAA` | Pins MSAA sample count (`1`, `2`, `4`, or `8`), overriding the quality profile. |
| `ASTERUNE_RENDER_SCALE` | Overrides the 3D viewport render scale. |
| `ASTERUNE_DYNAMIC_RESOLUTION` | Enables (`on`/`1`) or disables (`off`/`0`) dynamic resolution, overriding settings. |
| `ASTERUNE_DYNAMIC_RESOLUTION_BUDGET_MS` | Target frame time in milliseconds for dynamic resolution scaling. |
| `ASTERUNE_SHADOW_QUALITY` | Pins shadow map quality (`low`, `medium`, `high`, `ultra`, or an explicit resolution), overriding the quality profile. |
| `ASTERUNE_SHADOW_DISTANCE` | Maximum shadow draw distance in meters (must exceed 2.24). |
| `ASTERUNE_SCREEN_SPACE` | Set to `0` to disable screen-space passes (SSAO and SSR). |
| `ASTERUNE_GPU_CULLING` | Overrides GPU culling (`0` off, `1` on) regardless of quality profile. |
| `ASTERUNE_GPU_SKINNING` | Set to `0` to fall back to CPU character skinning for comparison. |
| `ASTERUNE_LIGHT_CULLING` | Light culling algorithm: `tree` (or `bvh`) versus the default clustered grid. |
| `ASTERUNE_LIGHT_GRID_DUTY` | Rebuilds the light culling grid every N frames (1 or more), overriding the quality profile. |
| `ASTERUNE_PARTICLE_LIMIT` | Maximum simultaneous active particles, overriding the quality profile. |
| `ASTERUNE_DISABLE_BC_MATERIALS` | Disables BC texture compression for materials even when supported by the GPU. |
| `ASTERUNE_PIPELINE_CACHE` | Set to `0` to disable the on-disk graphics pipeline cache. |
| `ASTERUNE_ASTRA_CACHE` | Set to `0` to disable caching compiled Astra bytecode in the temporary directory between runs of the same executable. |
| `ASTERUNE_SYNC_SUBMIT` | Submits GPU command buffers synchronously on the render thread instead of using a dedicated submission thread. |
| `ASTERUNE_WORLD_VARIANTS` | Controls world shader variant compilation: `0`/`off` uses only the general shader; `sync` compiles specialized variants synchronously before rendering. |
| `ASTERUNE_WORLD_FORCE_OFF` | `world,screen` feature bitmask forced off across all world shader variants for bisecting rendering bugs. |
| `ASTERUNE_GPU_SCOPES` | Set to `1` to time each labeled GPU pass individually and emit `gpu_scopes` in performance reports. |
| `ASTERUNE_DEBUG_VIEW` | Selects a numeric renderer debug view (`0` is the normal scene render). |
| `ASTERUNE_DYNAMIC_GI` | Overrides dynamic global illumination (`0` off, `1` on), ignoring the quality preset and place configuration. |
| `ASTERUNE_RAY_TRACING` | Overrides hardware ray queries: `0` disables them (reflections fall back to screen-space tracing); `1` forces them on; unset follows settings (disabled by default on Apple M1/M2 without hardware RT). |
| `ASTERUNE_REFLECTION_RAYS` | Reflection rays per traced texel for glossy surfaces (1–4), overriding the quality preset. |
| `ASTERUNE_FAR_SHADOWS` | Controls the sun's far shadow cascade past the view cascades: `0` disables it for A/B comparison; unset or `1` enables it. |
| `ASTERUNE_LOCAL_EXPOSURE` | Overrides place local exposure as `highlight,shadow[,detail]` contrast scales (`0.8,0.8` matches Unreal game templates; `1` disables local exposure). |
| `ASTERUNE_GI_PROBE_DUMP` | Diagnostic dump for dynamic GI: `x,y,z;nx,ny,nz;ex,ey,ez[;cascade]` (surface point, normal, and eye position) logs the eight surrounding GI probes (position, state, visibility terms, weight, radiance) once per second. |
| `ASTERUNE_GI_DEBUG` | Replaces the main render with a dynamic GI debug visualization: `voxels` (albedo), `light` (voxel radiance), `sdf` (distance field steps), or `probes` (light probes only). |
| `ASTERUNE_SCREEN_PROBES` | Enables experimental screen-probe GI gathering (disabled by default). |
| `ASTERUNE_IMPOSTOR_PICTURES` | Output directory for impostor comparison images generated by the editor foliage test. |
| `ASTERUNE_WRITE_DEMO` | Output directory where the editor tools demo test writes its generated place (used to build `tests/projects/editor-tools`). |
| `ASTERUNE_MATERIAL_LIBRARY` | Directory containing `*.astmat` files used as the material library instead of the installed library. |

## Captures and benchmarks

| Variable | Description |
| --- | --- |
| `ASTERUNE_CAPTURE` | Output directory for UI, prompt, splash, and integration capture tests. |
| `ASTERUNE_CAPTURE_PATH` | File path where the rendered frame is saved as a PNG on the capture frame (in web builds, files written under `/downloads` trigger a browser download). |
| `ASTERUNE_CAPTURE_FRAME` | Frame index to capture (defaults to `120`). |
| `ASTERUNE_CAPTURE_FRAMES` | Comma-separated frame numbers and `first-last[/step]` ranges to capture. Writes numbered files beside `ASTERUNE_CAPTURE_PATH` (`shot.00120.png`) and exits after the final frame. |
| `ASTERUNE_CAPTURE_HIDE_UI` | Hides UI in captures: `1` hides all UI, `screen` hides place UI, and `core` hides engine UI. |
| `ASTERUNE_CAPTURE_HIDE_AVATAR` | Leaves the Object the local player controls out of captures, with everything under it, whatever drives the camera. |
| `ASTERUNE_CAPTURE_VIEW` | Fixed camera pose as `ex,ey,ez:tx,ty,tz` (eye position and target point). |
| `ASTERUNE_JOIN_PAYLOAD` | JSON payload passed by the client when joining a server (read in `Players.Joining` via `player:GetJoinPayload()`). |
| `ASTERUNE_BENCH_CAMERA` | Benchmark camera path: `overview`, `orbit[:seconds]`, `ground[:seconds]`, or `track:eye:target:velocity[:target velocity]` (each vector `x,y,z`; velocities in meters per second) for linear motion. |
| `ASTERUNE_LOD_WALK` | `x,y,z[:seconds]`: after `seconds`, evaluates LODs and shadow maps for a virtual viewpoint moving at this velocity (meters per second) while the rendered camera stays fixed, isolating LOD popping. |
| `ASTERUNE_PERF_PATH` | Output file path for a performance report. |
| `ASTERUNE_PERF_SECONDS` | Measurement duration for a performance run in seconds (defaults to `10` when `ASTERUNE_PERF_PATH` is set). |
| `ASTERUNE_PERF_WARMUP_FRAMES` | Number of warm-up frames skipped before recording performance measurements (defaults to `60`). |

## VR

| Variable | Description |
| --- | --- |
| `ASTERUNE_VR` | `1` launches in VR mode; `simulate` launches the desktop VR simulator instead of connecting to a headset. |
| `ASTERUNE_VR_RESOLUTION` | Multiplier applied to the headset's recommended render resolution. |
| `ASTERUNE_VR_REFRESH` | Requested headset refresh rate in Hz (defaults to `90`). |
| `ASTERUNE_VR_MIRROR_HZ` | Desktop mirror window redraw rate in Hz (defaults to `60`). |
| `ASTERUNE_VR_CAPTURE` | Output directory for per-eye VR frame captures. |

## Internal subprocesses and crash handling

| Variable | Description |
| --- | --- |
| `ASTERUNE_PROMPT` | JSON prompt payload passed internally to a dialog helper process. |
| `ASTERUNE_SPLASH` | JSON splash configuration passed internally by Studio to its splash process. |
| `ASTERUNE_CRASH_REPORT` | Path to the crash report displayed by the crash-dialog subprocess. |
| `ASTERUNE_CRASH_APP` | Application display name shown in the crash dialog. |
| `ASTERUNE_CRASH_NOTE` | Recovery status message shown in the crash dialog describing saved work. |
| `ASTERUNE_CRASH_RELAUNCH` | Command executed by the crash dialog's **Relaunch** button. |
| `ASTERUNE_NO_CRASH_DIALOG` | Suppresses the crash dialog while still writing the crash report. |
| `ASTERUNE_TEST_CRASH` | Triggers an intentional crash (`panic`, `segfault`, or `abort`) for manual testing of crash reporting, dialogs, and recovery. |
| `ASTERUNE_TEST_LOSE_DEVICE_AFTER` | Simulates a single GPU device-loss event in Studio after the given number of seconds for manual recovery testing. |
| `ASTERUNE_TEST_NATIVE_CRASH_REPORT` | Output path set by the native crash test on its child process for writing the generated crash report. |

## Studio

| Variable | Description |
| --- | --- |
| `ASTERUNE_STUDIO_LANGUAGE` | Overrides Studio's display language regardless of system locale. |
| `ASTERUNE_STUDIO_LOCALES` | Directory containing custom user translation catalogs for Studio. |
| `ASTERUNE_STUDIO_SETTINGS_PATH` | Path to Studio's preferences file. |
| `ASTERUNE_CACHE_GB` | Per-project cache budget in gigabytes before LRU eviction runs (fractional values allowed; defaults to `4`). |
| `ASTERUNE_STUDIO_STATE_DIR` | Directory for Studio state files (recent projects, recovery copies, lock files). |
| `ASTERUNE_TELEMETRY` | Set to `off` to disable Studio crash and performance telemetry regardless of preferences (`docs/technical/telemetry.md`). |
| `ASTERUNE_TELEMETRY_URL` | Telemetry upload endpoint overriding `https://telemetry.asterune.com`. |
| `ASTERUNE_UPDATES` | Overrides update behavior (`off`, `notify`, or `auto`) for Studio and the CLI (`docs/guides/updates.md`; machine policy files still take precedence). |
| `ASTERUNE_UPDATE_URL` | Update service URL overriding the built-in endpoint (manifests must still verify against the compiled public key). |
| `ASTERUNE_STUDIO_CONTINUED` | Set internally by Studio during process handoffs (Home to project and back) so the new process continues the same run without re-triggering post-update startup behavior. |
| `ASTERUNE_STUDIO_WORKSPACE_PATH` | Path to Studio's saved window layout file. |
| `ASTERUNE_SYNC_PERSONAL_PATH` | Path to personal script-sync workspace settings. |
| `ASTERUNE_EDITOR` | External editor command used to open script files. |
| `ASTERUNE_NO_SPLASH` | Disables the splash screen during Studio startup. |
| `ASTERUNE_STARTUP_TRACE` | File path where `asterune_log::startup::mark` appends startup milestone timestamps (consumed by `tools/studio-bench/startup.py`). |
| `ASTERUNE_HOME_OPENS_AFTER` | Delay in milliseconds after which Home automatically opens the selected project for startup benchmarking. |
| `ASTERUNE_PLAY_EXE` | Executable launched for playtests (defaults to Studio itself). |
| `ASTERUNE_RUST_ANALYZER` | Path to the `rust-analyzer` binary used by Studio for Rust projects, overriding `rustup` and `PATH`. |
| `ASTERUNE_STUDIO_MCP_DIR` | Directory where active Studio MCP sessions are announced. |
| `ASTERUNE_STUDIO_MCP_TOKEN` | Authentication token presented by MCP clients connecting to Studio. |
| `ASTERUNE_BLENDER` | Path to the Blender executable used to import external 3D formats. |
| `ASTERUNE_BRIDGE_PORT` | TCP port Studio listens on for mobile devices (Asterune Bridge). |
| `ASTERUNE_BRIDGE_APK` | Path to the Bridge `.apk` installed onto connected Android devices. |
| `ASTERUNE_PLAYER_TEMPLATES` | Directory of player export templates searched before packaged templates. |
| `ASTERUNE_SERVER_TEMPLATES` | Directory of dedicated-server export templates searched before packaged templates. |
| `ASTERUNE_EXPORT_KEY` | 64-hex-digit signing key used for sealed exports instead of the project's local `.asterune/` key (for CI build machines). |
| `ASTERUNE_SDK` | Path to the Asterune SDK used when building Rust games. Defaults to the SDK inside a release build, unpacked to `<cache>/asterune/sdk`, or the source tree the tool was built from. |
| `ASTERUNE_TARGET_DIR` | Cargo target directory used to cache Rust game builds (defaults to the SDK's `target/`). |

## Releases

| Variable | Description |
| --- | --- |
| `ASTERUNE_VERSION` | Build-time version override (`26.1.3`, `26.2.0-beta.1`, `26.2.0-nightly.20261206`) replacing the workspace version. Set by release CI (`docs/technical/releasing.md`). |
| `ASTERUNE_CHANNEL` | Build-time release channel (`stable`, `beta`, or `nightly`) verified against `ASTERUNE_VERSION`. |
| `ASTERUNE_BUILD_COMMIT` | Build-time commit hash embedded in the binary. Defaults to querying Git, except in development builds which report `unknown`. |
| `ASTERUNE_SDK_ARCHIVE` | Build-time path to the SDK archive (`engine/scripts/pack-sdk.mjs`) compiled into Studio and the CLI for building Rust games. |
| `ASTERUNE_BUILD_DATE` | Build-time UTC build date (`yyyy-mm-dd`). |
| `ASTERUNE_OFFICIAL` | Build-time flag: `1` marks an official Asterune build that checks `updates.asterune.com` using the public key in `crates/version/updates.pub` (`docs/guides/updates.md`). |
| `ASTERUNE_BUILD_UPDATE_URL` | Build-time update service URL for custom forks; paired with `ASTERUNE_BUILD_UPDATE_KEY` to enable the fork's updater. |
| `ASTERUNE_BUILD_UPDATE_KEY` | Build-time minisign public key for custom forks; paired with `ASTERUNE_BUILD_UPDATE_URL` to enable the fork's updater. |
| `ASTERUNE_UPDATE_SECRET_KEY` | Minisign secret key used by `asterune-release` to sign channel manifests and `SHA256SUMS` (release CI secret `UPDATE_SECRET_KEY`). |

## Servers and devices

| Variable | Description |
| --- | --- |
| `ASTERUNE_ASYNC_THREADS` | Worker threads allocated to the dedicated server's async runtime (defaults to `4`). |
| `ASTERUNE_CONTENT_DIR` | Content directory read by a development server's `ContentProvider`. |
| `ASTERUNE_ASSET_DIR` | Legacy alias for `ASTERUNE_CONTENT_DIR`. |
| `ASTERUNE_ANDROID_LAUNCH` | Launch descriptor file read by an Android game process. |
| `ASTERUNE_ANDROID_FILES` | Fallback directory searched by an Android game process when no launch file is specified. |

## Tests

| Variable | Description |
| --- | --- |
| `ASTERUNE_BLESS` | Regenerates expected snapshot/reference files (Studio English catalogs, the environment reference, and the component reference in `docs/guides/composition.md`) instead of asserting equality. |
| `ASTERUNE_BLESS_BEHAVIOUR` | Regenerates the Astra behavior baseline instead of comparing against it. |
| `ASTERUNE_BLESS_COVERAGE` | Regenerates the reflection coverage report instead of comparing against it. |
| `ASTERUNE_UPDATE_ASTRA_DEBT` | Updates Studio's Astra debt baseline (`crates/studio/src/astra_gate/debt.txt`) to current checker output instead of failing on regressions. |
| `ASTERUNE_UPDATE_HOST_CONTRACT` | Regenerates Studio's Astra host client bindings (`engine/assets/studio/host/generated`) from Rust definitions. |
| `ASTERUNE_ASTRA_DEBT_OF` | Comma-separated Studio Astra module names (`Terrain,TerrainPanel`) whose current `astra_gate` diagnostics are printed instead of checked. |
| `ASTERUNE_BEHAVIOUR_DUMP` | Output file path for the Astra behavior test report. |
| `ASTERUNE_API_DUMP_REPORT` | Prints detailed results for each API dump verification check. |
| `ASTERUNE_ECS_SEQUENCES` | Number of randomized action sequences executed by the ECS model test (defaults to `2500`). |
| `ASTERUNE_ECS_SEED` | Replays a single deterministic seed in the ECS model test. |
| `ASTERUNE_GLB` | Path to a rigged, animated `.glb` file for the imported-clip capture test. |
| `ASTERUNE_LANGUAGE` | Locale code selected by the i18n capture test (for example, `en-XA`). |
| `ASTERUNE_SHADING_PNG` | Output PNG path for the editor-view shading test. |
| `ASTERUNE_SETTINGS_PAGES` | Comma-separated list of Settings pages visited by the settings capture test. |
| `ASTERUNE_SETTINGS_BENCH_EDITOR` | Configures the settings benchmark to open a script editor first. |
| `ASTERUNE_SETTINGS_BENCH_GPU` | Configures the settings benchmark to render on the GPU. |
| `ASTERUNE_STUDIO_BENCH_PROJECT` | Project path opened by Studio's interaction benchmark. |
| `ASTERUNE_STUDIO_BENCH_WARMUP` | Number of warm-up frames skipped by the interaction benchmark (defaults to `30`). |
| `ASTERUNE_STUDIO_BENCH_TRACE` | Prints every individual sample collected by the interaction benchmark. |
| `ASTERUNE_STUDIO_BENCH_CAPTURE` | Output path for the final rendered frame of the interaction benchmark. |
| `ASTERUNE_TIMING_PROJECT` | Path to a writable project copy opened by Studio's ignored interaction-timing test. |
| `ASTERUNE_PLAY_BENCH_SIZE` | Embedded viewport dimensions (`WIDTHxHEIGHT`, defaults to `1600x900`) for the play-in-viewport benchmark. |
| `ASTERUNE_PLAY_BENCH_SECONDS` | Measurement duration in seconds (defaults to `6`) for the play-in-viewport benchmark. |
| `ASTERUNE_PLAY_BENCH_HZ` | Simulated display refresh rate in Hz (defaults to `60`) pacing Studio during the play-in-viewport benchmark. |
| `ASTERUNE_TEST_AUDIO_FILE` | Audio file looped by the audio playback test. |
| `ASTERUNE_TEST_SIGNING_SECRET` | Test secret referenced via `${env:…}` in the export signing test. |
| `ASTERUNE_TEST_STEAM_API` | Path to Valve's `steam_api` library loaded by the offline Steam platform test without a running Steam client. |
| `ASTERUNE_COLLABORATE_BIN` | Path to the `asterune-collaborate` server binary launched by Studio's Collaborate tests (defaults to the sibling checkout's debug build; tests skip if unavailable). |
| `ASTERUNE_COLLABORATE_LISTEN` | Bind address passed to the test `asterune-collaborate` server. |
| `ASTERUNE_COLLABORATE_PUBLIC_URL` | Public URL passed to the test `asterune-collaborate` server. |
| `ASTERUNE_COLLABORATE_DATA_DIR` | Data directory passed to the test `asterune-collaborate` server. |
| `ASTERUNE_COLLABORATE_RELAY` | Enables relay testing on the test `asterune-collaborate` server. |

## Examples

| Variable | Description |
| --- | --- |
| `ASTERUNE_START_PLACE` | Initial scene key to load (`run_game`, `play_place`). |
| `ASTERUNE_RUN_LUA` | Astra snippet executed after the place loads (`run_place`). |
| `ASTERUNE_BOOT_LUA` | Astra snippet executed on place startup (`play_place`). |
| `ASTERUNE_ACT_LUA` | Astra snippet executed by a player on `ASTERUNE_ACT_FRAME` (`run_game`, `run_place`). |
| `ASTERUNE_ACT_FRAME` | Frame index on which `ASTERUNE_ACT_LUA` runs. |
| `ASTERUNE_CLICK` | `;`-separated `frame=name` entries specifying GUI buttons to click. |
| `ASTERUNE_VIEWPORT` | GUI viewport dimensions as `WIDTHxHEIGHT` (`run_place`). |
| `ASTERUNE_PLACE_ID` | Place ID (`run_place`). |
| `ASTERUNE_PLACE_VERSION` | Place version (`run_place`). |
| `ASTERUNE_PLACE_NAME` | Place name (`run_place`). |
| `ASTERUNE_PROBE_SOLO` | Runs client scripts in solo-client mode (`astra_probe`). |
| `ASTERUNE_PROBE_PLAYER` | Spawns a player character in the probe session (`astra_probe`). |
| `ASTERUNE_PROBE_RELOAD` | Script path reloaded after execution (`astra_probe`). |
| `ASTERUNE_GALLERY_SHOT` | Shot identifier rendered by a gallery child process (`gallery`). |
| `ASTERUNE_GALLERY_SCENE` | Scene file executed by the gallery (`gallery`). |
| `ASTERUNE_GALLERY_ARGUMENT` | Argument passed to the gallery scene (`gallery`). |

## Families

| Prefix | Description |
| --- | --- |
| `ASTERUNE_SERVER_*` | Overrides any `asterune-server` CLI option using uppercase names with underscores in place of hyphens (for example, `ASTERUNE_SERVER_MAX_PLAYERS`). |
