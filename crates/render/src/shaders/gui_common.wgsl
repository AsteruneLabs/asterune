struct ViewportUniform {
    size: vec2<f32>,
    origin: vec2<f32>,
    screen: vec2<f32>,
    pointer: vec2<f32>,
    clock: vec4<f32>,
    text_gamma: vec4<f32>,
    // x: 1 to draw text as the system does, y: contrast.
    text_tone: vec4<f32>,
};

struct VertexInput {
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) screen_rect: vec4<f32>,
    @location(4) uv_rect: vec4<f32>,
    @location(5) rotation: vec4<f32>,
    @location(6) radii: vec4<f32>,
    @location(7) stroke_color: vec4<f32>,
    @location(8) shape: vec4<f32>,
    @location(9) effect: vec4<f32>,
    @location(10) paint_transform: vec4<f32>,
    @location(11) slots: vec4<f32>,
    @location(12) moved: vec4<f32>,
    @location(13) moved_offset: vec4<f32>,
    @location(14) effect_row: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv_local: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) extents_unit: vec4<f32>,
    @location(3) radii: vec4<f32>,
    @location(4) stroke_color: vec4<f32>,
    @location(5) @interpolate(flat) shape: vec4<f32>,
    @location(6) @interpolate(flat) effect: vec4<f32>,
    @location(7) @interpolate(flat) slots: vec4<f32>,
};

@group(0) @binding(0)
var t_diffuse: texture_2d<f32>;
@group(0) @binding(1)
var s_diffuse: sampler;
@group(0) @binding(2)
var t_ramps: texture_2d<f32>;
@group(0) @binding(3)
var s_ramps: sampler;
@group(0) @binding(4)
var t_scenes: texture_2d<f32>;
@group(0) @binding(5)
var s_scenes: sampler;

@group(0) @binding(6)
var t_images: texture_2d_array<f32>;
@group(0) @binding(7)
var s_images: sampler;
@group(0) @binding(8)
var s_images_pixel: sampler;
@group(0) @binding(9)
var t_backdrop: texture_2d<f32>;
@group(1) @binding(0)
var<uniform> viewport: ViewportUniform;

struct Paint {
    sweep: vec4<f32>,
    shape: vec4<f32>,
};

struct Clip {
    bounds: vec4<f32>,
    radii: vec4<f32>,
    rotation: vec4<f32>,
    back: vec4<f32>,
    back_offset: vec4<f32>,
};

fn affine(linear: vec4<f32>, offset: vec2<f32>, point: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(
        linear.x * point.x + linear.y * point.y,
        linear.z * point.x + linear.w * point.y,
    ) + offset;
}

struct PaintTable {
    entries: array<Paint>,
};

struct ClipTable {
    entries: array<Clip>,
};

struct PointTable {
    entries: array<vec4<f32>>,
};

@group(2) @binding(0)
var<storage, read> paints: PaintTable;
@group(2) @binding(1)
var<storage, read> clips: ClipTable;
@group(2) @binding(2)
var<storage, read> points: PointTable;

const MODE_SHAPE: u32 = 0u;
const MODE_GLYPH: u32 = 1u;
const MODE_SHADOW: u32 = 2u;
const MODE_INNER_SHADOW: u32 = 3u;
const MODE_SCENE: u32 = 4u;
const MODE_IMAGE: u32 = 5u;
const MODE_BACKDROP: u32 = 6u;
const MODE_PATH: u32 = 7u;
const MODE_PATH_FILL: u32 = 8u;

const PATH_TIE: f32 = 1e-4;
const PATH_FILL_EDGES: u32 = 2048u;

const PAINT_SOLID: f32 = -1.0;
const PAINT_LINEAR: f32 = 0.0;
const PAINT_RADIAL: f32 = 1.0;
const PAINT_ANGULAR: f32 = 2.0;

const TAU: f32 = 6.283185307179586;

const RAMP_TEXELS: f32 = 1024.0;

const TEXT_INK_GAMMA: f32 = 0.90;
const TEXT_INK_FULL_PX: f32 = 14.0;
const TEXT_INK_NONE_PX: f32 = 32.0;

