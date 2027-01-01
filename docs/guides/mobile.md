# Mobile

Android phones and tablets run Asterune games through **Asterune Bridge** during development or as standalone exported APKs. GUI layouts use logical pixels scaled automatically for each device's display density.

## Requirements

Android 10 (API 29) or later is required. Install **Asterune Bridge** directly from Studio's **Devices** panel (or build it from source via [Studio and deployment builds](../technical/deployment-builds.md#android-bridge)).

## Pairing and running

1. Open **Test → Device → Devices** in Studio (or manage paired devices in **Settings → Devices**).
2. Connect an Android device over USB with USB debugging enabled and accept the authorization prompt (Android emulators appear through the same `adb` flow).
3. Click **Set up** to install Bridge and open it with the six-digit pairing code prefilled.
4. Select the paired device and click **Run on device**. Studio packages only changed files by hash, streams the build to the device, and forwards logs, Profiler captures, and Debugger events back to Studio. Click **Stop** to end the session.

To connect over Wi-Fi on a trusted network, enable **Local network** in **Settings → Devices**. By default, Studio listens only on loopback port `47460` (which covers USB via `adb reverse` and emulators); enabling local network broadcasts discovery beacons on UDP `47461` so Bridge lists Studio automatically. Pairing derives an encrypted session key from the six-digit code (withdrawn after five invalid attempts). Studio and Bridge must match protocol versions; update the older side if Studio reports a mismatch.

The **Devices** panel displays live frame rate, frame time, memory, battery, device temperature, round-trip latency, and captured device screenshots.

## Device emulation

To test phone and tablet aspect ratios without physical hardware, select a device shape in the **Devices** panel (or **Test → Device → Emulate**): phone landscape (`915 × 412`), phone portrait, or tablet. Starting **Play** (`F5`) opens a standalone window matching that aspect ratio and UI scale and maps mouse drags to single-finger touch. Verify multi-touch gestures and performance on physical hardware.

## Touch input

With `@asterune/character`, characters receive a virtual movement stick and jump button automatically (`Move` maps to `Touch.Stick` and `Jump` maps to `Touch.Button` in the `Touch` context), while camera look and zoom map to `Touch.Drag` and `Touch.Pinch`. Tapping activates `Clickable` objects.

Define custom on-screen controls in `input.json` (in your project or a package; see [Input, cameras, and interaction](input-and-cameras.md)). Any `Touch.Stick` or `Touch.Button` mapping with a `layout` renders automatically when its context is active, touch input is active, `UI.TouchControlsEnabled` is `true`, and the system menu is closed. Virtual sticks spawn where a thumb touches down inside their `zone` (`"left"` or `"right"` half of the screen). Each control tracks its own finger while remaining touches control the camera:

```json
{
	"action": "Jump",
	"input": "Touch.Button",
	"layout": {
		"anchor": [1, 1],
		"offset": [-60, -70],
		"size": 64,
		"image": "asterune://icon/jump"
	}
}
```

- `anchor`: Normalized screen coordinate (`[0, 0]` top-left to `[1, 1]` bottom-right).
- `offset`: Logical pixel offset from the anchor.
- `size`: Control diameter or size in logical pixels.
- `label` or `image`: Button graphic and prompt glyph.

Controlled `Object`s activate their own contexts via `Controllable`, so vehicle touch pedals appear automatically when a player enters a vehicle.

### Touch events in scripts

Read touch state and multi-touch gestures through the `Input` service (`game:GetService("Input")`):

- `Input.TouchEnabled`: `true` on touch devices and in touch emulation.
- `Input.PreferredInput` and `Input.PreferredInputChanged`: Detect when the player switches between `Touch`, `KeyboardAndMouse`, `Gamepad`, and `VR` to adapt on-screen prompts.
- `Input.TouchStarted(touch, gameProcessed)`, `Input.TouchMoved(touch, gameProcessed)`, and `Input.TouchEnded(touch, gameProcessed)`: Fire for each tracked finger, delivering an `InputObject` (`UserInputType == Enum.UserInputType.Touch`, `Position`, `Delta`, `UserInputState`). Each simultaneous finger keeps its own `InputObject` identity from start through end so multi-touch handlers can track fingers independently.
- `Input.TouchTap(touchPositions, gameProcessed)`: Fires with an array of `Vector2` screen positions for completed taps.
- Standard `Input.Began`, `Input.Changed`, and `Input.Ended` also fire for touch input.

## Packaging a standalone APK

1. First [export a desktop client folder](export.md). Android packaging consumes the exported `asterune.player.json`, game data, and cooked assets regardless of which desktop target was exported.
2. Package the exported client into a standalone Android APK using the Android build tool (`build-android.mjs`, documented in [Studio and deployment builds](../technical/deployment-builds.md#android-bridge)), supplying the player directory, `--app-id`, `--name`, `--version`, and `--abi arm64-v8a`.

If `--app-id`, `--name`, or `--version` are omitted, values are read from the export manifest's `app` block. The standalone APK bundles game data, extracts it on first launch, and isolates app storage under its application ID.

Development builds sign with a debug keystore. Configure release signing before distributing an APK publicly.
