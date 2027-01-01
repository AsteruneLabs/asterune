struct BloomUniforms {
    threshold: vec4<f32>,
    composite: vec4<f32>,
    exposure: vec4<f32>,
    sun: vec4<f32>,
    sun_light: vec4<f32>,
}

@group(0) @binding(0) var input_texture: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> bloom: BloomUniforms;
@group(0) @binding(3) var scene_texture: texture_2d<f32>;
@group(0) @binding(4) var adapted_exposure: texture_2d<f32>;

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

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn karis_weight(color: vec3<f32>) -> f32 {
    return 1.0 / (1.0 + luminance(color) * 0.25);
}

fn shown_exposure() -> f32 {
    var exposure = bloom.exposure.x;
    if bloom.exposure.y > 0.5 {
        exposure *= exp2(textureLoad(adapted_exposure, vec2<i32>(0), 0).r);
    }
    return max(exposure, 1e-6);
}

fn soft_threshold(color: vec3<f32>) -> vec3<f32> {
    let brightness = max(color.r, max(color.g, color.b)) * shown_exposure();
    var soft = clamp(brightness - bloom.threshold.y, 0.0, bloom.threshold.z);
    soft = soft * soft * bloom.threshold.w;
    let contribution = max(brightness - bloom.threshold.x, soft) / max(brightness, 1e-5);
    return color * contribution;
}

struct Taps {
    a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>, e: vec3<f32>, f: vec3<f32>,
    g: vec3<f32>, h: vec3<f32>, i: vec3<f32>, j: vec3<f32>, k: vec3<f32>, l: vec3<f32>,
    m: vec3<f32>,
}

fn thirteen_taps(uv: vec2<f32>) -> Taps {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    var t: Taps;
    t.a = textureSample(input_texture, input_sampler, uv + texel * vec2(-2.0, 2.0)).rgb;
    t.b = textureSample(input_texture, input_sampler, uv + texel * vec2(0.0, 2.0)).rgb;
    t.c = textureSample(input_texture, input_sampler, uv + texel * vec2(2.0, 2.0)).rgb;
    t.d = textureSample(input_texture, input_sampler, uv + texel * vec2(-2.0, 0.0)).rgb;
    t.e = textureSample(input_texture, input_sampler, uv).rgb;
    t.f = textureSample(input_texture, input_sampler, uv + texel * vec2(2.0, 0.0)).rgb;
    t.g = textureSample(input_texture, input_sampler, uv + texel * vec2(-2.0, -2.0)).rgb;
    t.h = textureSample(input_texture, input_sampler, uv + texel * vec2(0.0, -2.0)).rgb;
    t.i = textureSample(input_texture, input_sampler, uv + texel * vec2(2.0, -2.0)).rgb;
    t.j = textureSample(input_texture, input_sampler, uv + texel * vec2(-1.0, 1.0)).rgb;
    t.k = textureSample(input_texture, input_sampler, uv + texel * vec2(1.0, 1.0)).rgb;
    t.l = textureSample(input_texture, input_sampler, uv + texel * vec2(-1.0, -1.0)).rgb;
    t.m = textureSample(input_texture, input_sampler, uv + texel * vec2(1.0, -1.0)).rgb;
    return t;
}

fn sun_source(uv: vec2<f32>) -> vec3<f32> {
    if bloom.sun.w < 0.5 {
        return vec3<f32>(0.0);
    }
    let aspect = bloom.composite.w;
    let per_uv = bloom.sun_light.w;
    let to_sun = vec2<f32>((uv.x - bloom.sun.x) * aspect, uv.y - bloom.sun.y) * per_uv;
    let texel = per_uv * 2.0 / f32(textureDimensions(input_texture).y);
    let sigma = max(bloom.sun.z * 0.6, texel * 0.7);
    let distance2 = dot(to_sun, to_sun);
    if distance2 > 16.0 * sigma * sigma {
        return vec3<f32>(0.0);
    }
    let radius_uv = bloom.sun.z / per_uv;
    var ring = 0.0;
    for (var k = 0u; k < 8u; k += 1u) {
        let angle = f32(k) * 0.7853982;
        let around = vec2<f32>(cos(angle) / aspect, sin(angle));
        ring += luminance(textureSampleLevel(input_texture, input_sampler, bloom.sun.xy + around * radius_uv * 4.0, 0.0).rgb);
    }
    ring = max(ring / 8.0, 1e-6);
    var seen = 0.0;
    for (var k = 0u; k < 12u; k += 1u) {
        let r = sqrt((f32(k) + 0.5) / 12.0) * 0.85;
        let angle = f32(k) * 2.3999632;
        let at = bloom.sun.xy + vec2<f32>(cos(angle) / aspect, sin(angle)) * r * radius_uv;
        let contrast = luminance(textureSampleLevel(input_texture, input_sampler, at, 0.0).rgb) / ring;
        seen += smoothstep(1.3, 2.5, contrast);
    }
    seen /= 12.0;
    let spot = exp(-distance2 / (2.0 * sigma * sigma)) / (6.2831853 * sigma * sigma);
    return bloom.sun_light.rgb * spot * seen;
}

