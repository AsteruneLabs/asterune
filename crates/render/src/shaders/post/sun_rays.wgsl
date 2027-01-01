struct Rays {
    sun: vec4<f32>,
    world: vec4<f32>,
    display: vec4<f32>,
    exposure: vec4<f32>,
    blur: vec4<f32>,
    light: vec4<f32>,
}

@group(0) @binding(0) var t_input: texture_2d<f32>;
@group(0) @binding(1) var s_linear: sampler;
@group(0) @binding(2) var<uniform> rays: Rays;
@group(0) @binding(3) var t_depth: texture_depth_multisampled_2d;
@group(0) @binding(4) var t_adapted: texture_2d<f32>;
@group(0) @binding(5) var t_shafts: texture_2d<f32>;

const TAPS: i32 = 12;
const SOURCE_CEILING: f32 = 2.0;
const COVER: vec2<f32> = vec2<f32>(0.02, 0.35);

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

fn max3(value: vec3<f32>) -> f32 {
    return max(value.r, max(value.g, value.b));
}

fn shown_exposure() -> f32 {
    var exposure = rays.exposure.x;
    if rays.exposure.y > 0.5 {
        exposure *= exp2(textureLoad(t_adapted, vec2<i32>(0), 0).r);
    }
    return clamp(exposure, 1e-6, 1e6);
}

fn open_sky(uv: vec2<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(t_depth));
    let at = vec2<i32>((uv * rays.world.xy + rays.world.zw) * vec2<f32>(size));
    let pixel = clamp(at, vec2<i32>(0), size - 1);
    var nearest = 0.0;
    for (var sample = 0; sample < SCENE_SAMPLES; sample += 1) {
        nearest = max(nearest, textureLoad(t_depth, pixel, sample));
    }
    return select(0.0, 1.0, nearest <= 0.0);
}

@fragment
fn fs_source(in: Out) -> @location(0) vec4<f32> {
    let low = rays.display.xy;
    let high = rays.display.xy + rays.display.zw;
    if any(in.uv < low) || any(in.uv > high) {
        return vec4<f32>(0.0);
    }
    let from_sun = (in.uv - rays.sun.xy) / rays.display.zw * vec2<f32>(rays.sun.z, 1.0);
    let reach = max(rays.exposure.z, 1e-3);
    let r2 = dot(from_sun, from_sun) / (reach * reach);
    if r2 > 12.0 {
        return vec4<f32>(0.0);
    }
    let texel = 1.0 / vec2<f32>(textureDimensions(t_input));
    var light = vec3<f32>(0.0);
    for (var corner = 0; corner < 4; corner += 1) {
        let offset = (vec2<f32>(f32(corner & 1), f32(corner >> 1u)) - 0.5) * texel;
        let uv = clamp(in.uv + offset, low, high);
        light += textureSampleLevel(t_input, s_linear, uv, 0.0).rgb * open_sky(uv);
    }
    let exposure = shown_exposure();
    let sky = max3(max(light * 0.25, vec3<f32>(0.0))) * exposure;
    let open = smoothstep(COVER.x, COVER.y, sky);
    let sun = rays.light.rgb * exposure;
    let compressed = sun / (1.0 + max3(sun) / SOURCE_CEILING);
    let falloff = exp(-r2);
    return vec4<f32>(compressed * open * falloff, 1.0);
}

@fragment
fn fs_blur(in: Out) -> @location(0) vec4<f32> {
    let from_sun = in.uv - rays.sun.xy;
    let step = rays.blur.x / f32(TAPS);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var tap = 0; tap < TAPS; tap += 1) {
        let along = step * f32(tap);
        let weight = exp(-rays.blur.y * along);
        let uv = rays.sun.xy + from_sun * exp(-along);
        sum += textureSampleLevel(t_input, s_linear, uv, 0.0).rgb * weight;
        total += weight;
    }
    return vec4<f32>(sum / total, 1.0);
}

@fragment
fn fs_composite(in: Out) -> @location(0) vec4<f32> {
    let scene = textureSampleLevel(t_input, s_linear, in.uv, 0.0);
    let shafts = textureSampleLevel(t_shafts, s_linear, in.uv, 0.0).rgb;
    let strength = rays.sun.w * rays.exposure.w / shown_exposure();
    return vec4<f32>(scene.rgb + shafts * strength, scene.a);
}
