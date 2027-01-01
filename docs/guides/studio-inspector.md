# Inspector and focus

The **Inspector** on the right displays properties and actions for the focused item. Selecting an item in any Studio panel updates the focus and refreshes the Inspector.

| Selection | Inspector view |
| --- | --- |
| Objects in the viewport or Explorer | Component cards, facets (**Lighting**, **Destruction**, **Along the Curve**, **Mesh**), and **Made from** / **Used by** lineage |
| Multiple Objects of different types | Shared properties and a count of each type |
| Nothing | Active scene details: game info, baked lighting status (with **Bake** when a bake is pending), bake options, and Output counts |
| File or folder in Assets | Thumbnail preview, metadata (image dimensions, texture format, mip levels, memory), usage references, and **Use** |
| Material in Assets | Material preview, base properties and parameters as rows, and assigned maps |
| Open texture graph in Texture Graph panel | Graph size, seed, parameters, outputs, exports, and node list |
| Node in a texture graph | Node preview, description, and editable values (such as gradient stops or WGSL node code) |
| Bake in the Bakes panel | Bake status, generated map thumbnails, sources, settings, and outputs |
| Generated image (lightmap page or bake map) | Image preview and dimensions; opens the 2D view alongside |
| Issue in the Problems pane | Surrounding code, rule explanation, remediation guidance, **Go**, and available fixes |
| Selection in an animation graph (state, transition, parameter, or layer) | Dedicated graph item inspector |
| Keyframe in the Animation timeline | Cue, timestamp, weights, easing, and rotation per track |
| Point on a Curve (in curve mode) | Position, handles, roll, scale, and point data |
| Foliage type in the Foliage palette | Appearance, size, spacing, and placement rules |
| Task in the inbox (**Details**) | Status, progress, time remaining, owner, log, and **Cancel**, **Retry**, **Show** actions |
| Setting in Search (`Alt+Enter`) | Current value, default value with **Reset**, and settings location |
| File in Code root or row in Packages root | Summary card |

Every Inspector header uses a consistent layout: an icon or asset thumbnail on a tinted tile, the item name (inline-editable where supported), a subtitle indicating its type, and a status chip (`in use`, `up to date`, `out of date`, `baking`). On the right, **Tools ▾** lists primary actions for the subject: **Regenerate** appears first when the subject is stale, followed by subject-specific actions (**Use**, **Tune**, **Bake**, **Cancel**, **Add curve point**, and others). Subjects without actions omit the **Tools** button.

## Navigation history and breadcrumbs

Focus history tracks selections across panels. Use **Back** (`Alt+Left`) and **Forward** (`Alt+Right`), or the arrow buttons at the top of the Inspector, to step through previous subjects. For example, selecting an Object, opening its material's texture graph, and selecting a node lets you step back to the graph and then back to the Object.

The breadcrumb trail beside the arrows shows the navigation path. Following a link inside the Inspector appends to the trail, selecting a node appends it after its graph (**Texture Graph → Noise 1**), and selecting an item in another panel starts a new trail. Clicking any breadcrumb jumps directly to that subject.

Reference rows (such as materials, textures, or constraint targets) act as links:
- Clicking follows the reference in the Inspector.
- Hovering highlights the target in the viewport.
- Dragging pulls out the referenced asset or Object.
- Right-clicking opens its context menu.

## Locking and multiple Inspectors

Locking the Inspector pins it to the current subject while you select other items elsewhere, which is useful when adjusting one Object while picking others in the viewport. While locked, a chip shows how many times the global focus has changed; unlock to resume following the focus. Locked Objects are tracked by ID, so they remain pinned even when deselected.

**New Inspector** opens a second Inspector alongside the first. Each Inspector maintains its own lock state, and workspace layouts save both panels and their locks across restarts.

## Context-sensitive panels

Some subjects require a companion panel: texture graphs open the Texture Graph panel, generated images open the 2D view, and bones open the Rig panel. Focusing one of these subjects brings its panel forward with a highlight accent; focusing another subject dismisses it. Pin the tab with **Keep This Panel** to keep it open permanently.

Panels that embed their own inspector (such as the Animation graph view) hide that embedded view while a main Inspector is already displaying the same subject.

## Edit modes

Pressing `Tab` in the viewport enters the edit mode supported by the focused Object (mesh, UV, curve, fracture, or terrain); pressing `Esc` or `F6` exits. `Alt+1` through `Alt+4` switch element selection modes (vertex, edge, face, and mode-specific elements). While an edit mode is active, the Inspector places mode settings above the standard property cards, and the viewport shelf displays mode tools.

## Editing values

Numeric fields accept:
- Arithmetic expressions (`2*1.5`, `(4+2)/3`, `-pi`)
- Length units converted to meters (`50cm`, `3mm`, `1km`)
- Relative operations (`+=0.5`, `*=2`)

Expressions are parsed without executing arbitrary code. Dragging horizontally across a numeric field scrubs its value by one step per pixel as a single undo operation.

Every property edit records a named undo step (for example, `"Set Material on Wall"`). Hovering **Undo** on the ribbon displays the step name and highlights the affected Objects in the viewport.

## Hover preview

Hovering an asset in Assets (an image, material, texture graph, light profile, color grade, font, or video) previews it live on the currently selected Objects. Moving the cursor away, pressing `Esc`, or leaving the panel reverts the preview. Clicking again, choosing **Use**, or dropping the asset applies the change as a single undo step. Material and reference pickers support the same hover preview behavior.

## MCP tools

Connected agents read the current Inspector view through MCP `inspect` (returning the subject's title, kind, property cards, actions, staleness, and lineage) and perform edits through `act` (`focus`, `open`, setting a row, pressing a row button, or invoking an action). Each edit commits as one undo step; see [Studio MCP](studio-mcp.md#the-inspector).

Enable **Settings → Agents → Follow agent edits** to automatically focus each change an agent makes. Entries in the Activity log also provide **Show What It Changed**.