// From dwrite_helpers.hlsl in Windows Terminal (MIT, Copyright (c) Microsoft Corporation).
fn system_text_coverage(coverage: f32, ink: vec3<f32>) -> f32 {
    let lightness = dot(ink, vec3<f32>(0.30, 0.59, 0.11));
    let contrast = viewport.text_tone.y * saturate(4.0 * (0.75 - lightness));
    let a = coverage * (contrast + 1.0) / (coverage * contrast + 1.0);
    let intensity = dot(ink, vec3<f32>(0.25, 0.5, 0.25));
    let g = viewport.text_gamma;
    return a + a * (1.0 - a) * ((g.x * intensity + g.y) * a + (g.z * intensity + g.w));
}

fn text_coverage(coverage: f32, text_px: f32, ink: vec3<f32>) -> f32 {
    if (text_px <= 0.0) {
        return coverage;
    }
    if (viewport.text_tone.x > 0.5) {
        return system_text_coverage(coverage, ink);
    }
    let luma = dot(ink, vec3<f32>(0.2126, 0.7152, 0.0722));
    let polarity = smoothstep(0.35, 0.75, luma);
    let smallness = 1.0 - smoothstep(TEXT_INK_FULL_PX, TEXT_INK_NONE_PX, text_px);
    return pow(coverage, mix(1.0, TEXT_INK_GAMMA, polarity * smallness));
}

fn screen_px(fragment: vec2<f32>) -> vec2<f32> {
    return fragment + viewport.origin;
}

fn gui_upright(input: VertexInput) -> vec2<f32> {
    let pad = input.shape.w;
    let padded_origin = input.screen_rect.xy - vec2<f32>(pad, pad);
    let padded_size = input.screen_rect.zw + vec2<f32>(pad, pad) * 2.0;
    return padded_origin + input.position * padded_size;
}

fn gui_vertex(input: VertexInput) -> VertexOutput {
    let pad = input.shape.w;
    let padded_size = input.screen_rect.zw + vec2<f32>(pad, pad) * 2.0;

    let upright = gui_upright(input);
    let offset = upright - input.rotation.zw;
    let turned = vec2<f32>(
        offset.x * input.rotation.x - offset.y * input.rotation.y,
        offset.x * input.rotation.y + offset.y * input.rotation.x,
    ) + input.rotation.zw;
    let rotated = affine(input.moved, input.moved_offset.xy, turned);

    var output: VertexOutput;
    output.position = vec4<f32>(
        (rotated.x - viewport.origin.x) / viewport.size.x * 2.0 - 1.0,
        1.0 - (rotated.y - viewport.origin.y) / viewport.size.y * 2.0,
        0.0,
        1.0,
    );
    let uv = input.uv_rect.xy + input.uv * input.uv_rect.zw;
    let local = (input.position - vec2<f32>(0.5, 0.5)) * padded_size;
    output.uv_local = vec4<f32>(uv, local);
    output.color = input.color;
    let half_extents = input.screen_rect.zw * 0.5;
    let unit = local / max(input.screen_rect.zw, vec2<f32>(1e-4, 1e-4)) + vec2<f32>(0.5, 0.5);
    let painted = unit * input.paint_transform.xy + input.paint_transform.zw;
    output.extents_unit = vec4<f32>(half_extents, painted);
    output.radii = input.radii;
    output.stroke_color = input.stroke_color;
    output.shape = input.shape;
    output.effect = input.effect;
    output.slots = input.slots;
    return output;
}

fn rounded_box_sdf(point: vec2<f32>, half_extents: vec2<f32>, radii: vec4<f32>) -> f32 {
    let pair = select(radii.wz, radii.xy, point.y < 0.0);
    var radius = select(pair.x, pair.y, point.x > 0.0);
    radius = clamp(radius, 0.0, min(half_extents.x, half_extents.y));
    let q = abs(point) - half_extents + vec2<f32>(radius, radius);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;
}

fn paint_gradient_t(kind: f32, paint: vec4<f32>, shape: vec4<f32>, unit: vec2<f32>) -> f32 {
    if (kind < PAINT_RADIAL) {
        let direction = normalize(paint.zw + vec2<f32>(1e-6, 0.0));
        let extent = abs(direction.x) + abs(direction.y);
        return dot(unit - vec2<f32>(0.5, 0.5), direction) / extent + 0.5;
    }
    if (kind < PAINT_ANGULAR) {
        let delta = (unit - shape.xy) * vec2<f32>(1.0, shape.w);
        return length(delta) / max(shape.z, 1e-4);
    }
    let delta = unit - shape.xy;
    return fract(atan2(delta.y, delta.x) / TAU - shape.z + 1.0);
}

