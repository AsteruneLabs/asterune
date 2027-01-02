# UI shaders

A UI shader applies a custom WGSL fragment effect to a GUI element. Examples include button shimmers, card glows, dissolve transitions, frosted glass refraction, and particle bursts. The GPU runs the shader for each pixel of the element on every rendered frame.

UI shaders use two objects:

- `GuiShader`: Stores the WGSL source code (`Source`), analogous to `SurfaceShader` for 3D materials.
- `Effect` component: Attached to a GUI element, references a `GuiShader` (`Shader`), and configures its target and uniform parameters.

Multiple GUI elements can share a single `GuiShader` while overriding individual `Effect` parameters.

## Quick start

With `@asterune/ui`, apply a built-in catalog effect in one line:

```luau
local UI = require("@asterune/ui")

UI.Surface({ Size = UDim2.fromOffset(240, 120) }, {
	UI.effect("shimmer"),
})

-- With custom parameters (accepts a catalog name or a GuiShader instance)
UI.effect({ shader = "burst", replay = timesCompleted, color = Color.fromRGB(255, 200, 80) })
```

Use `UI.Effects.names()` to list catalog effect names and `UI.Effects.shader(name)` to retrieve a shared catalog `GuiShader` for manual `Effect` components. Register reusable project effects with `UI.Effects.define(name, recipe)` using `{ source, target, overflow?, duration?, about }`; redefining an existing name updates its shader.

Without `@asterune/ui`, create a `GuiShader` and `Effect` directly in Astra:

```luau
local shader = Instance.new("GuiShader")
shader.Source = [[
fn shade(input: EffectInput) -> vec4<f32> {
    let band = sin(input.uv.x * 20.0 - time() * 4.0) * 0.5 + 0.5;
    return vec4<f32>(mix(input.base.rgb, params.color, band * 0.3), input.base.a);
}
]]
shader.Parent = game:GetService("Shared")

local effect = frame:AddComponent(Effect, { Shader = shader, Color = Color.fromRGB(120, 200, 255) })
game:GetService("Tweens"):Create(effect, TweenInfo.new(0.4), { Intensity = 0 }):Play()
```

In Rust, attach `Effect` like any other UI component:

```rust
Frame::named("Card")
    .with(Corner::radius(12))
    .with(Effect::new(shimmer).intensity(0.6).colors(white, blue, violet))
```

In Studio, add the **Effect** component to a GUI element in the Inspector. Clicking its **Shader** field creates a new `GuiShader` under `Shared/Shaders` and opens it in the editor. Compile errors appear under **Compile status**, and elements with invalid shaders render normally without the effect.

## Writing a shader

Every `GuiShader` defines one entry function:

```wgsl
fn shade(input: EffectInput) -> vec4<f32>
```

Return a non-premultiplied sRGB color (`0.0` to `1.0`) with alpha controlling pixel coverage, matching standard UI colors. You may declare helper functions, constants, and structs, but do not declare bind groups or pipeline entry points; the engine injects all bindings automatically.

### `EffectInput`

| Field | Description |
| --- | --- |
| `uv` | Normalized coordinates (`0` to `1`) across the element box from top-left (extends outside `[0, 1]` inside `Overflow`). |
| `local` | Pixel offset from the element's center before rotation. |
| `size` | Element box size in pixels. |
| `pixel`, `screen_uv` | Fragment screen position in pixels and normalized `[0, 1]` coordinates. |
| `distance` | Signed distance in pixels to the rounded element boundary (negative inside). |
| `radii` | Corner radii in pixels `(top_left, top_right, bottom_right, bottom_left)`. |
| `base` | Unmodified color the element would draw at this pixel (fill, text glyph, image, or layer sample). |
| `color` | Element's own color (background, text, or image tint) and opacity. |
| `pointer` | Pointer offset in pixels from the element's center (`x > 1e5` when outside the window). |
| `hovered`, `pressed`, `focused` | Element interaction state flags. |

### Parameters

The `params` uniform struct exposes the `Effect` component's properties: `progress`, `intensity`, `speed`, `scale`, `seed`, `origin` (normalized `[0, 1]` in the element box), `direction`, `color`, `color2`, and `color3`. Updating or tweening these fields updates the GPU uniform without recompiling the shader.

### Time and animation

| Function | Description |
| --- | --- |
| `time()` | Continuous elapsed seconds scaled by `Speed`, for looping animations. |
| `elapsed()` | Seconds since the element first rendered with the effect (or since `Replay` changed), clamped to `Duration`. |
| `progress()` | `elapsed() / Duration` in `[0, 1]`; when `Duration == 0`, returns `params.progress` for tween-driven effects. |
| `duration()` | The `Effect`'s `Duration` value. |
| `reduced_motion()` | `true` when reduced motion is enabled (player or Studio setting) or when running on a CPU software renderer. |

When **Reduce motion** is active, or on software adapters such as llvmpipe or WARP, `time()` stays at `0` and `elapsed()` jumps to `Duration`, displaying the final settled state immediately without continuous redraws.

The UI renderer redraws on demand. It schedules continuous frames only while a visible shader calls `time()`, or calls `elapsed()` / `progress()` before reaching `Duration`. Shaders reading only `params` incur no idle redraw cost. Studio's Home and setup draw again only the parts of the window that changed, so a shader with a small box costs little while it runs.

A slow background does not need every frame. Declare how many times a second `time()` may move on, and the frames in between cost nothing:

```wgsl
const REDRAW_RATE: f32 = 30.0;
```

In unfocused windows, animated UI shaders throttle to roughly 10 FPS; hidden or minimized windows stop rendering completely.

### Backdrop and layer sampling

