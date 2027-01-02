const EFFECT_ROWS: u32 = 12u;

const TARGET_FILL: u32 = 0u;
const TARGET_TEXT: u32 = 1u;
const TARGET_IMAGE: u32 = 2u;
const TARGET_LAYER: u32 = 3u;

const STATE_HOVERED: u32 = 1u;
const STATE_PRESSED: u32 = 2u;
const STATE_FOCUSED: u32 = 4u;

const PI: f32 = 3.141592653589793;
const CLOCK_PERIOD: f32 = 65536.0;

struct EffectTable {
    rows: array<vec4<f32>>,
};

@group(2) @binding(3)
var<storage, read> effect_table: EffectTable;

@group(0) @binding(10)
var t_behind: texture_2d<f32>;

@group(3) @binding(0)
var t_layer: texture_2d<f32>;

struct EffectParams {
    progress: f32,
    intensity: f32,
    speed: f32,
    scale: f32,
    seed: f32,
    origin: vec2<f32>,
    direction: vec2<f32>,
    color: vec3<f32>,
    color2: vec3<f32>,
    color3: vec3<f32>,
};

struct EffectInput {
    uv: vec2<f32>,
    local: vec2<f32>,
    size: vec2<f32>,
    pixel: vec2<f32>,
    screen_uv: vec2<f32>,
    distance: f32,
    radii: vec4<f32>,
    base: vec4<f32>,
    color: vec4<f32>,
    pointer: vec2<f32>,
    hovered: bool,
    pressed: bool,
    focused: bool,
};

var<private> params: EffectParams;
var<private> effect_row: u32;

fn effect_rows(index: u32) -> vec4<f32> {
    return effect_table.rows[effect_row + index];
}

fn reduced_motion() -> bool {
    return viewport.clock.y > 0.5;
}

fn time() -> f32 {
    if (reduced_motion()) {
        return 0.0;
    }
    var now = viewport.clock.x;
    if (REDRAW_RATE > 0.0) {
        now = floor(now * REDRAW_RATE) / REDRAW_RATE;
    }
    return now * params.speed;
}

fn duration() -> f32 {
    return effect_rows(3u).y;
}

fn elapsed() -> f32 {
    let length = duration();
    if (reduced_motion()) {
        return length;
    }
    var since = viewport.clock.x - effect_rows(3u).x;
    if (since < -CLOCK_PERIOD * 0.5) {
        since += CLOCK_PERIOD;
    }
    since = max(since, 0.0);
    if (length > 0.0) {
        return min(since, length);
    }
    return since;
}

fn progress() -> f32 {
    let length = duration();
    if (length <= 0.0) {
        return clamp(params.progress, 0.0, 1.0);
    }
    return clamp(elapsed() / length, 0.0, 1.0);
}

fn resolution() -> vec2<f32> {
    return viewport.screen;
}

fn sample_behind(screen_uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t_behind, s_scenes, screen_uv, 0.0);
}

fn sample_behind_blurred(screen_uv: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(textureSampleLevel(t_backdrop, s_scenes, screen_uv, 0.0).rgb, 1.0);
}

fn sample_layer_px(pixel: vec2<f32>) -> vec4<f32> {
    let layer = effect_rows(10u);
    let uv = (pixel - layer.xy) / max(layer.zw, vec2<f32>(1.0));
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return vec4<f32>(0.0);
    }
    let held = textureSampleLevel(t_layer, s_scenes, uv, 0.0);
    if (held.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(held.rgb / held.a, held.a);
}

fn sample_layer(uv: vec2<f32>) -> vec4<f32> {
    let rect = effect_rows(0u);
    return sample_layer_px(rect.xy + uv * rect.zw);
}

fn hash11(p: f32) -> f32 {
    var x = fract(p * 0.1031);
    x *= x + 33.33;
    x *= x + x;
    return fract(x);
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn hash33(p: vec3<f32>) -> vec3<f32> {
    var p3 = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yxz + 33.33);
    return fract((p3.xxy + p3.yxx) * p3.zyx);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash12(cell);
    let b = hash12(cell + vec2<f32>(1.0, 0.0));
    let c = hash12(cell + vec2<f32>(0.0, 1.0));
    let d = hash12(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn simplex(p: vec2<f32>) -> f32 {
    let k1 = 0.366025404;
    let k2 = 0.211324865;
    let i = floor(p + (p.x + p.y) * k1);
    let a = p - i + (i.x + i.y) * k2;
    let o = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), a.x > a.y);
    let b = a - o + k2;
    let c = a - 1.0 + 2.0 * k2;
    let h = max(vec3<f32>(0.5) - vec3<f32>(dot(a, a), dot(b, b), dot(c, c)), vec3<f32>(0.0));
    let g0 = hash22(i) * 2.0 - 1.0;
    let g1 = hash22(i + o) * 2.0 - 1.0;
    let g2 = hash22(i + 1.0) * 2.0 - 1.0;
    let n = h * h * h * h * vec3<f32>(dot(a, g0), dot(b, g1), dot(c, g2));
    return dot(n, vec3<f32>(70.0));
}

