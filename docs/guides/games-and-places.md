# Games and scenes

An Asterune project is a single game containing its code, material library, and scenes. Every saved hierarchy is a scene, whether it is a level, a lobby, a door, a prop, or a HUD. A scene can contain instances of other scenes that track their source while storing local changes as overrides. Each session has one `World` with shared game services, game code, and the active scene's content. Every new project starts as a game with one scene.

## Project layout

```text
my-game/
  asterune.json                 project manifest: name, ID, start scene, runtime, app
  Server/Main.script.astra      game-wide code and libraries:
  Shared/Config.astra             Server, Client, Shared, Materials (material library),
  Materials/                      and EngineUI (game overrides to built-in UI)
  scenes/
    lobby/                      directory scene
      scene.json                scene root record, metadata ("about"), and service settings
      Spawn.json                an Object (a block with a SpawnPoint component)
      Arena/                    an Object stored as a directory
        init.json
        Wall.json
      Door.server.astra         scene-scoped Script (runs while the scene is loaded)
      Terrain.json
      Terrain.data/<id>/r_0_0_0.region
    props/
      Crate.json                single-file scene containing its root and descendants
  blobs/                        content-addressed meshes and solids
  assets/                       asset library (`asset://...`): Images/, Materials/,
                                Audio/, Videos/, Fonts/ created upfront; TextureGraphs/,
                                Lighting/, Bakes/, BakedLighting/ created on first use
  .asterune/                    local machine state: caches, run snapshots, save history
