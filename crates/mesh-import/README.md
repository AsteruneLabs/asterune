# Model importing

Asterune reads glTF/GLB, FBX (binary and ASCII 7.x), OBJ/MTL, PLY and STL
natively. Blender supplies Blend, Collada and USD. glTF and FBX bring their
lights and cameras too, and a scene's sun and environment map can set the
place's `Lighting` and `Sky`. The Blender bridge retains lights and cameras,
including area-light dimensions and shadow settings carried through its
temporary glTF export. Round area sources are approximated as rectangles.

## Import an export folder

From the repository root, import into an existing Studio project:

```sh
cargo run --release -p asterune-studio -- \
  import /path/to/project /home/emilosmicevic/Documents/ZM-EX/export/
```

Add `--dry-run` to inspect without changing the project, or `--scene <key>` to
choose a scene. The folder importer selects one model group, preferring `.gltf`
over `.glb` and bridged alternatives. It also imports a matching
`<name>_Collision.gltf` or `.glb` as invisible, anchored collision geometry and
disables collisions on the visual parts. An ambiguous folder asks you to select
a file instead. Selecting an individual model imports that file alone.

Studio's model import dialog keeps materials and textures by default. File
reading and geometry preparation run in background workers, including replanning
when options change. Importing is one document undo step. Texture assets remain
in the library after undo and are reused by subsequent imports.

## FBX

- Binary 7.x (32- and 64-bit records, deflated arrays) and ASCII 7.x files.
  Older FBX 6 files must be re-exported as FBX 7.x or glTF.
- The model hierarchy with FBX's full transform: rotation/scaling pivots and
  offsets, pre/post rotation, every Euler order, scale inheritance modes, and geometric transforms
  (baked into the geometry they belong to). `GlobalSettings` axes and
  `UnitScaleFactor` convert to Y-up metres.
- Polygons of any size (ear clipping in the polygon's plane for concave
  outlines), normals, UVs and vertex colours (taken as sRGB) in every
  mapping/reference mode, per-polygon material slots, instanced geometry
  shared between models.
- Phong/Lambert materials and common PBR slots (Maya Stingray/standard
  surface, 3ds Max physical names). Texture paths are resolved beside the
  file: relative, absolute (from another machine), or by file name in folders
  below it. Embedded textures are read.
- What texture slots hold is convention, so textures are read to tell:
  a "specular" map that packs occlusion/roughness/metalness (its channels
  disagree), whether red really holds occlusion, DirectX green-down normal
  maps (decided for the file by the curl of its normal maps, then flipped
  without decoding — block-compressed maps included), height maps in normal
  slots, and colour alpha that cuts out (leaves) rather than blends (glass).
- Material names add what files leave out, by whole word: `DoubleSided`,
  `Masked`/`Cutout`, foliage cut-outs, clear glass and liquids (transmission
  and index of refraction).
- Point, spot, area and directional lights, and perspective cameras.
- Skins, blend shapes and the animation of skeletons (below). Bones come in
  where the mesh was bound to them, whatever pose the file was saved in. Each
  take is a clip, sampled at 30 frames a second; of a take with layers, only
  the first is read, and a warning says so. Of a shape with steps in between,
  the full one is.
- Not imported: animation of anything but a skeleton (a camera path, a door),
  dual-quaternion skinning (it bends as linear), NURBS and lines.

## Skins and skeletons

A skinned glTF, FBX or Blender model comes in as whole meshes that bend, under one
Object with an `Animator`: an invisible box per bone, joined by Motor6Ds, and
each mesh bound to those it follows. Clips come in beside them. A vertex keeps
its four heaviest bones, from every `JOINTS_n` set. A mesh that follows more
than 128 bones is split. A mesh fixed to one bone (a helmet, a gun) hangs from
that bone rigid. A Blender rig that nothing animates comes in as it was posed,
any other at its rest pose. `--no-skeleton` imports the meshes alone, at rest,
and `--no-animations` leaves the clips out.

## Morph targets

Morph targets (blend shapes, shape keys) come in with their names and the
weights the file shows, on skinned and still meshes; a script changes them with
`Mesh:SetMorphWeight`. A target that moves nothing is left out, and a mesh
keeps the first 64. Points that touch but part in a target, such as lips, are
not merged. A Blender mesh's modifiers are applied to each of its shape keys; a
key under which one makes other points (a Decimate) is left out. Animation of
the weights is not imported.

## Merging close points

Points of a mesh nearer to each other than a hundred-thousandth of the model's
longest side (never more than 0.001 file units) are merged, so a small model
keeps its detail at whatever unit it was exported in. `--weld <file units>`
sets the distance, as **Merge points within** does in Studio's import dialog
and `weld` in its import tool. 0 merges only points in the same place.

## Lights, cameras, sun and sky

- File lights become `PointLight`, `SpotLight` and `AreaLight` instances in
  invisible anchored holder parts under a `Lights` model. Light units differ
  between tools, so brightness keeps the file's ratios with the typical light
  anchored at a level that reads well; the file's range is kept when it has one.
  The brightest eight keep their shadows.
  Linear source colours are converted to the engine's authored light colours;
  spotlights use attachments so their source stays at the exact imported
  position. FBX light enable flags and exposure stops are honoured. Spot outer
  cone angles are kept; inner cones use the engine's fixed falloff.