fn fbm(p: vec2<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var amplitude = 0.5;
    var at = p;
    for (var octave = 0; octave < clamp(octaves, 1, 8); octave += 1) {
        sum += amplitude * simplex(at);
        at = at * 2.03 + vec2<f32>(17.0, 9.0);
        amplitude *= 0.5;
    }
    return sum;
}

fn voronoi(p: vec2<f32>) -> vec3<f32> {
    let cell = floor(p);
    let f = fract(p);
    var nearest = 8.0;
    var second = 8.0;
    var id = 0.0;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let offset = vec2<f32>(f32(x), f32(y));
            let point = offset + hash22(cell + offset);
            let d = length(point - f);
            if (d < nearest) {
                second = nearest;
                nearest = d;
                id = hash12(cell + offset);
            } else if (d < second) {
                second = d;
            }
        }
    }
    return vec3<f32>(nearest, id, second - nearest);
}

fn rotate2(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn sd_circle(p: vec2<f32>, radius: f32) -> f32 {
    return length(p) - radius;
}

fn sd_box(p: vec2<f32>, half_size: vec2<f32>) -> f32 {
    let q = abs(p) - half_size;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    return sd_box(p, half_size - vec2<f32>(radius)) - radius;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-8), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_ring(p: vec2<f32>, radius: f32, thickness: f32) -> f32 {
    return abs(length(p) - radius) - thickness * 0.5;
}

fn smooth_union(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / max(k, 1e-4), 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

fn smooth_subtract(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 - 0.5 * (a + b) / max(k, 1e-4), 0.0, 1.0);
    return mix(a, -b, h) + k * h * (1.0 - h);
}

fn smooth_intersect(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 - 0.5 * (b - a) / max(k, 1e-4), 0.0, 1.0);
    return mix(b, a, h) + k * h * (1.0 - h);
}

fn fill(distance: f32) -> f32 {
    return clamp(0.5 - distance, 0.0, 1.0);
}

fn glow(distance: f32, reach: f32) -> f32 {
    let x = max(distance, 0.0) / max(reach, 1e-3);
    return exp(-x * x * 3.0);
}

fn remap(value: f32, low: f32, high: f32) -> f32 {
    return clamp((value - low) / (high - low), 0.0, 1.0);
}

fn luminance(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    let low = x * 12.92;
    let high = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, x <= vec3<f32>(0.0031308));
}

fn to_oklab(rgb: vec3<f32>) -> vec3<f32> {
    let c = srgb_to_linear(rgb);
    let l = 0.4122214708 * c.r + 0.5363325363 * c.g + 0.0514459929 * c.b;
    let m = 0.2119034982 * c.r + 0.6806995451 * c.g + 0.1073969566 * c.b;
    let s = 0.0883024619 * c.r + 0.2817188376 * c.g + 0.6299787005 * c.b;
    let lms = pow(max(vec3<f32>(l, m, s), vec3<f32>(0.0)), vec3<f32>(1.0 / 3.0));
    return vec3<f32>(
        0.2104542553 * lms.x + 0.7936177850 * lms.y - 0.0040720468 * lms.z,
        1.9779984951 * lms.x - 2.4285922050 * lms.y + 0.4505937099 * lms.z,
        0.0259040371 * lms.x + 0.7827717662 * lms.y - 0.8086757660 * lms.z,
    );
}

