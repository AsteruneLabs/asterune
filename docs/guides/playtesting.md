# Playtesting in Studio

**Play** runs your game in the Studio viewport or in standalone windows. In the viewport, you can pause, step through frames, and inspect live state. Configure both options from the **Run** button menu or **Settings → Playtesting → Where games play**:

| Setting | Default | Behavior |
| --- | --- | --- |
| Play in the viewport (`playtest.inViewport`) | on | Local clients render into Studio's 3D viewport. When off, each client opens its own window. |
| Pause and inspect (`playtest.inspect`) | on | Enables pausing, frame stepping, and live state snapshots for Live mode. |

## In the viewport

The running game fills the viewport. Launching Play from a script tab starts the game at the viewport's last dimensions and brings the **World** tab to the front. A transport bar docks beneath the viewport so nothing overlaps game UI. The bar has three sections:

- Left: Status pill (green **Playing**, amber **Paused**, gray **Starting**), client selector (shown when multiple clients are running), received frame rate, and keyboard focus indicator.
- Center: Pause/Resume, Step, and simulation speed. While paused, **Resume** is highlighted. Any speed other than `1×` displays in amber.
- Right: **Live** (opens the running world in Explorer and Inspector) and **Stop**.

The bar omits frame counters and elapsed world time (use the profiler to inspect timing over time). A paused viewport displays a thin amber border around the frame. Until the first frame arrives, the viewport displays a starting state. As the viewport narrows, the bar collapses: below ~660 px the frame rate and button labels hide; below ~460 px only the status dot remains.

- Click inside the viewport to send keyboard and mouse input to the game. Press **Shift+Esc** or click elsewhere in Studio to return focus to Studio. While the game holds focus, Studio reserves only **F5**, **F6**, **F10**, and **F11**.
- When the game locks or captures the cursor (right-drag camera, first-person look, locked mouse), Studio captures its cursor and forwards relative mouse motion.
- The game renders at the exact pixel dimensions of the viewport and resizes dynamically as docked panels move, with 1:1 pixel mapping and no resampling. Game UI uses the native window scale factor independently of Studio's UI zoom level.
- With multiple clients, the client menu selects which client is displayed. Input, pause, step, and Live mode target the active client. Exiting a client removes it from the menu and switches to another running client.
- On restart-on-edit, the restarted game preserves the viewport size, keyboard focus, and Live mode state.
- Device emulation (**Settings → Playtesting**) and VR-only projects always run in standalone windows regardless of `playtest.inViewport` so headsets render natively and mobile emulators preserve device aspect ratio and UI scale.
- Viewports exceeding 4094 pixels on either axis, or larger than 3840×2160 total, render at a scaled-down resolution preserving aspect ratio and stretch to fit.

Each client runs in a separate OS process, so a crash or hang never brings down Studio. The displayed client renders at your monitor's refresh rate (or lower if capped by game settings), paced to finish just before Studio presents it. Background clients (unselected clients, hidden World tab, or occluded window) throttle to 20 FPS to leave GPU headroom for the active view. Embedding adds a few milliseconds of latency compared to a standalone window (see [Performance](#performance)); disable **Play in the viewport** when tuning input latency.

## Performance

While a game covers the viewport, Studio executes only its UI passes and frame uploads; editor world rendering passes are skipped. Embedded frames pass through Studio's swap chain (which queues one frame during playtest), adding roughly one refresh interval of latency compared to a standalone window. Disable **Play in the viewport** when tuning raw input latency.

### Texture memory

Studio and playtests store part textures block-compressed (BC7), matching exported builds at a quarter of uncompressed PNG/JPEG GPU memory. On first load, a texture is compressed with a fast encoder for immediate display. A background thread then re-encodes it at higher quality into `texture-blocks` inside the player cache (4 GB LRU cap), and subsequent runs load the cached blocks directly without decoding the source image.

- Textures smaller than 256×256 texels, textures whose dimensions are not multiples of 4, and UI, decal, and sky textures remain uncompressed.
- Rust development builds (`asterune build`, Play, and debug player exports) include the encoder and share the cache. Release exports omit the encoder and ship pre-compressed textures.
- GPUs without block-compression support and Studio in a browser load uncompressed textures.

Because the game runs in its own process, its GPU resources exist alongside Studio's editor scene. While a game covers the viewport, Studio downsizes its own editor part textures to 256 px wide and releases the full-resolution textures, reloading them when Play stops (switching each part back once all of its textures finish loading). When playing in a standalone window, Studio retains full-resolution textures because the editor scene remains visible.

## Pausing and stepping

| Key | Bar control | Behavior |
| --- | --- | --- |
| **F6** | **Pause** / **Resume** | Pauses scripts, physics, animation, and tweens while holding the last rendered frame. Right-drag orbits the camera around the scene and the scroll wheel zooms; resuming blends back to the game camera. Keyboard, mouse clicks, and text input do not reach game scripts or UI while paused. |
| **F10** | **Step** | Advances exactly one simulation frame (`1/60` s), then pauses again. |
| **F5** | — | Resumes a paused simulation. |
| — | **Speed** | Scales simulation speed to `0.25×`, `0.5×`, `1×`, `2×`, or `4×` real time. |

