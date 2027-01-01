# Editor tools

Studio's content creation tools share one workspace: they operate on the same assets, `Object`s, selection, and undo history, so changes in one tool update all other open views immediately. Every tool is registered as a command (accessible from the ribbon, command palette, shortcuts, and the **Tools** panel), commits as a single undo step, and is exposed to agents through [Studio MCP](studio-mcp.md).

Selecting an item in any tool focuses it in the [Inspector](studio-inspector.md): `Object`s, assets, texture graph nodes, bakes, `Curve` points, keyframes, or tasks. Derived outputs (bake maps, lightmaps, fracture pieces, texture exports) track their source inputs and mark themselves stale when a source changes; the title bar's stale chip tracks the count and **Regenerate** rebuilds them.

All sizes and distances in these tools are in meters.

## View modes

The same view modes are available in both the editing viewport and playtests. Switch the editor via the viewport toolbar's view-mode button or **View → Render View**; switch a running game via **Test → Render View** or `viewmode <n>` in the game console.

| Group | Modes |
| --- | --- |
| Shading | Lit, Unlit (albedo and emissive only), Wireframe (edges over flat gray), Lit + Wireframe |
| Surfaces | Albedo, Normals, Roughness, Vertex colors, Material IDs (distinct color per material, set, and variant) |
| Textures | UV checker, Texel density (relative to 512 texels/m: blue stretched, green on target, red oversized), Lightmap density |
| Geometry | LOD (color-coded active mesh LOD: green, yellow, orange, red), Triangle density (triangles per covered pixel), Overdraw (additive surface count without depth culling) |
| Physics | Collision (collider shapes over flat gray), Physics bodies (static gray, asleep blue, awake orange, kinematic purple) |
| Lighting | Lighting only, indirect light, probe volumes, reflection probes, sky visibility, screen-space occlusion and bounce |
| Renderer | Shadow cascades, sun shadow, local light shadows, motion vectors |

Tools can request a matching view mode while open (for example, the UV editor switches to UV checker) and restore the previous mode on close unless you changed it manually. In playtests, statically batched parts render gray in tinted views (LOD and physics bodies). Wireframe requires GPU line-fill support (present on desktop APIs); GPUs without it render flat gray.

## Orientation widget

The widget in the top-right corner of the viewport displays the world axes from the current camera orientation: X red, Y green, Z blue, with solid lettered positive caps. Click an axis cap to align the camera along that axis (`+X` shows the Right view); click the same cap again to flip to the opposite side. Drag the widget to orbit. The button beneath it toggles perspective and orthographic projection (`viewport.orthographic`). Clicking an axis runs `viewport.view` with the matching preset, sharing behavior with the **View** menu, command palette, and shortcuts.

## Mesh stats

When an `Object` is selected, the bottom-left viewport overlay displays its draw cost on one line: triangle count (plus active triangles when rendering a lower LOD), vertex count, and current LOD level. Expanding the arrow reveals dimensions in meters (object size, or combined bounding box for multi-selection), material count, mesh and texture memory, collider type, and baked lightmap resolution. The overlay hides inside mesh edit modes, where the Inspector shows element counts. Toggle it under **Settings → Viewport → Mesh stats**.

Clicking the LOD line opens a selector: **Auto** renders each mesh at the distance-chosen LOD, and **Force LOD n** forces all meshes to level `n` (clamped to available levels). The **LOD** view mode color-codes each mesh by active level. The editor generates LOD chains identically to the runtime, processing a few meshes per frame. The `viewport.lod` command accepts a level index or `-1` for Auto.

## Tools panel

Choose **Find a tool** in the command palette to open the **Tools** panel on the right. It groups actions for the current selection by category (modeling, UV, LOD, lighting, rig, and view). Unavailable tools appear grayed out with a tooltip explaining why. Pinned tools stay at the top, followed by recently used tools.

Typing filters all tools and registered commands, including plugin commands, by title, keywords, and ID. Every row dispatches through the command registry as a single undo step and supports keybinding.

Agents access the same commands through the MCP `commands` tool (`list`, `run`, and `results`).

## Viewport bars

Two floating bars sit along the top of the editing viewport.

On the left, the **tool bar** contains Select, Move, Rotate, Scale, World/Local orientation (for gizmo tools), and **Snap**, which displays the current snap step and opens a menu for step sizes (**Alt+G** cycles steps), **Drag onto surfaces** (**Alt+S**), **Stop at contact** (**Alt+C**), and **Select whole groups** (**Alt+M**). When the selection supports an edit mode, a secondary row below enters it (**Tab**); inside the mode, that row displays the mode name (**Esc** or `×` exits) and element selection modes (Vertices, Edges, Faces; **Alt+1**, **2**, **3**), while the mode's tool shelf docks along the left edge.

