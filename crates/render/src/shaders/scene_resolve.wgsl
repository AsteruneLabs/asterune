struct SceneResolveUniforms {
    params: vec4<f32>,
}

@group(0) @binding(0) var t_scene: texture_2d<f32>;
@group(0) @binding(1) var s_scene: sampler;
@group(0) @binding(2) var<uniform> resolve: SceneResolveUniforms;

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
    out.uv = (out.position.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5)) * resolve.params.xy;
    return out;
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {
    let scene = textureSample(t_scene, s_scene, in.uv);
    let exposed = max(scene.rgb, vec3<f32>(0.0)) * resolve.params.z;
    let mapped = tonemap_curve(exposed, u32(resolve.params.w));
    return vec4<f32>(
        linear_to_srgb(clamp(mapped, vec3<f32>(0.0), vec3<f32>(1.0))),
        clamp(scene.a, 0.0, 1.0),
    );
}
