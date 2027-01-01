# Building user interfaces

Asterune renders 2D and world-space interfaces using GUI instances styled by attached components, with declarative UI composition through Astrux (`@asterune/astrux`).

For customizing built-in menus and HUD chrome, see [Core UI](core-ui.md). For custom GPU shader effects on UI elements, see [UI shaders](ui-shaders.md). For keyboard navigation and screen readers, see [Accessibility](accessibility.md).

## Containers and elements

### Containers (`GuiLayerCollector`)

- **`ScreenGui`**: 2D screen overlay parented under a player's `UI` (`Players.LocalPlayer.UI`), or authored as a scene/package UI mounted into each player's `UI`.
- **`SurfaceGui`**: Renders a 2D interface onto a face of a 3D `Object`.
- **`BillboardGui`**: Renders a camera-facing 2D panel anchored at a 3D `Object` (such as health bars or world labels).

### Controls (`GuiObject`)

| Class | Role |
| --- | --- |
| `Frame` | Rectangular container for layout, cards, and backgrounds. |
| `ScrollingFrame` | Scrollable container with `CanvasSize` and scroll bars. |
| `TextLabel` | Static or dynamic text display (supports rich text, wrapping, truncation, and automatic sizing). |
| `TextButton` | Interactive text button (`Activated`, `MouseEnter`, `MouseLeave`). |
| `TextBox` | Editable text input (`FocusLost`, `ReturnPressed`). |
| `ImageLabel` | Image display (`asset://`, `asterune://`, texture graph outputs, or `EditableImage.ContentId`). |
| `ImageButton` | Interactive image button. |
| `SceneFrame` | Renders a 3D `Camera` view (either child instances or the live `World` with `ShowsWorld = true`) inside a GUI rectangle. |
| `VideoFrame` | Plays video files inside a GUI rectangle (see [Video](video.md)). |

## Coordinates, layout, and styling

Position and size use `UDim2.new(scaleX, offsetX, scaleY, offsetY)` (`UDim2.fromScale`, `UDim2.fromOffset`) relative to the parent's content box, combined with `AnchorPoint` (`Vector2`, `(0, 0)` top-left to `(1, 1)` bottom-right).

