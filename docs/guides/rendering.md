# Customizing the renderer

Project files can override any built-in WGSL shader. Rust games can also add, replace, or remove render passes in the frame graph without engine changes.

For standard scene appearance (sky, fog, exposure, tonemapping, post-processing, and spatial blending), use `Environment` and `Volume` components (see [Environments, Volumes, and Cameras](composition.md#environments-volumes-and-cameras)). Rendering quality is controlled by the player's `Graphics` setting.

## Built-in shaders

Every built-in WGSL shader has a stable URI ID corresponding to its path without the file extension, such as `builtin://lighting`, `builtin://materials/wood`, and `builtin://post/tonemap`.

Manage overrides with the CLI:

```sh
asterune shaders list                    # list all shader IDs and active project overrides
asterune shaders override post/tonemap   # copy to shaders/post/tonemap.wgsl and register the override
asterune shaders remove post/tonemap     # revert to the built-in shader (keeps the local file)
```

You can also manage overrides in Studio under **Project settings → Rendering**. Registering an override adds its mapping to `runtime.shaders` in `asterune.json`:

```json
"runtime": {
  "shaders": { "builtin://post/tonemap": "shaders/post/tonemap.wgsl" }
}
```

Render pipelines are assembled by concatenating built-in WGSL modules, so each module's source appears in every pipeline that includes it. An override replaces that module text wherever it appears verbatim and validates the combined WGSL with `naga`. If validation fails, that pipeline falls back to the built-in shader and reports the file and line number of the error.

Precedence runs from lowest to highest:

1. Built-in engine shader
2. Project mapping in `asterune.json`
3. Developer overlay set via `ASTERUNE_SHADER_OVERLAY=<mapping.json>` (using the same JSON format)

Playtests distribute the project mapping to all clients. Exports package active overrides into the player manifest and validate them against an offscreen renderer; an override that fails validation aborts the export, while an override unused by any active pipeline produces a warning.

Overrides only match pipelines containing the built-in module verbatim. A few pipelines use modified copies of a module (for example, with a shifted bind group slot), which retain their built-in source. The **uses** count reported for each override indicates how many pipelines matched it.

### Engine upgrades

When you override a shader, Asterune saves the original built-in source under `shaders/.base/` and records the SDK version and shader hash in `shaders/.base/bases.json`. Commit these files alongside your override.

After upgrading the engine:

1. Run `asterune shaders status` to list built-in shaders that changed since your override was created.
2. Run `asterune shaders diff <id>` (or click **Compare** in Studio) to inspect engine changes and project changes relative to the saved base.
3. Merge any needed updates into your override, then run `asterune shaders rebase <id>` (or click **Take this SDK's as the base** in Studio) to update the base record.

### Hot reloading

While a game is running on desktop, Asterune watches override files for changes. On save, the modified shader is validated off the main frame thread by constructing an offscreen renderer on a separate device.

- If validation succeeds, the renderer rebuilds at the next frame boundary on the existing device and window, and re-uploads the scene (as on a scene change). Scene state, players, in-flight particles, and UI remain intact. Frame-accumulated histories (TAA, dynamic GI, cloud panorama, and GPU particles) reset and reconverge within a second.
- If validation fails, the last valid renderer stays active and the error logs the file and line number.

On VR headsets, shader overrides take effect on the next launch.

## Custom render passes

Each pass in the built-in frame graph has a stable ID (such as `tonemap`, `edge_smoothing`, or `opaque`) and a resource contract declaring what it reads and writes (`scene.color`, `lens.color`, `display`, `scene.depth`, `lens.exposure`). Studio's Rendering page lists all passes in execution order along with their contracts.

Rust games modify the frame graph inside `install` by adding, replacing, or removing passes. Each custom pass records `wgpu` commands directly into the frame's command encoder.

A custom pass writes one render target and may optionally read depth and exposure:

| Resource | Allowed access | `PassContext` access |
| --- | --- | --- |
| `scene.color` | Produce or modify | Lit linear HDR scene before lens effects |
| `lens.color` | Produce or modify | Lit scene after lens effects (input to tonemapping) |
| `display` | Produce or modify | Final display target in `output_format` |
| `scene.depth` | Read | `depth` (reversed-Z: `1.0` is near) |
| `lens.exposure` | Read | `exposure` |

A pass that modifies a target receives the previous version in `input` and must write every pixel of `output`. A pass that produces `display` reads `lens.color`. A pass that produces `scene.color` or `lens.color` has no color input.

```rust
#[cfg(not(asterune_role = "server"))]
use asterune::render::{AppRender, Contract, PassContext, RenderPass, Resource};

#[cfg(not(asterune_role = "server"))]
struct Outline { /* pipeline initialized on first record */ }

#[cfg(not(asterune_role = "server"))]
impl RenderPass for Outline {
    fn name(&self) -> &str { "outline" }
    fn record(&mut self, context: &mut PassContext<'_>) {
        // context.input, context.output, context.depth, context.encoder…
    }
}

pub fn install(app: &mut App) -> Result {
    #[cfg(not(asterune_role = "server"))]
    {
        let graph = app.render_graph();
        graph.add(Outline { /* … */ }, Contract::modifies(Resource::Display).reads(Resource::SceneDepth))?;
        graph.replace("tonemap", Filmic { /* … */ })?;
        graph.remove("edge_smoothing")?;
    }
    Ok(())
}
```

### Pass ordering

Without explicit ordering constraints, a custom pass is inserted after the last built-in pass that writes the same target (and before the UI):

- `display` passes run after scene `ShaderEffect` passes.
- `lens.color` passes run after bloom.
- `scene.color` passes run after glow.

Passes attached to the same insertion point execute in the order they were added. Use `Contract::after("tonemap")` or `Contract::before("<id>")` to place a pass adjacent to a specific pass. All game passes run before the UI pass, which draws into the display target.

### Replacing and removing passes

- `replace(id, pass)` swaps a built-in pass with your implementation under the original contract. Only passes operating on targets accessible to game passes can be replaced.
- `remove(id)` and `remove_stage(Stage::World)` omit built-in passes. Any resource previously produced by a removed pass must either be produced by another pass or remain unread.

### Graph validation

The frame graph is validated and compiled into an execution plan once during `install`. Startup fails with a diagnostic naming the conflicting passes if:

- A read has no producer.
- Two passes produce the same resource.
- Two passes write the same resource with no ordering constraint between them.
- A pass reads a resource modified by another pass with no ordering constraint between them.
- Ordering constraints form a cycle.
- A game pass accesses an engine-internal resource.

If no modifications are made, the compiled plan matches the built-in frame graph.

### Extract and prepare

Render passes read extracted frame snapshots:

1. `graph.extract(e)` registers a `RenderExtract` callback that reads the scene via `WorldRead` once per frame before rendering and stores typed values in `Extracted`.
2. `graph.prepare(p)` registers a `RenderPrepare` callback (and each pass's own `prepare` method also runs) to upload extracted data to GPU buffers before any pass records.
3. Passes read the extracted values from `context.extracted`.

### Contract options

- `Contract::per_frame()` runs a pass once per frame instead of once per view, allowing stereo VR views to reuse the first eye's output.
- `history()` invokes the pass's `reset_history` hook whenever the engine resets temporal histories.
- `side_effects()` marks external work invisible to the graph so the compiler never culls the pass.

### Liveness and transient targets

Built-in passes whose outputs are never read by remaining passes are automatically culled (`RenderGraph::omitted`). Transient targets owned by the graph for game passes (such as lens pass outputs or scene modifier copies) are allocated only when needed and reused across non-overlapping lifetimes (`RenderGraph::transients`): a chain of lens passes ping-pongs between two textures, and any number of scene modifiers share a single copy texture. Passes marked `side_effects()` retain a dedicated target.

### Custom renderers

To replace the built-in 3D renderer while keeping the engine's post-processing and UI:

1. Remove the built-in shadow and world stages.
2. Remove passes that depend on built-in depth (`fog_diffusion`, `depth_of_field`, and `custom_effects`).
3. Add a pass that produces `scene.color`.

The engine continues to run lens resolve, exposure, tonemapping, and UI rendering over your output. Temporal accumulation is disabled because the engine is not jittering projections or generating motion vectors. Modifying `scene.color` operates on a copy that the engine blits back, incurring one HDR target copy.

`asterune::render` is available only on client and offline roles, keeping server builds free of graphics dependencies. It re-exports the engine's `wgpu` crate so custom passes match the renderer's exact version.

In Astra scripts, configure built-in passes and author custom shaders through `ShaderEffect`, `SurfaceShader`, `ParticleOperator`, and `GuiShader` (see [UI shaders](ui-shaders.md)). Custom frame-graph passes are Rust-only.

## Anti-aliasing

Players select an anti-aliasing mode through the `antiAliasing` setting (overridable via `ASTERUNE_ANTI_ALIASING`). On desktop, every quality preset defaults to `taa`: other methods exhibit roughly twice as much sub-pixel shimmer during camera movement while saving about 0.5 ms at 1440p. Mobile defaults to `fxaa` on Low and `msaa` on Medium, taking advantage of tile-memory resolve on mobile GPUs. All anti-aliasing shaders are built-ins and can be overridden.

| Setting | Method | Shaders | Notes |
| --- | --- | --- | --- |
| `taa` | Temporal (8 jittered frames, long history) | `temporal_dilate`, `temporal_resolve` | Smoothest output; supports upscaling from below native resolution. |
| `msaa_taa` | Multisample + temporal | `post/msaa_resolve`, then temporal resolve | Renders opaque geometry, sky, and all opaque MRTs multisampled, then resolves to single-sample before screen-space passes (SSR, OIT, motion blur run as in `taa`). Uses half the TAA history and a tighter neighborhood clamp for less motion smear. Switching applies immediately by rebuilding the renderer on the same device; multiplies opaque target memory by the sample count. |
| `msaa` | Multisample | — | Renders the entire scene multisampled; disables SSR, OIT, and motion blur. Applies immediately like `msaa_taa`. |
| `smaa_t2x` | SMAA across two jittered frames | `post/smaa_*` | Jimenez et al. SMAA Ultra with motion-compensated blending of two frames. Sharp with at most one frame of ghosting, but specular highlights and sub-pixel detail shimmer more than `taa`. |
| `smaa` | Single-frame SMAA | `post/smaa_edges`, `post/smaa_weights`, `post/smaa_blend` | Edge anti-aliasing only; sharper than `fxaa`. |
| `fxaa` | Fast approximate | `post/fxaa` | Lowest GPU cost. |

SMAA runs on the linear HDR scene in place of temporal resolve. Edges are detected in perceptual luma (exposed, tone-compressed, and approximate gamma) and blended with Karis `1 / (1 + luma)` weights, so downstream motion blur, depth of field, bloom, and upscaling consume its output identically to TAA.

Across all modes, geometry narrower than one pixel along two axes (wires, railings, distant fence posts) is widened to one pixel in the world shader so it consistently hits pixel samples without popping in and out during camera motion. Thin geometry appears slightly heavier as a trade-off. Geometry thin along only one axis (plates, paths) and skinned meshes are not widened.

TAA applies display-only RCAS sharpening (never fed back into history), scaled by per-pixel temporal stability: static pixels approach supersampled sharpness, while moving pixels receive less than half as much sharpening to avoid flicker on short histories. `smaa_t2x` does not apply RCAS.

## Fog

Adding a `Fog` component to `Environment`, a `Volume` Object (blended as the camera enters), or the camera creates exponential height fog. Density is highest below `Height` and drops by two-thirds every `HeightFalloff` meters above it.

```luau
local environment = world.Environment or Instance.new("Environment", world)
local fog = environment:AddComponent(Fog)
fog.Density = 0.05          -- extinction per meter at Height
fog.HeightFalloff = 14
fog.Noise = 0.6             -- animated wisps drifting at NoiseVelocity
fog.NoiseVelocity = Vector3.new(0.8, 0, 0.3)

local light = Instance.new("PointLight", lamp)
light.Volumetric = true
light.VolumetricIntensity = 2   -- glow intensity in fog, independent of Brightness
```

Within froxel range of the camera, height fog is integrated into the volumetric froxel grid alongside all `FogVolume`s. It receives shadowed sunlight, `Volumetric` local lights, sky light, bounced light, and 3D noise wisps. Beyond froxel range (and everywhere on presets without froxels or when `Volumetric` is disabled), the layer falls back to analytical fog at the noise's mean density, lit by the sky and sun attenuated through overhead fog. The volumetric and analytical regions meet without a visible seam.

Several `Fog` properties apply globally to all fog in view, including `FogVolume`s:

- `MultipleScattering`: Approximates multi-order scattering (Wrenninge octaves, with each order wider, weaker, and more isotropic) so dense fog retains internal brightness and softer shadows.
- `Diffusion`: Screen-space multiple scattering that blurs objects behind fog proportionally to scattered light, softening distant silhouettes and creating halos around lamps without bleeding foreground objects into the fog. `DiffusionSize` controls blur radius. Disabled on presets without glow (Low).
- `VolumetricDistance`: Overrides the quality preset's froxel distance (Medium: 160 m, High: 260 m, Ultra: 400 m).
- `Smoothing`: Temporal blend factor for froxels. Higher values reduce flicker but react more slowly to moving lights.

`SunScattering`, `LightScattering`, and `AmbientScattering` scale the height fog layer's response to each light source independently (for example, keeping lamp halos bright while muting sunlit fog).

A `Volumetric` light also renders its beam in clear air without a fog layer. To prevent walking through a beam from tinting the entire screen, clear-air beams fade out as they approach the camera over up to 40% of the light's `Range`. The bright emitter tip and light scattering inside actual fog do not fade.

## Fog volumes

`FogVolume.Density` is extinction per meter, as `Fog.Density` is: at `0.1`, about a third of the light is left after 10 meters. `FogVolume.HeightFalloff` is in meters, measured up from the bottom of the volume's box.

`FogVolume.DensityTexture` modulates a fog volume with a 3D texture stretched across its bounding box, multiplied with `Density`, edge fade, height falloff, and noise.

Supported inputs:

- A 3D `.ktx2` texture stored in the asset library's `Volumes` folder.
- A 2D flipbook image arranged as slices left-to-right, then top-to-bottom. Include the grid dimensions in the filename (for example, `smoke_8x8.png` for 8×8 slices); without a suffix, slices are assumed to be cubic (a 512×512 image becomes 64 slices of 64×64). Density is computed as `red * alpha`, with the first row mapped to the top of the box.

Supported KTX2 formats are `R8`, `RG8`, `RGBA8`, and `BGRA8` (linear or sRGB, read as stored), plus `R16F`, `RGBA16F`, `R32F`, and `RGBA32F`, uncompressed or Zstandard-supercompressed. Floating-point volumes are normalized so their densest voxel equals `1.0`.

Volumes are stored at up to 128 voxels per axis (larger inputs are downsampled) at 1 byte per voxel. Up to 4 density textures are bound simultaneously for the volumes closest to the camera. Farther volumes fall back to their texture's mean density. While a texture is still loading, its volume renders nothing to avoid popping. Editing a texture on disk triggers a reload while continuing to draw the previous texture until the new one is ready.

## Mesh particles

A `ParticleEmitter` with a `Mesh` renders each particle as a lit 3D mesh. When GPU particles are enabled, mesh emitters simulate on the GPU: a post-simulation compute pass packs live particles into an instance buffer and populates indirect draw arguments without CPU readback. GPUs lacking `INDIRECT_EXECUTION` fall back to CPU simulation for mesh emitters.

`ParticleEmitter.CastShadow` is enabled by default and casts shadows from the sun, point lights, and spot lights. Static local-light shadow maps are normally cached until nearby geometry moves; any light within reach of shadow-casting mesh particles re-renders its shadow map each frame. CPU-simulated shadow-casting mesh particles are not frustum-culled while within shadow range, so off-screen particles can still cast shadows into view.

Because shadow passes execute before the current frame's particle simulation, the GPU path generates a second shadow instance buffer extrapolated one frame forward under the emitter's forces. The GPU also computes each mesh emitter's bounding box and maximum particle speed, reading them back asynchronously a few frames later. Expanding that box by the maximum travel distance since readback determines which local lights must update their shadow maps, avoiding overly conservative lifelong bounds (which ignore drag and become unbounded with attractors). Locked emitters and emitters using custom operators still use lifelong bounds.
