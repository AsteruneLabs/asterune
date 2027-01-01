# Packages

A package groups versioned game content in a folder. It can contain scenes, Astra scripts (and an optional Rust crate), component definitions, input actions, UI, default settings, and features you can enable or disable. Built-in engine gameplay ships as packages (`@asterune/character`, `@asterune/chat`, `@asterune/hud`, `@asterune/vr`). Use the same layout for project libraries. Set the role to `editor` to create a [Studio plugin](#editor-packages-studio-plugins).

## Using a package

```sh
asterune package add @asterune/character      # built-in engine package at ^version
asterune package add @me/grapple --path ../grapple
asterune package add @me/kit --git https://example.com/kit.git --tag v1.2.0
asterune package list | outdated | update [name] | remove <name> | fetch
asterune package off @asterune/character/Client/CharacterSounds   # re-enable with `on`
asterune package feature @me/kit:hazards on [--scene main]        # or `off`
```

Agents have access to the same operations through Studio's MCP `packages` tool (`add` with `git` or `path`, `preview` an update without writing, `off`/`on`, `feature`, `make`, `eject`, `compare`), and `get_scene` reports the project's packages, features, and overrides.

Projects declare dependencies under `"packages"` in `asterune.json` as either a version range (for built-in engine packages) or a source object (`{ "path": … }`, `{ "git": …, "tag" | "rev" | "version": … }`). Dependency resolution follows Cargo's model: one version per package, unsatisfiable ranges fail with an error naming both dependents, and `asterune.lock` records exact versions, commits, and content hashes for all direct and transitive dependencies. Commit `asterune.lock` to version control. Fetched packages are cached by content hash under `$XDG_CACHE_HOME/asterune/packages`; opening, playtesting, and exporting a project with an up-to-date lockfile require no network access. Astra projects can only depend on packages that include Astra code.

### In Studio

The Explorer's **Packages** root (below the scene roots) lists direct project packages followed by transitive dependencies. Expanding a package shows its mounted contents: scenes, scripts under `Server`, `Client`, and `Shared`, features, and (for editor-role packages) its Studio plugin.

- Scripts executed natively by the engine until overridden are labeled *native*.
- Project-local script overrides appear inline as standard editable scripts marked with a dot; copies stored under `<Root>/Packages/@scope/name` appear under **Packages** to keep `Server`, `Client`, and `Shared` uncluttered.
- Disabled scripts appear dimmed.

Selecting a package shows its Inspector card: version, source, permissions, features, project overrides, and dependencies. The **Packages** root is populated from `asterune.lock`, never serialized into scene files; at runtime, packages mount under each root's `Packages/@scope/name`.

Double-clicking a package script opens it read-only in the script editor with a header banner naming the package and version:

- **Edit a copy** (on the banner or row context menu) copies the script and its children to `<Root>/Packages/@scope/name/…` as a single undoable edit. Saving writes the override to the same location as `asterune package eject`, and the copy runs in place of the package or native implementation.
- On an overridden script, **Compare** prints a diff against the original package script (including unsaved edits) in Output, and **Revert** removes the copy and its empty directories as one undoable edit.
- **Turn off** and **Turn on** (in the context menu or Inspector card) immediately update the package's `off` list in `asterune.json`.
- Path packages (`"path": …`) belong to the workspace: their scripts open directly for editing and save back to the package's source files.

Double-clicking a package scene (or clicking **Open**) opens it from the package folder. Engine and Git package scenes open read-only with a viewport banner offering **Make a project copy**, which copies the scene into `scenes/` (using the first available key, matching `asterune package eject`), updates all project instances to point at the copy, and opens it (the project must be saved first). Path package scenes open read-write and save directly to the package's `scenes/` directory. The **Insert** menu includes a **Scenes** section listing project scenes followed by package scenes; selecting or dragging one into the viewport or Explorer instantiates it. Package scene instances show a package glyph in the Explorer and identify their source package in the Inspector.

Each feature appears under its package with the slots it claims and its active state in the open scene. Inactive features appear dimmed with the reason in the Inspector (for example, *slot controls taken by @me/kit:spawn, from scene arena* or *Off for the project*). The feature card provides two toggles: **On for the project** (writes immediately to `asterune.json`'s `"features"`) and, when editing a project scene, **On in this scene** (updates the scene's `about.features`, persisted on Save).

Blocking package issues appear as a banner at the top of the **Packages** root with a one-click fix: an out-of-date lockfile (**Update the lock**), missing cached packages (**Fetch**), or a resolution error. Below the banner, Studio flags non-blocking diagnostics: slot conflicts in the open scene, unknown feature references, or overrides and disabled entries referencing removed paths. The **Problems** panel lists the same diagnostics along with slot conflicts across all scenes.

The **Packages window** (accessible from the Packages root menu, **Project** menu, command bar `"Packages"`, or **Plugins** tab) manages project packages and Studio plugins in two scopes:

- **Project scope**: Lists direct packages, transitive dependencies, and available engine packages not yet added, with search filtering. Each package page displays version and source (**Update**, **Remove**), plain-language permissions, roles and languages, feature toggles, scenes (**Open**), script counts and Studio plugin status, project overrides (**Compare**, **Revert**, **Turn on**), and dependencies. Unused engine packages show **Add...**.
  - **Update** previews changes before writing: version diffs, added or removed dependencies, `CHANGELOG` entries between versions, newly requested permissions, and invalidated overrides. Confirming **Update** writes that exact lockfile.
  - **Remove** lists every usage in the project (scene instances, `require` calls with file and line numbers, enabled features), remaining dependent packages, and local copies that will remain.
  - **Add package** opens a sheet with four tabs: **Engine**, **Git** (lists repository version tags via **Find versions**), **Folder**, and **New** (scaffolds `packages/<scope>/<name>` as a path package with `Shared/init.astra` for Astra runtime packages and an approved plugin scaffold for editor packages). Each tab inspects the package first and rejects incompatible packages.
  - **Check for updates** queries sources for newer versions as a background task, marks outdated rows with `↑`, labels the update action (using **Move to 2.0.0** when crossing the requested range in `asterune.json`), and caches results in `.asterune/package-updates.json` until the lock changes.
- **Studio scope**: Lists Studio-wide plugins (user plugins folder, linked folders, Git installs) alongside project plugins. Each plugin page provides enable, approve, update, rollback, settings, diagnostics, and validate controls, with top-level actions for **New plugin**, **Install from Git**, **Link a folder**, and **Reload all**.

New project templates (`asterune new --template` and Studio's New Project dialog) pre-configure their required packages: **Baseplate** and **First Person** include `@asterune/character`, **VR** also includes `@asterune/vr`, and **Empty** includes none.

## Package layout

```
@me/kit/
  package.json              name, version, dependencies, roles, languages, permissions, features
  scenes/                   package scenes (@me/kit:Pit)
  Server/ Client/ Shared/   scripts mounted under each root's Packages/@me/kit
  settings.json             default project settings
  input.json                input actions and contexts (@me/kit:Action)
  features/<name>/          content mounted while the feature is active
  rust/                     optional Rust crate for Rust games
  editor/                   Studio plugin (requires the editor role)
  tests/                    package tests (excluded from exports)
```

```json
{
  "name": "@me/kit",
  "version": "1.2.0",
  "description": "Pits and boulders.",
  "dependencies": { "@asterune/character": "^0.1" },
  "roles": ["runtime"],
  "languages": ["astra", "rust"],
  "permissions": ["network-remotes"],
  "features": { "hazards": { "description": "Rolling boulders", "ui": ["HazardHud"], "slots": [] } }
}
```

- **Namespacing**: Package scenes are addressed as `@scope/name:key` (for `Scenes:Instantiate("@me/kit:Pit")` and scene references), scripts as `require("@me/kit/Hook")` (`@me/kit` resolves its `init`), and input actions as `@me/kit:Action`. Package identifiers never collide with project-local names.
- **Mounted, not copied**: Runtime sessions mount each package under `Server/Packages/@me/kit` (and `Client`/`Shared`). Package files are never copied into project files or saved scenes.
- **Permissions**: Package scripts may use `Http`, `Storage`, or network remotes only if declared in `permissions` (`"http"`, `"storage"`, `"network-remotes"`). Unauthorized calls fail naming the package and missing permission. Project-owned code is unrestricted.
- **Rust support**: A package's `rust/` crate (`pub fn install(app)` with matching role features) is wired as a path dependency of the game's role roots and installed in dependency order before game code. Built-in engine packages ship both Astra scripts and native implementations (`"native"` in their manifest); the native version runs unless the project overrides the script.

## Features

A feature bundles optional functionality enabled per project or per scene: scripts and systems under `features/<name>/` (mounted at `<Root>/Features/@scope/name/<feature>`), `ui` scenes automatically added to every player's `UI` (including late joiners), and menu entries registered via `UI:AddMenuEntry`.

Default project features are listed under `"features"` in `asterune.json`. Individual scenes can declare features in `about.features` (e.g., `"features": ["@acme/quests:journal"]`): a main scene's list replaces the project defaults while loaded, and an additive scene appends to them. Disabling a feature removes its mounted content, UI, and menu entries. If two active features claim the same **slot**, the later entry wins (project or main scene first, then additive scenes in load order), the earlier feature is disabled, and the conflict is logged.

Built-in engine packages also run core scripts whenever the package is listed (`Settings.Packages`). Disable individual scripts via `"off": ["Client/CharacterSounds"]`, override them with a local copy, or in Rust games remove/override them by ID (`app.remove_core_script("character/CharacterSounds")`).

## Changing package content

Package content stays linked to its upstream version so updates continue to apply automatically:

- **Overrides**: Editing an instance of a package scene (modifying properties or adding/removing children) stores an override keyed by stable node ID and reapplies it on package updates. If a newer package version removes a targeted node, the orphaned override is preserved in the file and reported by `asterune package update` (and Studio Output) until resolved.
- **Eject**: `asterune package eject @me/kit:Pit [--as Pit]` copies a scene into `scenes/` and repoints project instances while keeping node IDs intact so overrides continue to apply. `asterune package eject @me/kit/Shared/Hook.astra` copies a script to its mounted override path so it replaces the package version.
- **Compare**: `asterune package compare <piece>` diffs a local script override against its upstream package file, or lists a scene's instances and active overrides.

## Creating and publishing a package

`asterune package make @me/kit --scene Pit --code Shared/Hook` (or the MCP `packages` tool `make` action) extracts scenes and scripts into `packages/me/kit/`, registers it as a path package, and repoints scene instances to `@me/kit:Pit`. It rewrites affected `require` paths automatically: project code importing moved scripts (`@shared/Hook` or `./Hook`) is updated to `@me/kit/Hook`, moved code importing project scripts via relative paths is updated to `@shared/Util`, and relative imports between moved files are preserved. Tree-based requires (`require(game.Shared.Hook)`) are listed for manual review.

In Studio, right-click scripts or folders under `Server`, `Client`, or `Shared`, or any non-startup scene, and choose **Move to package…**. This opens the Packages window's **New** tab pre-populated with the selection. **Preview move** shows all files to move, instances to repoint, automatic `require` rewrites, and manual items before modifying disk. Unsaved changes are saved before the move, and the scene reloads afterward.

`asterune package publish [<dir>]` validates the package (manifest, scripts, scenes, feature UI scenes), runs its Rust crate tests (skip with `--no-verify`), verifies a clean Git working tree, and creates the `v<version>` tag (you push the tag yourself). In Studio, a path package page provides **Publish…**, showing the tag name, pre-publish checks, or blockers (not a Git repo, uncommitted changes, existing tag). Package tests follow the standard project test layout.

## Editor packages: Studio plugins

A Studio plugin is a package with the `editor` role: a `package.json` containing an `"editor"` block and Astra modules under `editor/`. Plugins can register commands, ribbon buttons, dockable panels, viewport tools and gizmos, context menu items, file importers and exporters, and custom Inspector property editors using the same UI kit Studio itself uses. Plugins mutate scenes in undoable steps, observe changes, run cancelable background jobs, persist user and project settings, hot-reload on save, and run automated tests headlessly.

```
my-plugin/
  package.json              package metadata and "editor" configuration
  editor/init.astra         entry module
  editor/…                  additional modules
  tests/*.spec.astra        plugin tests (asterune-studio plugin test)
  .asterune/astra/packages/@asterune/studio-api/
                            generated API type definitions for IDE support (do not commit)
  .vscode/extensions.json   recommends the Astra VS Code extension
```

### Quick start

1. Open the **Plugins** tab, click **New plugin**, enter a name, and click **Create plugin**. Studio loads it immediately, opens its dock panel, adds a ribbon button on the **Plugins** tab, and offers to open its folder.
2. Open `editor/init.astra` in Studio's script editor or open the folder in VS Code with the Astra extension (or run `asterune-studio plugin validate <folder>`). Both `require("@studio")` and `require("@studio/ui")` provide autocomplete and type checking against `@asterune/studio-api`. Plugins are written in Astra ([`astra.md`](astra.md)); generic Luau tools such as `luau-lsp` do not parse Astra syntax (`|>`, `try`, `opaque type`).
3. Edit and save `editor/init.astra`. Studio hot-reloads the plugin while preserving its panel placement. Runtime errors log to Output under the plugin's name with clickable file and line links, and failing panels render their error inline. If a save fails to compile or errors on startup, the previous working version stays active.
4. Run `asterune-studio plugin test <folder>` to execute plugin tests (the scaffold includes an initial spec) and `asterune-studio plugin validate <folder>` to verify the plugin statically. See [Testing and validating](#testing-and-validating).

To scaffold from the CLI instead, run `asterune-studio plugin new <folder> "My Tools"`.

The entry module returns an initialization function invoked with the `plugin` handle:

```luau
--!strict
local Studio = require("@studio")
local UI = require("@studio/ui")

return function(plugin: Studio.Plugin)
	local raise = plugin:command({
		id = "raise",
		title = "Raise selection by 1 m",
		label = "Raise",
		icon = "arrow-move",
		shortcut = "Ctrl+Alt+R",
		when = "selection",
		run = function()
			plugin.document:edit("Raise selection", function(edit)
				for _, object in plugin.selection:get() do
					if object:IsA("Object") then
						edit:set(object, { Position = object.Position + Vector3.new(0, 1, 0) })
					end
				end
			end)
		end,
	})

	plugin:ribbon({ group = "My Tools", items = { raise } })

	plugin:dock({
		id = "main",
		title = "My Tools",
		open = true,
		render = function()
			local selection = UI.useSelection()
			return UI.Column({
				padding = 12,
				UI.Heading({ text = "Selection", detail = `{#selection} selected` }),
				UI.Button({ label = "Raise", kind = "primary", onClick = function() raise:run() end }),
			})
		end,
	})
