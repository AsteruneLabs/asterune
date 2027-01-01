struct FragmentOut {
    @location(0) color: vec4<f32>,
    @location(1) surface: vec4<u32>,
    @location(2) motion: vec4<f32>,
    @location(3) reflection: vec4<f32>,
}

fn keep_reflection(out: ptr<function, FragmentOut>, set_aside: vec4<f32>) {
    (*out).reflection = set_aside;
}
