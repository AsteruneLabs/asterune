# Entities

Asterune separates game objects into two layers:

- **The instance tree** (`Object`, `Folder`, `Sound`, and others): Every instance has a name, parent, properties, signals, undo support, replication, and an Explorer row. Use it as the default for gameplay objects, interactive elements, and anything numbering up to a few thousand instances.
- **The entity world**: Dense ECS storage for objects numbering in the tens of thousands to millions (foliage, gameplay particles, debris, projectiles, crowds, and boids). An entity is a lightweight ID whose data lives in packed component tables processed in batches on worker threads.

The two layers remain separate and communicate through explicit bridges. Start with instances, and move a system to entities only when object counts outgrow the instance tree.

| | Instance tree | Entity world |
|---|---|---|
| Representation | An `Instance` | A handle: `Entity { index, generation }` |
| Explorer display | One row per instance | Entity count shown on the owning instance |
| Data | Properties, attributes, instance components | Entity components (plain fixed-size data) |
| Behavior | Scripts, signals | Systems processing packed tables |
| Target scale | Up to a few thousand | 10,000 to 10,000,000 similar objects |

## Owners

Every entity belongs to an **owner instance**: the spawner `Object` or the script that created it. Ownership ties entity lifetimes to the scene tree:

- Destroying the owner or removing it from the scene tree despawns its entities. Re-inserting a spawner recreates its entities.
- Explorer displays the owner with its current entity count (for example, `Cubes  1,000,000 entities`), keeping the hierarchy tree compact.

## EntitySpawner

`EntitySpawner` is a built-in component that maintains `Count` entities inside its host `Object` bounds (`Geometry.Size`). Each entity renders as a primitive shape through the instanced mesh pipeline without allocating `Object` instances.

| Field | Description |
|---|---|
| `Enabled` | When false, spawns no entities and despawns existing ones. |
| `Count` | Number of entities to keep alive (maximum 10,000,000). |
| `Shape` | `Enum.Shape`: primitive mesh shape for each entity. |
| `Color` | Surface color of spawned entities. |
| `EntitySize` | Size of each entity in meters. |
| `Speed` | Initial linear speed in meters per second along a random direction. |
| `Spin` | Angular speed in radians per second around a random axis. |
| `Lifetime` | Lifetime in seconds (`0` keeps entities alive until the spawner is removed). Expired entities are replaced. |
| `GravityScale` | Multiplier applied to world gravity. |
| `EntityCount` | Read-only count of currently active entities owned by this spawner. |

Modifying any field or resizing the host box resets the spawner. Moving or rotating the `Object` transforms its entities with it.

```luau
local cubes = Object.empty({
	Position = Vector3.new(0, 20, 0),
	Geometry { Size = Vector3.new(200, 40, 200) },
	EntitySpawner {
		Count = 100000,
		EntitySize = Vector3.new(0.5, 0.5, 0.5),
		Speed = 1.5,
	},
})
cubes.Parent = world
```

## Foliage

`Foliage` manages hundreds of thousands of trees, bushes, and rocks. A single `Foliage` instance stores any number of **foliage types** and their **placements**, which materialize as entities at runtime and in Studio's viewport. Explorer displays the instance with its total entity count.

Each foliage type defines how its placements look and behave:

| Field | Description |
|---|---|
| `shapes` | Up to 4 primitive shapes, each with color, size, offset, and rotation relative to the ground contact point; `sways` enables wind bending on that shape |
| `density` | Placements per 100 m² painted at full brush strength |
| `scale_min`, `scale_max` | Random scale range per placement |
| `align` | Slope alignment (`0` upright, `1` aligned to the ground normal) |
| `wind` | Wind sway amplitude (`0` disables sway) |
| `cull_distance`, `shadow_distance` | Distances in meters beyond which placements stop rendering or casting shadows |
| `trunk_radius`, `trunk_height` | Colliding trunk capsule dimensions (`0` radius disables collision) |
| `template` | Path to the `Object` (for example, `Shared.Oak`) spawned when a placement is promoted/chopped |
| `mesh` | Path to an `Object` whose rendered meshes (up to the 16 largest) replace `shapes`. Edits to the source `Object` update all placements |

