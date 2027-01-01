# Input, cameras, and interaction

Asterune routes player input through declarative actions and contexts (`input.json` and the `Input` service), blends camera views through priority-ordered `CameraRig` objects, and handles world interaction through `ProximityPrompt` and `Clickable` components.

## Enhanced input (`input.json`)

Define your game's input actions and default bindings in `input.json` at the project root (or package root, where names are prefixed with `@scope/name:`). Studio and the CLI generate typed action constants in `Shared/Actions.astra`.

```json
{
	"actions": {
		"Move": { "type": "Vector2", "description": "Character movement" },
		"Look": { "type": "Vector2", "look": true },
		"Jump": { "type": "Button" },
		"Interact": { "type": "Button" }
	},
	"contexts": {
		"Gameplay": {
			"priority": 10,
			"consume": false,
			"cursor": "locked",
			"default": true,
			"mappings": [
				{ "action": "Move", "input": "Key.W", "modifiers": [{ "Swizzle": "YXZ" }] },
				{ "action": "Move", "input": "Key.S", "modifiers": [{ "Swizzle": "YXZ" }, "Negate"] },
				{ "action": "Move", "input": "Key.D" },
				{ "action": "Move", "input": "Key.A", "modifiers": ["Negate"] },
				{ "action": "Move", "input": "Gamepad.LeftStick", "modifiers": [{ "DeadZone": { "lower": 0.2 } }] },
				{ "action": "Jump", "input": "Key.Space", "triggers": ["Pressed"] },
				{ "action": "Jump", "input": "Gamepad.ButtonA", "triggers": ["Pressed"] },
				{ "action": "Interact", "input": "Key.E", "triggers": [{ "Hold": { "seconds": 0.4 } }] }
			]
		}
	}
}
```

### Action types and contexts

- **Action value types**: `Button` (`boolean`), `Axis1` (`number`), `Vector2`, `Vector3`, and `Pose` (`Transform`). Setting `"look": true` applies the player's `Settings.Controls.Sensitivity` and `InvertY`.
- **Contexts**: Control when a group of mappings is active. Each context sets `priority` (higher wins, default `0`), `consume` (blocks lower-priority contexts from seeing bound inputs, default `false`), `cursor` (`"free"`, `"hidden"`, or `"locked"`), and `default` (activated at startup). The built-in `UI` context (`default: true`, `priority: 1000`) binds `UI:Left`, `UI:Right`, `UI:Up`, `UI:Down`, `UI:Accept`, and `UI:Back`.
- **Input identifiers**: `Key.<KeyCode>`, `Mouse.Left|Right|Middle|Move|Wheel`, `Gamepad.<KeyCode>|LeftStick|RightStick|LeftTrigger|RightTrigger`, `VR.Head` and `VR.Left|Right` (`Trigger`, `Grip`, `Stick`, `Trackpad`, `Primary`, `Secondary`, `Menu`, `StickPress`, `TrackpadPress`, `Pose`, `Aim`), and `Touch.Drag|Pinch|Stick|Button` (with a `layout` object specifying `anchor`, `offset`, `size`, `label`, `image`, and `zone` `"left"` or `"right"`).
- **Modifiers**: `DeadZone` (`{ lower, upper, radial }`), `Negate` (`"XYZ"` or all axes), `Swizzle` (e.g., `"YXZ"`), `Scale` (scalar or `[x, y, z]`), `Smoothing` (time constant), `Curve` (exponent), and `PerSecond`.
- **Triggers**: `Down` (default), `Pressed`, `Released`, `Hold` (`{ seconds, once }`), `HoldAndRelease` (`{ seconds }`), `Tap` (`{ seconds }`), `Pulse` (`{ interval, limit }`), `Chord` (`"OtherAction"`), and `Combo` (`{ steps, within }`).

Attach a `Controllable` component to an `Object` (with `Contexts` set to a comma-separated list of context names) to activate those contexts automatically whenever a player controls that `Object`.

## Using the `Input` service

Read actions, toggle contexts, rebind keys, display input glyphs, and trigger haptics through `game:GetService("Input")`:

```luau
local Input = game:GetService("Input")

Input:AddContext("Gameplay")

local jump = Input:GetAction("Jump")
jump.Triggered:Connect(function()
	print("Jump triggered")
end)

local move = Input:GetAction("Move")
game:GetService("Time").Update:Connect(function()
	local dir = move.Value :: Vector2
	-- read move.Held, move.ElapsedTime, or listen to Started / Ongoing / Completed / Canceled
end)
```

### Rebinding, glyphs, and rumble

- **Rebinding**: Call `Input:GetBindings()` to list rebindable slots (`Binding`, `Action`, `Device`, `Input`, `Text`, `Default`, `DefaultText`). Call `Input:Rebind(binding, input)` to change a key, mouse button, or gamepad button (persisted in client settings) and `Input:ResetBindings(binding?)` to restore defaults.
- **Input glyphs**: `Input:GetGlyph(inputOrKeyCode)` returns `{ Text, Image }?` matching the active device, paired with `Input.PreferredInput` (`KeyboardAndMouse`, `Gamepad`, `Touch`, `VR`) and `Input.PreferredInputChanged`.
- **Gamepad rumble**: `Input:Rumble({ Low = 0.5, High = 0.8, Duration = 0.25, Hand = "Right" })` drives gamepad motors or VR controller haptics (`Hand` is optional).
- **Cursor and raw input**: Configure `Input.MouseBehavior` (`Default`, `LockCenter`, `LockCurrentPosition`), `Input.MouseIconEnabled`, and `Input.GamepadDeadZone` (`0` to `0.9`). For low-level input handling, query `Input:IsDown(keyOrButton)`, `Input:GetPressed()`, `Input:GetGamepadAxis(gamepad, keyCode)`, or connect `Input.Began(input, gameProcessed)`, `Input.Ended(input, gameProcessed)`, `GamepadConnected`, `GamepadDisconnected`, and touch events (`TouchStarted`, `TouchMoved`, `TouchEnded`, `TouchTap`).
- **Local multiplayer**: Listen to `Input.DeviceJoined(device)` and call `Players:AddLocal({ Device = device, Name = "Player 2" })` to bind additional controllers to split-screen players; pass the `Player` as the second argument to `Input:GetAction`, `AddContext`, and `RemoveContext`.

