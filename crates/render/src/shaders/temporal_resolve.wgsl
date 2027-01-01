@group(0) @binding(1) var t_scene: texture_2d<f32>;
@group(0) @binding(13) var t_depth: texture_depth_2d;
@group(0) @binding(2) var t_dilated: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> previous_distance: array<u32>;
@group(0) @binding(4) var t_history: texture_2d<u32>;
@group(0) @binding(5) var t_meta: texture_2d<u32>;
@group(0) @binding(7) var t_adapted_a: texture_2d<f32>;
@group(0) @binding(8) var t_adapted_b: texture_2d<f32>;
@group(0) @binding(9) var o_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var o_history: texture_storage_2d<rg32uint, write>;
@group(0) @binding(11) var o_meta: texture_storage_2d<rg32uint, write>;
@group(0) @binding(16) var<storage, read_write> kept_misses: array<vec2<u32>>;
@group(0) @binding(17) var<storage, read_write> misses_tiles: array<atomic<u32>>;
@group(0) @binding(18) var<storage, read_write> cycles: array<vec4<u32>>;
@group(0) @binding(19) var<storage, read> last_spread: array<u32>;
@group(0) @binding(20) var<storage, read> spread_now: array<u32>;
@group(0) @binding(21) var<storage, read_write> cycle_targets: array<vec2<u32>>;

override HOLDS: bool = true;
override DIRECT_TONEMAP: bool = false;

const FILTER_SHARPNESS: f32 = 2.29;
const STILL_KNEE: f32 = 1.0;
const MOVING_KNEE: f32 = 4.0;

const HISTORY_FRAMES: f32 = 20.0;
const NOISY_HISTORY_FRAMES: f32 = 48.0;
const CHANGING_HISTORY_FRAMES: f32 = 6.0;
const MOVING_HISTORY_FRAMES: f32 = 8.0;
const NOISY_DEVIATION: f32 = 0.05;
const STILL_SPEED: vec2<f32> = vec2<f32>(0.25, 4.0);
const HELD_SPEED: vec2<f32> = vec2<f32>(0.05, 0.5);

const STILL_BOX: f32 = 1.25;
const MOVING_BOX: f32 = 1.0;

const MULTISAMPLED_HISTORY: f32 = 0.5;
const MULTISAMPLED_BOX: f32 = 0.8;
const MULTISAMPLED_LEAST_FRAMES: f32 = 3.0;

const STILL_SHARPEN: f32 = 0.65;
const MOVING_SHARPEN: f32 = 0.3;
const MOVING_SHARPEN_FRAMES: f32 = 4.0;
const SHARPEN_FRAMES: f32 = 8.0;

const STATS_RATE: f32 = 0.125;
const SAMPLE_BOX: f32 = 1.5;
const EDGE_STEP: vec2<f32> = vec2<f32>(0.005, 0.02);
const EDGE_FADE: f32 = 1.0 / EDGE_STEPS;
const FLAT_BOX: f32 = 1.0;
const UNREST_KEEP: f32 = 0.6;
const STEADY: f32 = 0.35;
const CHANGING: f32 = 0.7;
const CHANGE_FLOOR: f32 = 0.004;

const TRUST_CLIP: vec2<f32> = vec2<f32>(1.0, 3.0);
const BOX_FLOOR: f32 = 0.01;
const BOX_LEAST: f32 = 0.0025;

const MISS_MEMORY: u32 = 32u;
const MISS_SPAN: u32 = 4u;
const MISS_WATCH: u32 = 4u;
const MISS_CLIP: f32 = 0.004;
const MISS_SETTLED: f32 = 4.0;
const PHASES: u32 = 8u;

const DEPTH_SEPARATION: f32 = 0.015;
const SLOPE_SEPARATION: f32 = 3.0;

const SPREAD_APRON_X: u32 = 22u;
const SPREAD_APRON_Y: u32 = 14u;
var<workgroup> tile_weighted: array<vec4<f32>, 180>;
var<workgroup> tile_depth: array<f32, 180>;
var<workgroup> tile_history: array<vec2<u32>, 180>;
var<workgroup> tile_history_comp: array<vec4<f32>, 180>;
var<workgroup> tile_last_spread: array<u32, 308>;
var<workgroup> wg_had_misses: u32;
var<workgroup> wg_spread_any_moving: atomic<u32>;
var<workgroup> wg_spread_min_far: atomic<u32>;
var<workgroup> wg_native_x: vec3<f32>;
var<workgroup> wg_native_y: vec3<f32>;

struct PixelMeta {
    stats: vec4<f32>,
    edges: vec4<f32>,
}

const EDGE_STEPS: f32 = 24.0;

fn encode_meta(stats: vec4<f32>, edges: vec4<f32>, noise: vec4<f32>) -> vec2<u32> {
    let share = clamp(stats.z / max(stats.w, 1e-6), -1.0, 1.0);
    let running = vec4<f32>(
        saturate(stats.x) * 1023.0,
        sqrt(saturate(stats.y)) * 255.0,
        share * 255.0 + 256.0,
        sqrt(saturate(stats.w)) * 255.0,
    );
    let kept = vec4<u32>(min(running + noise, vec4<f32>(1023.0, 255.0, 511.0, 255.0)));
    let edge = u32(round(saturate(edges.x) * EDGE_STEPS));
    let last = u32(round(saturate(edges.y) * 255.0));
    let unrest = u32(round(saturate(edges.z * 4.0) * 255.0));
    let change = u32(round(clamp(edges.w * 4.0, -1.0, 1.0) * 127.0 + 128.0));
    return vec2<u32>(
        kept.x | (kept.y << 10u) | (edge << 18u) | (unrest << 23u) | (change << 31u),
        last | (kept.z << 8u) | (kept.w << 17u) | ((change >> 1u) << 25u),
    );
}

fn decode_meta(raw: vec2<u32>) -> PixelMeta {
    let deviation = f32((raw.x >> 10u) & 255u) / 255.0;
    let share = (f32((raw.y >> 8u) & 511u) - 256.0) / 255.0;
    let spread = f32((raw.y >> 17u) & 255u) / 255.0;
    let change = ((raw.y >> 25u) << 1u) | (raw.x >> 31u);
    return PixelMeta(
        vec4<f32>(
            f32(raw.x & 1023u) / 1023.0,
            deviation * deviation,
            share * spread * spread,
            spread * spread,
        ),
        vec4<f32>(
            f32((raw.x >> 18u) & 31u) / EDGE_STEPS,
            f32(raw.y & 255u) / 255.0,
            f32((raw.x >> 23u) & 255u) * (0.25 / 255.0),
            (f32(change) - 128.0) * (0.25 / 127.0),
        ),
    );
}

fn meta_noise(pixel: vec2<i32>, frame: u32) -> vec4<f32> {
    let at = vec2<f32>(pixel) + 5.588238 * f32(frame);
    let first = fract(52.9829189 * fract(dot(at, vec2<f32>(0.06711056, 0.00583715))));
    return fract(first + vec4<f32>(0.0, 0.7548777, 0.5698403, 0.3247180));
}

