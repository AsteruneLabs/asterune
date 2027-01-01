struct ImpostorView { view_proj: mat4x4<f32> }

@group(0) @binding(0) var<uniform> impostor_view: ImpostorView;
@group(1) @binding(1) var t_diffuse: texture_2d<f32>;
@group(1) @binding(2) var s_diffuse: sampler;

struct CaptureIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(15) color: vec4<f32>,
}

struct CaptureOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
}

struct CaptureTargets {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

const CAPTURE_SAMPLES: f32 = 4.0;
override CAPTURE_SAMPLE: u32 = 0u;

fn covered_samples(cover: f32, pixel: vec2<u32>) -> u32 {
    let order = array<f32, 4>(0.125, 0.625, 0.875, 0.375);
    return u32(cover * CAPTURE_SAMPLES + order[(pixel.x & 1u) + (pixel.y & 1u) * 2u]);
}

@vertex
fn vs_capture(in: CaptureIn) -> CaptureOut {
    var out: CaptureOut;
    let world = mesh.model * vec4<f32>(in.position, 1.0);
    out.clip = impostor_view.view_proj * world;
    let scale = vec3<f32>(length(mesh.model[0].xyz), length(mesh.model[1].xyz), length(mesh.model[2].xyz));
    let basis = mat3x3<f32>(mesh.model[0].xyz, mesh.model[1].xyz, mesh.model[2].xyz);
    out.normal = basis * (in.normal / max(scale * scale, vec3<f32>(1e-8)));
    out.uv = in.uv * mesh.uv_scale;
    out.color = mesh.base_color * in.color;
    return out;
}

@fragment
fn fs_capture(in: CaptureOut) -> CaptureTargets {
    return capture_targets(in);
}

fn capture_targets(in: CaptureOut) -> CaptureTargets {
    var color = in.color;
    let material = material_entry(mesh.material);
    let maps = mesh.use_texture >> 1u;
    if (mesh.use_texture & 1u) != 0u {
        color *= textureSample(t_diffuse, s_diffuse, in.uv);
    } else if material.model == MATERIAL_MODEL_PACK && material.picture_mean.w > 0.0 && (maps & 16u) == 0u {
        let mean = material.picture_mean;
        let reference = max(mix(vec3<f32>(mean.w), mean.rgb, material.color_influence), vec3<f32>(0.02));
        color = vec4<f32>(mean.rgb * mix(vec3<f32>(1.0), color.rgb / reference, material.color_influence), color.a);
    }
    var cover = 1.0;
    if ((maps >> 6u) & 3u) == 2u {
        cover = clamp(color.a / max(f32((maps >> 8u) & 65535u) / 32767.0, 1e-3), 0.0, 1.0);
    }
    if CAPTURE_SAMPLE >= covered_samples(cover, vec2<u32>(in.clip.xy)) {
        discard;
    }
    var out: CaptureTargets;
    out.albedo = vec4<f32>(min(color.rgb * material.tint.rgb, vec3<f32>(1.0)), 1.0);
    out.normal = vec4<f32>(normalize(in.normal) * 0.5 + vec3<f32>(0.5), 1.0 - in.clip.z);
    return out;
}

struct MaskedTargets {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

@fragment
fn fs_capture_masked(in: CaptureOut) -> MaskedTargets {
    let targets = capture_targets(in);
    return MaskedTargets(targets.albedo, targets.normal, 1u << CAPTURE_SAMPLE);
}