fn from_oklab(lab: vec3<f32>) -> vec3<f32> {
    let l = lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z;
    let m = lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z;
    let s = lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z;
    let lms = vec3<f32>(l * l * l, m * m * m, s * s * s);
    let c = vec3<f32>(
        4.0767416621 * lms.x - 3.3077115913 * lms.y + 0.2309699292 * lms.z,
        -1.2684380046 * lms.x + 2.6097574011 * lms.y - 0.3413193965 * lms.z,
        -0.0041960863 * lms.x - 0.7034186147 * lms.y + 1.7076147010 * lms.z,
    );
    return clamp(linear_to_srgb(c), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn mix_oklab(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    return from_oklab(mix(to_oklab(a), to_oklab(b), t));
}

fn hsv_to_rgb(hsv: vec3<f32>) -> vec3<f32> {
    let k = vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0);
    let p = abs(fract(vec3<f32>(hsv.x) + k) * 6.0 - vec3<f32>(3.0));
    return hsv.z * mix(vec3<f32>(1.0), clamp(p - vec3<f32>(1.0), vec3<f32>(0.0), vec3<f32>(1.0)), hsv.y);
}

fn rgb_to_hsv(rgb: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    let p = select(vec4<f32>(rgb.gb, k.xy), vec4<f32>(rgb.bg, k.wz), rgb.g < rgb.b);
    let q = select(vec4<f32>(rgb.r, p.yzx), vec4<f32>(p.xyw, rgb.r), rgb.r < p.x);
    let d = q.x - min(q.w, q.y);
    let e = 1e-10;
    return vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

fn ease_in(t: f32) -> f32 {
    let x = clamp(t, 0.0, 1.0);
    return x * x * x;
}

fn ease_out(t: f32) -> f32 {
    let x = 1.0 - clamp(t, 0.0, 1.0);
    return 1.0 - x * x * x;
}

fn ease_in_out(t: f32) -> f32 {
    let x = clamp(t, 0.0, 1.0);
    return select(1.0 - pow(-2.0 * x + 2.0, 3.0) * 0.5, 4.0 * x * x * x, x < 0.5);
}

fn ease_out_expo(t: f32) -> f32 {
    let x = clamp(t, 0.0, 1.0);
    return select(1.0 - pow(2.0, -10.0 * x), 1.0, x >= 1.0);
}

fn ease_out_back(t: f32) -> f32 {
    let x = clamp(t, 0.0, 1.0) - 1.0;
    let c1 = 1.70158;
    return 1.0 + (c1 + 1.0) * x * x * x + c1 * x * x;
}

fn ease_out_elastic(t: f32) -> f32 {
    let x = clamp(t, 0.0, 1.0);
    if (x <= 0.0 || x >= 1.0) {
        return x;
    }
    return pow(2.0, -10.0 * x) * sin((x * 10.0 - 0.75) * (TAU / 3.0)) + 1.0;
}

fn sparkles(p: vec2<f32>, cell: f32, t: f32, density: f32) -> f32 {
    let grid = p / max(cell, 1.0);
    let id = floor(grid);
    let f = fract(grid) - 0.5;
    let random = hash22(id + params.seed);
    if (random.x > density) {
        return 0.0;
    }
    let centre = (random - 0.5) * 0.6;
    let twinkle = 0.5 + 0.5 * sin(t * (2.0 + random.y * 4.0) + random.x * TAU);
    let d = length(f - centre) * max(cell, 1.0);
    let star = max(0.0, 1.0 - d / (cell * 0.18)) + 0.25 / (1.0 + d * d * 0.5);
    return star * twinkle * twinkle;
}

fn confetti(p: vec2<f32>, t: f32, size: f32) -> vec4<f32> {
    let cell = max(size, 2.0) * 3.0;
    var result = vec4<f32>(0.0);
    for (var layer = 0; layer < 3; layer += 1) {
        let depth = f32(layer);
        let fall = t * (120.0 + depth * 70.0);
        let sway = sin(t * 1.7 + depth) * 18.0;
        let q = vec2<f32>(p.x + sway, p.y - fall) / cell;
        let id = floor(q) + vec2<f32>(depth * 31.0, 0.0);
        let random = hash33(vec3<f32>(id, params.seed + depth));
        if (random.z > 0.55) {
            continue;
        }
        let local = (fract(q) - 0.5) * cell - (random.xy - 0.5) * cell * 0.5;
        let spin = t * (2.0 + random.x * 5.0) + random.y * TAU;
        let piece = rotate2(local, spin) * vec2<f32>(1.0, 1.0 / max(abs(cos(spin * 0.7)), 0.25));
        let d = sd_box(piece, vec2<f32>(size * 0.5, size * 0.25));
        let alpha = fill(d);
        let pick = random.x * 3.0;
        var tint = params.color;
        if (pick > 2.0) {
            tint = params.color3;
        } else if (pick > 1.0) {
            tint = params.color2;
        }
        result = over(vec4<f32>(tint, alpha), result);
    }
    return result;
}

fn burst(p: vec2<f32>, origin: vec2<f32>, t: f32, reach: f32) -> vec4<f32> {
    let rays = 48.0;
    let delta = p - origin;
    let angle = atan2(delta.y, delta.x);
    let sector = floor((angle / TAU + 0.5) * rays);
    var result = vec4<f32>(0.0);
    for (var near = -1.0; near <= 1.0; near += 1.0) {
        let index = (sector + near + rays) % rays;
        let random = hash33(vec3<f32>(index, params.seed, 7.0));
        let heading = (index + 0.5 + (random.x - 0.5) * 0.8) / rays * TAU - PI;
        let speed = reach * (0.45 + random.y * 0.55);
        let travelled = speed * (1.0 - exp(-t * 3.0));
        let drop = 60.0 * t * t;
        let at = origin + vec2<f32>(cos(heading), sin(heading)) * travelled + vec2<f32>(0.0, drop);
        let life = clamp(1.0 - t / (0.9 + random.z * 0.9), 0.0, 1.0);
        let radius = mix(1.5, 4.0, random.z) * life;
        let d = length(p - at) - radius;
        let alpha = (fill(d) + glow(d, radius * 3.0) * 0.5) * life;
        let pick = random.z * 3.0;
        var tint = params.color;
        if (pick > 2.0) {
            tint = params.color3;
        } else if (pick > 1.0) {
            tint = params.color2;
        }
        result = over(vec4<f32>(tint, clamp(alpha, 0.0, 1.0)), result);
    }
    return result;
}

struct EffectVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv_local: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) extents_unit: vec4<f32>,
    @location(3) radii: vec4<f32>,
    @location(4) stroke_color: vec4<f32>,
    @location(5) @interpolate(flat) shape: vec4<f32>,
    @location(6) @interpolate(flat) effect: vec4<f32>,
    @location(7) @interpolate(flat) slots: vec4<f32>,
    @location(8) element: vec2<f32>,
    @location(9) @interpolate(flat) row: u32,
};

