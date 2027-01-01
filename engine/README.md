# Asterune Engine

Asterune Engine is a Rust game engine for block-based 3D worlds. Asterune Studio is its open-source editor. Games use a hierarchical `DataModel`, instances, services, events, and Astra scripts. Developers publish their own builds without an Asterune account, hosted API, asset library, website, or publishing service.

- [Studio MCP](../docs/guides/studio-mcp.md) lets an agent edit an open project. Run `asterune-studio mcp install`, then open the project.
- [Desktop exports](../docs/guides/export.md) bundle `asterune-player` with the game for Windows, macOS, or Linux. Edit the [in-game interface](../docs/guides/core-ui.md) under `EngineUI`.
- [Asterune Bridge](../docs/guides/mobile.md) runs the open game on paired Android phones and tablets with touch controls. It sends logs, frames, and breakpoint events to Studio.
- [Multiplayer exports](../docs/guides/multiplayer.md) include a standalone `asterune-server` that operators can host without registering a backend. Join with `./MyGame --connect play.example.com:27015`.

## Layout

The root Cargo workspace contains the Rust crates in `crates/`. The `engine/` directory contains resources and build tools.

```text
engine/
  assets/         everything embedded in the engine
  content/        material packs (read from disk, not embedded)
  dev/            design exports, demo places, import tooling (never shipped)
  platform/       the freedesktop entry Studio installs, and the Android app
                  (Asterune Bridge; `scripts/build-android.mjs` builds it)
  scripts/        build the player and server templates, package Studio, run
                  the suites
```

`assets` and `dev` divide on one rule: a file is under `assets/` if it
is compiled into the engine, and under `dev/` if it is not. An exported game is
a player, a game file and the project's assets. Built-in engine resources are
embedded; project resources are copied to the exported assets directory.
[`assets/README.md`](assets/README.md) and
[`dev/README.md`](dev/README.md) say what is in each, and
[`crates/project-assets/src/assets.rs`](../crates/project-assets/src/assets.rs) is the central
resource registry; [core-scripts](../crates/core-scripts) owns the bundled core
interface and its overlay contracts.

## Engine API design

Asterune should remain script-first. Engine functionality should generally be exposed through Astra, Instances, services, properties, methods, and events instead of hardcoded game-specific behavior.

Rust implements rendering, physics, networking, simulation, serialization, input, audio, and other engine systems. The DataModel and Astra APIs form the creator-facing layer.

When extending the engine:

- Prefer reusable systems over special cases.
- Expose functionality through logical classes and services.
- Keep APIs predictable, typed, and consistent.
- Keep client and server simulation aligned where practical.
- Improve confusing or outdated APIs when nothing current depends on the old shape.

## API names

Keep familiar names where they fit the API. Record each retired name and the reason for its removal in `api::withdrawal`.

Model importing, including PBR textures and export folders, is described in the
[model importer guide](../crates/mesh-import/README.md).
