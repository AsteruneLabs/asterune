fn thirteen_tap_downsample(uv: vec2<f32>, spread: vec2<f32>) -> vec3<f32> {
    let texel = spread;
    let a = textureSample(source_texture, source_sampler, uv + texel * vec2(-2.0, 2.0)).rgb;
    let b = textureSample(source_texture, source_sampler, uv + texel * vec2(0.0, 2.0)).rgb;
    let c = textureSample(source_texture, source_sampler, uv + texel * vec2(2.0, 2.0)).rgb;
    let d = textureSample(source_texture, source_sampler, uv + texel * vec2(-2.0, 0.0)).rgb;
    let e = textureSample(source_texture, source_sampler, uv).rgb;
    let f = textureSample(source_texture, source_sampler, uv + texel * vec2(2.0, 0.0)).rgb;
    let g = textureSample(source_texture, source_sampler, uv + texel * vec2(-2.0, -2.0)).rgb;
    let h = textureSample(source_texture, source_sampler, uv + texel * vec2(0.0, -2.0)).rgb;
    let i = textureSample(source_texture, source_sampler, uv + texel * vec2(2.0, -2.0)).rgb;
    let j = textureSample(source_texture, source_sampler, uv + texel * vec2(-1.0, 1.0)).rgb;
    let k = textureSample(source_texture, source_sampler, uv + texel * vec2(1.0, 1.0)).rgb;
    let l = textureSample(source_texture, source_sampler, uv + texel * vec2(-1.0, -1.0)).rgb;
    let m = textureSample(source_texture, source_sampler, uv + texel * vec2(1.0, -1.0)).rgb;
    return (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (e + j + k + l + m) * 0.125;
}

@fragment
fn downsample_first(in: FullscreenOut) -> @location(0) vec4<f32> {
    return vec4<f32>(thirteen_tap_downsample(in.uv, pass_params.zw), 1.0);
}

@fragment
fn downsample(in: FullscreenOut) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(source_texture));
    return vec4<f32>(thirteen_tap_downsample(in.uv, texel), 1.0);
}

@fragment
fn upsample(in: FullscreenOut) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(source_texture));
    var sum = textureSample(source_texture, source_sampler, in.uv).rgb * 0.25;
    sum += (textureSample(source_texture, source_sampler, in.uv + texel * vec2(0.0, 1.0)).rgb
        + textureSample(source_texture, source_sampler, in.uv + texel * vec2(-1.0, 0.0)).rgb
        + textureSample(source_texture, source_sampler, in.uv + texel * vec2(1.0, 0.0)).rgb
        + textureSample(source_texture, source_sampler, in.uv + texel * vec2(0.0, -1.0)).rgb) * 0.125;
    sum += (textureSample(source_texture, source_sampler, in.uv + texel * vec2(-1.0, 1.0)).rgb
        + textureSample(source_texture, source_sampler, in.uv + texel * vec2(1.0, 1.0)).rgb
        + textureSample(source_texture, source_sampler, in.uv + texel * vec2(-1.0, -1.0)).rgb
        + textureSample(source_texture, source_sampler, in.uv + texel * vec2(1.0, -1.0)).rgb) * 0.0625;
    return vec4<f32>(sum, 1.0);
}

const HALO_GAIN: f32 = 2.0;

@fragment
fn composite(in: FullscreenOut) -> @location(0) vec4<f32> {
    let halo = textureSample(source_texture, source_sampler, in.uv).rgb * pass_params.y;
    let neon = textureLoad(neon_texture, vec2<i32>(in.position.xy), 0).rgb;
    let glare = max(halo - neon, vec3<f32>(0.0)) * HALO_GAIN;
    return vec4<f32>(glare * pass_params.x, 0.0);
}
