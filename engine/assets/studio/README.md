# Studio shell (Astra)

Studio runs its Astra interface in the engine shell. `build.rs` lists the Studio files for `asterune-studio` to bundle. The plugin SDK, template, and samples are separate programs. Studio installs the modules under `EngineUI.CoreScripts.Studio`, preserving the directory structure.

Use `require("./Sibling")` for an adjacent module and `require("@studio-internal/features/tasks/Tasks")` for an absolute import. The installer, runtime, and checker resolve these paths identically. `crates/studio/src/astra_gate.rs` links the modules and checks them in strict mode. See [Astra](../../../docs/guides/astra.md) for `|>`, `try`, and `opaque type`, and the [Studio style guide](../../../docs/technical/studio-astra-style.md) for conventions.

| Folder      | Owns |
| ----------- | ---- |
| `features/` | One folder per feature: its layer (the entry module), slice, commands, notices, views, props and dialog flows. |
| `shell/`    | Where features meet: `StudioRoot`, the wiring (`RootPorts`, `Services`), the command registry, `Invalidate`, the frame loop, host events, startup, the shell's own state and view, and the typed faces of the shared host domains (`Document`, `Project`, `CodeFiles`, `AssetLibrary`, `Language`, `Window`, `Desktop`). |
| `host/`     | `Transport` (the only module that touches the `StudioHost` bridge), opaque ids, and the generated client of each Rust domain in `generated/`. |
| `ui/`       | Studio's design system over `AsteruneUI`: the typed `StudioUI` record, tokens, and the parts several features draw with (`InspectorParts`, `PanelViews`, `TreeView`, …). |
| `catalogs/` | Data shared across features: ribbon tabs, menus, shortcuts, class icons, viewport tools. |
| `home/`     | The Home window (projects, samples, creating and opening): its own window, started by `home/HomeMain`, over the `home.*` domain. |
| `i18n/`     | Message lookup and formatting; the catalogs are in `locales/`. |
| `plugins/`  | The plugin runtime and kit Studio runs plugins with; `plugins/types/` and `plugins/template/` are the SDK a plugin author gets. |

## Features and the root

A feature is a typed `Layer` (`@asterune/runtime`): `Layer.make(name,
function(deps: Requires, scope) ... return { service, start } end)`. Its
entry module (`features/<name>/<Name>.astra`) declares what it requires and
what its service offers; everything else in its folder is its own, and
other features reach it only through the modules its folder lists as public
(`PUBLIC` in the gate).

`shell/StudioMain` calls `shell/StudioApp.start`, which loads the language
and theme, then launches `shell/StudioRoot`: the root builds every feature
from its requirements in a scope of its own, then starts each once (a
failed start leaves the feature degraded, with a notice), and only then are
host events pumped (`shell/HostEvents`) and the first frame drawn.

- Host contract. Each host domain is declared in Rust
  (`crates/studio/src/host/<domain>_contract.rs` and the domains in
  `host.rs`): its operations, events and refusal codes.
  `crates/luau-contract` generates `host/generated/<Domain>Host.astra`
  (types, decoders, client), and a gate fails when a client is out of date.
  Calls return `Result` values: `Unavailable`, `Rejected` with the operation's
  code, or `InvalidReply` with the path that did not decode. Nothing is
  hand-written over the bridge.
- State. Each value has one owner. A feature's state is a typed slice
  (`Runtime.Store`): one reader, named setters, and an
  `Invalidate` region they mark. The open document is `shell/DocumentState`;
  what only the shell draws (title, loading, the file being dragged in) is
  `shell/ShellState`.
- Wiring. A feature declares external dependencies in its `Shell` port. These include other services, the window, and host interfaces.
  `shell/RootPorts` builds each feature's record; a port reads another
  feature when it is called, never when it is made (`shell/Services`
  returns a feature only after the root builds it). Feature dependencies must be acyclic.
- Commands. Every action is a command in `shell/Commands` (id, title,
  availability, typed target), registered into a scope and gone when it
  closes. Shortcuts, the command bar, the ribbon, menus and the native menu
  run commands by id; a plugin's commands are registered the same way, in
  its own scope (`features/plugin`); `features/save/SaveWorkflow` is the
  one save.
- Views. Components are Astrux setup components or views
  (`crates/game-core/assets/astrux/ASTRUX.md`), called directly with typed
  props: `UI.Button({ Text = …, onActivated = run })`. `shell/ShellViews`
  wires the chrome, Explorer, Properties and viewport props from the
  features' services, `shell/ShellProps` builds the panels from them, and
  `shell/StudioShellView` draws the whole window.