When the script debugger is halted at a breakpoint, **F6** and **F10** control debugger stepping instead. To analyze frame times, hitches, and per-frame activity over time, record a capture with the profiler.

When resuming from pause, Studio synthesizes release events for any keys, mouse buttons, or touches that were released while paused so inputs never get stuck. Pointer motion during pause is withheld until resume, at which point the current pointer position is delivered. At `2×` and `4×` speed, physics runs additional substeps per frame to stay synchronized with the world clock. Dedicated servers cannot be paused (clients would time out); pause and step act only on clients.

## Live mode

While a game is running, the Explorer displays a **Scene · Live** toggle above its search bar. **Live** inspects the running world from its latest snapshot: Explorer lists live instances and Inspector shows the selected instance's path and properties. Both panels display a border and status badge matching the state pill (green for playing, amber for paused) that flashes whenever a fresh snapshot arrives, distinguishing live state from the saved scene. Switch back to **Scene** to make persistent edits (with Restart on edit enabled, saving a modified script restarts the playtest).

Live mode activates automatically when an inspectable playtest starts and remembers the last toggle state; the transport bar's **Live** button toggles it as well. While paused, Live mode reflects the exact frame on screen. While running, snapshots refresh at 4 Hz whenever Explorer or Inspector is visible (throttling down for very large worlds). Snapshot decoding runs on a background thread so large worlds do not stall viewport frames. Search covers the entire live hierarchy, including collapsed nodes, and returns up to 500 matches. Modeling tools and the rest of the Inspector stack continue operating on the saved scene.

Edits made in Live mode pass through standard editor validation, apply directly to the running process's properties and component fields, and reflect in the next snapshot. Live edits are never saved back to the scene file. Active text fields keep your in-progress input while snapshots arrive. Because instance IDs are process-local, switching clients, exiting a client, or restarting Play clears the Live selection and rejects stale edits targeting the previous process. Dragging scene references from the saved Explorer and running **New variant** are likewise disallowed in Live mode.

### Movement debugger

Selecting an Object with a `Movement` component in Live mode adds a **Movement** section to the Inspector showing its current movement mode (and whether this client predicts it), input intent, speed and velocity, ground contact, layered moves and goal, recent mode transitions with causes (`landed`, `jumped`, `entered water`, etc.), and a bar graph of prediction correction magnitudes. While selected, the viewport overlays the Object's collision box, ground normal, velocity vector, and active path. No trace overhead is incurred when no `Movement` Object is selected.

### Camera debugger

Selecting the Camera or any Object with a `CameraRig` in Live mode adds a **Camera** section to the Inspector showing the active camera brain:

- The active rig, any in-progress blend (source rig and progress), and active impulse shake magnitudes.
- All rigs ordered by priority (marking inactive rigs and rigs on other channels), each with a **Solo** toggle that forces that rig active regardless of priority or enabled state until toggled off.
- A 10-second timeline strip sampled at 0.1 s intervals, colored by active rig, with bar height showing shake amplitude and muted bars indicating blends.

While paused, drag across the timeline strip to scrub the camera view and inspect past brain states; click **Now** to return to the current frame. Recording only runs while the Camera or a `CameraRig` is selected.

In edit mode, selecting a `CameraRig` shows an inset preview with rule-of-thirds and safe-frame guides in the corner of the viewport. **Pilot** attaches the editor viewport to the rig so moving the camera moves the rig as a single undo step.

## MCP tools

The Studio MCP tool `inspect_game` exposes playtest control and live inspection to agents:

| Action | Behavior |
| --- | --- |
| `state` | Reports each process's clock: simulated frames, world time, paused state, and speed. |
| `pause`, `resume`, `step` (`frames`), `speed` (`value`) | Controls simulation execution and speed. |
| `tree` (`open`), `get` (`id`), `set` (`id`, `name`, `value`) | Queries and mutates the live world from a fresh snapshot. `set` accepts a property name, component field (`component:Name.field`), attribute (`attribute:Name`; `null` removes it), or `Tags` (full tag list). |

Each action targets a single client specified by `process` (defaulting to the first client). `tree` and `get` fail if no fresh snapshot arrives within three seconds, and abort early if the process exits.

See [Studio MCP](studio-mcp.md) and [Profiling performance](profiler.md).

## Player View

**Camera → Player View** on the viewport view bar (or the `viewport.playerView` command) renders the editing viewport as players will see it. It hides the grid, icons, selection highlights, and transform gizmos (hidden handles ignore drags) and applies the scene camera's field of view (clamped identically to runtime) and view distance. Editor frame preparation matches runtime rendering:

- Sun shadow cascades are computed from the camera.
- Classic look uses the light grid for local lights and sun shadows.
- The scene's color-grading lookup table is applied.
- Particles (`ParticleEmitter`, `Fire`, `Smoke`, `Sparkles`, explosions) run the runtime simulation and animate continuously in the viewport.
- Lights render with their cookies and IES profiles.

Two intentional differences remain: outside Player View, the free editor camera keeps a longer view distance so large scenes stay visible; and runtime-spawned objects (such as player characters from `@asterune/character` or script-created instances) appear only during play.