```

Every file is plain text except `blobs/`, `*.region`/`*.cell`, and the binary assets under `assets/`. Nothing in `.asterune/` is committed to version control. Studio generates `.gitignore` and `.gitattributes` for new projects, and `asterune fmt` creates them if they are missing (see [Projects in Git](projects-in-git.md)).

### `asterune.json`

```json
{
	"format": 1,
	"projectId": "4a55fc4d-fdd4-4ce4-8e29-7a6b4ee56f65",
	"name": "My Game",
	"description": "A lobby and an arena",
	"start": "lobby",
	"runtime": { "format": 1, "sdk": "26.1", "language": "astra", "preset": "full" },
	"app": { "id": "game.my-game.4a55fc4d", "displayName": "My Game" }
}
```

- `projectId`: Stable identifier preserved across machines, builds, and renames; scene numbers and script IDs are derived from it.
- `start`: Key of the scene players join first (optional when the project has only one scene).
- `runtime`: Build configuration (see [Rust games](rust-games.md) for Rust runtime options).
- `app`: Export application metadata (see [Exporting](export.md)).

Unknown keys in `asterune.json` are rejected on load.

### Scenes

A scene's **key** is its path under `scenes/` without the file extension, such as `lobby`, `props/Crate`, or `props/perk-machines/Juggernog`. A scene is stored either as a single file (`scenes/props/Crate.json`, whose root is the file's instance) or as a directory containing `scene.json` (the root record alongside child files). Directories without a `scene.json` only group scenes. The root instance name is the final segment of the key.

A scene root can include an `about` block used by game menus and Studio:

```json
{
	"class": "Folder",
	"about": {
		"title": "The Arena",
		"summary": "The main map",
		"tags": ["map"],
		"meta": { "chapter": 1 },
		"features": ["@acme/quests:journal"]
	}
}
```

`features` lists package features enabled while the scene is loaded. A main scene's `features` replaces the project's active feature list; an additive scene's `features` adds to it (see [Packages](packages.md)).

Scene lighting and atmosphere are authored as content: an `Environment` instance (created as `Environment.json` in new scenes with brightness, ambient, tonemapper, and `Sky`, `Atmosphere`, `Clouds`, and post-processing components) plus any `Volume` instances that blend overrides at the camera's location. The first `Environment` in the main scene is active (`World.Environment`).

### Project settings

Game-wide settings (gravity, wind, streaming, networking, player limits, audio mix) live in `settings.json` at the project root, grouped by category with optional per-platform overrides:

```json
{
	"Physics": { "Gravity": 30 },
	"Network": { "ReplicationRate": 30 },
	"platforms": { "mobile": { "Streaming": { "TargetRadius": 256 } } }
}
```

Settings resolve in order: engine defaults → packages → `settings.json` → platform overrides. Scripts read and modify them through the `Settings` service using typed properties or string keys:

```luau
local Settings = game:GetService("Settings")
print(Settings.Physics.Gravity, Settings:Get("Physics.Gravity"))
Settings:Set("Physics.Gravity", 20)
```

Settings marked `live` can be changed at runtime; all others are read at startup. Use `asterune config get|set Physics.Gravity [--platform mobile]` to edit `settings.json` from the CLI, and `asterune check` to validate it. Studio's **Game Settings** page is generated from the same schema. Per-player preferences (graphics quality, volume, controls, UI) are stored on the player's device and changed in the in-game settings menu instead.

### File conventions and serialization

| File | Instance |
| --- | --- |
| `Server/Main.script.astra` | Game-level `Script` (runs in the context of its root folder, e.g., server in `Server/`) |
| `scenes/lobby/Door/Open.client.astra` | Scene-scoped `Script` with `RunsOn` set to `Client` |
| `Shared/Config.astra` | Game-level `ModuleScript` |
| `Shared/Mode/init.astra` | `ModuleScript` with child instances in its directory |
| `Shared/Components/Health.component.astra` | `ComponentDefinition` |
| `Server/Regen.system.astra` | `System` |
| `Main.script.meta.json` | Sidecar metadata: explicit ID (overriding path-derived ID), attributes, tags, and properties |
| `scenes/lobby/Map.json` | Instance and its descendants in one file |
| `scenes/lobby/Town/` + `init.json` | `Folder`, or an `Object` stored as a directory (one file per child) |
| `<Name>.data/<id>/...` | Terrain regions and foliage cells |

Scene-scoped scripts live inside the scene and specify `RunsOn`. Modules that only the server should access belong in `Server/`, because modules inside a scene replicate to clients with that scene.

Scene JSON files contain `class`, `id`, `name` (omitted on the file's root, which takes the filename), `properties` (only non-default values, using public script names), `attributes`, `tags`, `components` (including built-in Object components under `@Geometry`, `@Renderable`, and so on; see [Composition](composition.md#saved-properties)), `scene` (for scene instances), and `children` sorted by name. Meshes are stored as hashes referencing files in `blobs/`. Hand-authored files can omit `id` fields; the loader assigns IDs automatically and the next save or `asterune fmt` writes them to disk.

Siblings with identical names are disambiguated on disk using the prefix of the instance ID (for example, `Wall~3f9k2.json`).

### Scene instances

```json
{
	"class": "Object",
	"id": "dg34y86c9wer4",
	"properties": { "LocalTransform": { "position": [4, 0, 2] } },
	"scene": {
		"source": "props/Crate",
		"overrides": {
			"000000000002t": { "properties": { "Color": [1, 0, 0] } },
			"000000000002u": { "removed": true }
		}
	}
}
```

A scene instance expands on load from its source scene. The instance record overlays the source's root, and `overrides` overlays descendant nodes keyed by their IDs in the source scene. Each override entry can modify `name`, `order`, `properties`, `attributes`, `tags`, and `components`, specify `removeComponents` or `removed`, and append `children` under that node (the instancing node's own `children` are added under its root).

On save, Asterune recomputes `overrides` by comparing the instance against its source, preserving local edits while allowing updates to the source scene to propagate to every instance. Overrides targeting nodes removed from the source are retained and reported until resolved. Instances whose source is missing or forms a cycle are preserved as written. Node IDs inside an instance are deterministically derived from the instance ID and the source node ID on every load.

## Editing and running in Studio

Open a project directly to a specific scene from the command line:

```sh
asterune-studio open ./my-game --scene arena
```

### Scenes in the Assets browser

One Studio window holds the open project. Scenes appear in **Assets** alongside regular asset files, each shown as a tile with a thumbnail, kind (`Scene` when its root is a plain `Folder`; `Prefab` for any other root), and start-scene badge. A scene's key determines its folder path in **Assets** (`levels/arena` appears inside `levels` even though scenes are stored under `scenes/` on disk). Package scenes appear read-only under `@scope/name` in **Packages**.

Filter the browser with **Home → Scenes** or `kind:scene` for scenes, and `kind:prefab` for prefabs. Clicking a tile selects it and displays its details (key, summary, tags, scenes it uses, and scenes that use it). Click the selected tile again or choose **Open** to open it.

A scene tile's context menu provides:

- **Open**, **Open Beside**, and **Place**
- **Set as Start**, **Rename**, and **Move to** (updates references automatically)
- **Edit details...** (updates `about` fields immediately), **Copy key**, **Find references**, and **Move to package** (under **More**)
- **Delete** (blocked while any scene references it)

Moving a scene or a folder of scenes prompts to save unsaved changes first, moves files atomically for folders (all or none), and reloads open tabs under their new keys. Folders containing scenes cannot be deleted, and a folder and a scene may share a name. Choosing **New Scene** in empty folder space creates a scene keyed in that folder. Dragging an instance from the Explorer into **Assets** extracts it into a new scene and converts the original into an instance of it.

### Tabs, saving, and external changes

Each open scene has its own document tab preserving undo history, selection, camera, script tabs, and unsaved edits. Edits to game-wide code carry across tabs. Closing a tab with unsaved edits prompts first. Prefabs open framed on a neutral stage.

Saving rewrites only the files whose instances changed (moving one Object rewrites only that Object's file) and records the replaced files in save history. External file changes (such as `git pull` or an external editor) merge into the open scene as a single undo step; Studio prompts per file only when a changed file also contains unsaved local edits. Editing a source scene reloads open scenes that instance it so instances stay current.

### World root, prefabs, and Explorer layout

When editing a scene whose root is a plain `Folder`, `World` represents that root: inserting with nothing selected adds directly to `World`, all direct children of `World` save into the scene (excluding `World`'s default `Camera` and an empty `Terrain`), and `World`'s attributes and tags belong to the scene root. Scenes whose root is another class (`Object`, `ScreenGui`, or an instance of another scene) display that root as a child of `World`.

- **Store as Folder** / **Store as File** (Object context menu in Explorer) switches between storing a hierarchy in one file or as a directory with one file per child (the default for large imported models).
- **Insert Scene** (MCP `insert_scene`) places an instance of another scene.
- **Make Prefab...** (Explorer and viewport context menus) writes the selected instance to a new scene and replaces it with an instance of that scene.
- **Open Scene** (context menu and Inspector linked bar) opens the source scene for editing.
- **Unlink** converts an instance into local content owned by the current scene.

Inside a scene instance, modified fields are highlighted in the Inspector with an accent color and border, with **Revert** and **Apply to source** actions on each row. The Explorer marks children added by the instance with a `+` indicator. Scene details in **Assets** list dependencies, dependents, and any reference cycles.

In the Explorer, the `World` row displays the active scene's name and exposes scene actions (set start scene, rename, close). Below the scene tree, a **Game** divider separates scene content from game-wide services (`Players`, `Shared`, `Server`, `Client`, etc.).

**Open Beside** (from a scene's menu in Assets, its tab, or the `World` row) loads another scene into the editor World alongside the active scene, matching runtime `Scenes:Load`. The secondary scene appears under a row marked *beside* with an unsaved-edits indicator dot and a `×` close button, saves only to its own files, and remains loaded during playtests.

### Playtesting and transitions

**Run** (**Play**) starts the game from the currently open scene along with any scenes open beside it. Unsaved edits in open scenes are passed to the playtest in serialized form (reading meshes by hash from `blobs/`); all other scenes load from disk on demand. `asterune run` packs projects into `.asterune/run/`.

At runtime, `Scenes.Current` describes the active scene and `Scenes.All` lists all scenes in the project. `Scenes:Go(destination, options)` requests a session transition, and `Scenes:Send` transfers selected players from the server (see [Multiplayer](multiplayer.md)).

## Scenes at runtime

A session has one `World`. As in Studio, a main scene with a plain `Folder` root mounts directly into `World` (`Scenes.Main.Root == World`), while any other root class mounts under `World`. Additional scenes can load additively under their own roots, unload independently, or be instantiated dynamically. `Scenes:Change` removes the previous main scene's content and unloads additive scenes. It preserves the `Camera` under `World`, player bodies, and engine-created instances. It updates the attributes and tags on `World` to match the new scene root.

```luau
local Scenes = game:GetService("Scenes")

