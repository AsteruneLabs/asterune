@group(0) @binding(1) var t_scene: texture_2d<f32>;
@group(0) @binding(2) var t_adapted_a: texture_2d<f32>;
@group(0) @binding(3) var t_adapted_b: texture_2d<f32>;

fn luma_at(pixel: vec2<i32>, bounds: array<vec2<i32>, 2>, exposure: f32) -> f32 {
    return perceptual_luma(textureLoad(t_scene, clamp(pixel, bounds[0], bounds[1]), 0).rgb, exposure);
}

@fragment
fn fs_edges(in: FullscreenOut) -> @location(0) vec4<f32> {
    let bounds = smaa_bounds();
    let pixel = vec2<i32>(in.position.xy);
    let exposure = smaa_exposure();
    let threshold = vec2<f32>(SMAA_THRESHOLD);

    let l = luma_at(pixel, bounds, exposure);
    let l_left = luma_at(pixel + vec2<i32>(-1, 0), bounds, exposure);
    let l_top = luma_at(pixel + vec2<i32>(0, -1), bounds, exposure);

    var delta = vec4<f32>(abs(l - vec2<f32>(l_left, l_top)), 0.0, 0.0);
    var edges = step(threshold, delta.xy);
    if dot(edges, vec2<f32>(1.0)) == 0.0 {
        discard;
    }

    let l_right = luma_at(pixel + vec2<i32>(1, 0), bounds, exposure);
    let l_bottom = luma_at(pixel + vec2<i32>(0, 1), bounds, exposure);
    delta = vec4<f32>(delta.xy, abs(l - vec2<f32>(l_right, l_bottom)));
    var max_delta = max(delta.xy, delta.zw);

    let l_left_left = luma_at(pixel + vec2<i32>(-2, 0), bounds, exposure);
    let l_top_top = luma_at(pixel + vec2<i32>(0, -2), bounds, exposure);
    delta = vec4<f32>(delta.xy, abs(vec2<f32>(l_left, l_top) - vec2<f32>(l_left_left, l_top_top)));
    max_delta = max(max_delta, delta.zw);
    let final_delta = max(max_delta.x, max_delta.y);

    edges *= step(vec2<f32>(final_delta), SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR * delta.xy);
    return vec4<f32>(edges, 0.0, 0.0);
}
