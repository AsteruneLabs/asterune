@group(0) @binding(0) var t_fine: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let base = vec2<i32>(position.xy) * 2;
    return (textureLoad(t_fine, base, 0)
        + textureLoad(t_fine, base + vec2<i32>(1, 0), 0)
        + textureLoad(t_fine, base + vec2<i32>(0, 1), 0)
        + textureLoad(t_fine, base + vec2<i32>(1, 1), 0)) * 0.25;
}
