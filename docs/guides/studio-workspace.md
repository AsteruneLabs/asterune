# Studio workspace

Asterune Studio organizes projects, panels, search, references, settings, and background work in one desktop or browser window.

## Home window and projects

Launching `asterune-studio` without a project path opens the **Home** window. The left rail contains **New Project**, **Open**, **Projects**, **Learn**, and your pinned projects.

The **Projects** page filters by **All**, **Pinned**, **Samples**, and **Missing**, searches with `Ctrl+F`, sorts by last opened, name, or location, and displays the selected project's folder, `README`, last saved time, saved versions, scenes, Git branch, and disk size.

- **New Project** (`Ctrl+Shift+N`): Choose a template (Empty, Baseplate, First Person, VR, or a sample), name, folder, and language (Astra or Rust).
- **Open** (`Ctrl+O`): Open an existing project folder or scan a directory for Asterune projects.
- **Learn**: Browse built-in sample projects, documentation links, and community channels. Opening a sample copies it into your `Samples/` folder on first launch.
- **Project menu**: Inside an open project, click the project name in the title bar to return to **Home**, create or open another project, pick from recent projects, or reveal the project folder.

Studio captures a 16:9 viewport thumbnail into `.asterune/thumbnail.jpg` after saves when a scene is loaded and nothing is selected. Duplicating a project from Home copies its files into a sibling folder with a fresh project ID and strips save history and Collaborate comments.

## Docking and layouts

Every tool panel docks independently around the central document area. Panels can be split left, right, top, or bottom, stacked into tabs, or floated into separate windows.

Built-in panels include **Explorer**, **Inspector** (and a second **Inspector**), **Assets**, **Tools**, **Terrain**, **Rig**, **Animation**, **Output**, **Problems**, **Find**, **Debugger**, **Profiler**, **Network**, **Devices**, **2D View**, **Texture Graph**, **Bakes**, and **Tests** (shown in Rust projects), along with panels added by plugins or Collaborate.

The central document area holds the **World** tab alongside open script and shader tabs, and supports side-by-side or stacked document splits. Scripts can also float into separate document windows; the World tab stays inside the main window.

- **Focus Mode** (`Ctrl+Shift+F`): Hides docked panels to give the viewport or active script full space.
- **Collapse Ribbon** (`Ctrl+F1`): Toggles the ribbon bar.
- **Fullscreen** (`F11`): Toggles fullscreen window mode.
- **Layout presets**: Switch between **Default**, **Wide**, **Scripting**, **Animation**, and **Profiling** under **View → Layouts**, or save and delete custom named layouts. **Reset Layout** restores the default arrangement.

Window arrangements, floating windows, and locked Inspectors persist automatically across restarts.

## Command palette and search

Press `Ctrl+K` anywhere in Studio (including inside text fields) to open the **Command Bar**. Prefix your query to narrow the scope, or jump straight to a scope with a shortcut:

| Prefix | Scope | Shortcut | Matches |
| --- | --- | --- | --- |
| `>` | Commands | `Ctrl+Shift+P` | Ribbon buttons, menu items, panel toggles, layouts, and plugin commands |
| `@` | Objects | `Ctrl+T` | Instances in the open scene by name, class, tag, or component |
| `#` | Text in scripts | `Ctrl+F` | Literal or regex text across every script in the scene |
| `/` | Assets | — | Project assets in the library |
| `+` | Insert | `Ctrl+Shift+I` | Built-in classes, components, and recipes |
| `:` | Line | `Ctrl+G` | Line number in the active script |
| `~` | Symbol | `Ctrl+Shift+O` | Functions, types, and declarations in the active script |

Unprefixed queries search across all scopes, including scenes, scripts, and Studio settings (boolean settings can be toggled directly from the palette). Press `Ctrl+P` to switch scenes.

Search boxes across Studio (the Command Bar, **Explorer**, **Assets**, and pickers) share one query parser:

- Space-separated words must all match (fuzzy matching on names).
- `"quoted phrases"` match exact substrings.
- `-term` excludes matching results.
- `key:value` filters by field. In **Explorer** and `@` searches, supported keys are `class:`, `tag:`, `has:` (component name), `is:` (`script`, `part`, `model`, `folder`, `light`, `gui`, `audio`, `service`, `shared`, `tagged`), `in:`, and `name:`.

## References and broken links

Properties that point to another instance (such as `Attachment0` or a component `Ref` field), a project asset (`Texture`, `Sound.Asset`, `IesProfile`, `LookupTable`), or a shader (`SurfaceShader`, `ParticleOperator`) share the same reference picker:

- **Search and filter**: Clicking a reference field lists compatible instances (nearest first), project assets, and built-in engine assets. Incompatible types are excluded.
- **Create in place**: Choose **New...** in the picker to create a compatible instance in its standard location (for example, a `SurfaceShader` under `Materials/Shaders`, a `SoundGroup` under `Audio`, or a `Camera` for a `SceneFrame`) and bind it in one undo step.
- **Pick in viewport**: Click the crosshair button on an instance reference field to pick a target directly in the viewport or **Explorer**. Press `Esc` to cancel.
- **Drag and drop**: Drag rows from **Explorer** or tiles from **Assets** directly onto compatible reference fields.
- **Used by**: The Inspector header displays a **Used by N** control whenever other instances reference the selected item. Clicking it lists every referrer; deleting a referenced instance logs a warning in **Output**.
- **Broken references**: Studio checks references whenever the scene changes and reports issues in **Problems** (`missing-target`, `server-only-target`, `missing-asset`, `wrong-asset-kind`, and `local-file`). Export preflight reports the same broken-reference count.

