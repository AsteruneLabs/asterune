# Introduction

Asterune is an open-source 3D game engine written in Rust. It ships with Asterune Studio, a visual editor for building scenes, writing scripts, and playtesting games.

## Components

- **Asterune Studio** is the visual editor, providing a 3D viewport, script editor and debugger, terrain, material, and animation tools, and a profiler. See [Workspace](../guides/studio-workspace.md).
- **The engine** handles rendering, simulation, and runtime execution across [lighting and VFX](../guides/lighting-materials-and-vfx.md), [physics](../guides/physics.md), [characters](../guides/characters.md), [audio](../guides/audio.md), [UI](../guides/ui.md), and [multiplayer](../guides/multiplayer.md).
- **The `asterune` CLI** creates, checks, tests, and runs projects from the terminal. See [The `asterune` CLI](../guides/cli.md).

Studio and the CLI operate on the same project directory. Most project files are plain text, making projects straightforward to manage [in Git](../guides/projects-in-git.md).

## Languages

Games can be written in Astra or Rust against the same engine runtime.

| | Astra | Rust |
| --- | --- | --- |
| Summary | Typed dialect of Luau | Native systems language used to build the engine |
| Best for | General gameplay scripting and fast iteration | CPU-bound games and teams already using Rust |
| Requirements | Built into Studio and the CLI | The Rust toolchain |
| Guide | [Astra](../guides/astra.md) | [Rust games](../guides/rust-games.md) |

Examples in this documentation use Astra unless noted otherwise.

## Target platforms

Games export to Windows, macOS, Linux, web browsers, and [Android](../guides/mobile.md). Multiplayer projects can run a [dedicated server](../guides/multiplayer.md). [VR headsets](../guides/vr.md) are supported via OpenXR.

## Next steps

[Install Asterune](install.md), then follow [Your first game](first-game.md).
