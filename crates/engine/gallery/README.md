# Graphics gallery

The gallery renders each scene deterministically and compares the result with a reference image.

```sh
# from engine
cargo run --release -p asterune-engine --features examples --example gallery               # every shot
cargo run --release -p asterune-engine --features examples --example gallery -- tonemapper # names containing "tonemapper"
cargo run --release -p asterune-engine --features examples --example gallery -- --bless   # record goldens
cargo run --release -p asterune-engine --features examples --example gallery -- --quality=medium # every shot at Medium, beside its golden, in target/gallery-medium/
```

Captures go to `target/gallery/`, beside `index.html`: every shot, its golden
and a map of where the two differ.

Most scenes are laid out on a grid of `unit` = 0.28 m, the scale their goldens
were drawn at; sizes and distances in their comments count that unit.

`--release` is incremental: after an engine edit the gallery relinks in
seconds. A shader edit (`crates/render/src/shaders/`) rebuilds nothing at all;
the gallery reads the built-in shaders from the source tree, so rerun it.

## Deterministic rendering

The runner launches a separate engine process for each shot. Shots run sequentially because sharing a GPU can change the output, particularly for the orbiting lamp in the local-lights scene.

| Setting | Behavior |
| --- | --- |
| `ASTERUNE_FIXED_TIMESTEP` | Advances the clock by 1/60 s per frame regardless of elapsed time. Frame 90 represents the same moment on every run. |
| `ASTERUNE_SETTINGS_PATH` | Selects a dedicated settings file pinned to **Ultra** and preserves your personal settings. |
| `ASTERUNE_ANTI_ALIASING` | Selects the method for the shot. Temporal methods accumulate history, so the capture frame matters. |
| `ASTERUNE_CAPTURE_*` | Configures the camera, capture frame, and interface visibility. |
| `GameLaunch::packages` | Empty. The scene loads without a character package body, camera rig, or HUD. |

## Machine-specific reference images

The committed goldens were drawn on one GPU and driver. Other machines can
differ; keep a local baseline when comparing a renderer change. The workflow is:

1. Run the gallery with `--bless` on the starting commit to record a local baseline.
2. After editing the renderer, rerun the gallery. Review the table and contact sheet to check each difference against the intended change.

A comparison counts a pixel as different when any channel moves by more than
6/255; a shot passes when at most 0.2% of its pixels do. Reruns of the same
build match to 0.000% (the motion scene to 0.002%).

## Reference scenes

