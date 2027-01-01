# Profiling performance

Studio's **Profiler** panel records frame-by-frame CPU, GPU, script, memory, and network data from local playtests, dedicated servers, and paired Android devices.

## Recording a session

Open the **Profiler** panel from the **View** or **Test** tab, or press `Ctrl+Alt+P` to toggle recording.

1. Click **Record** before or during a playtest. Every running process (**Client**, **Server**, **Client 2**, or a paired mobile device) appears as its own selectable source in the process menu.
2. Play through the scenario you want to measure. While following live frames, the timeline streams batches every ~100 ms.
3. Click any frame bar in the timeline (or pause recording) to freeze the view and inspect that frame or drag across a range of frames.

Configure the target frame budget (for example, 60 FPS / 16.67 ms or 120 FPS / 8.33 ms), hitch threshold, ring-buffer history size, refresh rate, and **Pause on hitch** from the Profiler settings menu.

## Profiler views

A rail on the left edge of the panel switches between three top-level views:

- **Frames**: Frame-time timeline and per-frame CPU, GPU, script, and counter detail tabs.
- **Systems**: Execution order and timings of scheduled engine and game systems.
- **Entities**: Live inspection of entity archetypes, counts, and system costs in the entity world (see [Entities](entities.md#inspection-and-profiling)).

## Frame detail tabs

When inspecting a frame or selected frame range in the **Frames** view, seven detail tabs break down where time and memory went:

| Tab | What it shows |
| --- | --- |
| **Breakdown** | Aggregated CPU stages and GPU render passes with mean, p95, max, self time, and share of the frame budget. |
| **Frame** | Horizontal timeline of stages, GPU passes, and scopes inside the selected frame. |
| **Call Tree** | Sampled Astra call stacks in **Top-Down** or **Bottom-Up** order. Engine core scripts group under a single `Core scripts` root. |
| **Flame** | Interactive flame graph of sampled script call stacks across the selection. |
| **Scripts** | Per-script CPU time and the hottest individual source lines. Click a line to open it in the code editor. |
| **Scopes** | Named timing regions recorded with `debug.profilebegin` and `debug.profileend`. |
| **Counters** | Per-frame counts for instances, parts, draw calls, triangles, memory categories, and network traffic. |

### Instrumenting Astra scripts

The profiler's Astra sampler periodically walks the VM stack (default interval `250 µs`, configurable from `50` to `20,000 µs`). To measure specific code regions with exact boundaries, wrap them in profiler scopes:

```luau
debug.profilebegin("AI.UpdatePatrol")
updatePatrolRoutes(dt)
debug.profileend()
```

Keep `debug.profilebegin` and `debug.profileend` balanced along every return path. Scopes appear in both the **Frame** timeline and the **Scopes** tab.

## Comparing, saving, and exporting captures

- **Compare**: Choose **Compare** from the process menu to diff the current recording against another running process or a saved capture. Stat tiles, **Breakdown**, and **Scripts** display per-frame deltas.
- **Save and open (`.asprof`)**: Save a recording to the project's `profiles/` folder (compressed `.asprof` format) and reopen it later without launching a playtest.
- **Export Chrome Trace**: Export a recording as Chrome Trace JSON to inspect in [Perfetto](https://ui.perfetto.dev/) or Chrome DevTools.

## Runtime overlays and `Stats` service

For lightweight live checks without recording a full capture, toggle in-game stat overlays from **Test → Dev Tools**, the `F8` panel, or the `F9` console (`stat <name>`):

| Overlay | Metrics |
| --- | --- |
| `stat fps` | Current frame rate and frame time. |
| `stat unit` | Frame, game (CPU), draw, GPU, and wait times (average and worst over 1 second), memory, draw calls, and resolution. |
| `stat unitgraph` | Rolling graph of `unit` timings against the frame budget. |
| `stat gpu` | Per-pass GPU timings. |
| `stat game` | CPU simulation stage timings. |
| `stat scene` | Instance, mesh, and triangle counts. |
| `stat memory` | Memory breakdown by engine category. |
| `stat net` | Replication bandwidth, packet rates, and latency. |
| `stat none` | Hides all stat overlays. |

From Astra scripts, read memory and performance figures through the `Stats` service (`game:GetService("Stats")`):

```luau
local Stats = game:GetService("Stats")
print("Total MB:", Stats:GetTotalMemoryUsageMb())
print("Textures MB:", Stats:GetMemoryUsageMb("Textures"))
local report = Stats:Report()
```

## Profiling via MCP

Connected AI agents can start captures, inspect frame summaries, and read hotspots through Studio's `profile` MCP tool (see [Studio MCP](studio-mcp.md)).