end
```

All registrations are cleaned up automatically when the plugin unloads (disabled or reloaded). Register custom teardown with `plugin:onUnload(fn)` and preserve state across reloads with `plugin:onReload(fn)` ([Hot reload](#hot-reload)).

### package.json

```json
{
  "name": "@you/align-tools",
  "version": "1.0.0",
  "asterune": "^26.1",
  "description": "Line objects up and space them out.",
  "authors": ["You"],
  "roles": ["editor"],
  "editor": {
    "name": "Align Tools",
    "icon": "class/arrows-in-line-vertical",
    "main": "editor/init.astra",
    "api": 2,
    "permissions": { "document": "write", "scripts": false, "files": false, "assets": "none" }
  }
}
```

The package `name` is the plugin's unique ID. Inside `"editor"`:

- `name`: Display name shown in Studio (defaults to the unscoped package name).
- `icon`: Studio icon identifier.
- `main`: Entry script path (defaults to `editor/init.astra`).
- `api`: Target Studio plugin API version.
- `permissions`:
  - `document`: `"none"` (default), `"read"`, or `"write"`.
  - `scripts`: Allows reading/writing script `Source` and executing Astra in the scene.
  - `files`: Allows prompting the user with open/save file pickers.
  - `assets`: `"none"`, `"read"` (list and read project assets), or `"write"` (import/add project assets).

Extension points register dynamically in typed Astra code, and Studio rejects unrecognized manifest fields or unknown permissions with an explicit error. Plugins requiring a newer `api` version than the installed Studio are refused with an update message; plugins targeting older API versions remain compatible.

### Plugin sources

| Source | Location | Approval |
| --- | --- | --- |
| Project | An editor-role package listed by the project (`packages/<scope>/<name>/editor/` or any source locked in `asterune.lock`), shared by everyone opening the project | Prompted per project |
| User | The `plugins` folder beside Studio's settings (shown in Packages window → **Studio**), active across all projects | Prompted once |
| Git | **Packages window → Studio → Install from Git** with any cloneable Git URL and optional branch/tag, pinned to its commit and updated via **Update** | Prompted once |
| Linked | **Packages window → Studio → Link a folder** pointing at a local repository, running in place with hot reload | Prompted once |

User, Git, and linked plugins are Studio-wide. If multiple copies share the same plugin ID, precedence is: linked folder > project package > user folder > Git install. The **Packages window → Studio** scope indicates which copy is active.

#### Updates and rollback

- **Check for update** fetches the latest commit and previews version changes, commit details, and any newly requested permissions before applying. Click **Update** to apply or **Not now** to discard.
- Project plugins update like standard packages (`asterune package update` or the Packages window) and lock via `asterune.lock`.
- **Back to …** reverts a plugin to the version replaced by the last update. If an updated plugin fails to start, its error notice offers this rollback action directly.

### Permissions and approval

Plugins declaring no permissions (UI panels, buttons, and commands only) load automatically. Plugins requesting permissions display a notice (**Review** opens **Packages window → Studio**) listing the requested permissions in plain language and remain inactive until approved. Adding new permissions in an update triggers re-approval. Cloning a repository never executes its plugins automatically.

| Permission | Access granted |
| --- | --- |
| `"document": "read"` | Read instances, properties, attributes, and selection; modify selection |
| `"document": "write"` | Mutate the scene; each `edit` creates one undo step labeled with the plugin |
| `"scripts": true` | Read and write `Source` and execute Astra against the scene (`document:execute`) |
| `"files": true` | Open file pickers to read user-chosen files or prompt where to save files |
| `"assets": "read"` | List and read project images, audio, and materials |
| `"assets": "write"` | Import and add files to project assets |

Calling an API without the required permission raises an error naming the exact `editor.permissions` field needed in `package.json`.

### Document and selection API

Instances are exposed to plugins as read-only references that behave like standard instances:

```luau
local gate = plugin.document:find("World.Castle.Gate")
print(gate.Name, gate.ClassName, gate.Position)
-- Components read as tables of their fields, or nil if absent on the Object.
print(gate.Geometry.Size, gate.Renderable and gate.Renderable.Color)
for _, child in gate:GetChildren() do … end
gate:IsA("Object"); gate:GetAttribute("Health"); gate:GetFullName()
plugin.document:query({ class = "Object", tag = "Door", under = plugin.document.world })
```

Modify component fields inside an edit by component name: `edit:set(gate, { Renderable = { Color = Color.new(1, 0, 0) } })`.

Direct property assignment on references is forbidden. All mutations go through `plugin.document:edit`, which applies changes atomically as a single undo step (or rolls back if any operation fails):

```luau
local wall = plugin.document:edit("Build wall", function(edit)
	local wall = edit:create("Object", { Recipe = "Block", Name = "Wall", Physics = "Static", Geometry = { Size = Vector3.new(12, 8, 1) } })
	edit:set(wall, { Transform = Transform.new(0, 4, 0) * Transform.Angles(0, math.rad(45), 0) })
	edit:setAttribute(wall, "Health", 100)
	edit:select({ wall })
	return wall
end)
print(wall.Position) -- reflects the committed edit after edit() returns
```

Pass `{ merge = true }` to `document:edit(label, fn, { merge = true })` to coalesce consecutive edits with the same label (for example, per-frame handle drags) into one undo step.

An instance reference remains valid for the lifetime of the open scene, tracking renames, reparenting, reordering, external Studio edits, undo, and redo. Two references to the same instance are identical table references and can be used as table keys. Undoing a deletion restores the instance for existing references. Call `instance:IsCurrent()` to check whether the instance is currently in the scene; removed references still expose `Name` and `ClassName`.

#### Observing changes

`plugin.document.changed` fires after every scene mutation (plugin edits, Studio actions, undo/redo, and remote Collaborate edits with `kind = "remote"`):

```luau
plugin.document.changed:Connect(function(change)
	-- change.kind: "edit" | "undo" | "redo" | "remote" | "reset"; change.label: undo step label
	for _, made in change.added do … end
	for _, gone in change.removed do … end          -- Name and ClassName remain readable
	for _, entry in change.changed do
		print(entry.instance.Name, table.concat(entry.properties, ", "))  -- "Size", "Parent", …
	end
end)

