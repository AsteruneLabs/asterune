struct TonemapUniforms {
    params: vec4<f32>,
    local: vec4<f32>,
    local_grid: vec4<f32>,
    white_balance: mat3x3<f32>,
    world: vec4<f32>,
}

@group(0) @binding(0) var t_scene: texture_2d<f32>;
@group(0) @binding(1) var s_scene: sampler;
@group(0) @binding(2) var<uniform> tonemap: TonemapUniforms;
@group(0) @binding(3) var t_adapted: texture_2d<f32>;
@group(0) @binding(6) var t_local_grid: texture_3d<f32>;
@group(0) @binding(7) var t_local_blurred: texture_2d<f32>;
@group(0) @binding(8) var s_local: sampler;
@group(0) @binding(9) var t_history: texture_2d<u32>;
@group(0) @binding(10) var t_dilated: texture_2d<f32>;

// Must match `local_exposure.wgsl`.
const LOCAL_GRID_W: f32 = 128.0;
const LOCAL_GRID_H: f32 = 72.0;
const LOCAL_BINS: f32 = 24.0;
const LOCAL_LOG_MIN: f32 = -12.0;
const LOCAL_LOG_RANGE: f32 = 18.0;

fn local_exposure(pixel: vec2<i32>, luminance: f32) -> f32 {
    if tonemap.local_grid.w < 0.5 {
        return 1.0;
    }
    let log_luminance = log2(max(luminance, 1e-8));
    let cell = tonemap.local_grid.x;
    let cells = (vec2<f32>(pixel) + vec2<f32>(0.5)) / cell;
    let uv = clamp(cells, vec2<f32>(0.5), tonemap.local_grid.yz - vec2<f32>(0.5))
        / vec2<f32>(LOCAL_GRID_W, LOCAL_GRID_H);
    let bin = clamp(
        (log_luminance - LOCAL_LOG_MIN) / LOCAL_LOG_RANGE * LOCAL_BINS,
        0.5,
        LOCAL_BINS - 0.5,
    );
    let grid = textureSampleLevel(t_local_grid, s_local, vec3<f32>(uv, bin / LOCAL_BINS), 0.0).xy;
    var base = log_luminance;
    if grid.y > 1e-5 {
        base = LOCAL_LOG_MIN + grid.x / grid.y;
    }
    let blurred = textureSampleLevel(t_local_blurred, s_local, uv, 0.0).r;
    base = mix(base, blurred, tonemap.local.w);
    let middle = log2(0.18 * max(tonemap.params.x, 1e-4));
    let detail = log_luminance - base;
    let centred = base - middle;
    let contrast = select(tonemap.local.y, tonemap.local.x, centred > 0.0);
    let wanted = middle + centred * contrast + detail * tonemap.local.z;
    return exp2(clamp(wanted - log_luminance, -6.0, 6.0));
}

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> FullscreenOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    var out: FullscreenOut;
    out.position = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    out.uv = out.position.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    return out;
}

