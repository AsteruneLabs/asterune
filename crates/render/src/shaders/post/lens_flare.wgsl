struct Flare {
    threshold: vec4<f32>,
    exposure: vec4<f32>,
    flare: vec4<f32>,
    color: vec4<f32>,
    display: vec4<f32>,
    blur: vec4<f32>,
    sun: vec4<f32>,
    sun_light: vec4<f32>,
}

@group(0) @binding(0) var input_texture: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> flare: Flare;
@group(0) @binding(3) var adapted_exposure: texture_2d<f32>;
@group(0) @binding(4) var ghost_texture: texture_2d<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2<f32>, 3>(vec2(-1.0, -3.0), vec2(3.0, 1.0), vec2(-1.0, 1.0));
    var out: Out;
    out.position = vec4(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2(0.5, -0.5) + 0.5;
    return out;
}

fn shown_exposure() -> f32 {
    var exposure = flare.exposure.x;
    if flare.exposure.y > 0.5 {
        exposure *= exp2(textureLoad(adapted_exposure, vec2<i32>(0), 0).r);
    }
    return max(exposure, 1e-6);
}

fn soft_threshold(color: vec3<f32>) -> vec3<f32> {
    let brightness = max(color.r, max(color.g, color.b)) * shown_exposure();
    var soft = clamp(brightness - flare.threshold.y, 0.0, flare.threshold.z);
    soft = soft * soft * flare.threshold.w;
    let contribution = max(brightness - flare.threshold.x, soft) / max(brightness, 1e-5);
    return color * contribution;
}

fn in_view(uv: vec2<f32>) -> bool {
    return all(uv >= flare.display.xy) && all(uv <= flare.display.xy + flare.display.zw);
}

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn sun_source(uv: vec2<f32>) -> vec3<f32> {
    if flare.sun.w < 0.5 {
        return vec3<f32>(0.0);
    }
    let aspect = flare.flare.w;
    let per_uv = flare.sun_light.w;
    let to_sun = vec2<f32>((uv.x - flare.sun.x) * aspect, uv.y - flare.sun.y) / flare.display.w * per_uv;
    let quarter_texel = per_uv * flare.display.w / f32(textureDimensions(input_texture).y) * 4.0;
    let sigma = max(flare.sun.z * 0.6, quarter_texel * 0.7);
    let distance2 = dot(to_sun, to_sun);
    if distance2 > 16.0 * sigma * sigma {
        return vec3<f32>(0.0);
    }
    let radius_uv = flare.sun.z / per_uv * flare.display.w;
    let center = flare.sun.xy;
    var ring = 0.0;
    for (var k = 0u; k < 8u; k += 1u) {
        let angle = f32(k) * 0.7853982;
        let around = vec2<f32>(cos(angle) / aspect, sin(angle));
        ring += luminance(textureSampleLevel(input_texture, input_sampler, center + around * radius_uv * 4.0, 0.0).rgb);
    }
    ring = max(ring / 8.0, 1e-6);
    var seen = 0.0;
    for (var k = 0u; k < 12u; k += 1u) {
        let r = sqrt((f32(k) + 0.5) / 12.0) * 0.85;
        let angle = f32(k) * 2.3999632;
        let at = center + vec2<f32>(cos(angle) / aspect, sin(angle)) * r * radius_uv;
        let contrast = luminance(textureSampleLevel(input_texture, input_sampler, at, 0.0).rgb) / ring;
        seen += smoothstep(1.3, 2.5, contrast);
    }
    seen /= 12.0;
    let spot = exp(-distance2 / (2.0 * sigma * sigma)) / (6.2831853 * sigma * sigma);
    return flare.sun_light.rgb * spot * seen;
}

@fragment
fn fs_prefilter(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i += 1u) {
        let offset = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
        let at = in.uv + offset * texel;
        if in_view(at) {
            sum += min(textureSampleLevel(input_texture, input_sampler, at, 0.0).rgb, vec3<f32>(6e4));
        }
    }
    return vec4<f32>(soft_threshold(sum * 0.25) + sun_source(in.uv), 1.0);
}