- Glowing (emissive) surfaces get stand-in point lights under `Emissive
  Lights`, gathered by area and colour into at most 160, so lamps light
  their surroundings without ray tracing. This also applies to OBJ/MTL emission.
  Lamps default on when the file has no directional light; adding an HDR
  background to an interior leaves them on. `--emissive-light-scale <factor>`
  and `--max-surface-lights <count>` control their strength and count, and are
  also available as `emissiveLightScale` and `maxSurfaceLights` in Studio's
  import service.
- The strongest directional light becomes the sun: `Lighting.ClockTime` and
  `GeographicLatitude` are solved to stand it there, retaining its shadow
  setting. Sun colour and absolute intensity use the engine's daylight
  calibration; a non-white source colour is reported as an approximation.
- An environment map named by the scene (a Falcor `.pyscene` beside it,
  `<name>.hdr`, or offered when it is the only `.hdr` in the folder) becomes
  `Sky.SkyboxHdr`, with `SkyboxBrightness` scaling its sky to the engine's
  and `SkyboxRotation` turning its sun to meet the scene's.
  Positive source exposure is recalibrated; an explicitly zero environment
  intensity stays dark. Applying a sun or sky selects realistic lighting and
  automatic exposure, which Studio's viewport also honours.
- A `.pyscene`'s material settings (index of refraction, transmission,
  roughness, two-sidedness) are applied; its exposure-style emissive scale is
  not. The file is read, never run.

## Materials and geometry

- glTF base-color, normal, metallic-roughness (G/B), occlusion (R), and emissive
  textures, including external files, data URIs and embedded GLB buffer views.
- Material color, roughness, metalness, emissive factors and
  `KHR_materials_emissive_strength`; normal scale and occlusion strength.
- OPAQUE, MASK and BLEND alpha modes, mask cutoff in color/depth/shadow passes,
  and double-sided surfaces. Blended surfaces do not cast opaque shadows.
- Authored per-corner normals, inverse-transpose normal transforms, mirrored
  winding, UVs and scene hierarchy. Textured/authored-normal geometry retains
  its triangles instead of collapsing UV or shading boundaries into polygons.
- OBJ/MTL diffuse, normal (`norm`), emissive, roughness and metalness image maps;
  texture paths are resolved relative to the MTL file.
- Distinct materials remain separate parts even with single-model grouping.

DDS textures (BC1–BC7) are kept block-compressed with their own mip chain and
uploaded as they are; devices without BC support decode BC1–BC5 and BC7. TGA and BMP
are rewritten once as PNG. Original PNG/JPEG/DDS bytes are copied into
`assets/Images/imported/`, named by
content hash and indexed in one transaction. Identical textures share one asset,
with full SHA-256 verification on reuse. Imports retain shared compressed bytes
instead of decoding every image to an average color. No source-folder dependency
remains after saving the project.

Surface material rows share GPU storage by value rather than consuming a row
for each instance. Binary place payload version 2 interns repeated geometry
blobs, and the bounded ASTX payload ceiling is 256 MiB. Readers still accept
version 1 place payloads and version 1 meshes; meshes with authored normals use
mesh version 2. Older builds cannot read the new formats. Network protocol 51
carries the added material properties; protocol 52 adds HDR sky properties.

## Verification tools

```sh
# Read and prepare only, reporting texture/geometry sizes and timings.
cargo run --release -p asterune-mesh-import --example inspect -- /path/to/export

# Create a NEW project, import, save, reopen, and check all texture references.
cargo run --release -p asterune-studio --features examples \
  --example import_model -- /path/to/export /path/to/new-project

# Run a saved project through the engine as Play packs it; supports the
# ASTERUNE_CAPTURE_* variables and scripted input (ASTERUNE_INPUT).
cargo run -p asterune-studio --features examples \
  --example preview_project -- /path/to/project
```

The ZM-EX Town export exercises 2,768 parts including its collision mesh,
1,084,821 triangles, 638 source materials and 485 unique textures (97.4 MiB).
It has been imported, saved and reopened with every texture reference resolving.

## Current limits

The default triangle budget is 12 million, counting every placed instance of
shared geometry before building editable parts. Importing a small shared mesh
many times cannot bypass that budget.

The renderer has one UV set and sampler configuration per surface. Base-color
`KHR_texture_transform` is baked into that UV set; maps with different UV sets
or transforms cannot yet retain independent coordinates. Sampling uses repeat
wrapping and linear filtering; differing sampler requests are reported. Vertex
colors, morph target animation, custom material extensions, and exporter-specific entity,
audio and gameplay sidecars are not imported. Textures must be PNG, JPEG, DDS, TGA or BMP, at most 16,384 pixels on either
edge; BC6H DDS needs a GPU with BC support. These are not
claims of complete interchange-format or engine parity.