| Function | Description |
| --- | --- |
| `sample_behind(screen_uv)` | Sharp sample of content rendered behind the element. |
| `sample_behind_blurred(screen_uv)` | Same content blurred according to `Effect.BehindBlur`. |
| `sample_layer(uv)`, `sample_layer_px(pixel)` | Samples a `Layer` effect's offscreen render target (the element and its descendants). |
| `resolution()` | Viewport resolution in pixels. |

Calling `sample_behind` or `sample_behind_blurred` triggers a screen copy before drawing the element (like a `Backdrop`). Inside a `Layer` effect, backdrop sampling reads what has been drawn inside that layer up to the current element before the outer layer shader runs.

### Built-in WGSL helpers

| Category | Functions / Constants |
| --- | --- |
| Noise | `hash11`, `hash12`, `hash22`, `hash33`, `value_noise`, `simplex`, `fbm(p, octaves)`, `voronoi` (distance, cell ID) |
| Shapes | `sd_circle`, `sd_box`, `sd_rounded_box`, `sd_segment`, `sd_ring`, `smooth_union`, `smooth_subtract`, `smooth_intersect`, `rotate2` |
| Coverage | `fill(distance)` (anti-aliased), `glow(distance, reach)`, `remap(value, low, high)`, `over(top, under)` |
| Color | `luminance`, `srgb_to_linear`, `linear_to_srgb`, `to_oklab`, `from_oklab`, `mix_oklab`, `hsv_to_rgb`, `rgb_to_hsv` |
| Easing | `ease_in`, `ease_out`, `ease_in_out`, `ease_out_expo`, `ease_out_back`, `ease_out_elastic` |
| Particles | `sparkles(p, cell, t, density)`, `confetti(p, t, size)`, `burst(p, origin, t, reach)` (tinted by `color`, `color2`, `color3`) |
| Constants | `PI`, `TAU` |

## Targets

`Effect.Target` selects which part of the element the shader processes and what `input.base` contains:

- Fill: The element's box (background, gradient, and stroke). Renders even when the background is fully transparent so shaders can paint empty frames.
- Text: Each text glyph (`input.base` is the glyph sample; `input.uv` spans the full element box).
- Image: The element's image or icon.
- Layer: Renders the element and all descendants into an offscreen texture first, then shades the composite via `sample_layer`. Use `Layer` for panel dissolves, focus blurs, or chromatic aberration.

`Overflow` (in pixels) expands the shaded quad beyond the element's bounds for `Fill` and `Layer` effects such as outer glows, sparks, or falling confetti.

## Built-in effect catalog

`@asterune/ui` ships the following shared `GuiShader` effects:

| Name | Target | Behavior |
| --- | --- | --- |
| `shimmer` | Fill | Continuously sweeping highlight band |
| `glow` | Fill (`Overflow 24`) | Soft outer halo in `Color` |
| `pulse` | Fill (`Overflow 24`) | Breathing outer halo |
| `aurora` | Fill | Slowly flowing gradient across all three colors |
| `contours` | Fill | Soft three-color gradient under drifting contour lines (`UI.Effects.CONTOURS`) |
| `grain` | Fill | Static film grain |
| `foil` | Fill | Iridescent sheen tilting toward the pointer |
| `spotlight` | Fill | Pointer-tracking radial highlight brightest at the edge |
| `border` | Fill (`Overflow 2`) | Rotating three-color edge ring |
| `sparkle` | Fill | Twinkling star particles |
| `glass` | Fill | Refracting glass over backdrop with a bright rim |
| `ripple` | Fill, `0.6 s` | Expanding ring originating at `Origin` |
| `confetti` | Fill, `2.5 s` | Falling confetti across the element |
| `burst` | Fill (`Overflow 120`), `1.6 s` | Sparks radiating from `Origin` |
| `dissolve` | Layer, `0.9 s` | Noise dissolve reveal with a glowing edge |
| `wipe` | Layer, `0.6 s` | Directional reveal along `Direction` |
| `pixelate` | Layer, `0.7 s` | Resolves from coarse pixels to sharp |
| `focus` | Layer, `0.6 s` | Sharpens from a blur into focus |
| `chromatic` | Layer | Splits RGB channels along `Direction` |

Timed effects play once when the element first renders; increment or change `Replay` (`replay = count` in `UI.effect`) to trigger them again. Set `Duration = 0` to drive playback manually through `Progress` (for example, from a tween or scroll offset).

## Performance and limits

- **Pipeline compilation and batching**: Each `GuiShader` compiles its own GPU pipeline off the main frame thread as soon as `Source` is assigned (updating **Compile status** immediately). Elements drawn while compilation is in flight or failed fall back to normal rendering, and timed clocks start once the pipeline is ready. Pre-create shaders early (for example, via `UI.Effects.shader(name)`) to avoid fallback frames on first appearance. Draw calls break batching when the active shader changes, so sharing one `GuiShader` across many elements stays efficient.
- **Layer limit**: Each `Layer` effect renders its subtree in a dedicated render pass. Up to **256** layer effects render per frame; additional layers render plainly.
- **Backdrop limit**: Up to **8** backdrop copies are captured per frame (shared across `Backdrop` components and `sample_behind*` shaders); subsequent elements reuse the eighth copy. Each capture copies and blurs the full screen.
- **Effect count**: Up to **4,096** effects per frame.
- **Rotation coordinates**: For rotated elements, a `Layer` effect renders into screen-aligned rotated bounds, so `input.local` is screen-aligned for `Layer` effects and pre-rotation local space for `Fill`, `Text`, and `Image` effects.
- **Text and Image bounds**: `input.uv` and `input.local` span the element's full box across all glyphs, and `Text`/`Image` targets clip to their glyph or image geometry. To render an outer glow or drop shadow around text, attach a `Layer` effect with `Overflow` to the label and sample neighbors via `sample_layer_px`.
