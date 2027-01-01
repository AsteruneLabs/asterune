# Physics and constraints

Asterune simulates rigid bodies, collisions, buoyancy, gravity fields, constraints, and spatial queries at a fixed 240 Hz internal substep (`1/240` s) within world bounds of `±280,000` m.

For how colliders bind to owning rigid bodies, how transforms propagate, and how physics state replicates over the network, see [Composition → Physics](composition.md#physics).

## World physics settings

Configure scene-wide physics under **Project Settings → Physics** (or in `settings.json` / `Settings.Physics`):

| Setting | Default | Description |
| --- | --- | --- |
| `Gravity` | `9.81` | World gravitational acceleration in m/s² (`0` to `1000`, live). |
| `GravityDirection` | `(0, -1, 0)` | Unit vector for global gravity direction (live). |
| `AllowSleep` | `true` | Lets resting dynamic bodies sleep after 0.5 s below velocity thresholds. |
| `WaterViscosity` | `1.0` | Scales drag and damping in water volumes (`0` to `100`, live). |
| `TouchesUseCollisionGroups` | `false` | When enabled, non-collidable collision groups also suppress `Touched` events. |
| `GlobalWind` | `(0, 0, 0)` | Wind vector used by particles, foliage, and environment systems (live). |

## Bodies, colliders, and sleep

- **Static geometry**: An `Object` with a `Collider` and no `RigidBody` stays fixed in the solver. Scripts can still move static colliders; characters standing on them inherit their motion.
- **Dynamic `RigidBody`** (`Mode = Enum.BodyMode.Dynamic`): Simulated under gravity, impulses, contacts, and constraints. Set `GravityScale` (`-64` to `64`), override computed `Mass` (or set `Massless = true`), read `CenterOfMass`, or apply forces via `ApplyImpulse`, `ApplyImpulseAtPosition`, `ApplyAngularImpulse`, and `GetVelocityAtPosition`.
- **Kinematic `RigidBody`** (`Mode = Enum.BodyMode.Kinematic`): Driven by scripts, tweens, `FollowCurve`, or parent motion (`Target = World | Parent | Rig`). Kinematic bodies push dynamic bodies and carry characters without being pushed back.
- **Continuous collision detection (CCD)**: Enabled automatically when a dynamic body's substep travel exceeds one quarter of its shortest dimension (switching between soft and hard swept CCD based on travel distance) or when a rigid `AlignPosition` / `AlignOrientation` constraint is active.
- **Buoyancy**: Dynamic bodies entering a `Water` volume or a `Collider` with `Material = Enum.Material.Water` experience automatic buoyancy (water density `1000` kg/m³), current drag (using static collider `SurfaceVelocity`), and vertical surface damping.

### `Collider` properties

Attach `Collider` to match the host's `Geometry` (`Source = "FromGeometry"`) or define an independent primitive (`Source = "Primitive"`, `Shape` = `Box`, `Ball`, `Capsule`, `Cylinder`, or `Wedge` with explicit `Size`).

- **`Fidelity`**: `Exact` (default), `Box`, or `Hull` (convex hull) for mesh shapes.
- **`Sensor`**: Disables solid collision response while keeping triggers, contacts, and buoyancy active.
- **`Material` / `CustomPhysicalProperties`**: Controls density, friction, and elasticity (`PhysicalProperties.new(density, friction, elasticity, frictionWeight, elasticityWeight)`), with `Friction` and `Elasticity` shortcuts.
- **`CanTouch` / `CanQuery`**: Toggle participation in `Touched` events and spatial queries.
- **`SurfaceVelocity`**: Conveyor or current velocity applied to contacting objects and characters.

## Collision groups

Register up to 32 collision groups (including `"Default"`) through the `Physics` service (`game:GetService("Physics")`) and assign each `Collider.CollisionGroup` by name:

```luau
local Physics = game:GetService("Physics")

Physics:RegisterCollisionGroup("Players")
Physics:RegisterCollisionGroup("Debris")
Physics:CollisionGroupSetCollidable("Players", "Debris", false)

debris:GetComponent(Collider).CollisionGroup = "Debris"
```

Additional `Physics` methods: `CreateCollisionGroup(name)`, `UnregisterCollisionGroup(name)` (cannot remove `"Default"`), `CollisionGroupsAreCollidable(a, b)`, `IsCollisionGroupRegistered(name)`, and `GetRegisteredCollisionGroups()`.

Collision groups can also be declared ahead of time in **Project Settings → Physics** (`CollisionGroups` and `Apart` pairs).

## Triggers, contacts, gravity fields, and explosions

- **`Trigger` component**: Attach alongside a sensor `Collider` (or create via `Object.triggerZone`) to track entering and leaving objects with `Entered(object)`, `Left(object)`, `GetInside()`, and `IsInside(object)`.
- **Contact signals**: Listen to `Object.Touched(other)` and `Object.TouchEnded(other)`. On a multi-collider `Object`, `TouchEnded` fires only after its last collider separates from `other`.
- **`GravityField` component**: Overrides or adds localized gravity (`Shape` = `Sphere`, `Box`, or `Cylinder`, `Strength`, `Radius`, `Direction`, `Falloff`, `Priority`, `Additive`). Query combined gravity at any point with `world:GetGravityAt(position)` or `field:GetPullAt(position)`.
- **`Explosion` instance**: Applies radial outward impulse within `BlastRadius` (`BlastPressure`, `Position`, `DestroyJointRadiusPercent`, `MaxSpin`, `Tumble`), damages `Destructible` objects, and fires `Hit(object, distance)`.

## Constraints and joints

Most constraints connect two attachment points (`Attachment0` and `Attachment1`, which are empty child `Object`s under the joined bodies) and share `Enabled`, `Visible`, `Color`, and read-only `Active`. Mechanical joints automatically disable collisions between the two joined bodies.

### Mechanical joints

| Class | Motion allowed | Key properties |
| --- | --- | --- |
| `BallSocketConstraint` | 3-axis rotation around shared pivot | `LimitsEnabled`, `UpperAngle`, `TwistLimitsEnabled`, `TwistLowerAngle`, `TwistUpperAngle`, `Restitution` |
| `HingeConstraint` | Rotation around one axis | `LimitsEnabled`, `LowerLimit`, `UpperLimit`, `ActuatorType` (`None`/`Motor`/`Servo`), `AngularVelocity`, `TargetAngle`, `AngularSpeed`, `MotorMaxTorque`, `ServoMaxTorque`, `CurrentAngle` |
| `PrismaticConstraint` | Linear slide along one axis | `LimitsEnabled`, `LowerLimit`, `UpperLimit`, `ActuatorType`, `Velocity`, `TargetPosition`, `Speed`, `MotorMaxForce`, `ServoMaxForce`, `LinearResponsiveness`, `CurrentPosition` |
| `CylindricalConstraint` | Combined linear slide and rotation | All `PrismaticConstraint` properties plus `AngularLimitsEnabled`, `AngularLowerLimit`, `AngularUpperLimit`, `AngularActuatorType`, `AngularVelocity`, `TargetAngle`, `InclinationAngle`, `CurrentAngle` |
| `UniversalConstraint` | 2-axis universal joint | `LimitsEnabled`, `MaxAngle`, `Restitution` |
| `PlaneConstraint` | Locks sliding to a 2D plane | Uses `Attachment0` / `Attachment1` frames |
| `RodConstraint` | Fixed rigid distance | `Length`, `LimitsEnabled`, `LimitAngle0`, `LimitAngle1`, `CurrentDistance` |
| `RopeConstraint` | Maximum distance with optional winch | `Length`, `Restitution`, `WinchEnabled`, `WinchTarget`, `WinchSpeed`, `WinchForce`, `CurrentDistance` |
| `SpringConstraint` | Linear spring and damper | `FreeLength`, `Stiffness`, `Damping`, `MaxForce`, `LimitsEnabled`, `MinLength`, `MaxLength`, `CurrentLength` |
| `TorsionSpringConstraint` | Angular spring and damper | `Stiffness`, `Damping`, `MaxTorque`, `MaxAngularAcceleration`, `CurrentAngle` |

### Movers and forces

| Class | Behavior | Key properties |
| --- | --- | --- |
| `AlignPosition` | Pulls attachment toward a world point or second attachment | `Mode` (`OneAttachment`/`TwoAttachment`), `Position`, `MaxForce`, `MaxVelocity`, `Responsiveness`, `RigidityEnabled`, `ApplyAtCenterOfMass`, `ReactionForceEnabled` |
| `AlignOrientation` | Rotates attachment toward a target orientation | `Mode`, `AlignType`, `Transform`, `PrimaryAxisOnly`, `MaxTorque`, `MaxAngularVelocity`, `Responsiveness`, `RigidityEnabled`, `ReactionTorqueEnabled` |
| `LinearVelocity` | Maintains target linear velocity | `VelocityConstraintMode` (`Vector`/`Line`/`Plane`), `VectorVelocity`, `LineDirection`, `LineVelocity`, `PlaneVelocity`, `RelativeTo`, `MaxForce` |
| `AngularVelocity` | Maintains target angular velocity | `AngularVelocity`, `RelativeTo`, `MaxTorque`, `ReactionTorqueEnabled` |
| `VectorForce` | Applies constant linear force | `Force`, `RelativeTo`, `ApplyAtCenterOfMass` |
| `Torque` | Applies constant rotational torque | `Torque`, `RelativeTo` |
| `LineForce` | Pulls or pushes along the line between two attachments | `Magnitude`, `MaxForce`, `ApplyAtCenterOfMass`, `InverseSquareLaw` |

### Direct part links

- **`Weld`**: Rigidly joins two separate bodies (`Object0`, `Object1`, `Enabled`, `Active`), capturing their relative offset when enabled. For static compound shapes on one body, parent child colliders under a single `RigidBody`.
- **`NoCollisionConstraint`**: Disables solver contacts between `Object0` and `Object1` without adding a collision group.
- **`Motor6D`**: Animatable rigid joint connecting `Object0` and `Object1` (`C0`, `C1`, `Transform`, `DesiredAngle`, `MaxVelocity`).

```luau
local hinge = Instance.new("HingeConstraint", {
	Parent = door,
	Attachment0 = frameSocket,
	Attachment1 = doorSocket,
	LimitsEnabled = true,
	LowerLimit = 0,
	UpperLimit = 110,
	ActuatorType = Enum.ActuatorType.Servo,
	TargetAngle = 90,
	AngularSpeed = 4,
	ServoMaxTorque = 5000,
})
```

## Spatial queries

All spatial query methods live on `World` (`world`) and are safe to call from parallel scripts:

| Method | Return type | Description |
| --- | --- | --- |
| `world:Raycast(origin, direction, params?)` | `RaycastResult?` | Casts a ray from `origin` along `direction` (length equals ray distance). |
| `world:Blockcast(transform, size, direction, params?)` | `RaycastResult?` | Sweeps an oriented box along `direction`. |
| `world:Spherecast(position, radius, direction, params?)` | `RaycastResult?` | Sweeps a sphere along `direction`. |
| `world:Shapecast(part, direction, params?)` | `RaycastResult?` | Sweeps an `Object`'s collider shape (auto-excludes `part` under `Exclude` filter). |
| `world:OverlapBox(transform, size, params?)` | `{ Object }` | Returns objects overlapping an oriented box. |
| `world:OverlapSphere(position, radius, params?)` | `{ Object }` | Returns objects overlapping a sphere. |
| `world:GetObjectsInObject(part, params?)` | `{ Object }` | Returns objects overlapping `part`'s collider. |
| `world:AreTouchingOthers(partList, overlapIgnored?)` | `boolean` | Checks whether any object in `partList` overlaps external colliders. |
| `world:SampleWater(position, above?)` | `WaterSample?` | Returns `{ Object, Height, Depth, Velocity }` if inside or below water. |

`RaycastResult` exposes `Instance` (hit `Object` or `Terrain`), `Body` (owning `RigidBody` `Object`, or `nil` for static geometry), `Position`, `Normal`, `Distance`, and `Material`.

### Filtering queries

Pass either `RaycastParams.new()` / `OverlapParams.new()` or a plain options table:

```luau
-- Table shorthand
local hit = world:Raycast(origin, dir * 50, {
	Exclude = { character },
	CollisionGroup = "Default",
	RespectCanCollide = true,
	IgnoreWater = true,
})

if hit then
	print("Hit", hit.Instance.Name, "at", hit.Position, "material", hit.Material)
end
```

Supported filter keys: `Exclude` or `Include` (mutually exclusive in table shorthand; on `RaycastParams`/`OverlapParams` use `FilterDescendantsInstances`, `FilterType`, and `AddToFilter`), `CollisionGroup`, `RespectCanCollide`, `BruteForceAllSlow`, `IgnoreWater` (casts only), and `MaxResults` (overlaps only; `0` means unlimited).
