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

struct FlatOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn vs_flat(input: VertexInput) -> FlatOutput {
    var output: FlatOutput;
    output.position = gui_clip_position(gui_upright(input));
    output.color = input.color;
    return output;
}

@fragment
fn fs_flat(input: FlatOutput) -> @location(0) vec4<f32> {
    return input.color;
}

@vertex
fn vs_erase(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// The blend constant is the color written.
@fragment
fn fs_erase() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
