# Accessibility

Asterune provides built-in keyboard focus management, keyboard and gamepad UI navigation, an engine-drawn focus ring, and screen reader integration for both game interfaces and Studio plugins. Standard GUI controls support most of these features automatically.

## Built-in accessibility

Any GUI composed of buttons and text inputs is immediately usable via keyboard and gamepad:

| Input | Behavior |
| --- | --- |
| `Tab`, `Shift+Tab` | Move to the next or previous focusable control (ordered by `FocusOrder`, then reading order). |
| `←` `→` `↑` `↓` | Move spatially to the nearest control, or move between items inside a `Group`. |
| `Home`, `End` | Jump to the first or last item in a `Group`. |
| `Enter`, `Space` | Activate the focused button (`Space` activates on key release). |
| `F6`, `Shift+F6` | Cycle forward or backward between `Region` landmarks (such as HUD, chat, and menu). |
| `Escape` | Close a focused AsteruneUI dialog, menu, or popover. |
| `Menu`, `Shift+F10` | Fire `ContextRequested` on the focused element to open its context menu. |
| Gamepad D-pad, `A` | Navigate between controls and activate the focused control. |

Clicking a button does not assign keyboard focus to it, so gameplay bindings like `Space` (jump) keep working after a player clicks a HUD button. Clicking a `TextBox`, list, or slider focuses it because those controls accept keyboard input.

Players can configure accessibility preferences under `Settings.Accessibility`:

- `ReduceMotion`: Completes tweens immediately; AsteruneUI's `Motion` helpers honor this setting.
- `FocusRing`: `"keyboard"` (shows the ring only after keyboard or gamepad navigation) or `"always"` (also shows the ring after mouse clicks).
- `HighContrast` and `ColorMode`: Activates high-contrast themes and applies a full-window color-vision filter.