fn display_rgb(scene: vec3<f32>, pixel: vec2<i32>, exposure: f32) -> vec3<f32> {
    var exposed = max(tonemap.white_balance * max(scene, vec3<f32>(0.0)), vec3<f32>(0.0)) * exposure;
    exposed *= local_exposure(pixel, dot(exposed, vec3<f32>(0.2126, 0.7152, 0.0722)));
    return clamp(tonemap_curve(exposed, u32(tonemap.params.y)), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn display(pixel: vec2<i32>, exposure: f32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(t_scene));
    let scene = textureLoad(t_scene, clamp(pixel, vec2<i32>(0), size - 1), 0).rgb;
    return display_rgb(scene, pixel, exposure);
}

/// RCAS sharpening adapted from Bevy's `robust_contrast_adaptive_sharpening.wesl` (MIT).
fn sharpen(center: vec3<f32>, pixel: vec2<i32>, exposure: f32, amount: f32) -> vec3<f32> {
    let b = display(pixel + vec2<i32>(0, -1), exposure);
    let d = display(pixel + vec2<i32>(-1, 0), exposure);
    let f = display(pixel + vec2<i32>(1, 0), exposure);
    let h = display(pixel + vec2<i32>(0, 1), exposure);
    let ring_min = min(min(b, d), min(f, h));
    let ring_max = max(max(b, d), max(f, h));
    let limit = 0.1875;
    let peak = vec2<f32>(1.0, -4.0);
    let hit_min = min(ring_min, center) / (4.0 * ring_max + 1e-5);
    let hit_max = (peak.x - max(ring_max, center)) / min(peak.y + 4.0 * ring_min, vec3<f32>(-1e-5));
    let lobe_rgb = max(-hit_min, hit_max);
    var lobe = max(-limit, min(0.0, max(lobe_rgb.r, max(lobe_rgb.g, lobe_rgb.b)))) * amount;
    let luma = vec3<f32>(0.5, 1.0, 0.5);
    let b_l = dot(b, luma);
    let d_l = dot(d, luma);
    let e_l = dot(center, luma);
    let f_l = dot(f, luma);
    let h_l = dot(h, luma);
    let noise = saturate(
        abs(0.25 * (b_l + d_l + f_l + h_l) - e_l)
            / max(max(max(b_l, d_l), max(f_l, h_l)) - min(min(b_l, d_l), min(f_l, h_l)), 1e-5),
    );
    lobe *= 1.0 - 0.5 * noise;
    return (lobe * (b + d + f + h) + center) / (4.0 * lobe + 1.0);
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let scene = textureLoad(t_scene, pixel, 0);
    var exposure = tonemap.params.x;
    if tonemap.params.z > 0.5 {
        exposure *= exp2(textureSample(t_adapted, s_scene, vec2<f32>(0.5)).r);
    }
    var mapped = display_rgb(scene.rgb, pixel, exposure);
    let sharpness = tonemap.params.w;
    if sharpness > 0.0 {
        mapped = sharpen(mapped, pixel, exposure, sharpness);
    }
    let encoded = linear_to_srgb(clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0)));
    let dithered = encoded + vec3<f32>(dither(in.position.xy));
    return vec4<f32>(
        srgb_to_linear(clamp(dithered, vec3<f32>(0.0), vec3<f32>(1.0))),
        scene.a,
    );
}

// Must match `encode_history` / `decode_history` in `temporal_resolve.wgsl`.
const HISTORY_EXPONENT: i32 = 27;
const HISTORY_FRAME_STEPS: f32 = 20.0;

fn decode_history(stored: vec2<u32>) -> vec4<f32> {
    let scale = bitcast<f32>(((stored.y >> 26u) + u32(112 - HISTORY_EXPONENT)) << 23u);
    let channels = vec3<u32>(stored.x & 0xffffu, stored.x >> 16u, stored.y & 0xffffu);
    return vec4<f32>(vec3<f32>(channels) * scale, f32((stored.y >> 16u) & 1023u) / HISTORY_FRAME_STEPS);
}

fn max3_rgb(v: vec3<f32>) -> f32 {
    return max(v.r, max(v.g, v.b));
}

fn compress_hdr(exposed: vec3<f32>) -> vec3<f32> {
    return exposed / (max3_rgb(exposed) + 1.0);
}

fn expand_hdr(compressed: vec3<f32>) -> vec3<f32> {
    return min(compressed / max(1.0 - max3_rgb(compressed), 1e-6), vec3<f32>(65504.0));
}

fn decode_history_exposed(stored: vec2<u32>, exposure: f32) -> vec3<f32> {
    let scale = bitcast<f32>(((stored.y >> 26u) + u32(112 - HISTORY_EXPONENT)) << 23u) * exposure;
    let channels = vec3<u32>(stored.x & 0xffffu, stored.x >> 16u, stored.y & 0xffffu);
    return vec3<f32>(channels) * scale;
}

