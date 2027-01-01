# Composition

Components define the behavior of a host instance. A host can be an `Object`, GUI element, `Environment`, or `Camera`. Its class defines its role. Components attach to the host, while child instances sit below it in the hierarchy.

A block, trigger zone, vehicle, and character body can all use `Object` with different components. A card and toolbar can both use `Frame`. A sunset can use an `Environment` with `Sky`, `Atmosphere`, and `Bloom`.

## Components vs. children

A **component** represents a single capability attached to an instance: its geometry, material, collision shape, physics body, corner radius, or layout rules. A **child** is a separate instance with its own identity, transform, or lifetime, and an instance can hold multiple children of the same class.

| Characteristic | Use | Examples |
|---|---|---|
| At most one per instance; meaningless without its host | Component | `Geometry`, `Renderable`, `Collider`, `RigidBody`, `Movement`, `Clickable`, `Corner`, `Layout`, `Sky`, `Bloom` |
| Repeatable, or positioned in its own frame | Child | Lights, sounds, particle emitters, beams, constraints, or an offset collider (a child `Object` with a `Collider`) |
| An independent target referenced by other instances | Child | A character limb, a socket (an empty `Object`), a button inside a card |

Because every host uses the same model, the same operations work everywhere: add, remove, reset, copy, paste, and drag components between instances, or query instances by component (`has:Collider` in Explorer, `FindFirstChildWithComponent` in code). Custom [components](components.md) behave identically to built-in ones.

## Hosts

| Host | Spatial frame | Built-in components |
|---|---|---|
| `Object` (3D world) | Position and rotation | Shape and appearance, physics, gameplay (movement, triggers, prompts), bounded volumes (fog, probes, decals, `Volume`), rendering groups |
| GUI element (including `ScreenGui`, `BillboardGui`, `SurfaceGui`) | Position, size, and anchor | Layout (`Layout`, `Padding`, `Scale`, size limits, `AspectRatio`) and styling (`Corner`, `Stroke`, `Outline`, `Gradient`, `Shadow`, `InnerShadow`, `Backdrop`, `Line`, `Effect`) |
| `Environment` (scene visuals) | None | Sky and atmosphere (`Sky`, `Atmosphere`, `Clouds`) and post-processing (`Bloom`, `ColorGrading`, `DepthOfField`, etc.) |
| `Object` with a `Volume` (spatial region) | Bounding box | `Atmosphere` and post-processing effects blended over the `Environment` based on camera position |
| `Camera` (single view) | View transform | Post-processing effects; any effect on the camera overrides the `Environment` and volumes for that view |

