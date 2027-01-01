# Studio MCP setup and authoring

Studio's Model Context Protocol (MCP) server edits the currently open, unsaved document. Agent actions and manual edits share the same undo stack, and saving to disk remains explicit.

## Connecting a client

Install the integration and open a project with Studio on your `PATH`:

```sh
asterune-studio mcp install
asterune-studio open /absolute/path/to/my-game
```

`mcp install` configures supported MCP clients detected on the machine. To target specific clients, pass one or more of `codex`, `claude-code`, `claude-desktop`, `cursor`, `windsurf`, or `vscode`:

```sh
asterune-studio mcp install cursor vscode
asterune-studio mcp status
asterune-studio mcp config
asterune-studio mcp uninstall cursor vscode
```

The installer adds or updates the `asterune-studio` entry while preserving existing MCP servers. `mcp config` prints the configuration snippet without writing it. For manual client configuration, use the absolute path to the `asterune-studio` binary:

```json
{
  "mcpServers": {
    "asterune-studio": {
      "command": "/absolute/path/to/asterune-studio",
      "args": ["mcp"]
    }
  }
}
```

The client launches `asterune-studio mcp` as a stdio MCP server, which discovers the running Studio instance over an authenticated loopback connection. Do not hardcode a port or token in client config. When multiple Studio windows are open, pin a project with `"args": ["mcp", "--project", "/absolute/path/to/my-game"]`. Run `mcp status` to inspect active editors and configured clients.

Agent access is controlled by a machine-level preference. Launch with `open <project> --no-agents` to disable agent access for a single session. Add `--scene <key>` to open a specific scene in a multi-scene project.

## Inspecting, editing, and saving

When connecting, read the `asterune://studio/guide` resource. It documents coordinates, parenting, transactions, assets, and scene workflows. Use the live `tools/list` schemas to check arguments for the installed version.

| Task | Tools |
| --- | --- |
| Inspect the document and engine API | `get_scene`, `get_instance`, `get_api` |
| Read and interact with the Studio Inspector | `inspect`, `act` |
| Create, modify, or select scene content | `edit_scene`, `execute_astra`, `select_instances` |
| Capture an engine-rendered PNG | `render_scene` |
| Verify gameplay and performance | `analyze_script`, `playtest`, `inspect_game`, `get_console`, `profile` |
| Edit terrain | `terrain` |
| Manage open scenes | `list_scenes`, `open_scene`, `open_beside`, `close_beside` |
| Run Studio tools and commands | `commands` |
| Place and unlink scene instances | `insert_scene`, `unlink` |
| Create, rename, or delete scenes and manage overrides | `make_scene`, `rename_scene`, `delete_scene`, `scene_overrides`, `scene_dependencies` |
| Manage project assets | `list_assets`, `import_assets`, `import_model`, `import_material`, `use_asset` |
| Save or navigate undo history | `save_project`, `undo`, `redo` |

### Importing models

`import_model` exposes the same options as the import dialog:
- `scale`: scale factor applied on import.
- `weld`: vertex merge threshold in source file units (defaults to 1/100,000th of the model's size).
- `colliders`: when disabled, imported parts have no colliders.
- `skeleton`: when disabled, skinned meshes import at rest pose without bones or animation clips.

Imported models are wrapped in a group `Object` at the file's origin containing the mesh parts, so moving the group moves the entire model. Setting `position` places the center of the model's bottom face at that coordinate; omitting it preserves the source coordinates. When `parent` is specified, both transform and position are evaluated in the parent's coordinate frame. Any part whose source origin differs from its geometric center (such as a hinge) is wrapped in a subgroup at that origin.

### Querying the scene and API

Start with `get_scene`, then use numeric instance IDs and exact property names returned by `get_instance`. `get_api` returns concise results depending on arguments:
- `query` (for example, `"look vector"`): paged matching names and members, listing every class containing each member.
- `name`: full signature list for that class, enum, data type, global, or type.
- `name` and `member`: complete documentation for that member.
- `kind` alone (`classes`, `enums`, `dataTypes`, `globals`, or `types`, which covers parameter/return tables and settings by category): lists all names in that kind.

Common properties shared by all instances are documented on `Instance`. Class entries include parenting rules (`parents`, `children`, `requiredHome`, and `naturalHome`).

### Batch edits and scripting

`edit_scene` applies an entire batch of operations as one atomic undo step. A unique `key` on a `create` or `duplicate` operation can be referenced by subsequent operations in the same batch:

```json
{
  "label": "Build gate",
  "operations": [
    {"op": "create", "class": "Object", "name": "Gate", "key": "gate"},
    {"op": "create", "class": "Object", "recipe": "Block", "physics": "Static", "name": "LeftPost",
     "parent": "gate", "key": "post",
     "properties": {"Geometry.Size": [1, 8, 1], "Position": [-5, 4, 0]}},
    {"op": "duplicate", "id": "post", "key": "right"},
    {"op": "set", "id": "right", "properties": {"Name": "RightPost", "Position": [5, 4, 0]}},
    {"op": "component", "id": "gate", "add": ["Trigger"]}
  ]
}
```

All spatial entities are `Object` instances composed of a transform frame and components (see [Composition](composition.md)). Component fields use `Kind.Field` notation (such as `Geometry.Size` or `Renderable.Color`). `component` operations add or remove components on any host (`Object`, GUI element, `Environment`, or `Camera`). Passing a `recipe` from the Insert menu (`Block`, `Ball`, `Cylinder`, `Wedge`, `Truss`, `TriggerZone`, `InvisibleWall`, `MovingPlatform`, and others) creates the same preset as Studio's Insert action. Shape recipes combine `Geometry`, `Renderable`, `Collider`, and `RigidBody`; `physics` (`Static`, `Dynamic`, or `Kinematic`, matching Studio's Physics menu) configures the body, with `Static` omitting `RigidBody`. Invalid classes, properties, references, or parenting rules abort the entire transaction. Omitting `parent` on `create` places the instance in its class's `naturalHome` (such as `World` for an `Object` or `Server` for a script).