fn history_meta(at: vec2<f32>, high: vec2<i32>) -> PixelMeta {
    let nearest = round(at - 0.5);
    let off = abs(at - 0.5 - nearest);
    if max(off.x, off.y) < 1e-4 {
        return decode_meta(textureLoad(t_meta, clamp(vec2<i32>(nearest), vec2<i32>(0), high), 0).xy);
    }
    let base = vec2<i32>(floor(at - 0.5));
    let blend = fract(at - 0.5);
    let low = clamp(base, vec2<i32>(0), high);
    let next = clamp(base + 1, vec2<i32>(0), high);
    let a = decode_meta(textureLoad(t_meta, low, 0).xy);
    let b = decode_meta(textureLoad(t_meta, vec2<i32>(next.x, low.y), 0).xy);
    let c = decode_meta(textureLoad(t_meta, vec2<i32>(low.x, next.y), 0).xy);
    let d = decode_meta(textureLoad(t_meta, next, 0).xy);
    return PixelMeta(
        mix(mix(a.stats, b.stats, blend.x), mix(c.stats, d.stats, blend.x), blend.y),
        mix(mix(a.edges, b.edges, blend.x), mix(c.edges, d.edges, blend.x), blend.y),
    );
}

fn max3(value: vec3<f32>) -> f32 {
    return max(value.r, max(value.g, value.b));
}

