# Materials Showcase

What the world's materials can do, in one walkable place: clear coat, brushed
metal, specular tint, sheen, subsurface, glow in nits, the built-in materials'
own channels, glass that bends light, projected decals, transparency without
sorting, a face that catches the light, relief beside a flat twin, a
`SurfaceAppearance`, a pool's caustics, and a meadow of rock and snow down to a
lake.

## Opening and playing it

```sh
cargo run -p asterune-studio -- open engine/dev/places/showcase/materials-showcase
```

Then press Play. The editor's viewport shows the materials; the wind-blown
ripples and the player's own skin shading are drawn in play. Set
the Graphics preset to Quality or Ultra to see everything (relief, refraction
and caustics start at Balanced; transparency without sorting at Quality).

In play, a panel at the bottom left lists the keys:

| Key | |
| --- | --- |
| `V` | Realistic / Classic, to see what the new looks replace |
| `[` `]` | the time of day, half an hour at a time |
| `B` | the wind on and off (ripples) |
| `X` | the decals on and off |

Captions float over each station and show when you are close to it.

## The stations

Around the spawn, which faces north:

| Where | Station |
| --- | --- |
| north row, west to east | clear coat · brushed metal · specular tint · sheen, subsurface and glow |
| far north | the built-in materials: coats, sheen, subsurface, glass and relief with no variant |
| west | glass that bends light · projected decals |
| east | transparency without sorting · a face that catches the light |
| near the spawn | relief beside a flat twin · a `SurfaceAppearance` |
| south | the pool, then the meadow, the lake and the mountains |

## Rebuilding

`scenes/` is generated from `tools/build.astra` and `../tools/Metres.astra`:

```sh
engine/dev/places/showcase/materials-showcase/tools/rebuild.sh
```

A rebuild replaces the place, so edits made in Studio since the last one are
lost. Change the script, or edit in Studio and stop rebuilding.
`assets/images/face.png` is the guide's face.