- Redraws. Writes mark an `Invalidate` region (each slice's, and the
  shell's); the frame loop flushes once a frame, before drawing.
  `host/tests/viewport.rs` keeps a fixed table of what redraws for a task's
  progress, a transform drag and a language change.
- Tests. Each feature has a plain-VM spec
  (`crates/studio/src/host/tests/<feature>_feature.astra`) over typed fakes
  of its host clients and ports; the specs are checked as strictly as
  Studio is. `ShellProbe` tests drive the real window.
- The gate (`crates/studio/src/astra_gate.rs`) checks the whole program
  linked and strict: no diagnostics, no `any`, no type assertions, no name
  inferred as `any`, features meeting only through public modules, no
  cycles between features, requires written once at the top, and only
  `host/Transport` on the bridge.

The gizmo, viewport markers and properties panel are `StudioUI.Island`s: second
roots the frame loop redraws on their own, so a drag does not re-render the
whole shell.

## Docking

Every panel (Explorer, Properties, Modeling, Terrain, Rig, Output, Problems,
Find, Tests, Debugger, Profiler, Network, Devices, Assets, Animation, and any
a plugin adds)
docks on its own. A panel only a Rust project has a use for (Tests: `rust` in
`DockTree.PANELS`) keeps its place in an Astra project's layout but is not
drawn or listed. Some hold views of their own rather than being panels
apart: the Explorer and Properties show the running game in Live mode
(`features/live/LiveViews`), Properties ends with the selection's attributes, the
Terrain panel switches between Ground and Foliage (`features/terrain/TerrainViews`),
and a rail down the left of the Animation panel holds Clip and Graph
(`features/animation/AnimationViews`) and the Profiler's Frames, Systems and
Entities (`features/profiler/ProfilerViews`). Both rails are
`UI.PanelViews` (`ui/PanelViews.astra`): recessed into the ground as the
Settings rail is, with the chosen view on the lit pill tabs and Settings
pages stand on, gliding to the next one chosen. Places is a flyout (`features/scenes/ScenesFlyout`)
and the plugin list the Packages window's Studio scope (`features/packages/PackagesWindow`). The
arrangement is plain data in `features/layout/DockModel.astra`: a tree of splits and
tab stacks around exactly one document leaf (the viewport or the open script),
plus floating windows and where each closed panel was closed from. Every
operation returns a new, normalized layout; `measure` lays it out in pixels, and
`target` returns where a drag at a given pointer would land.

- The Layout feature (`features/layout`) keeps the layout in its slice, runs drags
  (tab, whole stack, floating window, resize grip), splitters, presets, focus
  mode and the tab and ribbon menus, and saves the layout to the
  `workspace.layout` preference after every committed change.
- `DockProps` turns the measured layout (and a drag in progress) into rects and
  names; `features/layout/DockView` draws the ground, the document, stacks, splitters,
  floating windows and the drag overlay.
- A panel's host is a sibling of its stack's card, keyed by the panel, so a
  panel that moves keeps its instances and state. `DockAnimator` owns
  `Position`, `Size` and `Opacity` of everything it drives, on one clock, which
  is why those elements never pass them as props.
- A panel asks whether it is on show with Layout's `showing(id)`, and brings
  itself forward with `reveal(id)` (reopening it where it was closed
  from if need be). Panels render `UI.PanelTabs` with `hidden = props.docked`:
  their stack's tab row stands in that strip.

### Document tabs

The document leaf holds the World and the open scripts as tabs, laid out by
`shell/DocModel.astra`: groups (a tab row over what its open tab shows)
split side by side or one over the other inside the leaf, plus document
windows. Documents and panels never mix. The World is never closed and never
floats (the 3D view is a hole through the whole interface), but moves between
groups like any tab. One group has the focus; its open tab is in `features/editor/TabsState`.

- `features/editor/EditorTabs` owns opening and closing, the tab menu, reopening
  the tab closed last and stepping through a group's tabs; every change goes
  through its `commit`, which normalizes the document groups against the open
  tabs. Layout runs document drags (`pressDocTab`, window bar and grips)
  next to the panel drags, and its `documents()` measures the groups.
- Group rows use the same `DockTabs` as panels (`everyClose`: every closable
  tab keeps room for its close and unsaved dot). `DockView` draws each group as
  an island and cuts the ground around the World's group content: that is the
  hole. With no World in view the hole is unmounted and the scene stops drawing.
- Each group with a script in front has its own editor Island
  (the Editor's `view(group)`). The focused one is live; the others draw quiet
  from their own sessions, and a press in one gives its group the focus first.

## Search

Every search box in Studio goes through one engine, `ui/Search.astra`
(`StudioUI.search`), and one field, `UI.SearchField` (`ui/SearchInput.astra`).
The engine reads a query the same way everywhere: words that all have to match
(fuzzily on a name, as written elsewhere), `"a phrase"`, `-left out`, and
`key:value` filters that a box declares. The field reports as it is typed in
(optionally after a pause), clears itself, shows a count, and carries option
toggles and a filter menu.

- The command bar (`features/search/Search` + `features/search/CommandPalette`, an
  Island) opens from the title bar or Ctrl+K. Scopes: All, Commands (`>`,
  every ribbon button, ribbon menu entry, panel, layout and key), Objects
  (`@`), Scripts, Text in scripts (`#`), Assets (`/`), Insert (`+`), Places,
  Settings (switches flip in place) and a line of the open script (`:`).
  Ctrl+Shift+P, Ctrl+T and Ctrl+F open it on a scope, even from a text box.
  What was chosen is remembered in the `search.recent` preference.
- Objects in the place come from `features/explorer/SceneSearch`, over a flat
  index the host sends once per change of the place (`document.index`). The
  Explorer's filter and the command bar share it: `class:`, `tag:`, `has:`,
  `is:` (script, part, model, folder, light, gui, audio, service, shared,
  tagged…), `in:` and `name:`.
- Text in scripts is `document.findInScripts` (match case, whole word,
  regular expression); the Find pane groups results by script.

## References

Every property that points at something else is picked the same way: an
instance (`Attachment0`, `PrimaryPart`, `Adornee`, a component's `Ref` field…),
a piece of content (`Texture`, `Image`, `SkyboxBk`, `Sound.Asset`,
`IesProfile`, `LookupTable`…) or shader code.

- Reference rows identify the target. The host (`src/host/references.rs`)
  sends a `ref` or `content` row with its `target` (an instance's id, name,
  class and path; an asset's name, kind and whether the file is there), what
  it `accepts` (the concrete classes that are what the engine's typed API
  accepts, `signatures.api` via `reflection::reference_class`; asset
  kinds and kinds of built-in content) and, where one can be made, `create`.
  The row's `value` stays the plain name or content id agents read.
- `features/properties/ReferenceField` draws the
  target (icon or thumbnail, name, Missing), and buttons to edit a shader, go
  to the target (select it, or show it in Assets) and clear it.
  `features/pickers/ReferencePicker` is one search over everything the property
  takes: None, New…, the place's instances nearest first, project assets and
  the engine's own content (`asterune_engine::builtin_content`, also drawable
  in any interface image now). The panel sends an id (`{ id = n }`); agents
  may still send a name, and a wrong class is refused.
- Drag and drop. `ui/DragDrop` (`UI.drag`) is one drag across panels:
  Explorer rows (TreeView's `dragPayload`) and Assets tiles carry what they
  are, a field that takes it outlines itself and takes the drop, and
  `UI.DragLayer` draws the carried thing over everything.
- New…. `createReference` makes the instance where it belongs and points
  the property at it in one undo step: a `SurfaceShader` in
  `Materials/Shaders`, a `ParticleOperator` in
  `Shared/Shaders`, an `Attachment` on the part, a `SoundGroup` in
  Audio, a SceneFrame's `Camera`.
- Shaders are instances. `SurfaceShader` and `ParticleOperator` hold WGSL
  in `Source`; `MaterialVariant.Shader` and `ParticleEmitter.Shader` point at
  them, so one shader serves many variants (each with its own parameters)
  and scripts can make and swap them. The old in-place `SurfaceShader` /
  `Operator` strings still run, are deprecated, and show one button: Move
  into a SurfaceShader. Shaders (and ShaderEffects) open in the code editor
  in WGSL (`features/editor/WgslSyntax`, `//` comments, no Astra service); their
  Properties show the compile status.
- Click the crosshair on an instance field to start picking (`host/reference_pick.rs`, `references.beginPick`). The viewport banner (`ViewportOverlay.PickBanner`) lists valid targets. Click in the viewport or **Explorer** to select the instance, its nearest compatible ancestor, or a single compatible descendant. If several descendants qualify, Studio opens a menu. An invalid click displays a message and keeps the picker active. Escape cancels. The edit takes one undo step and preserves the selection. Instance attributes use `@Name`.
- Used by. The Properties identity row shows "Used by N" when other
  instances point at the selection (properties, component `Ref` fields,
  instance attributes; `host/used_by.rs`, `document.usedBy`); pressed,
  it lists them and choosing one selects it. Deleting a used instance warns in
  Output with what still pointed at it.
- Broken references are Problems (`host/reference_check.rs`), one
  group per instance (`kind: "instance"`, no line; a row selects the instance
  and shows Properties): `missing-target` (the instance is gone),
  `server-only-target` (something clients see points into Server and
  reads nil there), `missing-asset`,
  `wrong-asset-kind` (an image in `Sound.Asset`), `local-file` (a path on
  this computer). Found again only when the document changes; export
  preflight warns with the count (`broken-references`). Rule texts are in
  `catalogs/AstraRules.astra`.
- Instance attributes. An attribute can hold an instance (Add attribute →
  Instance; `{ id = n }` on the wire, `{ clear = true }` for none). It draws
  as the same reference field (picker, drop, go to, clear, pick in scene).
- Lighting assets. `.ies` (light profiles) and `.cube` (color grades)
  import into the library (default folder `lighting`), checked by the
  engine's own parsers and kept byte for byte; `LookupTable` also takes a LUT
  strip image (N squares of N pixels). The engine reads these only from the
  engine (`astasset://`) or the project (`asset://`), never a raw path or URL.
  Use on a light (or the lights in a selected part) / on the selected or the
  place's ColorGrading (Lighting's, added if it has none).
- Animations. `Animation.Clip` points at a `KeyframeSequence` and wins
  over `AnimationId`, which stays text (a key scripts register) with
  suggestions: the engine's `clip://character/*` and the keys the place uses.
- Elsewhere: `CollisionGroup` offers the names the place uses, Project settings → App
  picks the icon from the project's PNGs as well as from disk, and a server
  profile's places are toggles.

## Settings

Two windows are drawn the same way (`features/settings/`, `features/settings/Settings`,
`features/settings/SettingsFlow`): **Settings**, Studio's own
preferences on this computer, and **Project settings** (project menu, File
menu, the command bar), what the open project is called and exports as. Each
is a sheet over a scrim: a rail of pages (the open one on a lit pill like
Studio's tabs, groups under a heading or split by a hairline) with a search
box over the window's pages, and the open page. A switch over the rail
(`Window_studio` / `Window_project`, Settings' `switchWindow`) moves
between the two in the same sheet: its lit pill slides across, each window
comes back on the page it was last on, and a search carries over, the other
half counting what it would find there.

- Pages. Settings, in four headed groups and a last one:
  - *Studio*: General (language, what Studio opens to, saving,
    notifications, command bar history), Appearance (theme incl. *Match
    system*, accent, interface size, density, corners, panel style, toolbar
    style, heading font), Accessibility (reduce motion, the 3D view's color
    filter and high contrast), Shortcuts.
  - *Editing*: Viewport (selecting/dragging, snapping, what the view shows,
    baking), Camera (fly speed, Shift/Alt speeds, field of view, look),
    Script editor (text, typing, display, cursor), Output.
  - *Play*: Graphics (the game client's quality preset, display and
    fine-tuning), Playtesting (dev tools, sound, in-game controls).
  - *Connections*: Devices, AI agents.
  - Advanced and About (build, locations).

  Project settings: App (`asterune.json`'s `app`), Virtual reality, Servers. A
  page specifies which window it is in (`PAGE.window`) and its rail group
  (`PAGE.group`); `SettingsCatalog.GROUPS` names the groups that get a
  heading (`RailGroup_<group>`).
- Advanced (`AdvancedPage`) holds only what few people need: worker
  threads, log detail, experiments, translator tools and Reset all.
  Everything else has a page of its own. A section can still name a
  counterpart there (`section.advanced`) and end with a "More in Advanced"
  link (`Advanced_<section>`), which opens the page scrolled there
  (`openAdvanced` in `SettingsSpecs`, retried in `tick` until the scroller's
  extent settles); none does today.
- No place properties. Settings never edits the data model: World,
  Lighting, Players, Network and the rest are edited in Properties,
  where they undo and save with the place.
- Each `*Page.astra` defines `sections(context)`: a
  heading over one card of row specs (`SettingsSpecs`): a kind (switch,
  slider, select, segmented, tiles, number, text, swatches, fact, action,
  custom), a
  title and a hint only where the title is not enough, the value, the default and how to write
  it. `SettingsKit` draws them with Studio's shared settings pieces
  (`UI.SettingRow`, `UI.SettingsCard`, `UI.settingsCaption`, as the import
  and sync dialogs use; the rail is `UI.RailItem`, the notice `UI.InfoBar`);
  no row icons, and a changed row shows a dot and a reset button; the rail's search, the command bar's Settings scope and
  "Reset page" all read the same specs, so a new row is searchable and
  resettable by being there. Rows keep an `icon` for the command bar only.
- The navigation rail uses the Studio background. The page uses the floating panel style. Theme tiles scale to three per row (`ThemePreview` properties `width` and `scale`).
- Thumbnails and previews. A `tiles` row draws each option as a small
  thumbnail above its name (`Tile_<row>_<option>`; the option's module-level
  `paint(brush, look)` on a `UI.Canvas`), ringed in the accent when chosen.
  Pages put a live preview at the top of a card (`Kit.preview`, a custom row
  that redraws from the context): the script editor's sample lines with
  every display option, and Output's log. Theme tiles are placed by share,
  never measured, so the page does not shift as it opens. A card holds one
  kind of row (all tiles, or all plain controls), so its rows stand the same
  height; an action that is not a choice (Reset layout) sits by the
  section's heading (`section.detail`).
  Graphics' fine-tuning counts what differs from the preset in its heading
  (`TunedCount`) and puts it back (`UsePreset`).
- Preference storage. `SettingsSpecs.pref` binds a row to a Studio
  preference (`settings.rs`, which declares every name, its kind and default;
  `settings.state` sends `studioDefaults` and `clientDefaults`) or a client
  one (`player_settings`). App writes `asterune.json`'s `app`
  (`project.setApplication`, `project.chooseIcon`), VR `project.setVr`,
  Servers `project.serverProfiles`.
- Applying. `features/preferences/Preferences` applies what needs more than a write:
  the camera's feel (including `camera.fov`), the editor's options, the look
  (`appearance.*`: `StudioTokens.apply`, then its `repaint` port draws the shell
  afresh), reduced motion (`Motion.reduced` lands every tween at once), the
  keymaps, the interface size (`appearance.scale` → the engine's
  `window.setZoom`, on top of the screen's scale; games keep the player's
  `uiScale`), and the interface font (`appearance.font` →
  `window.setSystemFont`; caches of measured text clear in `onThemeChange`).
  The *Match system* theme (`appearance.theme = "system"`) draws
  Ink or Paper from `window.systemTheme` (read off the UI thread every few
  seconds: the portal/gsettings on Linux, `AppleInterfaceStyle` on macOS,
  `AppsUseLightTheme` on Windows) and follows it while Studio runs.
- Startup. `general.startup = "last"` makes a plain start open the most
  recently opened project still there (`cli/window.rs`), falling back to the
  home page if it cannot be opened.
- Shortcuts. `catalogs/KeyBindings` is the model over both keymaps
  (`StudioShortcuts`, `EditorKeys`): each binding keeps its `default`, and the
  `keys.bindings` preference holds what changed. Recording a key goes through
  Settings' `onKey` before every other key handler; a key another command
  had moves over (that command is left without one, with Undo), and
  `Shortcuts.rebind` / `RibbonItems.refreshKeys` pick it up.
- Autosave is `general.autosave` + `general.autosaveMinutes`, run from
  Settings' `tick` on the frame loop (`SettingsAutosave`): a recovery copy of
  what is unsaved (Session's `snapshot`), never the place itself, and never during a
  playtest (see Keeping work safe). `output.clearOnRun` clears Output when a
  playtest starts (the Playtest feature's `start`).

## Experiments

`ui/Experiments.astra` lists what is still being decided. An experiment has a few
treatments, the first being what Studio does without it. Settings → Advanced → Experiments
lets someone choose one; the choice applies at once and is kept in the
`experiments.overrides` preference. To add one, add it to `CATALOG` (with its
strings in `locales/en/settings/experiments.json`) and ask
`UI.Experiments.is(id, treatment)` where it matters. Removing it needs no
clean-up: an override for an unknown experiment or treatment is ignored.

Choices are only local for now. `Experiments.treatment` is the one place a choice
is resolved, so a rollout decided elsewhere would go there, under the user's
own override.

Core interface code stays out of this: it exposes a switch (`Marker.stretching`)
and `Experiments.apply` sets it, so a game's interface is never affected.

## Window decorations

Studio draws its own title bar (`ui/TitleBar`) and is otherwise framed the
way the platform frames its windows. `window.chrome` (engine
`app/window_chrome.rs`, `shell/window_service.rs`) controls the frame. The desktop's
title bar settings come from `app/titlebar_prefs.rs`.

- macOS: AppKit's traffic lights over a transparent title bar, seated in
  the 44px header; rounding and shadow are the system's. The bar keeps no room
  for the lights in fullscreen. Double-clicking the bar does what System
  Settings specifies (zoom, minimize or nothing).
- Windows: DWM rounds the corners on Windows 11 (build 22000 on), draws
  the border (the user’s accent color when enabled) and casts the
  shadow; Windows 10 gets the shadow and the engine's hairline. Square caption
  buttons on the right; a right-click on the bar opens the system menu.
- Linux, Wayland, KDE or GNOME: winit's frame (`vendor/sctk-adwaita`,
  `bare.rs`) is drawn bare: no title bar, only the desktop's shadow (Breeze's
  or libadwaita's, fitted to screenshots of each) and the resize handles,
  outside the window, as the desktop's own windows have them. The window is
  transparent and the engine cuts its corners (6px on KDE, 15px on GNOME) and
  draws the hairline (`render/window_edge.rs`); maximized, fullscreen or tiled,
  the corners are square and the shadow goes. Elsewhere (tiling compositors,
  other desktops, X11) the window stays square with the hairline and resizes
  from strips inside its edges. `ASTERUNE_WINDOW_FRAME=kde|gnome|plain` picks
  one whatever the desktop.
- The buttons and clicks follow the desktop: KWin's own settings on KDE
  (`kwinrc`: buttons on either side, the double-click and right-click
  commands), the settings portal (then `gsettings`) elsewhere — so GNOME's
  default bar has only a close button. Shade, lower and one-way maximize are
  not done at all rather than done differently. Settings are read again when
  the window comes back into focus.
- Dragging the bar moves the window once the pointer has traveled 4 px, as
  GTK's does; a move started on the press itself hands the pointer to the
  compositor and loses the second click of a double-click. Probe tests see the
  window operations asked of them in `ShellProbe::window_requests`.
- Not done: Windows 11's snap layouts flyout on the maximize button (it needs
  the window's hit-testing reimplemented, with the caption buttons' hover and
  press faked from non-client messages, and nothing here can try it on
  Windows); rounding on X11 (no shadow to go with it).

## Keyboard navigation and focus regions

All of Studio works from the keyboard, through the engine's one focus
([`accessibility.md`](../../../docs/guides/accessibility.md)). Settings → Shortcuts
lists every key, including the navigation keys that cannot be changed.

- F6 / Shift+F6 step between the regions: the title bar, the ribbon,
  each docked panel (named by its tab), the viewport and the documents. On
  Home, the rail and the page. A region gives focus back to what had it last.
- Tab walks a region's controls; a toolbar, a tab row, a menu, a radio
  group or a list is one stop that the arrows move inside.
- The Explorer, Assets folders and Packages (`ui/TreeView`) are one stop
  with an active row: ↑/↓, Home/End, PageUp/PageDown, ← and → fold and
  unfold, Enter opens, Space chooses (Ctrl+Space adds), typeahead. The
  Assets grid moves with the arrows the same way.
- The code editor keeps Tab for indenting. Ctrl+M switches it to moving
  focus (`script.tabMovesFocus`, also under Settings → Accessibility) and
  indicates the active mode; F6 always leaves.
- The viewport, focused, flies with WASD and the arrows.
- Menus and context menus: the Menu key or Shift+F10 opens the focused
  item's menu; → opens a submenu, ← and Escape go back.
- Splitters between panels move with the arrows (Shift: four times as
  far).
- Dialogs, the command palette and Settings keep focus inside until
  closed, then restore focus.

Every control has a name and a role for a screen reader (Orca, NVDA,
Narrator, VoiceOver), and **Settings → Accessibility** indicates whether one is
connected. The debugger's pause is Ctrl+F6, so F6 stays free during a
playtest. `host::tests::accessibility` walks the main window and every
Settings page with real keys, and fails on any control that is unreachable
or unnamed.

## Saving and recovery

`features/session/Session`, its dialogs in `features/session/SessionFlows`
and `features/session/SessionDialogs`, the host's `session.*` methods
(`host/session.rs`) and `src/session/` on the Rust side.

- Closing. The window's close button (the system's, or the title bar's
  own), Ctrl+Q and a takeover all go through Session's `requestClose`: with
  nothing unsaved (the place, a place open in the background, a script editor)
  Studio closes; otherwise Save / Don't Save / Cancel. The engine's shell asks
  the host (`shell.closeRequested`) instead of closing, and closes anyway if
  the interface has not taken the request up (`window.holdClose`) within three
  seconds. Closing a script tab with unsaved text asks the same question. An
  unsaved place puts `●` in the window's title. Switching places (or editing a
  prefab) parks the open place without asking: its editor text goes into it
  first (EditorTabs' `save`), so the parked place's unsaved work is covered by
  Save, the close prompt and recovery copies.
- Recovery copies (`session::recovery`) live beside Studio's settings, not
  in the project. Autosave writes them; so does the host on its way down when
  it panics or the window is closed without the interface (`Drop`), and before
  the shell rebuilds itself on a lost graphics device. A save or a clean exit
  removes them. A copy left by a Studio that is no longer running is offered
  when its place opens (Restore / Discard Copy); restoring makes it the
  document, unsaved, and puts unsaved editor text back into its scripts.
- Save history (`session::history`): each save first keeps what it
  replaces in `<project>/.asterune/history/<when>/` (which ignores itself in
  git), the newest `general.saveHistory` of them, and as many again of what
  commands such as `import` replaced. Home → Version History (or
  "Restore Previous Version" in the command bar) puts one back and reloads; the
  restore keeps what it replaced as a version too. Every write is atomic.
- Changed on disk (`session::watch`): a thread compares the files the
  place was read from every 1.5 s; Studio's own writes (noted by `atomic_file`)
  are not changes. Reload / Keep Studio's Version.
- One Studio per project (`session::lock`): `open` takes an OS lock in
  Studio's state folder. A second Studio asks to take over: the first sees the
  request, asks about its unsaved work and closes (or Cancel refuses).
- Crashes are the engine's (`diagnostics`): the panic hook, native
  signal handlers (SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT, which is how an
  out-of-memory ends) and `diagnostics::guard` around `main` write a report
  and show the crash dialog: an engine `prompt` (Astra, `assets/scripts/shell/
  AstGui/PromptDialog.client.astra`) drawn by a fresh copy of the program. Only when
  that window cannot be shown does a plain system message box (zenity, else
  kdialog; the system's own on Windows and macOS) say what failed and where
  the log is, with one button.
  `ASTERUNE_TEST_CRASH=panic|segfault|abort` crashes on purpose;
  `ASTERUNE_TEST_LOSE_DEVICE_AFTER=<s>` loses the graphics device once;
  `ASTERUNE_NO_CRASH_DIALOG=1` only logs.

## Background tasks

Long or heavy work runs as a background task, so the interface never stops
for it: saving (and autosave's recovery copies), terrain generation,
heightmaps and region edits, terrain map previews, reading, planning and
placing imported models, reading and adding assets, Union / Subtract /
Intersect, exports (packing and checking the game included) and the export
dialog's Check, saving, exporting and opening profiler captures, places
opening, plugin Git jobs and plugins' own `plugin:job`s. Rust: `src/tasks/` (the hub) and `host/tasks.rs` (`tasks.*`);
Astra: `features/tasks` (the Tasks layer, its slice, commands, notices, and
the feed it lends the inbox) and `features/inbox`, where tasks show.

- Steps. A task's *start* runs on the interface's thread once its
  claims are free and takes what the work needs (the document and terrain
  share their data when copied, so this is cheap); its *work* runs on a
  worker; its *commit* applies the result on the interface's thread as one
  undo step, after checking nothing it was made from changed. Terrain
  commits rebase: an edit elsewhere meanwhile is kept, one touching the same
  chunks fails the task with Retry. A big commit can go on over frames
  (`Commit::More`, a few ms each). `TaskHub::spawn` starts work at once for
  code that keeps its own state: it hands back a `Spawned` whose `take()`
  returns a result once. Dropping it before reading the result cancels the task (closing an
  import row stops its reading). Host calls with a synchronous contract
  (agents, tests, the command line) take `background` and go through
  `StudioHost::now_or_in_background`: the same work and finish step, run
  now or as a task.
- Running many. Tasks claiming the same thing (`terrain`, `save`,
  `assets`, `geometry`) queue — "Waiting for Generate terrain" — the rest
  run side by side, on a pool of low-priority threads (all cores but two;
  Settings → Advanced → Worker threads) whose threads also run the work's
  own parallel loops; work that mostly waits (saves, exports, profiler
  files) gets a thread of its own, so it neither queues behind a long
  generation nor holds a pool thread while it waits. Quiet tasks (map
  previews, import plans) are pooled and guarded but not shown, and their
  changes never reach the interface.
- Safety. A worker panic is reported as a task failure. Canceling stops work at
  its next checkpoint; pure work is let go at once, and a result that came
  but was not applied yet is dropped. Work that writes files is waited for,
  and if it finishes anyway its result is still committed (it reads as
  canceled, with what it did), so nothing it wrote goes unrecorded.
  `tasks::current_cancelled()` reaches code that was not handed the context
  (the export's signing tool is killed). Leaving a place cancels its tasks
  except those that write files. Saves are *precious*: cancellable only
  while they wait to start, and waited for after "Quit now", as is work
  still stopping after writing files (`mustFinish`).
- Saving takes the document when the save starts
  (`StudioProject::begin_save`), writes it on a worker (`PendingSave::write`)
  and marks it saved as of that moment (`finish_save`): edits made while it
  writes stay unsaved. Script sync also uses the saved snapshot as its file
  baseline. Synchronous writes respect background tasks’ resource claims.
- Closing with tasks running asks first (Finish, Then Quit / Quit Now /
  Cancel), and Save or Don't Save also wait for running work; the prompt
  shows the tasks' progress. Save waits for document edits to land before
  taking its final snapshot. Finish, Then Quit asks about any work the tasks
  added; quiet autosave writers also finish before the session closes.
- Interface. Tasks show in the inbox (below), lent to it as a feed
  (`features/tasks/TasksFeed`): what runs on top with a ring that fills
  clockwise as the work goes on (`ui/ProgressRing`, an angular gradient on a
  stroke; turning while the work cannot say; dashed while waiting its turn),
  what it is doing and how far; what ended among the notices, with Retry,
  Show, its error and log a click away, and Remove. Long work that ends, and
  every failure, is announced: a toast, and unread until seen. Command bar:
  "Show the inbox", "Cancel all background tasks".
- The **Inbox** (`features/inbox`) collects task results, plugin notices (`plugin:notify`), device events, profiler saves, lighting warnings, and host messages (`StudioHost::toast`, event `toast`). The title bar bell (`InboxChip`) beside **Settings** shows the unread count in red if any unread item failed. During work, the chip expands to the left to show the task name or task count, percentage, progress ring, and background fill. It briefly shows the result before collapsing. `UI.Motion` animates width, elevation, fill, icon, and text while keeping the icon and count in place.
- `InboxFlyout.plan` sizes the inbox. Filter by **All**, **Tasks**, or **Notifications**. **Now** lists running tasks and offers **Cancel All**. **Earlier** lists session events newest first, with source, status, time, and message. Repeated events collapse into one row (for example, “Saving Lobby ×6”). **Show more** reveals entries after the first eight. Unread dots disappear when the inbox closes. Hover to replace the timestamp with actions. Expand a row to see the full message, task error, and log tail. **Clear** empties the inbox. Enable **Do Not Disturb** in the header, **Settings → General → Notifications**, or the command bar to send notices directly to the inbox as unread.
- Toasts (`InboxDeck`, `ui/Toast`) show the inbox badge, external source if any, headline, up to three lines of text, action buttons, and a countdown bar. **Details** opens the corresponding failure in the inbox. Up to three toasts appear below the bell, newest first. Hovering pauses all timers and refills the bars. Errors stay until closed. Expired toasts fade back into the bell and remain in the inbox. A notice counts as read after its full display time. Failures stay unread until opened or closed. A matching `key` replaces a notice in place. Opening the inbox dismisses all toasts. The Home window uses the same `ui/Toast` card with `ui/TextFit` for measurement.
- Taskbar. The running tasks' progress shows on the system's taskbar
  (`window.setProgress`, engine `app::taskbar`): the Windows taskbar button,
  the Unity launcher entry Linux docks read (KDE Plasma, Ubuntu's dock —
  matched to `com.asterune.Studio.desktop`), a percentage on the
  macOS Dock icon.
- Agents see the same list (MCP `tasks`: list, get, cancel, stalls);
  `save_project` and `terrain` take `background=true`. `tasks.stalls`
  lists the host calls that held the interface 50 ms or more: where to look
  for what still freezes.

Tests: `cargo test --lib tasks` (hub and host, plus the UI in
`host/tests/tasks.rs`); captures with `ASTERUNE_CAPTURE=<dir> cargo test
--lib tasks_capture -- --ignored`.

## Startup

- Launching `asterune-studio` or `asterune-studio open` without a folder opens **Home** behind the splash screen. Returning from a project uses `home --no-splash`. The host is `crate::home`, and the Astra package `StudioHome` starts at `home/HomeMain`. The title bar shows **Asterune Studio → current page**.
- The navigation rail contains **New Project**, **Open**, **Projects**, **Learn**, and as many pinned projects as fit. Each pin shows a thumbnail and last-opened time. Right-click for its menu. The heading disappears when there are no pins. `UI.RailItem` renders each row with `leading`, `subtitle`, `height`, and `dim` for project entries.
- The footer links to `docs.asterune.com`. Asterune Cloud, Discord and Fluxer have no `url` in `HomeLinks` yet, so they show a toast that they will be available soon, and the macOS Help menu leaves them out. The version button (`quiet`) opens Studio and engine versions, channel, platform, build, and **Copy version info** for an English bug report. Available, downloading, ready, or withdrawn builds replace the button with a card over `HomeArt.update`. It shows progress or **Update**, **Download**, or **Restart now**. Click elsewhere on the card to open version details.
- `HomeCards.Tile` renders each project or template with a 16:9 thumbnail, title, and badge line or two-line summary. `HomeArt` uses static themed `GuiShader` effects for template scenes (`home.scene`), the first-run banner, and project-specific contour maps (`home.contours`) when no thumbnail exists. `HomeCards.Entrance` animates page fades, staggered cards, thumbnail hover, and selection details. Buttons and fields stay still. **Reduce Motion** disables these animations.
- Projects (`HomePages.ProjectsPage`) opens by default. It has one
  bar of groups (All, Pinned, Samples, Missing), search (Ctrl+F), order (last
  opened, name, location) and cards or rows, the list on the page itself, and
  the chosen project's details in a panel beside it (`HomeInspector`:
  thumbnail, folder, `README`, last opened and saved, saved versions, places, git
  branch, size measured on another thread; Open, Show in Folder, Duplicate,
  and a menu with Rename, Pin, Copy Path, Remove From List). The project last
  opened is chosen to begin with, so Enter carries on with it. A click
  chooses a project, a second click (or Enter) opens it. A first start, with
  no projects yet, shows a banner with the ways in (New, Open, Add From
  Folder) and the templates instead, and no Add. Add opens a project from disk, adds every project in a
  folder (`home::manage::scan`, four folders deep) or changes where new
  projects go. **New Project** is a dialog over the page (`HomeCreate`): the
  templates as tiles, the chosen one ticked and said in a line, then its name,
  location (saying where it will be made, or why it cannot be) and language
  as settings rows, and Create; Escape (or
  Cancel) puts it away, keeping what was typed. **Learn** has the samples,
  and help and the community. Rename changes the name in the
  manifest, not the folder; Duplicate copies the project beside itself
  (another thread, a toast when done) as a project of its own: a new project
  id, no save history, comments or sample mark (`home::manage`). A card's
  buttons (pin, more) show while it is hovered: the card and its buttons are
  one `UI.useHoverGroup`, so pointing at a button does not hide them. The list
  is kept in `projects.json` in Studio's state folder (`home::projects`;
  pinned first, missing ones marked, up to 96 besides the pinned ones; `open`
  records every project it opens). New projects are a baseplate or a sample,
  named, in a folder of that name under the chosen location, which is
  remembered (`Documents/Asterune` by default). **Samples** (`samples/`, see
  its README) are carried in the binary; exploring one opens the user's own
  copy in `<projects folder>/Samples/`, made the first time. Choosing a
  project tells the host what to open (`home::launch`) and closes the window;
  the program then runs again on it (on Unix it replaces itself), behind the
  splash screen. `asterune-studio home --new` opens on New Project.
- Studio captures project thumbnails in `home::thumbnails` after saves and once for projects without a thumbnail. Capture requires a loaded place and an empty selection. At most once every 30 s, `asterune_engine::remote::request_screenshot` captures the frame. Studio crops the 3D view to 16:9, excludes floating toolbars, and writes `.asterune/thumbnail.jpg`. A copied sample inherits its thumbnail. The generated Home image ID changes when the thumbnail changes. The fallback uses the project initial, color, and contour map.
- Studio launches a selected project with `--return-home`. If opening fails or the user declines to open a locked project, `home --notice` displays the reason. Once a project
  is on its way the page takes no more clicks; Ctrl+N (or Ctrl+Shift+N)
  starts a new project, Ctrl+O opens one, Ctrl+F finds one, Enter opens the
  chosen one, Escape puts away the menu, a dialog, New Project or the notice; the list is read again when the window gets focus
  back. A `projects.json` that cannot be read is kept as `projects.json.bad`,
  never written over; a project that fails half-way is taken away again (an
  empty folder it was made in stays); a sample copy writes its manifest last,
  so one cut short is made again rather than opened broken.
- Project menu. In Studio, the project's name in the title bar opens a
  menu (`features/projects/Projects`): Home, New Project…
  (Ctrl+Shift+N), Open Project… (Ctrl+O), Recent Projects and Show Project
  Folder. Leaving goes through Session's `requestClose("switch")`, so
  unsaved work is asked about first (Cancel clears what was to open next);
  the window then closes and the host runs the home page or the other
  project.
- Splash screen. `open`, and the home page on a fresh start, start the engine's splash (`asterune_engine::
  splash`, `src/splash.rs`): a borderless 640×416 window of its own, drawn by a
  fresh copy of the program (`assets/scripts/shell/AstGui/SplashScreen.client.astra`)
  over the `contours` sky effect, in the theme and accent Studio is set to
  (`SplashInfo.look`; for a `system` theme the splash's process asks the
  desktop). Studio's window is meanwhile built
  out of sight (`shell::run_hidden`: scripts and layout run, nothing is drawn,
  so on Wayland it is not shown either). `StudioWindow.followSplash` tells the
  splash what the window is doing (`splash.status`) and calls `window.reveal`
  once it is ready (Studio: the interface built and the place loaded, in
  `shell/Splash`; the home page: drawn) and the splash has been up for a
  second; after the window's first frame (`shell.revealed`) the splash closes.
  Both hosts keep it in a `crate::splash::SplashHold`.
  A window not revealed within 15 s shows itself. Off with Settings → General ▸
  Splash screen (`general.splash`) or `ASTERUNE_NO_SPLASH=1`.
- Versions are `YY.R.P` (`26.1.0`: the first release of the release
  branch cut in 2026), with `-beta.N` before a release, `-nightly.YYYYMMDD+commit`
  between releases and `-dev` for a local build; `crates/version`
  (`asterune_version::BUILD`) holds the scheme and what this build is, and
  `docs/technical/releasing.md` how releases are cut. The SDK a project pins is `YY.R`
  (`26.1`). Everything Asterune ships has the same version, set once:
  `[workspace.package]` in the repository's `Cargo.toml`, overridden by
  release CI's `ASTERUNE_VERSION`. Stable, Beta and Nightly are apps of their
  own (app id, name, settings folder). Bridge's Android `versionCode` is
  `YYRRPPNN` (`asterune --version --json`). The version is shown, never
  compared: export templates match on `ENGINE_ABI` and plugins on their API
  number. A game's or a plugin's own version is its author's, not this.

## Languages

Studio is shown in the language Settings → General → Language picks (`appearance.language`:
`system`, or a code; `ASTERUNE_STUDIO_LANGUAGE` overrides the system's for a
run). Stable message IDs resolve through feature catalogs. Missing translations
fall back through the locale's `fallback` list (pt-PT → pt-BR), then to English.
English copy is edited centrally, without changing source references.

- In the shell. `tr("common.actions.save")`, or a message ID with named
  values (`tr("assets.import.resized_image", { original = w, original2 = h,
  scaled = targetW, scaled2 = targetH })`). Distinguish meanings with IDs, such
  as `common.actions.open` and `common.states.open`. Tables built when a module
  loads hold marked IDs and translate when drawn (`tr(entry.label)`), or use
  `I18n.lazy(list, { "label", "hint" })`. Top-level `tr` calls are rejected by
  extraction because they would retain the startup language.
  `I18n.keywords("feature.search.id")` combines localized and English search
  words. `-- i18n: …` above a call adds a translator note.
- Messages are ICU MessageFormat (`i18n/MessageFormat.astra`, Rust's
  `i18n/message.rs`, checked against the same `vectors.json`): `plural`,
  `selectordinal`, `select`, `{n, number}`, `''` for an apostrophe before a
  brace. A sentence is one message: never join pieces ("1 file" + " in " + …);
  `I18n.sentences` runs whole sentences together and `I18n.list` joins items
  the language's way. English offers only `one` and `other`; a translation
  must give every category its language needs (Arabic has six).
- Numbers and the like are written the language's way: `I18n.number`,
  `plain`, `decimal`, `percent`, `bytes`, `dateTime`, `ago`, `digits` (an
  ASCII-formatted "06:00" in the language's digits) and `keys` ("Strg+S" in
  German). What belongs to code stays ASCII: line numbers, values a script
  reads, class and property names.
- In Rust. `tr!` and `mark!` use the same IDs; values are named
  (`tr!("assets.import.extension_mismatch", extension = ext, format = kind)`). `i18n::list`/`sentences` match
  the shell's. Agents and the command line are answered in English:
  `pump_mcp` runs every tool call in `i18n::in_english`, and the CLI calls
  `english_only`. Also English on purpose: plugin API errors and the plugin
  test runner (they are for plugin authors, like Astra's own errors), undo
  labels, and the default names of things a script may look up.
- Catalogs live in `locales/<code>/`, grouped by feature; settings have
  one file per page. `locales/en/` is the English source. Generated translator
  references in `locales/_meta/templates/` include the source copy, arguments,
  files, and notes. `locales/_meta/languages.json` contains locale metadata and
  CLDR rules. `en-XA` accents and pads English to expose untranslated or clipped
  text. User translations use the same folder layout; single `<code>.json`
  overrides are also supported. See [`locales/README.md`](locales/README.md).
- Switching languages reconciles the mounted shell and its Islands on
  the next frame, preserving focus, scroll positions and component state.
  Memoized translated views include `I18n.revision()` in their props.
  Catalogs, coverage, plural rules and message caches are reused across
  selections; **Read again** drops those caches and rereads user translations.
- Scripts. IBM Plex Sans draws Latin, Greek and Cyrillic, or the system's
  interface font if the user chose it (`appearance.font`); behind it the
  engine's text layout (`game-core` `text_metrics`) falls back to IBM Plex
  Sans Arabic, Hebrew, JP, KR, SC and TC, shapes those runs with HarfRust,
  breaks lines between ideographs (UAX #14) and orders right-to-left text with
  the Unicode bidirectional algorithm — so Arabic, Persian, Urdu, Hebrew,
  Chinese, Japanese and Korean translations show as written. Ideographs take
  the forms of the language Studio is shown in (`set_han_region`); a
  paragraph with kana is always Japanese and one with hangul Korean. Text
  alignment is not flipped and the panes are not mirrored for a right-to-left
  language yet; `I18n.rtl()` indicates when they should be.
- What the fonts cannot draw is left out: a translation in a script no
  bundled font has glyphs for (Devanagari, Bengali, Thai) falls back like an
  untranslated one, and so do a language's digits and marks. Adding one of
  those is a matter of a fallback font in `crates/text/assets/fonts/fallback`
  (shaping already handles them; Thai would also want a dictionary line
  breaker).
- Tools. `asterune-studio i18n extract` validates references and arguments,
  preserves central English copy, regenerates feature templates, and prunes
  obsolete translations. Invalid sources or catalogs prevent writes.
  `check [code…]` includes English and validates message contracts; `stats`
  reports how much of each is translated; `audit [--loose]` lists shown text that
  goes through no translation. `english_catalog_is_current` fails until
  `extract` has been run.

## Playtesting

The Run button's chevron (`ui/CommandBar.astra`, menu `Run` in
`catalogs/ribbon/RibbonMenus.astra`) holds the other ways to start: Play,
**Play from Camera** (Alt+F5: the character starts where the editor's camera
is, `startAt`), without the debugger, Multiplayer, Emulate, Run on Device; and
**Run Options**, kept as Studio preferences (`playtest.*`): dev tools on,
start with `stat unit` + `stat unitgraph`, open the in-game panel.

While a game runs the same menu (and the Test tab's Dev Tools group) drives its
**dev tools**: stat overlays and the renderer's views. They are for a quick
look while playing, not the Profiler's or the debugger's job.

- Stats (`app/core_ui/stats.rs` in the engine): `fps`, `unit` (frame,
  game, draw, GPU and wait times, average and worst over a second, memory,
  draws, resolution), `unitgraph` (those times against the frame budget),
  `gpu` (each pass), `game` (CPU stages), `scene`, `memory`, `net`. Small
  monospace panels down the right edge, built when first shown.
- Render view: the world shader's debug views (normals, albedo, shadow
  cascades, lighting only, ...), switched while running.
- In the game window: F8 opens a panel for both
  (`scripts/devtools`), and the console (F9) takes `stat
  unit`, `stat none` and `viewmode 3` (or `viewmode normals`).
- How it travels: `asterune_game_core::devtools` holds the state. Studio
  starts a client with `ASTERUNE_DEV_TOOLS` (a JSON patch) and changes it with
  `{"devtools":{...}}` control lines (`process.devtools`); the client reports
  each new state on the log pipe, so the menu ticks what the game shows.
  Builds without `dev-tools` ignore all of it, except where to start.
- The developer console (F9) is the engine's own: installed trusted, not
  one of the core scripts a place may override (a place's namesake is
  replaced), and only engine code can call `AstConsole`. Playtests
  always get all of it; **Project settings → App** controls access in exports
  (`console` in `asterune.json`'s `app` and the player manifest): the log only
  (the default), the log and an Astra prompt, or nothing.

## Profiler

The Profiler panel (`features/profiler/Profiler`,
over the generated `ProfilerHost`) records playtests frame by frame. Record, then play
(or record while a playtest runs): every process of the run (Client, Server,
Client 2…) is a source of its own.

- Collection lives in the engine: `asterune_game_core::profiler`. A process
  Studio starts reads the Profiler's settings from `ASTERUNE_PROFILE` at launch
  and from its stdin afterwards (`{"profiler":{"streaming":…,"astra":…}}` behind
  the log pipe prefix), and while streaming prints one batch of frames every
  ~100 ms on the log pipe. A frame carries every stage the frame timed (the
  frame table's systems by stage, then scene sync, render prep and the render
  passes; a server sends its tick's systems), the GPU passes, counters (parts,
  draw calls, memory, network…), Astra samples and `debug.profilebegin` scopes.
- Astra sampling runs in the VM's interrupt: inside a resume, every few
  safepoints it looks at the clock, and after the sampling interval walks the
  stack and charges the time since it last looked to that stack. Stacks are
  interned as a tree of call nodes; the engine's own scripts sit under one
  "Core scripts" root.
- Studio's host (`src/profiler`) keeps each source's frames in a ring
  (history in the settings), returns one `profiler.snapshot` per redraw
  (timeline buckets, summary, and the open detail view: breakdown, frame,
  call tree top-down or bottom-up, flame graph, scripts and hot lines, scopes,
  counters), saves and opens captures (`.asprof`, zstd JSON, in the project's
  `profiles/` folder by default) and exports Chrome traces for Perfetto.
- The panel is an Island redrawn by the controller: live at the refresh
  rate while it follows the newest frames, otherwise only when something
  changes. The graph, frame lanes and flame graph are painted with
  `UI.Canvas` (a pool of frames it reuses) and hovering paints on an overlay,
  so moving the pointer never re-renders the panel.
- Settings persist in the `profiler.settings` preference: budget, hitch
  threshold, units, graph style, metric, window, history, refresh rate, Astra
  sampling interval, scopes, pause-on-hitch, palette, overview, legend and
  which categories are hidden.
- **Compare** a run with another source or a capture from the process menu:
  stat tiles, the breakdown and the scripts views then show per-frame deltas.
- Agents get the same data through the `profile` MCP tool.

## Devices and mobile

Phones and tablets play the open game through **Asterune Bridge**, the Android
app in `engine/platform/android` (built by `node engine/scripts/build-android.mjs`,
staged at `platform/android/dist/asterune-bridge.apk`). Two views share
`features/devices/Devices` (over the generated `DevicesHost`):

- Settings → Devices (`features/settings/DevicesPage`) manages them: Bridge's
  status, pairing (the six-digit code), the paired list (test on one, forget
  one), phones on USB and emulators (Set up), the local network, how a device
  run holds the screen and whether it starts under the debugger, and where
  pairings and screenshots are kept. Pair in the pane or on the ribbon opens
  it (`devices.pairFromAnywhere`).
- The **Devices** panel (`features/devices/`, Test → Device → Devices) plays the game
  on a target: this computer as it is, or shaped like a phone (either way up)
  or a tablet — picking a shape sets the playtest emulation, so Play (F5)
  runs in it — or a paired device, with its live numbers and screenshots.

- Studio listens (`src/devices.rs`, `DeviceHub`) on `127.0.0.1:47460`, which
  covers phones on USB (Studio runs `adb reverse` for every device adb sees)
  and the Android emulator (its `10.0.2.2` is this machine). **Local network**
  (Settings → Devices) listens on every interface and broadcasts beacons (UDP 47461)
  so Bridge lists Studio by itself; the preference is `devices.network`.
  `ASTERUNE_BRIDGE_PORT` moves the port.
- Pairing: *Pair a device* shows six digits for ten minutes; Bridge turns
  them into a key both ends keep (SPAKE2, so the code cannot be recovered from
  what crossed the network; five wrong tries withdraw it). Pairings live in
  `bridge/pairings.json` beside Studio's settings. On USB, *Set up* installs the
  Bridge if needed and opens it with the code filled in.
- A device run is the playtest. *Run on device* (the pane, or Test →
  Device in the ribbon) packs the game like Play does and offers its files by
  hash; the phone asks only for what it lacks, so a second run sends only what
  changed. The game calls back with a one-use token and its output travels
  over that link: log lines land in Output under the device's name, profile
  batches in the Profiler, debugger events in the Debugger, and the Profiler's
  and debugger's commands go back — the same lines a local playtest's pipes
  carry (`playtest.rs`, `ProcessKind::Device`). Stop, the Run button and the
  Profiler work as for a local run.
- Live: the Devices panel shows the game's frame rate (with a chart), frame time
  and memory, the phone's battery and heat, and the round trip. Screenshots
  are saved in `bridge/screenshots/` and shown on the device preview.
- Emulate (a shape in the Devices panel, or Test → Device → Emulate): desktop playtests pretend to be a
  phone (915 × 412), a phone held upright or a tablet — the window takes that
  shape, the interface that size, and the mouse becomes a finger, so the touch
  controls can be tried without a device (`ASTERUNE_EMULATE_TOUCH`,
  `ASTERUNE_RESOLUTION`, `ASTERUNE_GUI_SCALE=fit:WxH`).
- The protocol is `crates/bridge` (wire, pairing, discovery, the
  device's client and Studio's host); `cargo run -p asterune-bridge --example
  studio_stub -- <place>` is a stand-in Studio for trying a device by hand.

## Scripting

A script tab is Studio's own code editor over one language service, and a
playtest runs under Studio's own Astra debugger.

- The editor (`features/editor/Editor`) owns its text: `EditorBuffer` is the pure model (lines,
  several carets and selections, undo grouping, auto-indent, closing
  brackets and `end`, comment toggling, line moves; its scenarios run in
  `host::buffer_tests`), `CodeView` paints it as an Island (pooled rich
  text lines, a canvas under and over them for the current line, selections,
  matches, squiggles, carets, indent guides and whitespace, a gutter with
  folds and breakpoints, an overview ruler that is also the scrollbar).
  Keys come through the shell's key events with the text they type; the
  editor keeps its own focus, so Studio's shortcuts never fire while it
  types. Every binding is in `catalogs/EditorKeys.astra`. Settings live under
  Settings → Script editor (`script.*` preferences).
- The language service is `crates/luau-lang` (pure Rust): an error
  tolerant parser for all of Astra, a checker (scopes, inference, generics,
  refinements, `setmetatable` classes, `require` across scripts and the
  place's instance tree for `script.Parent.X` and `world.Y`), and the
  editor features: completion, hover, signature help, definition,
  references, rename, highlights, symbols, semantic tokens, folding and
  diagnostics. Studio keeps one `Workspace` in step with the document
  (`src/host/language.rs`, the `lang.*` host methods;
  `shell/Language` over the generated `LanguageHost`); an open tab's text stands in for the saved
  source until it closes. The engine's API arrives as data:
  `crates/game-core/astra-api.json`, typed by
  `crates/scripting/src/scripting/api_dump/signatures.api`, written as
  `engine-api.d.astra` (the same file goes to external editors as
  `.asterune/crates/asterune.d.astra` in the git-sync folder).
- Problems (`features/console/ProblemsPanel`, `ProblemsInspector`) lists what
  the service finds in every script of the place (the engine's core scripts
  aside). Its toolbar toggles each severity (hints, such as unused locals,
  are off until asked for), narrows to the open script, groups by script or
  by rule, and filters by message, rule or script; the view persists in the
  `problems.settings` preference. Beside the list, when the pane is wide
  enough, the inspector shows the chosen problem: the code around it with
  the problem marked (`lang.excerpt`), what the rule means and how to fix
  it, with an example (`catalogs/AstraRules.astra`, one entry per diagnostic
  code). Narrow, the chosen row shows its line of code instead. A row opens
  its script at the problem. The title bar counts errors and warnings only.
  Strict mode (`--!strict`) reports as errors what non-strict mode reports
  as warnings, and adds what only it checks (types, `T?` used unchecked,
  fields added to a table whose type was written).
- The debugger: breakpoints (click the gutter or F9; right-click for a
  condition, a hit count or a log message), stepping (F10 over, F11 into,
  Shift+F11 out, F5 continue, Ctrl+F6 pause; F6 alone steps between
  regions), stopping on errors (never,
  uncaught, all), the call stack of each process (Client, Server, Client
  2…), variables opened a level at a time, watches, a console that
  evaluates Astra in the paused frame, and values on hover while paused.
  The engine side is `asterune_game_core::scripting::debugger`: breakpoints
  patch `LOP_BREAK` into the scripts' bytecode, every thread of a debugged VM
  single-steps with the step callback off until a step or a pause wants it,
  and a pause blocks the process in the VM's callback while it responds to
  Studio over stdin (`{"debugger":{...}}`) and the log pipe
  (`{"debug":{...}}`). Studio's side is `src/host/debugger.rs`
  (`debugger.*`, breakpoints kept by script unique id in the project's
  `.asterune/debugger.json`), the generated `DebuggerHost`,
  `features/debugger/Debugger` and `features/debugger/DebuggerPanel`.
  Ctrl+F5 plays without the debugger (scripts then compile natively).

## Animation

Clips and the graphs that play them share the **Animation** panel, chosen on
its rail (Clip, Graph; `features/animation/AnimationViews`, the choice is
the Animation slice's `view`); rigs have the Rig pane. The **Animate** ribbon tab
(`catalogs/ribbon/AnimateTab.astra`) gathers them: Timeline, New clip and Build
rig; Graph, New graph and Preview; Rig, Add control, Retarget and Live
controls; and the **Animating** layout (View → Layouts), which gives the
Animation panel the strip under the viewport (at its Graph view), Output and
the other bottom panels beside it, and the Rig pane alongside.

The two views lead into each other:

- Graph → Clip. A clip state's clip opens on the timeline: double-click
  the state, or press Edit clip in its inspector (the graph inspector's clip
  list opens any clip the graph holds; right-click selects it instead). It
  binds to the graph's preview rig, and a running preview stops first
  (`animgraph.editClip` → `animation.open(sequence, rig, from)`).
- Clip → Graph. The clip bar's **Plays in** chip names the graph states
  the clip plays in (`plays` in `animation.state`, found by the host from
  each graph's clips and its states' motions, blends included). One goes
  straight there; several open a menu, the state the clip was opened from
  first and checked (where it was opened from is in the Animation slice). In the clip library, a graph's
  group header opens that graph (`animgraph.reveal`).
- One rig at a time. Scrubbing or playing a clip stops a graph preview
  on the same rig; starting a preview stops the clip's playback. While a
  preview runs, the **Graph** tile shows a green dot from the Clip view, and its
  tooltip identifies which rig the graph is driving. Space, `[` and `]`, K and the other timeline
  keys belong to whichever view is on show: on the Graph view Space pauses,
  resumes or starts the preview.

- The engine side is `asterune_game_core::animation`. A rig is a
  `RigLayout` (its Motor6Ds, parents first); everything that mixes animation
  works on a `Pose` (a local transform and a coverage per joint). `graph.rs`
  is the `AnimationGraph` data (parameters, layers with masks, state
  machines whose states play a clip, a 1D or 2D blend or a direct blend, and
  transitions on conditions, exit times and fades); `graph_eval.rs` runs it
  (sync groups, markers, root motion, travel, a debug snapshot); `retarget.rs`
  carries clips between rigs through a `RetargetProfile` (bones paired by
  body part, rest and facing corrections); `controls.rs` solves the rig
  controls (`IKControl`, `LookAtControl`, `FootPlacementControl`,
  `SpringControl`). A script host mixes tracks, graphs, retargeting and
  controls in one pass per rig (`scripting/characters/animation_mix.rs`), so
  the result replicates like any Motor6D.
- The clip editor (the Animation panel's Clip view,
  `features/animation/AnimationPanel`, `features/animation/Animation`)
  keys poses on a timeline. With no clip
  open it is a clip library (`features/animation/AnimationEmpty.astra`): every
  `KeyframeSequence` in the place grouped by the graph or rig that holds it,
  each with its priority, whether it loops, and a strip as long as the clip
  (next to the longest) with a tick per keyframe and a flag per event; a
  filter, New animation, and Build a rig when the place has none. Its
  **Events** lane holds the clip's `KeyframeMarker`s: "+" adds one at the
  playhead, a double-click or the right-click menu names it (common names
  are one press away) and gives it a value, a drag moves it, Delete removes
  the picked one. Scripts hear them
  through `track:GetMarkerReachedSignal(name)` and
  `graph:GetMarkerReachedSignal(name)`.
- The graph editor (the Animation panel's Graph view, `features/animgraph/AnimGraph`
  over the generated `AnimGraphHost`, host `animgraph.*` in
  `src/host/animgraph.rs`) edits an `AnimationGraph`: a toolbar (the
  graph, its layers, problems, the live preview and the camera), a rail of
  parameters (live values while previewing; drag or type to steer the
  preview) and layers, the canvas (drag states, wire from a state's dot,
  Shift-drag to select, right-click to add, double-click to open a blend,
  edit a clip or rename; arrows that lead both ways bow apart, each rule sits on a chip
  placed clear of the others and of the cards, the picked state's arrows
  light up, and a tooltip names whatever is under the pointer) and an
  inspector for whatever is picked: the graph (its clips,
  problems, root motion), a state (motion, playback, speed, sync group,
  color, a note shown on hover, transitions out in the order they are
  tried), a transition
  (conditions, a timing strip of the fade against the clip, interruption),
  a parameter (kind, default, limits, where it is used, how a script sets
  it) or a layer (weight, override or additive, mask by joint). A blend
  opens in the blend editor: a 1D axis with each motion's weight drawn as
  the engine blends it (and the share of each where the cursor crosses), or
  a 2D plot with the strongest motion painted under every point; drag the
  cursor to steer the preview, drag a pin to move a motion. Every edit is one undo
  step (drags coalesce). **Preview** runs the graph on a rig in the viewport,
  rig controls included; the clip editor stands back while it runs.
- The Rig pane (`features/rig/RigPanel`, `features/rig/Rig`, host
  `rig.*`) shows the selected (or pinned) rig: its **Controls** (added from
  presets that find their own chain and target ball: an arm or leg reaching,
  the head looking, feet on the ground, a spring on a tail), **Retarget**
  (make a profile from the body rig or another rig in the place, detect how it faces,
  match rest poses, carry and scale the hips' travel, remap any joint) and
  its **Skeleton** (a tree colored by body region).
- Importing: a rigged glTF brings its animations as `KeyframeSequence`s
  in the rig's `Animations` folder (Import dialog → Import animations),
  resampled into the rig's joint space; a rig whose clips move the root bone
  gets a `RootPart` above it. Play one on another rig with a
  retarget profile.

Playback updates the timeline's playhead, time readout and keyed indicators
through the Animation service's `paint` (a `ScopedPaint` marked by the
slice's time region); it does not reconcile the shell or the static
keys. The pane has its own Island for hover and scrolling. Track rows mount
only around the visible scroll window, and tightly packed key diamonds share
screen columns (selected keys win); selection and hit testing still use every
key. Adjacent spans with the same easing share one rendered span.

The host caches the clip, rig skeleton and layout by document load token,
edit revision and instance id. Edits, undo/redo and changing places invalidate
them; preview frames reuse them. Graph previews also keep retarget bindings
and pose buffers between frames. Key/event and blend-pin drags preview locally
and commit once on release, so pointer motion does not serialize undo snapshots
or regenerate blend fields. Capture and paste write every joint in one atomic
edit, with one snapshot pair and lazy ancestor sampling.

Run the manual large-clip benchmark from `crates/studio`:
`cargo test --lib animation_preview_benchmark -- --ignored --nocapture`.
It compares rebuilt and cached preview sampling, maximum onion skin, and
forced shell redraws versus live painting on the same dense timeline. Timings
are CPU measurements in the test profile, without GPU presentation.

Scripts drive a graph like this:

```lua
local locomotion = character:LoadGraph(character.Locomotion)  -- plays at once
locomotion:Set("Speed", character.WalkSpeed)
locomotion:Fire("Jump")
locomotion:GetLayer("UpperBody"):CrossFade("Wave", 0.2)
locomotion.StateChanged:Connect(function(layer, state, previous) end)
locomotion:GetMarkerReachedSignal("Footstep"):Connect(function(value, layer) end)
```

Tests: `host::animgraph_tests` and `host::animation_tests` here,
`animation::` and `scripting::tests::animation_graphs` in game-core, and the
importer's in `crates/mesh-import`. Captures:
`ASTERUNE_CAPTURE=<dir> cargo test --lib animgraph_capture -- --ignored`
(both panes, a canvas tooltip, the transition and parameter inspectors, the
1D and 2D blend editors, the Rig pane's three views, the Events lane and its
dialog), and
`imported_clip_capture` with `ASTERUNE_GLB=<file>` for an imported clip;
`locomotion_capture` shows the Locomotion template in a roomy window, idle
and live.

## Plugins

Plugins are packages with the editor role (`package.json`, their code in
`editor/`); the author's guide is
[`docs/guides/packages.md`](../../../docs/guides/packages.md). They run in
Studio's own Astra state, as the `Plugin` identity, each with globals of its
own.

- `src/plugins.rs` (+ `plugins/`) finds them (the project's editor
  packages, locked in `asterune.lock`, the user folder, Git packages, linked
  folders), reads their manifests and sources, keeps the user's choices
  and approvals, watches files for hot reload, installs, previews, updates
  and rolls back Git packages (`git.rs`), and
  validates a plugin without running it (`validate.rs`). `src/host/plugins.rs` handles
  `plugins.*` for the editor and `plugins.call` for a running plugin's
  bridge: every bridge method names the permission it needs.
- `plugins/`: `PluginSandbox` compiles a plugin's modules
  against its own environment and runs every call into it on a thread tagged
  as the plugin (`StudioHost.sandbox`); `PluginApi` is the `plugin` object and
  the registry of what it adds; `PluginDocument` is the place as references
  (one per instance id; ids are stable for the whole session — see
  `StudioDocument` — so a reference survives renames, moves, undo and redo),
  change records and edit sessions; `PluginKit` is `@studio/ui`; `PluginDraw`
  records gizmo and tool overlays; `PluginTest` is `@studio/test`, there
  only in a `plugin test` run. `types/` is the API's types, copied into each new
  plugin, and `template/` its starting files.
- `features/plugin/Plugin` starts and stops plugins (a reload
  compiles first and keeps the last working version), hands what they
  register to the ribbon, command bar, dock, Properties, Import/Export, the
  right-click menus and the viewport (gizmos and the one active tool), polls
  the host's change log for plugins that listen, runs jobs, times every call
  into a plugin, and performs what they queue on Studio's next frame. Its
  "Tests" section does what a spec asks, on Studio's thread. The views in `features/plugin/` draw
  their panels (each in a `PluginRoot` of its own), gizmos, notices and the
  plugin cards and forms the Packages window's Studio scope shows
  (`features/packages/PackagesWindow.astra`).
- The kit is the boundary: plugin code gets sealed handles for elements, and
  Studio draws only elements it built itself. Props are copied in with `next`,
  never read through a plugin's metatables. Every callback goes through
  `Sandbox.call`, and objects reach a plugin only as views of its own
  interface. Anything new that takes a plugin's tables must copy them the same
  way.

Tests: `host::plugin_tests` (sandbox, approval, hot reload, edits and
undo, gizmo drags, importers, property editors, the example plugins),
`host::plugin_api_tests` (references, changes, sessions, tools, menus,
jobs, reload recovery, settings, exporters, pins and updates),
`host::plugin_dev_tests` (`plugin test` end to end, Validate),
`plugins::tests` and `plugins::validate::tests`;
`scripting::tests::trust` in game-core covers the identity. Captures:
`ASTERUNE_CAPTURE=<dir> cargo test --lib plugin_capture -- --ignored` (panels,
ribbon, the Packages window's plugin cards and forms), `examples_capture` and
`plugin_dev_tests::dev_tools_capture` (Scatter Brush, Validate). The
example plugins are in `engine/dev/plugins/`.