## Cameras and `CameraRig`

`World.CurrentCamera` renders the active shot chosen by the camera brain. Each rig is an `Object` carrying a `CameraRig` component (`Priority`, `FieldOfView`, `ChannelMask`, `BlendStyle`, `BlendTime`, `Enabled`) plus optional behavior components:

- **Position behavior** (at most one): `Follow`, `Orbit`, `ThirdPerson`, `FirstPerson`, or `Dolly` (follows a `Curve`). Without a position behavior, the rig uses its own `Object` transform.
- **Aim behavior** (at most one): `LookAt`, `Composer`, `GroupComposer` (frames a `TargetGroup`), or `PanTilt`.
- **Extensions** (any number): `CameraCollision`, `Confiner`, `CameraNoise`, and `ImpulseListener`.
- **State switching**: Attach `StateDrivenRig` to switch between child rigs automatically based on a target's `Movement` mode.

The camera brain activates the highest-priority enabled rig matching `Camera.ChannelMask` and blends transitions using `BlendStyle` and `BlendTime` (falling back to `Camera.DefaultBlendStyle` and `Camera.DefaultBlendTime`). Read the active rig from `Camera.LiveRig`.

### Camera impulses (screen shake)

Add an `ImpulseListener` component to a rig, then trigger shakes either from an `Object` carrying an `ImpulseSource` component or directly on the camera:

```luau
world.CurrentCamera:GenerateImpulse(Vector3.new(0, -0.4, 0))
```

### Frame timing and coordinate helpers

The camera brain evaluates once per frame after `Time.Update` and before `Time.Render`:

- Move targets and rigs in `Time.Update` so the camera tracks them on the same frame.
- Position view-dependent items (such as viewmodels or custom HUD markers) in `Time.Render`, when `Camera.Transform` holds the final rendered pose.

`Camera` also provides `WorldToScreenPoint(pos)`, `WorldToViewportPoint(pos)`, `ScreenPointToRay(x, y, depth?)`, `ViewportPointToRay(x, y, depth?)`, `GetRenderTransform()`, `GetProjectionMatrix()`, `SetProjectionMatrix(mat)`, `GetRoll()`, `SetRoll(radians)`, `Interpolate(target, focus, duration)`, and `StopInterpolation()`.

For full component field tables and custom `CameraBehaviours.Define` examples, see [Composition → Camera rigs](composition.md#camera-rigs).

## World interaction: `ProximityPrompt` and `Clickable`

### `ProximityPrompt` and `Prompts`

Attach a `ProximityPrompt` component to an `Object` to display a contextual interaction prompt when a player approaches:

```luau
local prompt = chest:AddComponent(ProximityPrompt, {
	ActionText = "Open",
	ObjectText = "Treasure Chest",
	HoldDuration = 0.5,
	MaxActivationDistance = 3.5,
	KeyboardKeyCode = Enum.KeyCode.E,
	GamepadKeyCode = Enum.KeyCode.ButtonX,
})

prompt.Triggered:Connect(function(player)
	print(player.Name, "opened the chest")
end)
```

Key `ProximityPrompt` properties: `Enabled`, `ActionText`, `ObjectText`, `HoldDuration` (`0` to `60` s), `MaxActivationDistance` (`0` to `1000` m, default `3.0`), `RequiresLineOfSight` (default `true`), `ClickablePrompt` (default `true`), `KeyboardKeyCode`, `GamepadKeyCode`, `Exclusivity` (`OnePerButton`, `OneGlobally`, or `AlwaysShow`), `Style` (`Default` or `Custom`), and `UIOffset` (pixels).

Signals on each prompt (`Triggered`, `TriggerEnded`, `PromptShown`, `PromptHidden`, `PromptButtonHoldBegan`, `PromptButtonHoldEnded`) also fire globally on the `Prompts` service (`game:GetService("Prompts")`) with the host `Object` as the first argument. Configure `Prompts.Enabled`, `Prompts.MaxPromptsVisible` (default `4`), and `Prompts.Card` (a custom UI scene path) globally, or query `Prompts:GetShown()`.

### `Clickable`

Attach a `Clickable` component to an `Object` for direct mouse or touch clicking within `MaxActivationDistance` (default `8.96` m):

```luau
local click = switchObj:AddComponent(Clickable, { MaxActivationDistance = 6 })
click.Clicked:Connect(function(player)
	print(player.Name, "toggled the switch")
end)
click.HoverEnter:Connect(function(player) end)
click.HoverLeave:Connect(function(player) end)
```

Triggers, water volumes, and the player's own controlled body do not block clicks. Interaction distance is measured from the player's controlled `Object`, or from the camera when the player controls nothing.
