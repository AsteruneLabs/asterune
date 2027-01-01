const RAY_TRACED_REFLECTIONS: bool = false;

fn traced_reflection(
    position: vec3<f32>,
    normal: vec3<f32>,
    direction: vec3<f32>,
    mirror: vec3<f32>,
    roughness: f32,
    distance_to_eye: f32,
    size: vec2<u32>,
    hit_reach: ptr<function, f32>,
) -> vec4<f32> {
    return vec4<f32>(-1.0);
}
