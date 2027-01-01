fn smaa_exposure() -> f32 {
    var exposure = smaa.exposure.x;
    if smaa.exposure.y > 0.5 {
        var adapted = textureLoad(t_adapted_a, vec2<i32>(0), 0).r;
        if smaa.exposure.z > 0.5 {
            adapted = textureLoad(t_adapted_b, vec2<i32>(0), 0).r;
        }
        exposure *= exp2(adapted);
    }
    return clamp(exposure, 1e-6, 1e6);
}

fn perceptual_luma(rgb: vec3<f32>, exposure: f32) -> f32 {
    let luma = max(dot(rgb, LUMA), 0.0) * exposure;
    return sqrt(luma / (1.0 + luma));
}

fn karis_weight(rgb: vec3<f32>, exposure: f32) -> f32 {
    return 1.0 / (1.0 + max(dot(rgb, LUMA), 0.0) * exposure);
}
