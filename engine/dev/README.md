# Development material

Nothing here ships. It is the other half of the rule that governs
[`../assets`](../assets/README.md): if a file is embedded in the client it lives
there, and if it is not, it lives here.

| Directory | What it holds |
| --- | --- |
| `places/demos/` | The two headline scenes, `aurora-terraces` and `scenic-demo`. Big, slow and deliberately pretty — they are what the renderer is profiled and photographed against. |
| `places/lighting/` | Scenes built to expose lighting and shadow defects. See [`places/lighting/README.md`](places/lighting/README.md). |
| `places/water/` | The same for the water surface. See [`places/water/README.md`](places/water/README.md). |
| `places/performance/` | Nine deterministic client stress workloads and a paired benchmark runner. See [`places/performance/README.md`](places/performance/README.md). |
| `places/audio/` | `00-sound-range.astra`: every sound the client carries, laid out as stations you can walk plus a HUD that reports what actually fired. See [`places/audio/README.md`](places/audio/README.md). |
| `tools/` | Asset import tooling. `class-icons/` rebuilds Studio's class icons in `assets/icons/class/` from Phosphor and the composites in `custom.py`; `mapping.py` is which class wears which. |

Every place here boots under `crates/game-core`'s `places_boot` test, along
with the shipped place and the showcases in `tests/places`, so a place that
raises on load fails CI rather than quietly rendering an empty world.

Run one with the sandbox example, from `engine`:

```sh
ASTERUNE_ENGINE_SCRIPT=dev/places/demos/scenic-demo.astra \
  cargo run --release -p asterune-engine --features examples --example sandbox
```