Attaching a component to an incompatible host fails with an error specifying where it belongs (for example, `"Sky goes on an Environment"` or `"a Bloom needs a Volume on the same Object"`). See [Reference: built-in components](#reference-built-in-components) for the complete list of built-in components and their fields.

The entity world (`Entities`, used for large-scale crowds, foliage, and particles) uses separate dense storage but shares the same vocabulary. For example, an entity `Collider` uses `Ball`, `Capsule`, and `Box`, and an entity `Renderable` uses `color` matching `Renderable.Color` on an `Object`. Promoting an entity to an `Object` copies matching fields by name ([Entities](entities.md)).

## Recipes

A recipe is a preset configuration that constructs a standard instance you can customize afterward. Studio's **Insert** catalog lists all recipes, and code exposes the same presets (`Object.triggerZone { ... }` in Astra, `Object::recipe(Recipe::TriggerZone)` in Rust).

| Group | Recipes |
|---|---|
| Shapes (`Geometry` + `Renderable` + `Collider` + `RigidBody`) | Block, Ball, Cylinder, Wedge, Corner wedge, Ramp, Prism, Pyramid, Truss (also includes `Climbable`) |
| Objects | Mesh, Empty (a transform point for pivots, sockets, or constraint endpoints), Group, Invisible wall, Trigger zone, Physics prop, Moving platform, Lake, River, Sea, Water volume, Spawn point, Ladder |
| Interface | Card, Row, Column, Grid, Button |
| Effects | Fire, Smoke, Sparkles, Dust (particle emitters) |

Shape recipes default to 1 meter across until resized. Inserted instances are named after their recipe.

## Code

### Astra

A single constructor creates any instance: `Instance.new(class, { ... })`. Named keys assign properties (including `Parent`), and array entries supply **components and child instances**. Calling a component descriptor returns a component spec, such as `Corner { Radius = UDim.new(0, 8) }`. The same pattern builds both 3D objects and UI:

```luau
local cart = Object.new {
    Name = "Cart", Parent = world, Position = Vector3.new(0, 2, 0),
    Geometry { Shape = "Block", Size = Vector3.new(2, 0.5, 3) },
    Renderable { Color = Color.fromRGB(180, 120, 60), Material = Enum.Material.Wood },
    Collider {},
    RigidBody { Mass = 40 },
    Climbable {},
    Object.new { Name = "Bumper", LocalPosition = Vector3.new(0, 0, 1.6),
        Collider { Shape = "Box", Size = Vector3.new(2, 0.4, 0.2) } },
    Instance.new("PointLight", { Brightness = 2 }),
}

local inventory = Instance.new("Frame", {
    Name = "Inventory", Size = UDim2.fromOffset(320, 240),
    Corner { Radius = UDim.new(0, 8) },
    Layout { Flow = "Grid", CellSize = UDim2.fromOffset(64, 64) },
    Instance.new("ImageButton", { Name = "Slot" }),
})
assert(cart:GetComponent(RigidBody).Mass == 40 and inventory.Slot ~= nil)
```

- `Object.new { ... }` is shorthand for `Instance.new("Object", { ... })`. Each recipe is a builder accepting the same table (`Object.block`, `Object.triggerZone`, `Object.seat`, etc.) plus the recipe options `Physics`, `Size`, `Color`, `Material`, and `Transparency`. Any component spec in the list overrides the recipe's default component.
- Passing a bare descriptor (`Collider`) attaches that component with default field values. Custom project components accept specs the same way (`Vitality { Current = 50 }`).
- Construction is atomic: if any property, value, component, or child is rejected, nothing is created and no existing child is reparented. Errors name the constructor and invalid key with suggestions, such as `Instance.new("Frame"): Szie is not a valid member of Frame; did you mean Size?`.
- `Instance.new(class, parent)` creates an empty instance parented to `parent`.

```luau
local floor = Object.block { Name = "Floor", Parent = world, Size = Vector3.new(64, 1, 64), Physics = "Static" }
local zone = Object.triggerZone { Parent = world, Size = Vector3.new(8, 4, 8), Position = Vector3.new(0, 2, 0) }
local crate = Object.block {
    Parent = world, Position = Vector3.new(0, 10, 0),
    Renderable { Color = Color.fromRGB(160, 110, 60), Material = Enum.Material.Wood },
    Collider { Shape = "Ball", Size = Vector3.new(2, 2, 2) },  -- overrides the block's
}
assert(not floor:HasComponent(RigidBody) and zone:GetComponent(Collider).Sensor)
assert(crate:GetComponent(Collider).Source == "Primitive")
```

After creation, inspect and modify components through their handles:

```luau
local crate = Object.block { Parent = world, Position = Vector3.new(0, 10, 0) }
crate:GetComponent(RigidBody).LinearVelocity = Vector3.new(0, 20, 0)
crate:AddComponent(Climbable)
print(crate:HasComponent(Climbable)) --> true
crate:RemoveComponent(RigidBody) -- now it stays where it is
crate:GetComponent(Renderable).Color = Color.fromRGB(200, 40, 40)
```

`AddComponent(Kind, { ... })` is also atomic: a misspelled field or invalid value adds nothing, including any dependent components that would have been added alongside it. A component handle is bound to that specific attachment; after `RemoveComponent` or instance destruction, reading or writing through the handle raises an error, and re-adding the component returns a new handle.

Components do not have property shortcuts: `crate.Collider` looks up a child instance named `"Collider"`. Every component descriptor exposes `Added` and `Removed` signals (`Movement.Added:Connect(function(object, movement) ... end)`), while component-specific events live on the component handle (`button:GetComponent(Clickable).Clicked`).

**Astrux** accepts component specs as children, so game UI and Studio UI use the same composition pattern:

```luau
local Astrux = require("@asterune/astrux")
local h = Astrux.h
local Card = Astrux.view("Card", function(props: { radius: number, outlined: boolean, title: string })
    return h("Frame", { Size = UDim2.fromOffset(200, 80) }, {
        Corner { Radius = UDim.new(0, props.radius) },
        if props.outlined then Stroke { Thickness = 2 } else nil,
        h("TextLabel", { Name = "Title", Text = props.title }),
    })
end)
local root = Astrux.mount(Card({ radius = 8, outlined = true, title = "Hello" }), Instance.new("ScreenGui"))
root:unmount()
```

Omitting a previously rendered component spec removes the component; updating a field applies the new value to the existing component.

### Rust

Builder specs accept components via `.with(...)` and children via `.child(...)`. A single `scene.spawn` call constructs the entire subtree atomically:

```rust
let cart = scene.spawn(
    Object::empty()
        .named("Cart")
        .at(Vec3::new(0.0, 2.0, 0.0))
        .with(Geometry::block(Vec3::new(2.0, 0.5, 3.0)))
        .with(Renderable::default())
        .with(Collider::from_geometry())
        .with(RigidBody::dynamic().mass(40.0))
        .child(Object::empty().named("Bumper").with(Collider::boxed(Vec3::new(2.0, 0.4, 0.2))))
        .child(Folder::named("Loot")),
    scene.world_root(),
)?;
let card = scene.spawn(
    Frame::named("Card")
        .with(Corner::radius(8))
        .with(Padding::all(12))
        .with(Layout::column().gap(6))
        .child(TextLabel::named("Title")),
    hud,
)?;
let zone = scene.spawn(Object::recipe(Recipe::TriggerZone), scene.world_root())?;
```

Component values are strongly typed: `Geometry::block(size)`, `Geometry::ball(d)`, `Collider::sensor()`, `Collider::boxed(size)`, `RigidBody::dynamic().mass(m)`, `RigidBody::kinematic()`, `Corner::radius(px)`, `Stroke::new(px).color(c)`, `Padding::all(px)`, and `Layout::row()`/`column()`/`grid(cell)`. Any `BuiltinComponent` can be passed directly to `.with(...)`. Recipe builders (`Object::block()`, `.size(...)`, `.anchored()`) provide shorthand for common shapes.

`ObjectRef` and `ObjectMut` read and mutate spawned objects, with `component::<C>()`, `component_mut::<C>()`, `add_component`, `remove_component`, and `has_component` mirroring Astra. Rust's Astrux API also accepts components as children (`frame().child(corner(8.0))`).

### Static analysis and autocomplete

Type definitions for the Astra analyzer are generated directly from the component registry:

- `obj:GetComponent(RigidBody)` has type `RigidBody?`, and `obj:AddComponent(Corner, { ... })` has type `Corner`, with full field types and documentation.
- Table arguments passed to `AddComponent`, component specs (`Corner { ... }`), and constructors (`Instance.new("Frame", { ... })`, `Object.new`, and recipes) are validated per key. Unknown keys produce an error with a suggestion, and strict mode checks value types.
- Inside those tables, autocomplete lists valid field names along with their documentation.

## In Studio

- **Explorer**: Attached components appear as rows under their host instance alongside child instances (configured under View → Explorer → Components: All, Selected only, or Off). Each row has an enable/disable toggle and supports Reset, Copy, Cut, Paste, Duplicate onto selection, and Remove. Drag a component row onto another instance to move it (hold Ctrl to copy). Search by component with `has:Collider`.
- **Insert**: A single catalog scoped to the current selection. With an `Object` selected, it shows compatible components (and any dependencies they add), recipes, and valid child classes. With an `Environment` selected, it shows sky, atmosphere, and post-processing components.
- **Inspector**:
  - The header displays the instance name (editable inline) and a concise summary (for example, `"Block · Dynamic body · 700 kg"`). A filter bar narrows cards to fields matching the query.
  - Below the header are the Transform section (derived from the host's spatial frame), one card per component titled with its API name and summary, class-specific sections (such as Light, Shadows, and Rendering for lights; Projection for cameras; Transform, Appearance, Text, and Input for GUI elements; Emission, Motion, and Collision for emitters), and Instance (collapsed by default).
  - Particle emitters display Min/Max pairs for ranges, clickable strips for curves (Color, Size, Transparency) that open keyframe editors, and per-layer toggle cells for layer masks.
  - Fields display units and hover documentation (class properties display readable labels with their API names in the tooltip). Advanced fields collapse under **Advanced**. Validation warnings include one-click fixes (for example, `"Collider needs a Geometry: Add Geometry"`).
  - Drag horizontally across a numeric field's label, or a vector's X, Y, or Z label, to scrub its value as a single undo step.
  - Each card's `⋯` menu resets, removes, copies, or pastes the component, and opens its reference documentation (`Docs`) or its script definition for custom components.
  - **Add component** below the cards opens the component section of Insert (both built-in and custom). An empty `Object` shows one-click buttons for common components. Selecting a component row in Explorer isolates that card (`"Collider component · Show all"`). **Physics ▾** switches an `Object` between Static, Dynamic, and Kinematic modes.
- **Materials**: Every material control (a Material field, the ribbon's Material button, the selection HUD, or the context menu) opens the same anchored flyout with search and material sets. Clicking a material applies it immediately without closing the flyout, and a button opens the full browser. Drag a library material from Assets onto a Material field, the flyout, an `Object` in the viewport, or its Explorer row. Images and textures can be dropped onto image-bearing targets the same way.
- **Viewport**: Displays component gizmos (collider shapes, geometry bounds, center of mass, velocity, spawn markers, and seat markers) and a selection HUD matching the viewport toolbars: color and material flyouts, Physics and Collision mode menus with descriptions, a visibility toggle, and **+** to add a component. When a `Collider` row is focused in Explorer, the Size tool resizes the collider independently of the geometry (converting a geometry-driven collider into an independent box). Document `ScreenGui` instances render directly over the viewport for interactive editing ([GUI in the viewport](#gui-in-the-viewport)).

## Objects

Every 3D entity in the world is an `Object`: a spatial frame combined with its attached components.

| Goal | Setup |
|---|---|
| A visible, solid block | `Object.block { ... }`: `Geometry` + `Renderable` + `Collider` + `RigidBody` (omits `RigidBody` when `Physics = "Static"`) |
| An invisible wall | `Object.invisibleWall { ... }`: `Object` with a `Collider` |
| Non-colliding scenery | `Object` + `Geometry` + `Renderable` |
| A compound rigid body | `Object` + `RigidBody`, with child `Object` instances each holding a `Collider` |
| A trigger volume | `Object.triggerZone { ... }`: `Object` + sensor `Collider` + `Trigger` (`Entered`, `Left`, active occupants) |
| Fog volume, probe, or projected decal | `Object.fogVolume { ... }`, `reflectionProbe`, `lightProbeVolume`, `decalProjector`: `Object` + `Geometry` (box) + the corresponding component |
| An attachment point | `Object.empty { ... }` |
| A group | An `Object` with children (or a `Folder` if no transform frame is needed) |

`Folder` organizes instances without introducing a transform: `Object` instances inside a `Folder` position themselves relative to the nearest `Object` ancestor above the `Folder`, and a `Folder` never owns colliders. Child instances represent independent items that commonly appear multiple times per `Object`: `Sound` (acts as a spatial audio emitter at its parent `Object`), lights, `ParticleEmitter`, `Beam`, `Trail`, `Decal`, constraints, and joints. Each inherits its parent `Object` world frame. Capabilities limited to one per `Object` (a prompt, trigger, or fog volume) are components; to add a second one, attach it to a child `Object`.

### Transforms

Every `Object` has a **local frame** (position and rotation, without scale) relative to its nearest `Object` ancestor, skipping `Folder` instances. An `Object` with no `Object` ancestor (placed directly in `World`, inside a top-level `Folder` in `World`, or in `Shared`) is positioned relative to world space. Its **world frame** is derived from its ancestors and updated whenever an ancestor moves.

| Member | Description |
|---|---|
| `Transform`, `Position`, `Rotation` | The world frame. Writing to these moves the `Object` and its followers. A character (`Object` with `Movement`) moves its bodies along with it. |
| `LocalTransform`, `LocalPosition` | The frame relative to the parent `Object`. This is the transform persisted to disk. |
| `:PivotTo(transform)` | Moves the `Object` and its entire subtree, including rigid bodies, as one rigid group. |
| `:GetBoundingBox()`, `:GetExtentsSize()` | Computes the combined bounds of the object's geometry and its descendants. |
| `:ScaleTo(s)`, `:GetScale()` | Scales geometry sizes, colliders, local offsets, and joint frames across the group. |

**Rigid bodies are world-authoritative.** An `Object` with a `RigidBody` owns its world frame: the physics solver steps it in world space, moving its parent does not move the body, and its saved `LocalTransform` defines only its initial placement. Non-body descendants follow their parent, so colliders, visuals, sounds, and lights under a body move with it. Use an empty child `Object` as an attachment point.

**Reparenting preserves the world frame.** Changing `Parent` leaves the `Object` in place and recomputes its local frame relative to the new parent. Clones start at their source object's world frame and behave the same way when parented:

```luau
local cart = Object.block({ Position = Vector3.new(10, 0, 0) })
cart.Parent = world
local crate = Object.block()
crate.Position = Vector3.new(0, 5, 0)   -- world
crate.Parent = cart                     -- still at (0, 5, 0)
crate.LocalPosition = Vector3.new(0, 1, 0)  -- now one up from the cart
```

**Unplaced objects inherit their first parent's frame.** Until its world frame is explicitly written (`Transform`, `Position`, `Rotation`, or `PivotTo`), an `Object` created with `Instance.new` or a recipe has no world placement. Its first parent establishes its position: an empty `Object` created under another sits at that parent's origin, and any `LocalTransform` set beforehand applies relative to that first parent. Once placed, it preserves its world frame on subsequent reparenting:

```luau
local sword = Object.block({ Size = Vector3.new(0.2, 4, 0.4), Position = Vector3.new(0, 3, 0) })
sword.Parent = world
local grip = Instance.new("Object", sword)   -- at the sword's origin
grip.LocalPosition = Vector3.new(0, -1.2, 0)

local tip = Instance.new("Object")
tip.LocalPosition = Vector3.new(0, 2, 0)
tip.Parent = sword                           -- two up from the sword
```

Scene loading moves entire subtrees while preserving local frames. Rigid bodies maintain world frames throughout.

#### Transform authority

Each object's transform has a single writer per tick. Derived world frames recompute only when an ancestor moves, stopping at world-authoritative objects; idle subtrees incur no transform work.

| Object | Writer | Timing | Space |
|---|---|---|---|
| No body, no rig | Scripts, Studio, tweens, loader | Immediate; descendant world frames update right away | Local |
| `RigidBody { Mode = Dynamic }` | Physics solver (script/Studio writes act as teleports) | Each physics step; writes between steps seed the next step | World |
| `RigidBody { Mode = Kinematic, Target = "World" }` | Scripts, tweens (via `Transform`) | Before physics; solver advances toward the target across the step (generating platform velocity) | World |
| `RigidBody { Mode = Kinematic, Target = "Parent" }` | Parent motion | Resolved before physics from the parent's latest committed world frame and `ParentOffset` (recorded when following began); velocity matches parent motion so riders inherit it | World (from local) |
| Rig limb | Rig evaluation from `Motor6D` graph | After animation, before physics: written as a local frame through the tree parent, or as a kinematic target when the limb has a body | Local or world |
| Character root | `Movement` component | Character controller step | World |
| Ragdolled limb | Physics solver (Dynamic body) | From ragdoll start until recovery | World |
| Remote body (simulated by another peer) | Replication | Each motion update; rendered with interpolation | World |

Rendering reads a separate presentation pose: each world-authoritative root (such as a rigid body or rig root) is interpolated once between simulation steps, and its followers compose from that sample. Spatial queries, raycasts, and gameplay logic read the simulation pose directly.

### Physics

#### Collider ownership

A `Collider` belongs to the `RigidBody` on the same `Object`, or to the nearest `RigidBody` ancestor above it (skipping `Folder` instances). A `Collider` with no owning body is **static** world geometry. Scripts can still move static colliders (for moving platforms), and characters standing on them inherit their point velocity.

All colliders owned by a body attach as separate shapes on a single solver body using their offsets relative to that body, so a body with multiple child colliders simulates as one rigid unit. A wheel is a child `Object` with its own `RigidBody`: it claims its own subtree and connects to the chassis with a `HingeConstraint`.

Ownership rebinds **atomically** before the next physics step whenever it can change (reparenting, adding or removing a `RigidBody`, toggling a `Collider`, or prefab sync). The owning body, relative collider transform, body mass and inertia, and spatial query membership all update together. Studio's Collider card displays the owning body, and dragging a collider to a new owner previews `old → new`.

#### Mass

A body's mass, center of mass, and inertia tensor are calculated from its enabled **solid** colliders (`density × volume`) unless `RigidBody.Mass` is set explicitly. Sensors add no mass. Setting `Massless` on a body excludes its mass from jointed assemblies. A dynamic body with no solid colliders falls back to unit mass and spherical inertia and logs a warning once.

Welds act as joints between separate bodies without fusing them. To build a rigid assembly from several shapes, attach child colliders under a single `RigidBody`.

#### Contacts, touches, and queries

Contacts are tracked per collider pair. Each collider maintains a stable ID across solver shape rebuilds, so rebuilding shapes does not emit spurious touch events. `Touched` fires when the first collider on an `Object` begins touching another collider, and `TouchEnded` fires only when its last collider stops touching; an `Object` with multiple colliders will not report `TouchEnded` while another of its colliders remains in contact.

Spatial query hits return the collider's `Object` (`RaycastResult.Instance`, which holds the hit `Collider`) and its owning body (`RaycastResult.Body`, or `nil` for static geometry). Rapier, the spatial query index, and the character controller all read the same resolved shapes and poses.

#### Water

A `Collider` assigned the `Water` physics material acts as a buoyancy volume: it behaves as a sensor for collisions while bodies inside float according to their density. The `Water` component creates terrain-conforming lakes, rivers, and seas and renders water surfaces ([Water](water.md)).

### Character bodies

A player character is a standard `Object` constructed by `@asterune/character`: a `Movement` component drives locomotion across its modes, and an `Animator` drives a rig of limb `Object` instances joined by `Motor6D` joints. Limbs carry **sensor** colliders so raycasts and touch events (such as melee hitboxes) function without adding mass or interfering with locomotion, which uses `Movement`'s own collision shape. A player controls their body via `Control`, and any other `Object` can be controlled the same way.

Held or worn items (such as a sword or hat) are either child `Object` instances under a limb returned by `FindHumanBone` (without a `RigidBody`, so they follow the limb's transform) or separate rigid bodies welded to the limb. The engine does not include built-in tool, accessory, or clothing components; item behavior, storage, and input handling are defined by game code. The default character camera hides objects directly under the character root in first-person view while keeping objects under limbs visible.

The engine supplies core mechanisms (movement, triggers, climb detection), while default policies (spawn locations, damage, and respawning) live in overridable packages and core scripts.

### Multiplayer

Instance hierarchy, non-body local frames, and component fields replicate over the reliable instance-record channel. Body motion replicates over the motion channel keyed by **body ID, topology revision, and authority epoch**. The epoch increments on the server each time a body changes owner. Clients adopt the new epoch and drop older motion updates, and the server drops owner reports whose epoch does not match the body's current epoch (discarding stale reports sent before a handoff).

A replicated subtree activates only when all of its dependencies are present: its parent frame chain (every `Object` ancestor) and its body topology (the body plus all colliders and constraints it owns). Until those arrive, instance records wait, and motion packets for unready bodies or mismatched topologies are queued (keeping the latest update per body for up to 10 seconds) rather than applied. The initial pose is seeded from the instance record, and interpolation resets across discontinuities so colliders never render in an inconsistent frame.

Before a client assumes simulation authority over a body, it receives the body, its collider and constraint definitions, and their frame dependencies together. Audience filtering applies to that complete set. Late join, ownership transfer, and interest-area entry and exit all go through this same activation pipeline.

### Objects in Studio

- Selection and gizmos: Every `Object` can be selected and transformed. Empty objects display a small axis gizmo when selected or hovered, collider-only objects display their bounds, and visual-only objects display their mesh. **View → Colliders** renders every collider as a wireframe (with sensors drawn fainter), including invisible ones. Box selection picks objects with shapes and ignores empty objects (pivots and sockets), which remain selectable in Explorer or via their parent group.
- Moving groups: Translating or rotating a group applies one world delta to the group and, once each, to every world-authoritative descendant (rigid bodies) as a single undo step; non-body descendants follow via local frames. Dragging a body inside a group moves only that body.
- CSG operations: **Union**, **Negate**, and **Intersect** produce an `Object` with a `Geometry` solid that retains its operands. **Separate** restores the original operand objects along with their components and references.
- Prefabs: Placements are stored relative to the root `Object` frame. Overrides and reference remaps are preserved, and each instantiated copy seeds its rigid body world frames from its placement.
- Scaling: The Scale tool scales geometry sizes, collider sizes, local offsets, and joint frames, matching `ScaleTo`.

### Saved properties

Saving, cloning, prefab sync, undo, and replication records capture the exact same authored state: the instance hierarchy, each `Object`'s `LocalTransform` (rigid body world frames are serialized relative to their parent), component fields, attributes, tags, and custom components. Derived state is never saved: world frames, resolved collider shapes, collider ownership, computed mass, and rendering or physics projections. Adding or removing a component, modifying fields, updating references, and triggering derived invalidations all commit as one transaction (one undo step, one replication record).

In saved scene files, built-in components are stored in the instance's `components` block under the `@` namespace:

```json
{
  "class": "Object",
  "properties": { "LocalTransform": { "position": [0, 0.5, 0] } },
  "components": {
    "@Geometry": { "Shape": "Block", "Size": [64, 1, 64] },
    "@Renderable": { "Color": [0.23, 0.29, 0.36], "Material": "Slate" },
    "@Collider": {}
  }
}
```

## GUI elements

A GUI element's frame consists of its position, size, and anchor point. Layout and styling are attached as components: `Layout` (handles row, column, grid, and page layouts via `Flow`, `Gap`, `Align`, `Justify`, and `Wrap`), `Padding`, `Scale`, `SizeLimit`, `TextSizeLimit`, `AspectRatio`, `Corner`, `Stroke`, `Outline`, `Gradient`, `Shadow`, `InnerShadow`, and `Backdrop`. Buttons, labels, and nested frames are child instances.

```luau
local toolbar = Instance.new("Frame", {
    Name = "Toolbar", Size = UDim2.new(1, 0, 0, 48),
    Layout { Flow = "Row", Gap = UDim.new(0, 8), Align = "Center" },
    Padding { Left = UDim.new(0, 12), Right = UDim.new(0, 12) },
    Corner { Radius = UDim.new(0, 10) },
    Stroke { Thickness = 1, Color = Color.fromRGB(60, 70, 90) },
    Instance.new("TextButton", { Name = "Play", Text = "Play" }),
    Instance.new("TextButton", { Name = "Stop", Text = "Stop" }),
})
assert(toolbar:GetComponent(Layout).Flow == Enum.Flow.Row)
```

### GUI in the viewport

`ScreenGui` instances in the player template UI render directly over Studio's viewport using live runtime layout (viewport dimensions, GUI inset, and Studio zoom) and support interactive editing. **View → GUIs** toggles their visibility; hidden GUIs are ignored by picking.

- Picking: Clicking picks the topmost visible GUI element before anything in the 3D scene. A completely transparent frame with no visual styling (no background, stroke, shadow, or backdrop) lets clicks pass through so full-screen containers do not block picking; once selected, it picks normally. Hovering an element in the viewport or Explorer outlines it. A marquee that fully encloses visible GUI elements selects the outermost of them and nothing in the 3D scene; otherwise, it selects 3D objects as usual.
- Moving: Drag a selected element to reposition it. Each axis keeps its coordinate representation: a scale-only axis stays in scale, while any other axis writes whole pixels. Edges and center lines snap to the parent box and to every visible element on the canvas across all `ScreenGui` instances, shown with pink alignment guides. With **View → GUI grid** enabled (4, 8, or 16 pixels measured from the parent's content origin), unsnapped axes snap to the grid drawn around the element while dragging. Hold Ctrl to bypass snapping. Dragging an element managed by a `Layout` reorders it instead, showing an insertion line between siblings and updating `LayoutOrder`.
- Resizing: Eight handles on the primary selected element resize it while keeping the opposite edge stationary regardless of `AnchorPoint`. Hold Shift on a corner handle to preserve aspect ratio. Multi-selected elements resize by the same delta.
- Rotated elements: Elements rotated by `Rotation` (or an ancestor's rotation) keep their outline and handles aligned to their drawn sides. Resizing measures along local axes (with rotated cursors), padding and gap handles track the element's frame, and moving tracks parent axes. Drawn bounds snap during moves, while resize handles on rotated boxes do not snap. Inside a `ScrollingFrame`, scale coordinates are measured relative to `CanvasSize`.
- Box gizmo: Selecting an element with `Padding` or `Layout` highlights padding bands (green), the content box, and layout gaps (violet). Focusing its **Padding** row in Explorer exposes edge handles for each side (Shift adjusts all four together). Focusing its **Layout** row exposes handles on each gap to adjust `Gap` (or `CellPadding` on grid columns and rows).
- Drag and drop: Dragging a GUI recipe or class from Insert into the viewport parents it to the element under the cursor (or the topmost `ScreenGui`), centered on the cursor. Dropping into a `Layout` container inserts it at the corresponding position in `LayoutOrder`. Each drop records as one undo step.
- SceneFrames: A `SceneFrame` with `ShowsWorld` enabled renders the document's world from its `CurrentCamera` and redraws whenever the document, camera, or frame size changes.
- Every viewport drag commits as a single undo step and displays a live readout (position, size, padding, gap, or layout order) beneath the element.

## Environments, Volumes and Cameras

A scene's global appearance is controlled by its `Environment` instance (created by default in a new scene). Its properties configure lighting, fog, time of day, and exposure (`ClockTime`, `Brightness`, `Ambient`, `ExposureMode`, `Tonemapper`, etc.), and its components configure `Sky`, `Atmosphere`, `Clouds`, and default post-processing effects. It is a normal scene instance that saves with the scene, replicates, and is accessible from scripts. The active environment is `World.Environment` (the main scene's environment, or the first found in `World`; if none exists, engine defaults are used).

An `Object` with a `Volume` overrides lighting, atmosphere, and post-processing within a region (similar to Unreal post-process volumes). A volume fills the `Geometry` bounds (`Shape` Box or Ellipsoid) or applies globally (`Global`), configured with `Priority`, `BlendDistance` (the exterior fade-in distance), and `Weight`, and permits `Atmosphere` and post-processing components on the same `Object`. At the camera's location, overlapping volumes blend over the `Environment` in ascending `Priority` order according to their weight: numeric values and colors interpolate, boolean toggles switch at halfway (0.5 weight), and effects absent from the `Environment` blend in from their defaults. `Reverb` (`Enum.ReverbType`) sets the active audio reverb (the strongest overlapping volume specifying a reverb wins; `NoReverb` falls back to `Audio.AmbientReverb`). Blended results are cached until the camera's volume membership, a volume, or the `Environment` changes.

A `Camera` also accepts post-processing components. Any effect attached to the active camera replaces the blended result of that component type for that view. A `LightingScenario` accepts `Sky`, `Atmosphere`, and `Clouds` components: while active (in `World`, `Enabled`, and `Brightness > 0`), its components replace the `Environment`'s, and when multiple scenarios are active, the brightest wins. Baked lighting retains the `Environment` sky: a scenario's sky renders immediately, while baked sky illumination on static geometry remains unchanged.

```luau
local environment = world.Environment or Instance.new("Environment", world)
local bloom = environment:GetComponent(Bloom) or environment:AddComponent(Bloom)
bloom.Intensity = 1.5
local cave = Object.empty({
    Parent = world,
    Geometry { Size = Vector3.new(30, 12, 30) },
    Volume { BlendDistance = 4, Reverb = Enum.ReverbType.Cave },
})
cave:AddComponent(ColorCorrection, { Brightness = -0.1, Saturation = -0.3 })
local camera = world.CurrentCamera
camera:AddComponent(Blur, { Size = 12 })  -- only this view, over the rest
camera:RemoveComponent(Blur)
local storm = Instance.new("LightingScenario", {
    Name = "Storm", Enabled = false, Parent = world,
    Clouds { Cover = 0.95, Density = 0.9 },
})
storm.Enabled = true                       -- its clouds are the scene's now
```

### Camera rigs

A `Camera` renders the pose chosen by its **camera rigs**. A rig is an `Object` with a `CameraRig` component (priority, lens, blend, and channels), at most one **position** behavior (`Follow`, `Orbit`, `ThirdPerson`, `FirstPerson`, or `Dolly`; if omitted, the rig's own transform is used), at most one **aim** behavior (`LookAt`, `Composer`, `GroupComposer`, or `PanTilt`), and any number of **extensions** (`CameraCollision`, `Confiner`, `CameraNoise`, `ImpulseListener`). The camera brain selects the enabled rig matching its `ChannelMask` with the highest `Priority` and blends transitions; `Camera.LiveRig` exposes the currently active rig. A `StateDrivenRig` activates one of its child rigs based on its target's `Movement` mode.

The camera brain evaluates once per frame after `Time.Update` and before `Time.Render`. Move rigs and their targets during `Time.Update`; moving them in `Time.Render` introduces a one-frame lag. Pose view-dependent objects (such as a held weapon or overhead nameplate) during `Time.Render`, when `Camera.Transform` holds the final rendered camera view.

Custom components can also act as camera behaviors. Each registers for a **stage** and runs after the built-in behaviors of that stage: `Position` (camera placement), `Aim` (camera orientation), or `Extension` (post-adjustments, run last). In Astra, `Update` runs once per frame before the brain and receives the rig, the shot state from that stage, and `dt`; any changes written to `shot` are applied by the brain. An `Extension` receives the shot without its own previous delta so it can apply additive offsets or absolute overrides, while `Position` and `Aim` receive their previous output so they can smooth or ease from it:

```luau
local Bob = require(game.Shared.Components.Bob)
CameraBehaviours.Define(Bob, {
    Stage = "Extension",
    Update = function(rig, shot, dt)
        local bob = rig:GetComponent(Bob)
        shot.Transform += Vector3.new(0, math.sin(os.clock() * bob.Speed) * bob.Height, 0)
    end,
})
```

In Rust, register custom behaviors with `app.define_camera_behaviour("Bob", CameraStage::Extension, BobLogic)` using a type that implements `CameraBehaviourLogic`. It runs inside the camera brain directly on the active shot.

## Reference: built-in components

This reference uses the same [component registry](../technical/feature-tests.md#component-reference) as the **Inspector** cards, **Insert** catalog, static analyzer, and MCP.

<!-- registry:begin -->
### Objects

#### Geometry

Defines the shape as a sized primitive, mesh, or solid. Host: `Object`. Category: Shape. Usually with: [`Renderable`](#renderable).

| Field | Description |
|---|---|
| `Shape` | Primitive shape, such as Block, Ball, Cylinder, or Wedge |
| `Size` | Full dimensions along each axis (m) |
| `Asset` | Mesh file for asset-based geometry |
| `MeshOffset` | Mesh offset within the Object (m) |
| `MeshScale` | Local mesh scale (×) |

#### Renderable

Controls geometry color, material, and transparency. Host: `Object`. Category: Shape.

| Field | Description |
|---|---|
| `Visible` | Enables rendering |
| `Color` | Surface color |
| `Material` | Surface material |
| `Transparency` | Surface transparency (1 hides the surface) |
| `CastShadow` | Casts shadows on other surfaces |
| `Reflectance` | Strength of environmental reflections |
| `MaterialVariant` | Name of the MaterialVariant used for rendering |
| `MaterialAsset` | Project material that overrides the built-in material (asset://…/Materials/…) |
| `TextureId` | Texture applied to the entire object |
| `VertexColor` | Multiplies a mesh texture's colors |
| `RenderLayer` | Render pass for this object |
| `VisibilityMask` | Visibility layers. A camera renders the object if its culling mask shares at least one bit |
| `LightmapScale` | Lightmap resolution multiplier for static objects. Set to 0 to disable lightmapping (×) |
| `HiddenBones` | Comma-separated bone names to exclude from rendering and shadows, including their descendants |

#### Collider

Uses a custom primitive or the Geometry shape for collision. Host: `Object`. Category: Physics.

| Field | Description |
|---|---|
| `Enabled` | Enables collision detection |
| `Shape` | Collision primitive (defaults to the Geometry shape) |
| `Size` | Dimensions of the collision primitive (m) |
| `Fidelity` | Collision approximation for the geometry (Box, convex Hull or Exact) |
| `Sensor` | Detects overlaps without blocking movement |
| `Material` | Material that supplies density, friction and restitution |
| `CanTouch` | Emits Touched and TouchEnded events |
| `CanQuery` | Includes this collider in raycasts and overlap queries |
| `Massless` | Excludes this collider from mass calculations while retaining collisions |
| `CustomPhysicalProperties` | Overrides the material's density, friction, and restitution |
| `CollisionGroup` | Group used to filter collisions with other groups |
| `SurfaceVelocity` | Surface velocity for effects such as conveyors and currents (m/s) |

#### RigidBody

Simulates a rigid body with its descendant colliders. Host: `Object`. Category: Physics. Usually with: [`Collider`](#collider).

| Field | Description |
|---|---|
| `Mode` | Dynamic bodies follow physics. Scripts control kinematic bodies |
| `Mass` | Body mass override. Set to 0 to derive mass from colliders (kg) |
| `GravityScale` | Gravity multiplier. Set to 0 to disable gravity (×) |
| `LinearVelocity` | Linear velocity (m/s) |
| `AngularVelocity` | Angular velocity (rad/s) |
| `Target` | Source of the kinematic body's transform |
| `Massless` | Excludes this body from the mass of the jointed mechanism |

#### Climbable

Allows characters to climb the attached colliders. Host: `Object`. Category: Gameplay.

#### Controllable

Applies input contexts to the controlling player. Host: `Object`. Category: Gameplay.

| Field | Description |
|---|---|
| `Contexts` | Comma-separated names of input contexts from input.json for the controlling player |

#### WalkMode

Configures walking. Host: `Object`. Category: Gameplay. Requires: [`Movement`](#movement).

| Field | Description |
|---|---|
| `WalkSpeed` | Walking speed (m/s) |
| `Acceleration` | Ground acceleration |
| `Deceleration` | Ground braking rate |
| `Responsiveness` | Response speed when changing direction |
| `StepHeight` | Maximum step height (m) |
| `MaxSlopeAngle` | Maximum walkable slope (°) |
| `FloorSnapDistance` | Maximum downward distance for snapping to the floor (m) |
| `CoyoteTime` | Time after leaving a ledge during which the character still counts as grounded (s) |
| `AutoJump` | Jumps onto ledges in the movement path |
| `RootMotion` | Uses root motion from the animation to move the character |

#### FallMode

Configures jumping and falling. Host: `Object`. Category: Gameplay. Requires: [`Movement`](#movement).

| Field | Description |
|---|---|
| `JumpHeight` | Jump height. Set to 0 to disable jumping (m) |
| `AirAcceleration` | Acceleration available for steering in midair |
| `AirJumps` | Additional jumps allowed before landing |
| `JumpBufferTime` | Time before landing during which a jump input is queued (s) |
| `GravityScale` | Gravity multiplier. A value of 1 uses world gravity (×) |

#### SwimMode

Enables swimming in water. Host: `Object`. Category: Gameplay. Requires: [`Movement`](#movement).

| Field | Description |
|---|---|
| `Speed` | Swimming speed as a fraction of walking speed (×) |
| `Acceleration` | Swimming acceleration |
| `VerticalAcceleration` | Acceleration when swimming up or down |
| `Responsiveness` | Response speed when changing direction in water |
| `Depth` | Depth of the character's center while floating (m) |

#### ClimbMode

Enables climbing on climbable surfaces. Host: `Object`. Category: Gameplay. Requires: [`Movement`](#movement).

| Field | Description |
|---|---|
| `Speed` | Climbing speed as a fraction of walking speed (×) |
| `Reach` | Maximum distance to a climbable surface (m) |
| `Engage` | Cosine threshold for the approach angle required to start climbing |

#### FlyMode

Enables flight while active. Host: `Object`. Category: Gameplay. Requires: [`Movement`](#movement).

| Field | Description |
|---|---|
| `Active` | Whether the character is flying |
| `Speed` | Flight speed (m/s) |
| `Acceleration` | Flight acceleration |

#### Trigger

Detects entry into and exit from the collider. Host: `Object`. Category: Gameplay.

| Field | Description |
|---|---|
| `Enabled` | Enables overlap tracking. Disabling the trigger emits Left for each current occupant |
| `Below` | Includes all objects whose centers lie below the top plane, without horizontal or depth limits |

- `Entered(object: Object)`: Fires once per object with Movement or RigidBody when it enters the region, regardless of part count.
- `Left(object: Object)`: Fires when an occupant leaves, is destroyed or the trigger is disabled. Destroying the trigger suppresses this event.

#### CameraCollision

Prevents camera clipping through walls. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig).

| Field | Description |
|---|---|
| `Radius` | Minimum clearance between the camera and obstacles (m) |
| `Damping` | Time to return to the desired camera distance after clearing an obstacle (s) |

#### CameraRig

Defines a camera shot. Host: `Object`. Category: Camera.

| Field | Description |
|---|---|
| `Enabled` | Allows the camera to select this rig |
| `Priority` | The camera selects the eligible rig with the highest priority |
| `Channels` | Bit mask of eligible cameras. Must overlap Camera.ChannelMask |
| `FieldOfView` | Vertical field of view (°) |
| `BlendTime` | Transition duration. Negative values use the camera default (s) |
| `BlendStyle` | Transition style. Default uses the camera setting |
| `UpdateAlways` | Tracks targets while inactive so the rig is ready for a cut |

#### Follow

Stays at an offset from a target. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Orbit`](#orbit), [`ThirdPerson`](#thirdperson), [`FirstPerson`](#firstperson), [`Dolly`](#dolly), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | Follow target |
| `Offset` | Position relative to the target (m) |
| `InTargetSpace` | Rotates the offset with the target. Disable to use world coordinates |
| `Damping` | Time to catch up to the target (s) |

#### Orbit

Circles a target at a distance. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Follow`](#follow), [`ThirdPerson`](#thirdperson), [`FirstPerson`](#firstperson), [`Dolly`](#dolly), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | Orbit target |
| `Distance` | Orbit radius (m) |
| `MinDistance` | Minimum zoom distance (m) |
| `MaxDistance` | Maximum zoom distance (m) |
| `Yaw` | Orbit angle around the target (°) |
| `Pitch` | Vertical orbit angle. Negative values place the camera above the target (°) |
| `Height` | Aim height above the target origin (m) |
| `Damping` | Time to catch up to the moving target (s) |
| `ZoomAction` | Axis1 zoom action. Positive values zoom in and negative values zoom out |
| `FirstPersonBelow` | Switches to first person below this distance (m) |
| `ZoomDamping` | Zoom transition time. Set to 0 for instant zoom (s) |

#### ThirdPerson

Positions the camera over the target's shoulder. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Follow`](#follow), [`Orbit`](#orbit), [`FirstPerson`](#firstperson), [`Dolly`](#dolly), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | Target for the over-the-shoulder view |
| `Distance` | Camera distance behind the shoulder (m) |
| `ShoulderOffset` | Shoulder position in the target's local coordinates (m) |
| `Damping` | Time to catch up to the target (s) |

#### FirstPerson

Positions the camera at eye level. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Follow`](#follow), [`Orbit`](#orbit), [`ThirdPerson`](#thirdperson), [`Dolly`](#dolly), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | First-person view target |
| `Height` | Eye height above the target origin (m) |

#### Dolly

Moves the camera along a rail. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Follow`](#follow), [`Orbit`](#orbit), [`ThirdPerson`](#thirdperson), [`FirstPerson`](#firstperson), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Path` | Object with the Curve component that defines the camera rail |
| `Position` | Normalized position along the rail from 0 to 1 |
| `Track` | Keeps the camera at the nearest point on the rail to this target |
| `Damping` | Time to reach the target position (s) |

#### LookAt

Turns to face a target. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Composer`](#composer), [`PanTilt`](#pantilt), [`GroupComposer`](#groupcomposer), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | Look target |
| `Offset` | Aim point relative to the target origin (m) |
| `Damping` | Time to turn toward the target (s) |

#### Composer

Keeps a target framed. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`LookAt`](#lookat), [`PanTilt`](#pantilt), [`GroupComposer`](#groupcomposer), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | Framing target |
| `Offset` | Framing point relative to the target origin (m) |
| `ScreenX` | Horizontal position of the target in the frame |
| `ScreenY` | Vertical position of the target in the frame |
| `DeadZoneWidth` | Fraction of frame width the target can traverse without rotating the camera |
| `DeadZoneHeight` | Fraction of frame height the target can traverse without rotating the camera |
| `SoftZoneWidth` | Horizontal correction zone as a fraction of frame width |
| `SoftZoneHeight` | Vertical correction zone as a fraction of frame height |
| `Damping` | Time to restore the target's screen position (s) |

#### PanTilt

Lets the player rotate the camera. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`LookAt`](#lookat), [`Composer`](#composer), [`GroupComposer`](#groupcomposer), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Yaw` | Rotation around the up axis (°) |
| `Pitch` | Vertical rotation. Positive values look up (°) |
| `MinPitch` | Lower limit on vertical rotation (°) |
| `MaxPitch` | Upper limit on vertical rotation (°) |
| `Action` | Name of the 2D input action for rotation. Leave empty to disable input |
| `Sensitivity` | Degrees of rotation per unit of input (×) |

#### Confiner

Confines the camera to a box. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig).

| Field | Description |
|---|---|
| `Bounds` | Object whose bounds constrain the camera position |
| `Padding` | Minimum distance from the inside faces of the box (m) |

#### CameraNoise

Simulates handheld camera motion. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig).

| Field | Description |
|---|---|
| `Amplitude` | Angular sway amplitude (°) |
| `PositionAmplitude` | Positional sway amplitude (m) |
| `Frequency` | Approximate sway cycles per second (×) |

#### ImpulseSource

Emits camera shake impulses. Host: `Object`. Category: Camera.

| Field | Description |
|---|---|
| `Shape` | Change in shake amplitude over time |
| `Strength` | Shake amplitude at the source (m) |
| `Duration` | Duration of a single shake (s) |
| `Radius` | Maximum range. Set to 0 for uniform strength at any distance (m) |
| `PropagationSpeed` | Speed of propagation to listeners. Set to 0 for instant delivery (m/s) |
| `Channels` | Bit mask of listener channels that receive this impulse |

#### ImpulseListener

Applies camera shake impulses. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig).

| Field | Description |
|---|---|
| `Channels` | Bit mask of impulse channels the listener accepts |
| `Gain` | Multiplier for received impulse strength (×) |

#### TargetGroup

Groups camera targets. Host: `Object`. Category: Camera.

| Field | Description |
|---|---|
| `Tag` | Tag that identifies group members |
| `Padding` | Extra space around each group member (m) |

#### GroupComposer

Frames a group. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`LookAt`](#lookat), [`Composer`](#composer), [`PanTilt`](#pantilt), [`StateDrivenRig`](#statedrivenrig).

| Field | Description |
|---|---|
| `Target` | Object with the TargetGroup component to frame |
| `Framing` | Fraction of screen height occupied by the group |
| `AdjustFieldOfView` | Widens the field of view to fit the group without moving the camera back |
| `MinFieldOfView` | Minimum field of view (°) |
| `MaxFieldOfView` | Maximum field of view (°) |
| `MinDistance` | Minimum distance from the group center (m) |
| `MaxDistance` | Maximum distance from the group center (m) |
| `Damping` | Time to reframe the group (s) |

#### StateDrivenRig

Selects a child rig based on state. Host: `Object`. Category: Camera. Requires: [`CameraRig`](#camerarig). Incompatible with: [`Follow`](#follow), [`Orbit`](#orbit), [`ThirdPerson`](#thirdperson), [`FirstPerson`](#firstperson), [`Dolly`](#dolly), [`LookAt`](#lookat), [`Composer`](#composer), [`PanTilt`](#pantilt), [`GroupComposer`](#groupcomposer).

| Field | Description |
|---|---|
| `Target` | Object whose Movement mode selects the child rig |

#### LodGroup

Controls rendering of distant groups. Host: `Object`. Category: Rendering.

| Field | Description |
|---|---|
| `Mode` | Rendering mode for distant groups |
| `VisibilityRange` | Maximum rendering distance. Set to 0 for unlimited range (m) |

#### Animator

Plays animations on the rig below this Object. Host: `Object`. Category: Rendering.

| Field | Description |
|---|---|
| `SkeletonRoot` | Root limb of the skeleton. Defaults to this object |

- `AnimationPlayed(animationTrack: AnimationTrack)`: Fires when an animation track starts playing on the rig.

#### NavArea

Sets the pathfinding cost within the volume. Host: `Object`. Category: Gameplay.

| Field | Description |
|---|---|
| `Label` | Key in the agent's Costs table for traversing this area |
| `PassThrough` | Allows agents to plan paths through this object |

#### Clickable

Enables player clicks. Host: `Object`. Category: Gameplay.

| Field | Description |
|---|---|
| `MaxActivationDistance` | Maximum distance from the player's character for a click (m) |

- `Clicked(player: Player)`: Fires when a player within range clicks the object. Trigger zones, water and the player's body do not block clicks.
- `HoverEnter(player: Player)`: Fires when a player's pointer enters the object.
- `HoverLeave(player: Player)`: Fires when a player's pointer leaves the object.

#### ProximityPrompt

Displays an interaction key to nearby players. Host: `Object`. Category: Gameplay.

| Field | Description |
|---|---|
| `Enabled` | Shows the prompt and accepts input |
| `ActionText` | Action label, such as Open |
| `ObjectText` | Object label, such as Door |
| `HoldDuration` | Required hold time. Set to 0 to activate on press (s) |
| `MaxActivationDistance` | Maximum distance for prompt activation (m) |
| `RequiresLineOfSight` | Shows the prompt only when the player has an unobstructed view |
| `ClickablePrompt` | Allows clicks and taps on the prompt to activate it |
| `KeyboardKeyCode` | Keyboard key that activates the prompt |
| `GamepadKeyCode` | Gamepad button that activates the prompt |
| `Exclusivity` | Determines which prompts can appear together |
| `Style` | Uses the default prompt UI or a custom interface supplied by the game |
| `UIOffset` | Screen offset from the default prompt position (px) |

- `Triggered(player: Player)`: Fires when a player holds the activation key for HoldDuration.
- `TriggerEnded(player: Player)`: Fires when a player releases the key before activation.
- `PromptShown(inputType: EnumItem)`: Reports the input type (Enum.UserInputType) when the prompt appears.
- `PromptHidden()`: Fires when the prompt disappears.
- `PromptButtonHoldBegan(player: Player)`: Fires when a player starts holding the activation key.
- `PromptButtonHoldEnded(player: Player)`: Fires when the hold ends, even if the prompt never activated.

#### ParticleAttractor

Attracts nearby particles. Host: `Object`. Category: Rendering.

| Field | Description |
|---|---|
| `Enabled` | Enables the force field |
| `Strength` | Attraction strength. Negative values repel (m/s²) |
| `Shape` | Spherical region or the object's bounding box |
| `Radius` | Radius of the spherical region (m) |
| `Attenuation` | Rate at which attraction decreases with distance |
| `Directionality` | Bias toward motion along the axis instead of toward the center |

#### EntitySpawner

Maintains lightweight copies of a shape inside the box. Host: `Object`. Category: Gameplay. Requires: [`Geometry`](#geometry).

| Field | Description |
|---|---|
| `Enabled` | Maintains the target entity count |
| `Count` | Number of live entities to maintain |
| `Shape` | Shape of each spawned entity |
| `Color` | Color of each spawned entity |
| `EntitySize` | Dimensions of each spawned entity (m) |
| `Speed` | Movement speed in each entity's individual direction (m/s) |
| `Spin` | Rotation speed of each entity (rad/s) |
| `Lifetime` | Entity lifetime. Set to 0 to disable expiry (s) |
| `GravityScale` | World gravity multiplier for spawned entities (×) |

#### FogVolume

Fills its box with fog. Host: `Object`. Category: Rendering. Requires: [`Geometry`](#geometry).

| Field | Description |
|---|---|
| `Enabled` | Renders the fog volume |
| `Shape` | Fog shape within the bounding box |
| `Density` | Light attenuation per meter. A density of 0.1 transmits about one third of the light over 10 meters |
| `Albedo` | Color of scattered light |
| `Emission` | Color of light emitted by the fog |
| `EmissionBrightness` | Brightness of emitted light (×) |
| `HeightFalloff` | Height above the base over which density falls by two thirds. Set to 0 for uniform density (m) |
| `EdgeFade` | Softness of the transition at the volume boundary |
| `Anisotropy` | Bias between backward and forward scattering |
| `Noise` | Strength of the noise that breaks fog into wisps |
| `NoiseScale` | Size of features in the noise pattern (m) |
| `NoiseVelocity` | Drift velocity of the noise pattern (m/s) |
| `DensityTexture` | 3D texture or flipbook of slices mapped across the volume to control fog density |

#### ReflectionProbe

Defines reflections for glossy surfaces inside the box. Host: `Object`. Category: Rendering. Requires: [`Geometry`](#geometry).

| Field | Description |
|---|---|
| `Enabled` | Applies reflections to surfaces inside the probe bounds |
| `Intensity` | Strength of the reflected image (×) |
| `BlendDistance` | Distance over which reflections fade in from the box boundary (m) |
| `ParallaxCorrection` | Projects reflections onto the box to align them with room surfaces |
| `UpdateMode` | Determines when the probe captures its surroundings |
| `ProjectionSize` | Size of the reflection projection box. Zero uses the probe bounds (m) |
| `ProjectionOffset` | Projection box offset from the probe center (m) |
| `Priority` | The highest priority probe takes precedence in overlapping regions |
| `BakedLighting` | Baked data written by Studio |

- `BakeCompleted()`: Fires when the probe receives new baked lighting data.

#### LightProbeVolume

Stores baked indirect light for objects inside the box. Host: `Object`. Category: Rendering. Requires: [`Geometry`](#geometry).

| Field | Description |
|---|---|
| `Enabled` | Applies probe lighting inside the volume |
| `Intensity` | Probe lighting intensity (×) |
| `ProbeSpacing` | Distance between adjacent probes (m) |
| `Bounces` | Number of light bounces to bake |
| `BlendDistance` | Distance over which reflections fade in from the box boundary (m) |
| `SkyOcclusion` | Uses current sky lighting for areas exposed to the sky |
| `NormalBias` | Sample offset along the surface normal to reduce light leaking through walls (m) |
| `ViewBias` | Sample offset toward the camera (m) |
| `Priority` | The highest priority volume takes precedence in overlapping regions |
| `BakedLighting` | Baked data written by Studio |

- `BakeCompleted()`: Fires when the volume receives new baked lighting data.

#### DecalProjector

Projects a texture onto surfaces inside the box. Host: `Object`. Category: Rendering. Requires: [`Geometry`](#geometry).

| Field | Description |
|---|---|
| `Enabled` | Draws the effect |
| `Texture` | Projected texture |
| `NormalMap` | Projected normal map |
| `SurfaceMap` | Projected roughness, metalness and height maps |
| `Color` | Color multiplier for the projected texture |
| `Transparency` | Projected texture transparency |
| `AngleFade` | Fade strength on surfaces facing away from the projector |
| `SortOrder` | Projectors with higher values draw last |

#### Volume

Overrides atmosphere, post-processing, and reverb while the camera is inside the box. Host: `Object`. Category: Rendering. Requires: [`Geometry`](#geometry).

| Field | Description |
|---|---|
| `Enabled` | Enables volume blending |
| `Global` | Applies the volume everywhere using only its weight |
| `Shape` | Fog shape within the bounding box |
| `Priority` | Volumes with higher priority apply last in overlapping regions |
| `BlendDistance` | Distance outside the box over which the volume fades in (m) |
| `Weight` | Blend weight at full influence |
| `Reverb` | Reverb while the camera is inside the volume. NoReverb preserves Audio.AmbientReverb |

#### GravityField

Applies local gravity within a volume. Host: `Object`. Category: Physics.

| Field | Description |
|---|---|
| `Enabled` | Enables the force field |
| `Shape` | Spherical field or box with a uniform direction |
| `Strength` | Attraction strength. Negative values repel (m/s²) |
| `Radius` | Radius of the spherical field (m) |
| `Direction` | Gravity direction in the box's local coordinates |
| `Falloff` | Rate at which gravity decreases with distance from the sphere center |
| `Priority` | The highest priority field takes precedence where fields overlap |
| `Additive` | Adds this field to the existing gravity |

#### Highlight

Adds an outline and fill. Host: `Object`. Category: Rendering.

| Field | Description |
|---|---|
| `Enabled` | Draws the highlight |
| `Shape` | Box or sphere centered on the object |
| `Color` | Outline color |
| `Transparency` | Outline transparency |
| `LineThickness` | Outline width (m) |
| `FillColor` | Interior color |
| `FillTransparency` | Interior transparency |
| `AlwaysOnTop` | Draws over objects that would otherwise obscure the highlight |

#### Movement

Controls character movement. Host: `Object`. Category: Gameplay. Usually with: [`WalkMode`](#walkmode), [`FallMode`](#fallmode), [`SwimMode`](#swimmode), [`ClimbMode`](#climbmode).

| Field | Description |
|---|---|
| `Enabled` | Enables character movement |
| `HipHeight` | Distance from the root to the ground (m) |
| `TurnSpeed` | Angular velocity |
| `Mass` | Mass used during pushing. Set to 0 to calculate it from character size (kg) |
| `PushStrength` | Force applied to objects on contact. Set to 0 to disable pushing (×) |
| `AutoRotate` | Turns the character to face the direction of movement |
| `Root` | Object to move. Defaults to the body root |
| `HitboxSize` | Dimensions of the collision box (m) |
| `UpDirection` | Up vector. A zero vector derives the up direction from gravity |
| `CollisionType` | Collision mode for the character body |

#### TrackedPose

Follows the VR player's head or hand. Host: `Object`. Category: Camera.

| Field | Description |
|---|---|
| `Source` | Tracked device to follow (head or hand) |

#### Curve

A line through space: roads, rails, rivers and paths. Host: `Object`. Category: Shape.

| Field | Description |
|---|---|
| `Type` | CatmullRom interpolates through the points. Bezier uses each point's handles |
| `Closed` | Connects the last point to the first |

#### FollowCurve

Moves along a curve. Host: `Object`. Category: Gameplay.

| Field | Description |
|---|---|
| `Curve` | Object whose Curve component defines the path |
| `Speed` | Travel speed. Negative values reverse direction (m/s) |
| `Distance` | Distance along the curve (m) |
| `End` | Stops, loops to the start or reverses direction at each endpoint |
| `Align` | Orients the object along the curve tangent |
| `Playing` | Advances along the curve |
| `Offset` | Offset in the local coordinate frame of the curve (m) |

#### CurveMesh

A mesh swept along a curve. Host: `Object`. Category: Shape. Requires: [`Geometry`](#geometry). Usually with: [`Renderable`](#renderable).

| Field | Description |
|---|---|
| `Curve` | Object that supplies the sweep path. Defaults to the object's own Curve, then its parent's |
| `Profile` | Road, Pipe, Rail, Wall or Fence |
| `Width` | Road width, pipe width or gap between rails (m) |
| `Height` | Road thickness or height of the wall, rail or fence (m) |
| `Sides` | Number of sides in the pipe cross section |
| `Spacing` | Spacing between fence posts (m) |
| `TextureLength` | Distance covered by one texture repeat (m) |

#### CurveScatter

Copies of an Object spaced along a curve. Host: `Object`. Category: Shape.

| Field | Description |
|---|---|
| `Template` | Object to copy along the curve |
| `Curve` | Object that defines the scatter path. Defaults to the object's own Curve, then its parent's |
| `Spacing` | Distance between copies (m) |
| `Jitter` | Maximum displacement along the curve as a fraction of Spacing |
| `Spread` | Maximum displacement to either side of the path (m) |
| `Align` | Aligns each copy with the curve tangent |
| `Turn` | Maximum rotation around each copy's up axis (°) |
| `Seed` | Seed for the distribution of copies |
| `Offset` | Offset in the local curve frame (X right, Y up, Z forward) (m) |
| `Stretch` | Stretches each copy to fill the distance to the next one |

#### CurveTerrain

Shapes terrain along a curve. Host: `Object`. Category: Shape.

| Field | Description |
|---|---|
| `Enabled` | Applies the terrain modification |
| `Mode` | Flatten (a road bed), Carve (a river bed), Raise (an embankment), Paint or Tunnel |
| `Width` | Width perpendicular to the curve (m) |
| `Depth` | Depth below the curve in Carve mode or tunnel height in Tunnel mode (m) |
| `Shoulder` | Distance over which the modified surface blends into the surrounding terrain (m) |
| `Material` | Material of the modified terrain |
| `Layer` | Name of the terrain layer to use instead of Material |
| `Softness` | Material transition width from a sharp boundary at 0 to half the path width at 1 |
| `Breakup` | Amount of random variation along the material boundary |
| `Curve` | Object that supplies the path. Defaults to the object's own Curve, then its parent's |
| `Order` | Higher values take precedence at intersections |

#### TerrainStamp

A hill, a mountain, a crater or a heightmap that shapes the terrain. Host: `Object`. Category: Shape.

| Field | Description |
|---|---|
| `Enabled` | Applies the terrain modification |
| `Shape` | Hill, Mountain, Ridge (its crest runs along X), Mesa, Crater, or Image for a heightmap |
| `Image` | Grayscale heightmap. White marks the highest elevation. Use 16-bit images for smoother slopes |
| `Size` | Width along X, height range along Y and depth along Z (m) |
| `Seed` | Seed for terrain shape variation |
| `Mode` | Add offsets the ground. Raise and Lower keep the higher and lower elevations respectively. Replace uses the stamp height |
| `Falloff` | Fraction of the stamp that blends into the terrain from the edge inward |
| `Material` | Material on steep slopes |
| `Layer` | Name of the terrain layer to use on steep slopes instead of Material |
| `BareSlope` | Minimum slope for applying Material. Use 0 for full coverage or 90 to retain the original material (°) |
| `Order` | Applies overlapping stamps in ascending order |

#### Water

A lake, a river, a sea or a pool. Host: `Object`. Category: Shape.

| Field | Description |
|---|---|
| `Enabled` | Enables the water surface |
| `Form` | Lake fills a basin, River follows a curve, Sea extends indefinitely and Pool uses the object's shape |
| `Width` | River width perpendicular to the curve (m) |
| `Depth` | Riverbed depth. Set to 0 to preserve the terrain (m) |
| `Speed` | Flow speed on gentle slopes. Steeper slopes increase the speed (m/s) |
| `Bank` | Distance over which the riverbank blends into the surrounding terrain (m) |
| `BedMaterial` | Riverbed material |
| `BedLayer` | Name of the terrain layer to use for the riverbed instead of BedMaterial |
| `Reach` | Maximum lake extent from the object (m) |
| `Curve` | Object that defines the river path. Defaults to the object's own Curve, then its parent's |
| `Color` | Deep water color viewed from above |
| `Transparency` | Water clarity from opaque at 0 to clear at 1 |
| `WaveSize` | Wave height (m) |
| `WaveSpeed` | Wave travel speed (m/s) |
| `WaveLength` | Distance between crests. Set to 0 to derive it from wave size (m) |
| `WaveDirection` | Wave direction. A zero vector follows the wind |
| `WaveSpread` | Directional spread from waves traveling in all directions at 0 to a single swell at 1 |
| `Choppiness` | Sharpness of wave crests |
| `Ripples` | Small wave intensity |
| `Reflectance` | Strength of sky reflections |
| `Roughness` | Surface roughness from mirror-like at 0 to matte at 1 |
| `Refraction` | Distortion of submerged objects seen through the surface |
| `Caustics` | Intensity of light patterns on the bed |
| `Scattering` | Backlighting intensity at wave crests |
| `ScatterColor` | Light scattering color at wave crests |
| `Foam` | Amount of foam on waves and rapids |
| `ShoreFoam` | Amount of foam along the shoreline |
| `FoamColor` | Foam color |
| `Live` | Simulates lake and river drainage as terrain changes during play. When disabled, water settles immediately |
| `SoundVolume` | Volume of waterfalls, rapids and shore sounds. Set to 0 to mute |

#### Destructible

Defines fragments that detach on impact. Host: `Object`. Category: Physics.

| Field | Description |
|---|---|
| `Strength` | Damage required to detach a piece. Impact damage equals the impulse in N·s |
| `DamageRadius` | Distance from the impact at which damage falls to zero (m) |
| `BreakOnImpact` | Allows impact damage. Scripts can always call ApplyDamage |
| `Collapse` | Detaches pieces that lose structural support |
| `DebrisLifetime` | Lifetime of detached pieces. Set to 0 to keep them indefinitely (s) |
| `MaxDebris` | Maximum number of detached pieces. Removes the oldest first |
| `Pattern` | Voronoi distributes pieces evenly, Clustered groups them near points, Slices uses planes and Points creates one piece per point |
| `Pieces` | Target number of fracture pieces |
| `Seed` | Seed for the fracture pattern |
| `InsideColor` | Color of exposed cut faces |
| `InsideMaterial` | Material of exposed cut faces |
| `InsideTexture` | Texture on cut faces (image or texture graph output) |

- `Broken(pieces: number, position: Vector3)`: Reports the number of pieces detached and the position of the impact or damage.

#### FarLook

Uses baked maps starting at the specified level of detail. Host: `Object`. Category: Rendering. Requires: [`Renderable`](#renderable).

| Field | Description |
|---|---|
| `FromLevel` | First automatic level of detail that uses these maps. Level 1 is the first simplified mesh |
| `ColorMap` | Surface color sampled at the mesh UV coordinates |
| `NormalMap` | Tangent-space normals |
| `RoughnessMap` | Roughness |
| `MetalnessMap` | Metalness |
| `OcclusionMap` | Ambient occlusion |
| `EmissiveMask` | Mask that selects emissive areas |

### GUI elements

#### Layout

Arranges its children: a row, a column, a grid or pages. Host: `GuiObject`. Category: Layout.

| Field | Description |
|---|---|
| `Flow` | Layout mode. Rows and columns support reverse order |
| `Gap` | Spacing between adjacent children (px) |
| `Align` | Child alignment across the layout axis |
| `Justify` | Distribution of children along the layout axis |
| `Wrap` | Wraps children that exceed the available space onto the next line |
| `LineGap` | Spacing between wrapped lines (px) |
| `CellSize` | Grid cell dimensions |
| `CellPadding` | Spacing between grid cells |
| `Page` | Child to display in Pages mode |
| `Enabled` | Applies the layout to child elements |

#### Padding

Space inside its edges. Host: `GuiObject`. Category: Layout.

| Field | Description |
|---|---|
| `Left` | Space inside the left edge (px) |
| `Right` | Space inside the right edge (px) |
| `Top` | Space inside the top edge (px) |
| `Bottom` | Space inside the bottom edge (px) |

#### Scale

Scales it and everything in it. Host: `GuiObject`. Category: Layout.

| Field | Description |
|---|---|
| `Value` | Scale factor for the element and its descendants (×) |

#### SizeLimit

The smallest and largest it gets. Host: `GuiObject`. Category: Layout.

| Field | Description |
|---|---|
| `MinSize` | Minimum element size (px) |
| `MaxSize` | Maximum element size (px) |

#### TextSizeLimit

The smallest and largest its scaled text gets. Host: `GuiObject`. Category: Layout.

| Field | Description |
|---|---|
| `Min` | Minimum text size during automatic scaling (px) |
| `Max` | Maximum text size during automatic scaling (px) |

#### AspectRatio

Keeps its width and height in proportion. Host: `GuiObject`. Category: Layout.

| Field | Description |
|---|---|
| `Ratio` | Width divided by height |
| `Type` | Fits the element within its bounds or scales it with its parent |
| `DominantAxis` | Dimension to preserve when scaling with the parent |

#### Corner

Rounds its corners. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Radius` | Corner radius (px) |

#### Stroke

A line round its edge or its text. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Thickness` | Stroke width (px) |
| `Color` | Stroke color |
| `Transparency` | Stroke transparency |
| `Alignment` | Stroke position relative to the edge |
| `Mode` | Applies the stroke to the border or to the text, if present |
| `DashLength` | Dash length. Set to 0 for a solid stroke (px) |
| `DashGap` | Spacing between dashes (px) |
| `Stops` | Gradient stops along the stroke |
| `Direction` | Direction of the stroke gradient |
| `Enabled` | Draws the stroke |

#### Outline

A ring just outside its edge, such as a focus ring. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Thickness` | Outline width (px) |
| `Color` | Outline color |
| `Transparency` | Outline transparency |
| `Enabled` | Draws the outline |

#### Gradient

Paints its fill or stroke with blended colors. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Stops` | Gradient colors and their positions |
| `Sweep` | Linear, radial or angular gradient |
| `Direction` | Direction of the linear gradient |
| `Paints` | Applies the gradient to the fill, stroke or both |
| `Origin` | Center of the radial or angular gradient |
| `Reach` | Radius of the radial gradient |
| `Round` | Preserves a circular gradient on rectangular elements |
| `Enabled` | Applies the gradient |

#### Shadow

A soft shadow behind it. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Color` | Shadow color |
| `Opacity` | Shadow opacity |
| `Blur` | Shadow blur radius (px) |
| `Cast` | Shadow offset (px) |
| `Spread` | Distance the shadow extends beyond the edge (px) |
| `Enabled` | Draws the shadow |

#### InnerShadow

A shadow or lit edge inside it. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Color` | Inner shadow color. Use white to highlight the edge |
| `Opacity` | Inner shadow opacity |
| `Blur` | Shadow blur radius (px) |
| `Cast` | Offset of the inner shadow (px) |
| `Spread` | Distance the shadow extends into the element (px) |
| `Enabled` | Draws the inner shadow |

#### Backdrop

Blurs what is behind it. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Blur` | Blur radius for content behind the element (px) |
| `Saturation` | Saturation of the background after filtering (×) |
| `Enabled` | Applies the backdrop blur |

#### Line

A smooth line through points, or a shape they enclose. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Curved` | Interprets points as cubic Bézier segments. Each segment adds two control points and an endpoint |
| `Closed` | Connects the last point to the first so the path can be filled |
| `Thickness` | Line width. Set to 0 to hide the line (px) |
| `Color` | Stroke color |
| `Transparency` | Stroke transparency |
| `Stops` | Gradient stops from the start of the path to the end |
| `DashLength` | Dash length. Set to 0 for a solid stroke (px) |
| `DashGap` | Spacing between dashes (px) |
| `Glow` | Radius of the glow around the line (px) |
| `GlowTransparency` | Glow transparency |
| `FillColor` | The color inside a closed path |
| `FillTransparency` | Fill transparency. Set to 1 to disable the fill |
| `Enabled` | Draws the line |

#### Effect

Applies a custom GPU shader. Host: `GuiObject`. Category: Style.

| Field | Description |
|---|---|
| `Shader` | GuiShader used to draw the effect |
| `Target` | Applies the shader to the box, text, image or entire subtree |
| `Progress` | Transition progress from 0 to 1. Sets params.progress and supplies progress() when Duration is 0 |
| `Intensity` | Effect strength passed as params.intensity |
| `Color` | Primary color passed as params.color |
| `Color2` | Secondary color passed as params.color2 |
| `Color3` | Third color passed as params.color3 |
| `Speed` | Playback rate for time(), passed as params.speed (×) |
| `Scale` | Pattern scale passed as params.scale (×) |
| `Origin` | Normalized position within the box, measured from the top left (params.origin) |
| `Direction` | Effect direction, such as the direction of a wipe (params.direction) |
| `Seed` | Random seed for this element (params.seed) |
| `Overflow` | Extra drawing space outside the box for effects such as glows (px) |
| `Duration` | Timeline length for elapsed() and progress() after the element appears. At 0, progress() returns Progress (s) |
| `Replay` | Changing this value restarts the timeline |
| `BehindBlur` | Background blur radius for sample_behind_blurred (px) |
| `Enabled` | Draws the effect |

### Lighting and Cameras

#### Sky

The sky dome, its sun, moon and stars, or an environment map. Host: `Environment`, `LightingScenario`. Category: Environment.

| Field | Description |
|---|---|
| `SkyboxHdr` | Equirectangular .hdr environment map for the sky and lighting. Overrides the six skybox faces |
| `StarCount` | Number of stars visible at night |
| `CelestialBodiesShown` | Draws the sun and moon |
| `SkyBrightness` | Physical sky brightness, independent of direct sunlight on surfaces |
| `TwilightGlow` | Sky glow at sunrise and sunset |
| `SkyboxBrightness` | Intensity multiplier for environment lighting |
| `SkyboxRotation` | Rotation of the environment map around the up axis (°) |
| `SunAngularSize` | Apparent angular diameter of the sun (°) |
| `MoonAngularSize` | Apparent angular diameter of the moon (°) |
| `MoonPhase` | Lunar phase from 0 to 1. Both endpoints represent a new moon and 0.5 represents a full moon |
| `SkyboxBk` | Image asset for the back skybox face |
| `SkyboxDn` | Image asset for the bottom skybox face |
| `SkyboxFt` | Image asset for the front skybox face |
| `SkyboxLf` | Image asset for the left skybox face |
| `SkyboxRt` | Image asset for the right skybox face |
| `SkyboxUp` | Image asset for the top skybox face |

#### Atmosphere

The air: haze, its color and how the sky scatters light. Host: `Environment`, `LightingScenario`, `Volume`. Category: Environment.

| Field | Description |
|---|---|
| `Density` | Atmospheric density |
| `Color` | Tint applied to objects viewed through the atmosphere |
| `DecayColor` | Atmospheric tint away from the sun |
| `Glare` | Intensity of the glow around the sun |
| `Haze` | Haze intensity at the horizon |
| `DistanceOffset` | Haze start position from −1 at the camera to 1 at the horizon |
| `HeightFalloff` | Rate at which air density decreases with altitude |
| `HeightOffset` | Reference altitude for air density (m) |
| `PlanetRadius` | Planet radius used to calculate the horizon distance. Earth has a radius of about 6360 km (km) |
| `RayleighScattering` | Rayleigh scattering relative to Earth. Higher values produce a bluer sky (×) |
| `MieScattering` | Scattering by dust and haze relative to Earth (×) |
| `OzoneAbsorption` | Ozone absorption relative to Earth. Affects the blue tint after sunset (×) |

#### Clouds

A layer of clouds drifting overhead. Host: `Environment`, `LightingScenario`. Category: Environment.

| Field | Description |
|---|---|
| `Cover` | Fraction of sky covered by clouds |
| `Density` | Cloud opacity |
| `Color` | Cloud color |
| `WindSpeed` | Cloud drift speed (m/s) |
| `WindDirection` | Cloud drift direction |
| `Altitude` | Height of the volumetric cloud base above the ground (m) |
| `Thickness` | Vertical thickness of the volumetric cloud layer (m) |
| `Detail` | Amount of fine detail along cloud edges |
| `Seed` | Seed for the cloud distribution |
| `Scale` | Scale of cloud formations and their spacing. A value of 2 doubles both (×) |
| `Variation` | Cloud distribution from uniform cover at 0 to distinct banks at 1 |
| `Evolution` | Rate at which drifting clouds change shape |
| `HighCover` | Coverage of thin clouds above the main layer |
| `HighImage` | Optional equirectangular map of high clouds lit by the sun. White represents cloud and black represents clear sky. Defaults to procedural clouds |
| `Enabled` | Draws the cloud layer |

#### Lightmaps

Stores baked lighting for static objects. Host: `Environment`. Category: Environment.

| Field | Description |
|---|---|
| `Enabled` | Uses baked lightmaps for static objects. When disabled, lighting comes from probes and dynamic global illumination |
| `TexelsPerMetre` | Lightmap resolution in texels per meter of surface |
| `MaxAtlasSize` | Each lightmap page's width and height in texels |
| `Padding` | Padding in texels around each chart to prevent sampling adjacent charts |
| `MaxCharts` | Objects exceeding this chart count receive no lightmap |
| `Bounces` | Number of light bounces to bake |
| `Samples` | Rays per texel per bounce. More rays reduce noise and increase bake time |
| `BakedLighting` | Lightmap data written by Studio during baking |

#### Bloom

Adds a glow around bright regions. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Bloom intensity |
| `Size` | Bloom radius |
| `Threshold` | Minimum pixel brightness that contributes to bloom |
| `EnergyConserving` | Redistributes light from bright pixels to preserve overall frame brightness |
| `GlowHalo` | Strength of the separate Glow halo. Set to 0 to use bloom alone |
| `GlowHaloSize` | Scale factor for the default Glow halo radius (×) |
| `Enabled` | Applies the effect |

#### Blur

Blurs the whole frame. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Size` | Blur radius for the full frame (px) |
| `Enabled` | Applies the effect |

#### ColorCorrection

Brightness, contrast, saturation and tint of the frame. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Brightness` | Brightness adjustment |
| `Contrast` | Contrast adjustment |
| `Saturation` | Color saturation adjustment |
| `TintColor` | Color multiplier applied to the frame |
| `Enabled` | Applies the effect |

#### ColorGrading

Tints shadows, midtones and highlights, or grades through a lookup table. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `ShadowsTint` | Shadow tint |
| `MidtonesTint` | Midtone tint |
| `HighlightsTint` | Highlight tint |
| `Temperature` | White point in kelvin. Values above 6500 warm the image and lower values cool it |
| `Tint` | White balance shift toward magenta for positive values and green for negative values |
| `LookupTable` | Lookup table asset for color grading |
| `LookupStrength` | Strength of the color grading lookup table |
| `Enabled` | Applies the effect |

#### DepthOfField

Blurs regions in front of and behind the focal plane. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `FocusDistance` | Distance from the camera to the focal plane (m) |
| `InFocusRadius` | Depth of the region in focus (m) |
| `NearIntensity` | Blur strength in front of the focus region |
| `FarIntensity` | Blur strength behind the focus region |
| `Enabled` | Applies the effect |

#### SunRays

Rays of light streaming from the sun. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Ray intensity |
| `Spread` | Ray spread |
| `Enabled` | Applies the effect |

#### Vignette

Darkens the edges of the frame. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Vignette strength at the edges of the frame |
| `Size` | Distance the vignette extends toward the center |
| `Smoothness` | Softness of the vignette edge |
| `Color` | Vignette color |
| `Enabled` | Applies the effect |

#### ChromaticAberration

Separates color channels near the frame edges. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Color channel separation at the frame edges |
| `Enabled` | Applies the effect |

#### LensDistortion

Bends the frame as a wide lens does. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Lens distortion strength. Negative values pinch the image |
| `Zoom` | Zoom factor used to crop distorted edges (×) |
| `Enabled` | Applies the effect |

#### FilmGrain

A film's grain over the frame. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Film grain intensity |
| `Size` | Grain size (×) |
| `Enabled` | Applies the effect |

#### MotionBlur

Blurs fast motion across the frame. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Blur strength for moving objects |
| `Enabled` | Applies the effect |

#### LocalExposure

Brings bright and dark regions toward middle gray, keeping their detail. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `HighlightContrastScale` | Fraction of highlight contrast preserved |
| `ShadowContrastScale` | Fraction of shadow contrast preserved |
| `DetailStrength` | Fine detail enhancement |
| `Enabled` | Applies the effect |

#### GlobalIllumination

Controls the intensity of dynamic indirect lighting. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `IndirectIntensity` | Intensity of bounced light and skylight (×) |
| `Enabled` | Enables dynamic global illumination |

#### LensFlare

Ghosts and a halo from the brightest lights, as a camera's lens makes. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Intensity` | Lens flare intensity |
| `Threshold` | Minimum apparent brightness for a light to produce a flare |
| `Color` | Lens flare tint |
| `Halo` | Intensity of the ring around bright lights |
| `Dirt` | Light scattered by dust and smudges on the lens |
| `Enabled` | Applies the effect |

#### Wetness

The place after rain: darker, glossier surfaces and puddles. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Wetness` | Surface wetness in areas exposed to the sky |
| `Puddles` | Puddle coverage on flat ground |
| `Rain` | Rain intensity on puddles |
| `Enabled` | Applies the effect |

#### Snow

Adds snow to upward-facing surfaces exposed to the sky. Host: `Environment`, `Camera`, `Volume`. Category: PostEffect.

| Field | Description |
|---|---|
| `Coverage` | Snow coverage on upward-facing surfaces exposed to the sky |
| `Enabled` | Applies the effect |

#### Fog

Mist over the ground, lit with light shafts and lamps, and how light diffuses through fog. Host: `Environment`, `Camera`, `Volume`. Category: Environment.

| Field | Description |
|---|---|
| `Density` | Fraction of light absorbed per meter at the specified height |
| `Color` | Color of light scattered by fog |
| `Height` | Altitude below which fog density is highest (m) |
| `HeightFalloff` | Height over which density drops by two thirds. Set to 0 for uniform density (m) |
| `StartDistance` | Distance from the camera to the start of the fog (m) |
| `Anisotropy` | Bias toward forward scattering. Positive values create a glow around light sources seen through fog |
| `Emission` | Color of light emitted by fog |
| `EmissionBrightness` | Brightness of light emitted by fog |
| `SunScattering` | Scattering intensity for sunlight and moonlight (×) |
| `LightScattering` | Scattering intensity for lights marked Volumetric (×) |
| `AmbientScattering` | Scattering intensity for skylight and indirect light (×) |
| `MultipleScattering` | Multiple scattering carries light deeper into dense fog and softens shadows |
| `Diffusion` | Light spread through fog and fog volumes. Higher values soften distant objects and add halos around lights |
| `DiffusionSize` | Radius of the diffusion effect |
| `Noise` | Strength of the noise that breaks fog into wisps |
| `NoiseScale` | Size of fog wisps (m) |
| `NoiseVelocity` | Wisp drift speed (m/s) |
| `Volumetric` | Enables fog shadows, light shafts, local lights and wisps when supported by the quality preset. Disable for faster, uniform fog |
| `VolumetricDistance` | Distance at which volumetric fog switches to smooth fog. Set to 0 to use the quality preset (m) |
| `Smoothing` | Fraction of the previous frame retained. Higher values reduce flicker but delay lighting changes |
| `Enabled` | Applies the effect |

<!-- registry:end -->