@vertex
fn vs_effect(input: VertexInput) -> EffectVertexOutput {
    let gui = gui_vertex(input);
    let row = u32(input.effect_row.x + 0.5);
    var output: EffectVertexOutput;
    output.position = gui.position;
    output.uv_local = gui.uv_local;
    output.color = gui.color;
    output.extents_unit = gui.extents_unit;
    output.radii = gui.radii;
    output.stroke_color = gui.stroke_color;
    output.shape = gui.shape;
    output.effect = gui.effect;
    output.slots = gui.slots;
    output.element = gui_upright(input) - input.effect_row.yz;
    output.row = row;
    return output;
}

@fragment
fn fs_effect(input: EffectVertexOutput) -> @location(0) vec4<f32> {
    let gui = VertexOutput(
        input.position,
        input.uv_local,
        input.color,
        input.extents_unit,
        input.radii,
        input.stroke_color,
        input.shape,
        input.effect,
        input.slots,
    );
    effect_row = input.row;
    let rect = effect_rows(0u);
    let timing = effect_rows(3u);
    let row4 = effect_rows(4u);
    let row5 = effect_rows(5u);
    let row6 = effect_rows(6u);
    params = EffectParams(
        row4.x,
        row4.y,
        row4.z,
        row4.w,
        row5.x,
        row5.zw,
        row6.xy,
        effect_rows(7u).rgb,
        effect_rows(8u).rgb,
        effect_rows(9u).rgb,
    );
    let pixel = screen_px(input.position.xy);
    let target_kind = u32(row6.z + 0.5);
    var base: vec4<f32>;
    if (target_kind == TARGET_LAYER) {
        base = sample_layer_px(pixel);
    } else {
        base = builtin_color(gui);
    }
    let state = u32(timing.z + 0.5);
    let radii = effect_rows(1u);
    var shaded: EffectInput;
    shaded.size = rect.zw;
    shaded.local = input.element;
    shaded.uv = input.element / max(rect.zw, vec2<f32>(1e-4)) + vec2<f32>(0.5);
    shaded.pixel = pixel;
    shaded.screen_uv = pixel / max(viewport.screen, vec2<f32>(1.0));
    shaded.radii = radii;
    shaded.distance = rounded_box_sdf(input.element, rect.zw * 0.5, radii);
    shaded.base = base;
    shaded.color = effect_rows(2u);
    shaded.pointer = select(
        vec2<f32>(1e6),
        viewport.pointer - (rect.xy + rect.zw * 0.5),
        viewport.clock.z > 0.5,
    );
    shaded.hovered = (state & STATE_HOVERED) != 0u;
    shaded.pressed = (state & STATE_PRESSED) != 0u;
    shaded.focused = (state & STATE_FOCUSED) != 0u;
    let color = shade(shaded);
    let alpha = clamp(color.a, 0.0, 1.0) * ancestor_clip(gui);
    if (alpha <= 0.0) {
        discard;
    }
    return vec4<f32>(clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), alpha);
}