-- Additive load: loads the cellar alongside the current main scene asynchronously.
local cellar = Scenes:Load("interiors/Cellar")
cellar.Loaded:Connect(function() print("in", cellar.Root) end)
-- cellar.State transitions from "Loading" to "Loaded".
-- cellar.Progress runs 0 -> 1: the first 0.25 covers reading the scene, and
-- the remaining 0.75 tracks streaming of referenced textures and meshes
-- (reaches 1 immediately at "Loaded" on headless servers).

-- Scoped additive load: stream a scene only to specific players (such as a private room or tutorial).
Scenes:Load("interiors/Vault", { For = { player } })

-- Replace the main scene (and unload additive scenes); players spawn at the Object named Gate.
-- Fires Scenes.MainChanged with the new scene.
Scenes:Change("arena", { Entry = "Gate" })

-- Dynamic instancing and pooling: Destroy returns pooled instances to the pool.
local coin = Scenes:Find("props/Coin")
Scenes:Pool(coin, 32)
coin:Instantiate({ Parent = world, Pose = Transform.new(0, 3, 0) })

-- Unloading: Unloading fires first so scripts can reparent objects that should persist;
-- the remaining subtree is destroyed on the next frame.
Scenes:Unload(cellar)
```

`Scenes.Loading`, `Scenes.Loaded`, and `Scenes.Unloading` fire globally for all scenes, while individual handles expose `Loaded`, `Unloading`, and `Failed`. Scene-scoped scripts start when their scene enters `World` and stop when it unloads. `Scenes:SceneOf(instance)` returns the scene owning an instance (reparenting updates ownership). `Scenes:Find(key)` returns a `Scene` handle supporting metadata lookup, `:Instantiate`, and `:Preload`.

### Save games

`Scenes:Snapshot()` serializes currently loaded scenes as source overrides plus any instances spawned outside them, and `Scenes:Restore(snapshot)` restores that state. The snapshot is a plain table (`{ scenes, spawned }` of serialized scene text) that can be persisted with `Storage`. Player characters and scripts are excluded.

Rust exposes the same operations on `WorldEdit` (`load_scene`, `change_scene`, `unload_scene`, `instantiate_scene`, `pool_scene`, `snapshot_scenes`, `restore_scenes`) and read queries on `WorldRead` (`loaded_scenes`, `scene_of`, `scene_events`). `Scenes:Go` transfers players to another server session starting in the specified scene.

See [Exporting](export.md) for packaging self-contained builds (including all meshes) and configuring the start scene.
