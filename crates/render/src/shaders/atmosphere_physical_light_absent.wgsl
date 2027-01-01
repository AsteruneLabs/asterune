fn physical_atmosphere_active() -> bool {
    return false;
}

fn cloud_shadow(world_pos: vec3<f32>) -> f32 {
    return 1.0;
}

fn physical_atmosphere_terms(world_pos: vec3<f32>) -> AtmosphereTerms {
    return AtmosphereTerms(vec3<f32>(1.0), vec3<f32>(0.0));
}

fn apply_physical_atmosphere(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    return color;
}

fn classic_volumetric_fog_terms(
    transmitted: vec3<f32>,
    inscattered: vec3<f32>,
    world_pos: vec3<f32>,
) -> AtmosphereTerms {
    if !(world_has(OFF_VOLUMETRIC_FOG) && scene_fog_active()) {
        return AtmosphereTerms(transmitted, inscattered);
    }
    let to_pixel = world_pos - camera.camera_pos.xyz;
    let pixel_distance = length(to_pixel);
    let fog = scene_fog(to_pixel / max(pixel_distance, 1e-4), pixel_distance);
    return AtmosphereTerms(transmitted * fog.a, inscattered * fog.a + fog.rgb);
}

fn apply_classic_volumetric_fog(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let terms = classic_volumetric_fog_terms(vec3<f32>(1.0), vec3<f32>(0.0), world_pos);
    return color * terms.transmitted + terms.inscattered;
}

fn physical_medium_visibility(world_pos: vec3<f32>) -> f32 {
    return 1.0;
}
