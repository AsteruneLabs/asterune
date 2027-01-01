# Coming from another engine

This page maps Asterune terminology to Unity, Godot, and Unreal Engine and highlights key architectural differences.

## Terminology

| Asterune | Unity | Godot | Unreal Engine |
| --- | --- | --- | --- |
| [Object](../guides/composition.md) | GameObject | Node3D | Actor |
| [Component](../guides/components.md) | Component | Child node | Actor Component |
| [Scene](../guides/games-and-places.md) | Scene or prefab | Scene | Level or Blueprint |
| Recipe | Create menu preset | | Place Actors preset |
| Service | Singleton manager | Autoload | Subsystem |
| Event | C# event or UnityEvent | Signal | Event Dispatcher |
| `Script` | MonoBehaviour | Script on a node | Blueprint or C++ class |
| `ModuleScript` | C# class | Script with `class_name` | C++ class |
| [`RemoteEvent`](../guides/multiplayer.md) | RPC | `@rpc` function | RPC |
| [`MaterialVariant`](../guides/lighting-materials-and-vfx.md) | Material | Material | Material Instance |
| [`AnimationGraph`](../guides/animation.md) | Animator Controller | AnimationTree | Animation Blueprint |
| [`ScreenGui`](../guides/ui.md) | Canvas | CanvasLayer | Widget Blueprint |
| [Entities](../guides/entities.md) | Entities (DOTS) | MultiMesh or servers | Mass Entity |
| [Package](../guides/packages.md) | Package | Addon | Plugin |

## Key differences

### Unified scenes

Asterune does not distinguish between levels and prefabs. Levels, props, and UI screens are all scenes, and any scene can be instanced inside another.

### Scripts are not per-Object components

Instead of attaching a script to every `Object`, a single script typically manages a group of objects by querying tags or components and connecting to their events. Per-object state belongs in a [custom component](../guides/components.md).

### Server/client split by default

Gameplay is split into server and client code from the start, including in single-player games. Review [Server and client](core-concepts.md#server-and-client) before structuring your scripts.

### Frame and physics callbacks

| Timing | Asterune | Unity | Godot | Unreal Engine |
| --- | --- | --- | --- | --- |
| Every frame | `Time.Update` | `Update` | `_process` | `Tick` |
| Every physics step | `Time.PhysicsStep` | `FixedUpdate` | `_physics_process` | Async physics tick |
| Delayed execution | `task.delay` | Coroutine | `await` a timer | Timer |

### Units and coordinate axes

| | Asterune | Unity | Godot | Unreal Engine |
| --- | --- | --- | --- | --- |
| One unit | 1 m | 1 m | 1 m | 1 cm |
| Up | Y | Y | Y | Z |
| Forward | -Z | Z | -Z | X |

## Migrating assets and code

Studio imports glTF, FBX, OBJ, PLY, and STL models with materials, skeletons, and animations, and includes a Blender bridge. Prefer glTF when exporting from another engine. See [Importing assets](../guides/importing.md).

Scripts must be rewritten. Developers familiar with C#, GDScript, or Lua can pick up [Astra](../guides/astra.md) quickly; for native compiled gameplay, see [Rust games](../guides/rust-games.md).
