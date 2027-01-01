# Lighting tables

## `ltc.ktx2`

The linearly transformed cosine tables `SurfaceLight` and `AreaLight` are
shaded with: a 64×64, two-layer Rgba16Float array (zstd-supercompressed KTX2).
Layer 0 holds the four non-trivial entries of the inverse GGX LTC matrix,
layer 1 the lobe's magnitude and Fresnel terms, both indexed by perceptual
roughness and `sqrt(1 - NdotV)`.

- Fit: Heitz, Dupuy, Hill and Neubelt 2016, "Real-Time Polygonal-Light
  Shading with Linearly Transformed Cosines"
  (<https://github.com/selfshadow/ltc_code>, MIT-style licence).
- This file is the one Bevy ships (`crates/bevy_pbr/src/ltc/ltc.ktx2`, MIT OR
  Apache-2.0; generation described in bevyengine/bevy#23737). Used unmodified.

Decoded by `render/lighting/light_textures.rs` at start-up.

## `ies/*.ies`

Five photometric profiles made for this repository in IES LM-63-2002 text,
which `Light.IesProfile` names as `astasset://ies/<name>`, beside any `.ies`
file a place points at by path or URL:

| Name | What it is |
| --- | --- |
| `downlight` | recessed downlight, about a 60° beam |
| `spot-narrow` | narrow spot, about a 15° beam |
| `bollard` | low-glare batwing, nothing above the horizon |
| `sconce` | wall sconce, lighting up and down |
| `wall-wash` | asymmetric wall washer (varies around the axis) |

Vertical angle 0 is the light's own axis — its `Face` — and candela is
normalised to the brightest direction, so `Brightness` keeps its meaning.

## `cookies/*.png`

Three light cookies made for this repository, which `Light.Texture` names as
`astasset://cookies/<name>` beside any image a place points at:

| Name | What it projects |
| --- | --- |
| `window` | a four-paned window in its frame |
| `blinds` | light through slatted blinds |
| `leaves` | dappled sunlight through foliage, faintly warm |

A cookie is projected through a `SpotLight`'s or `SurfaceLight`'s cone, its
top toward the fixture's own "up".
