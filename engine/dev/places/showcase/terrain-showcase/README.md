# Terrain Showcase

One valley with what the ground and the water can do in it: a fjord between
eroded mountains, a river that falls 58 metres and runs down to the sea, and
a cabin, a bridge and a jetty beside it.

## Opening and playing it

```sh
cargo run -p asterune-studio -- open engine/dev/places/showcase/terrain-showcase
```

Then press Play. You start on the jetty; the path leads past the cabin, over
the bridge, and up to the falls. Water in motion, spray and the boat's wake
show in play. Set the Graphics preset to Quality or Ultra for the ground's
relief.

By day the clouds are of two kinds: volumetric cumulus, and behind them the
high cloud of a photographed sky (`Clouds.HighImage`).

## What to look at

| Where | What it shows |
| --- | --- |
| the mountains | `Terrain:Generate` with erosion, and five `TerrainStamp`s for the valley's walls |
| their faces | rock shaped along its beds (`Ruggedness`), and rules that lay grass, shingle, wet rock and snow by slope, height and running water |
| the river | a `Water` along a curve, its bed cut into the ground; it is solved over the land, so it quickens in the narrows and turns white where it drops |
| its banks | gravel, mossy stones and turf painted over each other, and materials that run into one another in patches |
| the falls | walk in behind them: the hollow is dug under the river. The spray over the pool is two `FogVolume`s |
| the high lake, the sea | `Water` that finds its own shore; the sea's waves break on it |
| the point | a sea arch dug through a stamp |
| the path | `CurveTerrain`, flattening the ground along a curve, its edges worn (`Softness`, `Breakup`) |
| the cabin, the bridge, the jetty, the lamps | imported models in the project's own pictures; the lamps are lit |
| the tarn, above the cabin | `Live` water behind an earth dam. Hold the prompt on the dam to open it |
| the boat | sails a loop off the jetty, and leaves a wake |
| the meadows and woods | twenty kinds of `Foliage` by material, slope and height, in cut-out pictures, and spruces and oaks that turn into impostors |

## Building it again

The scene is made by scripts, and edits made in Studio are lost when they run:

```sh
engine/dev/places/showcase/terrain-showcase/tools/rebuild.sh
```

| File | |
| --- | --- |
| `tools/build.astra` | the land, the water, and what stands on it |
| `tools/plants.json` | what grows where, for the `grow_foliage` example |
| `tools/scans.py` | fetches the scans the rest is made of |
| `tools/materials.py`, `tools/materials/ground.json` | the ground's materials: which scan, and how it is graded |
| `tools/highclouds.py` | the picture of the high cloud, of a photographed sky |
| `tools/models/` | the models, as Blender scripts: what people built (`homestead.py`), stones and small plants (`nature.py`), spruces, grasses and flowers (`models.py`) |
| `tools/props.py` | makes `scenes/props` of the models |

Only the first two run by default. `rebuild.sh --models [folder of scans]` runs
them all: it needs Blender, Python with Pillow and NumPy, and about 500 MB for
the scans, which it keeps if it is given a folder.

The oaks (`scenes/props/Oak_*`) were not made by these scripts and are kept
as they are.

## Credits

The scanned surfaces, stones, plants, furnishings and the sky are from
[Poly Haven](https://polyhaven.com), in the public domain (CC0). `tools/scans.py`
names each.
