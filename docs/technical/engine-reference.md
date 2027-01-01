# Engine source reference

Use these links to trace game and Studio behavior to its implementation and tests.

## Project files

- [`scene.rs`](../../crates/runtime/src/scene.rs)
- [manifest reader](../../crates/runtime/src/layout/manifest.rs)
- [`project_settings.rs`](../../crates/runtime/src/project_settings.rs)
- [`serialize/json.rs`](../../crates/runtime/src/serialize/json.rs)
- [`layout.rs`](../../crates/runtime/src/layout.rs)
- [`place.rs`](../../crates/scripting/src/scripting/services/place.rs)

## Script components

- [component API](../../crates/scripting/src/scripting/components/api.rs)
- [component tests](../../crates/scripting/src/scripting/tests/components.rs)
- [query API](../../crates/scripting/src/scripting/components/query.rs)

## Render passes

The engine routes geometry between the world and viewmodel passes in [`frame_scene.rs`](../../crates/engine/src/app/state/frame_scene.rs).

## Lighting

| Subsystem | Source |
| --- | --- |
| Probe atlases, cell grids, and baking | `crates/render/src/render/lighting/probes*`, `shaders/light_probes.wgsl` |
| `.astbake` format and CPU sampling | `crates/runtime/src/baked_lighting/` |
| Studio tasks | `crates/studio/src/host/lighting.rs`, `lightmaps.rs` |
| Lightmap baking and rendering | `crates/geometry/src/lightmap.rs`, `crates/runtime/src/baked_lighting/lightmaps.rs`, `crates/engine/src/lightmaps.rs`, `crates/render/src/render/lighting/lightmaps.rs` |

Visual reference shots (`irradiance-volumes`, `irradiance-volumes-fog`, `probe-leak`, `reflection-probes`) are documented in [the gallery](../../crates/engine/gallery/README.md).

## Game audio

- [audio scripting tests](../../crates/scripting/src/scripting/tests/audio.rs)
- [`character/CharacterSounds`](../../crates/core-scripts/src/native/character_sounds.rs)

## Video codecs

[Demuxers and decoders](../../crates/video)

## System providers

`SystemProvider` (clipboard, URLs, notifications, pickers, processes, locale, hardware), `SocketProvider`, and `PlatformProvider` are host services alongside files and HTTP ([Providers](../technical/providers.md)). Tests use `ScriptedSystem`, `LocalSockets` on loopback, and `MemoryPlatform`.

## Host capabilities

Hosts configure capabilities alongside their [Providers](../technical/providers.md) once before scripts start (the player reads its manifest; Studio reads the project settings):

```rust
use asterune_game_core::capabilities::{Capabilities, Capability, ShippedScripts};

world.set_capabilities(Capabilities::default().with(Capability::Sockets), ShippedScripts::All);
assert!(world.capabilities().allows(Capability::Sockets));
```

## Plugin host

[`plugins.rs`](../../crates/studio/src/host/plugins.rs) routes editor requests and plugin bridge calls. [`method.rs`](../../crates/studio/src/host/plugins/method.rs) lists methods and dispatches permission checks. The plugin manager handles discovery, approvals, installation, and updates. Unloading a plugin cancels pending file choosers. Viewport queries use a separate shell check before returning instance details.

## Playtest processes

Studio runs each playtest in a child process and communicates over pipes and shared memory.

Studio writes JSON commands (`{"inspect":{...}}`, `{"embed":{...}}`) to the child’s standard input and reads replies from its log pipe. A dedicated writer thread prevents a game paused in a native debugger from blocking Studio. The writer drops commands when the backlog is full. [Environment variables](environment.md) configure the snapshot directory (`ASTERUNE_INSPECT`) and the shared frame channel and viewport dimensions (`ASTERUNE_EMBED`).

- Offscreen frame transfer: Embedded clients render offscreen into a staging buffer and copy completed frames into triple-buffered shared memory (newest frame, Studio-claimed frame, and active write slot) without stalling the render loop or causing tearing. Storage is pre-allocated on creation, falling back from `/dev/shm` to the system temp directory if `/dev/shm` lacks space. Studio displays frames as a live texture (`asterune://video/<id>`) via reusable staging buffers.
- Frame pacing and input: Studio communicates its display refresh interval and next present time; the game tracks recent frame durations (high percentile over the last 32 frames) to start each frame just in time while keeping at most two frames in flight. Forwarded viewport events pass through the same `EngineState::on_*` input path as a standalone window.
- Pause and snapshots: Pausing skips simulation systems (scripts, physics, animation, tweens) while continuing to render and holding back gameplay/UI input. Live snapshots capture a shared copy of the instance tree and IDs on the frame thread, serialize on a background thread, and load into a per-process mirror document in Studio.

## Editor tools

The test `editor_tools_scene_remains_source_editable` (`crates/studio/src/host/tests/editor_tools_project.rs`) builds the scene through the same commands used by Studio and agents and verifies every dependency link. Run it with `ASTERUNE_WRITE_DEMO=<folder>` to regenerate the checked-in copy at Production quality; the ignored `editor_tools_capture` test writes reference captures (lit, close-up, lightmap density) to `ASTERUNE_CAPTURE`.

## MCP protocol

- [source file](../../crates/studio-services/src/mcp/guide.md)
- [definitions](../../crates/studio-services/src/mcp.rs)

## Networking

- [profile schema](../../crates/server-core/src/profiles.rs)
- [standalone startup](../../crates/server/src/lib.rs)
- [join warning](../../crates/server/src/config.rs)
- [operator schema](../../crates/server/src/config.rs)
- [status implementation](../../crates/server/src/status.rs)
- [control module](../../crates/server-core/src/control.rs)
- [`quick_messages.server.astra`](../../crates/server-core/examples/quick_messages.server.astra)
- [`ServerPlugin`](../../crates/server-core/src/plugins.rs)
- [`rejoin_delay.rs`](../../crates/server/examples/rejoin_delay.rs)
- [`TokenAuthority`](../../crates/server-core/src/session.rs)
- [`ConnectionAuth::Token`](../../crates/engine/src/config.rs)
- [`networking.rs`](../../crates/scripting/src/scripting/tests/networking.rs)
- [net](../../crates/net)
- [net-udp](../../crates/net-udp)
- [net-loopback](../../crates/net-loopback)
- [game-protocol](../../crates/game-protocol)
- [server-core](../../crates/server-core)

## Export formats

- [Export CLI and help](../../crates/studio-services/src/cli/release.rs)
- [Volumes and the key slot](../../crates/volume/src/lib.rs)
- [Compiled scripts](../../crates/scripting/src/scripting/compiled.rs)
- [Player manifest](../../crates/player-meta/src/player.rs)
- [Player discovery and launch](../../crates/player/src/main.rs)
- [Template builder and compatibility descriptors](../../engine/scripts/_player-templates.mjs)

## Export settings

- [`profiles.rs`](../../crates/studio-services/src/export/profiles.rs)
- [`modules.rs`](../../crates/build/src/modules.rs)
- [`content.rs`](../../crates/build/src/content.rs)

## Android input

- [Android app](../../engine/platform/android)
- [Bridge crates](../../crates/bridge)
- [`touch.rs`](../../crates/scripting/src/scripting/tests/touch.rs)

## Model importing

- [Model importing](../../crates/mesh-import/README.md)
