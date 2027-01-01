struct Pass {
    view_proj: mat4x4<f32>,
    viewport: vec4<f32>,
    depth_map: vec4<f32>,
    color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> pass_: Pass;
@group(0) @binding(1) var scene_depth: texture_depth_multisampled_2d;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) model_0: vec4<f32>,
    @location(2) model_1: vec4<f32>,
    @location(3) model_2: vec4<f32>,
    @location(4) model_3: vec4<f32>,
}

struct ViewOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_view(in: VertexIn) -> ViewOut {
    let model = mat4x4<f32>(in.model_0, in.model_1, in.model_2, in.model_3);
    var out: ViewOut;
    out.position = pass_.view_proj * model * vec4<f32>(in.position, 1.0);
    return out;
}

fn scene_farthest_around(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(scene_depth));
    var farthest = 1.0;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let texel = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            farthest = min(farthest, textureLoad(scene_depth, texel, 0));
        }
    }
    return farthest;
}

@fragment
fn fs_wire(in: ViewOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(floor(in.position.xy * pass_.depth_map.xy + pass_.depth_map.zw));
    if (scene_farthest_around(pixel) > in.position.z * 1.0005) {
        discard;
    }
    return pass_.color;
}

@fragment
fn fs_overdraw(in: ViewOut) -> @location(0) vec4<f32> {
    return vec4<f32>(pass_.color.rgb, 1.0);
}

@vertex
fn vs_blank(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_blank() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
