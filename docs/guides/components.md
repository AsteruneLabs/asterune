# Components

A component attaches typed data to an instance, such as health on an enemy or loot on a crate. A `ComponentDefinition` declares the component's fields, default values, and constraints, and its instance name serves as the component name.

**Instance components** attach to objects in the scene tree and suit gameplay objects that players interact with directly. For tens of thousands or millions of objects (foliage, debris, projectiles, crowds), use **entity components** in the entity world (see [Entities](entities.md)). Both use the same definition format and query shape: add `world = "Entities"` to a definition with fixed-size fields to create an entity component.

## Defining and attaching components

Create a `ComponentDefinition` named `Vitality` under `Shared/Components`:

```luau
return Component.define({
	Current = Component.number(100, { min = 0, doc = "Hit points left" }),
	Max = Component.number(100, { min = 1 }),
	Regen = Component.number(0),
}, {
	on = { "Object" },
	replicate = "All",
	doc = "How much damage this instance can take",
})
```

In Studio, click **+ Component** in the Inspector to create a definition and attach it to the current selection. Component fields appear alongside instance properties and participate in save, undo, and redo. Search `has:Vitality` in the Explorer to find instances carrying the component.

Definitions execute in a restricted data-only environment: they can use `Component`, enums, and value constructors, and cannot access `game`, `world`, `require`, or `task`. File-backed definitions use the `.component.astra` suffix (such as `Vitality.component.astra`; see [Games and scenes](games-and-places.md)).

### Field builders and options

Available field builders are `number`, `integer`, `boolean`, `string`, `enum`, `vector2`, `vector3`, `color`, `udim2`, `transform`, and `ref`.

All field builders accept `doc` (Inspector tooltip), `renamedFrom` (previous field name for migration when loading older scenes), and `predicted = true` (includes the field in a controlled `Object`'s predicted state so it rolls back and resimulates alongside `Movement` on the controlling client). Type-specific options:

- `number`: `min`, `max`, `step`
- `integer`: `min`, `max`
- `string`: `maxLength`
- `ref`: `onDestroy` (behavior when the referenced instance is destroyed)

### Definition options

Pass an optional second table to `Component.define(fields, options)`:

| Option | Values | Description |
| --- | --- | --- |
| `on` | `{ string }` | Restricts attachment to specific instance classes (for example, `{ "Object" }` or `{ "Player" }`). |
| `replicate` | `"All"`, `"Owner"`, `"None"` | Controls which peers receive the component. |
| `requires` | `{ string }` | Companion components that must be present on the same instance. |
| `world` | `"Instances"` (default), `"Entities"` | Targets the scene instance tree or the entity world. |
| `doc` | `string` | Description displayed in the Inspector and autocomplete. |

## Using components from scripts

```luau
local Vitality = require(game.Shared.Components.Vitality)
local enemy = world.Enemy
local health = enemy:AddComponent(Vitality)
health.Current -= 25

if enemy:HasComponent(Vitality) then
	print(enemy:GetComponent(Vitality).Current)
end
```

Built-in components can also be referenced by string name: `crate:HasComponent("Renderable")`.

Call a component definition like a built-in component descriptor to construct specs for instance constructors, composing custom components alongside built-in ones (see [Composition](composition.md)):

```luau
local Vitality = require(game.Shared.Components.Vitality)
local zombie = Object.block { Name = "Zombie", Parent = world, Vitality { Current = 60 } }
```

`AddComponent(definition, initialValues?)` returns the existing or newly attached handle. `GetComponent` returns a handle or `nil`, and `RemoveComponent` detaches the component. Handles expose fields directly along with `Get()` and `Set({ ... })`. Type mismatches raise errors and numeric ranges are enforced. A removed component's handle cannot be reused for another instance's data.

## Player data

A `Player` accepts components like any other instance. Store game-specific player data such as scores, teams, or inventory in component definitions with `on = { "Player" }`, using `replicate = "Owner"` for data visible only to that player. Asterune does not include built-in stats or teams, and `@asterune/hud`'s player list displays only who is connected; games that track scores draw their own scoreboard from their components.

Disable the default player list and nameplates when drawing custom UI:

```luau
local Hud = require("@asterune/hud")
Hud.PlayerList.Enabled = false
Hud.Nameplates.Enabled = false
```

In Rust, call `core_scripts::hud::set_enabled(&mut scene, Piece::PlayerList, false)`.

## Replication and querying

Components replicate alongside their owning instances. A definition stored under `Server` stays private to the server. A replicated definition can restrict visibility with `replicate = "Owner"` or `replicate = "None"`. Server writes replicate to clients; local client writes are not authoritative (see [Multiplayer](multiplayer.md)).

### Single-component signals

`Vitality:GetInstances()` returns all instances carrying the component, and `Vitality.Added`, `Vitality.Removed`, and `Vitality.Changed` notify listeners of lifecycle and field updates.

### Multi-component queries (`Query`)

Use `Query(...)` to iterate over instances matching combinations of components, tags, classes, or change filters:

```luau
local Vitality = require(game.Shared.Components.Vitality)
local Poisoned = require(game.Shared.Components.Poisoned)

local poisonedEnemies = Query(Vitality, Poisoned)
	:with("Enemy") -- tag or component filter
	:without("Invulnerable")
	:isA("Object")
	:within(world.Arena)

for instance, health, poison in poisonedEnemies do
	health.Current = math.max(0, health.Current - poison.DamagePerSecond * dt)
end
```

Query builder and execution methods:

- **Filters**: `:with(...)` (require additional components or tags without yielding their handles), `:without(...)` (exclude components or tags), `:isA(className)`, `:within(ancestor)` (restrict to descendants of `ancestor`), and `:up(component)` (match instances with an ancestor carrying `component`).
- **Change detection**: `:added(component)` (newly attached since last iteration), `:changed(component)` (modified since last iteration), and `:removed()` (instances from which queried components were removed).
- **Results**: Iterate directly with `for instance, comp1, comp2 in query do`, or call `:count()`, `:first()`, and `:collect()`.
