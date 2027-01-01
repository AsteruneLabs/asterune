struct Edge {
    size: vec2<f32>,
    radius: f32,
    width: f32,
    color: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> edge: Edge;

@vertex
fn vs_edge(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn outline(pixel: vec2<f32>) -> f32 {
    let half = edge.size * 0.5;
    let q = abs(pixel - half) - (half - vec2<f32>(edge.radius));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - edge.radius;
}

fn inside(distance: f32) -> f32 {
    return clamp(0.5 - distance, 0.0, 1.0);
}

@fragment
fn fs_edge(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let distance = outline(position.xy);
    let coverage = inside(distance);
    let band = coverage - inside(distance + edge.width);
    let alpha = edge.color.a * band / max(coverage, 1e-6);
    return vec4<f32>(edge.color.rgb * alpha, alpha);
}

@fragment
fn fs_mask(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, inside(outline(position.xy)));
}
