# Lighting test places

Scenes built to expose renderer defects rather than to look good. Each is a
plain Astra place the engine can load directly, so a change to the lighting or
shadow path can be photographed from a fixed camera and compared.

Run one with the sandbox example, from `engine`, in a debug build —
a release build ignores `ASTERUNE_ENGINE_SCRIPT`, as it ignores every source
override:

```sh
ASTERUNE_ENGINE_SCRIPT=dev/places/lighting/01-sun-shadows.astra \
  cargo run -p asterune-engine --example sandbox 15
```

Six of these scenes are also shots in the graphics gallery
(`crates/engine/gallery/`), which draws them deterministically in
either build and compares them with the last blessed set.

The argument after `sandbox` becomes `game.Name`; every scene reads it as its
`ClockTime`, so the same shot can be swept from dawn to night.

## Deterministic captures

The engine can render one frame from a fixed camera and exit:

| Variable | Meaning |
| --- | --- |
| `ASTERUNE_CAPTURE_PATH` | PNG to write, then quit |
| `ASTERUNE_CAPTURE_VIEW` | `eyeX,eyeY,eyeZ:targetX,targetY,targetZ` |
| `ASTERUNE_CAPTURE_FRAME` | frames to settle before capturing (default 120) |
| `ASTERUNE_CAPTURE_HIDE_UI` | omit the engine UI overlay |

```sh
ASTERUNE_ENGINE_SCRIPT=…/02-indoor.astra \
ASTERUNE_CAPTURE_PATH=/tmp/indoor.png \
ASTERUNE_CAPTURE_VIEW="-8,14,40:-10,7,-2" \
ASTERUNE_CAPTURE_HIDE_UI=1 \
  ./target/debug/examples/sandbox 15
```

## A trap worth knowing about

The environment probe is captured around the camera and fed back as the diffuse
ambient term, scaled by `Lighting.EnvironmentDiffuseScale`. In a scene with many
bright emitters that feedback is not subtle: `07-modern.astra` at 0.7 washes its
whole basin in the average colour of its own lamps, which looks exactly like a
renderer bug and is not one. A place full of emitters wants a low scale; a
daylit exterior can afford a high one.

## Inspecting the lighting directly

`ASTERUNE_DEBUG_VIEW=<n>` replaces the shaded colour with one term of the
lighting solution, which is usually the fastest way to tell "this looks wrong"
from "this *is* wrong":

| n | View |
| --- | --- |
| 1 | cascade index (red / green / blue / yellow, black = beyond the shadow distance) |
| 2 | sun visibility |
| 3 | shading normal |
| 4 | albedo |
| 5 | incident light on a neutral albedo |
| 6 | skylight visibility from the voxel volume |
| 7 | roughness |
| 8 | screen-space occlusion on its own |
| 9 | visibility of the first local light |
| 10 | motion since last frame (red horizontal, green vertical, blue where either points left or up; black is still) |

Two more knobs matter when hunting shadow problems:
`ASTERUNE_SHADOW_QUALITY` (`low`, `medium`, `high`, `ultra`, or a map size such
as `2048`) sets the map resolution, and
`ASTERUNE_SHADOW_DISTANCE` overrides how far sun shadows are resolved.

## The scenes

| Scene | What it is for |
| --- | --- |
| `01-sun-shadows.astra` | Strong directional sun. A colonnade of pillars thinning from 4 studs to 0.5 (thin-caster dropout), a staircase (bias versus step height), a wall corner under a ceiling slab (leak and contact), spheres at increasing heights above the plaza (contact hardening versus penumbra growth), thin 0.3-stud slabs (peter panning), rotated fins, a pebble row and an 80-stud monolith in one frame (texel size across scales). |
| `02-indoor.astra` | Interiors and the indoor/outdoor boundary: a sealed windowless vault lit only by its own lamp, a hall lit through one doorway, a room lit only through a roof opening, and a corridor running from open sky into full enclosure. This is where an engine that never occludes its ambient term gives itself away. |
| `03-local-lights.astra` | Night. A range/brightness ladder of point lights, a slotted cage that casts thin shadows in every direction at once, three overlapping coloured lights, a spot-light cone-angle ladder, a surface light washing a corner, a very dim and a very bright source side by side, plus an orbiting light and an orbiting caster. |
| `04-materials.astra` | Material response under one controlled light: every material as a sphere and a slab, a reflectance sweep on identical spheres, saturated hues through the tone curve, and an overhang so each row can be read lit and shadowed. |
| `05-scale-and-time.astra` | Scale extremes on a kilometre-wide plain — a 400-stud tower, a 120-stud arch, building-sized blocks receding to the shadow-distance fade, furniture, and a field of sub-stud pebbles — plus a rotating gantry carrying a moving spot light and a rising platform. Sweep `game.Name` from 6 to 20 for the sun-angle series. |
| `07-modern.astra` | The modern lighting set, and the one scene here that is interactive rather than photographic: an `Atmosphere` pooling haze in a basin with a ramp out of it, `Clouds` overhead, automatic exposure across a bright plaza and a dark tunnel, a `DepthOfFieldEffect` down a row of receding markers, a `Temperature` ladder of eight enclosed booths from 2000 K to 9000 K, a `SourceRadius` ladder from a bare bulb to a softbox, an `AreaLight` over a polished floor plus a two-sided panel, and a light hung on an `Attachment` with no fixture. Every feature has a key that turns it off, because a lighting feature is only judged against its own absence; the HUD lists them. |
| `08-sky.astra` | The dome, with as little in front of it as a scene can have: a dark plain, a row of neutral markers and one silhouette. `game.Name` is ClockTime and the latitude is 20, so the sun rises near -X and sets near +X; sweeping 5 to 19 walks dawn, noon, sunset and the twilight after it past a fixed camera, and 0 puts the moon and the galaxy overhead. This is where a change to the scattering model, the star field or the celestial bodies gets photographed. |
| `06-many-lights.astra` | A square grid of up to 4096 point lights over one flat receiver, with every other light source switched off. Unlike the scenes above it is for measuring rather than looking: `game.Name` is the light count, so the spatial hierarchy can be swept against a full-loop reference at a fixed camera. It is the scene behind the local-light scaling benchmark. |