fn sharpen_history(
    centre: vec3<f32>,
    raw_e: vec2<u32>,
    pixel: vec2<i32>,
    high: vec2<i32>,
    exposure: f32,
    amount: f32,
) -> vec3<f32> {
    let rb = textureLoad(t_history, clamp(pixel + vec2<i32>(0, -1), vec2<i32>(0), high), 0).xy;
    let rd = textureLoad(t_history, clamp(pixel + vec2<i32>(-1, 0), vec2<i32>(0), high), 0).xy;
    let rf = textureLoad(t_history, clamp(pixel + vec2<i32>(1, 0), vec2<i32>(0), high), 0).xy;
    let rh = textureLoad(t_history, clamp(pixel + vec2<i32>(0, 1), vec2<i32>(0), high), 0).xy;
    let mask = vec2<u32>(0xffffffffu, 0xfc00ffffu);
    let e_rgb = raw_e & mask;
    if all((rb & mask) == e_rgb)
        && all((rd & mask) == e_rgb)
        && all((rf & mask) == e_rgb)
        && all((rh & mask) == e_rgb)
    {
        return centre;
    }
    let e = compress_hdr(centre);
    let b = compress_hdr(decode_history_exposed(rb, exposure));
    let d = compress_hdr(decode_history_exposed(rd, exposure));
    let f = compress_hdr(decode_history_exposed(rf, exposure));
    let h = compress_hdr(decode_history_exposed(rh, exposure));
    let ring_min = min(min(b, d), min(f, h));
    let ring_max = max(max(b, d), max(f, h));
    let hit_min = min(ring_min, e) / (4.0 * ring_max + 1e-5);
    let hit_max = (1.0 - max(ring_max, e)) / min(4.0 * ring_min - 4.0, vec3<f32>(-1e-5));
    let lobe_rgb = max(-hit_min, hit_max);
    var lobe = max(-0.1875, min(0.0, max3_rgb(lobe_rgb))) * amount;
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
    return expand_hdr((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0));
}

fn pixel_speed(at: vec2<f32>) -> f32 {
    let high = vec2<i32>(textureDimensions(t_dilated)) - vec2<i32>(1);
    let texel = clamp(vec2<i32>(floor(at * tonemap.world.xy + tonemap.world.zw)), vec2<i32>(0), high);
    let motion = textureLoad(t_dilated, texel, 0).rg / tonemap.world.xy;
    return length(motion * vec2<f32>(textureDimensions(t_history)));
}

// Must match `settled_sharpness` and its constants in `temporal_resolve.wgsl`.
fn settled_sharpness(frames: f32, speed: f32) -> f32 {
    let held = 1.0 - smoothstep(0.05, 0.5, speed);
    let still = 0.65 * saturate((frames - tonemap.local.x) / 8.0);
    let moving = 0.3 * saturate(frames / 4.0);
    return mix(moving, still, held);
}

@fragment
fn fs_history(in: FullscreenOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let high = vec2<i32>(textureDimensions(t_history)) - vec2<i32>(1);
    let raw_xy = textureLoad(t_history, clamp(pixel, vec2<i32>(0), high), 0).xy;
    let raw = decode_history(raw_xy);
    var exposure = tonemap.params.x;
    if tonemap.params.z > 0.5 {
        exposure *= exp2(textureSample(t_adapted, s_scene, vec2<f32>(0.5)).r);
    }
    var exposed = max(raw.rgb, vec3<f32>(0.0)) * exposure;
    let sharpen_scale = tonemap.params.w;
    if sharpen_scale > 0.0 {
        let amount = settled_sharpness(raw.a, pixel_speed(in.position.xy)) * sharpen_scale;
        if amount > 0.0 {
            exposed = sharpen_history(exposed, raw_xy, pixel, high, exposure, amount);
        }
    }
    exposed = max(tonemap.white_balance * exposed, vec3<f32>(0.0));
    let mapped = clamp(tonemap_curve(exposed, u32(tonemap.params.y)), vec3<f32>(0.0), vec3<f32>(1.0));
    let encoded = linear_to_srgb(mapped);
    let dithered = encoded + vec3<f32>(dither(in.position.xy));
    return vec4<f32>(
        srgb_to_linear(clamp(dithered, vec3<f32>(0.0), vec3<f32>(1.0))),
        1.0,
    );
}