On the right, the **view bar** contains:

- **View mode**: Lit, Wireframe, and debug views ([View modes](#view-modes)).
- **Show**: Toggles viewport overlays: grid (**4**), transform gizmos, light/camera/effect icons, GUIs, name tags over nearby `Object`s, colliders, empty `Object`s, `Object` bounds, light ranges, sound ranges (`Sound.RolloffMaxDistance`), and navigation areas (`Object`s with `NavArea`).
- **Camera**: Preset views (Front, Right, Top; **1**–**3**), **Orthographic** (**5**), **Player View**, field of view, near clip (defaults to `0.001` m for close-up inspection), far clip, **Reset fly speed**, **Save view** and saved scene views, and **Look through** for any `Camera` or `CameraRig` in the scene. Looking through a `CameraRig` enters **Pilot** mode (moving the viewport moves the rig as one undo step); looking through a `Camera` is view-only.
- **Environment**: Switches between **Scene lighting** and **Studio lighting** (neutral directional sun with adjustable azimuth and elevation, even ambient, no fog, and a flat sky or any project `.hdr` asset) without altering the scene's `Environment`.
- **Focus** (**F**) and **Frame all** (**Shift+F**).

Both bars adapt to viewport width, dropping text labels before hiding framing buttons and wrapping at narrow widths. Fly speed appears briefly in the bottom-right corner when adjusted (mouse wheel while flying or **Shift** boost); clicking it resets speed. Status banners (reference picking, read-only package scene, piloting a rig) sit centered along the bottom edge.

Every menu item maps to a command (`viewport.show`, `viewport.snapStep`, `preferences.surfaceSnap`, `preferences.collisions`, `preferences.selectGroups`, `viewport.view`, `viewport.orthographic`, `viewport.playerView`, `viewport.fieldOfView`, `viewport.nearClip`, `viewport.farClip`, `viewport.resetSpeed`, `viewport.saveView`, `viewport.goToView`, `viewport.forgetViews`, `viewport.lookThrough`, `viewport.environment`), making all view controls scriptable by plugins and agents via MCP `commands`.

## Asset workspace

Open a material, texture graph, or `Object` in an isolated document tab alongside the World and script tabs:

- **Assets panel**: Open a material or texture graph context menu and choose **Open in Workspace** (`workspace.open` with its `asset://` reference).
- **Explorer or viewport**: Open an `Object` context menu and choose **Open in Workspace** (`workspace.openSelection`).

Each workspace tab provides:

- **Isolated 3D view**: Displays only the target asset. Materials and texture graphs preview on a sphere and block, and `Object`s render with their descendants. Studio lighting is used by default (configurable via the tab's **Environment** menu), with grid and bounding box enabled. Orbit, pan (**Shift+drag**), zoom, **Frame**, use axis views or the orientation widget, and toggle **Persp/Ortho** locally to the tab.
- **Associated textures**: Lists a material's maps, a texture graph's outputs, or the maps used by an `Object`. Click any entry to inspect it in the **2D View**.
- **Synchronized panels**: Connects adjacent **2D View**, UV editor, Texture Graph, and Inspector panels to the workspace asset.

Workspace views track source edits automatically: disk changes to materials or graphs re-render within 0.25 s, and scene edits to the `Object` (including UV edits, kept in the scene's undo stack) update immediately.

## 2D view

The **2D View** panel (docked at the bottom) inspects any 2D image: project textures (PNG, JPEG, WebP, Radiance HDR, and uncompressed or BC1–BC5/BC7 DDS via **Open in 2D View** or the image chooser), Studio-generated outputs (bakes, texture graph outputs, lightmap pages), or a live snapshot of the viewport in its current view mode (**Capture Viewport**).

The source picker searches project images and texture graphs by name and folder with thumbnails, lists Studio outputs under **Made in Studio**, and places **Capture Viewport** first. Hovering a row previews that image in place; dismissing the picker restores the previous image.

The panel includes a toolbar (source, compare, channel, mip, exposure, tiled, **UVs ▾**), a dot-grid canvas framing the image, and a footer displaying dimensions, format, mip count, UV statistics, last sampled pixel, and zoom level:

- **Channels**: View RGB, RGBA (composited over a checkerboard), or individual R, G, B, or A channels in grayscale.
- **Mips**: Steps through the mip chain down to 1×1, downsampled in linear light to match GPU mip generation (hidden for single-level images).
- **Exposure**: Adjusts brightness in stops; HDR images (`.hdr`) decode unclamped so exposure pulls highlights into view.
- **Tiled**: Displays a 2×2 tiled repeat with a dashed border around the base tile to check tiling seams.
- **Zoom and pan**: Scroll zooms around the cursor; drag pans. Footer `−` / `+` buttons halve or double zoom, and the percentage menu offers **Fit** (**F**) plus presets from 25% to 1600%. At 2× and above, pixels render nearest-neighbor; at 12× and above, a texel grid appears.
- **Pixel readout**: Shows a color swatch, pixel coordinates, hex value (8-bit) or four unclamped linear floats (HDR), and per-channel values. Click the readout or run `image.copyPixel` to copy the value.
- **Compare**: Select a second image to compare via a draggable swipe divider or synchronized side-by-side panes with source labels.
- **UVs**: When a mesh is selected, overlays its UV layout (seams in red, selected faces filled, selected edges and vertices highlighted). **UVs ▾** toggles visibility, selects UV channel (texture or lightmap) and material filter, and exposes UV tools. The footer displays island count and texel density relative to the displayed texture resolution. See [UV editing](#uv-editing).

Display resolution is capped at 2048 px per side while pixel readouts sample the full-resolution source.

Commands: `image.open` (content ID or `generated://<key>`), `image.compare` (empty string to stop), `image.channel`, `image.exposure`, `image.mip`, `image.tiled`, `image.uvs`, `image.material` (`-1` for all), `image.compareMode` (`swipe` or `side`), `image.zoom`, `image.fit`, `image.actualSize`, `image.copyPixel`, and `image.captureViewport`.

## Mesh modeling and CSG

Studio supports constructive solid geometry (CSG) booleans on primitives and meshes, plus direct vertex, edge, and face modeling in the viewport.

### CSG booleans

Select two or more `Object`s with `Geometry` and run a boolean operation from the **Model** tab, **Tools** panel, or command palette (`modelling.combine`):

- **Union**: Combines the selected shapes into a single solid.
- **Subtract**: Carves subsequent selected shapes out of the first selected shape.
- **Intersect**: Keeps only the overlapping volume shared by the selected shapes.
- **Separate** (`modelling.separate`): Non-destructive CSG results retain their original operand `Object`s (`Geometry.CanSeparate == true`) until directly mesh-edited. Running **Separate** restores the original operands along with their components and references.

Boolean operations run on a background worker thread and replace the selection in one undo step.

### Mesh edit mode

Select a primitive shape (`Block`, `Ball`, `Cylinder`, `Wedge`, etc.) and run **Make Editable** (`modelling.makeEditable`) to convert it into an editable mesh, then press **Tab** (or run `modelling.editMesh`) to enter Mesh Edit Mode. The Inspector displays watertight status (**Closed** or **Open**), dimensions in meters, and vertex/face/triangle counts.

Switch element modes with **Alt+1** (Vertex), **Alt+2** (Edge), and **Alt+3** (Face). Selection helpers include **Select All** (`Ctrl+A`), **Invert**, **Clear**, **Select Sharp Edges** (> 20°), and **Select Open Edges** (hole boundaries).

| Mode | Tools |
| --- | --- |
| Vertex | **Move** (X/Y/Z axis offset), **Scale** (around center), **Merge** (2+ vertices to center), **Connect** (cuts a face between 2 non-adjacent vertices on the same face) |
| Edge | **Move**, **Scale**, **Bevel** (width in meters, 1–12 segments; with no edges selected, bevels all sharp edges > 20°), **Split** (inserts a vertex along 1 edge at `0.05..0.95`) |
| Face | **Extrude** (distance along face normals), **Inset** (border width in meters), **Move**, **Scale**, **Flip** (reverses normals of selected faces, or all faces if none selected), **Delete** (leaves open boundary) |
| Surface & repair | **Shade Smooth / Flat**, **Crease Angle** (`0°`–`180°`, default `30°`), **Texture Scale** + **Re-texture** (box-projected UVs), **Fill Holes**, **Weld** (merges vertices within 3 mm), **Clean Up** (removes unused vertices) |

### Mesh and CSG scripting API

Scripts and plugins can perform CSG booleans directly on `Object`s (`part:Union(others)`, `part:Subtract(others)`, `part:Intersect(others)`, `part:Separate()`) or construct and edit meshes procedurally via `Geometry:GetMesh()` / `Geometry:SetMesh(mesh)` and `Mesh`:

```luau
local mesh = Mesh.box(Vector3.new(2, 2, 2))
mesh:Edit(function(m)
	m:BevelEdges(m:GetSharpEdges(30), 0.1, 2)
	m:ProjectUVs(1)
	m:SetSmooth(true)
end)

local part = Object.block { Parent = world, Position = Vector3.new(0, 2, 0) }
part:GetComponent(Geometry):SetMesh(mesh)
```

`Mesh` provides primitive constructors (`Mesh.new`, `box`, `ball`, `cylinder`, `wedge`, `cornerWedge`, `prism`, `pyramid`, `fromObject`), topology editors (`AddVertex`, `AddTriangle`, `AddFace`, `ExtrudeFaces`, `InsetFaces`, `BevelEdges`, `CutFace`, `SplitEdge`, `MergeVertices`, `MergeByDistance`, `FillHoles`, `Flip`, `Triangulate`, `Compact`, `Slice`, `Union`, `Subtract`, `Intersect`), shading/UV operations (`SetSmooth`, `SetFaceNormals`, `ProjectUVs`, `Unwrap`, `PackUVs`), skinning/morph methods (`BindSkin`, `AutoSkin`, `SetMorphWeight`), and geometry queries (`IsClosed`, `GetVolume`, `GetSurfaceArea`, `GetExtent`).

## UV editing

The **2D View** also serves as the UV editor. Meshes have two UV channels: **texture** (used for material sampling) and **lightmap** (non-overlapping layout for baked lighting; falls back to texture UVs if absent). Edge seams are stored with the mesh.

During mesh editing, **2D View** and the 3D viewport share one selection:

- **Pick**: Click to select the vertex, edge, or face matching the active viewport element mode (**Shift** or **Ctrl** toggles selection). In tiled mode, clicks wrap into the base `[0, 1]` tile.
- **Transform handles**: Selected UVs display a bounding box with handles: drag the center square to translate, drag a corner to non-uniformly scale around the box center, or drag the rotation knob to rotate around the center.
- **Direct drag**: Dragging on the selection moves UVs; hold **Ctrl** to rotate (a quarter-width drag rotates 90°) or **Alt** to scale around the selection center. Every drag commits as one undo step. Dragging outside the selection pans the canvas.

UV tools (in **2D View → UVs ▾**, **Tools** panel, and command palette) operate on the current selection (or the whole mesh if nothing is selected) as a single undo step:

| Tool | Behavior |
| --- | --- |
| **Mark Seams** / **Clear Seams** | Marks or clears selected edges as UV seams (rendered red in both 2D and 3D views). |
| **Unwrap UVs** | Cuts selected faces along seams, flattens each island using least-squares conformal mapping, scales islands proportionally to 3D surface area, and packs them into `[0, 1]`. Closed pieces without seams are cut automatically at sharp edges (> 45°), then by face orientation if still closed. |
| **Pack UVs** | Packs islands into `[0, 1]` with padding, preserving relative scale and rotating each island to its tightest bounding box. |
| **Stitch UVs** | Joins split UVs across selected edges by aligning one island to the other. |
| **Straighten UVs** | Projects selected UVs onto the line connecting the two farthest selected points. |
| **Align UVs** Left / Right / Top / Bottom | Aligns selected UVs to their minimum or maximum U or V coordinate. |
| **Texel Density** 256 / 512 px/m | Scales each island so one meter of 3D surface covers the target texel count at the displayed texture resolution (defaults to 1024 px if no image is loaded). |
| **Lightmap UVs** / **Texture UVs** | Switches the active UV channel for display and editing. |
| **Copy UVs From Other Channel** | Copies UV coordinates between texture and lightmap channels. |

Commands: `uv.channel`, `uv.unwrap`, `uv.pack`, `uv.markSeams` (`true` marks, `false` clears), `uv.stitch`, `uv.straighten`, `uv.align` (`U-Least`, `U-Middle`, `U-Most`, `V-Least`, `V-Middle`, `V-Most`), `uv.density` (texels/m), `uv.copyChannel`, and `uv.clearLightmap`.

Runtime scripts and plugins access the same operations on `Mesh`: `Unwrap(faces?, channel?, margin?)`, `PackUVs(faces?, channel?, margin?, rotate?)`, `GetSeams()`, `SetSeams(edges, seam?)`, `GetUVIslands(channel?)`, `GetTexelDensity(faces?, channel?, texture?)`, `SetTexelDensity(density, faces?, channel?, texture?)`, `HasLightmapUVs()`, `ClearLightmapUVs()`, and `GetFaceUVs`/`SetFaceUVs` accepting `"Texture"` or `"Lightmap"`.

```luau
local mesh = part:GetComponent(Geometry):GetMesh()
mesh:SetSeams(mesh:GetSharpEdges(30))
mesh:Unwrap(nil, "Lightmap", 0.02)
```

## Curves

A **Curve** is an `Object` with a `Curve` component (**Insert → Curve**): an open or closed sequence of control points (each with roll, scale, and a custom numeric data value) interpolated smoothly (**CatmullRom**) or via tangent handles (**Bezier**). Points live in the `Object`'s local space, so transforming the `Object` transforms the curve. Scripts query and edit curves with `GetCurveLength`, `SampleCurve`, `GetNearestOnCurve`, `GetCurvePoints`, and `SetCurvePoints` ([Composition → Curve](composition.md#curve)).

### Editing curves

Select a curve by clicking its line in the viewport to reveal control points and Bezier handles. Drag a point or handle along the horizontal plane through that point, or hold **Ctrl** to move along the view plane. Moving a Bezier handle mirrors its opposite handle to keep tangent continuity; hold **Alt** to break handle symmetry. Each drag is one undo step. The **Tools** panel's Curve group adds or deletes points, toggles open/closed, switches between CatmullRom and Bezier, and smooths handles. Selecting a point displays its position, handles, roll, scale, and data in the Inspector alongside **Add Curve Point** and **Delete Curve Point**.

### Systems that consume curves

- **`FollowCurve`**: Moves an `Object` along a curve at a set speed or distance with stop, loop, or ping-pong behavior and optional orientation alignment ([Composition → FollowCurve](composition.md#followcurve)). On a kinematic `MovingPlatform`, it carries riders along the path. For custom easing, disable `Playing` and tween `Distance`:

  ```luau
  local follow = cart:GetComponent(FollowCurve)
  follow.Playing = false
  Tweens:Create(follow, TweenInfo.new(3, Enum.EasingStyle.Sine), { Distance = road:GetCurveLength() }):Play()
  ```
- **`Dolly`**: Camera rigs follow a `Curve` assigned to `Path`.
- **`Beam.Curve`**: Bends a beam along a curve, modulating width by each point's scale.
- **`ParticleEmitter`**: With `EmitFromSurface` on a Curve, emits particles along the path oriented along its up vector.
- **`Path:GetCurvePoints()`**: Converts a computed navigation path into curve control points.
- **Motion paths**: The Animation clip editor visualizes selected parts' trajectories with per-frame ticks; **Motion Path to Curve** converts a motion path into a `Curve`.

### Curve generators

Each generator adds a child as one undo step, and live generators update automatically inside curve edits:

- **Sweep** (Road, Pipe, Rail, Wall, Fence): Adds a child with a `CurveMesh` component that sweeps a cross-section along the curve (`profile`, `width`, `height`, `pipe sides`, `fence post spacing`, `texture length`), regenerating whenever the curve or settings change.
- **Scatter Selection Along Curve** (select curve, then template `Object`): Adds a `CurveScatter` placing copies of `Template` at intervals of `Spacing`, with along-curve jitter, lateral spread, random rotation, local-frame offset, and seed. Instance IDs remain stable across curve edits (only trailing copies are added or removed), template edits propagate to copies, and **Stretch** lays copies end to end across `Spacing`.
- **Water Along Curve**: Adds a **River** that carves its channel into terrain and flows downstream ([Water](water.md)).
- **Terrain Along Curve**: Adds a non-destructive `CurveTerrain` overlay along the curve across `Width`: **Flatten** (cuts and fills to curve elevation), **Carve** (digs below curve), **Raise** (embankment up to curve), **Tunnel** (bores through terrain to `Depth`), or **Paint** (applies a terrain material, Asphalt by default). Updates live in both edit mode and play; underlying terrain sculpts are restored if the `CurveTerrain` is deleted.

Commands: `curve.addPoint`, `curve.removePoint`, `curve.point`, `curve.closed`, `curve.type`, `curve.smooth`, `curve.roll`, `curve.scale`, `curve.data`, `curve.sweep`, `curve.scatter`, `curve.water`, `curve.terrain`, `animation.motionPaths`, and `animation.pathToCurve`.

## Texture graphs

A texture graph generates procedural textures from a node graph stored as JSON at `assets/TextureGraphs/<name>.texgraph`. Each **Output** node can be assigned to any texture slot (materials, `MaterialVariant`s, `Decal`, `DecalProjector`, terrain and foliage materials, particles, `Beam`, `Trail`, and UI images) using an asset reference:

```text
asset://TextureGraphs/Rock.texgraph#BaseColor
asset://TextureGraphs/Rock.texgraph#BaseColor?Scale=12&Tint=ff8800&seed=4&size=512
```

Query parameters override graph parameters per reference, along with built-in `seed` (random seed for procedural nodes) and `size` (longest edge in pixels, preserving aspect ratio). The engine evaluates graphs asynchronously on first use and caches the resulting textures.

### Creating and editing graphs

Run **New Material Texture Graph** (Texture Graph panel menu, **Tools** panel with an `Object` selected, or `texgraph.new`) to scaffold a graph outputting `BaseColor` (noise + color ramp), `Normal`, and `Roughness`. **New Blank Texture Graph** creates a single `Output` node. Double-click a graph in **Assets** (or choose **Open Texture Graph**) to edit it.

The **Texture Graph** panel displays nodes as cards with live thumbnails. Drag cards to reposition; drag from a card's right output edge to another node's input to connect, or drop onto empty canvas to create and connect a new node. Right-click the canvas to add nodes, right-click a card to inspect it in **2D View**, duplicate, delete, or expose a value as a parameter, and right-click a wire to disconnect. **Shift-click** adds to selection, dragging empty canvas pans, **Shift-drag** marquee-selects, and scrolling zooms around the pointer.

Selecting a node displays its preview, description, and parameters in the Inspector (bound parameters offer **Let Go**; gradients show color stops; Custom WGSL nodes show their code editor below the cards). With no node selected, the Inspector displays graph size, seed, parameters, outputs (with **View** buttons), and exports.

Every graph edit commits as one undo step and writes to disk immediately so referencing materials, decals, and UI update live. Only textures depending on the modified graph (or graphs importing it) regenerate; unrelated textures remain cached.

### Built-in nodes

| Category | Nodes |
| --- | --- |
| Generate | Color, Noise, Cells, Gradient, Checker, Bricks, Shape, Image (project texture or another graph's output) |
| Adjust | Levels, Invert, Grayscale, HSV, Ramp (color stops), Threshold, Extract (single channel) |
| Combine | Merge (four channels into RGBA), Blend (mix, add, subtract, multiply, screen, overlay, lighten, darken, difference) |
| Filter | Blur, Warp, Transform, Normal (height map to tangent-space normal map) |
| Custom | Custom (user WGSL shader) |
| Output | Output (named texture with usage: color, normal, or data) |

**Custom nodes** execute WGSL on the GPU (matching `SurfaceShader` and `ParticleOperator`):

```wgsl
fn shade(uv: vec2<f32>, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, p: vec4<f32>) -> vec4<f32>
```

Here `a`–`d` are sampled input channels at `uv` and `p` holds the node's `(x, y, z, w)` parameters. Compile errors display directly on the card. On headless servers without a GPU, the node passes through input `a` with a warning. In browser builds, evaluation resolves asynchronously once GPU readback completes.

### Parameters, applying, and exporting

- **Parameters**: Right-click a card and choose **Make \<value\> a Parameter** to expose it. Any `Object` using that graph then displays a **Texture Graph** section in the Inspector with `seed` and each parameter; editing values writes query parameters (`?Scale=12`) into that `Object`'s references so instances vary without duplicating the graph.
- **Preview and apply**: **Preview** temporarily maps graph outputs onto selected `Object`s without modifying undo history (**Keep** commits as one undo step; stopping discards). **Apply** assigns outputs immediately, matching surface slots by name and usage (`*Normal*` → `NormalMap`, `*Rough*` → `RoughnessMap`, `*Metal*` → `MetalnessMap`, `*Emiss*`/`*Glow*` → `EmissiveMask`, `*AO*`/`*Occlusion*` → `OcclusionMap`, and color outputs → `ColorMap`).
- **Export**: **Export** writes all outputs to disk as PNG, 32-bit float OpenEXR (saved to `exports/`), or GPU-compressed DDS with mipmaps (BC1/BC3 for color, BC5 for normals, BC4 for single-channel data). PNG and DDS exports write to `assets/Images/<graph>/<graph>_<Output>.<ext>` as one undo step. Subsequent graph edits mark exports stale; **Regenerate** re-exports stale outputs even when the graph is closed.
- **From game scripts**: `Assets:GetTextureGraphOutput(graph, output, parameters?)` builds a parameterized asset reference for any texture property:

  ```luau
  local assets = game:GetService("Assets")
  decal.Texture = assets:GetTextureGraphOutput("asset://TextureGraphs/Rust.texgraph", "BaseColor", {
  	Amount = 0.8, Tint = Color.fromRGB(150, 70, 30), seed = 12,
  })
  ```

  Use `Preload` and `GetStatus` to check when the generated texture is ready.
- **Agents**: The MCP `texture_graph` tool lists node types, reads graphs, creates graphs from templates, edits graphs (one undo step per call), exports, applies or previews outputs on instances, and reads or sets per-instance parameter overrides.

## Bakes

A bake precomputes detailed geometry or complex shaders into static textures. Each bake is a JSON project asset (`assets/Bakes/<name>.bake`) referencing source instance paths in its scene along with bake settings. Bakes run as cancelable, retryable background tasks and write PNG outputs to `assets/Images/Bakes/<name>/<name>_<Map>.png`. Source hashes track staleness in the **Bakes** panel.

### Baking maps from a high-detail mesh

Select both a high-detail mesh and a low-poly target mesh, then run **Bake Maps** (**Tools** panel Bake group, **Bakes** panel **New bake**, or `bake.maps`). The mesh with fewer triangles is treated as the target. For each texel in the target's UV layout, rays cast inward and outward along the surface normal up to **Ray Distance** to sample the nearest hit on the high-detail mesh:

| Map | Output |
| --- | --- |
| Normal | High-detail surface normal in the target's tangent space (matching the engine renderer's tangent frame) |
| Occlusion | Sky visibility sampled with **Samples** rays up to **Occlusion Distance** (white = unoccluded) |
| Curvature | Convex edges light, cavities dark, flat surfaces 50% gray |
| Position | Normalized position across the high-detail mesh bounds (`0..1` per axis) |
| Thickness | Interior ray travel distance relative to half the mesh's bounds (white = thick) |
| Id | Distinct color per material slot on the high-detail mesh, for masking |
| UvMask | Exact white-on-black mask of the target's UV islands (no padding) |
| UvIslands | Distinct color per UV island on the target mesh |

`UvMask` and `UvIslands` depend only on the target mesh's UVs. Selecting a single mesh bakes onto itself (`Occlusion`, `Curvature`, `UvMask`, and `UvIslands`; `Normal` is omitted since a self-baked normal map is flat). Texture graphs can read any baked map (including UV masks) via an **Image** node.

Two-mesh bakes default to `Normal`, `Occlusion`, and `Curvature`. With **Apply to Object** enabled (default), finished bakes assign `Normal` and `Occlusion` to the target mesh in one undo step. Missed-ray texel counts appear on the task row; increase **Ray Distance** if rays miss. Target UVs must lie within `[0, 1]` without overlap (primitive shapes tile UVs by size, so unwrap first via [UV editing](#uv-editing)).

### Baking a material to textures

Select an `Object` and run **Bake Material** to sample its complete surface appearance over its UVs into `Color`, `Normal`, `Roughness`, `Metalness`, `Emissive`, and `Occlusion` maps. This captures base color, surface maps (including texture graph outputs), per-corner vertex colors, and `MaterialVariant` roughness, metalness, and GPU-evaluated `SurfaceShader`s with variant parameters. Color multiplies in linear space and encodes to sRGB. With **Apply to Object** enabled (off by default for material bakes), the `Object` switches to the baked maps and resets its shader, factors, color, and `MaterialVariant` for a lightweight stand-in. Leaving it off preserves the editable material in Studio while letting exports with **Use baked materials** substitute the baked maps automatically ([Exporting → Cooking](export.md#cooking)).

### Distance-based fallback (`FarLook`)

Set **Start LOD (0 replaces material)** to a non-zero LOD level to keep the full shader up close and swap to baked maps at distance. **Apply to Object** then attaches a `FarLook` component (referencing the baked maps and `FromLevel`) without altering `Renderable`, as one undo step. At runtime, the renderer switches to `FarLook` when the mesh reaches `FromLevel` (`1` is the first simplified LOD) and switches back when closer. Preview this in Studio by forcing an LOD in the mesh stats overlay. Scripts can configure `FarLook` directly via `rock:AddComponent(FarLook)` with `ColorMap`, `NormalMap`, `RoughnessMap`, `MetalnessMap`, `OcclusionMap`, `EmissiveMask`, and `FromLevel`. `FarLook` applies to meshes with LODs (256+ triangles); `Object`s rendered as impostors use their captured impostor textures.

### Bakes panel and limitations

The **Bakes** panel lists all project bakes with status (up to date, out of date, baking, or missing/renamed sources). Selecting a bake opens its settings in the Inspector: status badge, output thumbnails (click to open in **2D View**), editable source paths, resolution, padding, ray settings, map toggles, **Apply to Object**, and start LOD. Agents use the MCP `bake` tool (`list`, `view`, `maps`, `material`, `set`, and `run`).

Tiling break, far tiling, and parallax are not baked, and `time` is fixed at `0` during baking. Target UVs must lie within `[0, 1]`. Vertex colors multiply base color and bake into the color map.

## Fracture

Fracture splits an `Object` into breakable pieces for runtime destruction. Select a shaped `Object` and run **Fracture** (**Tools** panel Fracture group, command palette, or `fracture.apply`). Slicing runs as a background task and updates the `Object` in one undo step:

- Each piece is a child `Object` with its own `Geometry` mesh, the parent's `Renderable`, and a convex hull `Collider`. Pieces have no `RigidBody` until broken, staying rigidly attached to their parent body or static world.
- Interior cut faces sit on an `Inside` child using the next material slot past the source mesh, box-projected UVs at one repeat per meter, and the `Destructible`'s **Inside color**, **Inside material**, and **Inside texture** (including texture graph outputs such as `asset://TextureGraphs/Stone.texgraph#BaseColor`).
- The parent `Object` receives a `Destructible` component and hides its original `Geometry` (with collision disabled) so you can re-fracture non-destructively: adjust **Pattern**, **Pieces**, or **Seed** in the Inspector and run **Fracture** again to replace the pieces.

| Pattern | Behavior |
| --- | --- |
| Voronoi | Cells generated around points distributed evenly throughout the mesh |
| Clustered | Small pieces concentrated around guide points (or center), larger pieces outward |
| Slices | Planar cuts, each bisecting the largest remaining piece |
| Points | One Voronoi cell per guide point |

**Guide points** are child `Object`s without `Geometry`. Place them with **Add Fracture Point** or drag across the `Object` with **Paint Fracture Points** active to drop points every 0.25 m just beneath the surface (existing fracture pieces count as surface; each stroke is one undo step). Primitive shapes and editable meshes can be fractured directly; imported model meshes require **Make Editable** first. Fracture supports up to 512 pieces per `Object`.

**Preview Break** (`fracture.preview`) previews destruction in the viewport without starting a playtest, simulating 2.5 seconds on a background copy of the scene and resetting pieces afterward without modifying the scene.

### Runtime destruction

A piece detaches once accumulated damage reaches **Strength**. Damage comes from:

- **Impacts** (when **Breaks on impact** is enabled): Measured as the impulse increase over the prior solver step (N·s). Resting weight produces zero damage, and impacts below 10% of `Strength` are ignored.
- **Explosions**: `BlastPressure / 1000` damage at the blast center.
- **Scripts**: `object:ApplyDamage(position, amount, radius?)` and `object:Shatter()`.

Damage falls off linearly to zero at **Damage radius** and accumulates over time. Detached pieces reparent to the `Object`'s parent, convert into dynamic rigid bodies inheriting parent velocity, and receive an outward impulse from the hit. With **Collapse** enabled, unsupported pieces detach as well. Debris cleans up after **Debris lifetime** seconds (`0` = never) and evicts oldest pieces beyond **Max debris**.

Destruction executes on the simulating side (the server, or the local process in single-player). Clients receive detached pieces via standard replication, and the server broadcasts break events so `Destructible.Broken` fires on clients as well (for audio and VFX). Pieces with 256+ triangles receive automatic mesh LODs.

Listen for breaks on `Destructible.Broken(pieces, position)` and query remaining attached pieces with `object:GetPieces()`:

```luau
local wall = world:FindFirstChild("Wall")
wall:GetComponent(Destructible).Broken:Connect(function(pieces, position)
	print(pieces, "pieces broke off at", position)
end)
wall:ApplyDamage(Vector3.new(0, 2, 0), 500, 2)
```

Agents control fracturing via the MCP `fracture` tool (`view`, `apply`, `preview`, `addPoint`, `remove`).

## Lightmaps

Baked lightmaps for static `Object`s are configured through baked lighting: add a **Lightmaps** component to `Environment`, set `Renderable.LightmapScale` on participating `Object`s (`0` excludes an `Object`), and run **Bake → Bake Lightmaps**. **Bake → View Lightmaps** opens lightmap pages in **2D View**, the **Lightmap density** view mode visualizes texel density in 3D, and Mesh stats display each selected `Object`'s lightmap allocation. See [Baked lighting → Lightmaps](baked-lighting.md#lightmaps). Agents use the MCP `bake` tool (`lightmaps`, `lightmapStatus`).
