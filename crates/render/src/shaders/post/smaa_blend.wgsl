@group(0) @binding(1) var t_scene: texture_2d<f32>;
@group(0) @binding(2) var t_weights: texture_2d<f32>;
@group(0) @binding(3) var s_linear: sampler;
@group(0) @binding(4) var t_adapted_a: texture_2d<f32>;
@group(0) @binding(5) var t_adapted_b: texture_2d<f32>;

@fragment
fn fs_blend(in: FullscreenOut) -> @location(0) vec4<f32> {
    let metrics = smaa.metrics;
    let bounds = smaa_bounds();
    let pixel = vec2<i32>(in.position.xy);
    let texcoord = in.position.xy * metrics.xy;
    let centre = textureLoad(t_scene, pixel, 0);

    var a: vec4<f32>;
    a.x = textureSampleLevel(t_weights, s_linear, texcoord + vec2<f32>(metrics.x, 0.0), 0.0).a;
    a.y = textureSampleLevel(t_weights, s_linear, texcoord + vec2<f32>(0.0, metrics.y), 0.0).g;
    let own = textureSampleLevel(t_weights, s_linear, texcoord, 0.0);
    a.w = own.x;
    a.z = own.z;

    if dot(a, vec4<f32>(1.0)) < 1e-5 {
        return vec4<f32>(centre.rgb, 1.0);
    }

    let horizontal = max(a.x, a.z) > max(a.y, a.w);
    let axis = select(vec2<i32>(0, 1), vec2<i32>(1, 0), horizontal);
    var side = select(a.yw, a.xz, horizontal);
    side /= dot(side, vec2<f32>(1.0));

    let exposure = smaa_exposure();
    let after = textureLoad(t_scene, clamp(pixel + axis, bounds[0], bounds[1]), 0).rgb;
    let before = textureLoad(t_scene, clamp(pixel - axis, bounds[0], bounds[1]), 0).rgb;
    let offsets = select(vec2<f32>(a.y, a.w), vec2<f32>(a.x, a.z), horizontal);
    let k_centre = karis_weight(centre.rgb, exposure)
        * (side.x * (1.0 - offsets.x) + side.y * (1.0 - offsets.y));
    let k_after = karis_weight(after, exposure) * side.x * offsets.x;
    let k_before = karis_weight(before, exposure) * side.y * offsets.y;
    let rgb = (centre.rgb * k_centre + after * k_after + before * k_before)
        / max(k_centre + k_after + k_before, 1e-6);
    return vec4<f32>(rgb, 1.0);
}
