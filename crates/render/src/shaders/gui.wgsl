@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    return gui_vertex(input);
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let mode = u32(input.shape.x + 0.5);
    if (mode == MODE_PATH) {
        return path_stroke(input);
    }
    if (mode == MODE_PATH_FILL) {
        return path_fill(input);
    }
    let clipped = ancestor_clip(input);
    let color = builtin_color(input);
    if (mode == MODE_SHAPE && color.a <= 0.0) {
        discard;
    }
    return vec4<f32>(color.rgb, color.a * clipped);
}
