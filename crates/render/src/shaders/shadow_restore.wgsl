@group(0) @binding(0) var stationary_depth: texture_2d<f32>;
@group(0) @binding(1) var<uniform> origin: vec4<u32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(positions[index], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pixel: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(stationary_depth, vec2<i32>(pixel.xy) - vec2<i32>(origin.xy), 0).r;
}
