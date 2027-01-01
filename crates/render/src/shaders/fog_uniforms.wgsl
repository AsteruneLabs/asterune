struct FogUniforms {
    ray_to_clip: mat4x4<f32>,
    clip_to_ray: mat4x4<f32>,
    previous_ray_to_clip: mat4x4<f32>,
    history: vec4<f32>,
    params: vec4<f32>,
    haze: vec4<f32>,
    lamps: array<vec4<u32>, 4>,
    layer_noise: vec4<f32>,
    layer_noise_offset: vec4<f32>,
}
