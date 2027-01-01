# Characters

A character is an `Object` controlled through `Player:Control(object)`. Attach `Movement` for locomotion, an `Animator` for animation, and camera rigs for the view. The optional `@asterune/character` package supplies default player bodies, controls, animations, sounds, and cameras. You can replace individual parts.

Add the package to `asterune.json` with `asterune package add @asterune/character`. The Baseplate, First Person, and VR templates include it by default. The Empty template does not, so pressing Play spawns nothing until you add character spawning or your own logic.

## Control

On the server, `player:Control(object)` assigns control of an Object to a player, `player.Controlled` returns the controlled Object, and `ControlChanged` fires when it changes. `player:View(object)` focuses the player's camera on an Object without transferring control. Engine input routes to the controlled Object: default controls write the player's **control intent** (movement direction and jump), which any `Object` can read. A character uses `Movement` to walk. A vehicle script uses the same input to steer.

Over the network, a controlled Object with a `Movement` component remains server-authoritative and uses client-side input prediction (see [Multiplayer](multiplayer.md)). Any other controlled Object (such as a physics-driven vehicle) is simulated by the controlling client.

```luau
-- server: let the player drive the kart until they exit
player:Control(kart)
kart.AncestryChanged:Connect(function() player:Control(nil) end)
```

`@asterune/character` includes a four-wheel raycast vehicle sample driven by a system that reads control intent.

## Default player bodies

The package's `character/Spawn` core script runs on the server (and in offline games):

- Any player without a body or controlled Object receives an instance of `@asterune/character:Body` (the mannequin Object with `Movement` and locomotion modes), placed on an Object carrying the `SpawnPoint` component facing its front, and assigned to their control. The body carries a `CharacterOf` attribute set to the player's `UserId`.
- Respawning works by destroying the body. Objects with a `Trigger` and the package's `KillVolume` component destroy entering bodies (and anything falling below the trigger's `Below` threshold). Calling `Character.Respawn(player)` also destroys the body, and a replacement spawns on the next frame. Assigning control to another Object prevents auto-spawning until control is cleared.
- When a player leaves, their body is removed.

`scenes/Body.json` sets the default walk speed to 4.5 m/s, jump height to 2 m, and falling gravity to 5× world gravity. To override walk speed per spawn, set `SpawnPoint.WalkSpeed` (in meters per second) in the Inspector; `0` preserves the body's default speed. This also applies when players enter a new main scene at its spawn point, whereas players arriving at a named entry keep their existing speed. At runtime, scripts modify `GetComponent(WalkMode).WalkSpeed` directly (for example, to sprint). Footstep volume scales with current speed relative to the body's initial walk speed.

To place a body manually on an Object, compute the transform with `object:GetStandTransform()` and move the body with `movement:StandAt(transform)`.

```luau
local Character = require("@asterune/character")
Character.Respawn(player)              -- server: spawn a fresh body on the next frame
local body = Character.BodyOf(player)  -- returns the player's current body, if any
Character.OnBody(player, function(body) ... end)
local rig = Character.Camera()         -- client: returns the active camera rig
```

In Rust, use `asterune::core_scripts::character_spawn::{respawn, body_of}` and `character_camera::RIG_NAME` for the camera rig. The Astra source for spawning is `Server/Spawn` in the package; an Astra project that needs custom spawning can keep a local copy, which runs in place of the native script.

`@asterune/character` has no built-in health, death, or combat state machine. Implement hit points and death with custom components (such as `Vitality`) and destroy the body or call `Character.Respawn` when a player dies.

## The mannequin rig

The default mannequin consists of two skinned meshes under `RootPart`. Change the `Renderable` colors on `Shell` and `Joints` to recolor it. The meshes follow 22 bones driven by `Motor6D` joints, including elbows, wrists, knees, and ankles. The upper arms and thighs keep the names `Left Arm`, `Right Arm`, `Left Leg`, and `Right Leg`. Attach held items under `RightHand`.

Each bone carries a kinematic sensor for hit and touch queries. `Movement` uses a 1.4 m hitbox with the root 0.70 m above the feet.

The body is authored as package content (`scenes/Body.json` in `@asterune/character`), instantiated via `Scenes:Instantiate("@asterune/character:Body", ...)` in Astra or `scene.instantiate_scene(BODY_SCENE, ...)` in Rust, and can also be instantiated for NPCs. Run `asterune package eject @asterune/character:Body` to copy it into your project as an editable scene, or edit it in place to store local overrides against the package scene.

Look up limbs by **humanoid bone** via `body:FindHumanBone("Head")` (Rust: `find_human_bone`). This returns the bone mapped to `Head` regardless of rig part naming; nameplates and chat bubbles use the same lookup.

## Character components