fn rgb_to_ycocg(rgb: vec3<f32>) -> vec3<f32> {
    let y = rgb.r * 0.25 + rgb.g * 0.5 + rgb.b * 0.25;
    let co = rgb.r * 0.5 - rgb.b * 0.5;
    let cg = -rgb.r * 0.25 + rgb.g * 0.5 - rgb.b * 0.25;
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(ycocg: vec3<f32>) -> vec3<f32> {
    let r = ycocg.x + ycocg.y - ycocg.z;
    let g = ycocg.x + ycocg.z;
    let b = ycocg.x - ycocg.y - ycocg.z;
    return saturate(vec3<f32>(r, g, b));
}

fn ycocg_to_rgb_linear(ycocg: vec3<f32>) -> vec3<f32> {
    let r = ycocg.x + ycocg.y - ycocg.z;
    let g = ycocg.x + ycocg.z;
    let b = ycocg.x - ycocg.y - ycocg.z;
    return max(vec3<f32>(r, g, b), vec3<f32>(0.0));
}

fn to_perceptual(exposed: vec3<f32>) -> vec3<f32> {
    return rgb_to_ycocg(exposed / (max3(exposed) + 1.0));
}

fn from_perceptual(ycocg: vec3<f32>) -> vec3<f32> {
    let compressed = ycocg_to_rgb(ycocg);
    return min(compressed / max(1.0 - max3(compressed), 1e-6), vec3<f32>(65504.0));
}

fn highlight_weight(exposed: vec3<f32>, knee: f32) -> f32 {
    return 1.0 / (knee + max3(exposed));
}

fn axis_weights(offset: f32, step: f32) -> vec3<f32> {
    let taps = (vec3<f32>(-1.0, 0.0, 1.0) + offset) * step;
    return exp(-FILTER_SHARPNESS * taps * taps);
}

fn frame_exposure() -> f32 {
    var exposure = taa.exposure.x;
    if taa.exposure.y > 0.5 {
        var adapted = textureLoad(t_adapted_a, vec2<i32>(0), 0).r;
        if taa.exposure.z > 0.5 {
            adapted = textureLoad(t_adapted_b, vec2<i32>(0), 0).r;
        }
        exposure *= exp2(adapted);
    }
    return clamp(exposure, 1e-6, 1e6);
}

fn render_position(uv: vec2<f32>, size: vec2<f32>, scale: vec2<f32>) -> vec2<f32> {
    return (taa.render.xy + (uv - taa.display.xy) * scale) * size;
}

fn clip_towards_centre(value: vec3<f32>, low: vec3<f32>, high: vec3<f32>) -> vec3<f32> {
    let centre = 0.5 * (high + low);
    let extent = 0.5 * (high - low) + 1e-7;
    let offset = value - centre;
    let units = max3(abs(offset / extent));
    if units > 1.0 {
        return centre + offset / units;
    }
    return value;
}

fn clip_units(value: vec3<f32>, low: vec3<f32>, high: vec3<f32>) -> f32 {
    let centre = 0.5 * (high + low);
    let extent = 0.5 * (high - low) + BOX_FLOOR;
    return max3(abs((value - centre) / extent));
}

struct History {
    color: vec3<f32>,
    frames: f32,
}

const HISTORY_EXPONENT: i32 = 27;
const HISTORY_FRAME_STEPS: f32 = 20.0;

fn encode_history(color: vec3<f32>, frames: f32) -> vec2<u32> {
    let kept = clamp(color, vec3<f32>(0.0), vec3<f32>(6.8e10));
    let exponent = max(i32(bitcast<u32>(max3(kept)) >> 23u) - 127, -HISTORY_EXPONENT);
    let scale = bitcast<f32>(u32(142 - exponent) << 23u);
    let channels = vec3<u32>(min(round(kept * scale), vec3<f32>(65535.0)));
    let held = u32(round(clamp(frames, 0.0, 51.0) * HISTORY_FRAME_STEPS));
    return vec2<u32>(
        channels.r | (channels.g << 16u),
        channels.b | (held << 16u) | (u32(exponent + HISTORY_EXPONENT) << 26u),
    );
}

fn decode_history(stored: vec2<u32>) -> vec4<f32> {
    let scale = bitcast<f32>(((stored.y >> 26u) + u32(112 - HISTORY_EXPONENT)) << 23u);
    let channels = vec3<u32>(stored.x & 0xffffu, stored.x >> 16u, stored.y & 0xffffu);
    return vec4<f32>(vec3<f32>(channels) * scale, f32((stored.y >> 16u) & 1023u) / HISTORY_FRAME_STEPS);
}

fn history_texel(at: vec2<i32>, high: vec2<i32>) -> vec4<f32> {
    return decode_history(textureLoad(t_history, clamp(at, vec2<i32>(0), high), 0).xy);
}

fn history_row(at: vec2<i32>, high: vec2<i32>, weights: vec4<f32>, frames_bc: vec2<f32>) -> vec4<f32> {
    let a = history_texel(at, high);
    let b = history_texel(at + vec2<i32>(1, 0), high);
    let c = history_texel(at + vec2<i32>(2, 0), high);
    let d = history_texel(at + vec2<i32>(3, 0), high);
    return vec4<f32>(
        a.rgb * weights.x + b.rgb * weights.y + c.rgb * weights.z + d.rgb * weights.w,
        b.a * frames_bc.x + c.a * frames_bc.y,
    );
}

fn history_row_sparse(at: vec2<i32>, high: vec2<i32>, weights: vec4<f32>) -> vec3<f32> {
    var sum = history_texel(at + vec2<i32>(1, 0), high).rgb * weights.y
        + history_texel(at + vec2<i32>(2, 0), high).rgb * weights.z;
    if weights.x != 0.0 {
        sum += history_texel(at, high).rgb * weights.x;
    }
    if weights.w != 0.0 {
        sum += history_texel(at + vec2<i32>(3, 0), high).rgb * weights.w;
    }
    return sum;
}

fn tent_weights(f: f32) -> vec4<f32> {
    return vec4<f32>(
        0.5 * max(0.5 - f, 0.0),
        min(0.5, 0.75 - 0.5 * f),
        min(0.5, 0.25 + 0.5 * f),
        0.5 * max(f - 0.5, 0.0),
    );
}

const EXACT_TEXEL: f32 = 0.002;

const PHASE_EVEN: f32 = 0.3;
const PHASE_SPEED: vec2<f32> = vec2<f32>(0.25, 1.0);

fn sample_history(
    uv: vec2<f32>,
    size: vec2<f32>,
    moving: f32,
    edge: f32,
    hist_origin: vec2<i32>,
    hist_high: vec2<i32>,
) -> History {
    let position = uv * size;
    let nearest_px = round(position - 0.5);
    let dist_to_center = abs(position - (nearest_px + 0.5));
    if moving <= 1e-4 && max(dist_to_center.x, dist_to_center.y) < EXACT_TEXEL {
        let exact_px = vec2<i32>(nearest_px);
        let local_h = exact_px - hist_origin;
        if (taa.epoch.y & 2u) != 0u
            && all(exact_px >= vec2<i32>(0))
            && all(exact_px <= hist_high)
            && all(local_h >= vec2<i32>(0))
            && local_h.x < i32(APRON_X)
            && local_h.y < i32(APRON_Y)
        {
            let exact = decode_history(tile_history[tile_index(local_h)]);
            return History(exact.rgb, exact.a);
        }
        let exact = history_texel(exact_px, hist_high);
        return History(exact.rgb, exact.a);
    }
    let centre = floor(position - 0.5) + 0.5;
    let f = position - centre;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let total = w12.x * (w0.y + w12.y + w3.y) + (w0.x + w3.x) * w12.y;
    let phase = 2.0 * (f.x * (1.0 - f.x) + f.y * (1.0 - f.y));
    let even_weight = PHASE_EVEN * moving * (1.0 - edge) * (1.0 - phase);
    let sharp = (1.0 - even_weight) / total;
    let inner = vec4<f32>(0.0, w1.x, w2.x, 0.0);
    let whole = vec4<f32>(w0.x, w1.x, w2.x, w3.x);
    let across = tent_weights(f.x) * even_weight;
    let down = tent_weights(f.y);
    let middle = vec2<f32>(w1.x, w2.x) / (w12.x * w12.y);
    let at = vec2<i32>(floor(centre)) - 1;
    let r0 = history_row_sparse(at, hist_high, inner * (w0.y * sharp) + across * down.x);
    let r1 = history_row(at + vec2<i32>(0, 1), hist_high, whole * (w1.y * sharp) + across * down.y, middle * w1.y);
    let r2 = history_row(at + vec2<i32>(0, 2), hist_high, whole * (w2.y * sharp) + across * down.z, middle * w2.y);
    let r3 = history_row_sparse(at + vec2<i32>(0, 3), hist_high, inner * (w3.y * sharp) + across * down.w);
    return History(max(r0 + r1.rgb + r2.rgb + r3, vec3<f32>(0.0)), r1.a + r2.a);
}

fn uncovered(
    history_uv: vec2<f32>,
    previous: f32,
    slope: f32,
    size: vec2<f32>,
    scale: vec2<f32>,
    bounds: array<vec2<i32>, 2>,
) -> f32 {
    let at = vec2<i32>(floor(render_position(history_uv, size, scale)));
    if previous <= 0.0 || any(at < bounds[0]) || any(at > bounds[1]) {
        return 0.0;
    }
    let landed = decode_distance(previous_distance[at.y * i32(size.x) + at.x]);
    if landed <= 0.0 {
        return 0.0;
    }
    let needed = DEPTH_SEPARATION + SLOPE_SEPARATION * slope;
    let separation = (previous - landed) / previous;
    return smoothstep(needed, 2.0 * needed, separation);
}

fn vanished(
    history_uv: vec2<f32>,
    previous: f32,
    slope: f32,
    size: vec2<f32>,
    scale: vec2<f32>,
    bounds: array<vec2<i32>, 2>,
    load_spread: bool,
    spread_origin: vec2<i32>,
) -> f32 {
    if taa.cycle.z < 0.5 || previous <= 0.0 {
        return 0.0;
    }
    let at = vec2<i32>(floor(render_position(history_uv, size, scale)));
    let needed = DEPTH_SEPARATION + SLOPE_SEPARATION * slope;
    let cover_limit = previous * (1.0 - needed);
    let use_tile = load_spread
        && all(at - VANISHED_REACH >= spread_origin)
        && at.x + VANISHED_REACH < spread_origin.x + i32(SPREAD_APRON_X)
        && at.y + VANISHED_REACH < spread_origin.y + i32(SPREAD_APRON_Y);
    if use_tile
        && atomicLoad(&wg_spread_any_moving) == 0u
        && unpack2x16float(atomicLoad(&wg_spread_min_far)).x >= cover_limit
    {
        return 0.0;
    }
    let width = i32(size.x);
    var surest = 0.0;
    for (var y = -VANISHED_REACH; y <= VANISHED_REACH; y += 1) {
        for (var x = -VANISHED_REACH; x <= VANISHED_REACH; x += 1) {
            let cell = at + vec2<i32>(x, y);
            if any(cell < bounds[0]) || any(cell > bounds[1]) {
                continue;
            }
            var last: u32;
            if use_tile {
                let local_s = cell - spread_origin;
                last = tile_last_spread[local_s.y * i32(SPREAD_APRON_X) + local_s.x];
            } else {
                last = last_spread[cell.y * width + cell.x];
            }
            if spread_moving(last) {
                return 1.0;
            }
            let now = spread_now[cell.y * width + cell.x];
            surest = max(surest, covered_and_gone(last, now, previous, needed));
        }
    }
    return surest;
}

fn taken_away(
    history_uv: vec2<f32>,
    previous: f32,
    slope: f32,
    edge_memory: f32,
    size: vec2<f32>,
    scale: vec2<f32>,
    bounds: array<vec2<i32>, 2>,
) -> f32 {
    let at = vec2<i32>(floor(render_position(history_uv, size, scale)));
    if previous <= 0.0 || any(at < bounds[0]) || any(at > bounds[1]) {
        return 0.0;
    }
    let width = i32(size.x);
    let needed = DEPTH_SEPARATION + SLOPE_SEPARATION * slope;
    if edge_memory <= 0.0 {
        let own = at.y * width + at.x;
        let own_last = last_spread[own];
        let own_now = spread_now[own];
        if own_last == own_now
            || spread_near(own_last) >= spread_near(own_now) * (1.0 - needed)
        {
            return 0.0;
        }
    }
    var nearer_gone = false;
    for (var corner = 0; corner < 4; corner += 1) {
        let offset = vec2<i32>((corner & 1) * 2 - 1, (corner >> 1u) * 2 - 1);
        let cell = clamp(at + offset, bounds[0], bounds[1]);
        let entry = cell.y * width + cell.x;
        let c_last = last_spread[entry];
        let c_now = spread_now[entry];
        nearer_gone = nearer_gone
            || (c_last != c_now && spread_near(c_last) < spread_near(c_now) * (1.0 - needed));
    }
    if !nearer_gone {
        return 0.0;
    }
    var surest = 0.0;
    for (var y = -VANISHED_REACH; y <= VANISHED_REACH; y += 1) {
        for (var x = -VANISHED_REACH; x <= VANISHED_REACH; x += 1) {
            let cell = at + vec2<i32>(x, y);
            if any(cell < bounds[0]) || any(cell > bounds[1]) {
                continue;
            }
            let entry = cell.y * width + cell.x;
            surest = max(surest, covered_and_gone(last_spread[entry], spread_now[entry], previous, needed));
        }
    }
    return surest;
}

fn covered_and_gone(last: u32, now: u32, previous: f32, needed: f32) -> f32 {
    let covered = spread_far(last);
    if covered <= 0.0 || covered >= previous * (1.0 - needed) {
        return 0.0;
    }
    let near_now = spread_near(now);
    let behind = smoothstep(needed, 2.0 * needed, (previous - covered) / previous);
    let gone = smoothstep(needed, 2.0 * needed, (near_now - covered) / near_now);
    return min(behind, gone);
}

fn store(
    pixel: vec2<i32>,
    group: vec2<u32>,
    exposed: vec3<f32>,
    shown: vec3<f32>,
    exposure: f32,
    alpha: f32,
    frames: f32,
    stats: vec4<f32>,
    memory: vec4<f32>,
    misses: Misses,
    old_misses_raw: vec2<u32>,
    misses_read: bool,
) {
    let rgb = exposed / exposure;
    if !DIRECT_TONEMAP && (taa.epoch.y & 16u) == 0u {
        textureStore(o_color, pixel, vec4<f32>(shown / exposure, min(alpha, 1.0)));
    }
    textureStore(o_history, pixel, vec4<u32>(encode_history(rgb, frames), 0u, 0u));
    textureStore(o_meta, pixel, vec4<u32>(encode_meta(stats, memory, meta_noise(pixel, taa.epoch.x)), 0u, 0u));
    write_misses(pixel, group, encode_misses(misses), old_misses_raw, misses_read);
}

fn compress(exposed: vec3<f32>) -> vec3<f32> {
    return exposed / (max3(exposed) + 1.0);
}

fn expand(compressed: vec3<f32>) -> vec3<f32> {
    return min(compressed / max(1.0 - max3(compressed), 1e-6), vec3<f32>(65504.0));
}

fn sharpen(
    centre: vec3<f32>,
    at: vec2<i32>,
    exposure: f32,
    amount: f32,
    hist_origin: vec2<i32>,
    hist_high: vec2<i32>,
) -> vec3<f32> {
    let e = compress(centre);
    let local_at = at - hist_origin;
    var b: vec3<f32>;
    var d: vec3<f32>;
    var f: vec3<f32>;
    var h: vec3<f32>;
    if (taa.epoch.y & 2u) != 0u
        && all(local_at >= vec2<i32>(1))
        && local_at.x <= i32(TILE_X)
        && local_at.y <= i32(TILE_Y)
    {
        if HOLDS {
            b = compress(max(decode_history(tile_history[tile_index(local_at + vec2<i32>(0, -1))]).rgb, vec3<f32>(0.0)) * exposure);
            d = compress(max(decode_history(tile_history[tile_index(local_at + vec2<i32>(-1, 0))]).rgb, vec3<f32>(0.0)) * exposure);
            f = compress(max(decode_history(tile_history[tile_index(local_at + vec2<i32>(1, 0))]).rgb, vec3<f32>(0.0)) * exposure);
            h = compress(max(decode_history(tile_history[tile_index(local_at + vec2<i32>(0, 1))]).rgb, vec3<f32>(0.0)) * exposure);
        } else {
            b = tile_history_comp[tile_index(local_at + vec2<i32>(0, -1))].rgb;
            d = tile_history_comp[tile_index(local_at + vec2<i32>(-1, 0))].rgb;
            f = tile_history_comp[tile_index(local_at + vec2<i32>(1, 0))].rgb;
            h = tile_history_comp[tile_index(local_at + vec2<i32>(0, 1))].rgb;
        }
    } else {
        b = compress(max(history_texel(at + vec2<i32>(0, -1), hist_high).rgb, vec3<f32>(0.0)) * exposure);
        d = compress(max(history_texel(at + vec2<i32>(-1, 0), hist_high).rgb, vec3<f32>(0.0)) * exposure);
        f = compress(max(history_texel(at + vec2<i32>(1, 0), hist_high).rgb, vec3<f32>(0.0)) * exposure);
        h = compress(max(history_texel(at + vec2<i32>(0, 1), hist_high).rgb, vec3<f32>(0.0)) * exposure);
    }
    let ring_min = min(min(b, d), min(f, h));
    let ring_max = max(max(b, d), max(f, h));
    let hit_min = min(ring_min, e) / (4.0 * ring_max + 1e-5);
    let hit_max = (1.0 - max(ring_max, e)) / min(4.0 * ring_min - 4.0, vec3<f32>(-1e-5));
    let lobe_rgb = max(-hit_min, hit_max);
    var lobe = max(-0.1875, min(0.0, max3(lobe_rgb))) * amount;
    let luma = vec3<f32>(0.5, 1.0, 0.5);
    let b_l = dot(b, luma);
    let d_l = dot(d, luma);
    let f_l = dot(f, luma);
    let h_l = dot(h, luma);
    let noise = saturate(
        abs(0.25 * (b_l + d_l + f_l + h_l) - dot(e, luma))
            / max(max(max(b_l, d_l), max(f_l, h_l)) - min(min(b_l, d_l), min(f_l, h_l)), 1e-5),
    );
    lobe *= 1.0 - 0.5 * noise;
    return expand((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0));
}

struct Misses {
    learned: u32,
    seen: u32,
    age: u32,
    since: u32,
    lost: f32,
    clipped: f32,
    lost_phase: u32,
    run: u32,
}

fn no_misses() -> Misses {
    return Misses(0u, 0u, 0u, 0u, 0.0, 0.0, 0u, 0u);
}

fn mark_misses_tile(group: vec2<u32>) {
    let tile_id = group.y * taa.epoch.w + group.x;
    let next_half = select(0u, taa.epoch.z, (taa.epoch.y & 4u) != 0u);
    atomicOr(&misses_tiles[next_half + (tile_id >> 5u)], 1u << (tile_id & 31u));
}

fn write_misses(
    pixel: vec2<i32>,
    group: vec2<u32>,
    stored: vec2<u32>,
    old_raw: vec2<u32>,
    was_read: bool,
) {
    let nonzero = any(stored != vec2<u32>(0u));
    if nonzero {
        mark_misses_tile(group);
    }
    if wg_had_misses == 0u && !nonzero {
        return;
    }
    let at = pixel.y * i32(textureDimensions(t_scene).x) + pixel.x;
    let prev = select(kept_misses[at], old_raw, was_read);
    if any(prev != stored) {
        kept_misses[at] = stored;
    }
}

fn read_misses(pixel: vec2<i32>) -> vec2<u32> {
    return kept_misses[pixel.y * i32(textureDimensions(t_scene).x) + pixel.x];
}

fn quantise_luma(luma: f32) -> u32 {
    return u32(round(saturate(luma) * 4095.0));
}

fn encode_misses(misses: Misses) -> vec2<u32> {
    return vec2<u32>(
        misses.learned
            | (misses.seen << 8u)
            | (misses.age << 16u)
            | (misses.lost_phase << 22u)
            | (misses.since << 25u)
            | (misses.run << 28u),
        quantise_luma(misses.lost) | (quantise_luma(misses.clipped) << 12u),
    );
}

fn decode_misses(stored: vec2<u32>) -> Misses {
    return Misses(
        stored.x & 0xffu,
        (stored.x >> 8u) & 0xffu,
        (stored.x >> 16u) & 63u,
        (stored.x >> 25u) & 7u,
        f32(stored.y & 4095u) / 4095.0,
        f32((stored.y >> 12u) & 4095u) / 4095.0,
        (stored.x >> 22u) & 7u,
        (stored.x >> 28u) & 7u,
    );
}

fn next_misses(
    misses: Misses,
    phase: u32,
    kept: bool,
    past: f32,
    clipped: f32,
    sample: f32,
    frames: f32,
    changing: f32,
) -> Misses {
    let shift = abs(clipped - past);
    var next = misses;
    next.age = min(misses.age + 1u, 63u);
    next.run = select(0u, misses.run + 1u, kept);
    if misses.run > 0u && !kept && shift <= MISS_CLIP {
        next.age = 0u;
    }
    if misses.since > 0u {
        if abs(sample - misses.lost) < abs(sample - misses.clipped) {
            let offset = 1u << misses.lost_phase;
            next.learned |= offset & misses.seen;
            next.seen |= offset;
            next.age = 0u;
            next.since = 0u;
        } else if misses.since >= MISS_WATCH {
            next.since = 0u;
        } else {
            next.since = misses.since + 1u;
        }
    }
    if next.since == 0u && !kept && shift > MISS_CLIP && frames >= MISS_SETTLED
        && changing < 0.5 {
        next.since = 1u;
        next.lost = past;
        next.clipped = clipped;
        next.lost_phase = phase;
    }
    if next.age > MISS_MEMORY {
        next.learned = 0u;
        next.seen = 0u;
    }
    return next;
}

fn settled_sharpness(frames: f32, held: f32) -> f32 {
    let moving_frames = mix(
        MOVING_HISTORY_FRAMES,
        max(MOVING_HISTORY_FRAMES * MULTISAMPLED_HISTORY, MULTISAMPLED_LEAST_FRAMES),
        taa.state.w,
    );
    let still = STILL_SHARPEN * saturate((frames - moving_frames) / SHARPEN_FRAMES);
    let moving = MOVING_SHARPEN * saturate(frames / MOVING_SHARPEN_FRAMES);
    return mix(moving, still, held) * taa.exposure.w;
}

const CYCLE_SPEED: f32 = 0.001;
const VANISHED_REACH: i32 = 2;
const CYCLE_AGREE: f32 = 0.002;
const CYCLE_NOISE: f32 = 0.5;
const SUM_SCALE: f32 = 33554432.0;
const WEIGHT_SCALE: f32 = 16384.0;

struct Cycle {
    sum: vec3<u32>,
    weight: u32,
    locked: bool,
    count: u32,
    kept: bool,
}

fn unlocked() -> Cycle {
    return Cycle(vec3<u32>(0u), 0u, false, 0u, false);
}

fn cycle_index(pixel: vec2<i32>) -> u32 {
    return u32(pixel.y * i32(textureDimensions(t_scene).x) + pixel.x);
}

fn read_cycle(pixel: vec2<i32>) -> Cycle {
    let stored = cycles[cycle_index(pixel)];
    return Cycle(
        stored.xyz,
        stored.w >> 11u,
        (stored.w & 1024u) != 0u,
        stored.w & 127u,
        (stored.w & 128u) != 0u,
    );
}

fn write_cycle(pixel: vec2<i32>, cycle: Cycle) {
    if !HOLDS {
        return;
    }
    cycles[cycle_index(pixel)] = vec4<u32>(
        cycle.sum,
        (cycle.weight << 11u) | select(0u, 1024u, cycle.locked) | select(0u, 128u, cycle.kept)
            | min(cycle.count, 127u),
    );
}

fn read_target(pixel: vec2<i32>) -> vec3<f32> {
    let stored = cycle_targets[cycle_index(pixel)];
    return vec3<f32>(unpack2x16float(stored.x), unpack2x16float(stored.y).x);
}

fn write_target(pixel: vec2<i32>, goal: vec3<f32>) {
    cycle_targets[cycle_index(pixel)] = vec2<u32>(
        pack2x16float(goal.xy),
        pack2x16float(vec2<f32>(goal.z, 0.0)),
    );
}

fn cycle_apart(a: vec3<f32>, b: vec3<f32>, exposure: f32) -> f32 {
    return max3(abs(to_perceptual(a * exposure) - to_perceptual(b * exposure)));
}

fn cycle_mean(cycle: Cycle, exposure: f32) -> vec3<f32> {
    let weight = max(f32(cycle.weight) / WEIGHT_SCALE, 1e-6);
    return vec3<f32>(cycle.sum) / SUM_SCALE / weight / exposure;
}

fn first_stats(luma: f32) -> vec4<f32> {
    return vec4<f32>(luma, 0.0, 0.0, 0.0);
}

fn tile_index(cell: vec2<i32>) -> i32 {
    return cell.y * i32(APRON_X) + cell.x;
}

fn depth_edge(centre: vec2<i32>) -> f32 {
    var nearer = tile_depth[tile_index(centre)];
    let own = 2.0 * nearer;
    var bend = 0.0;
    for (var side = 0; side < 4; side += 1) {
        let offset = array<vec2<i32>, 4>(
            vec2<i32>(1, 0),
            vec2<i32>(0, 1),
            vec2<i32>(1, 1),
            vec2<i32>(1, -1),
        )[side];
        let ahead = tile_depth[tile_index(centre + offset)];
        let behind = tile_depth[tile_index(centre - offset)];
        nearer = max(nearer, max(ahead, behind));
        bend = max(bend, abs(ahead + behind - own));
    }
    return smoothstep(EDGE_STEP.x, EDGE_STEP.y, bend / max(nearer, 1e-7));
}

@compute @workgroup_size(16, 8, 1)
fn cs_resolve(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    if index == 0u {
        let tile_id = group.y * taa.epoch.w + group.x;
        let prev_half = select(taa.epoch.z, 0u, (taa.epoch.y & 4u) != 0u);
        let word = atomicLoad(&misses_tiles[prev_half + (tile_id >> 5u)]);
        wg_had_misses = (word >> (tile_id & 31u)) & 1u;
        if HOLDS {
            atomicStore(&wg_spread_any_moving, 0u);
            atomicStore(&wg_spread_min_far, 0x7fffu);
            if taa.state.z > 0.5 && wg_had_misses != 0u {
                mark_misses_tile(group.xy);
            }
        }
        wg_native_x = axis_weights(-taa.jitter.x, 1.0);
        wg_native_y = axis_weights(-taa.jitter.y, 1.0);
    }
    if HOLDS {
        workgroupBarrier();
    }

    let size_i = vec2<i32>(textureDimensions(t_scene));
    let size = vec2<f32>(size_i);
    let bounds = render_bounds(size);
    let scale = select(taa.render.zw / taa.display.zw, vec2<f32>(1.0), DIRECT_TONEMAP);
    let upscaling = !DIRECT_TONEMAP && any(scale < vec2<f32>(0.999));
    let jitter = taa.jitter.xy;
    let exposure = frame_exposure();
    let load_hist = !DIRECT_TONEMAP && (taa.epoch.y & 2u) != 0u;
    let load_spread = HOLDS && !DIRECT_TONEMAP && taa.cycle.z > 0.5 && !upscaling && (taa.epoch.y & 1u) != 0u;

    let pixel = vec2<i32>(group.xy * vec2<u32>(TILE_X, TILE_Y) + local.xy);
    let uv = (vec2<f32>(pixel) + 0.5) / size;
    let position = select(render_position(uv, size, scale), vec2<f32>(pixel) + 0.5, DIRECT_TONEMAP);
    let nearest = vec2<i32>(floor(position + jitter));
    let nearest_clamped = clamp(nearest, bounds[0], bounds[1]);
    let dilated = textureLoad(t_dilated, nearest_clamped, 0);

    let first = (vec2<f32>(group.xy * vec2<u32>(TILE_X, TILE_Y)) + 0.5) / size;
    let origin = select(
        vec2<i32>(floor(render_position(first, size, scale) + jitter)) - 1,
        vec2<i32>(group.xy * vec2<u32>(TILE_X, TILE_Y)) - 1,
        DIRECT_TONEMAP,
    );
    let hist_origin = vec2<i32>(group.xy * vec2<u32>(TILE_X, TILE_Y)) - 1;
    let hist_high = vec2<i32>(textureDimensions(t_history)) - 1;
    let spread_origin = vec2<i32>(group.xy * vec2<u32>(TILE_X, TILE_Y)) - (VANISHED_REACH + 1);
    for (var slot = index; slot < APRON_X * APRON_Y; slot += TILE_X * TILE_Y) {
        let local_xy = vec2<i32>(i32(slot % APRON_X), i32(slot / APRON_X));
        let at = origin + local_xy;
        let texel = clamp(at, bounds[0], bounds[1]);
        let scene = textureLoad(t_scene, texel, 0);
        let exposed = max(scene.rgb, vec3<f32>(0.0)) * exposure;
        let highlight = highlight_weight(exposed, STILL_KNEE);
        tile_weighted[slot] = vec4<f32>(rgb_to_ycocg(exposed * highlight), highlight);
        tile_depth[slot] = textureLoad(t_depth, texel, 0);
        if load_hist {
            let h_at = clamp(hist_origin + local_xy, vec2<i32>(0), hist_high);
            let h_raw = textureLoad(t_history, h_at, 0).xy;
            if HOLDS {
                tile_history[slot] = h_raw;
            } else {
                let dec = decode_history(h_raw);
                tile_history_comp[slot] = vec4<f32>(compress(max(dec.rgb, vec3<f32>(0.0)) * exposure), dec.a);
            }
        }
    }
    if load_spread {
        var local_any_moving = 0u;
        var local_min_far = 0x7fffu;
        for (var slot = index; slot < SPREAD_APRON_X * SPREAD_APRON_Y; slot += TILE_X * TILE_Y) {
            let cell = spread_origin + vec2<i32>(i32(slot % SPREAD_APRON_X), i32(slot / SPREAD_APRON_X));
            var val = 0u;
            if all(cell >= bounds[0]) && all(cell <= bounds[1]) {
                val = last_spread[cell.y * size_i.x + cell.x];
            }
            tile_last_spread[slot] = val;
            local_any_moving |= val & 0x8000u;
            let far_bits = val & 0x7fffu;
            if far_bits != 0u {
                local_min_far = min(local_min_far, far_bits);
            }
        }
        if local_any_moving != 0u {
            atomicOr(&wg_spread_any_moving, local_any_moving);
        }
        if local_min_far < 0x7fffu {
            atomicMin(&wg_spread_min_far, local_min_far);
        }
    }
    workgroupBarrier();

    if any(pixel >= size_i) {
        return;
    }
    let display_low = taa.display.xy;
    let display_high = taa.display.xy + taa.display.zw;
    if any(uv < display_low) || any(uv > display_high) {
        let scene = textureLoad(t_scene, pixel, 0);
        if !DIRECT_TONEMAP && (taa.epoch.y & 16u) == 0u {
            textureStore(o_color, pixel, scene);
        }
        textureStore(o_history, pixel, vec4<u32>(encode_history(scene.rgb, 0.0), 0u, 0u));
        textureStore(o_meta, pixel, vec4<u32>(encode_meta(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0)), 0u, 0u));
        write_misses(pixel, group.xy, vec2<u32>(0u), vec2<u32>(0u), wg_had_misses == 0u);
        write_cycle(pixel, unlocked());
        return;
    }

    let direct_tonemap = DIRECT_TONEMAP || (taa.epoch.y & 16u) != 0u;
    let centre = select(
        clamp(nearest - origin, vec2<i32>(1), vec2<i32>(i32(TILE_X), i32(TILE_Y))),
        vec2<i32>(local.xy) + 1,
        DIRECT_TONEMAP,
    );
    let alpha = select(textureLoad(t_scene, nearest_clamped, 0).a, 1.0, direct_tonemap);

    if HOLDS && taa.state.z > 0.5 {
        let stored_xy = select(
            textureLoad(t_history, pixel, 0).xy,
            tile_history[tile_index(vec2<i32>(local.xy) + 1)],
            load_hist,
        );
        let held = decode_history(stored_xy);
        var shown = held.rgb;
        let sharpness = settled_sharpness(held.a, 1.0);
        if sharpness > 0.0 {
            shown = sharpen(held.rgb * exposure, pixel, exposure, sharpness, hist_origin, hist_high) / exposure;
        }
        textureStore(o_color, pixel, vec4<f32>(shown, min(alpha, 1.0)));
        textureStore(o_history, pixel, vec4<u32>(stored_xy, 0u, 0u));
        var cycle = read_cycle(pixel);
        if cycle.locked && cycle.count > 0u {
            cycle.sum = vec3<u32>(0u);
            cycle.weight = 0u;
            cycle.count = 0u;
            write_cycle(pixel, cycle);
        }
        textureStore(o_meta, pixel, vec4<u32>(textureLoad(t_meta, pixel, 0).xy, 0u, 0u));
        return;
    }

    let motion = dilated.rg * taa.display.zw / taa.render.zw;
    let history_uv = uv - motion;
    let speed = length(motion * size);
    let moving = smoothstep(PHASE_SPEED.x, PHASE_SPEED.y, speed);
    let edge = depth_edge(centre);
    let hist_pos = history_uv * size;
    let hist_nearest = round(hist_pos - 0.5);
    let hist_dist = abs(hist_pos - (hist_nearest + 0.5));
    let exact_px = clamp(vec2<i32>(hist_nearest), vec2<i32>(0), hist_high);
    var history_frames: f32;
    var past: vec3<f32>;
    let local_h = exact_px - hist_origin;
    if !HOLDS
        && load_hist
        && moving <= 1e-4
        && max(hist_dist.x, hist_dist.y) < EXACT_TEXEL
        && all(local_h >= vec2<i32>(0))
        && local_h.x < i32(APRON_X)
        && local_h.y < i32(APRON_Y)
    {
        let comp = tile_history_comp[tile_index(local_h)];
        past = rgb_to_ycocg(comp.rgb);
        history_frames = comp.a;
    } else {
        let history = sample_history(history_uv, size, moving, edge, hist_origin, hist_high);
        past = to_perceptual(history.color * exposure);
        history_frames = history.frames;
    }
    let prev_meta = history_meta(hist_pos, hist_high);
    let stats = prev_meta.stats;
    let memory = prev_meta.edges;
    var hidden = uncovered(history_uv, dilated.b, dilated.a, size, scale, bounds);
    if speed < HELD_SPEED.y && hidden < 0.999 {
        if HOLDS {
            hidden = max(hidden, vanished(history_uv, dilated.b, dilated.a, size, scale, bounds, load_spread, spread_origin));
        } else {
            hidden = max(hidden, taken_away(history_uv, dilated.b, dilated.a, memory.r, size, scale, bounds));
        }
    }

    let offset = vec2<f32>(nearest) + 0.5 - jitter - position;
    var display_x: vec3<f32>;
    var display_y: vec3<f32>;
    if DIRECT_TONEMAP || (!upscaling && all(abs(offset + jitter) < vec2<f32>(1e-4))) {
        display_x = wg_native_x;
        display_y = wg_native_y;
    } else {
        display_x = axis_weights(offset.x, 1.0 / scale.x);
        display_y = axis_weights(offset.y, 1.0 / scale.y);
    }
    var minimum = vec3<f32>(1e9);
    var maximum = vec3<f32>(-1e9);
    var sum = vec3<f32>(0.0);
    var squares = vec3<f32>(0.0);
    var filtered = vec4<f32>(0.0);
    for (var row = 0; row < 3; row += 1) {
        let row_base = tile_index(centre + vec2<i32>(-1, row - 1));
        let wy = display_y[row];
        for (var column = 0; column < 3; column += 1) {
            let weighted = tile_weighted[row_base + column];
            let texel = weighted.rgb;
            minimum = min(minimum, texel);
            maximum = max(maximum, texel);
            sum += texel;
            squares += texel * texel;
            filtered += weighted * (display_x[column] * wy);
        }
    }
    let mean = sum * (1.0 / 9.0);
    let deviation = sqrt(max(squares * (1.0 / 9.0) - mean * mean, vec3<f32>(0.0)));
    let sampled = ycocg_to_rgb_linear(filtered.xyz) / max(filtered.w, 1e-12);
    var fresh = sampled;
    if upscaling {
        let render_x = axis_weights(offset.x, 1.0);
        let render_y = axis_weights(offset.y, 1.0);
        var wide = vec4<f32>(0.0);
        for (var row = 0; row < 3; row += 1) {
            let row_base = tile_index(centre + vec2<i32>(-1, row - 1));
            let wy = render_y[row];
            for (var column = 0; column < 3; column += 1) {
                wide += tile_weighted[row_base + column] * (render_x[column] * wy);
            }
        }
        fresh = ycocg_to_rgb_linear(wide.xyz) / max(wide.w, 1e-12);
    }
    let current = to_perceptual(sampled);
    let coverage = max3(display_x) * max3(display_y);
    let weight = select(1.0, coverage, upscaling);

    let offscreen = any(history_uv < display_low) || any(history_uv > display_high);
    if taa.state.x > 0.5 || offscreen {
        let luma = to_perceptual(fresh).x;
        store(
            pixel,
            group.xy,
            fresh,
            fresh,
            exposure,
            alpha,
            weight,
            first_stats(luma),
            vec4<f32>(edge, luma, 0.0, 0.0),
            no_misses(),
            vec2<u32>(0u),
            wg_had_misses == 0u,
        );
        write_cycle(pixel, unlocked());
        return;
    }
    let settled = 1.0 - smoothstep(STILL_SPEED.x, STILL_SPEED.y, speed);
    let held = 1.0 - smoothstep(HELD_SPEED.x, HELD_SPEED.y, speed);

    let rate = STATS_RATE * weight;
    let from_mean = current.x - stats.x;
    let sample_mean = stats.x + rate * from_mean;
    let sample_deviation = sqrt((1.0 - rate) * (stats.y * stats.y + rate * from_mean * from_mean));
    let drift = mix(stats.z, from_mean, rate);
    let spread = mix(stats.w, abs(from_mean), rate);
    let changing = smoothstep(STEADY, CHANGING, abs(drift) / (spread + CHANGE_FLOOR)) * held;

    let multisampled = taa.state.w;
    let box = mix(MOVING_BOX, STILL_BOX, settled) * mix(1.0, MULTISAMPLED_BOX, multisampled);
    let still_edge = edge * held;
    let edges = mix(max(still_edge, memory.r - EDGE_FADE), still_edge, hidden);
    let change = current.x - memory.g;
    let turn = select(0.0, min(abs(change), abs(memory.a)), change * memory.a < 0.0);
    let unrest = max(turn, memory.b * UNREST_KEEP) * held * (1.0 - hidden);
    let reach = mix(min(stats.y, FLAT_BOX * unrest), stats.y, edges);
    let widen = SAMPLE_BOX * reach * held * (1.0 - changing);
    var low = min(max(minimum, mean - box * deviation) - widen, current);
    var high = max(min(maximum, mean + box * deviation) + widen, current);
    let least = vec3<f32>(BOX_LEAST * current.x);
    let middle = 0.5 * (low + high);
    low = min(low, middle - least);
    high = max(high, middle + least);
    let phased = taa.jitter.w > 0.5 && held > 0.5 && hidden < 0.5;
    var misses = no_misses();
    var old_misses_raw = vec2<u32>(0u);
    var misses_read = wg_had_misses == 0u;
    if phased && wg_had_misses != 0u {
        old_misses_raw = read_misses(pixel);
        misses_read = true;
        misses = decode_misses(old_misses_raw);
    }
    let phase = u32(taa.jitter.z) % PHASES;
    let unkept = clip_towards_centre(past, low, high).x;
    let shift = abs(unkept - past.x);
    let missed = phased
        && (misses.learned & (1u << phase)) != 0u
        && shift > MISS_CLIP
        && misses.run < MISS_SPAN
        && changing < 0.5;
    if missed {
        low = min(low, past);
        high = max(high, past);
    }
    let clipped = clip_towards_centre(past, low, high);
    let trust = (1.0 - smoothstep(TRUST_CLIP.x, TRUST_CLIP.y, clip_units(past, low, high)))
        * (1.0 - hidden);

    let next = mix(
        vec4<f32>(sample_mean, sample_deviation * held, drift, spread),
        first_stats(current.x),
        hidden,
    );
    var learned = no_misses();
    if phased {
        learned = next_misses(
            misses,
            phase,
            missed,
            past.x,
            unkept,
            current.x,
            history_frames,
            changing,
        );
    }
    let memory_out = vec4<f32>(edges, current.x, unrest, change);

    let noisy = saturate(stats.y / NOISY_DEVIATION) * held;
    let full_length = min(
        mix(mix(HISTORY_FRAMES, NOISY_HISTORY_FRAMES, noisy), CHANGING_HISTORY_FRAMES, changing),
        mix(NOISY_HISTORY_FRAMES, MOVING_HISTORY_FRAMES, 1.0 - held),
    );
    let longest = mix(
        full_length,
        max(full_length * MULTISAMPLED_HISTORY, MULTISAMPLED_LEAST_FRAMES),
        multisampled,
    );

    let locking = HOLDS && taa.cycle.x > 0.5;
    var cycle = unlocked();
    if locking {
        cycle = read_cycle(pixel);
    }
    let relit = (taa.epoch.y & 8u) != 0u;
    let unsettled = relit || speed >= CYCLE_SPEED || hidden > 0.0 || changing >= 0.5 || trust <= 0.0;
    let cycle_length = u32(taa.cycle.y);
    let sample_weight = highlight_weight(sampled, STILL_KNEE) * weight;
    let agree = CYCLE_AGREE + CYCLE_NOISE * stats.y;
    var stays = locking && !unsettled && cycle.locked;
    var waited = unlocked();
    var let_go = false;
    var kept_linear = vec3<f32>(0.0);
    var own_history = vec4<f32>(0.0);
    if stays {
        own_history = select(
            history_texel(pixel, hist_high),
            decode_history(tile_history[tile_index(vec2<i32>(local.xy) + 1)]),
            load_hist,
        );
        let own = own_history.rgb;
        let goal = read_target(pixel);
        kept_linear = own + (goal - own) / f32(max(cycle_length - cycle.count, 1u));
        cycle.sum += vec3<u32>(round(sampled * sample_weight * SUM_SCALE));
        cycle.weight += u32(round(sample_weight * WEIGHT_SCALE));
        cycle.count += 1u;
        if cycle.count >= cycle_length {
            let mean = cycle_mean(cycle, exposure);
            if cycle_apart(mean, goal, exposure) > agree {
                stays = false;
                let_go = true;
                waited.kept = true;
            }
            write_target(pixel, mean);
            cycle = Cycle(vec3<u32>(0u), 0u, true, 0u, true);
        }
    }
    if stays {
        write_cycle(pixel, cycle);
        let locked_frames = max(own_history.a, min(own_history.a + weight, longest));
        let exposed = kept_linear * exposure;
        var locked_shown = exposed;
        let locked_sharpness = settled_sharpness(locked_frames, 1.0);
        if locked_sharpness > 0.0 {
            locked_shown = sharpen(exposed, pixel, exposure, locked_sharpness, hist_origin, hist_high);
        }
        store(pixel, group.xy, exposed, locked_shown, exposure, alpha, locked_frames, next, memory_out, misses, old_misses_raw, misses_read);
        return;
    }
    if locking {
        if !unsettled && !cycle.locked && !let_go {
            waited = cycle;
            waited.sum += vec3<u32>(round(sampled * sample_weight * SUM_SCALE));
            waited.weight += u32(round(sample_weight * WEIGHT_SCALE));
            waited.count += 1u;
            if waited.count >= cycle_length {
                let mean = cycle_mean(waited, exposure);
                let agrees = waited.kept && taa.cycle.z < 0.5
                    && cycle_apart(mean, read_target(pixel), exposure) <= agree;
                write_target(pixel, mean);
                waited = Cycle(vec3<u32>(0u), 0u, agrees, 0u, true);
            }
        }
        write_cycle(pixel, waited);
    }

    let kept = min(history_frames * trust, longest - weight);
    let frames = kept + weight;
    let incoming = mix(sampled, fresh, saturate(1.0 - kept));
    let kept_color = from_perceptual(clipped);
    let blend = weight / frames;
    let knee = mix(MOVING_KNEE, STILL_KNEE, held);
    let incoming_weight = blend * highlight_weight(incoming, knee);
    let kept_weight = (1.0 - blend) * highlight_weight(kept_color, knee);
    let resolved = (incoming * incoming_weight + kept_color * kept_weight)
        / (incoming_weight + kept_weight);
    var shown = resolved;
    if !DIRECT_TONEMAP {
        let sharpness = select(settled_sharpness(frames, held), 0.0, direct_tonemap);
        if sharpness > 0.0 {
            let at = clamp(vec2<i32>(floor(history_uv * size)), vec2<i32>(0), size_i - 1);
            shown = sharpen(resolved, at, exposure, sharpness, hist_origin, hist_high);
        }
    }
    store(
        pixel,
        group.xy,
        resolved,
        shown,
        exposure,
        alpha,
        frames,
        next,
        memory_out,
        learned,
        old_misses_raw,
        misses_read,
    );
}
