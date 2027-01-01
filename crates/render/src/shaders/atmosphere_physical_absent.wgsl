fn volumetric_fog_active() -> bool {
    return false;
}

fn volumetric_fog(direction: vec3<f32>, distance: f32) -> vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

fn fog_layer_skylight() -> vec3<f32> {
    return atmosphere.ambient.rgb;
}