| Component | Behavior | Location | Customization |
|---|---|---|---|
| **Body** | Two skinned meshes, `RootPart`, and 22 `Motor6D` joints | Scene `@asterune/character:Body` | Eject the scene to modify it, or spawn a custom body (disable `character/Spawn`) |
| **Spawning** | Spawns a body for players without one, handles respawning and menu Reset (`character/Spawn`) | Core script in `@asterune/character` | Turn off or edit a copy in Astra; remove or override by ID in Rust |
| **Movement** | Walking, jumping, slopes, steps, swimming, climbing, flying, moving platforms | Engine `Movement` and mode components (`WalkMode`, `FallMode`, `SwimMode`, `ClimbMode`, `FlyMode`) driven by `Movement.Intent` | Tune mode fields, omit modes (removing `FallMode` disables jumping), or define custom modes |
| **Controls** | Keyboard, gamepad, and `Move`/`Jump` actions write control intent (`player/ControlModule`, plus `player/VRControls` in VR); touch stick and jump button come from `Touch` action mappings | Core scripts in `@asterune/character` (VR: `@asterune/vr`) and its `input.json` | Turn off or edit a copy (remove/override by ID in Rust); call `Input:RemoveContext("@asterune/character:Touch")` to hide touch controls; define custom mappings in project `input.json` |
| **Animation** | Idle, walk, run, jump, fall, land, swim, climb, sit, and emotes for every Object with `Movement` and `Animator`, driving graph parameters from motion (`character/Animate`) | Graph scene `@asterune/character:Animations`; core script `character/Animate` | Attach a custom `AnimationGraph` to the body, make a project copy of the graph, or turn off/override `character/Animate` |
| **Clips** | Registers clips (`idle-1`, `idle-2`, `walk`, `run`, `jump`, `fall`, `land`, `tread`, `swim`, `climb`, `sit`, `wave`, `point`, `cheer`, `laugh`, `dance-{1,2,3}-{a,b,c}`) as `clip://character/<name>` (`character/Clips`) | `KeyframeSequence` assets inside `@asterune/character:Animations`; walk and run include `LeftFoot` and `RightFoot` markers used by `CharacterSounds` | Turn off or edit a copy of `character/Clips` (remove/override by ID in Rust), or make a project copy of the scene |
| **Sounds** | Footsteps (triggered by animation markers or distance walked), landing, wind, and swimming (`character/CharacterSounds`) | Core script in `@asterune/character` | Turn off or edit a copy in Astra; remove or override by ID in Rust |
| **Camera** | Rig (`CharacterCamera`: `CameraRig`, `Orbit`, `PanTilt`, `CameraCollision`, `ImpulseListener`) attached to the viewed or controlled `Object`, supporting smooth zoom into first person, right-drag orbit, collision damping, and split-screen channels (`character/Camera`) | Core script in `@asterune/character`; reuses an existing `CharacterCamera` in the scene if present | Edit rig components (`Orbit.MaxDistance = 0` for first-person only, `CameraRig.FieldOfView`), add a higher-priority rig, or disable the script |

