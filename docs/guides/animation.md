# Animation and rigging

Asterune drives skeletal and multi-part rigs through `Motor6D` joints, `KeyframeSequence` clips, multi-layer `AnimationGraph` state machines, procedural `RigControl` solvers, and cross-rig `RetargetProfile` assets.

For player locomotion, the default mannequin body, and how animation graphs replicate over the network, see [Characters](characters.md).

## Rigs and `Animator`

A rig is an `Object` hierarchy connected by `Motor6D` joints (either rigid limb parts or bone `Object`s driving skinned meshes) with an `Animator` component attached to its root `Object`:

- **`Motor6D`**: Connects `Object0` (parent bone) and `Object1` (child bone) using local joint frames `C0` and `C1`. During playback, the engine writes the blended pose into `Motor6D.Transform`. For simple mechanical hinges, set `DesiredAngle` and `MaxVelocity` or call `SetDesiredAngle(angle)`.
- **`Animator`**: Evaluates all playing `AnimationTrack`s, `AnimationGraphPlayer`s, retarget profiles, and `RigControl` instances in one pass per rig each frame. Set `SkeletonRoot` if the skeleton sits under a child `Object` below the `Animator` host.

## Playing clips with `AnimationTrack`

A clip is stored as a `KeyframeSequence` containing `Keyframe` instances (each at `Time` seconds), hierarchical `Pose` instances (`Transform`, `Scale`, `Weight`, `MaskWeight`, `EasingStyle`, `EasingDirection`), and optional `KeyframeMarker` children (`Name` and `Value`) for frame-accurate events.

Register clips globally with the `Animations` service (`game:GetService("Animations")`) or assign a `KeyframeSequence` directly to `Animation.Clip`:

```luau
local Animations = game:GetService("Animations")
local clipId = Animations:Register(world.Rig.Animations.Wave, "emote/wave")

local anim = Instance.new("Animation")
anim.AnimationId = clipId -- or assign anim.Clip = keyframeSequence directly

local animator = rig:GetComponent(Animator)
local track = animator:LoadAnimation(anim)
track.Priority = Enum.AnimationPriority.Action
track.Looped = false

track:GetMarkerReachedSignal("WavePeak"):Connect(function(value)
	print("Wave peak:", value)
end)

track:Play(0.15, 1, 1) -- fadeTime, weight, speed
```

`AnimationTrack` controls and events:

- **Methods**: `Play(fadeTime?, weight?, speed?)`, `Stop(fadeTime?)`, `AdjustSpeed(speed?)`, `AdjustWeight(weight?, fadeTime?)`, `GetMarkerReachedSignal(name)`, `Destroy()`.
- **Properties**: `IsPlaying`, `Length`, `Looped`, `Priority`, `Speed`, `TimePosition`, `WeightCurrent`, `WeightTarget`.
- **Events**: `DidLoop`, `Ended`, `Stopped`, `KeyframeReached(keyframeName)`.
- **Priority order**: `Core` < `Idle` < `Movement` < `Action` < `Action2` < `Action3` < `Action4`. Higher-priority tracks override lower-priority tracks on the joints they cover.