Placements are stored as **one binary blob per 64 m cell** at 16 bytes per placement (millimeter-precision position within the cell, rotation, and a 1-byte scale). One million placements occupy roughly 15 MiB on disk.

| Property | Description |
|---|---|
| `StreamDistance` | Distance in meters beyond which cells unload from the client entity world (`0` loads all cells). Servers always keep every cell loaded. |
| `FoliageCount` | Read-only total number of saved placements. |
| `EntityCount` | Read-only count of placements currently loaded in the entity world. |

Trunk capsules collide through a single static physics body per cell. `Foliage:Promote(position, radius?)` finds the nearest templated placement within `radius` meters (default `4`), permanently removes it from the entity world (it does not reappear if its cell streams back in), spawns its template as a dynamic `Object` with a `RigidBody` that falls under physics, and returns that `Object` (or `nil` if none was found).

A `template` or `mesh` anchors at its `Object` frame (pivot) where the placement meets the ground and scales outward from that base.

Placements drawn from a `mesh` wear each rendered `Object`'s surface pictures: color, normal and surface maps, and alpha cutouts (such as foliage needle cards). Placements are drawn in no particular order, so a surface that would blend is cut out instead. Impostor cards of distant placements are taken in those pictures too. Until its pictures load, an `Object` shows its color multiplied by the average of its color map.

```luau
-- Where an axe struck: the nearest tree within 3 m falls.
local tree = world.Forest:Promote(strikePosition, 3)
if tree then
    tree.Name = "ChoppedTree"
end
```

### Painting foliage in Studio

The Terrain tab provides four foliage brushes alongside the terrain sculpting tools:

| Brush | Behavior |
|---|---|
| **Paint** | Populates the brush radius with the active type up to its configured density (scaled by the brush Density slider), respecting minimum spacing between placements. Placements snap to terrain or part tops and tilt according to `align`. Hold Ctrl to erase. |
| **Erase** | Removes placements under the brush (all types or **Only this type**), using brush strength as removal probability. Hold Ctrl to paint. |
| **Thin** | Removes a fraction of placements per stamp, prioritizing the densest areas. |
| **Replace** | Converts placements of a specified type (or any type) to the active type in place while preserving scale. |

Each stroke records as one undo step containing only the modified cells, so undoing a stroke in a million-tree forest rewrites only affected cells. Press `[` and `]` to resize the brush between 2 m and 256 m. If the scene has no `Foliage` instance, the Terrain tab offers a button to add one.

### Foliage in the Terrain panel

Switch the Terrain panel to **Foliage** (`Ground · Layers · Foliage`, or click the placement count in the Terrain tab) to configure foliage types and inspect individual placements:

- **Types**: Lists each type with a preview thumbnail rendered from its shapes and its placement count. Selecting a type sets the active brush type (synchronized with the ribbon). **Add** creates a preset tree, bush, or rock, or generates a type **from the selected Object** (converting its largest rendered shapes anchored at its pivot and assigning the `Object` as its chop template). A type's `⋯` or right-click menu paints with it, duplicates it, or deletes it along with its placements.
- **Settings**: Edits the selected type's shapes (primitive, color, size, offset, rotation, wind sway), density, scale range, slope alignment, wind strength, cull/shadow/impostor-card distances, trunk collider, and chop template. Dragging a slider commits as one undo step.
- **Selecting individual placements**: When no brush is active, clicking a tree, bush, or rock selects and outlines that single placement so you can edit it directly. The panel displays a card for changing its type, scale, and rotation, plus Frame and Delete actions. Pressing `Delete` removes it, with each edit recorded as one undo step.

The console's **Entities** panel inspects the edit-mode entity world while editing (`Foliage` and spawners: owners, archetypes, memory) and switches to the runtime entity world during playtesting. A placement selected in the viewport appears at the top of the panel with all of its components and fields.

