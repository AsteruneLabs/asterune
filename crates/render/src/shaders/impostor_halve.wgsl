@group(0) @binding(0) var albedo: texture_2d<f32>;
@group(0) @binding(1) var normal: texture_2d<f32>;

struct Halved {
    @location(0) albedo: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

@vertex
fn vs_halve(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
}

fn mean(picture: texture_2d<f32>, at: vec2<i32>) -> vec4<f32> {
    return 0.25 * (textureLoad(picture, at, 0) + textureLoad(picture, at + vec2<i32>(1, 0), 0)
        + textureLoad(picture, at + vec2<i32>(0, 1), 0) + textureLoad(picture, at + vec2<i32>(1, 1), 0));
}

@fragment
fn fs_halve(@builtin(position) at: vec4<f32>) -> Halved {
    let first = vec2<i32>(at.xy) * 2;
    return Halved(mean(albedo, first), mean(normal, first));
}
