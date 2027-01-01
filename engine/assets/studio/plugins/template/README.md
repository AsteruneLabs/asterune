# {{NAME}}

A plugin for Asterune Studio (`{{ID}}`).

- `package.json`: the plugin's package (name `{{ID}}`, version, authors, and under `"editor"` its title, icon, entry module, and permissions). Studio prompts before running a plugin that requests permissions, and prompts again if it requests more.
- `editor/init.astra`: the entry module. It returns a function that Studio calls with your `plugin`; everything it registers is removed when the plugin unloads.
- `tests/`: plugin tests. `asterune-studio plugin test <this folder>` runs every `*.spec.astra` in headless Studio, and `asterune-studio plugin validate <this folder>` checks the plugin without running it.
- `.asterune/`: a copy of the plugin API types (`@asterune/studio-api`) for VS Code completion and type-checking of `require("@studio")`, `require("@studio/ui")`, and `@studio/test`. Studio's Settings › Plugins refreshes it (Update types), as does `asterune-studio plugin types <this folder>`. Git ignores it.

## Working on it

Studio watches this folder: save a file and the plugin reloads in place.
Errors land in Output under the plugin's name, with the file and line, and a
panel that fails shows the error where it would have drawn.

Modules next to `init.astra` are required with `@self`:
`require("@self/Widgets")` loads `editor/Widgets.astra`. Other modules use
paths relative to their own file: `require("./Util")`.

## What a plugin can add

| Call | What it adds |
| --- | --- |
| `plugin:command{…}` | A command in the command bar (Ctrl+K), with an optional shortcut |
| `plugin:ribbon{…}` | Buttons on the Plugins tab, another tab, or a tab of its own |
| `plugin:dock{…}` | A dock panel built with `@studio/ui` |
| `plugin:gizmo{…}` | Lines, boxes, labels and draggable handles in the viewport |
| `plugin:importer{…}` | A file type in Import |
| `plugin:propertyEditor{…}` | A custom editor for matching Properties rows |
| `plugin:tool{…}` | A viewport tool: pointer and keys, an overlay, an options card |
| `plugin:contextMenu{…}` | Items in the Explorer's and viewport's right-click menus |
| `plugin:exporter{…}` | A file type under Export |
| `plugin:job(…)` | Long work with progress and Cancel, keeping Studio responsive |
| `plugin.document` | Find instances with `document:find(path)` or `document:service("World")`. Change the place with `document:edit(label, fn)` or preview an edit with `document:begin(label)`. Read each Result before using its value. |
| `plugin.selection` | Read and set the selection; `changed` signal |
| `plugin.viewport` | Rays, the camera, snapping, the cursor |
| `plugin.settings` | Values kept between sessions; `plugin:settingsSchema` adds types, project scope, presets and a form |
| `plugin:notify(…)` | A notice in Studio's corner |

Panels built with `@studio/ui` work from the keyboard and with screen readers
as Studio's own do: F6 reaches the panel, Tab its controls. Give icon-only
buttons a `hint` (their spoken name), and use `Column { arrows = true }` for a
list the arrows move through.

## Sharing it

Push this folder to a Git repository. Anyone can install it from Studio's
Settings › Plugins (Install from Git) with the repository's address, or keep it in
a project's `packages/` (Packages › New package, with the editor role) so
everyone who opens the project gets it.
A project can pin it at an exact commit (Settings › Plugins → Pin to this project)
so every teammate runs the same version.