`execute_astra` runs synchronous Astra code against an isolated copy of the scene and commits the result as a single undo step on success. It does not start existing scripts or step the simulation. Yields, deferred work, or runtime errors discard the copy. For gameplay behavior, create script instances, assign `Source`, then use `analyze_script` and `playtest`.

### Units and rendering

- Positions are object centers in Y-up meters; sizes are full extents.
- `Rotation` properties use XYZ Euler degrees; `Transform.Angles` uses radians.
- Property colors use RGB `0`–`255`; `Color.new` uses `0`–`1`.
- Leave structural geometry static (without a `RigidBody`).
- Minimum size is 1 mm on every axis; `edit_scene` clamps smaller values and reports them in `warnings`.

`render_scene` captures the open document from an independent camera and requires a graphics adapter. It waits up to 6 seconds for auto-exposure, indirect lighting, and textures to converge so materials match in-game appearance. Review rendered output before calling `save_project`. If a mutation response is lost, inspect the scene state before retrying.

## The Inspector

`inspect` retrieves a subject's Inspector view as rendered by Studio's [Inspector](studio-inspector.md). Supported subject URI formats:

- `instance:<id>` and `instance:<id>/<Component>` (scene instance or component)
- `asset://<path>` (project asset), `asset://<graph>#node=<id>` (texture graph node), `asset://<graph>#<Output>` (graph output)
- `generated://<path>` (Studio-generated image, such as a lightmap page or bake map)
- `bake:<path>`, `problem:<key>`, `task:<id>`, `code:<id>`, `package:<row>`, `setting:<page>:<id>`
- `foliage:<index>`, `point:<curveId>:<index>`, `key:<keyframeId>`
- `scene:` (active scene) or `scene:<key>`
- Collaborate subjects: `comment:<id>`, `participant:<id>`, `version:<seq>`, `change:<seq>`

Studio populates the response on its next frame, so the initial call returns a request number; poll with `request` to read the page:

```json
{"subject": "asset://Materials/Paint"}
{"request": 3}
```

The returned payload contains `title`, `kind`, `detail`, property cards (`name`, `label`, `value`, `kind`, `readOnly`, `action`), primary actions, staleness state, and lineage (`madeFrom`, `usedBy`, `madeBy`). Omitting `subject` reads whatever the first Inspector currently displays.

`act` invokes Inspector actions and commits edits as single undo steps:
- `focus`: focuses a subject in the Inspector.
- `open`: opens the subject with its default opener.
- `set`: sets row `name` to `value`.
- `press`: triggers the button on row `name`.
- `action`: executes one of the page's actions by name.

Refused calls return an error reason matching blocked Studio commands; inspect command outcomes via `commands` with action `results`.

```json
{"subject": "instance:12", "verb": "set", "name": "Transparency", "value": 0.5}
{"subject": "task:7", "verb": "action", "name": "tasks.cancel"}
```

Agent edits appear in Studio's Activity bar. With **Settings → Agents → Follow agent edits** enabled, Studio focuses each change as it is applied.

## Scenes, instances, and files

Instance IDs are scoped to the currently loaded document. Re-inspect after reloading or switching scenes. Each scene maintains its own undo history and unsaved state; see [games and scenes](games-and-places.md) for project layout details.

- `insert_scene` places an instance of another scene into `World`. Edits made to the placed instance (its transform or descendants) are stored as overrides on save, while upstream edits to the source scene propagate automatically.
- `unlink` converts a scene instance into local content owned by the current scene.
- `make_scene` writes an instance and its subtree to a new scene file and replaces it in place with a scene instance.
- `scene_overrides` lists overridden properties on an instanced node (`get_instance` flags these with `"overridden": true`). Pass `action: "revert"` to restore a property to the source value (as an undo step) or `action: "apply"` to write the override back to the source scene file.
- `scene_dependencies` reports scene instantiation links and dependency cycles.

`make_scene`, `scene_overrides` with `action: "apply"`, and asset import tools write files to disk immediately and are not document undo steps. Keep projects in version control before large structural edits.

`save_project` writes only modified files and returns their paths in `written`. `list_scenes` lists all scenes in the project. `open_beside` loads an additional scene into `World` alongside the active scene (matching runtime `Scenes:Load`): edits save to that scene's files, playtests load it alongside the active scene, and `list_scenes` marks it with `beside` (and `dirty` if unsaved). `close_beside` unloads it. External file modifications are reloaded into the open scene as a single undo step; re-inspect after external changes.
