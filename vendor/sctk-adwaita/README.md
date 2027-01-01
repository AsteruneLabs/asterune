# sctk-adwaita (Asterune fork)

Asterune uses a fork of [`sctk-adwaita`](https://github.com/PolyMeilex/sctk-adwaita) 0.10.1 for client-side Wayland window frames. The workspace selects it through `[patch.crates-io]`. See `LICENSE` for the MIT license.

## Wayland window decorations

`winit` draws the frame when a compositor declines server-side decoration. GNOME’s Mutter does not advertise an `xdg-decoration` manager, so clients draw their own title bars. Disabling `wayland-csd-adwaita` selects the SCTK fallback frame.

The fork retains the upstream crate name and uses the game UI tokens for window decorations. Matching Adwaita previously required extracting palettes from `libadwaita-1.so.0` after GNOME updates. Even then, header colors, corner radii (10 px versus 15 px), and button spacing (off by a third) differed.

## Local changes

The frame uses the [in-game interface](../../docs/guides/core-ui.md) tokens from `engine/assets/scripts/ui/Tokens.astra` and `assets/scripts/core/CoreScripts/TopbarController/TopbarLayout.astra`.

### Colors and dimensions

`theme.rs` increases the header height from 37 to 38 px to match `TopbarLayout.HEIGHT`. The corner radius increases from 15 to 16 px (`radius.sheet`), including the shadow arc. The dark header uses `color.surface` when active and `color.canvas` in the background. The light palette reads the same ramp from the opposite end.

| Element | Token |
| --- | --- |
| Window controls | White overlay from the `subtle` variant at `state.rest` and `state.hover` |
| Glyphs | `color.icon` |
| Outer border | `color.border` |
| Title | `color.text` |

In `buttons.rs`, 28 px squares (`size.sm`) with 8 px corners (`radius.soft`) replace 22 px circles. Buttons sit 4 px apart (`space.xs`) and 8 px from the window edge (`space.sm`), the minimum clearance for a 16 px corner. Glyphs use a 16-unit box (`size.iconSmall`) and a 1.75-unit stroke with round caps and joins.

### Title layout

`title.rs` and `title/ab_glyph_renderer.rs` use `title_room` in `lib.rs` to fit the title between buttons and truncate it with an ellipsis. The `crossfont` and `dumb` renderers still clip at the boundary, potentially cutting through a glyph. The desktop supplies the font via `org.gnome.desktop.interface font-name` (Adwaita Sans on stock GNOME 50).

### Frame tests

`paint_tests.rs` renders the header using the same path as `redraw_inner`. Tests check token colors, the rounded-square shape and 28 px size of controls, and clearance from the window corners. Run `SCTK_ADWAITA_FRAME_DUMP=<dir> cargo test -p sctk-adwaita` to save each state as a PNG.

Rust cannot import the Astra token table directly. Keep the hexadecimal values in `theme.rs` and `paint_tests.rs` synchronized with `Tokens.astra`. The `header_bar_matches_token_ramp` test checks the header colors against the expected palette so they match the top bar 18 px below.

### Studio window frame

Studio draws its own title bar. Call `bare::set_style` before creating the window to enable the frame in `bare.rs` for an undecorated `winit` window. Without a style, `winit` hides the frame. With a style, `lib.rs` forwards every `DecorationsFrame` call to it.

Four subsurfaces below the window provide exterior resize handles and a Gaussian shadow. `ShadowLook::BREEZE` and `ShadowLook::ADWAITA` match desktop screenshots. The window is opaque except at the corners. `bare::rounded()` distinguishes floating windows with rounded corners from maximized, fullscreen, and tiled windows.

## Updating

Compare the new upstream release with this tree and reapply the local changes above. Keep upstream shadow fitting, pointer handling, and subsurface management when updating the palette, dimensions, and button shapes.
