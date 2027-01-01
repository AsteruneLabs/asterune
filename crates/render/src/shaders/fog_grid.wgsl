fn fog_distance(w: f32, reach: f32) -> f32 {
    return (exp2(8.0 * w) - 1.0) * (reach / 255.0);
}

fn fog_coordinate(distance: f32, reach: f32) -> f32 {
    return log2(1.0 + 255.0 * clamp(distance / reach, 0.0, 1.0)) * 0.125;
}

fn fog_froxels_at(volume: texture_3d<f32>, linear: sampler, uv: vec2<f32>, w: f32) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(volume).xy);
    let texel = uv * size - 0.5;
    let base = floor(texel);
    let f = texel - base;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    let w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = 1.0 - g0;
    let low = (base - 0.5 + w1 / g0) / size;
    let high = (base + 1.5 + w3 / g1) / size;
    let row_low = g0.x * textureSampleLevel(volume, linear, vec3<f32>(low.x, low.y, w), 0.0)
        + g1.x * textureSampleLevel(volume, linear, vec3<f32>(high.x, low.y, w), 0.0);
    let row_high = g0.x * textureSampleLevel(volume, linear, vec3<f32>(low.x, high.y, w), 0.0)
        + g1.x * textureSampleLevel(volume, linear, vec3<f32>(high.x, high.y, w), 0.0);
    return g0.y * row_low + g1.y * row_high;
}
