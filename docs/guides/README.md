# Developer guides

Build games and Studio plugins with Asterune Engine and Studio. For building the engine or Studio from source, see the [technical documentation](../technical/README.md).

## Projects

| Topic | Description |
| --- | --- |
| [Games and scenes](games-and-places.md) | Project layout, `asterune.json`, scenes, project settings, and scene instances. |
| [The `asterune` CLI](cli.md) | Creating, building, running, testing, and checking games from the terminal. |
| [Projects in Git](projects-in-git.md) | Repository layout, diffs, merging, `asterune check`, and `asterune fmt`. |
| [Updates](updates.md) | Release channels, automatic updates, enterprise policy, and project SDK upgrades. |

## Studio

| Topic | Description |
| --- | --- |
| [Workspace](studio-workspace.md) | Home window, docking, layouts, command palette, references, settings, version history, and background tasks. |
| [Inspector](studio-inspector.md) | Focus navigation, locking, multi-selection, edit modes, value expressions, and hover previews. |
| [Editor tools](editor-tools.md) | View modes, asset workspace, 2D view, mesh modeling and CSG, UV editing, curves, texture graphs, bakes, fracture, and lightmaps. |
| [Script editor and debugger](scripting-and-debugging.md) | Code editor, Problems panel, multi-process debugger, `F9` developer console, and `Tests`. |
| [Playtesting](playtesting.md) | Viewport playtesting, pausing, stepping, Live mode, movement/camera debuggers, and Player View. |
| [Profiler](profiler.md) | Studio Profiler captures, flame graphs, script hotspots, Chrome traces, `stat` overlays, and `Stats`. |
| [Studio in a browser](studio-in-a-browser.md) | Hosting Web Studio, browser project storage, and platform differences. |
| [Studio MCP](studio-mcp.md) | Client setup and authoring open documents through MCP. |

## Collaborate

| Topic | Description |
| --- | --- |
| [Working together](collaborate.md) (not available yet) | Real-time multi-user editing, offline work, history, branches, and roles. |
| [Self-hosting](collaborate-self-hosting.md) (not available yet) | The Collaborate server. |

## Programming

| Topic | Description |
| --- | --- |
| [Astra](astra.md) | Asterune's typed Luau dialect: pipelines (`\|>`), `try`, opaque types, and project layout conventions. |
| [Rust games](rust-games.md) | Writing gameplay in Rust without Astra in the build. |
| [Objects and composition](composition.md) | Objects, GUI elements, Environments, Cameras, recipes, and the built-in component reference. |
| [Custom components](components.md) | Defining, replicating, and querying typed data on instances. |
| [Gameplay services](gameplay-services.md) | `Time`, `Tweens`, `Tags`, `Storage`, `Localization`, `Assets`, `Log`, `Settings`, `History`, `Reflection`, and `@asterune/*` packages. |
| [Entities](entities.md) | High-count entity world, `EntitySpawner`, Foliage, chunk systems, promotion, and replication. |
| [Packages and plugins](packages.md) | Using, creating, and publishing game packages and Studio plugins. |
| [Native modules](native-modules.md) | Rust libraries callable from Astra games. |

## Gameplay

| Topic | Description |
| --- | --- |
| [Characters](characters.md) | Player control, `Movement`, `Animator`, `@asterune/character`, NPCs, and IK. |
| [Input and cameras](input-and-cameras.md) | `input.json` actions and contexts, `Input` rebinding and rumble, `CameraRig`, `ProximityPrompt`, and `Clickable`. |
| [Physics](physics.md) | Rigid bodies, colliders, collision groups, buoyancy, mechanical and mover constraints, and spatial queries. |
| [Pathfinding](navigation.md) | `Navigation:CreatePath`, `NavArea`, `PathfindingLink`, replanning, and `Movement` integration. |
| [Animation](animation.md) | Clips, `AnimationGraph` state machines, blend trees, procedural `RigControl` solvers, retargeting, morph targets, and Studio's Animation and Rig panels. |

## World and graphics

| Topic | Description |
| --- | --- |
| [Importing assets](importing.md) | glTF, FBX, OBJ, PLY, STL, Blender bridge, skeletons, morph targets, lighting imports, IES profiles, and LUTs. |
| [Lighting, materials, and effects](lighting-materials-and-vfx.md) | `Environment`, skies, post-processing, real-time lights, `MaterialVariant`, `SurfaceShader`, decals, particles, beams, and trails. |
| [Baked lighting](baked-lighting.md) | Light probes, reflection probes, lighting scenarios, and lightmaps. |
| [Terrain](terrain.md) | Sculpting, stamps, procedural materials, and terrain generation. |
| [Water](water.md) | Lakes, rivers, seas, buoyancy, wakes, splashes, and scripting. |
| [Customizing the renderer](rendering.md) | Overriding built-in shaders, custom Rust render passes, anti-aliasing, fog, and mesh particles. |
| [Render layers](render-layers.md) | Separating camera visibility and viewmodel depth layers. |

## Interface

| Topic | Description |
| --- | --- |
| [Building interfaces](ui.md) | GUI containers and controls, layout and styling components, `Text`, `UI`, `EditableImage`, and Astrux. |
| [UI shaders](ui-shaders.md) | Custom WGSL GPU effects on GUI elements. |
| [In-game UI](core-ui.md) | Customizing default in-game UI controllers and views. |
| [Accessibility](accessibility.md) | Keyboard focus, screen readers, contrast, and testing. |

## Audio and video

| Topic | Description |
| --- | --- |
| [Audio](audio.md) | Spatial and 2D `Sound`, `SoundGroup` buses and ducking, `SoundEffect` DSP, procedural PCM streams, and character sounds. |
| [Video](video.md) | `VideoFrame` playback, codecs, and API reference. |

## Network

| Topic | Description |
| --- | --- |
| [Multiplayer](multiplayer.md) | Dedicated servers, replication settings, admin commands, plugins, and load testing. |
| [HTTP and WebSockets](http.md) | Requests, streams, WebSockets, egress policy, and the Network panel. |

## Files and system

| Topic | Description |
| --- | --- |
| [Capabilities](capabilities.md) | Declaring and enforcing OS, file, window, and network permissions. |
| [Files](files.md) | Sandboxed filesystem roots, quotas, file pickers, and save slots. |
| [Window](window.md) | Title, display mode, monitors, file drops, and saved window placement. |
| [System services](system.md) | OS integration, graphics settings, raw sockets, and store platforms (Steam). |

## Publishing

| Topic | Description |
| --- | --- |
| [Exporting](export.md) | Desktop, web, and dedicated server exports, asset cooking, manifests, and signing. |
| [Mobile](mobile.md) | Android testing with Asterune Bridge, device emulation, touch input, and standalone APK packaging. |
| [VR](vr.md) | OpenXR headset support, hand tracking, input recipes, the VR simulator, and performance tuning. |