| Shot | Scene | Description |
| --- | --- | --- |
| `sun-shadows`, `indoor`, `local-lights`, `materials`, `modern`, `sky-sunset` | `engine/dev/places/lighting/*` | The lighting test places — shadows, interiors, local lights, materials, the modern set, the dome |
| `taa-motion`, `taa-motion-{msaa-taa,smaa-t2x}` | `scenes/taa-motion.astra` | A pinwheel over a checkerboard, a fast bar, a slow ball: temporal anti-aliasing must leave no trail and no dirty halo; MSAA + TAA's shorter history and SMAA T2x's two frames smear less |
| `taa-tracking` | `scenes/taa-tracking.astra` | The camera's subject holds still while the world streams past behind it, as when following an avatar: what it uncovers must be background, with no band or trail of dots at its edge |
| `thin-geometry-{taa,msaa-taa,msaa,smaa-t2x,smaa,fxaa}` | `scenes/thin-geometry.astra` | Fences, sub-pixel wires and glints under each anti-aliasing method |
| `tonemapper-*` | `scenes/tonemappers.astra` | Glow parts, colored lamps and plain swatches under each `Enum.Tonemapper` |
| `timelapse-0530` … `timelapse-2200` | `scenes/timelapse.astra` | Bevy's `atmosphere.rs`: the physical sky from before dawn to night, one camera; read in order, nothing may pop |
| `clouds` | `scenes/timelapse.astra` | Volumetric clouds overhead: billows, shaded bases, lit edges |
| `clouds-flight`, `clouds-above`, `clouds-inside` | `scenes/cloud-flight.astra` | Volumetric clouds from a moving camera: at 1.7 km/s under the layer they keep their shape instead of morphing and ghosting; from above they lie over the ground and shade it softly; flying into one, its wall is close by |
| `flight`, `space-view` | `scenes/timelapse.astra` | The camera at 12 km and at 112 km: a marched sky, then the planet's limb against black space |
| `classic-day`, `classic-dusk` | `scenes/classic.astra` | Classic, which the physical sky must leave alone |
| `volumetric-fog` | `scenes/volumetric-fog.astra` | Bevy's `volumetric_fog.rs`: a shaft through a window, a volumetric lamp and spotlight |
| `fog-forest`, `fog-forest-smooth` | `scenes/fog-forest.astra` | A `Fog` over a forest: drifting wisps, a green volumetric lamp's halo, far trees softened by `Diffusion`; `smooth` draws it without froxels and must meet the sky with no seam |
| `fog-volumes` | `scenes/fog-volumes.astra` | Bevy's `fog_volumes.rs`: box, ellipsoid and cylinder `FogVolume`s in a low sun, one glowing |
| `bloom-none`, `bloom-additive`, `bloom-energy` | `scenes/bloom.astra` | Bevy's `bloom_3d.rs`: glowing spheres on black, without bloom, thresholded, and `EnergyConserving` |
| `post-none`, `post-grading`, `post-lens`, `post-bokeh` | `scenes/post-stack.astra` | Bevy's `color_grading.rs` (a `.cube` look and split toning), the lens effects together, and Godot's bokeh depth of field |
| `motion-blur` | `scenes/taa-tracking.astra` | Bevy's `motion_blur.rs`: a camera keeping pace with its subject, the world streaking past |
| `ssr` | `scenes/ssr.astra` | Bevy's `ssr.rs`: things mirrored in a dark polished floor; the argument is its `Reflectance` |
| `mirror-room` | `scenes/mirror-room.astra` | A wall mirror must show the room turned around, walls behind the camera included (a `ReflectionProbe`) |
| `reflection-probes` | `scenes/reflection-probes.astra` | Bevy's `reflection_probes.rs`: a mirror ball among cubes, reflecting the ones behind the camera; `none` drops the probe |
| `pccm` | `scenes/pccm.astra` | Bevy's `pccm.rs`: a glossy cube in a room of colored walls, parallax-corrected; `flat` turns the correction off |
| `rect-lights` | `scenes/rect-lights.astra` | Bevy's `rect_light.rs`: strip, softbox and two-sided panel lights shaded as rectangles (LTC) |
| `light-textures` | `scenes/light-textures.astra` | Bevy's `light_textures.rs`: window and leaves cookies, and three lamps told apart by IES profiles |
| `pcss` | `scenes/pcss.astra` | Bevy's `pcss.rs`: a lamp's `SourceRadius` sets a shadow sharp at contact and soft away from it |
| `contact-shadows` | `scenes/contact-shadows.astra` | Bevy's `contact_shadows.rs`: coins, pencils and a figurine grounded by screen-space shadows; `off` turns the lamp's off |
| `smooth-folds-body`, `smooth-folds-sheet` | `scenes/smooth-folds.astra` | A low sun across the character package's standing mannequin and a corrugated mesh with a single blocker |
| `ssao` | `scenes/ssao.astra` | Bevy's `ssao.rs`: three cubes' inner corner and seams darkened, bounced light in the corner |
| `irradiance-volumes` | `scenes/window-room.astra` | Bevy's `irradiance_volumes.rs`: a room lit only through a window, after its `LightProbeVolume` is baked; any other argument leaves the volume out |
| `irradiance-volumes-fog` | `scenes/window-room.astra` | The same room with a `FogVolume` haze: inside the volume the fog scatters its baked light (and the sunbeam through the window), not the bright sky outside |
| `probe-leak`, `probe-leak-none` | `scenes/probe-leak.astra` | Two rooms open to the camera under one `LightProbeVolume`, a red lamp in the left: the thin wall between them keeps the red out of the right room (probe visibility), and probes inside the floor and wall are moved out; `none` leaves the volume out |
| `lighting-scenarios`, `-dim`, `-off` | `scenes/lighting-scenarios.astra` | A room in afternoon light under one `LightProbeVolume`, two warm lamps in a `LightingScenario` named Lamps: on, at a third, off. The bake keeps the lamps' share of the bounce light apart, so it follows the scenario with no rebake |
| `underwater` | `scenes/underwater.astra` | The lake a camera is in as a medium lit by the froxels: bright shallows, a dark deep end, the surface from below |
| `clearcoat`, `clearcoat-none` | `scenes/clearcoat.astra` | Bevy's `clearcoat.rs`: car paint over rough metal, a coated white ball, lacquered gold beside bare gold — each a `MaterialVariant` with `Clearcoat`; `none` takes the coats off |
| `anisotropy` | `scenes/anisotropy.astra` | Bevy's `anisotropy.rs`: brushed metal whose highlight stretches across the grain, round a sphere, over one, and turning on a disc |
| `specular-tint` | `scenes/specular-tint.astra` | Bevy's `specular_tint.rs`: one black glossy plastic reflecting white, red, green, blue and gold (`SpecularTint`) |
| `surfaces` | `scenes/surfaces.astra` | Material 2's other channels: velvet sheen, wax and skin subsurface, emission in nits, tiling break, and a `SurfaceAppearance` |
| `transmission`, `transmission-flat` | `scenes/transmission.astra` | Bevy's `transmission.rs`: clear, thick, frosted, bottle and diamond glass refracting a backdrop through their `Thickness`; `flat` sets `Transmission` to 0 |
| `parallax-mapping`, `parallax-flat` | `scenes/parallax-mapping.astra` | Bevy's `parallax_mapping.rs`: the modern set's Brick and Cobblestone marched through their heights on flat faces; `flat` sets `ParallaxDepth` to 0 |
| `clustered-decals` | `scenes/clustered-decals.astra` | Bevy's `clustered_decals.rs`: a crack round a corner from a box looking into it, a glossy puddle, grime on a crate and a road arrow painted over the puddle by `SortOrder` |
| `order-independent-transparency` | `scenes/order-independent-transparency.astra` | Bevy's `order_independent_transparency.rs`: interpenetrating spheres and crossed panes, composited in any order at High and Ultra |
| `viewmodel` | `scenes/viewmodel.astra` | A first-person viewmodel pushed into a wall: drawn over the world with its own depth (docs/guides/render-layers.md), its pieces hiding each other, and no shadow of it on the floor or wall |
| `terrain-vista`, `terrain-vista-near` | `scenes/terrain-vista.astra` | A vista of Objects in the modern set: hills, mountains and boulders to the horizon |
| `terrain-valley`, `terrain-shore`, `terrain-river`, `terrain-falls`, `terrain-falls-behind` | `engine/dev/places/showcase/terrain-showcase` | The terrain showcase from five spots: eroded mountains and stamped walls, rock shaped along its beds, material rules, a path along a curve, foliage, a river, its falls from before and behind, and the sea. Plants and running water differ a little from run to run, so they allow 2% |
| `terrain-materials` | `scenes/terrain-materials.astra` | Every solid terrain material on its own mound: what the materials' colors are tuned on |
| `pool` | `scenes/pool.astra` | Caustics from the water's own surface: a pale pool floor under a network of focused sunlight, moving with the ripples |
| `particles` | `scenes/particles.astra` | GPU particles (Godot's `GPUParticles3D` demos): sparks bouncing off the floor and wall and throwing embers (a sub-emitter on collision), rain dying in splashes, lit flipbook smoke over a fire that glows into the haze, sparkles held by a `ParticleAttractor`; `cpu` turns the GPU-only features off. Sub-emissions are not in a fixed order, so it allows 1% |
| `beams` | `scenes/beams.astra` | `Beam` and `Trail` as GPU ribbons: an arc bent by its `CurveSize`s blooming through `Brightness`, a camera-facing laser with a wrapped, scrolling texture, a flat ribbon with color and transparency sequences, and trails behind spinning blades (one light tapering by `WidthScale`, one lit smoke) |
| `city-street`, `city-aerial` | `scenes/city.astra` | A city of 100,000 static Objects (the argument is the count), from the street where almost all of it is hidden and from the air where almost all of it is in view: what the scale work is measured on |
| `lamps` | `scenes/lamps.astra` | A night market under 1,000 lamps (the argument is the count): what the light tree and clustered lighting are measured on |
| `lod-path`, `lod-forest` | `scenes/lod.astra` | Levels of detail: dense boulders simplified on import and swapped by size on screen, bushes gone past their `VisibilityRange`, 400 trees turning to impostors past 25 m |
| `upscale-temporal`, `upscale-spatial` | `scenes/thin-geometry.astra` | `thin-geometry` drawn at 67% of the frame and upscaled: temporally with TAA (the resolve, `temporal_resolve.wgsl`, at display resolution), spatially with FXAA (Lanczos + RCAS) |
| `particle-storm` | `scenes/particle-storm.astra` | Fifty thousand particles bouncing off the floor: the GPU simulation's budget (under 2 ms at Ultra); the argument is the count |
| `hangar`, `hangar-door`, `colonnade`, `colonnade-spheres`, `light-lab`, `plinths-sun`, `thin-room`, `lens-flares`, `light-lab-lens` | `scenes/hangar.astra`, `colonnade.astra`, `light-lab.astra`, `plinths.astra`, `thin-room.astra`, `lens-flares.astra` (on `scenes/kit/blockout.astra`) | Unreal-style blockouts built only to exercise rendering: sun shafts and bounce light in a hangar, a form-tie concrete colonnade, a night light lab, a roughness ramp in sun and shade, a room lit through one slit, lens flares |
| `translucency`, `translucency-night` | `scenes/translucency.astra` | Subsurface transmission toward a low sun, and at night from a bulb and a spot behind: leaves, candles of three widths, a jade wedge, a thick block, a leaf in shadow (`off` / `night-off` set Subsurface 0) |
| `pool-msaa`, `transmission-msaa`, `translucency-msaa`, `order-independent-transparency-msaa`, `viewmodel-msaa` | as their shots | The tile GPU path: multisampled, the sky, the resolves water and refraction read, and (`translucency-msaa`) every blended surface are drawn in the opaque pass (`WorldTail`), so a tile GPU stores the multisampled scene once; order-independent transparency and the viewmodel keep their own passes |
| `rain`, `rain-colonnade` | `scenes/rain.astra` | `WetnessEffect` on a street at dusk: wet glossy concrete, puddles mirroring lamps and neon, a dry walkway under a colonnade (`dry` leaves the effect out) |
| `plinths-snow` | `scenes/plinths.astra` (argument `snow`) | `SnowEffect`: snow on upward faces open to the sky, bare under the canopy |
| `new-place` | `scenes/new-place.astra` | A brand-new place as Studio makes it — Realistic, ACES, automatic exposure, the new-place Atmosphere and Clouds, the template's gray ground — and a few Objects in the default materials: the first impression |
| `vista`, `vista-air` | `scenes/vista.astra` | A plain to the 2.4 km draw distance in a low sun: towers and mesas out to 2 km standing on their long shadows (the far shadow cascade; `ASTERUNE_FAR_SHADOWS=0` for without), the far field fading into the sky at the draw distance |

The white furnace unit test in `render/tests/energy.rs` measures energy numerically.

## Custom scene captures

The runner draws any scene when `ASTERUNE_GALLERY_SCENE` names it (relative to the
repository root, or absolute), with `ASTERUNE_GALLERY_ARGUMENT` as its
`game.Name`. Use the standard capture variables to configure the shot.

```sh
# from the repository root, after a release build of the example
echo '{"quality":"ultra"}' > /tmp/ultra.json
ASTERUNE_GALLERY_SCENE=engine/dev/places/lighting/08-sky.astra ASTERUNE_GALLERY_ARGUMENT=17.9 \
ASTERUNE_HEADLESS=1 ASTERUNE_RESOLUTION=960x540 ASTERUNE_FIXED_TIMESTEP=0.016666668 \
ASTERUNE_SETTINGS_PATH=/tmp/ultra.json ASTERUNE_ANTI_ALIASING=taa \
ASTERUNE_CAPTURE_PATH=/tmp/sky.png ASTERUNE_CAPTURE_VIEW=0,20,0:100,30,0 \
ASTERUNE_CAPTURE_FRAME=90 ASTERUNE_CAPTURE_HIDE_UI=1 \
./target/release/examples/gallery
```

A sweep of clock times this way is how the twilight curve in
`render/sky/atmosphere.rs` was fitted: measure the frames, not the maths.

## Shimmer

A single frame cannot show what a moving camera does to fine detail.
`shimmer.py` draws `scenes/shimmer.astra` (fences, wires and a lattice finer
than a pixel, the built-in materials from close up to grazing, glossy balls,
far facades) for 41 frames of each camera motion under each method, and a
reference at three times the resolution, and prints how much each run
flickers about the reference and how sharp it is:

```sh
python3 crates/engine/gallery/shimmer.py                     # every motion and method
python3 crates/engine/gallery/shimmer.py strafe,dolly taa,off
```

The script header describes the metrics and how to fit the 2880×1620 reference window on a smaller desktop.

## Popping

`popping.py` measures how much levels of detail and shadows show as they change
in the terrain showcase: it draws each view twice with the camera still, the
second time with the levels chosen for an eye that walks on
(`ASTERUNE_LOD_WALK`), and compares the two over time:

```sh
cargo build --release -p asterune-engine --features examples --example gallery
python3 crates/engine/gallery/popping.py                     # every view
python3 crates/engine/gallery/popping.py valley,falls --bin before after
```

The script header defines the metrics. A binary built with
`ASTERUNE_EMBED_SHADERS=1` keeps its shaders, so two copies can be compared.

## Variants

`compare-variants.sh` renders the interior and blockout scenes once per
variant of the renderer's environment (by default without and with dynamic
global illumination) and puts each pair side by side under
`target/gallery-compare/`:

```sh
crates/engine/gallery/compare-variants.sh                     # every view
crates/engine/gallery/compare-variants.sh hangar off=ASTERUNE_DYNAMIC_GI=0 on=ASTERUNE_DYNAMIC_GI=1
```

## Adding a shot

A scene is an ordinary Astra place script — build parts, set `Lighting` — that
reads `game.Name` for whatever it varies (a clock time, a tonemapper). Put new
ones in `scenes/`, add a `Shot` to the table in `examples/gallery.rs`, run
`--bless` for it, and look at the capture before trusting it. Where Bevy has an
example of the same feature (`examples/3d/*.rs`), build the same scene, so the
two can be put side by side.
