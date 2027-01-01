# Terrain

`World.Terrain` combines a half-meter-resolution heightfield landscape with 25 cm voxel volumes for caves, overhangs, and sculpted structures. The final surface is evaluated from three stacked layers, with later layers overriding earlier ones:

1. **Base landscape**: Stored heights, base materials, and hydrological flow data.
2. **Procedural Object modifiers**: Hills and craters ([`TerrainStamp`](composition.md)), roadbeds, embankments, and tunnels along curves ([`CurveTerrain`](composition.md)), and carved riverbeds ([Water](water.md)). A `CurveTerrain`'s `Softness` fades the edge of the material it lays and `Breakup` makes that edge wander, as on a worn path. Because modifiers are non-destructive, moving or deleting the `Object` restores the underlying terrain.
3. **Sculpted voxels**: Manually dug caves, overhangs, and built structures.

Near the camera, surface materials add geometric detail: displacement raises stones and crevices (High and Ultra presets), and steep rock fractures into stratified ledges and blocks controlled by each material's **Ruggedness**. At longer distances, mesh resolution steps down with smooth LOD transitions. Terrain textures blend several world-locked scales. Larger patterns dominate at a distance, while smaller patterns reduce visible repetition up close.

## Studio tools

All terrain editing tools live in the **Terrain** tab:

- **Brushes** (`1`–`8`): Add, Subtract, Grow, Erode, Smooth, Flatten, Paint, and Replace. Press `[` and `]` to adjust brush size, hold `Shift` with `[` or `]` to adjust strength, and hold `Ctrl` to invert a brush's action.
- **River**: Click points along the river path, then press `Enter` or double-click to finish (`Backspace` removes the last point; `Esc` cancels).
- **Lake**: Click inside a basin to fill it to its lowest spill point.
- **Sea**: Adds an unbounded sea plane.
- **From land**: Computes drainage rivers and basin lakes directly from the terrain's shape, replacing any previously generated bodies.
- **Stamp**: Places a hill, mountain, ridge, mesa, crater, or heightmap image where you click. Stamps remain editable `Object`s whose transform and **Seed** can be adjusted in the Inspector.
- **Select**: Defines a region box to fill, clear, smooth, copy, rotate, or mirror.
- **Generate**: Procedurally generates a landscape with configurable biomes, elevation, hydraulic **Erosion**, sea level, hollowing, and automatic river/lake placement.
- **Heightmap**: Imports a grayscale image as a landscape.

The **Terrain** panel shows a top-down overview of the terrain. Its **Layers** view organizes:

- **On the land**: All rivers, lakes, seas, stamps, and curve modifiers. Click an entry to select it, toggle the eye icon to hide or disable it, and check warning icons when terrain does not contain a lake.
- **Materials by rule**: Procedural material rules ordered top-to-bottom (higher rules take precedence).
- **Custom materials**: Terrain-specific material layers.

Foliage painting sits alongside the terrain tools (see [Entities](entities.md)).

## Stamps

Once placed, a `TerrainStamp` integrates into the landscape: material rules apply to its slopes, rivers flow down it, sculpt brushes affect it, and roads or riverbeds carve through it. Stamps require an underlying heightfield landscape and have no effect over voxel-only filled ground.

Limits:

- `TerrainStamp`: up to `16,384 m` per axis.
- `CurveTerrain`: up to `1,000 m` wide and deep.

```luau
local mountain = Instance.new("Object")
mountain.Position = Vector3.new(120, 0, -300)
local stamp = mountain:AddComponent(TerrainStamp)
stamp.Shape = Enum.TerrainStampShape.Mountain
stamp.Size = Vector3.new(420, 180, 420)
stamp.Seed = 12
mountain.Parent = world
```

`ReadHeights` returns the stored base heightfield without stamps so heights can be modified and written back without baking stamp offsets into the base layer. `GetHeight` returns the evaluated ground height including stamps and modifiers.

## Procedural material rules

A material **rule** assigns a material wherever terrain matches its filter ranges: slope angle, elevation, water flow accumulation, loose sediment depth, and underlying base material. **Softness** controls transition width at rule boundaries, and **Breakup** adds noise perturbation along edges. Rules evaluate on top of base landscape materials and underneath hand-painted materials, updating automatically as you sculpt.

A **custom material** layer extends a built-in material with a custom tint, [`MaterialVariant`](composition.md), or **Ruggedness** value.

```luau
local terrain = world.Terrain
terrain:SetLayer("Wet slate", {
    Material = Enum.Material.Slate,
    Color = Color.fromRGB(70, 78, 84),
    Ruggedness = 0.8,
})
terrain:SetMaterialRules({
    { Material = Enum.Material.Rock, Slope = NumberRange.new(38, 90) },
    { Material = "Wet slate", Slope = NumberRange.new(38, 90), Flow = NumberRange.new(0.4, 1) },
    { Material = Enum.Material.Snow, Height = NumberRange.new(90, 400), Slope = NumberRange.new(0, 45) },
})
```

Objects that shape terrain can use a layer too: name it in `CurveTerrain.Layer`, `TerrainStamp.Layer`, or `Water.BedLayer`, and it replaces their built-in material. A name the terrain has no layer for logs a warning and keeps the material.

## Generating terrain

Generate terrain from scripts with `terrain:Generate`:

```luau
local box = Region3.new(Vector3.new(-512, -60, -512), Vector3.new(512, 200, 512))
terrain:Generate(box, {
    Seed = 7,
    Biomes = { "Plains", "Hills", "Mountains" },
    BiomeSize = 300,
    Erosion = 0.8,
})
```

Generated valleys connect downhill to the region edge or sea level. Call `TraceWater` to extract natural river paths from the eroded landscape:

```luau
local traced = terrain:TraceWater(box, { SeaLevel = 0, Rivers = 6 })
for _, course in traced.Rivers do
    print(#course.Points, "points,", course.Widths[1], "m wide at source")
end
```

Because hydraulic erosion operates across the entire generation region, adjacent regions only align without height steps when `Erosion = 0`.

Supported biomes are `Plains`, `Hills`, `Mountains`, `Water`, `Dunes`, `Canyons`, `Arctic`, `Marsh`, and `Lavascape`. For large operations that would stall a frame, use `GenerateAsync`, `FillRegionAsync`, `ClearRegionAsync`, and `ReplaceMaterialAsync`; each processes terrain in slabs and returns a job handle.
