# Studio panel bars

`UI.PanelBar` renders the header, context, and footer bars in Studio panels. Panels supply a list of controls. [`PanelBar.astra`](../../engine/assets/studio/ui/PanelBar.astra) handles layout, grouping, tooltips, keyboard focus order, and overflow at narrow widths.

The component appears in Output, Problems, Find, Tests, Network, Schedule, Entities, Debugger, Profiler (and its detail view), Devices, Explorer, Live, Assets, Inspector, Bakes, Texture Graph, 2D View, the asset workspace, Modeling's selection row, the animation graph, and the Animation editor.

## Roles

| Role | Placement | Appearance |
| --- | --- | --- |
| `toolbar` | Below the panel's tab strip | `metrics.bar` height (32, 36, or 40 px by density) with a bottom hairline |
| `context` | Above or below content while a selection is active (search results, keyframe selection) | Same height as `toolbar`, rendered on a subtle surface well |
| `footer` | Bottom edge of the panel content (2D View status, animation graph key hints) | `metrics.footer` height, top hairline, micro typography |

Setting `bare = true` omits the border hairline when stacking one bar directly above another (such as the Animation editor's clip row above its transport bar).

## Items

Each item defines `id` and `kind`, along with optional `name` (the element name used by tests), `zone` (`start` or `end`), `group`, `priority`, and `pinned`. Items with the same `group` are placed adjacent, and a vertical divider separates different groups.

| Kind | Description | Example |
| --- | --- | --- |
| `action` | Button with an icon, label, or both; supports `look = "primary"` / `"secondary"` and `chevron` when opening a menu | Clear, Import, Key Pose |
| `toggle` | Two-state on/off button | Collapse, Snap, Loop |
| `menu` | Action button that opens the rows returned by `menu()` beneath it | Sort ▾ |
| `choice` | Mutually exclusive options rendered as a segmented control | Grid/List, Top-down/Bottom-up |
| `search` | Panel filter input (`width` / `minWidth`, or expands to fill space) | Filter messages |
| `filter` | Category visibility toggle with an item count; highlighted in `tint` when active (dimmed when count is 0) | Errors · 3 |
| `status` | Colored status dot and text on a soft pill; clickable when an action is attached | Paused, 2 failed |
| `readout` | Non-interactive text with an optional icon; set `strong` for titles | 1,204 lines, 3 keyframes selected |
| `keys` | Keycap badges paired with action labels | Drag pan · Shift Drag select |
| `stepper` | Decrement/increment control (`− value +`) | Mip 0/6, EV +0.5 |
| `custom` | Panel-provided cell (`render(width)`); set `grow` to absorb spare width | Asset path, Record button |

`UI.PanelBar` owns its tooltip element, named `<Name>Hint` (for example, `OutputToolbarHint`). When an item's text label collapses to an icon, the label appears in its tooltip. Right-clicking an `action` or `toggle` invokes `onAlternate`.

## Narrow-width overflow

The bar measures its available width and computes layout using real text widths. When items exceed the available width, it applies the following reduction stages in order until the bar fits, starting with the lowest-priority items (breaking ties from the end of the bar):

1. Low-priority readouts (priority below an action's default of 50) and `keys` hints hide, and button labels collapse to icons, interleaved by priority. A `choice` whose options have icons keeps its icons; one without icons collapses to a dropdown button showing the active value (`RGB ▾`).
2. A `search` item with a preferred width narrows down to its `minWidth`.
3. Items move into the **⋯** overflow menu at the end of the bar: toggles and filters become checkable menu rows, choices and steppers become submenus, and dividers preserve group boundaries. High-priority readouts (such as a selection count) and `droppable` fields (values also editable in the Inspector) hide at this stage without entering the overflow menu.
4. The `search` field collapses to an icon button that opens the input across the bar.

Items with `pinned = true` never move into the overflow menu, and items with `keepLabel = true` retain their text labels. Default priorities are:

- `readout`: 10
- `keys`: 12
- `choice`: 40
- `stepper`: 45
- `action`, `toggle`, `menu`, `custom`: 50
- `status`: 70
- `filter`: 75
- `search`: 100

## Usage and testing

```luau
UI.PanelBar({
	key = "bar",
	Name = "OutputBar",
	Position = UDim2.fromOffset(0, m.tabStrip),
	items = {
		{ id = "clear", name = "OutputClear", group = "log", icon = "trash", hint = { label = tr("common.actions.clear") }, onActivated = clear },
		{ id = "search", kind = "search", search = { value = query, placeholder = tr("output.labels.filter"), onChange = setQuery } },
		{ id = "errors", kind = "filter", zone = "end", group = "kinds", icon = "error", tint = t.color.danger, label = tr("common.labels.errors"), count = errors, active = showErrors, onActivated = toggleErrors },
	},
})
```

Position panel content `metrics.bar` pixels below the top of the bar. In UI tests, activate controls that may collapse into the overflow menu using `press_in_bar(probe, bar, name, id)`, which opens the **⋯** menu automatically when the bar is narrow. Layout planning is verified in `panel_bar_feature.astra`, and the ignored `panel_bars_gallery` test captures every panel at two window widths.
