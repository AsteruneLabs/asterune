# Water

Add a `Water` component to an `Object` to create water. The `Form` property controls its shape and behavior.

| Form | Behavior |
| --- | --- |
| `Lake` | Flat surface at the Object's Y position, filling the surrounding terrain basin up to `Reach`. |
| `River` | Follows a curve (on the Object, its parent, or the Object referenced by `Curve`), carving a riverbed and simulating downstream flow. |
| `Sea` | Unbounded flat surface at the Object's Y position. |
| `Pool` | Uses the Object's own `Geometry` (rendered with material `Water`) and `Collider` (material `Water`). |

Studio's **Insert** menu provides presets for Lake, River, Sea, and Water volume (a `Pool` without geometry until you assign a shape), matching `Object.lake()`, `Object.river()`, `Object.sea()`, and `Object.waterVolume()`.

In Studio's **Terrain** tab, you can click out river paths directly on the ground, click basins to create lakes, or run **From land** to generate rivers and lakes from terrain drainage (see [Terrain](terrain.md)).

Lakes, rivers, and seas automatically conform to terrain. Moving a water `Object` or editing terrain underneath recomputes the water surface in the background. Water meshes are not serialized into scene files; they are regenerated from terrain and component properties on load.

## Rivers

A river flows from the higher end of its curve to the lower end and never flows uphill: if the curve rises along its path, the riverbed remains level. Flow is solved as shallow water over the carved bed, so the current accelerates through narrow channels and steep drops, slows in deep pools, swings toward outer bends, forms eddies behind obstacles, and carries foam downstream from turbulent zones. Over cliffs, falling water accelerates with drop height.

When a river reaches a lake or sea, its surface blends smoothly without a step and sea water enters the river mouth; widen the final curve points to form an estuary. Under a lake or sea the riverbed grows shallower and ends where the water is as deep as the river, so a curve may run on into open water. Intersecting rivers do not merge with each other.

