@group(0) @binding(0) var t_accumulated: texture_2d<f32>;
@group(0) @binding(1) var t_revealage: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let revealage = textureLoad(t_revealage, pixel, 0).r;
    if revealage >= 0.9999 {
        discard;
    }
    let accumulated = textureLoad(t_accumulated, pixel, 0);
    let color = accumulated.rgb / clamp(accumulated.a, 1e-7, 5e4);
    return vec4<f32>(color, 1.0 - revealage);
}
