struct Frame {
    size: vec2<f32>,
    offset: vec2<f32>,
}

@group(0) @binding(0)
var<uniform> frame: Frame;

struct GizmoVertex {
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
}

struct GizmoOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_gizmo(vertex: GizmoVertex) -> GizmoOut {
    let pixel = vertex.position + frame.offset;
    var out: GizmoOut;
    out.clip = vec4<f32>(
        pixel.x / frame.size.x * 2.0 - 1.0,
        1.0 - pixel.y / frame.size.y * 2.0,
        0.0,
        1.0,
    );
    out.color = vertex.color;
    return out;
}

@fragment
fn fs_gizmo(in: GizmoOut) -> @location(0) vec4<f32> {
    return in.color;
}