fn resolve_paint(slot: f32, base: vec4<f32>, unit: vec2<f32>) -> vec4<f32> {
    let row = i32(slot + 0.5);
    if (row <= 0) {
        return base;
    }
    let paint = paints.entries[row].sweep;
    let shape = paints.entries[row].shape;
    let kind = paint.x;
    let t = clamp(paint_gradient_t(kind, paint, shape, unit), 0.0, 1.0);
    let u = (0.5 + t * (RAMP_TEXELS - 1.0)) / RAMP_TEXELS;
    let ramp = textureSampleLevel(t_ramps, s_ramps, vec2<f32>(u, paint.y), 0.0);
    return vec4<f32>(ramp.rgb * base.rgb, ramp.a * base.a);
}

fn outline_position(point: vec2<f32>, half_extents: vec2<f32>, radii: vec4<f32>) -> vec2<f32> {
    let radius = clamp(
        max(max(radii.x, radii.y), max(radii.z, radii.w)),
        0.0,
        min(half_extents.x, half_extents.y),
    );
    let inner = half_extents - vec2<f32>(radius, radius);
    let arc = radius * 1.5707963267948966;
    let top = inner.x;
    let side = inner.y * 2.0;
    let across = inner.x * 2.0;
    let length = (across + side) * 2.0 + arc * 4.0;
    let nearest = clamp(point, -inner, inner);
    let away = point - nearest;
    var along = 0.0;
    if (abs(away.x) > 0.0 && abs(away.y) > 0.0) {
        let angle = atan2(abs(away.y), abs(away.x)) / 1.5707963267948966;
        if (away.x > 0.0 && away.y < 0.0) {
            along = top + arc * (1.0 - angle);
        } else if (away.x > 0.0) {
            along = top + arc + side + arc * angle;
        } else if (away.y > 0.0) {
            along = top + arc * 2.0 + side + across + arc * (1.0 - angle);
        } else {
            along = top + arc * 3.0 + side * 2.0 + across + arc * angle;
        }
    } else {
        let gaps = half_extents - abs(point);
        if (gaps.y <= gaps.x) {
            if (point.y < 0.0) {
                along = select(length + point.x, point.x, point.x >= 0.0);
            } else {
                along = top + arc * 2.0 + side + (inner.x - point.x);
            }
        } else if (point.x > 0.0) {
            along = top + arc + (point.y + inner.y);
        } else {
            along = top + arc * 3.0 + side + across + (inner.y - point.y);
        }
    }
    return vec2<f32>(along, length);
}

fn dash_coverage(along: f32, length: f32, dash: f32, gap: f32) -> f32 {
    let period = max(dash + gap, 1.0);
    let count = max(round(length / period), 1.0);
    let scale = length / (count * period);
    let at = fract(along / (period * scale)) * period * scale;
    let on = dash * scale;
    let inside = select(-min(at - on, period * scale - at), min(at, on - at), at <= on);
    return clamp(inside + 0.5, 0.0, 1.0);
}