Attach layout and visual styling as components on any `GuiObject` (see [Composition → GUI elements](composition.md#gui-elements) for every component field and Studio's live viewport GUI editing):

- **Layout**: `Layout` (row, column, grid, and page flows with `Gap`, `Align`, `Justify`, `Wrap`), `Padding`, `Scale`, `SizeLimit`, `TextSizeLimit`, and `AspectRatio`.
- **Styling**: `Corner`, `Stroke`, `Outline`, `Gradient`, `Shadow`, `InnerShadow`, `Backdrop` (frosted blur), `Line`, and `Effect` (`GuiShader` / `ShaderEffect`).

```luau
local panel = Instance.new("Frame", {
	Name = "StatusCard",
	Size = UDim2.fromOffset(260, 96),
	Position = UDim2.new(0, 16, 0, 16),
	BackgroundColor = Color.fromRGB(24, 28, 36),
	Corner { Radius = UDim.new(0, 10) },
	Padding { Left = UDim.new(0, 14), Right = UDim.new(0, 14), Top = UDim.new(0, 10), Bottom = UDim.new(0, 10) },
	Stroke { Thickness = 1, Color = Color.fromRGB(60, 68, 84) },
	Layout { Flow = "Column", Gap = UDim.new(0, 4) },
	Instance.new("TextLabel", { Name = "Title", Text = "Wave 3", TextSize = 18 }),
	Instance.new("TextLabel", { Name = "Subtitle", Text = "12 enemies remaining", TextSize = 13 }),
})
```

## Text measurement and fonts

The `Text` service (`game:GetService("Text")`) measures wrapped plain and rich text using the same HarfRust text shaping, Unicode bidirectional ordering, and CJK/Arabic/Hebrew font fallback pipeline used by the renderer:

```luau
local Text = game:GetService("Text")
local bounds = Text:GetTextSize("Long mission briefing...", 16, Enum.FontWeight.Regular, Vector2.new(300, 1000))
local richBounds = Text:GetRichTextSize("<b>Warning:</b> low oxygen", 16, Enum.FontWeight.Regular, Vector2.new(300, 1000))
```

## The `UI` service

`game:GetService("UI")` manages screen insets, built-in interface visibility, custom menu entries, and accessibility announcements:

- `UI:GetGuiInset()`: Returns top-left and bottom-right safe-area insets for notches and top bars.
- `UI:GetBuiltInEnabled(kind)` / `UI:SetBuiltInEnabled(kind, enabled)`: Toggle built-in `Enum.BuiltInUI` elements.
- `UI:AddMenuEntry(...)`: Adds game-specific pages or actions to the in-game **Escape** menu.
- `UI:GetLoadingScreen()`: Accesses or replaces the loading screen UI.
- `UI:Announce(message)`: Sends a live-region announcement to connected screen readers.

## Procedural images (`EditableImage`)

Create and draw dynamic 2D textures at runtime (such as minimaps, paint canvases, or procedural HUD icons) through `Assets:CreateEditableImage`:

```luau
local Assets = game:GetService("Assets")
local img = Assets:CreateEditableImage({ Size = Vector2.new(128, 128) })

img:Clear(Color.fromRGB(20, 24, 30), 0)
img:DrawCircle(Vector2.new(64, 64), 24, Color.fromRGB(90, 190, 255), 0)
img:DrawLine(Vector2.new(16, 16), Vector2.new(112, 112), Color.fromRGB(255, 220, 90), 0, 2)

minimapLabel.Image = img.ContentId
```

`EditableImage` supports `Clear`, `DrawRectangle`, `DrawCircle`, `DrawLine`, `ReadPixels(pos, size)` (returns a `buffer`), and `WritePixels(pos, size, pixels)`.

## Declarative UI with Astrux

For interfaces driven by changing state (inventories, HUDs, dialogs, and Studio plugins), use the built-in `@asterune/astrux` library. Astrux reconciles Astra component trees into engine GUI instances, preserving mounted state across re-renders via stable `key` props.

```luau
--!strict
local Astrux = require("@asterune/astrux")
local h = Astrux.h

type CounterProps = {
	read key: string?,
	read label: string,
	read onPress: (number) -> (),
}

local Counter = Astrux.component<<CounterProps>>("Counter", function(self)
	local count = self.state(0)

	local function activate()
		count.update(function(n) return n + 1 end)
		self.props().onPress(count.get())
	end

	return function(props)
		return h("TextButton", {
			Size = UDim2.fromOffset(180, 36),
			Text = `{props.label} ({count.get()})`,
			[Astrux.Event.Activated] = activate,
		},
			Corner { Radius = UDim.new(0, 8) }
		)
	end
end)

local screen = Instance.new("ScreenGui", Players.LocalPlayer.UI)
local root = Astrux.createRoot(screen, "HUD", { localState = true })
root:render(Counter({ label = "Clicks", onPress = function(n) print(n) end }))
```

### Setup components, views, and lifecycle

- **`Astrux.component<P>(name, setup, options?)`**: Runs `setup(self)` once when mounted and returns a render function `(props: P) -> Astrux.Child`. Pass `{ equal = function(before, after) ... end }` in `options` to skip re-renders when relevant props are unchanged.
- **`Astrux.view<P>(name, render)`**: Defines a stateless component without setup overhead.
- **`self.state(initial)`**: Creates a reactive cell (`get()`, `set(value)`, `update(fn)`). Setting an equal value does not schedule a redraw.
- **`self.props()`**: Reads the latest props inside callbacks defined during setup.
- **`self.scope`**: A `Runtime.Scope` closed automatically on unmount; attach signal connections with `self.scope:connect(signal, fn)`.
- **`self.watch(select, run)`**: Re-runs `run(value, childScope)` whenever `select(props)` changes, closing the previous `childScope` first.
- **`self.use(store)`**: Subscribes to a `Runtime.Store<T>` for the mount's lifetime and returns its getter.
- **`self.afterDraw(fn)`**: Runs after each committed draw (useful for measuring a mounted ref).

### Host props, refs, events, and roots

- **`Astrux.h(classOrComponent, props?, ...children)`**: Accepts GUI class names, component specs (`Corner { ... }`, `Layout { ... }`), or `Astrux.Fragment`.
- **Refs**: Create with `local label = Astrux.ref<<TextLabel>>()` and pass `[Astrux.Ref] = label`; Astrux populates `label.current` on mount and clears it on unmount.
- **Events and property changes**: Bind instance signals with `[Astrux.Event.Activated] = fn`, property observers with `[Astrux.Change.Text] = fn`, and focused keyboard handlers with `[Astrux.Event.KeyDown] = function(key, modifiers) return handled end`.
- **Roots**: `Astrux.createRoot(parent, name?, { localState = true })` mounts a tree whose `root:render(tree)` updates in place and `root:unmount()` tears it down (destroying `parent` also unmounts the root). Setting `localState = true` redraws only the component whose cell or store changed instead of re-rendering from the root. `Astrux.mount(tree, parent)` and `Astrux.unmount(root)` provide one-call shorthands.

If you prefer positional React-style hooks (`useState`, `useEffect`, `useRef`, `useMemo`, `useStore`, `memo`), require the optional `@asterune/hooks` package layered over Astrux.