## Scripting in Astra

Scripts access the entity world through two globals: `Entity` (built-in component descriptors such as `Entity.Transform` and `Entity.Velocity`) and `Entities` (the runtime library). The API is designed for batch operations: spawning thousands of entities takes a single call, systems execute **once per chunk** (up to a few thousand entities sharing a cell), and bulk queries avoid script-level loops. Single-entity calls (`Entities.get`, `Entities.set`) are meant for occasional lookups and are slow in loops over thousands of entities (see [Performance](#performance)).

### Custom components

A `ComponentDefinition` with `{ world = "Entities" }` targets the entity world. Fields must use plain fixed-size types: `Component.number`, `integer`, `boolean`, `enum`, `vector2`, `vector3`, and `color`. Strings, tables, and instance references are rejected with an error; store variable-size data on instances. Each component can declare at most 32 fields, and an entity can hold at most 64 fields across all attached components (exceeding this limit in `Entities.spawn` or `Entities.add` raises an error).

```luau
-- game.Shared.Components.Boid (a ComponentDefinition)
return Component.define({
    Speed = Component.number(6),
    Flock = Component.integer(),
    Mood = Component.enum({ "Calm", "Scared" }),
}, { world = "Entities" })
```

Load the definition with `require` and pass the returned descriptor anywhere a built-in component is accepted. Entity components cannot be added to instances (`AddComponent` rejects them), and instance components cannot be added to entities.

### Spawning

`Entities.spawn(count, components, options)` spawns `count` entities and returns the number spawned. Each component entry accepts a field table (unspecified fields keep their defaults), `true` for all defaults, or a `function(i)` returning the fields for the `i`-th entity. `Entities.spawn(components, options)` spawns a single entity and returns its handle.

Every entity is owned by `options.owner`, or by the calling script if omitted. Destroying the owner or removing it from the scene tree despawns its entities, and Explorer displays the owner's entity count.

```luau
local herd = Instance.new("Folder")
herd.Name = "Herd"
herd.Parent = world

local sheep = Entities.mesh(Enum.Shape.Ball, Vector3.new(1, 0.8, 1.4), Color.new(1, 1, 1))
local n = Entities.spawn(500, {
    [Entity.Transform] = function(i)
        return { Position = Vector3.new(i % 25 * 2, 0.5, i // 25 * 2) }
    end,
    [Entity.Velocity] = { Linear = Vector3.new(0.5, 0, 0) },
    [Entity.Mesh] = { Asset = sheep },
}, { owner = herd })
assert(n == 500 and Entities.count(herd) == 500)
```

`Entities.mesh(shape, size, color?)` returns a mesh handle for `Mesh.Asset` using a primitive `Enum.Shape` sized in meters.

When using `function(i)`, the engine reads the returned table immediately on each iteration. Reusing and mutating a single table inside the callback avoids garbage collection overhead during large spawns.

### Single-entity operations

An entity handle has no name, parent, or signals. Once despawned, a handle remains dead and never aliases a newly spawned entity.

```luau
local crate = Entities.spawn({
    [Entity.Transform] = { Position = Vector3.new(0, 4, 0) },
    [Entity.Gravity] = true,
    [Entity.Velocity] = {},
}, { owner = world })

assert(Entities.alive(crate) and Entities.has(crate, Entity.Gravity))
Entities.set(crate, Entity.Velocity, { Linear = Vector3.new(2, 6, 0) })
Entities.add(crate, Entity.Lifetime, { Remaining = 3 })    -- gone in 3 s
print(Entities.get(crate, Entity.Transform).Position)
Entities.remove(crate, Entity.Gravity)
Entities.despawn(crate)
assert(not Entities.alive(crate) and Entities.get(crate, Entity.Transform) == nil)
```

| Call | Behavior |
|---|---|
| `Entities.get(e, C)` | Returns a table of `C`'s field values, or `nil` if missing or dead |
| `Entities.set(e, C, values)` | Updates the named fields; returns `false` if `e` lacks `C` |
| `Entities.add(e, C, values?)` | Attaches `C` (or overwrites its fields if already present) |
| `Entities.remove(e, C)`, `Entities.has(e, C)` | Removes `C` or checks whether `e` has `C` |
| `Entities.alive(e)`, `Entities.despawn(e)` | Checks liveness or despawns `e` |
| `Entities.count(owner?)` | Returns the entity count for `owner`, or for the entire world |

### Queries and bulk changes

`Entities.query(A, B, ...)` matches entities containing all listed components. `:with(...)` and `:without(...)` refine the filter, each returning a new query.

```luau
Entities.spawn(1000, {
    [Entity.Transform] = function(i) return { Position = Vector3.new(i, 0, 0) } end,
    [Entity.Lifetime] = { Remaining = 60 },
}, { owner = world })

local timed = Entities.query(Entity.Transform, Entity.Lifetime)
print(timed:count())                                     -- 1000
timed:set(Entity.Lifetime, { Remaining = 5 })           -- every match, one call
timed:despawnWhere(Entity.Transform, "Scale", "<", 1)    -- none: scale is 1
local gone = Entities.query(Entity.Lifetime):without(Entity.Renderable):despawn()
assert(gone == 1000)
```

`:despawnWhere(C, field, op, value)` compares number, boolean, or enum fields using `<`, `<=`, `>`, `>=`, `==`, or `~=`. `:add(C, values?)` and `:remove(C)` add or remove a component across all matching entities. Because adding or removing components moves entities between archetype tables, avoid performing structural changes every frame.

### Systems

A system runs every frame, invoking its callback once per matching chunk:

```luau
Entities.spawn(2000, {
    [Entity.Transform] = function(i) return { Position = Vector3.new(i % 50, 20, i // 50) } end,
    [Entity.Velocity] = {},
}, { owner = world })

Entities.system("Fall", { phase = "BeforeSimulation" })
    :query(Entity.Transform, Entity.Velocity)
    :writes(Entity.Velocity)
    :eachChunk(function(dt, chunk)
        local position = chunk[Entity.Transform].Position
        local velocity = chunk[Entity.Velocity].Linear
        for i = 1, chunk.count do
            if position[i].Y > 0 then
                velocity[i] -= Vector3.new(0, 9.81 * dt, 0)
            else
                chunk:despawn(i)
            end
        end
    end)
```

- `chunk.count` is the number of entities in the chunk. `chunk[C].Field` returns a 1-based Astra array for that column. Numbers, booleans, enums (as 0-based indices), `Vector3` values, and colors (as vectors) are populated directly as values; rotations (`Transform`) and `Vector2` values allocate userdata and carry higher overhead. Columns populate lazily on first access, so cache them in local variables outside the loop.
- Only components declared in `:writes(...)` are written back after each chunk finishes and marked dirty. A system that only reads positions triggers no GPU buffer uploads. Writing an invalid type raises an error identifying the column and row.
- `chunk.entities[i]` retrieves the entity handle at row `i`. `chunk:despawn(i)` schedules row `i` for despawn after the system completes. Calls to `Entities.spawn`, `despawn`, `add`, and `remove` made inside a system are likewise deferred until the system finishes.
- `phase` selects the frame phase (`BeforeSimulation` by default). Built-in engine systems (`motion`, `lifetime`, etc.) run first in each phase, followed by Astra systems in registration order.
- A system unregisters automatically when its owner (the calling script or `options.owner`) leaves the scene tree. The Profiler's Systems view reports each system's runtime, row count, and component reads and writes.

To run a chunk callback immediately once without registering a per-frame system, call `query:eachChunk(fn)`.

### Parallel systems

A system registered with `parallel = true` from a script inside an `ExecutionGroup` with `ExecutionMode = Enum.ExecutionMode.Parallel` runs at the parallel barrier on that group's worker lane. Systems registered with the same name across multiple parallel groups share work dynamically: each lane claims the next available chunk as it finishes, so slower cores take fewer chunks. Place the same script in up to 8 parallel groups to match available lanes:

```luau
local SOURCE = [[
    Entities.system("Drift", { parallel = true })
        :query(Entity.Transform, Entity.Velocity)
        :writes(Entity.Velocity)
        :eachChunk(function(dt, chunk)
            local velocity = chunk[Entity.Velocity].Linear
            for i = 1, chunk.count do
                velocity[i] *= 0.99
            end
        end)
]]
for lane = 1, 4 do
    local group = Instance.new("ExecutionGroup")
    group.ExecutionMode = Enum.ExecutionMode.Parallel
    group.Parent = world
    local script = Instance.new("Script")
    script.Source = SOURCE
    script.Parent = group
end
```

Parallel systems cannot spawn entities or add/remove components (despawn via `chunk:despawn(i)`) and do not accept a `phase` option.

### Events

Entity systems cannot call instance APIs directly. Instead, they write to named event streams that scripts consume on the main thread after the phase completes, where full instance access is available. Listen per event with `stream.Event:Connect`, or drain all events from the current frame in one array with `stream:read()`. Calling `stream:read()` is faster when hundreds of events occur per frame; it returns events sent this frame from the calling script's Astra state as well as engine streams like `ProjectileHit`:

```luau
local landed = Entities.events("Landed")
landed.Event:Connect(function(event)
    local marker = Object.block({ Physics = "Static", Position = event.Position })
    marker.Parent = world
end)

Entities.spawn({ [Entity.Transform] = { Position = Vector3.new(0, 0, 0) } }, { owner = world })
Entities.system("Report"):query(Entity.Transform):eachChunk(function(dt, chunk)
    local position = chunk[Entity.Transform].Position
    for i = 1, chunk.count do
        if position[i].Y <= 0 then
            landed:send({ Position = position[i] })
        end
    end
end)
```

### Baking

`Entities.bake(object)` compiles an `Object` hierarchy into an `EntityRecipe`: up to 16 rendered meshes merged relative to the `Object` frame, paired with an enclosing box collider. Build a prop once using regular objects, then spawn many copies as entities. Place the recipe in the array part of the component table; named components following it override recipe defaults.

```luau
local rock = Instance.new("Object")
local base = Object.block({ Size = Vector3.new(2, 1, 2), Physics = "Static" })
base.Parent = rock
local top = Object.ball({ Physics = "Static" })
top.Parent = rock
top.LocalPosition = Vector3.new(0, 1, 0)

local recipe = Entities.bake(rock)
Entities.spawn(200, { recipe, [Entity.Transform] = function(i)
    return { Position = Vector3.new(i * 3, 0, 0), Scale = 0.5 + i % 3 * 0.25 }
end }, { owner = world })
```

### Types

`Entities`, `Entity`, and their return types (`EntityQuery`, `EntitySystem`, `EntityChunk`, `EntityEvents`, `EntityRecipe`, `EntityHandle`) are fully typed for the script editor and checked in strict mode.

## Built-in components

All built-in entity components use meters and seconds:

| Component | Fields | Used by |
|---|---|---|
| `Transform` | `Position`, `Rotation`, `Scale` | Nearly all entities |
| `NonUniformScale` | `Scale` (per axis) | Entities requiring non-uniform scaling |
| `Mesh` | `Asset`, `Variant` | Instanced rendering |
| `Renderable` | `Color` (matches `Renderable.Color` on `Object`) | Instanced rendering |
| `Velocity` | `Linear` (m/s), `Angular` (rad/s) | Motion system |
| `Gravity` | `Scale` | Gravity system |
| `Lifetime` | `Remaining` (s) | Lifetime system (despawns at zero) |
| `Collider` | `Shape` (`Ball`, `Capsule`, `Box`, matching `Collider.Shape` on `Object`), `Size` | Physics |
| `Projectile` | `Radius`, `IgnoreOwner` | Swept collision checks (see [Projectiles and debris](#projectiles-and-debris)) |
| `Wind` | `Stiffness`, `Phase` | Foliage sway |
| `LodRange` | `CullDistance` | Distance fade-out and culling |
| `AttachedTo` | `Instance`, `OffsetPosition`, `OffsetRotation`, `OffsetScale` | Follows an `Object` transform |
| `Promotable` | `Template` | Swaps between entity and `Object` instance |

Built-in engine systems run these components every frame in fixed phases: `projectiles`, `gravity`, `motion`, and `lifetime` run in `BeforeSimulation`, and `attach` copies each `AttachedTo` target's transform in `Render`. Any built-in system can be disabled and replaced with a custom system (see [Overriding built-in systems](#overriding-built-in-systems)).

Game-specific behaviors (such as bouncing debris, flocking, or crowd steering) are implemented with custom components and systems as shown below.

### Projectiles and debris

An entity with `Transform`, `Velocity`, and `Projectile` sweeps each frame as a point along its velocity path before `motion` advances it, testing against raycastable colliders and terrain to prevent tunneling at high speeds. On impact, the entity despawns and emits a `ProjectileHit` event containing `Entity`, `Instance` (the hit object), `Position`, and `Normal`. When `IgnoreOwner` is true (the default), the sweep ignores the owner instance and its descendants, so owning projectiles by the weapon or a dedicated folder prevents self-hits. Projectiles owned by `world` ignore nothing.

```luau
local gun = Instance.new("Object")
gun.Parent = world
local wall = Object.block({
    Physics = "Static",
    Size = Vector3.new(1, 20, 20),
    Position = Vector3.new(30, 10, 0),
})
wall.Parent = world

Entities.events("ProjectileHit").Event:Connect(function(hit)
    print(hit.Instance, hit.Position, hit.Normal)
end)
Entities.spawn(20, {
    [Entity.Transform] = function(i) return { Position = Vector3.new(0, 5, i - 10) } end,
    [Entity.Velocity] = { Linear = Vector3.new(400, 0, 0) },
    [Entity.Projectile] = { Radius = 0.05, IgnoreOwner = true },
}, { owner = gun })
```

Debris combines built-in `Gravity` and `Lifetime` with a custom component and system. Because Astra systems run after built-in systems in the same phase, a custom system can resolve floor bounces (here against `Y = 0`) right after `motion`:

```luau
-- game.Shared.Components.Debris (a ComponentDefinition)
return Component.define({
    Radius = Component.number(0.15),
    Restitution = Component.number(0.4),
}, { world = "Entities" })
```

```luau
local Debris = require(game.Shared.Components.Debris)

Entities.spawn(200, {
    [Entity.Transform] = function(i) return { Position = Vector3.new(i % 20, 3, i // 20) } end,
    [Entity.Velocity] = function(i) return { Linear = Vector3.new(math.sin(i), 4, math.cos(i)) } end,
    [Entity.Gravity] = true,
    [Entity.Lifetime] = { Remaining = 5 },
    [Debris] = { Radius = 0.15 },
}, { owner = world })

Entities.system("Bounce", { owner = world })
    :query(Entity.Transform, Entity.Velocity, Debris)
    :writes(Entity.Transform, Entity.Velocity)
    :eachChunk(function(dt, chunk)
        local position, velocity = chunk[Entity.Transform].Position, chunk[Entity.Velocity].Linear
        local radius, restitution = chunk[Debris].Radius, chunk[Debris].Restitution
        for i = 1, chunk.count do
            local p, v = position[i], velocity[i]
            if p.Y < radius[i] and v.Y < 0 then
                position[i] = Vector3.new(p.X, radius[i], p.Z)
                velocity[i] = Vector3.new(v.X * 0.7, -v.Y * restitution[i], v.Z * 0.7)
            end
        end
    end)
```

## Overriding built-in systems

`Entities.override(name, options)` disables a built-in engine system (`"projectiles"`, `"gravity"`, `"motion"`, `"lifetime"`, or `"attach"`) so a custom system can replace it. The override stays active while its owner (the calling script or `options.owner`) remains in the scene tree. When the owner is removed or calls `Entities.restore(name, options)`, the built-in system resumes once no other overrides remain active. `Entities.overridden(name)` returns whether a system is currently overridden, and the Profiler's Systems view marks it as `Overridden`.

```luau
local mover = Instance.new("Folder")
mover.Name = "Mover"
mover.Parent = world

-- Motion with drag, in place of the engine's.
Entities.override("motion", { owner = mover })
Entities.system("DraggedMotion", { owner = mover })
    :query(Entity.Transform, Entity.Velocity)
    :writes(Entity.Transform, Entity.Velocity)
    :eachChunk(function(dt, chunk)
        local position, velocity = chunk[Entity.Transform].Position, chunk[Entity.Velocity].Linear
        local keep = 1 - 0.5 * dt
        for i = 1, chunk.count do
            velocity[i] *= keep
            position[i] += velocity[i] * dt
        end
    end)
assert(Entities.overridden("motion"))

mover:Destroy() -- the engine's motion runs again, and the system stops
```

Overrides apply only to the `World` where they are registered. Overriding a system on the server does not stop clients from running that built-in system on replicated `Server` entities unless a client script also overrides it. Built-in components remain attached with their fields intact for custom systems to read and update (for example, an overridden `Lifetime` no longer decrements automatically).

## Promotion

Entities can swap dynamically into full `Object` instances and back, allowing a crowd of thousands of lightweight entities to promote nearby agents into interactive `Object` instances with `Movement`. `Entities.template(object, options)` registers a promotion template from a stored `Object` (kept outside `world`, such as in `Shared`). Entities carrying `Promotable.Template` promote and demote automatically based on distance:

| Option | Behavior |
|---|---|
| `within` | Horizontal distance in meters from a player character (controlled `Object`, or the local camera) within which the entity promotes |
| `beyond` | Distance in meters from all players/cameras beyond which the instance demotes back to an entity (default `within * 1.25`). The gap between `within` and `beyond` prevents boundary flickering |
| `limit` | Maximum simultaneously promoted instances, favoring the nearest (`0` for no limit, the default). A waiting entity closer than the farthest promoted entity by more than the hysteresis band replaces it |

Promoting clones the template into `world` at the entity's transform. The entity stays alive under its owner, with `Mesh`, `Velocity`, and `Collider` stripped while its `Transform` tracks the `Object`. If the promoted `Object` has a `Movement` component, it continues moving in the entity's direction at the same speed. Demoting restores `Mesh`, `Collider`, and `Velocity` (oriented along the `Movement` direction) at the `Object`'s final position and destroys the `Object`. Promotions and demotions are throttled to at most 8 promotions and 16 demotions per frame to spread spikes over several frames.

```luau
local storage = game:GetService("Shared")
local guard = Instance.new("Object")
guard.Name = "Guard"
local torso = Object.block({ Size = Vector3.new(1, 2, 1) })
torso.Parent = guard
guard.Parent = storage

local post = Instance.new("Folder")
post.Parent = world
local template = Entities.template(guard, { within = 30, beyond = 40, limit = 10 })
local e = Entities.spawn({
    [Entity.Transform] = { Position = Vector3.new(5, 1, 0) },
    [Entity.Promotable] = { Template = template },
}, { owner = post })

-- By a script, now: it stays promoted until a script demotes it.
local model = Entities.promote(e)
assert(Entities.promoted(e) == model and Entities.promoted(model) == e)
assert(Entities.demote(model) and Entities.promoted(e) == nil)
```

`Entities.events("Promoted")` and `Entities.events("Demoted")` notify scripts after the phase with `Entity` and `Instance` (on demotion, the destroyed `Object`). `Foliage` placements do not participate in distance-based promotion; promote them explicitly via `Foliage:Promote`.

## Networking and replication

Entity replication is configured per spawn using `options.mode`:

| Mode | Behavior | Use cases |
|---|---|---|
| `"Local"` (default) | Simulated independently on each peer; nothing replicates | Cosmetic debris, client-side effects, server-only simulation |
| `"Saved"` | Loaded from the scene file on every peer (such as `Foliage`); only removals (chopped placements) replicate | Static foliage |
| `"Server"` | Simulated on the server and streamed to each client near its character | Crowds, authoritative projectiles |

```luau
local volley = Instance.new("Folder")
volley.Name = "Volley"
volley.Parent = world
Entities.spawn(200, {
    [Entity.Transform] = function(i) return { Position = Vector3.new(i % 20, 30, i // 20) } end,
    [Entity.Velocity] = { Linear = Vector3.new(0, 4, 12) },
    [Entity.Gravity] = true,
    [Entity.Projectile] = { Radius = 0.1 },
    [Entity.Lifetime] = { Remaining = 10 },
}, { owner = volley, mode = "Server" })
```

Only the server can spawn `Server` entities; calling this on a client raises an error.

Each client receives `Server` entities within the 64 m cell containing its character plus two cells in every direction. The server sends initial spawns (components, position, velocity), despawns, and periodic position and velocity corrections. Between updates, the client simulates its local copies with the built-in systems (gravity, motion, lifetime, and projectile sweeps), so ballistic trajectories predict locally and client-side `ProjectileHit` events can trigger visual or audio effects. Client copies are owned by `world`.

Bandwidth is capped at 128 KiB/s per client for `Server` entities. Each replication pass sends pending despawns first, then spawns ordered by nearest cell, then corrections. Updates exceeding the budget wait for the next pass, so distant entities thin out before nearby ones. Positions quantize to 1 millimeter and velocities to 1 centimeter per second. Mesh definitions replicate once per client; server-only handles (`Promotable.Template`, `AttachedTo.Instance`, and `Entity` reference fields) are transmitted raw and are not valid on clients.

## Rendering

Entities with `Transform` and `Mesh` render through the instanced mesh pipeline. Each chunk owns a contiguous slot range in a shared GPU buffer, uploading only modified component columns (for example, moving entities upload only transforms). A compute pass culls every entity against the view frustum, its `LodRange`, and sun shadow bounds. Instanced entities cast and receive shadows and generate motion vectors for temporal anti-aliasing. Small entities render only into nearby shadow cascades to keep sun shadow map costs low.

The renderer crossfades between mesh LODs and distant impostors. Meshes built from narrow separate blades (such as grass tufts) automatically generate simplified LODs, each with half the blades at twice the width to maintain visual density. Each level activates when blades narrow to 1.5 pixels on screen regardless of scale or zoom. This prevents sub-pixel breakup during camera motion. At a cull or shadow distance limit, the entity or shadow fades out over 30% of the configured distance. `Scale` and `Wind.Phase` stagger fade endpoints between 75% and 100% so dense vegetation thins gradually.

## Inspection and profiling

- **Explorer**: Owner instances display their active entity count.
- **Profiler → Systems**: Lists entity systems with their phase, execution time, rows visited, and component reads/writes. Systems in the same phase accessing the same component run sequentially in registration order and annotate the dependency (for example, `after motion (Transform)`).
- **Profiler → Entities**: Inspects the active entity world: owners and counts, archetypes and chunks, memory usage per component, and per-phase entity execution time.

## Performance

Typical per-entity cost for a flocking kernel reading position and velocity and writing velocity on desktop hardware:

| Approach | ns per entity |
| --- | --- |
| Rust (built-in engine system) | 6.5 |
| Astra, per chunk (`Entities.system`) | 38.7 |
| Astra, per chunk, 8 Parallel `ExecutionGroup`s | 4.5 |
| Astra, per entity (`Entities.get` / `Entities.set`) | 3,233 |
| Instance components on `Object`s (`Query`) | 337 |
| `Tags:GetTagged` with attributes | 558 |
