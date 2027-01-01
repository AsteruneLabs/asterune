# Script editor, debugger, and console

Studio includes an integrated code editor for Astra scripts, Rust game crates, and WGSL shaders, paired with a multi-process debugger, an in-game developer console, and a built-in test runner.

## Code editor

Opening any script (`Script`, `ModuleScript`, `ComponentDefinition`, `SurfaceShader`, `ParticleOperator`, `ShaderEffect`, or a Rust `.rs` file) opens a tab in the central document area.

The Astra language service analyzes your entire project, including open unsaved tabs, `require` paths, built-in engine packages, and the scene instance hierarchy (`script.Parent`, `world.Part`). For Rust projects, Studio integrates `rust-analyzer` and background Cargo checks per target role (`offline`, `client`, `server`) once the project is trusted.

### Navigation and editing

- **Intelligence**: Autocomplete (`Ctrl+Space`), parameter signature help (`Ctrl+Shift+Space`), hover documentation (`Ctrl+I`), inline type and argument inlay hints, Go to Definition (`F12`), Find References (`Shift+F12`), Rename Symbol (`F2`), and Symbol Outline (`Ctrl+Shift+O`).
- **Formatting and fixes**: Apply Quick Fixes (`Ctrl+.`), Format Document (`Shift+Alt+F`), Organize Imports (`Shift+Alt+O`), and fold/unfold blocks (`Ctrl+Shift+[` / `Ctrl+Shift+]`).
- **Multi-cursor and lines**: Add Next Occurrence (`Ctrl+D`), Select All Occurrences (`Ctrl+Shift+L`), Add Caret Above/Below (`Ctrl+Alt+Up` / `Down`), Move Lines (`Alt+Up` / `Down`), Copy Lines (`Shift+Alt+Up` / `Down`), Delete Line (`Ctrl+Shift+K`), and Toggle Comment (`Ctrl+/`).
- **Search and zoom**: Find (`Ctrl+F`), Replace (`Ctrl+H`), Next/Previous Match (`F3` / `Shift+F3`), and editor font zoom (`Ctrl+=` / `Ctrl+-` / `Ctrl+0`).
- **Keyboard accessibility**: Press `Ctrl+M` to toggle whether `Tab` indents code or moves keyboard focus out of the editor. `F6` always cycles focus between Studio regions.

Configure font size, line numbers, minimap, indent guides, word wrap, auto-closing brackets, and whitespace rendering under **Settings → Script Editor**.

### Problems panel

The **Problems** panel lists errors, warnings, and hints across every script in the scene (along with broken instance/asset references). Use the toolbar to filter by severity, restrict to the open script, group by script or rule, or search by message and rule code.

Selecting a problem shows the surrounding code, an explanation of the rule, and available quick fixes in the Inspector (or inline when narrow). Jump between diagnostics with `F8` and `Shift+F8`.

Adding `--!strict` at the top of an Astra script promotes type warnings to errors and enables strict checks for unchecked optional values (`T?`) and undeclared table fields.

### WGSL shaders

`SurfaceShader`, `ParticleOperator`, and `ShaderEffect` instances open in the same code editor with WGSL syntax highlighting and `//` comment toggling. Compile status and shader errors appear in the instance's Inspector and in **Problems**.

## Debugger

Press `F5` to launch a playtest with the debugger attached, or `Ctrl+F5` to run without the debugger (which compiles Astra scripts with native code generation for maximum frame rate).

### Breakpoints

Click the gutter beside a line number or press `F9` to toggle a breakpoint (`Ctrl+Shift+F9` clears all breakpoints). Breakpoints persist per project in `.asterune/debugger.json` keyed by stable script ID, so moving or renaming a script preserves them.

Right-click a breakpoint in the gutter or open the **Breakpoints** tab in the **Debugger** panel to configure:

- **Condition**: Pause only when an Astra expression evaluates to truthy in that frame.
- **Hit count**: Pause after the line executes a specified number of times.
- **Logpoint**: Print a message to **Output** without pausing execution.
- **Enabled**: Disable a breakpoint temporarily without deleting it.

