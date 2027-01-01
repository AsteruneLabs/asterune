struct PlanarSky {
    ndc_to_world: mat4x4<f32>,
    eye: vec4<f32>,
}

@group(0) @binding(0) var environment: texture_cube<f32>;
@group(0) @binding(1) var environment_sampler: sampler;
@group(0) @binding(2) var<uniform> planar: PlanarSky;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var corners = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    var out: VertexOut;
    out.position = vec4<f32>(corners[index], 0.0, 1.0);
    out.ndc = corners[index];
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let near = planar.ndc_to_world * vec4<f32>(in.ndc, 1.0, 1.0);
    let far = planar.ndc_to_world * vec4<f32>(in.ndc, 0.0, 1.0);
    let direction = normalize(far.xyz * near.w - near.xyz * far.w);
    return vec4<f32>(textureSampleLevel(environment, environment_sampler, direction, 0.0).rgb, 1.0);
}