@fragment
fn fs_blur(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    let step = flare.blur.xy * texel;
    var sum = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0).rgb * 0.2270270;
    sum += textureSampleLevel(input_texture, input_sampler, in.uv + step * 1.3846154, 0.0).rgb * 0.3162162;
    sum += textureSampleLevel(input_texture, input_sampler, in.uv - step * 1.3846154, 0.0).rgb * 0.3162162;
    sum += textureSampleLevel(input_texture, input_sampler, in.uv + step * 3.2307692, 0.0).rgb * 0.0702703;
    sum += textureSampleLevel(input_texture, input_sampler, in.uv - step * 3.2307692, 0.0).rgb * 0.0702703;
    return vec4<f32>(sum, 1.0);
}

@fragment
fn fs_downsample(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i += 1u) {
        let offset = vec2<f32>(f32(i & 1u), f32(i >> 1u)) - 0.5;
        sum += textureSampleLevel(input_texture, input_sampler, in.uv + offset * texel, 0.0).rgb;
    }
    return vec4<f32>(sum * 0.25, 1.0);
}

const GHOSTS: u32 = 7u;
const GHOST_PLACES: array<f32, 7> = array<f32, 7>(-0.25, -0.6, -1.0, -1.45, -2.1, 0.45, 0.85);
const GHOST_TINTS: array<vec3<f32>, 7> = array<vec3<f32>, 7>(
    vec3<f32>(0.92, 0.82, 1.00),
    vec3<f32>(0.82, 1.00, 0.86),
    vec3<f32>(1.00, 0.88, 0.72),
    vec3<f32>(0.78, 0.87, 1.00),
    vec3<f32>(0.88, 1.00, 0.95),
    vec3<f32>(1.00, 0.84, 0.82),
    vec3<f32>(0.84, 0.88, 1.00),
);
const GHOST_STRENGTHS: array<f32, 7> = array<f32, 7>(1.0e-4, 1.6e-4, 3.0e-4, 4.5e-4, 6.0e-4, 1.2e-4, 1.8e-4);
const GHOST_DEFOCUS: array<f32, 7> = array<f32, 7>(0.010, 0.016, 0.024, 0.032, 0.045, 0.014, 0.022);
const GHOST_TAPS: u32 = 12u;
const HALO_RADIUS: f32 = 0.42;
const HALO_WIDTH: f32 = 0.05;
const HALO_STRENGTH: f32 = 4.0e-4;
const HALO_TAPS: u32 = 24u;
const HALO_REACH: f32 = 0.95;

fn view_window(uv: vec2<f32>) -> f32 {
    let local = (uv - flare.display.xy) / flare.display.zw;
    let edge = min(min(local.x, 1.0 - local.x), min(local.y, 1.0 - local.y));
    return smoothstep(0.0, 0.12, edge);
}

fn veil_at(uv: vec2<f32>) -> vec3<f32> {
    return veil_level(uv, 0.0);
}

fn veil_level(uv: vec2<f32>, level: f32) -> vec3<f32> {
    return textureSampleLevel(input_texture, input_sampler, uv, level).rgb * view_window(uv);
}

