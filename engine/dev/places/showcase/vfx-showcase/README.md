# VFX and Scale Showcase

Everything Chunk 5 of the modernization plan added, in one walkable place:
GPU particles that collide, splash, stick and light the fog, an attractor,
fireworks from sub-emitters, the four presets, beams and trails, a hall of 400
lanterns for clustered lighting, boulders that lighten with distance, bushes
that go at their range, a forest of impostors, and a city of 19,000 parts for
GPU culling.

## Opening and playing it

```sh
cargo run -p asterune-studio -- open engine/dev/places/showcase/vfx-showcase
```

Then press Play. Set the Graphics preset to Quality or Ultra: below that the
particles are simulated on the CPU, without collisions, attractors or
sub-emitters. Render scale and dynamic resolution are under
Settings ▸ Graphics.

In play, a panel at the bottom left lists the keys:

| Key | |
| --- | --- |
| `P` | the particles off and on |
| `C` | clear every particle |
| `E` | set off the Explosion preset |
| `F` | a volley of fireworks (one goes up every few seconds anyway) |
| `L` | the lanterns off and on |
| `I` | the forest as impostors past 25 m, or every tree whole |
| `[` `]` | the time of day, half an hour at a time |
| `F7` | the frame overlay, with the features over their GPU budget |

Captions float over each station and show when you are close to it.

## The stations

Around the spawn, which faces north:

| Where | Station |
| --- | --- |
| north row, west to east | sparks that bounce · fire in fog with flipbook smoke · an attractor · rain that splashes · fireworks · paint that sticks |
| far north | the Fire, Smoke, Sparkles and Explosion presets |
| west | beams (an arc, a scrolling laser, a ribbon) and trails behind spinning blades |
| east | a hall of 400 lanterns (clustered lighting) — go in through the doorway |
| south | the levels-of-detail path: boulders, bushes and a forest of 600 trees |
| far west | a road to a hill overlooking a city of towers (GPU culling) |

## Rebuilding

`scenes/` is generated from `tools/build.astra` and `../tools/Metres.astra`:

```sh
engine/dev/places/showcase/vfx-showcase/tools/rebuild.sh
```

A rebuild replaces the place, so edits made in Studio since the last one are
lost. Change the script, or edit in Studio and stop rebuilding.
