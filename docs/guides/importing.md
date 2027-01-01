# Importing 3D models and assets

Asterune imports **glTF / GLB**, **FBX** (binary and ASCII 7.x), **OBJ / MTL**, **PLY**, and **STL** natively. When Blender is installed on your machine, Studio and the CLI also import **`.blend`**, **Collada (`.dae`)**, and **USD (`.usd`, `.usda`, `.usdc`)** through the Blender bridge.

In addition to 3D models, Studio's **Assets** panel imports images (PNG, JPEG, WebP, DDS, TGA, BMP, Radiance HDR), audio files, video files, **IES light profiles** (`.ies`), and **color grading LUTs** (`.cube` or LUT strip images).

## Importing in Studio

Drag a model file or export folder into the **Assets** panel or viewport, or choose **Home → Import** (or **Assets → Import**).

The import dialog previews the planned hierarchy, triangle count, materials, textures, lights, cameras, and warnings. Reading files and preparing geometry run on background threads, including replanning when you toggle options. Confirming commits the import as a single undo step; imported texture assets remain in the project library after undo so subsequent imports reuse them.

### Folder imports and collision meshes

When you import a folder:

- Asterune selects one primary model group, preferring `.gltf` over `.glb` and bridged formats. If a folder contains multiple unrelated models, Studio asks you to select a specific file.
- If a matching `<name>_Collision.gltf` or `<name>_Collision.glb` sits beside the model, Asterune imports it as invisible static collision geometry and disables collisions on the visual meshes.

## Importing from the CLI

Import a model file or export folder into an existing project from the terminal:

```sh
asterune-studio import <project> <path/to/model-or-folder> \
  [--scene <key>] [--dry-run] [--weld <units>] \
  [--no-skeleton] [--no-animations] \
  [--emissive-light-scale <factor>] [--max-surface-lights <count>]
```

Pass `--dry-run` to inspect the planned import and any warnings without modifying the project.

## Formats and materials

### glTF and GLB

- Reads base-color, normal, metallic-roughness (`G`/`B`), occlusion (`R`), and emissive textures from external files, data URIs, and embedded GLB buffer views.
- Preserves material factors, `KHR_materials_emissive_strength`, normal scale, occlusion strength, `OPAQUE` / `MASK` / `BLEND` alpha modes, alpha cutoff, and double-sided flags. Blended surfaces do not cast opaque shadows.
- Multiplies surface color by per-vertex colors (`COLOR_0`). Their alpha counts only under the `MASK` and `BLEND` alpha modes.
- Preserves authored per-corner normals, mirrored winding, UVs, and scene hierarchy. Meshes with textures or authored normals preserve their triangles so UV and shading seams stay intact.
- Distinct materials remain separate `Object` instances even when grouped under one parent model.

### FBX

- Supports binary 7.x (32-bit and 64-bit records, deflated arrays) and ASCII 7.x. Re-export older FBX 6 files as FBX 7.x or glTF before importing.
- Preserves full FBX transform chains (rotation and scaling pivots/offsets, pre/post rotations, all Euler orders, scale inheritance modes, and geometric transforms) and converts `GlobalSettings` axes and `UnitScaleFactor` to Y-up meters.
- Triangulates concave n-gons, reads per-polygon material slots and vertex colors (taken as sRGB), and shares instanced geometry between nodes.
- Maps Phong, Lambert, Maya Stingray/Standard Surface, and 3ds Max Physical material slots. Texture paths resolve relative to the FBX file, by filename in subdirectories, or from embedded textures.
- Automatically detects packed ORM textures in specular slots, DirectX green-down normal maps (flipped in place without decoding block-compressed DDS), height maps placed in normal slots, and alpha cutout vs. translucent glass.
- Recognizes whole-word material name hints (`DoubleSided`, `Masked`, `Cutout`, foliage cutouts, glass, and liquids).
- Imports point, spot, area, and directional lights, perspective cameras, skins, morph targets, and skeletal animation takes (sampled at 30 FPS; multi-layer takes read the first layer with a warning).
- Not imported from FBX: non-skeletal object animation (such as animated cameras or doors), dual-quaternion skinning (evaluated as linear skinning), NURBS, and curves/lines.

### OBJ / MTL, PLY, and STL

- **OBJ / MTL**: Reads diffuse, normal (`norm`), emissive, roughness, and metalness texture maps relative to the `.mtl` file, plus emissive surfaces.
- **PLY and STL**: Imports mesh geometry for static props or printable meshes.

### Blender bridge (`.blend`, Collada, USD)

