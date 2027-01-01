struct Step {
    texel: vec2<f32>,
    _padding: vec2<f32>,
};

struct BlurStep {
    texel: vec2<f32>,
    inv_dst: vec2<f32>,
    origin: vec2<u32>,
    extent: vec2<u32>,
};

@group(0) @binding(0)
var source: texture_2d<f32>;
@group(0) @binding(1)
var source_sampler: sampler;
@group(0) @binding(2)
var<uniform> step: Step;
@group(0) @binding(3)
var dest: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4)
var<uniform> blur_step: BlurStep;

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var output: VertexOutput;
    output.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    output.uv = uv;
    return output;
}

fn tap(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(source, source_sampler, uv, 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_down(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= blur_step.extent.x || id.y >= blur_step.extent.y {
        return;
    }
    let dst_px = blur_step.origin + id.xy;
    let uv = (vec2<f32>(dst_px) + 0.5) * blur_step.inv_dst;
    let reach = blur_step.texel;
    var sum = tap(uv) * 4.0;
    sum += tap(uv - reach);
    sum += tap(uv + reach);
    sum += tap(uv + vec2<f32>(reach.x, -reach.y));
    sum += tap(uv - vec2<f32>(reach.x, -reach.y));
    textureStore(dest, vec2<i32>(dst_px), sum / 8.0);
}

@compute @workgroup_size(8, 8, 1)
fn cs_up(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= blur_step.extent.x || id.y >= blur_step.extent.y {
        return;
    }
    let dst_px = blur_step.origin + id.xy;
    let uv = (vec2<f32>(dst_px) + 0.5) * blur_step.inv_dst;
    let reach = blur_step.texel;
    var sum = tap(uv + vec2<f32>(-reach.x * 2.0, 0.0));
    sum += tap(uv + vec2<f32>(-reach.x, reach.y)) * 2.0;
    sum += tap(uv + vec2<f32>(0.0, reach.y * 2.0));
    sum += tap(uv + vec2<f32>(reach.x, reach.y)) * 2.0;
    sum += tap(uv + vec2<f32>(reach.x * 2.0, 0.0));
    sum += tap(uv + vec2<f32>(reach.x, -reach.y)) * 2.0;
    sum += tap(uv + vec2<f32>(0.0, -reach.y * 2.0));
    sum += tap(uv + vec2<f32>(-reach.x, -reach.y)) * 2.0;
    textureStore(dest, vec2<i32>(dst_px), sum / 12.0);
}

@fragment
fn fs_place(input: VertexOutput) -> @location(0) vec4<f32> {
    return tap(input.uv * step.texel);
}
