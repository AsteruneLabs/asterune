# VR

Asterune runs desktop and VR scenes through OpenXR. Supported runtimes include SteamVR (Valve Index, Vive, Windows Mixed Reality, and Meta Quest over Link or Air Link), Monado, WiVRn, and other conformant runtimes.

In desktop scenes, head tracking controls the camera and thumbsticks control movement and turning. A laser pointer operates `ScreenGui` interfaces on a curved panel. Other players see your avatar's head and hand poses.

The `VR` service exposes two `VRController` objects. Each reports poses, velocities, buttons, analog triggers and grips, thumbsticks, trackpads, finger curls, and 26 tracked hand joints.

```text
VR                 headset, session state, comfort settings, GUI panel
  .LeftHand        VRController: pose, velocity, buttons, axes, fingers,
  .RightHand         joints, haptics, events
Camera.Transform   play space origin (player's neutral head pose)
Input              VR controls also map to Gamepad1 keys (ButtonR2 = right
                     trigger, Thumbstick1 = left stick, ...)
```

## Quick start

1. Put on the headset and start its OpenXR runtime (such as SteamVR).
2. In Studio, select **Test → VR → Play in VR**. The session renders in the headset while the desktop window mirrors the left eye. The adjacent status chip displays the detected OpenXR runtime (or indicates none was found). From the terminal, launch with `asterune-player --vr my-scene.astx` or `ASTERUNE_VR=1`.
3. Without a headset, select **Test → VR → Simulator** to run with a simulated headset, two tracked hands, the curved GUI panel, and keyboard/mouse controls (see [VR simulator](#vr-simulator)).
4. Add a client script:

```luau
--!strict
local VR = game:GetService("VR")

if not VR.VREnabled then
	return
end

-- Vibrate the right hand and log its position when the right trigger is pulled.
VR.RightHand.ButtonDown:Connect(function(button)
	if button == Enum.VRButton.Trigger then
		VR.RightHand:Vibrate(0.6, 0.08)
		print("right hand at", VR.RightHand.Transform.Position)
	end
end)
```

All VR APIs are strictly typed: Studio and `luau-lsp` provide completion, hover documentation, and type errors for invalid enum arguments such as passing `Enum.KeyCode.A` to `hand:IsDown(...)` (which expects `Enum.VRButton`).

## Coordinate spaces

VR uses three coordinate spaces:

- **Origin**: `Camera.Transform` (also exposed as `VR.OriginTransform`) marks the player's neutral head pose at eye height, using the floor position and forward orientation captured on the last recenter. Moving `Camera.Transform` moves the entire play space, so custom camera rigs carry the room with them.
- **User space**: Transforms relative to the origin in world meters, read via `VR:GetUserTransform(Enum.UserTransform.Head)` and `VRController.UserTransform`.
- **World space**: Final transforms in world coordinates, read via `VR.HeadTransform`, `VRController.Transform` (grip pose), `VRController.AimTransform` (pointing ray, `-Z` forward), `VR:GetWorldTransform(object)`, and `VRController:GetJoint(joint)`.

`Camera:GetRenderTransform()` returns the active headset pose. The default character rig (`@asterune/character`, always first-person in VR) initializes the origin at the avatar's eye height and moves it as the character walks. Room-scale walking drives the character collider beneath the headset while compensating the origin so movement is not applied twice; teleporting the character places the player's real-world head directly over the destination.

### World scaling

With `VR.AutomaticScaling = Enum.VRScaling.World` (the default), the engine scales the play space so the player's measured eye height (`VR.EyeHeight`, in meters) matches the avatar's eye height and arm reach. `VR.WorldScale` holds the resulting world meters per physical meter. Setting `VR.WorldScale` manually disables automatic scaling for custom scale effects.

## Controllers and hands

```luau
local hand = VR.RightHand

hand.Connected      -- controller is bound to this hand
hand.Tracked        -- runtime is currently tracking its pose
hand.Profile        -- "ValveIndex", "OculusTouch", "ViveWand", ...
hand.Transform      -- grip pose in world space
hand.AimTransform   -- pointing ray pose in world space
hand.Velocity       -- linear velocity (m/s) for throwing
hand.AngularVelocity
hand.Trigger        -- 0..1
hand.Grip           -- 0..1
hand.GripForce      -- 0..1, squeeze pressure past closed (Valve Index)
hand.Thumbstick     -- Vector2, -1..1, +Y forward
hand.Trackpad       -- Vector2 (Vive, Index)
hand.Fingers.Index  -- 0 straight .. 1 curled (Thumb, Index, Middle, Ring, Pinky)
hand:IsDown(Enum.VRButton.Primary)    -- A on right hand, X on left
hand:IsTouched(Enum.VRButton.Trigger) -- capacitive touch
hand:GetJoint(Enum.VRHandJoint.IndexTip) -- Transform?, when hand tracking is active
hand:Vibrate(amplitude, seconds?, hertz?)
hand.ButtonDown:Connect(function(button: EnumItem) end)
```

`Enum.VRButton` abstracts controller buttons by role across vendors: `Trigger`, `Grip`, `Primary` (A/X), `Secondary` (B/Y), `Thumbstick` (click), `Trackpad` (click), `Menu`, and `ThumbRest`.

### Finger and hand tracking

Controllers with capacitive finger sensing (such as Valve Index) and runtimes with optical hand tracking (Quest, Ultraleap) report `hand.HandTracked = true` and populate real joint transforms via `GetJoint`, `GetJoints` (all 26 joints in `Enum.VRHandJoint` order), and `GetJointRadius`. On controllers without joint tracking, `hand.Fingers` estimates curls from touched and pressed buttons so avatar hands still animate.

### Grab and throw

```luau
--!strict
local VR = game:GetService("VR")
local Time = game:GetService("Time")

-- Bodies that can be picked up live in a folder.
local grabbable = world:WaitForChild("Grabbable")
local hand = VR.RightHand
local held: Object? = nil
local offset = Transform.new()

local function nearest(): Object?
	local best, distance = nil, 1.5
	for _, child in grabbable:GetChildren() do
		if child:IsA("Object") and child:HasComponent(RigidBody) then
			local object = child :: Object
			local away = (object.Position - hand.Transform.Position).Magnitude
			if away < distance then
				best, distance = object, away
			end
		end
	end
	return best
end

hand.ButtonDown:Connect(function(button)
	if button ~= Enum.VRButton.Grip then
		return
	end
	local object = nearest()
	if object then
		held = object
		offset = hand.Transform:ToObjectSpace(object.Transform)
		-- Switch to Kinematic while held so physics does not fight hand motion.
		object:GetComponent(RigidBody).Mode = Enum.BodyMode.Kinematic
		hand:Vibrate(0.3, 0.05)
	end
end)

hand.ButtonUp:Connect(function(button)
	local object = held
	if button == Enum.VRButton.Grip and object then
		local body = object:GetComponent(RigidBody)
		body.Mode = Enum.BodyMode.Dynamic
		body.LinearVelocity = hand.Velocity
		body.AngularVelocity = hand.AngularVelocity
		held = nil
	end
end)

Time.Render:Connect(function()
	if held then
		held.Transform = hand.Transform * offset
	end
end)
```

### Gamepad compatibility

Games built for gamepads work in VR without modification: VR controller inputs also emit on `Input` (and `Gamepad.*` input action mappings) as `Enum.UserInputType.Gamepad1`:

| VR control | KeyCode (left / right) |
| --- | --- |
| Trigger | `ButtonL2` / `ButtonR2` (`Position.Z` is analog travel) |
| Grip | `ButtonL1` / `ButtonR1` |
| Primary (X / A) | `ButtonX` / `ButtonA` |
| Secondary (Y / B) | `ButtonY` / `ButtonB` |
| Thumbstick click | `ButtonL3` / `ButtonR3` |
| Thumbstick | `Thumbstick1` / `Thumbstick2` (`Changed`, `Position`) |
| Menu | `ButtonStart` |

`Input:IsDown(Enum.KeyCode.ButtonR2)` works normally, and `Input.PreferredInput` reports `Enum.PreferredInput.VR`. Trigger presses aimed at interactive GUI elements click the GUI and arrive on `Input` marked as processed.

## Default VR experience

Scenes without custom VR scripts receive default controls and UI provided by `@asterune/vr` (paired with `@asterune/character`, both included in the VR project template):

- **Locomotion**: Left thumbstick walks smoothly (`VR.LocomotionMode = Smooth`) oriented by head or left-hand direction (`MovementDirection`), or teleports (`Teleport`) by aiming a parabolic arc and releasing. Teleports invoke `VR:RequestNavigation`; default controls handle `NavigationRequested` by moving the character and can be replaced with custom navigation logic.
- **Turning**: Right thumbstick turns via `TurnMode` (`Snap` by `SnapTurnAngle`, `Smooth` at `SmoothTurnSpeed`, or `Off`). Scripts can also rotate the player with `VR:Turn(degrees)`.
- **Jump**: Mapped to `A`.
- **Room-scale collision**: Physical walking resolves against walls, floors, steps, ledges, and moving platforms using the same swept solver as thumbstick locomotion, preserving moving-platform momentum on jump.
- **Head collision fade**: With `FadeOutViewOnCollision` enabled (default), the view darkens near solid geometry and fades to black if the headset penetrates a collider; stepping back restores visibility while head tracking stays active and the physics collider stays blocked. Applies to the default character camera; custom rigs handle their own collision.
- **Comfort vignette**: Darkens the peripheral view during stick movement or turning (`ComfortVignette`, `0` off to `1`).
- **Curved GUI panel**: `ScreenGui` elements render onto a cylindrical arc floating in front of the player so edges remain equidistant and legible, lazily following head yaw in world space behind hands and the laser. The dominant hand projects the laser (`LaserPointer`, `DominantHand`), trigger clicks, and thumbstick scrolls. Non-interactive HUD regions allow rays to pass through to the game without marking triggers processed. Configure with `VR.GuiPanelVisible`, `GuiPanelTransform`, `GuiPanelSize`, and `RecenterGuiPanel()`. `BillboardGui` and `SurfaceGui` render directly in stereo world space.
- **VR HUD**: Desktop top bar, chat window, player list, and version tag stay off the floating panel (access the menu from the controller and remaining tools on the dashboard). Notifications appear centered near the top.
- **Hand meshes**: Instantiated by `player/VRHands` (see [Hands as Objects](#hands-as-objects)) as lit, antialiased skinned meshes under `World`. Tracked hands drive individual joints; untracked controllers curl fingers based on `VRController.Fingers`. Toggle visibility with `ControllerModelsVisible` and tint with `HandColor`.
- **Dashboard**: Opened with the Menu button (or holding `B` on the left Index controller), offering laser-sized menu targets, **Recenter**, and a **VR** settings tab (locomotion, turning, vignette, seated play, dominant hand, laser, hands, and recenter). User preferences persist between sessions and apply to `VR`; script overrides applied afterward take precedence.
- **Avatar gestures**: With `AvatarGestures` enabled (default), the player's avatar head and arms track headset and controller poses and replicate to other players.

Disable individual defaults from a client script by setting `VR.TurnMode`, `LocomotionMode`, `LaserPointer`, `ControllerModelsVisible`, `GuiPanelVisible`, or `AvatarGestures`. To replace default character controls completely, set `Players.LocalPlayer.ControlsEnabled = false` and drive movement with `Player:Move` and `Movement.Jump` (or `WorldEdit::set_default_controls_enabled`, `WorldEdit::move_character`, and `WorldEdit::set_jump` in Rust).

## Hands as Objects

Player hands are standard `Object` instances driven by a `TrackedPose` component whose `Source` is `Head`, `LeftHand`, or `RightHand` (`Enum.UserTransform`). Every frame after the camera updates, the engine moves the Object to the tracked pose (grip pose for hands). Child Objects matching OpenXR joint names (`wrist`, `thumb-metacarpal`, `index-finger-phalanx-proximal`, ..., `pinky-finger-tip`) automatically animate from tracked hand joints or controller finger curls using OpenXR joint axes (`-Z` toward fingertip, `+Y` out the back of the hand), allowing skinned meshes to deform directly.

`@asterune/vr` provides default hand scenes (`@asterune/vr:Hands/Left` and `@asterune/vr:Hands/Right`) built on the MIT-licensed WebXR generic hand skinned to joint children. The core client script `player/VRHands` spawns them when VR is active and `ControllerModelsVisible` is true, applies `HandColor`, and assigns the `VRHand` `MaterialVariant` (with rim lighting for visibility in dark scenes) under `Materials`.

To substitute custom hands or held items, remove or override `player/VRHands` and add `TrackedPose` to your own Objects. Rigged gloves or claws with OpenXR joint names animate with finger motion, unjointed models (controllers, swords) follow the hand rigidly, and `Source = Head` attaches helmets or visors to the headset:

```luau
local sword = Scenes:Instantiate("Sword", { Parent = world }) :: Object
sword:AddComponent(TrackedPose).Source = Enum.UserTransform.RightHand
```

`TrackedPose` hands are local-only (not replicated) and maintain constant size regardless of `WorldScale`.

## Session lifecycle

Monitor and control the OpenXR session through `VR`:
- `VR.SessionState` (`Enum.VRSessionState`: `Idle`, `Ready`, `Visible`, `Focused`, `Stopping`, `Lost`) and `SessionStateChanged`
- `VR.UserPresent` and `UserPresenceChanged` (use to pause gameplay when the headset is removed)
- `VR.RefreshRate`, `GetRefreshRates()`, `RequestRefreshRate(hz)`
- `VR.PlayAreaSize` (world meters)
- `VR:RecenterUserHead()` and `Recentered`

## VR simulator

Launch with **Test → VR → Simulator** in Studio or `ASTERUNE_VR=simulate`. Scripts detect a headset named `"Asterune VR Simulator"` with two tracked hands and finger curls, rendering through a desktop first-person camera. `ScreenGui` interfaces project onto the same curved world-space panel, and the cursor (or screen center during mouselook) aims the dominant hand's laser. Scripted inputs via `ASTERUNE_INPUT` drive the simulator's controllers for automated testing.

| Input | Action |
| --- | --- |
| Mouse | Look (head rotation) |
| Left / right click | Right trigger / right grip |
| `W` `A` `S` `D` | Left thumbstick |
| `Q` / `E` | Right thumbstick left / right (turn) |
| `Space` / `R` | Right `A` / `B` |
| `F` / `G` / `T` | Left `X` / grip / trigger |
| `Tab` | Menu |

Haptic vibration calls print to Output.

## Project settings and exports

Configure VR behavior in **Project Settings → Virtual reality**, stored in `asterune.json` under `app.vr` and carried into exported player manifests:

| Setting | `app.vr` | Studio behavior | Exported player behavior |
| --- | --- | --- | --- |
| Desktop only | `off` (default) | Play launches on desktop | Launches on desktop; `--vr` forces headset mode |
| Desktop and VR | `supported` | Play launches on desktop; **Test → VR** tests in headset | Launches on desktop; `--vr` launches in headset |
| VR only | `required` | Play launches in headset (or simulator if no runtime) | Launches directly in headset (or simulator if no runtime); `--desktop` launches flat |

The settings page also displays the detected OpenXR runtime and testing instructions, and the Export window summarizes the selected VR mode.

## Running and tuning

- `asterune-player --vr <scene>` or `ASTERUNE_VR=1` requests VR mode; if no headset is available, the player falls back to desktop and logs the reason.
- `ASTERUNE_VR_CAPTURE=<dir>` dumps both eye renders as PNG files.
- `ASTERUNE_VR_RESOLUTION=0.8` renders each eye at 80% of the runtime's recommended resolution.
- `ASTERUNE_VR_MIRROR_HZ=60` sets the desktop spectator mirror rate (default `60` Hz; `0` disables mirror copies and presentation for profiling without affecting headset resolution or refresh rate).
- In VR, the renderer uses MSAA for stereo clarity, disables motion blur and depth of field, reduces screen-space effect cost, and reuses shadows, sky, and particle simulation from the first eye for the second.
- SteamVR ignores runtime refresh-rate requests from applications; set 90 Hz in SteamVR video settings for maximum frame headroom.

## Rendering performance

Headset views use half-resolution ambient occlusion and skip shading outside the lens masks. Both eyes share GPU uploads and the same environment blend. The desktop mirror updates after headset submission.

## Troubleshooting

- Headset shows SteamVR's gray empty room after launch: SteamVR displays the application only while the headset's proximity sensor detects it is worn.
- `"no OpenXR loader found"`: Install your distribution's OpenXR loader package (`openxr-libs` on Fedora, `libopenxr-loader1` on Debian/Ubuntu) or place `libopenxr_loader.so.1` beside the player binary.
- `"the active OpenXR runtime has no Vulkan support"`: Select SteamVR or Monado as the active OpenXR runtime (on Linux, check `~/.config/openxr/1/active_runtime.json`).