Individual `AnimationTrack` playback is local to the peer that starts it. For animations that need to replicate across multiplayer clients, use an `AnimationGraph` (see [Characters → Networked animation](characters.md#networked-animation)).

## Animation graphs

An `AnimationGraph` instance holds a multi-layer state machine and blend tree (`GraphData`). Load it onto an `Animator` with `LoadGraph` to receive an `AnimationGraphPlayer`:

```luau
local animator = character:GetComponent(Animator)
local locomotion = animator:LoadGraph(character.Locomotion) -- starts playing immediately

locomotion:Set("Speed", 4.5)
locomotion:Fire("Jump")

local upper = locomotion:GetLayer("UpperBody")
upper:AdjustWeight(1, 0.2)
upper:CrossFade("Wave", 0.2)

locomotion.StateChanged:Connect(function(layer, state, previous)
	print(layer, previous, "->", state)
end)

locomotion:GetMarkerReachedSignal("Footstep"):Connect(function(value, layer)
	print("Footstep:", value, "on", layer)
end)
```

### Graph concepts

- **Parameters**: Typed values (`Float`, `Int`, `Bool`, `Trigger`) with defaults and optional min/max limits. Read and write them with `Get`, `Set`, `GetParameters`, `Fire`, and `ResetTrigger`.
- **Layers**: Stack multiple independent state machines (`Override` or `Additive` blend mode) with optional joint masks so an upper-body layer can wave or aim while the base layer runs locomotion. Access layers with `GetLayer(name)` and `GetLayers()`.
- **States and motions**: Each state plays an `Empty` pose, a single `Clip`, a `Blend1D` (1D parameter axis), a `Blend2D` (`Cartesian` or `Directional` 2D plot), or a `Direct` blend. States configure playback mode (`Auto`, `Loop`, `Once`), speed (or a `speedParam` multiplier), and sync groups (to keep stride phases aligned across blended walk/run clips).
- **Transitions**: Connect states (or **Entry** / **Any State**) with condition checks (`IsTrue`, `IsFalse`, `Greater`, `Less`, `Equal`, `NotEqual`), fade `duration`, `exitTime`, `offset`, `interruptible`, and easing (`Linear` or `Smooth`). Scripts can also force transitions with `CrossFade(state, fadeTime?, layer?)` or `Travel(state, layer?)`.
- **Root motion**: Set a graph's root motion mode to `Extract` to read per-frame displacement from `player.RootMotion` (and drive `WalkMode.RootMotion` on characters).

## Procedural rig controls

Parent `RigControl` instances under a rig to layer procedural IK, aim, grounding, and secondary spring motion on top of played clips and graphs. All four controls share `Enabled`, `Weight`, `Priority`, and `SmoothTime`:

| Control | Purpose | Key properties |
| --- | --- | --- |
| `IKControl` | Moves an end effector toward a target | `ChainRoot`, `EndEffector`, `EndEffectorOffset`, `ChainLength`, `Target`, `TargetPosition`, `Pole`, `AlignRotation`, `Solver` (`Auto`, `TwoBone`, `FABRIK`, `CCD`) |
| `LookAtControl` | Aims a head or turret chain toward a target | `ChainRoot`, `EndEffector`, `ChainLength`, `Axis`, `MaxYaw`, `MaxPitch`, `Target`, `TargetPosition` |
| `FootPlacementControl` | Grounds feet onto terrain and geometry | `LeftFoot`, `RightFoot`, `StepHeight`, `AdjustPelvis`, `AlignToGround` |
| `SpringControl` | Simulates secondary physics on tails, capes, or antennae | `ChainRoot`, `EndEffector`, `ChainLength`, `Stiffness`, `Damping`, `Gravity` |

For graph-integrated IK nodes (`twoBone`, `lookAt`, `footPlacement`, `stride`) driven directly by replicated graph parameters, see [Characters → Inverse kinematics](characters.md#inverse-kinematics-ik).

## Retargeting

A `RetargetProfile` instance maps clips authored for one rig onto another rig with different bone names, rest poses, facing orientation, or proportions.

Configure a profile in Studio's **Rig** panel (**Retarget** tab): pick a source rig (the default `Body` rig or any rig in the scene), run **Auto-Map**, detect facing direction (`facingYaw`), match rest poses (`matchRest`), fit hip scale (`scale`), and adjust individual joint mappings as needed.

## Morph targets

Skinned and static meshes imported with blend shapes or shape keys expose morph targets through `Mesh`:

```luau
local mesh = head:GetComponent(Geometry):GetMesh()
print(mesh:GetMorphTargets())
mesh:SetMorphWeight("Smile", 0.8)
```

Scripts can also add or remove morph targets procedurally with `mesh:AddMorphTarget(name, deltas)` and `mesh:RemoveMorphTarget(name)`.

## Animating in Studio

Switch to **View → Layouts → Animating** or open the **Animate** ribbon tab to access the **Animation** panel (with **Clip** and **Graph** views on its left rail) and the **Rig** panel.

### Clip editor

With no clip open, the **Clip** view acts as a library listing every `KeyframeSequence` in the scene grouped by its graph or rig, alongside actions to create a new clip or build a stock rig.

When editing a clip:

- **Posing**: Select joints in the viewport or track list and rotate/move them, enable **Viewport IK** to drag limbs directly, or use **Mirror Pose**.
- **Keying**: Press `K` to key the selected joints, `Shift+K` to key the whole rig, or `Ctrl+Shift+A` for Auto-Key.
- **Visual guides**: Toggle **Onion Skin** to view adjacent frames and **Motion Paths** to visualize joint trajectories (convert a motion path to a `Curve` via the clip menu).
- **Events lane**: Click `+` at the playhead to add a `KeyframeMarker`, double-click to set its name and value, or drag to retime it.
- **Timeline controls**: `Space` plays or pauses, `[` and `]` step by frame, `Alt+[` and `Alt+]` jump between keyframes, and `Home` / `End` jump to clip bounds. Tracks support mute, lock, solo, easing style/direction, weights, shift, scale, reverse, and snap-to-FPS.

### Graph editor

The **Graph** view edits an `AnimationGraph`:

- **Parameters and layers rail**: Add or edit parameters and layers; during live preview, drag or type parameter values to steer the rig in real time.
- **Canvas**: Drag states, wire transitions from a state's connector dot, `Shift`-drag to marquee-select, right-click to add states, and double-click a `Blend1D` or `Blend2D` state to open the **Blend Editor** (drag pins to position motions and drag the preview cursor to inspect weights).
- **Cross-navigation**: Double-click any clip state (or click **Edit Clip**) to open that clip on the timeline bound to the preview rig. From the Clip view, click the **Plays in** chip to jump back to the graph states using that clip.
- **Preview**: Click **Preview** (or press `Space`) to run the graph live on a rig in the viewport, including active `RigControl` solvers.

### Rig panel

The **Rig** panel pins to a selected rig and offers three tabs plus a **Live Preview** toggle:

- **Controls**: Add `IKControl`, `LookAtControl`, `FootPlacementControl`, and `SpringControl` presets that automatically detect chains and create target handles, tune weights and priorities, and inspect configuration warnings.
- **Retarget**: Build and calibrate `RetargetProfile` mappings against the stock Body rig or another scene rig.
- **Skeleton**: Inspect the rig's joint hierarchy color-coded by body region.