## Settings and shortcuts

Press **Settings** in the title bar (or use the Command Bar) to open settings. A top switch moves between **Studio Settings** (preferences for this machine) and **Project Settings** (settings saved with the open project):

- **Studio Settings**: **General** (language, startup behavior, autosave, save history, notifications), **Appearance** (theme including Match System, accent, interface scale, density, panel and toolbar style), **Accessibility** (reduce motion, color filters, high contrast), **Shortcuts**, **Plugins**, **Viewport**, **Camera**, **Script Editor**, **Output**, **Graphics**, **Playtesting**, **Devices**, **Agents**, **Collaborate**, **Privacy**, **Updates**, **Advanced**, and **About**.
- **Project Settings**: **App** (name, version, icon, console access), **Players**, **Capabilities**, **VR**, **Physics**, **Audio**, **Network**, **Multiplayer**, **Packages**, **Runtime**, and **Rendering**.

Changed settings display an indicator dot and a **Reset** button; each page also provides **Reset Page**. Settings under **Shortcuts** allow rebinding both Studio commands and Script Editor actions, with conflict detection and undo. Navigation keys (`Esc`, `Tab`/`Shift+Tab`, and `F6`/`Shift+F6`) remain reserved so keyboard accessibility works consistently.

### Common viewport shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+1` / `2` / `3` / `4` | Select, Move, Rotate, Scale |
| `Ctrl+L` | Toggle Local / World gizmo axes |
| `Alt+G` | Cycle transform snap step |
| `Alt+S` / `Alt+C` / `Alt+M` | Drag onto surfaces / Stop at contact / Select whole groups |
| `Ctrl+Down` | Drop selection to floor |
| `Ctrl+G` / `Ctrl+Shift+G` | Group / Ungroup |
| `Ctrl+D` / `F2` | Duplicate / Rename |
| `F` / `Shift+F` | Frame selection / Frame all |
| `1` / `2` / `3` / `4` / `5` | Front-Back / Right-Left / Top-Bottom / Ground Grid / Ortho-Perspective |
| `M` | Toggle minimap |
| `Alt+Left` / `Alt+Right` | Inspector focus Back / Forward |
| `Ctrl+W` / `Ctrl+Shift+T` | Close tab / Reopen closed tab |

## Saving, recovery, and version history

Studio writes scene files atomically and protects unsaved work across crashes and external edits:

- **Unsaved work**: Switching scenes parks the current scene's unsaved changes and open script buffers in memory so **Save** (`Ctrl+S`), close prompts, and recovery snapshots cover all modified scenes.
- **Autosave and crash recovery**: Configure **Settings → General → Autosave** to write periodic recovery copies outside the project folder. Studio also writes a recovery snapshot if the process terminates unexpectedly or loses the graphics device. Reopening a project with an uncleaned recovery copy offers **Restore** or **Discard Copy**.
- **Version history**: Each save archives the previous copy under `<project>/.asterune/history/` (ignored by Git), retaining the configured number of manual saves and command edits (such as model imports). Open **Version History** from the Home menu or Command Bar to restore an older snapshot; restoring archives the current state first.
- **External file changes**: Studio monitors scene and script files on disk and prompts **Reload** or **Keep Studio's Version** when external tools (such as Git) modify them.
- **Single-writer lock**: Opening a project takes an OS lock so two Studio instances do not overwrite each other. A second Studio instance requests a handover; the first prompts to save and close or lets you refuse the takeover.

## Background tasks and inbox

Long-running work (saving, terrain generation, model imports, CSG booleans, bakes, lightmaps, exports, profiler saves, and plugin jobs) runs on a background worker pool so the interface stays responsive. Operations claiming the same resource (`terrain`, `save`, `assets`, `geometry`) queue automatically while independent tasks run in parallel.

The title bar bell opens the **Inbox**, which groups running tasks under **Now** and finished notices under **Earlier**:

- While tasks run, the bell chip expands to display a progress ring, task label, and percentage; your OS taskbar or dock mirrors the same progress.
- Hover any row to **Cancel**, **Retry**, or **Show** output files, or expand a row to read full errors and log tails.
- Filter by **All**, **Tasks**, or **Notifications**, or toggle **Do Not Disturb** to silence pop-up toasts while keeping entries in the Inbox.
- Closing Studio while tasks are active prompts **Finish, Then Quit**, **Quit Now**, or **Cancel**.

## Languages

Change Studio's interface language under **Settings → General → Language** (or set `ASTERUNE_STUDIO_LANGUAGE` for a single launch). Switching languages updates all panels live without losing focus, scroll positions, or open tabs. Search continues matching both localized terms and English keywords.
