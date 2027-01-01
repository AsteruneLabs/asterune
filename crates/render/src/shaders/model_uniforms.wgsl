// Must stay byte-identical to `ModelUniforms` in `render/uniforms.rs`.

struct ModelUniforms {
    model:          mat4x4<f32>,
    previous_model: mat4x4<f32>,
    base_color:     vec4<f32>,
    uv_scale:       vec2<f32>,
    use_texture:    u32,
    surface_style:  u32,
    material:       u32,
    surface_types:  u32,
    reflectance:    f32,
    render_layer:   u32,
    lod_fade:       f32,
    previous_positions: u32,
    extent:         f32,
    lod_shadow_offset: f32,
}

@group(1) @binding(0) var<uniform> mesh: ModelUniforms;

fn entity_coverage(word: u32, noise: f32) -> bool {
    let sample = fract(noise + f32((word >> 24u) & 127u) / 128.0) * 4095.0;
    return sample >= f32(word & 4095u) && sample < f32((word >> 12u) & 4095u);
}

fn cutout_threshold(maps: u32, footprint: f32, uv: vec2<f32>, noise: f32) -> f32 {
    let cutoff = f32((maps >> 8u) & 65535u) / 32767.0;
    if (maps & (1u << 27u)) == 0u || cutoff >= 1.0 {
        return cutoff;
    }
    let pick = fract(noise + 52.9829189 * fract(dot(uv, vec2<f32>(13.37, 7.91))));
    let filtered = mix(0.1 * cutoff, min(1.5 * cutoff, 1.0), pick);
    return mix(cutoff, filtered, smoothstep(2.0, 16.0, footprint));
}
