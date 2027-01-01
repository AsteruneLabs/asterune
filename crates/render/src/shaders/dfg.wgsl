const SAMPLES: u32 = 512u;
const TABLE_SIZE: f32 = 64.0;
const PI: f32 = 3.14159265359;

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

fn radical_inverse(bits_in: u32) -> f32 {
    var bits = (bits_in << 16u) | (bits_in >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn sample_ggx(index: u32, alpha: f32) -> vec3<f32> {
    let u = vec2<f32>(f32(index) / f32(SAMPLES), radical_inverse(index));
    let phi = 2.0 * PI * u.x;
    let cos_theta = sqrt((1.0 - u.y) / (1.0 + (alpha * alpha - 1.0) * u.y));
    let sin_theta = sqrt(1.0 - cos_theta * cos_theta);
    return vec3<f32>(cos(phi) * sin_theta, sin(phi) * sin_theta, cos_theta);
}

fn visibility(n_dot_v: f32, n_dot_l: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let lambda_v = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2);
    let lambda_l = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2);
    return 0.5 / max(lambda_v + lambda_l, 1e-6);
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec2<f32> {
    let coordinate = (in.position.xy - 0.5) / (TABLE_SIZE - 1.0);
    let n_dot_v = max(coordinate.x, 1e-4);
    let roughness = coordinate.y;
    let alpha = max(roughness * roughness, 0.002);
    let view = vec3<f32>(sqrt(1.0 - n_dot_v * n_dot_v), 0.0, n_dot_v);
    var scale = 0.0;
    var bias = 0.0;
    for (var index = 0u; index < SAMPLES; index += 1u) {
        let half_vector = sample_ggx(index, alpha);
        let light = 2.0 * dot(view, half_vector) * half_vector - view;
        let n_dot_l = light.z;
        if n_dot_l <= 0.0 {
            continue;
        }
        let n_dot_h = max(half_vector.z, 0.0);
        let v_dot_h = max(dot(view, half_vector), 0.0);
        let weight = 4.0 * visibility(n_dot_v, n_dot_l, alpha) * n_dot_l * v_dot_h / max(n_dot_h, 1e-6);
        let fresnel = pow(1.0 - v_dot_h, 5.0);
        scale += (1.0 - fresnel) * weight;
        bias += fresnel * weight;
    }
    return vec2<f32>(scale, bias) / f32(SAMPLES);
}
