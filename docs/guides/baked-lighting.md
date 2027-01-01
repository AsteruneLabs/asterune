# Baked lighting

Three components store precomputed lighting data so indirect light and reflections do not need to be evaluated from scratch every frame:

- `LightProbeVolume`: Fills its Object's bounding box with a 3D grid of irradiance and visibility probes. Surfaces, water, particles, and fog inside the volume sample indirect light from surrounding probes.
- `ReflectionProbe` (with `UpdateMode = Baked`, the default): Stores a pre-captured cubemap of its surroundings for glossy reflections inside its Object's bounding box.
- `Lightmaps` (on `Environment`): Stores per-surface bounce lighting in atlas textures for static opaque `Object`s (see [Lightmaps](#lightmaps)).

Bake outputs are stored as separate project assets in `assets/BakedLighting/<scene>/<hash>.astbake` (asset kind `BakedLighting`) and referenced by the component's `BakedLighting` property. Keeping bakes outside the scene file keeps scenes small, avoids sending bake data over the network (clients and servers read from project assets), and ensures exports package only the bake files referenced by the scene.

## Baking in Studio

Insert a `LightProbeVolume` or `ReflectionProbe` from the **Model** tab's **Lighting** group and resize it to fit the space. From the ribbon:

- **Bake**: Bakes all unbaked or stale lighting targets. Clicking **Bake** while a bake is running cancels it.
- **Options**: Bake everything, the current selection, or only stale targets; choose **Production** quality (full resolution, for shipping) or **Preview** quality (faster, lower resolution, for iteration); toggle **Auto Bake**; or clear selected bakes. When **Auto Bake** is enabled, stale probes (and then stale lightmaps) automatically rebake at Preview quality after the scene has been idle for 2 seconds.

Baking runs as a background task visible in the **Tasks** chip (where it can also be canceled). The viewport processes probes in slices between frames, capturing as many as possible while keeping editor responsiveness near 30 FPS, so probes illuminate progressively as they complete. When the bake finishes, Studio writes the `.astbake` files and updates component references as a single undoable edit (`"Bake Lighting"`). Saving the scene removes unreferenced bake files for that scene, except files generated during the current session (preserved for undo).

In the Inspector, the **Baked Lighting** section displays bake status (`Baked · Production · 1,240 probes · 1.4 MB`, `Stale: lighting changed`, or `Not baked`), a **Bake** button, the asset path, and a **Clear** button. Stale or unbaked volumes also display a badge on their viewport marker.

Selecting a `LightProbeVolume` visualizes its blend box and renders each probe as a sphere showing its baked irradiance (red spheres indicate probes disabled because they remain trapped inside geometry). Selecting a `ReflectionProbe` renders a mirror sphere. Use the **View** tab's **Render view** modes to inspect lighting in isolation: *Indirect light*, *Probe volume light*, *Probe sky share*, and *Reflection probes* (uncovered regions appear dim purple).

### Staleness

Each `.astbake` file stores a hash of its inputs: the volume's bounds and properties, bake quality, `Environment` properties, and all drawn `Object`s (`Geometry` and `Renderable`), lights, and terrain within range. Studio compares this hash against the live scene and marks the bake stale when inputs diverge.

Stale bakes remain visible until rebaked, unless the volume's grid dimensions (size or probe spacing) changed, in which case the old bake no longer matches the grid and is hidden.

### Headless baking

You can bake lighting from the command line without opening the Studio UI:

```sh
asterune-studio bake <project> [--scene <key>] \
  [--quality preview|production] [--stale] [--timeout <seconds>]
```

This runs the same baking pipeline as the Studio ribbon for all probe volumes and `Baked` reflection probes, then saves the scene. Pass `--stale` to rebake only out-of-date targets (exiting with no changes if everything is current). Headless baking requires a GPU; if the built-in material library is not beside the executable, set `ASTERUNE_MATERIAL_LIBRARY` (otherwise materials bake with flat base colors). Without an interactive viewport to keep at 30 FPS, headless baking runs in longer GPU slices at full throughput.

### Bake cost and capture order

On a desktop GPU at Production quality, each probe takes roughly 0.25 ms (8 probe faces render per pass using indirect-batched static geometry), and slightly less at Preview quality. A volume requires `probe_count × Bounces` captures, plus one extra capture for each probe relocated out of geometry during the first pass. Probes disabled inside geometry are skipped on subsequent bounces. A typical multi-room scene with 9 probe volumes and reflection probes across 5 lighting scenarios bakes headlessly at Production quality in about 12 seconds.

Volumes bake coarse-to-fine: lowest `Priority` and largest bounds first, followed by higher-priority or smaller nested volumes so inner volumes capture the already-baked surrounding bounce light. A target never reads other pending targets from the same bake pass or its own previous bake, keeping repeated bakes deterministic.

## Probe sampling

Probes sit at grid cell corners: `round(Size / ProbeSpacing) + 1` along each axis, clamped between 2 and 64 per axis and at most 32,768 probes per volume (effective spacing widens automatically if needed). Each probe stores an 8×8 octahedral irradiance tile and a 10×10 distance tile.

At shading time, a point blends its 8 surrounding probes weighted by trilinear position, front-facing orientation, and visibility derived from each probe's distance map. The visibility test prevents light leaks through walls thinner than the probe spacing. Outside the volume box within `BlendDistance`, a volume contributes only to points visible to its probes; the exterior face of a wall on the volume boundary is occluded from interior probes and keeps the exterior lighting instead (falling off within half a probe spacing outside the box).

During the first bake pass, probes stuck inside or pressed against geometry are offset up to 45% of a cell to find clear space and then re-captured. Probes that cannot clear geometry are disabled. Boundary probes are only ever nudged inward, so a volume fitted flush against room walls keeps all probes inside the room.

When `SkyOcclusion` is enabled (the default), the open-sky contribution is stored separately from bounced light and relit dynamically by the current sky, allowing time-of-day changes inside baked exteriors. Areas occluded from the sky fall back to `Environment.Ambient`.

| Property | Description |
| --- | --- |
| Object `Geometry.Size` & transform | Bounding box filled by the probe grid. |
| `ProbeSpacing` | Distance between probes in meters (minimum `0.14`). Smaller values capture tighter rooms and furniture, but probe count scales cubically. |
| `BlendDistance` | Fade-out distance outside the volume box. |
| `Intensity` | Multiplier applied to baked indirect light. |
| `Bounces` | Number of indirect light bounces (`1` to `4`). |
| `NormalBias`, `ViewBias` | Sample offset along the surface normal and toward the camera. Higher values reduce light leaks at thin walls; excessive values detach lighting from surfaces. |
| `SkyOcclusion` | Separates sky visibility so live sky lighting updates dynamically. |
| `Priority` | Overlap precedence: higher `Priority` wins; ties go to the smaller volume. |
| `BakedLighting` | Asset path (`asset://BakedLighting/...`), assigned by Studio. |

`ReflectionProbe` provides `ProjectionSize` and `ProjectionOffset` (box-projection bounds in local space; zero size uses the probe's own box), `Priority`, and `UpdateMode`: `Baked` (from `.astbake`), `Once` (captured live on first draw), `OnChange`, and `Always`. Glossy reflections inside a `LightProbeVolume` are scaled by the local probe irradiance so reflections captured in a bright area do not glow in dark corners.

## Lighting scenarios

A `LightingScenario` groups lights that switch or dim together. Parent lamp `Object`s under a `LightingScenario` to include them. Its lights scale by `Brightness` when `Enabled` is true and `0` when false, transitioning over `FadeTime` seconds. Lights outside any scenario remain active at all times. Multiple `LightingScenario` instances with the same name are treated as one scenario. A scenario can also carry its own `Sky`, `Atmosphere`, and `Clouds` overrides while active (see [Environments, Volumes, and Cameras](composition.md#environments-volumes-and-cameras)); baking always uses `Environment`'s base sky.

During baking, each scenario's contribution is isolated:

1. A base pass bakes with all scenarios disabled.
2. For each scenario whose lights reach a volume or reflection probe, an additional pass bakes with that scenario enabled.
3. For probe volumes, scenario passes reuse the base probe positions and re-capture only probes within `2 × Range` of a scenario light (covering direct reach plus one bounce radius). Probes outside that radius receive a zero delta, keeping localized scenarios cheap inside large volumes.

Because light is additive, each scenario stores `scenario_pass - base_pass`. At runtime, the renderer sums the base lighting plus each active scenario's delta multiplied by its current weight. Toggling room lights, triggering a red alarm, or simulating a power outage updates bounce lighting in real time with no rebake, and any number of scenarios can be active simultaneously.

```luau
local lamps = world.House.Lamps   -- LightingScenario
lamps.Enabled = false             -- fades out both direct light and baked bounce
lamps.Brightness = 0.3            -- dim to 30% (range 0 to 16)
lamps.FadeTime = 2                -- transition over 2 seconds
```

`GetIndirectLight` evaluates each scenario at its target weight. Scenarios only control lights; emissive `Glow` Objects inside a scenario remain lit and are baked into the base pass. Moving a light into or out of a scenario marks affected bakes stale, whereas changing `Enabled` or `Brightness` does not. The Inspector displays the baked scenario count (`Baked · Production · 1,240 probes · 2 scenarios · 1.6 MB`), and each scenario adds one irradiance map per probe (or one cubemap) to the `.astbake` file.

While a bake is running, all volumes and probes temporarily render their base pass so neighboring volumes do not leak one scenario's light into another.

## In a running game

At runtime, any `LightProbeVolume` without a bake file bakes automatically at Preview quality shortly after startup (and an unbaked `Baked` `ReflectionProbe` captures live once). Runtime baking runs in frame slices targeting roughly 20 ms per frame.

From Astra:

```luau
local volume = world.Hall:GetComponent(LightProbeVolume)
print(volume.BakeState)        -- Enum.BakeState: NotBaked, Baking, Baked, or Stale
volume.BakeCompleted:Connect(function()
	print("rebaked")
end)
volume:Bake()                  -- rebake immediately at Production quality

-- Sample baked indirect light at a world point (available on client and server)
-- for gameplay systems such as stealth meters or sprite tinting.
local light = (world.Environment or Instance.new("Environment", world)):GetIndirectLight(position, Vector3.yAxis)
```

Calling `Bake()` from a server script triggers a rebake on every connected client rendering the scene. `GetIndirectLight` samples the same `.astbake` files on the CPU and returns `Environment.OutdoorAmbient` for points outside all volumes.

## Lightmaps

Because probe grids are spaced a meter or more apart, high-frequency shadows and bounce details (dark corners, underside bounce beneath shelves) blur out. Lightmaps store indirect light directly on static surfaces.

Add a `Lightmaps` component to `Environment` and run **Bake → Bake Lightmaps** (`lighting.bakeLightmaps`, or the MCP `bake` tool's `lightmaps` action). Lightmap baking runs as a background CPU task and includes every `Object` that:

- Is static (no `RigidBody`, or a kinematic `RigidBody` not driven by a rig).
- Is visible and opaque (`Transparency == 0`).
- Has bakeable geometry: a primitive (each bar of a `Truss` receives its own texels), an embedded scene mesh (imported model meshes), or a model file referenced by `Geometry.Asset` (loaded at bake start with its `MeshOffset` and `MeshScale`).
- Has `Renderable.LightmapScale > 0` (defaults to `1`; `2` doubles texels per meter, `0` falls back to probes).

Other static opaque Objects still cast shadows and bounce light during the bake. Dynamic Objects, characters, and particles continue sampling light probe volumes and dynamic GI.

| `Lightmaps` property | Description (default) |
| --- | --- |
| `TexelsPerMetre` | Base texels per meter of surface before per-Object `LightmapScale` (`4`). |
| `MaxAtlasSize` | Width and height of each atlas page in texels (`1024`). Supports up to 64 pages. |
| `Padding` | Clear texel margin around each UV chart to prevent bleed during filtering (`2`). |
| `MaxCharts` | Maximum charts allowed per Object; Objects exceeding this limit fall back to probes (`256`). |
| `Bounces` | Indirect light bounces (`1` to `4`, default `2`). |
| `Samples` | Rays per texel per bounce at Production quality; Preview casts one quarter (`128`). |
| `BakedLighting` | Asset path to the generated `.astbake` file. |

### Charting and packing

Meshes with authored lightmap UVs (the Lightmap channel in [UV editing](editor-tools.md#uv-editing)) keep their UVs scaled to the target texel density. All other `Object`s are partitioned into charts of connected triangles facing within 45° of each other and flattened along each chart's mean normal. If an `Object` exceeds a single atlas page at target density, its density scales down to fit. All charts belonging to an `Object` pack onto the same page.

### Shading

Each lightmap texel stores the same quantities as a probe: incoming bounce light from scene surfaces (lit by the sun, local lights, baked sky, and prior bounces) and open-sky visibility. At runtime, open-sky visibility is relit by the live sky, so changing time of day does not require a rebake. Direct lighting is never baked and continues to use real-time shadows. On lightmapped `Object`s, the lightmap replaces diffuse indirect light from probe volumes and dynamic GI, while specular reflections still come from reflection probes and SSR. Under flat-ambient lighting styles, lightmaps modulate ambient light using the same split (bounce light, ambient scaled by open sky, and `Ambient` in occluded areas).

Bounce emitter surfaces match real-time lighting: spot and point lights apply their `Texture` and `IesProfile`, and `SurfaceLight` / `AreaLight` rectangles emit across their full area (with blurred area-light textures and 9-point area shadows). Image-based skies (`Sky.SkyboxHdr` or 6-face cubemaps) light surfaces directionally multiplied by `EnvironmentDiffuseScale`; procedural skies contribute uniform `OutdoorAmbient`. Changing the sky image marks lightmaps stale; changing time of day does not.

Lightmapped `Object`s render with the UV-charted mesh produced by the bake. Static primitives remain inside the static batch (as dedicated draw calls), keeping draw cost close to unbaked levels.

### Lightmap staleness and inspection

Lightmaps hash the scene's static geometry, lights, `Environment` settings, `Lightmaps` configuration, bake quality, and per-Object texel densities. Editing geometry, transforms, or lights marks lightmaps stale while keeping them visible. Stale lightmaps are included in the ribbon's **Bake** action alongside stale probes, and undoing back to the baked state clears the stale flag. An `Object` whose shape or scale changed renders without its lightmap until rebaked. Check status programmatically with `lighting.lightmapStatus`, the MCP `bake` tool's `lightmapStatus` action, or the `lightmaps` field of `lighting.status`. When **Auto Bake** is on, stale lightmaps rebake at Preview quality after 2 seconds of idle time (reset on each edit); never-baked lightmaps wait for an explicit **Bake Lightmaps** command because an initial bake can take longer.

Choose **Bake → View Lightmaps** to inspect every atlas page in the 2D view (`generated://lightmaps/<page>`, where the alpha channel holds open-sky visibility). Enable the viewport's **Lightmap density** mode to visualize texel density as a checkerboard (blue indicates no lightmap), and check **Mesh stats** for a selected `Object`'s lightmap resolution.

## Bake quality

- Fit `LightProbeVolume` bounds closely to playable spaces (rooms, corridors, courtyards). Overlapping volumes are supported and resolved by `Priority`, then smaller volume size.
- Use walls at least 0.28 m thick to prevent baked light leaks. Probes detect occlusion only when solid geometry separates them from the shaded point. Direct light shadow maps work with much thinner walls.
- Set local light `Range` realistically: a light whose range extends outside a room illuminates exterior surfaces, and that bounce light naturally re-enters through doors and windows.
- During a fresh progressive bake, uncaptured probes remain unlit until their slice finishes, so early frames appear patchy before settling.
