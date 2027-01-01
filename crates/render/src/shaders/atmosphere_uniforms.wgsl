struct AtmosphereUniforms {
    planet: vec4<f32>,
    rayleigh: vec4<f32>,
    mie_scattering: vec4<f32>,
    mie_absorption: vec4<f32>,
    ozone: vec4<f32>,
    sun_direction: vec4<f32>,
    sun_illuminance: vec4<f32>,
    moon_direction: vec4<f32>,
    moon_illuminance: vec4<f32>,
    camera: vec4<f32>,
    settings: vec4<f32>,
    key: vec4<f32>,
    ambient: vec4<f32>,
    celestial: vec4<f32>,
    cloud_layer: vec4<f32>,
    cloud_shape: vec4<f32>,
    cloud_color: vec4<f32>,
    cloud_wind: vec4<f32>,
    cloud_shadow: vec4<f32>,
    cloud_view: vec4<f32>,
    cloud_pattern: vec4<f32>,
    cloud_motion: vec4<f32>,
    fog: vec4<f32>,
    sky_key: vec4<f32>,
    fog_ray_to_clip: mat4x4<f32>,
    fog_layer: vec4<f32>,
    fog_layer_color: vec4<f32>,
    fog_layer_emission: vec4<f32>,
    fog_layer_light: vec4<f32>,
    fog_layer_origin: vec4<f32>,
    skybox_top: vec4<f32>,
    skybox_sides: mat4x4<f32>,
}

@group(0) @binding(28) var<uniform> atmosphere: AtmosphereUniforms;

const NIGHT_ZENITH: vec3<f32> = vec3<f32>(0.0055, 0.0110, 0.0300);
const NIGHT_HORIZON: vec3<f32> = vec3<f32>(0.0210, 0.0320, 0.0540);

fn environment_map_daylight(sun_height: f32) -> f32 {
    return exp2(mix(-10.0, 0.0, smoothstep(-0.105, 0.259, sun_height)));
}
