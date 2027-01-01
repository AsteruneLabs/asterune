@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var resampled: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn resample(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(resampled);
    if any(id.xy >= size) {
        return;
    }
    let ratio = vec2<f32>(textureDimensions(source)) / vec2<f32>(size);
    let taps = vec2<u32>(clamp(ceil(ratio), vec2<f32>(1.0), vec2<f32>(8.0)));
    var sum = vec4<f32>(0.0);
    for (var y = 0u; y < taps.y; y += 1u) {
        for (var x = 0u; x < taps.x; x += 1u) {
            let within = (vec2<f32>(f32(x), f32(y)) + 0.5) / vec2<f32>(taps);
            let uv = (vec2<f32>(id.xy) + within) / vec2<f32>(size);
            sum += textureSampleLevel(source, source_sampler, uv, 0.0);
        }
    }
    textureStore(resampled, id.xy, sum / f32(taps.x * taps.y));
}
