struct PrefilterUniforms {
    params: vec4<f32>,
    source: vec4<f32>,
}

@group(0) @binding(0) var t_source: texture_cube<f32>;
@group(0) @binding(1) var s_source: sampler;
@group(0) @binding(2) var<uniform> prefilter: PrefilterUniforms;
@group(0) @binding(3) var t_output: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(4) var t_finer: texture_2d_array<f32>;

const PI: f32 = 3.14159265359;
fn face_direction(face: u32, s: f32, t: f32) -> vec3<f32> {
    switch face {
        case 0u: { return normalize(vec3<f32>(1.0, -t, -s)); }
        case 1u: { return normalize(vec3<f32>(-1.0, -t, s)); }
        case 2u: { return normalize(vec3<f32>(s, 1.0, t)); }
        case 3u: { return normalize(vec3<f32>(s, -1.0, -t)); }
        case 4u: { return normalize(vec3<f32>(s, -t, 1.0)); }
        default: { return normalize(vec3<f32>(-s, -t, -1.0)); }
    }
}

fn radical_inverse(bits_in: u32) -> f32 {
    var bits = bits_in;
    bits = (bits << 16u) | (bits >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(index: u32, count: u32) -> vec2<f32> {
    return vec2<f32>(f32(index) / f32(count), radical_inverse(index));
}

fn importance_sample_ggx(xi: vec2<f32>, n: vec3<f32>, roughness: f32) -> vec3<f32> {
    let a = roughness * roughness;
    let phi = 2.0 * PI * xi.x;
    let cos_theta = sqrt((1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y));
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    let local = vec3<f32>(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
    let up = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.z) > 0.999);
    let tangent = normalize(cross(up, n));
    let bitangent = cross(n, tangent);
    return normalize(tangent * local.x + bitangent * local.y + n * local.z);
}

fn d_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let a = max(roughness * roughness, 0.002);
    let a2 = a * a;
    let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(PI * d * d, 1e-7);
}

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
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
    return out;
}

const SAMPLE_COUNT: u32 = 64u;

fn filter_direction(pixel: vec2<f32>, face: u32) -> vec4<f32> {
    let size = max(prefilter.params.z, 1.0);
    let s = 2.0 * (pixel.x / size) - 1.0;
    let t = 2.0 * (pixel.y / size) - 1.0;
    let n = face_direction(face, s, t);
    let roughness = clamp(prefilter.params.y, 0.0, 1.0);
    let view = n;

    let source_size = size * exp2(prefilter.params.w);
    let texel_solid_angle = 4.0 * PI / (6.0 * source_size * source_size);
    let max_lod = prefilter.source.x;

    var color = vec3<f32>(0.0);
    var weight = 0.0;
    for (var index = 0u; index < SAMPLE_COUNT; index += 1u) {
        let xi = hammersley(index, SAMPLE_COUNT);
        let h = importance_sample_ggx(xi, n, roughness);
        let l = normalize(2.0 * dot(view, h) * h - view);
        let n_dot_l = dot(n, l);
        if n_dot_l <= 0.0 {
            continue;
        }
        let n_dot_h = clamp(dot(n, h), 0.0, 1.0);
        let v_dot_h = max(dot(view, h), 1e-4);
        let pdf = d_ggx(n_dot_h, roughness) * n_dot_h / (4.0 * v_dot_h) + 1e-4;
        let sample_solid_angle = 1.0 / (f32(SAMPLE_COUNT) * pdf);
        let lod = clamp(0.5 * log2(sample_solid_angle / texel_solid_angle), 0.0, max_lod);
        color += textureSampleLevel(t_source, s_source, l, lod).rgb * n_dot_l;
        weight += n_dot_l;
    }
    return vec4<f32>(color / max(weight, 1e-4), 1.0);
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {
    return filter_direction(in.position.xy, u32(prefilter.params.x));
}

@compute @workgroup_size(8, 8, 1)
fn filter_cube(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = u32(prefilter.params.z);
    if id.x >= size || id.y >= size { return; }
    let face = id.z + u32(prefilter.params.x);
    let color = filter_direction(vec2<f32>(id.xy) + 0.5, face);
    textureStore(t_output, vec2<i32>(id.xy), i32(face), color);
}

@compute @workgroup_size(8, 8, 1)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(t_output).xy;
    if id.x >= size.x || id.y >= size.y { return; }
    let base = vec2<i32>(id.xy) * 2;
    let layer = i32(id.z);
    let sum = textureLoad(t_finer, base, layer, 0)
        + textureLoad(t_finer, base + vec2<i32>(1, 0), layer, 0)
        + textureLoad(t_finer, base + vec2<i32>(0, 1), layer, 0)
        + textureLoad(t_finer, base + vec2<i32>(1, 1), layer, 0);
    textureStore(t_output, vec2<i32>(id.xy), layer, sum * 0.25);
}