Screen readers work automatically through [AccessKit](https://accesskit.dev) on Linux (Orca), Windows (Narrator and NVDA), and macOS (VoiceOver). The engine activates the accessibility tree on demand when a screen reader connects and incurs no runtime overhead when none is active. Android does not yet have a screen reader bridge.

## Focus

Keyboard focus is managed by the `UI` service:

- `UI.FocusedObject`: Currently focused `GuiObject` (or `nil`). Assign it to move focus programmatically.
- `UI.FocusVisible`: `true` when focus last moved via keyboard or gamepad (equivalent to CSS `:focus-visible`), determining when the focus ring displays in `"keyboard"` mode.
- `UI:FocusFirst(within)`: Focuses the first eligible control inside `within` using standard keyboard order. Call this when opening a menu or dialog.
- `UI.KeyboardNavigation`: Set to `false` to disable built-in `Tab`, arrow, and `F6` navigation when implementing custom focus routing.

Per-element `GuiObject` focus properties:

- `Focusable`: Whether the element can receive focus (defaults to `true` for `TextButton`, `ImageButton`, and `TextBox`).
- `FocusOrder`: Controls `Tab` order. Positive values come first in ascending order, `0` follows reading order, and negative values are skipped by `Tab` (still focusable by arrow keys or scripts).
- `NextFocusLeft`, `NextFocusRight`, `NextFocusUp`, `NextFocusDown`: Explicit directional navigation overrides bypassing spatial heuristics.
- `Focused` and `FocusLost`: Signals emitted on every `GuiObject` when focus enters or leaves.

Focus repairs itself automatically: if the focused element becomes hidden, disabled, removed, or non-focusable, focus advances to the next valid stop in its scope.

## Groups, traps, and regions

Set `FocusScope` on a container to control focus flow inside its subtree:

- `Group`: Collapses the container to a single `Tab` stop. `ArrowKeys` (`Horizontal`, `Vertical`, or `Both`), `Home`, and `End` move focus among members. Entering via `Tab` focuses the checked or selected member (`AccessibleChecked`, `AccessibleSelected`) first, then the last-focused member, then the first member. Use `Group` for toolbars, tab strips, radio groups, and lists.
- `Trap`: Confines `Tab`, arrow keys, and `F6` inside the container, and restores focus to the previously focused element when the trap closes. Use `Trap` for dialogs, menus, and popovers.
- `Region`: Marks a top-level landmark cycled by `F6` (for example, HUD, chat, and pause menu).

```luau
local toolbar = Instance.new("Frame")
toolbar.FocusScope = Enum.FocusScope.Group
toolbar.ArrowKeys = Enum.ArrowKeys.Horizontal
```

## Keyboard input

The focused element receives key events first via `OnKey`. Return `true` to consume the key:

```luau
button.OnKey = function(key, modifiers)
	if key == Enum.KeyCode.Delete then
		removeItem()
		return true
	end
	return false
end
```

Key dispatch order:

1. Focused element (`OnKey`)
2. Focused `TextBox` text input
3. Ancestor elements (innermost first)
4. Built-in UI focus navigation
5. Game input actions

Consuming a key press prevents both the press and its release from reaching game actions or Studio shortcuts. In [Astrux](ui.md#declarative-ui-with-astrux), bind `[Astrux.Event.KeyDown]`; in Rust, use `El::on_key(key, run)`.

`ContextRequested(x, y)` fires on right-click as well as `Menu` or `Shift+F10` while focused. Connect context menus to this signal so keyboard users can open them.

For virtualized lists with pooled rows, keep keyboard focus on the list container and set `ActiveDescendant` to the currently active row. The focus ring renders around that row and screen readers announce it as the active item.

## Focus ring

The engine draws a 2-pixel focus outline just outside the focused element, matching its corner radii:

- `UI.FocusRingColor` and `UI.FocusRingThickness` control global appearance (normally configured by the active theme). The default blue achieves at least 3:1 contrast against both black and white.
- `GuiObject.ShowFocusRing = false` hides the default ring on a specific element.
- `GuiObject.FocusRing` assigns a custom `GuiObject` to draw in place of the default ring.

Do not render a second manual focus outline inside custom components; listen to `Focused` and `FocusLost` if you need focus-dependent styling.

## Screen reader metadata

The engine builds an accessibility tree of visible UI elements, omitting hidden subtrees and purely structural frames. Standard metadata is inferred automatically:

- Buttons take their accessible name from child text (with rich-text markup stripped; inline `<img>` tags read their `alt` text).
- `TextBox` instances take their name from placeholder text and expose `Text` as their value.
- `FocusScope.Trap` maps to `Dialog`; `FocusScope.Region` maps to `Region`.

Set explicit accessibility properties whenever inference is insufficient:

| Property | Description |
| --- | --- |
| `AccessibleName` | Spoken label. Required on every icon-only button. |
| `AccessibleDescription` | Supplemental detail read after the name (such as a shortcut or hint). |
| `AccessibleRole` | `Enum.AccessibleRole`: `Button`, `CheckBox`, `Switch`, `RadioButton`, `Tab`, `TabList`, `TabPanel`, `List`, `ListItem`, `Tree`, `TreeItem`, `Grid`, `GridCell`, `Menu`, `MenuBar`, `MenuItem`, `Toolbar`, `Slider`, `ComboBox`, `TextInput`, `Label`, `Heading`, `Image`, `Link`, `ProgressBar`, `Group`, `Region`, `Dialog`, `Status`, `Splitter`. `Auto` (default) infers the role; `None` exposes no semantic role. |
| `AccessibleHidden` | Excludes the element and its descendants from the tree (use for decorative or duplicate elements). |
| `AccessibleChecked` | `Enum.AccessibleChecked`: `None`, `Off`, `On`, `Mixed`. |
| `AccessibleExpanded` | `Enum.AccessibleExpanded`: `None`, `Collapsed`, `Expanded`. |
| `AccessibleSelected` | Marks the active tab, row, or item. |
| `AccessibleValue`, `AccessibleMin`, `AccessibleMax` | Current value and bounds for sliders and progress bars. |
| `AccessibleText`, `AccessibleCaret` | Full text buffer and caret byte offset for custom-rendered text controls (such as a code editor). |

In Rust Astrux, the corresponding builder methods are `accessible_name`, `accessible_description`, `accessible_role`, `accessible_hidden`, `accessible_checked`, `accessible_expanded`, `accessible_selected`, `accessible_value(value, min, max)`, and `accessible_text(text, caret)`.

AsteruneUI components populate these properties automatically (`Checkbox` sets `CheckBox` and `AccessibleChecked`, `Select` sets `ComboBox` and `AccessibleExpanded`, `Dialog` binds its title, and `IconButton` requires `label`). In the Studio plugin kit, an icon button's `hint` supplies its accessible name.

### Live announcements and reader actions

Announce transient status updates that do not take focus (such as `"Saved"` or `"3 players joined"`):

```luau
UI:Announce("Checkpoint reached")
UI:Announce("Connection lost", "assertive") -- interrupts current speech
```

`UI.ScreenReaderActive` is a read-only observable boolean indicating whether a screen reader is attached to the window. Use it only to supply extra metadata on demand, never to hide functionality.

Screen reader commands map onto standard interaction paths: `Focus` moves focus, `Click` activates, `Expand`/`Collapse` send `→`/`←`, and `Increment`/`Decrement` step sliders. Direct `SetValue` actions write directly into a `TextBox`'s `Text` or clamp and write to a slider's `AccessibleValue` (between `AccessibleMin` and `AccessibleMax`). Custom value controls should listen for changes:

```luau
slider:GetPropertyChangedSignal("AccessibleValue"):Connect(function()
	setVolume(slider.AccessibleValue)
end)
```

AsteruneUI's `Slider` handles this automatically.

`TextBox` text and caret positions are exposed automatically by character, word, and line, and screen reader caret moves update `CursorPosition` and selection. Custom-rendered text editors (such as Studio's code editor) should synchronize `AccessibleText` and `AccessibleCaret` only while `UI.ScreenReaderActive` is `true` so typing incurs no extra copying when no reader is active:

```luau
surface.AccessibleText = table.concat(lines, "\n")
surface.AccessibleCaret = caretByte
surface:GetPropertyChangedSignal("AccessibleCaret"):Connect(function()
	moveCaretTo(surface.AccessibleCaret)
end)
```

## Color and contrast

AsteruneUI themes enforce WCAG AA contrast across every accent hue:

- Text maintains at least **4.5:1** against its background surface.
- Accent fills, focus rings, icons, `controlEdge`, and `controlEdgeHover` maintain at least **3:1** (`controlEdge` outlines empty checkboxes/radios, off switches, fields, selects, and chips).

The `contrast` theme enforces WCAG AAA (**7:1** for text) and uses bright primary button fills with black ink. Palettes created with `definePalette` apply the same constraints automatically (adjusting colors that fall below threshold) and accept `textContrast = 7` for AAA. Call AsteruneUI's `contrast(a, b)` to compute the contrast ratio between two colors.

Decorative hairlines (`border`, `borderStrong`), control fills (`control`), and disabled control text are exempt, matching WCAG guidelines.

## Testing

Navigate your interface with the keyboard and gamepad. Check that each control has a visible focus ring and an accessible name. Open a dialog, verify that focus stays inside it, then close it and check where focus returns.

On Linux, you can verify screen reader output live with Orca (or script AT-SPI checks with `pyatspi`); the application registers under its process name and window title, and focus events report while the window is active.

## Limitations

- Android does not yet have a screen reader bridge. Windows (UIA) and macOS (NSAccessibility) use AccessKit's platform adapters.
- The focus ring renders in a single solid color. Over busy 3D scenes, set `UI.FocusRingColor` to a hue that stands out clearly.
