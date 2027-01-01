# Client stress places

These places run the real client frame loop with deterministic initial populations.
Nothing here ships. From `engine`, launch one with:

```sh
ASTERUNE_ENGINE_SCRIPT=dev/places/performance/static-city.astra \
  cargo run --release -p asterune-engine --features examples --example sandbox
```

| Place | Workload | Primary systems |
| --- | --- | --- |
| `idle` | A baseplate, nothing moving | The frame's fixed cost: what the engine spends doing nothing |
| `static-city` | 6,400 opaque towers | Static batching, sun shadows, collision queries and physics broad phase |
| `read-city` | 1,600 towers, 4,800 property/method reads per frame | Astra, mutation tracking, renderer and physics cache invalidation |
| `moving-parts` | 576 continuously translated/rotated anchored parts | Astra writes, mesh uploads, shadows, colliders and lighting invalidation |
| `physics-yard` | 512 loose bodies relaunched every two seconds | Solver, contacts, active-body rendering and periodic frame spikes |
| `light-storm` | 1,024 occluders, 128 animated shadow lights | Light selection, shadow submission and grid invalidation |
| `particle-storm` | 96 textured emitters, 23,040 particles at equilibrium | Emission, simulation, curves, billboards, sorting, upload and transparency |
| `water-glass` | 64 water tiles, 512 overlapping reflective panes | Water detail, refraction, transparency, shadows and overdraw |
| `gui-wall` | 1,200 labels, 120 changed each frame, 1,080 stable | Layout, text caching, glyph preparation, GUI submission |
| `avatar-crowd` | 64 moving NPC rigs and looping spatial sounds | Characters, animation/joints, rendering, contact queries and audio sync |

`places_boot` checks populations and runs three seconds of script callbacks,
including the physics relaunch. The profiler runner rejects script failures.
The NPC scene uses bundled audio at low volume; it needs a working output device
to measure mixing. It exercises NPC rigs, not remote avatar asset downloads.

## Paired measurements

Build and preserve the baseline sandbox *before* changing client code, then build
the candidate. From the repository root:

```sh
python tools/engine-bench/profile.py /tmp/sandbox-before /tmp/sandbox-after \
  --output /tmp/client-comparison --repeats 3 --seconds 10 --warmup 2000
```

One binary runs a baseline-only sweep. `--scenes` selects names from the table;
`aurora-terraces`, `scenic-demo`, and `fps-mega-stress` also select existing mixed
places. `--camera overview`, `orbit:12`, and `ground:12` exercise different views;
`--resolution 1920x1080` increases GPU load. Each run uses default Ultra settings,
an isolated settings store, no compositor, and no frame readback. Inherited
`ASTERUNE_*` overrides are cleared so a user's frame cap or quality preference
cannot silently change the workload. Other driver environment variables remain
inherited; keep them identical for comparisons.

The runner alternates before/after order, waits for complete JSON, terminates and
reaps each sandbox before starting another, and keeps logs plus binary/scene
hashes. `results.json` holds raw samples; `summary.md` shows medians of the repeated
FPS, 1% low, p95, p99 and standard-deviation measurements. Inspect per-stage times
and workload counters before accepting an improvement. Never run benchmarks in
parallel with builds, tests, or another benchmark.

Warmup is counted in frames; the runner uses at least 5,000 for particles. Ensure particle samples have reached their
three-second equilibrium and physics samples include multiple two-second cycles;
raise `--warmup` for faster hardware. The runner rejects particle samples below 22,000 live particles. Compare particle
counts, not just FPS.
For the existing `fps-mega-stress` place, use `--seconds 24` (or a multiple):
its rain resets every eight seconds. With `--camera orbit:6`, 24 seconds covers
three physics cycles and four camera orbits. Short 12/18-second windows can
sample different fractions of the expensive falling-body cycle.

Moving scenes follow simulation time, so their populations match but their exact
poses need not be identical between builds. Use static views and repeated samples
to reduce that variation.

## Scope of the measurements

`render.*` timers measure CPU preparation/submission, **not individual GPU pass
durations**. Headless FPS is throughput into the graphics queue, not a guarantee
of displayed FPS or input latency. Use windowed runs for presentation pacing and
GPU timestamp/profiler captures for GPU attribution. The stress places do not
exercise network transport, server contention, remote interpolation under loss,
or asset streaming; those require an online session. The game-core distributed
parity suite checks simulation correctness but does not measure network FPS.

Stage names and
parent/child relationships are declared in the
[performance registry](../../../../crates/engine/src/app/performance.rs).

## Mixed workloads and CPU/heap measurements

`mixed-metropolis.astra` and `mixed-foundry.astra` combine all the stress systems
in one world, plus visible grass/rock terrain banks and attachment beams:

| Place | Structures | Animated anchored parts | Loose bodies | NPCs / spatial sounds | Emitters | Lights | HUD labels |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| mixed-metropolis | 2,304 | 128 | 192 | 24 | 64 | 64 | 512 |
| mixed-foundry | 1,024 | 256 | 384 | 32 | 128 | 96 | 768 |

Each also has 12 terrain banks, 16 water tiles, 16 reflective panes and 16 beams.
Generate both fixtures with `python3 tools/engine-bench/make-mixed-scenes.py`.
The same generated scripts run on the frozen before/after client executables.
The runner requires their readiness marker, expected populations, labels, lights
and reserved particle slots; script errors fail a run. GPU particle counters are
**reserved ring slots**, not a readback count of living particles. Warmup is at
least 5,000 frames for these fixtures. Use an even sampling duration to cover
whole two-second relaunch cycles; use a multiple of the camera period for orbits.

The runner now samples Linux process RSS and CPU time at 100 ms intervals over
the trailing measurement window. CPU work per frame includes all process
threads; CPU cores busy can rise when an uncapped client produces more frames.
RSS includes shared/driver mappings, and does not represent GPU VRAM. These
measurements are approximate process-level samples, separate from engine stage
and GPU timestamp measurements.

`runtime_bench` runs the same scripts at a fixed 60 Hz through the shared frame
schedule, with Rust allocation counters. It includes simulation, scripts and GUI
data binding but has no renderer, audio mixer or network transport. It excludes Astra's
C allocator and driver allocations. Freeze both executables and use:

```sh
cargo build --release -p asterune-game-core --features examples --example runtime_bench
python3 tools/engine-bench/runtime-suite.py /tmp/before-runtime /tmp/after-runtime \
  --output /tmp/runtime-results --repeats 3 --frames 480 --warmup 240
```

The offline report generator embeds both suites, metadata and optional PNG scene
captures. Its charts retain individual run dots, negative results, GPU timings,
RSS and CPU work. It evaluates the 30% CPU frame-time target on the geometric
mean of the two new mixed scenes, and explicitly reports an unmet target.

```sh
python3 tools/engine-bench/broad-report.py /tmp/client-results/results.json \
  /tmp/runtime-results/results.json /tmp/metadata.json --output /tmp/report.html
```

For these paired suites, the runner disables the temporary local-avatar spawn
shield in **both** binaries. Otherwise a faster build can enter the sample
before the eight-second shield expires while the slower build samples after it.
Authored effects, NPCs, lights, shadows, particles and quality settings remain
part of the workload. Changing HUD counters use four digits in both builds so
higher frame counts cannot shorten the measured text.