In Studio, all package assets appear under **Packages → `@asterune/character`** in the Explorer. A script's context menu offers **Edit a copy** (switches from the native build to your project's Astra copy), **Compare**, **Revert**, and **Turn off**. Scenes open read-only with **Make a project copy**, and package features can be toggled on the package card or in the Packages window (see [Packages](packages.md#in-studio)). The CLI equivalents are `asterune package eject`, `asterune package off|on`, and `asterune package feature`.

Nameplates, the player list, and VR live in separate packages: `@asterune/hud` and `@asterune/vr` (see [Core UI](core-ui.md) and [VR](vr.md)).

In Rust, remove or replace individual core scripts by ID:

```rust
use asterune::prelude::*;

pub fn install(app: &mut App) -> Result {
    app.remove_core_script("character/CharacterSounds"); // disable locomotion sounds
    app.override_core_script("character/Animate", my_animator::install);
    Ok(())
}
```

In Astra, disable scripts via the package entry in `asterune.json` (`"off": ["Client/CharacterSounds"]`), or replace one by keeping a local copy of the package script (see [Core UI](core-ui.md)).

### First-person body visibility

The `FirstPersonBody` component on `CharacterCamera` controls how players see their own body in first person and how it casts shadows:

| Property | Default | Behavior |
|---|---|---|
| `Visible` | `false` | When enabled, renders the body from the neck down (hips, legs, and arms) |
| `Arms` | `true` | When disabled, hides the arms and disables their shadows (for games rendering a custom viewmodel) |
| `Shadow` | `true` | Controls whether the body casts a shadow |
| `SetBack` | `0.16` | Distance in meters that a visible body's neck stays behind the camera, regardless of forward lean |

These settings apply only to the controlling player's main `Camera`. Other split-screen cameras, minimaps, and secondary cameras render the full body including arms and shadows regardless of `Arms`. Both skinned meshes and multi-part rigs behave identically, locating head and arms via humanoid bones. In VR, the body always renders whole.

Arm hiding uses `Renderable.HiddenBones`, available on any skinned mesh: a comma-separated list of bone names excluded from rendering and shadow casting along with all descendant bones, capping the mesh at the joint.

### Strafing and backpedaling

A body that rotates toward its movement direction always walks forward. When it does not (in first person or with `Movement.AutoRotate` disabled), the torso remains facing forward while the hips turn toward the travel direction, switching to backpedaling when moving backward. `character/Animate` drives two graph parameters when present: `Heading` (degrees left of forward) and `Backwards` (`1` while moving backward). The default animation graph passes `Heading` into a `stride` IK node and blends between the forward walk clip and the same clip played at `-1` speed using `Backwards`.

## Moving Objects with `Movement`

A `Movement` component drives any Object through the engine's character motor, handling slopes, steps, walls, water, ladders, moving platforms, and pushing loose physics bodies. Capabilities are determined by sibling mode components: `WalkMode`, `FallMode`, `SwimMode`, and `ClimbMode` are attached by default, `FlyMode` can be added and enabled via `Active`, and omitting a mode disables that behavior (for example, omitting `FallMode` disables jumping).

Characters fall faster than loose rigid bodies: `FallMode.GravityScale` defaults to `5` (49 m/s² against 9.81 m/s² world gravity) so a 2 m jump completes crisply without floating for over a second. Set it to `1` to match standard world gravity. Newly added modes without explicit values use these engine defaults, while saved scene files serialize every mode parameter along with `Movement`'s hitbox, hip height, turn speed, mass, and push settings.

```luau
local movement = robot:AddComponent(Movement)
robot:GetComponent(WalkMode).WalkSpeed = 6
movement.Intent = { Move = Vector3.new(0, 0, 1), Jump = false }
movement.ModeChanged:Connect(function(mode, previous) print(previous, "->", mode) end)
```

```rust
use asterune::world_api::WalkMode;

scene
    .component_mut::<WalkMode>(robot)?
    .edit("WalkMode.WalkSpeed", |walk| walk.walk_speed = 6.0)?;
```

### Layered moves

Apply temporary impulses or velocities on top of the active mode with `Launch(velocity)`, `Dash(velocity, seconds)`, `Knockback(velocity, seconds)`, or `AddMove({ Velocity, Duration, Mix = "Override" | "Add", Gravity, Control })`. Stop an active move early with `CancelMove(id)`; `MoveEnded` fires when a move finishes.

### Pathfinding and goals

`movement:MoveTo(target, { Tolerance = 0.5 })` navigates to a point or tracks a moving `Object` using an agent derived from the `Object`'s hitbox, `WalkMode` step and slope limits, `FallMode` jump height, and `ClimbMode`. Pass `Pathfind = false` to move directly without pathfinding. `movement:Follow(path)` follows a path computed with `Navigation` (see [Navigation and pathfinding](navigation.md)). Both return a goal handle with `Reached`, `Failed(reason)`, and `Cancel()`. Setting `Intent` manually cancels any active goal.

```luau
local goal = movement:MoveTo(world.Shop)
goal.Reached:Connect(function() print("at the shop") end)
goal.Failed:Connect(function(reason) warn("gave up:", reason) end)
```

### Pushing and root motion

Walking into loose physics bodies pushes them according to `Movement.Mass` (`0` derives mass from size) and `PushStrength` (`0` disables pushing); moving rigid bodies push the `Movement` `Object` in return. Enabling `WalkMode.RootMotion` drives locomotion from an animation graph configured with `RootMotion = Extract`.

### Movement presets

All default movement parameters live in `Body.json` and can be customized in a project copy. `@asterune/character` also provides named presets: `Default`, `Platformer`, `Tactical`, `Skating`, `Parkour`, and `LowGravity`:

```luau
local MovementPresets = require("@asterune/character/MovementPresets")
MovementPresets.Apply(body, "Default") -- modifies only the fields listed in the preset
MovementPresets.Apply(body, "Platformer")
MovementPresets.All.Heavy = { WalkMode = { WalkSpeed = 3, Acceleration = 20 } }
```

In multiplayer, apply presets on both the server and the controlling client. In Rust, use `asterune::core_scripts::movement_presets::named("Platformer")`.

### Custom movement modes

Any custom component can act as a movement mode. When an `Object` with `Movement` carries the component and `Active` returns `true`, `Step` computes its velocity and `Movement.Mode` reports the component's name:

```luau
local Glide = require(game.Shared.Components.Glide)
MovementModes.Define(Glide, {
    Priority = 5,
    Active = function(state, intent) return not state.Grounded and intent.Jump end,
    Step = function(state, intent, dt)
        state.Velocity = Vector3.new(intent.Move.X * 8, -2, intent.Move.Z * 8)
    end,
})
```

In Rust, register custom modes with `app.define_movement_mode("Glide", 5, GlideLogic)` using a type implementing `MovementModeLogic`.

## NPCs

An NPC is an `Object` with `Movement` driven by scripts. Instantiate `@asterune/character:Body` (or any `Object` with `Movement`) and assign a goal; `character/Animate` animates it on each client based on observed movement (see [Networked animation](#networked-animation)).

```luau
local guard = Scenes:Instantiate("@asterune/character:Body", {
	Parent = world,
	Pose = Transform.new(8, 0, 0),
}) :: Object
guard.Name = "Guard"
guard:GetComponent(WalkMode).WalkSpeed = 10
guard:GetComponent(Movement):MoveTo(Vector3.new(-8, 0, 0))
```

```rust
use asterune::core_scripts::character_spawn::BODY_SCENE;
use asterune::world_api::MoveTarget;

fn guards(mut scene: WorldEdit) -> Result {
    let world = scene.world_root();
    let at = Some((Vec3::new(8.0, 0.0, 0.0), Quat::IDENTITY));
    let guard = scene.instantiate_scene(BODY_SCENE, Some(world), at)?;
    let to = MoveTarget::Point(Vec3::new(-8.0, 0.0, 0.0));
    scene.movement_mut(guard)?.move_to(to, None)?;
    Ok(())
}
```

The default animator skips any NPC that includes its own `Animate` script or carries the `NoDefaultAnimate` attribute.

## Inverse kinematics (IK)

An animation graph's `ik` list adjusts the final pose after layer blending in the same pass, using the same solvers as `RigControl` instances:

| Node | Behavior |
|---|---|
| `twoBone` | Solves a two-bone limb (`upper`, `lower`) so the child pivot (`end`, such as a hand or foot) reaches a target point while bending toward `pole` |
| `lookAt` | Orients the last joint in `joints` (such as a head) toward a target point, distributing rotation across preceding joints within `maxYaw` and `maxPitch` degrees of rest pose |
| `footPlacement` | Grounds each foot onto terrain or geometry below within `height`, lowering the pelvis (`pelvis`) for the lower foot and aligning feet to slopes (`align`) |
| `stride` | Rotates `hips` by `heading` (degrees to the left) and counter-rotates `spine` parts so a forward walk clip plays sideways |

Joints are referenced by the name of the part they drive. Target positions read world-space coordinates from three Float parameters so they replicate automatically with graph state. `weight` names an optional Float parameter in `0..1` (always active if omitted), and `smooth` eases target changes over the specified duration in seconds:

```json
"ik": [{ "kind": "lookAt", "name": "Look", "joints": ["Head"],
         "target": { "x": "LookX", "y": "LookY", "z": "LookZ" },
         "maxYaw": 60, "maxPitch": 40, "weight": "LookWeight", "smooth": 0.1 }]
```

The default character graph includes this `lookAt` node disabled by default. Set `LookWeight` to `1` and update `LookX`, `LookY`, and `LookZ` (`graph:Set("LookWeight", 1)` in Astra, `set_graph_parameter` in Rust) to turn the head toward a world point. You can add `twoBone` and `footPlacement` nodes to any articulated rig (including the default 22-bone mannequin) when needed.

## Networked animation

Asterune replicates animation graph state in compact packets (a few dozen bytes per change) so per-joint transforms do not cross the wire. The authoritative peer for an `Object` sends updates whenever graph state changes: Float, Int, and Bool parameters (smoothed speeds replicate when they change by at least 1%), active layer states and playback time on transitions, and triggers as the states they enter. Clients replicate graphs on `Object`s their player controls to the server, which relays them to other clients; the server replicates graphs it plays on all other `Object`s. Receiving peers run the matching graph (by World instance or package scene key), cross-fade into incoming states, and advance locally between updates.

`character/Animate` follows this ownership model: each client animates its local player's body and defers remote players to replicated state (`Animator:IsAnimatedElsewhere()` in Astra, `scene.read().animated_elsewhere(object)` in Rust). Clients animate NPCs from movement unless the server plays a graph on them, in which case clients follow the server's graph. Individual animation tracks (`Animator:LoadAnimation`) do not replicate; use animation graphs for animations that must be visible to other players.

## Package scenes in any World

Built-in engine package scenes can be instantiated in any World, even in projects or tests that do not list the package in `asterune.json`: if a scene key is not found in the project's own scenes, Asterune falls back to built-in engine packages.
