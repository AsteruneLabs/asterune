# Feature tests and benchmarks

Run these commands from the repository root unless a section specifies another directory. For build prerequisites, see [Development builds](development-builds.md).

## Entity benchmarks

Run `tools/engine-bench/entities-suite.py --output <dir>` to reproduce the microbenchmarks, or `tools/engine-bench/profile.py --scenes ...` for full-frame profiles (`entities-cubes`, `foliage-forest`, `entities-barrage`, `entities-boids`, `entities-crowd`).

## Audio cues

Use the [sound range](../../engine/dev/places/audio/README.md) to compare footsteps and impacts across materials.

```sh
ASTERUNE_ENGINE_SCRIPT=engine/dev/places/audio/00-sound-range.astra \
  cargo run --release -p asterune-engine --features examples --example sandbox
```

The scene includes surface material strips, a drop tower, water, and a HUD displaying active sound cues. See its README for audition and live-volume controls.

## Video decoding

Run `decode_bench` to measure decoding speed or `media_dump` to inspect container tracks.

```sh
cargo run --release -p asterune-video --example decode_bench -- clip.mp4 [width]
cargo run --release -p asterune-video --example media_dump -- clip.mp4
```

## Native module access

The scripting test `native_world_access_bench` measures [scene access](../guides/native-modules.md#accessing-the-scene) in a release build with 1,000 Objects.

## Viewport playback

```sh
cargo build --release -p asterune-studio --bin asterune-studio
ASTERUNE_PLAY_EXE=$PWD/target/release/asterune-studio \
ASTERUNE_PLAY_BENCH_HZ=144 ASTERUNE_PLAY_BENCH_SIZE=1600x900 \
  cargo test --release -p asterune-studio --lib play_in_viewport_benchmark \
  -- --ignored --nocapture
```

## Studio MCP

Run the MCP and agent unit tests, then verify the server over standard input and output.

```sh
node engine/scripts/test.mjs studio --cpu -- -E 'test(mcp) | test(agent)'
python3 engine/scripts/test-studio-mcp.py target/debug/asterune-studio
```

`test-studio-mcp.py` exercises stdio discovery, document editing, and PNG rendering against a live Studio instance using an isolated temporary project and preference files. It requires a display and graphics adapter; pass `--preview /tmp/studio-mcp.png` to save the rendered output. See the [test guide](../technical/development-tests.md) for renderer test coverage.

## Collaborate server

In the Collaborate server repository (not available yet), run `cargo test --release --test bench -- --ignored --nocapture`.

## Server load

Run the built-in load benchmark:

```sh
cargo run --release -p asterune-server-core --example server_load -- --bodies 2000 --players 16
```

This spawns a server simulating moving physics bodies with loopback bot clients that receive snapshots without sending physics reports. After initial replication and a 1-second warm-up, it prints tick cost by phase and system along with per-player outgoing bandwidth.

## Web exports

To smoke-test a web export automatically, run `node engine/scripts/play-web-export.mjs <folder>`, which launches headless Firefox (including software rendering when no GPU is available) until frames render. Pass `--until "<text>"` to also wait for a specific log line.

## VR frame timing

The VR renderer shares GPU uploads between eyes and caches draw commands separately for each eye.

- Hidden-area mesh: Rejects pixels outside lens visibility masks before world shading while retaining recommended eye resolution for geometry and depth.
- Half-resolution AO: Gathers and denoises ambient occlusion at half resolution with depth-aware silhouette reconstruction. Unused temporal and reflection buffers use minimal placeholders, and headset depth skips unused mip levels.
- Stereo command caching and instancing: Opaque and depth command caches are maintained per eye and per environment binding; static scenery caches draw commands until visibility, shader variants, or bindings change. Repeated untextured dynamic meshes batch into instanced draws in headset MSAA views with per-instance transforms, colors, and material rows (textured, emissive, and special-case meshes keep individual draws). Shared GPU uploads execute once per stereo frame. Hand and laser scripts update size, visibility, and color only on change while updating poses each frame.
- Frame pacing and probes: Simulation runs between `xrWaitFrame` and `xrBeginFrame` so SteamVR measures only GPU work between begin and end (non-renderable frames still emit balanced begin/end calls). Environment and reflection-probe filtering runs one compute dispatch per mip across all six cube faces (64 samples per texel, completing each source mip before sampling the next) distributed across frames, with both eyes sharing the same published environment blend.
- Submission: The GUI panel, vignette, and spectator copy record into the eye submission; the desktop mirror presents an owned copy after headset submission without holding released swapchain images.

Run the following benchmark in a release build.

```sh
cargo build --release -p asterune-player
cargo run -p asterune-game-core --features examples --example pack_game_project -- \
  engine/dev/places/showcase/materials-showcase /tmp/materials-showcase.astg
ASTERUNE_LOG=engine.app.vr=debug ASTERUNE_PERF_PATH=/tmp/asterune-vr.json \
  ASTERUNE_PERF_WARMUP_FRAMES=300 ASTERUNE_PERF_SECONDS=30 \
  target/release/asterune-player --vr \
  --game /tmp/materials-showcase.astg \
  --assets engine/dev/places/showcase/materials-showcase/assets
```

Wear the headset throughout warm-up and capture. Keep the spawn point, view direction, runtime resolution, and refresh rate constant across runs. Stop competing GPU and build workloads and disable `ASTERUNE_VR_CAPTURE`. The GPU timing report sums completed pass timings for both eyes excluding the runtime compositor. FPS measures actual application frame rate; CPU estimates exclude runtime presentation calls (`vr.wait` and `render.xr_submit` report runtime wait/submit costs separately).

## Component reference

The component registry in [`registry.rs`](../../crates/runtime/src/instance/object/registry.rs) generates the [built-in component reference](../guides/composition.md#reference-built-in-components). Run `cargo test -p asterune-runtime --lib docs_reference_is_current` to check it. Set `ASTERUNE_BLESS=1` on that command to regenerate it. When component documentation changes, regenerate the Astra API with `cargo run -p asterune-game-core --features examples --example dump_astra_api`.

## Studio accessibility

Studio's offscreen `ShellProbe` exposes focus, accessibility tree, and screen reader hooks without requiring a display or external screen reader:

- `accessibility()` and `accessibility_json()` inspect the live tree; `AccessTree::unnamed_controls()` finds interactive controls missing names.
- `focus_stops()` enumerates stops with their group, region, and trap scopes; `focused_id()`, `keyboard_focus()`, and `ring_on()` inspect current focus state.
- `announced()` returns messages sent via `UI:Announce`.
- `reader_set_value(name, value)`, `reader_set_text(name, text)`, and `reader_place_caret(name, byte)` simulate screen reader `SetValue` and `SetTextSelection` actions; `set_screen_reader(true)` simulates an active reader connection.

Studio's automated accessibility suite covers:

- `host::tests::accessibility`: Walks the main window and every Settings page using `Tab`, arrow keys, and `F6`, verifying every control is reachable, no hidden or unnamed element takes focus, and focus stays inside the Settings trap.
- `keyboard_reaches_every_home_control`: Runs the same keyboard traversal across Home.
- `every_theme_keeps_contrast` (`contrast_feature.astra`): Checks contrast ratios for every theme and accent hue.