fn over(src: vec4<f32>, dst: vec4<f32>) -> vec4<f32> {
    let alpha = src.a + dst.a * (1.0 - src.a);
    if (alpha <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let rgb = (src.rgb * src.a + dst.rgb * dst.a * (1.0 - src.a)) / alpha;
    return vec4<f32>(rgb, alpha);
}

fn coverage(distance: f32) -> f32 {
    return clamp(0.5 - distance, 0.0, 1.0);
}

fn rounded_mask(input: VertexOutput, local: vec2<f32>, half_extents: vec2<f32>) -> f32 {
    if (all(input.radii <= vec4<f32>(0.0))) {
        return 1.0;
    }
    return coverage(rounded_box_sdf(local, half_extents, input.radii));
}

fn ancestor_clip(input: VertexOutput) -> f32 {
    let row = i32(input.slots.z + 0.5);
    if (row <= 0) {
        return 1.0;
    }
    let clip = clips.entries[row];
    let turn = clip.rotation;
    let offset = affine(clip.back, clip.back_offset.xy, screen_px(input.position.xy)) - turn.zw;
    let local = turn.zw + vec2<f32>(
        offset.x * turn.x + offset.y * turn.y,
        -offset.x * turn.y + offset.y * turn.x,
    );
    return coverage(rounded_box_sdf(local - clip.bounds.xy, clip.bounds.zw, clip.radii));
}

fn path_piece(p: vec2<f32>, index: u32) -> vec2<f32> {
    let a = points.entries[index];
    let b = points.entries[index + 1u];
    let ab = b.xy - a.xy;
    let span = max(dot(ab, ab), 1e-8);
    let h = clamp(dot(p - a.xy, ab) / span, 0.0, 1.0);
    return vec2<f32>(length(p - a.xy - ab * h), mix(a.z, b.z, h));
}

fn path_ramp(slot: f32, base: vec4<f32>, t: f32) -> vec4<f32> {
    let row = i32(slot + 0.5);
    if (row <= 0) {
        return base;
    }
    let ramp_row = paints.entries[row].sweep.y;
    let u = (0.5 + clamp(t, 0.0, 1.0) * (RAMP_TEXELS - 1.0)) / RAMP_TEXELS;
    let ramp = textureSampleLevel(t_ramps, s_ramps, vec2<f32>(u, ramp_row), 0.0);
    return vec4<f32>(ramp.rgb * base.rgb, ramp.a * base.a);
}

fn path_stroke(input: VertexOutput) -> vec4<f32> {
    let p = screen_px(input.position.xy);
    let first = u32(input.radii.x + 0.5);
    let pieces = i32(input.radii.y + 0.5);
    let total = max(input.radii.z, 1e-4);
    let closed = input.radii.w > 0.5;
    let me = i32(u32(input.uv_local.x + 0.5) - first);
    let own = path_piece(p, first + u32(me));
    let window = i32(input.effect.w + 0.5);
    for (var offset = -window; offset <= window; offset += 1) {
        if (offset == 0) {
            continue;
        }
        var other = me + offset;
        if (closed) {
            other = (other % pieces + pieces) % pieces;
        } else if (other < 0 || other >= pieces) {
            continue;
        }
        if (other == me) {
            continue;
        }
        let distance = path_piece(p, first + u32(other)).x;
        if (distance < own.x - PATH_TIE || (distance <= own.x + PATH_TIE && other < me)) {
            discard;
        }
    }

    let thickness = input.shape.y;
    let half = max(thickness, 1.0) * 0.5;
    var across = own.x;
    let dash = input.effect.x;
    if (dash > 0.0) {
        let period = max(dash + input.effect.y, 1e-3);
        let at = own.y - floor(own.y / period) * period;
        let off = select(min(at - dash, period - at), 0.0, at <= dash);
        across = length(vec2<f32>(off, own.x));
    }
    let paint = path_ramp(input.slots.x, input.color, own.y / total);
    var result = vec4<f32>(0.0);
    let glow = input.effect.z;
    if (glow > 0.0 && input.stroke_color.a > 0.0) {
        let x = clamp((across - half) / glow, 0.0, 1.0);
        let falloff = (1.0 - x) * (1.0 - x);
        let ramp_alpha = paint.a / max(input.color.a, 1e-4);
        result = vec4<f32>(paint.rgb, input.stroke_color.a * falloff * ramp_alpha);
    }
    if (thickness > 0.0) {
        let ink = clamp(half - across + 0.5, 0.0, 1.0) * min(thickness, 1.0);
        result = over(vec4<f32>(paint.rgb, paint.a * ink), result);
    }
    if (result.a <= 0.0) {
        discard;
    }
    return vec4<f32>(result.rgb, result.a * ancestor_clip(input));
}

fn path_fill(input: VertexOutput) -> vec4<f32> {
    let p = screen_px(input.position.xy);
    let first = u32(input.radii.x + 0.5);
    let edges = min(u32(input.radii.y + 0.5), PATH_FILL_EDGES);
    var winding = 0;
    var nearest = 1e9;
    for (var edge = 0u; edge < edges; edge += 1u) {
        let a = points.entries[first + edge].xy;
        let b = points.entries[first + edge + 1u].xy;
        let ab = b - a;
        let h = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-8), 0.0, 1.0);
        nearest = min(nearest, length(p - a - ab * h));
        let side = ab.x * (p.y - a.y) - ab.y * (p.x - a.x);
        if (a.y <= p.y) {
            if (b.y > p.y && side > 0.0) {
                winding += 1;
            }
        } else if (b.y <= p.y && side < 0.0) {
            winding -= 1;
        }
    }
    let signed = select(nearest, -nearest, winding != 0);
    let alpha = clamp(0.5 - signed, 0.0, 1.0) * input.color.a;
    if (alpha <= 0.0) {
        discard;
    }
    return vec4<f32>(input.color.rgb, alpha * ancestor_clip(input));
}

