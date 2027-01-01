@group(0) @binding(0) var t_depth: texture_depth_multisampled_2d;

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

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) f32 {
    let pixel = vec2<i32>(in.position.xy);
    var depth = 0.0;
    for (var sample = 0; sample < SCENE_SAMPLES; sample++) {
        depth = max(depth, textureLoad(t_depth, pixel, sample));
    }
    return depth;
}
