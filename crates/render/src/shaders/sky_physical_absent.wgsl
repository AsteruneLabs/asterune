fn physical_sky_active() -> bool {
    return false;
}

fn physical_sky(dir: vec3<f32>, bodies: bool) -> vec3<f32> {
    return vec3<f32>(0.0);
}

fn volumetric_clouds_active() -> bool {
    return false;
}

fn volumetric_clouds(color: vec3<f32>, dir: vec3<f32>, in_view: bool) -> vec3<f32> {
    return color;
}
