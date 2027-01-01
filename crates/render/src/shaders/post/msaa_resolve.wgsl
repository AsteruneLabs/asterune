struct ResolveUniforms {
    exposure: vec4<f32>,
}

@group(0) @binding(0) var<uniform> resolve: ResolveUniforms;
@group(0) @binding(1) var t_color: texture_multisampled_2d<f32>;
@group(0) @binding(2) var t_depth: texture_depth_multisampled_2d;
@group(0) @binding(3) var t_surface: texture_multisampled_2d<u32>;
@group(0) @binding(4) var t_motion: texture_multisampled_2d<f32>;
@group(0) @binding(5) var t_adapted_a: texture_2d<f32>;
@group(0) @binding(6) var t_adapted_b: texture_2d<f32>;
//REFLECTIONS @group(0) @binding(7) var t_reflection: texture_multisampled_2d<f32>;

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const ON_SURFACE: f32 = 0.015;

struct Resolved {
    @builtin(frag_depth) depth: f32,
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @location(2) motion: vec4<f32>,
//REFLECTIONS     @location(3) reflection: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(positions[vertex_index], 0.0, 1.0);
}

fn frame_exposure() -> f32 {
    var exposure = resolve.exposure.x;
    if resolve.exposure.y > 0.5 {
        var adapted = textureLoad(t_adapted_a, vec2<i32>(0), 0).r;
        if resolve.exposure.z > 0.5 {
            adapted = textureLoad(t_adapted_b, vec2<i32>(0), 0).r;
        }
        exposure *= exp2(adapted);
    }
    return clamp(exposure, 1e-6, 1e6);
}

@fragment
fn fs_resolve(@builtin(position) position: vec4<f32>) -> Resolved {
    let pixel = vec2<i32>(position.xy);
    let samples = i32(textureNumSamples(t_color));
    let exposure = frame_exposure();
    var nearest = 0;
    var nearest_depth = -1.0;
    var farthest = 0;
    var farthest_depth = 2.0;
    var weighted = vec3<f32>(0.0);
    var weights = 0.0;
    var alpha = 0.0;
    for (var index = 0; index < samples; index += 1) {
        let depth = textureLoad(t_depth, pixel, index);
        if depth > nearest_depth {
            nearest_depth = depth;
            nearest = index;
        }
        if depth < farthest_depth {
            farthest_depth = depth;
            farthest = index;
        }
        let color = textureLoad(t_color, pixel, index);
        let rgb = max(color.rgb, vec3<f32>(0.0));
        let weight = 1.0 / (1.0 + dot(rgb, LUMA) * exposure);
        weighted += rgb * weight;
        weights += weight;
        alpha += color.a;
    }
    var shown = nearest;
    if nearest_depth - farthest_depth <= ON_SURFACE * nearest_depth {
        shown = farthest;
    }
    var out: Resolved;
    out.depth = textureLoad(t_depth, pixel, shown);
    out.color = vec4<f32>(weighted / weights, alpha / f32(samples));
    out.surface = textureLoad(t_surface, pixel, shown);
    out.motion = textureLoad(t_motion, pixel, nearest);
//REFLECTIONS     out.reflection = textureLoad(t_reflection, pixel, shown);
    return out;
}