When Blender is available on `PATH`, Asterune exports `.blend`, `.dae`, and `.usd*` files through a temporary glTF export. Lights (including area-light dimensions and shadow flags, with round area lights approximated as rectangles), cameras, skeletons, animations, and applied modifiers carry over.

## Skins, skeletons, and animations

Skinned glTF, FBX, and Blender models import under a single root `Object` carrying an `Animator` component:

- Each bone imports as an invisible `Object` joined by `Motor6D` joints, with skinned meshes bound to the bones they follow.
- Each vertex keeps its four highest-weight bones across all `JOINTS_n` sets. Meshes bound to more than 128 bones split automatically.
- A mesh weighted to a single bone (such as a helmet or held prop) attaches rigidly to that bone.
- Animation clips import as `KeyframeSequence` instances in an `Animations` folder beside the rig. If clips animate the root bone, Asterune inserts a `RootPart` above it.
- Blender rigs with no animations import in their saved pose; animated rigs import in their rest pose.

Use `--no-skeleton` (or toggle **Import skeleton** off in the dialog) to import static meshes at rest, and `--no-animations` (or toggle **Import animations** off) to skip animation clips.

## Morph targets

Morph targets (blend shapes / shape keys) import with their names and default weights on both skinned and static meshes. Change weights at runtime via `mesh:SetMorphWeight(name, weight)` (see [Animation and rigging](animation.md)).

- Targets with zero displacement are omitted; each mesh retains up to 64 morph targets.
- Coincident vertices that separate in a morph target (such as closed lips) are not welded together.
- On Blender imports, mesh modifiers apply to each shape key; modifiers that alter vertex topology (such as Decimate) cause affected shape keys to be skipped.
- Morph-weight animation tracks are not imported.

## Vertex welding

Vertices closer than `1 / 100,000` of the model's longest dimension (capped at `0.001` file units) merge automatically so small models preserve fine detail regardless of export units. Override the threshold with `--weld <file units>` on the CLI or **Merge points within** in Studio's import dialog (`0` merges only coincident points).

## Lights, cameras, and skies

glTF, FBX, and Blender imports can bring scene lighting and cameras alongside geometry:

- **File lights**: Point, spot, and area lights import as `PointLight`, `SpotLight`, and `AreaLight` instances under a `Lights` parent, preserving relative brightness ratios, ranges, spot outer cone angles, and exposure stops. The eight brightest lights retain shadow casting.
- **Emissive stand-in lights**: Glowing emissive surfaces (including OBJ/MTL emission) generate up to 160 clustered point lights under `Emissive Lights` when the scene has no directional light. Tune them with `--emissive-light-scale` and `--max-surface-lights` (or the matching import dialog options).
- **Sun and environment**: The strongest directional light sets `Environment.ClockTime` and `Environment.GeographicLatitude` to match its direction and shadow state. An accompanying `.hdr` environment map (named `<scene>.hdr`, referenced by a Falcor `.pyscene` sidecar, or the sole `.hdr` in the folder) populates `Sky.SkyboxHdr`, calibrates `SkyboxBrightness`, and aligns `SkyboxRotation`. Applying a sun or sky switches the scene to realistic lighting and automatic exposure.
- **Cameras**: Perspective cameras import as `Camera` / `CameraRig` targets matching the file's field of view and placement.

## Texture storage and lighting assets

- **Textures**: PNG, JPEG, and DDS (BC1–BC7) files copy into `assets/Images/imported/` named by content hash with SHA-256 deduplication, leaving no dependency on the external source folder after save. DDS textures preserve their block compression and mip chains (GPUs without BC support decode BC1–BC5 and BC7 on load; BC6H requires hardware BC support). TGA and BMP convert once to PNG.
- **IES profiles and LUTs**: `.ies` light profiles and `.cube` color grading LUTs import into `assets/Lighting/` (verified by the engine's parsers and stored verbatim). Assign them from **Assets** or any `Light.IesProfile` / `ColorGrading.LookupTable` reference field.

## Limits

- **Triangle budget**: 12,000,000 triangles per import across all placed instances of shared geometry.
- **Textures**: PNG, JPEG, DDS, TGA, or BMP up to `16,384 × 16,384` pixels per image.
- **UVs and samplers**: Each surface uses one texture UV set with repeat wrapping and linear filtering; `KHR_texture_transform` on base color bakes into that UV set. Secondary UV sets with independent transforms are reported as warnings.
- **Not imported**: Morph-target animation curves, custom material extensions, and exporter-specific audio or gameplay sidecars.