@fragment
fn downsample_first(in: Out) -> @location(0) vec4<f32> {
    let t = thirteen_taps(in.uv);
    var group0 = (t.a + t.b + t.d + t.e) * (0.125 / 4.0);
    var group1 = (t.b + t.c + t.e + t.f) * (0.125 / 4.0);
    var group2 = (t.d + t.e + t.g + t.h) * (0.125 / 4.0);
    var group3 = (t.e + t.f + t.h + t.i) * (0.125 / 4.0);
    var group4 = (t.j + t.k + t.l + t.m) * (0.5 / 4.0);
    group0 *= karis_weight(group0);
    group1 *= karis_weight(group1);
    group2 *= karis_weight(group2);
    group3 *= karis_weight(group3);
    group4 *= karis_weight(group4);
    var sample = clamp(group0 + group1 + group2 + group3 + group4, vec3(1e-4), vec3(6e4));
    sample = soft_threshold(sample) + sun_source(in.uv);
    return vec4<f32>(sample, 1.0);
}

@fragment
fn downsample(in: Out) -> @location(0) vec4<f32> {
    let t = thirteen_taps(in.uv);
    var sample = (t.a + t.c + t.g + t.i) * 0.03125;
    sample += (t.b + t.d + t.f + t.h) * 0.0625;
    sample += (t.e + t.j + t.k + t.l + t.m) * 0.125;
    return vec4<f32>(sample, 1.0);
}

@fragment
fn upsample(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    let a = textureSample(input_texture, input_sampler, in.uv + texel * vec2(-1.0, 1.0)).rgb;
    let b = textureSample(input_texture, input_sampler, in.uv + texel * vec2(0.0, 1.0)).rgb;
    let c = textureSample(input_texture, input_sampler, in.uv + texel * vec2(1.0, 1.0)).rgb;
    let d = textureSample(input_texture, input_sampler, in.uv + texel * vec2(-1.0, 0.0)).rgb;
    let e = textureSample(input_texture, input_sampler, in.uv).rgb;
    let f = textureSample(input_texture, input_sampler, in.uv + texel * vec2(1.0, 0.0)).rgb;
    let g = textureSample(input_texture, input_sampler, in.uv + texel * vec2(-1.0, -1.0)).rgb;
    let h = textureSample(input_texture, input_sampler, in.uv + texel * vec2(0.0, -1.0)).rgb;
    let i = textureSample(input_texture, input_sampler, in.uv + texel * vec2(1.0, -1.0)).rgb;
    var sample = e * 0.25;
    sample += (b + d + f + h) * 0.125;
    sample += (a + c + g + i) * 0.0625;
    return vec4<f32>(sample, 1.0);
}

@fragment
fn composite(in: Out) -> @location(0) vec4<f32> {
    let scene = textureSample(scene_texture, input_sampler, in.uv);
    let glow = textureSample(input_texture, input_sampler, in.uv).rgb / max(bloom.composite.z, 1.0);
    let intensity = bloom.composite.x;
    if bloom.composite.y > 0.5 {
        return vec4<f32>(mix(scene.rgb, glow, clamp(intensity, 0.0, 1.0)), scene.a);
    }
    return vec4<f32>(scene.rgb + glow * intensity, scene.a);
}
