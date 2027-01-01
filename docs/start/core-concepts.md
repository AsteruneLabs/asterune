# Core concepts

This page introduces the foundational concepts used throughout the rest of the documentation.

## Projects and scenes

A **project** represents one game. Its directory contains `asterune.json`, scripts, assets, and scenes.

A **scene** is any saved hierarchy, such as a level, door, prop, or menu. Scenes can be nested inside other scenes. Editing a source scene updates every instance of it across your project while preserving per-instance overrides. See [Games and scenes](../guides/games-and-places.md).

## Instances

Everything in a running game is an **instance** arranged in a parent-child tree, shown in Studio's Explorer.

Each instance has a class (such as `Object`, `Sound`, or `TextLabel`) that defines its properties, methods, and events. Create instances in code with `Instance.new`:

```luau
local folder = Instance.new("Folder", { Name = "Coins", Parent = game.World })
```

You can also store custom key-value data on any instance using **attributes**, and label instances with **tags** to query them later.

## Objects and components

Any 3D entity in the world is an `Object`. On its own, an `Object` only carries a position and rotation; **components** add appearance, physics, and behavior:

| Component | Purpose |
| --- | --- |
| `Geometry` | Shape and dimensions |
| `Renderable` | Color and material |
| `Collider` | Collision volume |
| `RigidBody` | Mass and physical simulation |
| `Trigger` | Overlap detection events |

UI elements use components in the same way for rounded corners, layouts, and shadows. You can also [define custom components](../guides/components.md) for game-specific state such as health or inventories.

A **recipe** constructs an `Object` with a preset group of components in one call:

```luau
local crate = Object.block { Parent = game.World, Position = Vector3.new(0, 10, 0) }
crate:GetComponent(Renderable).Material = Enum.Material.Wood
```

See [Objects and composition](../guides/composition.md) for the full model.

## Services

A **service** is a singleton instance accessible anywhere in the game tree. For example, `World` contains the active 3D scene, `Players` tracks connected players, and `Input` handles keyboard, mouse, touch, and gamepad input.

```luau
local Input = game:GetService("Input")
```

See [Gameplay services](../guides/gameplay-services.md) for commonly used services.

## Server and client

Every game separates an authoritative **server** from each player's **client**, which renders the scene and reads local input. Single-player games use the same split locally so multiplayer support does not require a rewrite.

| Folder | Visibility | Typical contents |
| --- | --- | --- |
| `Server` | Server only | Game rules, scoring, persistence |
| `Client` | Local client | UI, cameras, client-side effects |
| `Shared` | Server and clients | Shared modules and configuration |

World state changes made on the server replicate to clients automatically. Use `RemoteEvent` or `RemoteFunction` for custom network messages, and always validate client input on the server. See [Multiplayer](../guides/multiplayer.md).

## Scripts and modules

A `Script` executes automatically based on its location (`Server` or `Client`). A `ModuleScript` runs when loaded via `require` and returns its exported value, typically a table of functions.

Gameplay code is largely event-driven, attaching callbacks to **events**:

```luau
local Players = game:GetService("Players")

Players.PlayerAdded:Connect(function(player)
	print(`{player.Name} joined`)
end)
```

For per-frame logic, connect to `Time.Update`.

## Units and coordinate system

- Distances are in meters and durations are in seconds.
- `+Y` is up and `-Z` is forward (right-handed).
- `Rotation` properties use degrees; `Transform` and `math` functions use radians.
- Color channels use `0`–`1` in `Color.new` and `0`–`255` in `Color.fromRGB`.