-- Subscribe to specific changes: Objects under map whose Geometry.Size or Renderable.Color changed.
plugin.document:observe({ class = "Object", under = map, properties = { "Geometry.Size", "Renderable.Color" } }, function(change)
	…
end)
```

`observe` filters by `class`, `under`, `properties`, `attributes`, `tags`, and `kinds` (`"added"`, `"removed"`, `"changed"`). When `change.everything` is `true` (for example, after a scene reload), re-read any cached state.

#### Edit sessions: previews and drags

Edit sessions preview interactive mutations live in the scene without pushing entries to undo history until committed:

```luau
local session = plugin.document:begin("Scatter rocks")
session:preview(function(edit) … end)  -- replaces the entire preview (procedural generators)
session:apply(function(edit) … end)    -- appends incrementally (drags, brush strokes)
session:commit()                        -- commits as one undo step from session start
-- or session:cancel()                  -- reverts to pre-session state
session.ended:Connect(function(reason) … end)
```

Pressing **Escape**, invoking undo, or unloading the plugin cancels an active session (and cancels an active viewport tool press). Starting another edit or saving the scene commits the active session first.

Use `plugin.selection:get()`, `plugin.selection:set(list)`, and `plugin.selection.changed` to read, update, and observe selection.

### Interface: `@studio/ui`

`@studio/ui` provides auto-layout containers and Studio-themed controls that adapt automatically to light and dark themes.

| Category | Components / APIs |
| --- | --- |
| Layout | `Column`, `Row`, `Scroll`, `Section` (collapsible), `Card`, `Spacer`, `Divider` |
| Text | `Heading`, `Text` (wrapping, tones, sizes, mono, rich text), `Badge`, `Icon` |
| Controls | `Button`, `IconButton` (with tooltips), `Toggle`, `Checkbox`, `TextField`, `NumberField`, `Slider`, `Select`, `Segmented`, `Vector3Field`, `SearchField` |
| Lists | `ListItem`, `InstanceItem` (Explorer-style class icon and color), `PropertyRow` |
| Feedback | `EmptyState`, `Callout`, `Progress` |
| Hooks | `useState`, `useEffect`, `useMemo`, `useRef`, `useSelection`, `useDocument`, `useSetting` (persisted state subscribed to changes) |
| Settings | `SettingsForm { keys?, presets? }` (renders the plugin's settings schema) |
| Low-level | `UI.e(className or component, props, children)`, `UI.tokens`, `UI.Event`, `UI.Change`, `UI.Ref` |

Every component accepts a single table with named options and array-part children; `false` and `nil` children are skipped (`cond and UI.Text { … }`). Each dock panel is an isolated UI root: state updates re-render only that panel, and component errors render inline without affecting other panels. Custom components inherit layout ordering automatically without forwarding `LayoutOrder`.

`UI.e("Frame", props)` creates raw UI instances when needed: `Frame`, `TextLabel`, `TextButton`, `TextBox`, `ImageLabel`, `ImageButton`, `ScrollingFrame`, `CanvasGroup`, and `UI…` layout modifiers. `[UI.Ref]`, `[UI.Event.X]`, and `[UI.Change.X]` expose a restricted view of the element (properties, `IsA`, `GetAttribute`/`SetAttribute`, focus methods; `Parent` and children are hidden). `UI.tokens` provides read-only theme tokens.

#### Keyboard and screen readers

Panels built with `@studio/ui` support keyboard navigation by default: dock panels participate in **F6** region cycling, **Tab** traverses controls in reading order, **Enter** and **Space** activate focused buttons, arrow keys adjust `Slider` values and navigate `Select` lists, and Studio's themed focus ring tracks focus. Clicking a button does not move keyboard focus to it; clicking a text field does.

- `Column { arrows = true }` and `Row { arrows = true }` create a single Tab stop navigated internally with `↑`/`↓` or `←`/`→` (all four arrows when wrapping), suited for `ListItem` lists and `IconButton` toolbars.
- `ListItem { onContext = … }` and `InstanceItem { onContext = … }` trigger on right-click, the **Menu** key, or **Shift+F10**.
- Always provide `hint` on `IconButton`; it serves as both the tooltip and the screen-reader label.
- Raw `UI.e` elements support standard engine focus APIs (`Focusable`, `FocusOrder`, `FocusScope` (`Group`, `Trap`, `Region`), `ArrowKeys`, `[UI.Event.KeyDown]` returning `true` to consume a key, `[UI.Event.ContextRequested]`, and `game:GetService("UI"):Announce(text)`). See [Accessibility](accessibility.md).

### Extension points

- Commands: `plugin:command { id, title, label?, icon?, shortcut?, when?, run }`. Appears in the command bar (**Ctrl+K**) and binds to `shortcut`. Studio shortcuts take precedence on conflicts; overridden plugin shortcuts are reported in **Packages window → Studio**. `run(context)` receives `{ source, instances, hit?, mode }`.
- Availability (`when`): Commands, menu items, and exporters accept `when`: a preset (`"always"`, `"selection"`, `"single"`, `"none"`, `"edit"`, `"play"`), a table predicate (`{ selection = "multiple", class = "Object", attribute = "Health", tag = "Door", mode = "edit" }`), or a function returning `false, "Select a spline first"`. Unavailable items appear grayed out with the reason shown.
- Context menus: `plugin:contextMenu { id, targets = { "explorer", "viewport" }?, label?, icon?, items }`. Adds commands, `{ label, icon?, when?, run }` entries, and `"separator"` dividers to Explorer and viewport right-click menus (grouped in a submenu when `label` is set).
- Ribbon: `plugin:ribbon { tab?, group, items }`. Adds commands or buttons (`{ label, icon, size = "small"?, run, active?, disabled? }`) to the **Plugins** tab, another Studio tab, or a custom tab.
- Dock panels: `plugin:dock { id, title, icon?, side?, open?, render }`. Dockable and floatable panels listed in **View** and the command bar, with layout preserved across reloads and restarts. Exposes `dock:open()`, `:close()`, `:toggle()`, and `:isOpen()`.
- Gizmos: `plugin:gizmo { id, visible?, draw }`. Draws world-space lines, polylines, arrows, boxes, circles, points, labels, and interactive **handles** (constrained to an `axis`, a `plane`, or screen space, with `onPress`, `onDrag`, and `onRelease` callbacks).
- Importers: `plugin:importer { id, label, extensions, import }`. Registers file types under **Import**; `import(file, context)` receives file contents and placement context.
- Exporters: `plugin:exporter { id, label, extensions, name?, when?, export }`. Registers under **Export** (context menus, **Plugins** tab, command bar); `export(context)` returns text or bytes and an optional default filename, then Studio prompts where to save.
- Property editors: `plugin:propertyEditor { id, match, height?, render }`. Customizes matching Inspector and Attributes rows; `props.set(value)` applies changes as one undo step. `match` is `{ className?, property?, kind?, attribute? }` or a predicate function. Supported `kind` values: `text`, `number`, `bool`, `select`, `vector2`, `vector3`, `color`, `udim2`, `ref` (`props.value` is the instance name; pass `""` to clear), and `content` (asset or built-in content ID).
- Notices: `plugin:notify(text, { tone?, action? })`.
- Files: `plugin.files:pick { extensions, multiple? }` and `plugin.files:save { name, contents, extensions }` (requires `files = true`).
- Assets: `plugin.assets:list { kind?, folder? }`, `:read(asset)` (requires `assets = "read"`), and `:import { name, contents, folder?, replace? }` (requires `assets = "write"`).

#### Viewport tools

`plugin:tool { … }` registers an exclusive viewport tool matching Studio's built-in tools: it captures viewport pointer and keyboard input while active, draws overlays, and displays an options card in the viewport. Selecting another Studio tool, activating terrain tools, or pressing **Escape** deactivates it.

```luau
local brush = plugin:tool({
	id = "brush",
	title = "Scatter brush",
	icon = "class/sparkles",
	shortcut = "Ctrl+Alt+B",
	cursor = "crosshair",
	onPress = function(event) … end,     -- event: x, y, ray, hit?, position, shift/ctrl/alt
	onDrag = function(event) … end,      -- includes start and delta
	onRelease = function(event) … end,
	onHover = function(event) … end,
	onKey = function(key) return key.key == "BracketRight" end,  -- return true to consume
	onCancel = function() … end,         -- Escape during an active press
	draw = function(draw) draw:circle(position, Vector3.new(0, 1, 0), radius) end,
	options = function() return UI.SettingsForm({ keys = { "radius" } }) end,
})
brush:activate()   -- also :deactivate(), :toggle(), :isActive()
```

`plugin.viewport` provides tool helpers: `raycast(origin, direction, { ignore? })` returning `{ position, normal, distance, instance?, terrain }`, `screenToRay(x, y)`, `worldToScreen(points)`, `camera()` (`Transform`, `Focus`, `FieldOfView`, `ViewportSize`, etc.), `lookAt(eye, focus)`, `focus(partOrPoint)`, `snap(position)`, `snapStep()` (Studio's move grid), and `setCursor(name)`. `hit.instance` is populated only when the plugin has `"document": "read"` or `"write"`.

Wrap interactive strokes in an [edit session](#edit-sessions-previews-and-drags): call `begin` in `onPress`, `apply` in `onDrag`, and `commit` in `onRelease` so the entire stroke becomes a single undo step and **Escape** cancels it.

#### Background jobs

```luau
local handle = plugin:job({ title = "Importing", cancellable = true }, function(job)
	for index, row in rows do
		… -- work
		job:progress(index / #rows, `{index} of {#rows}`)
		job:yield()   -- yields back to the frame loop; stops here if canceled
	end
	return #rows
end)
handle.done:Connect(function(status, count) … end)   -- "done" | "failed" | "cancelled"
```

Jobs integrate into Studio's background task system: they appear in the title bar's **Tasks** chip and flyout (with plugin name, progress, and **Cancel** button), report progress on the OS taskbar, and raise a toast on failure. Calling `job:yield()` keeps Studio responsive by yielding once the job uses its per-frame slice. Pair a job with an edit session so the entire operation commits as one undo step and rolls back if canceled.

#### Settings

`plugin.settings:get(key, default)` and `:set(key, value)` store per-user settings; `plugin.projectSettings` stores shared project settings under `plugins/settings/<id>.json`. Declare a schema to add typing, defaults, scopes, version migrations, and an automatic form:

```luau
plugin:settingsSchema({
	version = 2,
	migrate = function(data, fromVersion, scope)
		data.radius = data.size; data.size = nil
		return data
	end,
	fields = {
		{ key = "radius", label = "Radius", type = "number", default = 6, min = 1, max = 40 },
		{ key = "color", type = "color", default = Color.new(0.5, 0.5, 0.5) },
		{ key = "folder", type = "string", default = "Scatter", scope = "project" },
		{ key = "mode", type = "choice", options = { "Paint", "Erase" }, default = "Paint" },
	},
})
```

Supported field types are `boolean`, `number`, `string`, `choice`, `color`, `vector3`, and `vector2` (inferred from `default` if omitted). The form renders automatically under the plugin's details in **Packages window → Studio**, and anywhere in your panels via `UI.SettingsForm`. Schema settings also support `settings:savePreset(name, { scope = "project" })`, `:applyPreset(name)`, `:presets()`, `:reset(key?)`, and `settings.changed` (consumed automatically by `UI.useSetting`).

#### Hot reload

Saving any plugin file triggers a reload. Studio compiles all modules first: if compilation fails, the running version stays active and the error (with file and line) appears in **Packages window → Studio**. If the new build errors during initialization, Studio restarts the last working version. Transfer state across reloads with `onReload` and `reloaded`:

```luau
plugin:onReload(function()
	return { strokes = strokes, picked = pickedPart }   -- plain data, value types, instance references
end)
local kept = plugin:reloaded()   -- state returned by the previous run, or nil
```

Full API type definitions live in `@asterune/studio-api`, which **New plugin** copies into `.asterune/astra/packages/` for autocomplete and type checking.

### Testing and validating

```sh
asterune-studio plugin test <folder> [--filter <text>] [--timeout <s>] [--keep] [--json]
asterune-studio plugin validate <folder> [--strict] [--json]
asterune-studio plugin types <folder>
```

`plugin test` launches headless Studio against a temporary project and settings directory, loads the plugin with its declared permissions, and runs all `tests/**/*.spec.astra` files. Specs run in the plugin's context, can `require` plugin modules (`require("../editor/Util")`), access the active plugin handle via `T.plugin`, and drive Studio synchronously:

```luau
local T = require("@studio/test")
local Util = require("../editor/Util")

T.describe("Align", function()
	T.it("lines objects up on X", function()
		local a, b = T.fixture(function(edit)
			return edit:create("Object", { Recipe = "Block", Position = Vector3.new(0, 0, 0) }),
				edit:create("Object", { Recipe = "Block", Position = Vector3.new(5, 3, 0) })
		end)
		T.select({ a, b })
		T.run("align-x")
		T.expect(b.Position).toBeNear(Vector3.new(0, 3, 0))
		T.undo()
		T.expect(b.Position).toBeNear(Vector3.new(5, 3, 0))
	end)

	T.it("brush_tool_paints_along_drag_stroke", function()
		T.plugin.viewport:lookAt(Vector3.new(0, 40, 40), Vector3.zero, { instant = true })
		T.tool("brush")
		T.drag(Vector3.new(-10, 0.5, 0), Vector3.new(10, 0.5, 0))
		T.key("Escape")
	end)
end)
```

| Category | APIs |
| --- | --- |
| Structure | `describe`, `it`/`test`, `skip`, `only`, `beforeEach`, `afterEach`, `timeout(seconds)` |
| Assertions | `expect(v)` with `.toBe`, `.toEqual` (deep), `.toBeNear(v, tolerance?)` (numbers, vectors, colors, `Transform`s), `.toBeTruthy`, `.toBeFalsy`, `.toBeNil`, `.toBeA(type or class)`, `.toContain`, `.toHaveLength`, `.toMatch`, `.toThrow(text?)`, `.toBeGreaterThan`, `.toBeLessThan`; negate any matcher with `.never` |
| Scene | `fixture(build)` (executes as Studio in one undo step regardless of plugin permissions), `reset()`, `select(list)`, `undo()`, `redo()` |
| Commands | `run(id)` (raises if unavailable or on error), `available(id)` → `ok, reason`, `menu("explorer" \| "viewport")`, `export(id)` → `contents, name`, `import(id, { name, contents })` |
| Input | `key("Ctrl+Alt+H")`, `typeText(text)`, `tool(id)`, `putDown()`, `click(at)`, `drag(from, to)`, `pointerDown`/`Move`/`Up` (accepts world `Vector3` or viewport pixel `Vector2`) |
| UI | `panel(id)` → rendered text in panel; `button(name, panel?)` clicks an element by `name` |
| Timing | `step(frames?)`, `waitFor(check, frames?)` |
| Diagnostics | `errors()` (drains recorded errors so they do not fail the test), `output()` |

Each test begins from a clean scene with previous edits undone, empty selection, and no active tool. Unhandled plugin errors fail the test with the plugin file and line; failed assertions report their spec location (`tests/align.spec.astra:12: expected 3 to be 4`). Exit codes are non-zero on failure for CI integration, and `--json` emits a machine-readable report.

`plugin validate` checks the manifest, compiles every module with Studio's compiler, verifies all `require` targets (and checks that `@studio/test` is imported only in tests), type-checks against Studio's API (reported as warnings), and checks whether `.asterune/astra/packages/@asterune/studio-api` matches the current Studio build (`plugin types` refreshes it; plugins inside an engine checkout use the checkout copy). The **Validate** button in **Packages window → Studio** runs the same checks.

### Diagnostics

Each plugin's page in **Packages window → Studio** reports average and peak per-frame execution time, the busiest callback, and deduplicated runtime errors with occurrence counts. Any single callback exceeding 100 ms logs a warning in Output recommending `plugin:job`.

### Examples

Five reference plugins ship with Asterune's examples:

- `align-tools`: Commands, ribbon buttons, dock panel, interactive gizmo handle spacing selection live in one undo step, and saved settings.
- `csv-level`: Importer constructing a level from a CSV spreadsheet.
- `palette`: Inspector property editor adding color swatches next to color rows.
- `scatter-brush`: Viewport tool painting objects onto surfaces (one undo step per stroke, Escape cancels), settings schema options card, viewport context menu item (`"Scatter here"`), background job, layout exporter, reload state preservation, and tests.
- `path-builder`: Spline editor with click-to-place tool, gizmo handles backed by edit sessions, generated rail along the curve, `document:observe` staleness tracking, and tests.

Link any example folder via **Packages window → Studio → Link a folder** to try it.

### Security model

Plugins execute inside Studio's Astra runtime so their UI renders natively, running under an isolated identity without Studio's privileges:

- **Restricted globals**: Plugins receive read-only Astra standard libraries, value types, `task`, and a scoped `print` routed to Output under the plugin's name. Studio's `game`, internal host bridge, `getfenv`, `loadstring`, and `debug` library are removed; accessing them returns guidance on the supported API.
- **Identity tagging**: Every plugin callback runs on a thread tagged with the plugin's identity (inherited by spawned threads and connections). Studio's internal host bridge rejects plugin-tagged callers.
- **Scoped bridge**: Each plugin receives a dedicated bridge object bound in the host to its plugin ID, enforcing declared permissions on every call.
- **Defensive boundaries**: Data passed into Studio is copied without invoking plugin metatables. UI elements are exposed as sealed handles, and Studio renders only elements it created.
- **Module isolation**: `require` resolves only files inside the plugin (`./x`, `../x`, `@self/x`) and the Studio plugin API; Studio compiles all modules before execution.
- **Viewport and test isolation**: Viewport queries route through the bridge and disclose `hit.instance` only with document read permission. `@studio/test` is available only during `plugin test` runs.
- **Fault isolation**: Infinite loops are halted by an instruction budget, and runtime errors are isolated to the plugin so Studio continues running.