@fragment
fn fs_features(in: Out) -> @location(0) vec4<f32> {
    let center = flare.display.xy + flare.display.zw * 0.5;
    let from_center = in.uv - center;
    let aspect = flare.flare.w;
    var light = vec3<f32>(0.0);
    var places = GHOST_PLACES;
    var tints = GHOST_TINTS;
    var strengths = GHOST_STRENGTHS;
    var defocus = GHOST_DEFOCUS;
    for (var i = 0u; i < GHOSTS; i += 1u) {
        let place = places[i];
        let back = from_center / place;
        let reach = defocus[i] / abs(place) * flare.display.w;
        let texels = reach * f32(textureDimensions(input_texture).y);
        let level = clamp(log2(max(texels / 3.0, 1.0)), 0.0, f32(textureNumLevels(input_texture) - 1u));
        var sum = vec3<f32>(0.0);
        for (var k = 0u; k < GHOST_TAPS; k += 1u) {
            let r = sqrt((f32(k) + 0.5) / f32(GHOST_TAPS));
            let angle = f32(k) * 2.3999632;
            let offset = vec2<f32>(cos(angle) / aspect, sin(angle)) * r * reach;
            sum += veil_level(center + back + offset, level);
        }
        light += sum / f32(GHOST_TAPS) * tints[i] * (strengths[i] / (place * place));
    }
    let across = vec2<f32>(from_center.x * aspect, from_center.y) / flare.display.w;
    let radius = length(across);
    if flare.flare.y > 0.0 && radius > 1e-4 {
        let ring = exp(-pow((radius - HALO_RADIUS) / HALO_WIDTH, 2.0));
        if ring > 1e-3 {
            let direction = -across / radius;
            let shade = clamp((radius - HALO_RADIUS) / HALO_WIDTH * 0.5 + 0.5, 0.0, 1.0);
            let tint = mix(vec3<f32>(1.0, 0.85, 0.72), vec3<f32>(0.78, 0.88, 1.0), shade);
            var gathered = vec3<f32>(0.0);
            for (var k = 0u; k < HALO_TAPS; k += 1u) {
                let out = (f32(k) + 0.5) / f32(HALO_TAPS) * HALO_REACH;
                let at = direction * out;
                gathered += veil_at(center + vec2<f32>(at.x / aspect, at.y) * flare.display.w);
            }
            light += gathered * (HALO_REACH / f32(HALO_TAPS)) * ring * tint * HALO_STRENGTH * flare.flare.y;
        }
    }
    let dirt_strength = flare.flare.z;
    if dirt_strength > 0.0 {
        let dirt = lens_dirt(in.uv) * dirt_strength;
        let veil = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0).rgb;
        light += (light * 2.0 + veil * DIRT_VEIL) * dirt;
    }
    return vec4<f32>(light, 1.0);
}

fn dirt_hash(p: vec2<f32>) -> vec2<f32> {
    var q = vec2<u32>(vec2<i32>(p) + vec2<i32>(32768));
    q = q * vec2<u32>(1664525u, 1013904223u);
    q.x += q.y * 1664525u;
    q.y += q.x * 1664525u;
    q ^= q >> vec2<u32>(16u);
    q.x += q.y * 1664525u;
    q.y += q.x * 1664525u;
    q ^= q >> vec2<u32>(16u);
    return vec2<f32>(q & vec2<u32>(0xffffu)) / 65535.0;
}

fn lens_dirt(uv: vec2<f32>) -> f32 {
    let aspect = flare.flare.w;
    let at = vec2<f32>((uv.x - flare.display.x) / flare.display.z * aspect, (uv.y - flare.display.y) / flare.display.w);
    var dirt = 0.0;
    var scales = array<f32, 3>(5.0, 11.0, 23.0);
    var weights = array<f32, 3>(0.55, 0.35, 0.25);
    for (var layer = 0u; layer < 3u; layer += 1u) {
        let p = at * scales[layer] + vec2<f32>(f32(layer) * 7.31, f32(layer) * 3.17);
        let cell = floor(p);
        for (var n = 0u; n < 9u; n += 1u) {
            let neighbour = cell + vec2<f32>(f32(n % 3u) - 1.0, f32(n / 3u) - 1.0);
            let h = dirt_hash(neighbour + f32(layer) * 101.0);
            let g = dirt_hash(neighbour * 1.7 + vec2<f32>(57.0, 113.0) + f32(layer) * 31.0);
            if g.x < 0.55 {
                continue;
            }
            let speck = neighbour + h;
            let radius = mix(0.12, 0.42, g.y);
            let d = length(p - speck);
            dirt += weights[layer] * (g.x - 0.55) * 2.2 * (1.0 - smoothstep(radius * 0.4, radius, d));
        }
    }
    let smudge = dirt_hash(floor(at * 1.6));
    let wipe = 1.0 - smoothstep(0.0, 0.6, length(fract(at * 1.6) - smudge));
    dirt += wipe * 0.25;
    return dirt;
}

const DIRT_VEIL: f32 = 2.0e-3;

@fragment
fn fs_composite(in: Out) -> @location(0) vec4<f32> {
    let scene = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0);
    if !in_view(in.uv) {
        return scene;
    }
    let lens = textureSampleLevel(ghost_texture, input_sampler, in.uv, 0.0).rgb;
    return vec4<f32>(scene.rgb + lens * flare.color.rgb * flare.flare.x, scene.a);
}