| Property | Default | Range | Description |
| --- | --- | --- | --- |
| `Width` | `10` | `0.5`–`400` | Base width in meters (multiplied by per-point curve width). |
| `Depth` | `1.5` | `0`–`50` | Carve depth into terrain; `0` leaves terrain unmodified. |
| `Speed` | `1.5` | `0.05`–`12` | Flow speed in meters per second on gentle slopes (faster on steep sections). |
| `Bank` | `4` | `0`–`100` | Transition width outside the river edges where terrain blends back to original height. |
| `BedMaterial` | `Ground` | `Material` | Material painted along the carved riverbed. |
| `BedLayer` | `""` | `string` | Terrain layer ([`SetLayer`](terrain.md#procedural-material-rules)) to paint instead of `BedMaterial`. |
| `Curve` | `nil` | `Object` | External Object supplying the river's curve. |

Lakes have one form-specific property: `Reach` (default `200`, range `1`–`2000`), setting the maximum horizontal flood radius in meters from the Object. Open basins stop at `Reach`.

Steep river segments produce whitewater rapids aligned with the current, and abrupt drops form waterfalls with mist and spray at the base.

## Live water

By default, water snaps immediately to its settled state when terrain changes. Enabling `Live` on a `Lake` or `River` simulates fluid redistribution dynamically during play: breaching a lake bank drains the lake across lower terrain into downstream basins, and damming a river causes water to back up and reroute.

```luau
lake:GetComponent(Water).Live = true
-- Later, breach the dam:
world.Terrain:FillBall(dam.Position, 6, Enum.Material.Air)
```

Live water only simulates after a terrain disturbance and returns to sleep once settled, so undisturbed live bodies have zero ongoing cost. The server runs the simulation and replicates state to all clients, including late joiners. Rigid bodies float and drift on live water, characters swim in it, and `World:SampleWater` queries it like static water.

`Live` is off by default and has the following constraints:

- Only terrain edits interact with live water; rigid Objects do not block flow.
- Displaced water state is not saved with the scene.
- A lake drains at a single uniform surface elevation even if it splits into separate pools, and rivers flowing into a lake do not raise its level.
- Separate water bodies that touch do not merge into one.
- Simulation uses a single floor height per horizontal cell: a tunnel starting underneath a shelf of the lakebed will not drain the lake unless opened up to the shore.
- Escaped water spreads up to 20 hectares (5 hectares for rivers narrower than 6 m); water beyond that boundary is discarded.
- Terrain edits spanning more than `96 m` along both horizontal axes simultaneously trigger an immediate full resettle.

In Studio's editor viewport, water always settles immediately; live simulation runs during playtests and exported games.

## Shores

As lake and sea waves enter shallow water, they slow down, refract toward the shoreline, steepen, break, and wash back out. `WaveSize` controls wave height and `ShoreFoam` controls surf intensity.

Terrain along the shoreline darkens and glistens as high as waves reach. `Pool` water does not wet adjacent terrain.

## Wakes, splashes, and sound

Moving `Object`s within `32 m` of the camera disturb the water surface: impacts and bobbing `Object`s create expanding rings, fast-moving `Object`s trail a wake with white foam at high speed, and currents generate wakes around stationary obstacles. Wakes slow in shallow water and run up to the shore. Because wakes are visual-only effects (disabled at **Low** quality), they exert no buoyancy force.

Objects falling into water trigger splashes scaled by fall height. Waterfalls, rivers, and breaking shores emit positional audio from their nearest point to the listener, scaled by drop volume/height, flow speed/turbulence, and `WaveSize` respectively. `SoundVolume` (default `1`, range `0`–`4`) scales a body's audio level (`0` mutes it).

## Appearance

Each water body configures its own visual properties:

| Property | Default | Range | Description |
| --- | --- | --- | --- |
| `Color` | `(13, 84, 92)` | `Color` | Deep water absorption color viewed from above. |
| `Transparency` | `0.3` | `0`–`1` | Visibility depth into the water; `1` is clearest. |
| `WaveSize` | `0.042` | `0`–`0.5` | Swell height in meters (`0.04` calm lake, `0.22` rough sea, `0.42` storm). |
| `WaveSpeed` | `2.8` | `0`–`25` | Animation time scale (`2.8` matches deep-water physics; `0` freezes waves). |
| `WaveLength` | `0` | `0`–`500` | Wavelength in meters from crest to crest; `0` derives from `WaveSize`. |
| `WaveDirection` | `(0, 0, 0)` | `Vector3` | Propagation direction (Y ignored); zero follows scene wind. |
| `WaveSpread` | `0.5` | `0`–`1` | Directional focus: `0` is isotropic chop, `1` is a single swell direction. |
| `Choppiness` | `1` | `0`–`2` | Horizontal crest pinching (clamped internally to prevent self-intersection). |
| `Ripples` | `1` | `0`–`4` | Fine surface ripples riding on the main swell (`0` is glassy). |
| `Reflectance` | `1` | `0`–`1` | Strength of sky and world reflections. |
| `Roughness` | `0` | `0`–`1` | Surface roughness (`0` mirror, `1` matte). |
| `Refraction` | `1` | `0`–`4` | Distortion strength of underwater geometry. |
| `Caustics` | `1` | `0`–`4` | Intensity of focused sunlight patterns on underwater surfaces. |
| `Scattering` | `1` | `0`–`4` | Subsurface sunlight glow through backlit wave crests. |
| `ScatterColor` | `(26, 184, 158)` | `Color` | Color of subsurface scattering glow. |
| `Foam` | `1` | `0`–`4` | Whitecap and rapid foam coverage (below `1` reduces foam; above `1` breaks gentler crests). |
| `ShoreFoam` | `1` | `0`–`4` | Surf foam where water meets terrain and Objects. |
| `FoamColor` | `(255, 255, 255)` | `Color` | Foam tint color. |

Out-of-range values are clamped, and properties left at defaults are omitted from saved scene files.

Ocean waves are generated via a GPU inverse FFT each frame across three tiling 256×256 cascades (height, slope, and foam). One spectrum is evaluated per scene using the roughest water body's settings; other bodies scale and rotate that output to match their own parameters, except `WaveSpeed` and `WaveSpread`, which are shared from the roughest body. Currents advect the wave pattern downstream.

## Scripting

```luau
-- Stormy sea moving south
local sea = Object.sea()
sea.Position = Vector3.new(0, 4, 0)
sea.Parent = world
local water = sea:GetComponent(Water)
water.WaveSize = 0.36
water.WaveDirection = Vector3.new(0, 0, 1)
water.WaveSpread = 0.9
water.Foam = 2.5

-- River following an external Curve Object
local river = Instance.new("Object", world)
river:AddComponent(Water, {
    Form = Enum.WaterForm.River,
    Curve = world.Course,
    Width = 14,
    Speed = 2.5,
})
```

Query water height, depth, and velocity at any point with `World:SampleWater(position, above?)`:

```luau
local found = world:SampleWater(body.Position)
if found then
    print(found.Object.Name, found.Height, found.Depth, found.Velocity)
end
```

`SampleWater` returns `nil` if no water is present. Otherwise, `Height` is the live wave-displaced surface elevation, `Depth` is the still-water depth, and `Velocity` is the current in meters per second. Passing `above` also detects water up to that many meters below `position`.

Downward raycasts hit lakes, rivers, and seas with material `Water` unless `RaycastParams.IgnoreWater` is set. Swept shape casts pass through water.

Rigid bodies float according to their density, bob on waves, and drift with currents; characters automatically transition to swimming. For `Pool` bodies, current velocity comes from `Collider.SurfaceVelocity`. Because wave simulation is synchronized across the server and clients, floating Objects experience identical wave motion for all players. Waves smaller than a few centimeters and breaking shore waves are visual only.

Water properties support standard tweening:

```luau
local Tweens = game:GetService("Tweens")
Tweens:Create(water, TweenInfo.new(20), { WaveSize = 0.33, Foam = 2 }):Play()
```
