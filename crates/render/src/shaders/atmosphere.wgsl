fn atmosphere_optical_depth(start: vec3<f32>, end: vec3<f32>) -> f32 {
    let sigma = camera.atmosphere_params.x;
    if sigma <= 0.0 { return 0.0; }
    let delta = end - start;
    let length_along = length(delta);
    if length_along < 1e-4 { return 0.0; }
    let clearance = camera.atmosphere_params.y;
    let travelled = max(length_along - clearance, 0.0);
    if travelled <= 0.0 { return 0.0; }
    let inverse_height = camera.atmosphere_params.z;
    if inverse_height <= 0.0 {
        return sigma * travelled;
    }
    let ground = camera.atmosphere_params.w;
    let unit = delta / length_along;
    let start_height = (start.y + unit.y * (length_along - travelled)) - ground;
    let end_height = start_height + unit.y * travelled;
    return sigma * atmosphere_mean_density(start_height, end_height, inverse_height) * travelled;
}

fn atmosphere_mean_density(from_height: f32, to_height: f32, inverse_height: f32) -> f32 {
    let low = min(from_height, to_height);
    let high = max(from_height, to_height);
    let span = high - low;
    if span < 1e-3 {
        return exp(-max(low, 0.0) * inverse_height);
    }
    let below = clamp(-low / span, 0.0, 1.0);
    let above_low = max(low, 0.0);
    if high <= 0.0 {
        return 1.0;
    }
    let above = (exp(-above_low * inverse_height) - exp(-high * inverse_height))
        / (inverse_height * span);
    return below + above;
}

fn sun_phase(view: vec3<f32>) -> f32 {
    let cos_sun = dot(view, normalize(camera.sun_dir.xyz));
    let g = 0.72;
    let denominator = 1.0 + g * g - 2.0 * g * cos_sun;
    let lobe = (1.0 - g * g) / pow(max(denominator, 1e-4), 1.5);
    let peak = (1.0 - g * g) / pow((1.0 - g) * (1.0 - g), 1.5);
    return lobe / peak;
}

fn atmosphere_transmittance(world_pos: vec3<f32>) -> vec3<f32> {
    let depth = atmosphere_optical_depth(camera.camera_pos.xyz, world_pos);
    if depth <= 0.0 { return vec3<f32>(1.0); }
    let absorption = mix(vec3<f32>(1.0), camera.atmosphere_decay.rgb, 0.85);
    return exp(-depth * (2.0 - absorption));
}

fn atmosphere_daylight() -> f32 {
    return smoothstep(-0.18, 0.15, camera.sun_dir.y);
}

fn atmosphere_scatter_color() -> vec3<f32> {
    let daylight = atmosphere_daylight();
    let night = camera.ambient.rgb * 0.35;
    return mix(night, camera.atmosphere_color.rgb, daylight);
}

fn atmosphere_inscatter(world_pos: vec3<f32>, transmittance: vec3<f32>) -> vec3<f32> {
    let to_pixel = world_pos - camera.camera_pos.xyz;
    let distance_along = length(to_pixel);
    if distance_along < 1e-4 { return vec3<f32>(0.0); }
    let view = to_pixel / distance_along;
    let base = atmosphere_scatter_color();
    var scattered = base;
    let glare = camera.atmosphere_color.a;
    if glare > 0.0 {
        scattered += camera.atmosphere_color.rgb
            * glare
            * sun_phase(view)
            * atmosphere_daylight()
            * 0.5;
    }
    let haze = camera.atmosphere_decay.a;
    if haze > 0.0 {
        let horizon = 1.0 - abs(view.y);
        scattered += base * haze * 0.10 * horizon * horizon;
    }
    return scattered * (vec3<f32>(1.0) - transmittance);
}


fn air_active() -> bool {
    if !world_has(OFF_AIR) {
        return false;
    }
    return !world_has(OFF_DISTANCE_FOG) || camera.atmosphere_params.x > 0.0;
}

var<private> surface_fade: f32 = 0.0;

struct AtmosphereTerms {
    transmitted: vec3<f32>,
    inscattered: vec3<f32>,
}

fn apply_atmosphere(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let terms = atmosphere_terms(world_pos);
    return color * terms.transmitted + terms.inscattered;
}

fn atmosphere_terms(world_pos: vec3<f32>) -> AtmosphereTerms {
    if physical_atmosphere_active() {
        return physical_atmosphere_terms(world_pos);
    }
    var transmitted: vec3<f32>;
    var inscattered: vec3<f32>;
    if !air_active() {
        let distance_to_camera = distance(camera.camera_pos.xyz, world_pos);
        let fog = clamp(
            (distance_to_camera - camera.fog_params.x) * camera.fog_params.z,
            0.0,
            1.0,
        );
        transmitted = vec3<f32>(1.0 - fog);
        inscattered = camera.fog_color.rgb * fog;
    } else {
        transmitted = atmosphere_transmittance(world_pos);
        inscattered = atmosphere_inscatter(world_pos, transmitted);
    }
    return classic_volumetric_fog_terms(transmitted, inscattered, world_pos);
}

const LEAST_AIR: f32 = 0.02;

fn without_air(color: vec3<f32>, world_pos: vec3<f32>) -> vec3<f32> {
    let air = atmosphere_terms(world_pos);
    return max(color - air.inscattered, vec3<f32>(0.0))
        / max(air.transmitted, vec3<f32>(LEAST_AIR));
}

fn atmosphere_visibility(world_pos: vec3<f32>) -> f32 {
    var fogged = 1.0;
    if (world_has(OFF_VOLUMETRIC_FOG) && scene_fog_active()) {
        let to_pixel = world_pos - camera.camera_pos.xyz;
        let pixel_distance = length(to_pixel);
        fogged = scene_fog_transmittance(to_pixel / max(pixel_distance, 1e-4), pixel_distance);
    }
    return fogged * medium_visibility(world_pos);
}

fn medium_visibility(world_pos: vec3<f32>) -> f32 {
    if physical_atmosphere_active() {
        return physical_medium_visibility(world_pos);
    }
    if !air_active() {
        let distance_to_camera = distance(camera.camera_pos.xyz, world_pos);
        return 1.0 - clamp(
            (distance_to_camera - camera.fog_params.x) * camera.fog_params.z,
            0.0,
            1.0,
        );
    }
    let transmittance = atmosphere_transmittance(world_pos);
    return clamp(dot(transmittance, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
}