Under **Exception Breakpoints**, choose whether to break on **Uncaught errors** (default), **All errors**, or **Never**.

### Stepping and inspection

| Shortcut | Action |
| --- | --- |
| `F5` | Start Play / Continue when paused |
| `Alt+F5` | Play from Camera |
| `Ctrl+F5` | Play without debugger |
| `Shift+F5` | Stop playtest |
| `Ctrl+F6` | Pause running script execution |
| `F10` | Step Over |
| `F11` | Step Into (while paused) |
| `Shift+F11` | Step Out |

When a process pauses, the **Debugger** panel displays:

- **Process selector**: Switch between Client, Server, and additional clients in multiplayer playtests.
- **Call Stack**: Click any frame to inspect its source line and local scope.
- **Variables**: Inspect locals, upvalues, and globals, expanding tables lazily on demand.
- **Watch**: Track custom expressions across steps and breakpoints.
- **Debug Console**: Evaluate arbitrary Astra expressions in the currently selected stack frame.

Hovering any identifier in the open script editor while paused shows its live value in a tooltip.

## In-game developer console

Press `F9` inside any playtest (or exported build where console access is enabled) to toggle the developer console. It shows live `print`, `warn`, and error messages from the `Log` service; clicking a script path in a Studio playtest opens that file and line in the code editor.

In Astra games, the bottom prompt evaluates single-line or multi-line Astra code (`Enter` runs, `Shift+Enter` inserts a newline, `Tab` autocompletes, `Up`/`Down` walks history). In multiplayer sessions, a target selector switches evaluation between **Client** and **Server**.

Built-in console commands:

| Command | Behavior |
| --- | --- |
| `help` | Lists available commands and shortcuts. |
| `clear` | Clears the visible log buffer. |
| `watch <expr>` | Polls an Astra expression every 0.25 s and displays its live value. |
| `unwatch [n\|all]` | Stops watching one entry or all entries. |
| `history` | Prints recent console commands. |
| `stat <name>` | Toggles on-screen performance overlays (`fps`, `unit`, `unitgraph`, `gpu`, `game`, `scene`, `memory`, `net`, or `none`). |
| `viewmode <n\|name>` | Switches the runtime debug render view (for example, `0` lit, `1` cascades, `3` normals, `4` albedo, `5` lighting, `7` roughness, `10` motion). |

Press `F8` during a playtest to open a compact toggle panel for `stat` overlays and `viewmode` views without typing commands.

Configure console access for exported builds under **Project Settings → App** (`console` in `asterune.json`): **Log only** (default), **Full** (log plus Astra prompt), or **Off**. Rust games built without the Astra VM display a log-only console.

## Automated testing

Write scripted gameplay and UI tests using `*.spec.astra` files or the `Tests` service (`game:GetService("Tests")`) and run them from the terminal with `asterune test` (see [The `asterune` CLI](cli.md)).

`Tests` records pass/fail assertions and provides `Tests.Input` (`TestInput`) to drive synthetic keyboard, mouse, and touch events:

```luau
local Tests = game:GetService("Tests")

Tests.Input:Press(Enum.KeyCode.W)
task.wait(0.5)
Tests.Input:Release(Enum.KeyCode.W)

Tests:Check(playerRoot.Position.Z < -1, "character moved forward")
local summary = Tests:Finish()
print(summary.Checks, summary.Failures)
```

Key members of `Tests`:

- `Tests:Check(ok, description)`: Records a passing or failing check and fires `Tests.Checked(ok, description)`.
- `Tests:Fail(description)`: Records an explicit failure.
- `Tests:Finish()` / `Tests:Summary()`: Returns `{ Checks, Failures, Finished, Passed, Failed }` and fires `Tests.Finished(summary)`.
- `Tests.Input`: Supports `Press(key)`, `Release(key)`, `Tap(key)`, `ReleaseAll()`, `Type(text)`, `Move(pos, delta?)`, `MouseDown(btn?)`, `MouseUp(btn?)`, `Click(btn?)`, `Scroll(amount)`, and `KeysDown`.

In Rust projects, Studio also exposes a **Tests** panel that discovers and runs Cargo unit and integration tests directly from the workspace.
