# Interface implementation and testing

Astra and Rust games use separate implementations of the same [in-game interface](../guides/core-ui.md). Studio uses its own component library.

## Astra and Rust parity

Both implementations build on GameUI, a component set dedicated to the in-game interface:

| Layer | Astra | Rust |
| --- | --- | --- |
| Components | [`scripts/game-ui`](../../engine/assets/scripts/game-ui), `require("@asterune/game-ui")` | [`native/game_ui`](../../crates/core-scripts/src/native/game_ui) |
| Shell & HUD | [`scripts/core`](../../engine/assets/scripts/core), [@asterune/hud](../../engine/packages/asterune/hud) | [`native/shell`](../../crates/core-scripts/src/native/shell) |

GameUI is separate from Studio's component library (`@asterune/ui`), so changes to Studio styling never affect in-game UI.

- Design tokens: Colors, sizes, and timings are defined in [`tokens.rs`](../../crates/core-scripts/src/native/game_ui/tokens.rs). Regenerate `Tokens.astra` after editing with `UPDATE_GAME_UI_TOKENS=1 cargo test -p asterune-core-scripts --lib tokens`.
- Parity testing: Every view header references its counterpart in the other language. The `interface_parity` engine tests drive identical interactions in both implementations and compare element positions and properties.
- Visual inspection: Run `ASTERUNE_CAPTURE=<dir> cargo test -p asterune-engine --lib capture_interfaces -- --ignored` to capture screenshots of every view from both implementations.

### Shared settings

Follow the [GameUI conventions](../guides/core-ui.md#gameui-conventions) for both implementations.

Settings categories, titles, and copy are defined in [`project_settings.rs`](../../crates/runtime/src/project_settings.rs) and shared by both menus (regenerate `SettingsSchema.astra` with `UPDATE_SETTINGS_TYPES=1 cargo test -p asterune-runtime --lib settings_menu`).

The [core-scripts crate](../../crates/core-scripts) owns embedded default sources and stable script identities. Astra sources live under [`engine/assets/scripts/core`](../../engine/assets/scripts/core).

Default gameplay behaviors are implemented as Rust core scripts using the same public native API available to game code (`App`, systems, `WorldEdit`/`WorldRead`), and run for both Rust and Astra games. Their sources live in [`crates/core-scripts/src/native`](../../crates/core-scripts/src/native).

## Studio UI components

[`ui/init.astra`](../../engine/assets/scripts/ui/init.astra) exports AsteruneUI, the component library powering Studio, the Astra developer console, and engine utility windows (buttons, inputs, navigation, scroll views, dialogs, popovers, settings rows, notices, and motion helpers).

- [Tokens](../../engine/assets/scripts/ui/Tokens.astra): Colors, typography, spacing, radii, and motion constants.
- [Variants](../../engine/assets/scripts/ui/Variants.astra) and [Pressable](../../engine/assets/scripts/ui/Pressable.astra): Control palettes and interaction state tracking.
- [UIBench](../../engine/assets/scripts/devtools/CoreScripts/UIBench.astra): Visual capture cases for component states (add a case here when modifying component visuals).
- Home and setup frame times: Run `cargo test --release -p asterune-studio --lib home_bench -- --ignored --nocapture` to print CPU and GPU time per frame for each interaction. `HOME_BENCH_ONLY=setup` or `home` runs one part, and `HOME_BENCH_SIZE=<width>x<height>` sets the window size.

### Keyboard, screen readers, and contrast

AsteruneUI components ship with keyboard navigation, screen reader metadata, and verified contrast. Preserve these invariants when modifying or extending components:

- Focus rings: Never draw custom focus rings; the engine renders one automatically around the focused element. To adjust element styling on focus, read `Pressable`'s `focused` state (`Focused` / `FocusLost`).
- Roving focus and traps: Option lists (radio groups, `Tabs`, `Segmented`, Settings rail) use a roving focus group (`Roving`) where arrow keys move and select. Popovers and `Dialog` sheets use focus traps where `Escape` closes the overlay and restores prior focus.
- Roles and states: Keep accessible roles synchronized with component state (`Checkbox` → `CheckBox` + `AccessibleChecked`, `Select` → `ComboBox` + `AccessibleExpanded`, `Tabs` → `TabList` / `Tab`, `Dialog` named by its title, `IconButton` requires `label`).
- Contrast tokens: Use semantic tokens: `text*` maintains 4.5:1 (7:1 in the `contrast` theme); `accent`, `focus`, `icon`, and `controlEdge` maintain 3:1. Use `controlEdge` for control boundaries and `actionInk` (not raw white) on `action` fills. `contrast_feature.astra` verifies every theme across every accent hue.
- Four edge roles (drawn at full opacity from dedicated tokens):
  - Controls (fields, selects, checkboxes, radios, switches, chips, choice tiles): Use `controlEdge` via `UI.controlEdge({ hovered, focused, invalid, disabled })` (`controlEdgeHover`, `focus`, `danger`, `border`). Mark interactive wells with `UI.Well({ control = true })`. Custom-painted pressables attach `UI.controlStroke(ref)` and call `UI.followControlEdge(ref, state)` from `onState`. Verified by `control_edges_feature.astra`.
  - Raised controls (buttons, active segment or tab, keycaps): Use `buttonEdge`.
  - Floating surfaces (menus, dialogs, tooltips, popups, floating panels): Use `floatEdge`.
  - Hairlines (cards, dividers, display-only wells): Use `border` (`cardEdge` on cards).
- Active visual states:
  - On (toggles, armed tools, active filters, selected chips): Lit from the bottom edge with a brightened border using `UI.on.paint(state, tone)`, `UI.on.decor(tone)` as a child, and `UI.on.ink(tone)` for glyphs. Omit `tone` for the accent color, or pass a specific tone (such as `danger` for recording or a brush color). Use `quiet` to drop the glow on understated active toggles.
  - Chosen (active tab or segmented option): Raised pill using `UI.lit()` over `UI.litColor()`.

See [Accessibility](../guides/accessibility.md) for the underlying engine focus, screen reader, and contrast APIs.

> In engine development builds, bundled Astra scripts and Studio translations load live from the checkout without recompiling (adding, renaming, or removing files still requires rebuilding the owning crate). Distributed builds, and any build with `ASTERUNE_EMBED_SCRIPTS=1`, embed them into the binary.

## Visual regression testing

From the repository root (requires Python with Pillow and a GPU adapter):

```sh
python3 tools/ui-bench/bench.py
python3 tools/ui-bench/bench.py segmented
python3 tools/ui-bench/bench.py --no-render
```

The harness runs the ignored `ui_bench::capture_ui_bench` test, diffs rendered captures against [design references](../../tools/ui-bench/references), and writes comparison images and an HTML report under `target/ui-bench/`. Pass `--no-render` to regenerate the report from existing captures. Inspect rendered images directly alongside numeric diffs; intentional visual departures are documented in the report. See [Development tests](../technical/development-tests.md) for running GPU tests directly.