fn builtin_color(input: VertexOutput) -> vec4<f32> {
    let mode = u32(input.shape.x + 0.5);
    let uv = input.uv_local.xy;
    let local = input.uv_local.zw;
    let half_extents = input.extents_unit.xy;
    let unit = input.extents_unit.zw;

    if (mode == MODE_GLYPH) {
        let paint = resolve_paint(input.slots.x, input.color, unit);
        let mask = text_coverage(
            textureSample(t_diffuse, s_diffuse, uv).r,
            input.effect.x,
            paint.rgb,
        );
        return vec4<f32>(
            paint.rgb,
            paint.a * mask * rounded_mask(input, local, half_extents),
        );
    }

    if (mode == MODE_IMAGE) {
        let image_word = u32(input.slots.w + 0.5);
        let page = i32(image_word >> 1u);
        var picture: vec4<f32>;
        if ((image_word & 1u) != 0u) {
            picture = textureSampleLevel(t_images, s_images_pixel, uv, page, 0.0);
        } else {
            picture = textureSampleLevel(t_images, s_images, uv, page, 0.0);
        }
        return vec4<f32>(
            picture.rgb * input.color.rgb,
            picture.a * input.color.a * rounded_mask(input, local, half_extents),
        );
    }

    if (mode == MODE_BACKDROP) {
        let screen_uv = screen_px(input.position.xy) / viewport.screen;
        let behind = textureSampleLevel(t_backdrop, s_scenes, screen_uv, 0.0).rgb;
        let grey = vec3<f32>(dot(behind, vec3<f32>(0.2126, 0.7152, 0.0722)));
        let pixel = screen_px(input.position.xy);
        let noise = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
        let tinted = clamp(
            mix(grey, behind, input.effect.x) + vec3<f32>(noise / 255.0),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        return vec4<f32>(
            tinted,
            input.color.a * rounded_mask(input, local, half_extents),
        );
    }

    if (mode == MODE_SCENE) {
        let scene = textureSample(t_scenes, s_scenes, uv);
        return vec4<f32>(
            scene.rgb * input.color.rgb,
            scene.a * input.color.a * rounded_mask(input, local, half_extents),
        );
    }

    let distance = rounded_box_sdf(local, half_extents, input.radii);

    if (mode == MODE_SHADOW || mode == MODE_INNER_SHADOW) {
        let blur = max(input.effect.x, 0.5);
        let spread = input.effect.y;
        let shifted = rounded_box_sdf(local - input.effect.zw, half_extents, input.radii);
        if (mode == MODE_SHADOW) {
            let falloff = 1.0 - smoothstep(-blur, blur, shifted - spread);
            return vec4<f32>(input.color.rgb, input.color.a * falloff);
        }
        let falloff = smoothstep(-blur, blur, shifted + spread);
        return vec4<f32>(
            input.color.rgb,
            input.color.a * falloff * coverage(distance),
        );
    }

    let thickness = input.shape.y;
    let stroke_center = input.shape.z;
    let stroke_inner = stroke_center - thickness * 0.5;
    let past = abs(local) - half_extents;
    let edge = select(distance, max(past.x, past.y), input.effect.z > 0.0);

    var stroke_paint = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (thickness > 0.0) {
        stroke_paint = resolve_paint(input.slots.y, input.stroke_color, unit);
    }
    let cuts_fill = f32(thickness > 0.0) * step(0.999, stroke_paint.a) * f32(input.effect.x <= 0.0);
    let fill_alpha = coverage(edge - min(stroke_inner, 0.0) * cuts_fill);
    var result = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    if (fill_alpha > 0.0) {
        let fill = resolve_paint(input.slots.x, input.color, unit);
        result = vec4<f32>(fill.rgb, fill.a * fill_alpha);
    }

    if (thickness > 0.0) {
        var stroke_alpha = coverage(abs(edge - stroke_center) - thickness * 0.5);
        if (input.effect.x > 0.0 && stroke_alpha > 0.0) {
            let outline = outline_position(local, half_extents, input.radii);
            stroke_alpha *= dash_coverage(outline.x, outline.y, input.effect.x, input.effect.y);
        }
        if (stroke_alpha > 0.0) {
            result = over(vec4<f32>(stroke_paint.rgb, stroke_paint.a * stroke_alpha), result);
        }
    }

    return result;
}
