@group(0) @binding(29) var atmosphere_transmittance_lut: texture_2d<f32>;
@group(0) @binding(30) var atmosphere_multiscattering_lut: texture_2d<f32>;
@group(0) @binding(31) var atmosphere_sky_view_lut: texture_2d<f32>;
@group(0) @binding(32) var atmosphere_aerial_lut: texture_3d<f32>;
@group(0) @binding(33) var atmosphere_clamp_sampler: sampler;
@group(0) @binding(34) var atmosphere_wrap_sampler: sampler;
@group(0) @binding(38) var volumetric_fog_volume: texture_3d<f32>;
@group(0) @binding(53) var cloud_view_texture: texture_2d_array<f32>;

// Must match `render/sky/atmosphere.rs`.
const ATMOSPHERE_TRANSMITTANCE_SIZE: vec2<f32> = vec2<f32>(256.0, 64.0);
const ATMOSPHERE_MULTISCATTERING_SIZE: vec2<f32> = vec2<f32>(32.0, 32.0);
const ATMOSPHERE_SKY_VIEW_SIZE: vec2<f32> = vec2<f32>(192.0, 108.0);
const ATMOSPHERE_AERIAL_SIZE: vec3<f32> = vec3<f32>(64.0, 32.0, 32.0);

const ATMOSPHERE_PI: f32 = 3.14159265359;
const ATMOSPHERE_HALF_PI: f32 = 1.57079632679;
const ATMOSPHERE_TAU: f32 = 6.28318530718;
const ATMOSPHERE_MIN_EXTINCTION: vec3<f32> = vec3<f32>(1e-7);
const ATMOSPHERE_SAMPLE_OFFSET: f32 = 0.3;

fn atmosphere_bottom() -> f32 {
    return atmosphere.planet.x;
}

fn atmosphere_top() -> f32 {
    return atmosphere.planet.y;
}


struct AtmosphereMedium {
    rayleigh: vec3<f32>,
    mie: vec3<f32>,
    scattering: vec3<f32>,
    extinction: vec3<f32>,
}

fn atmosphere_medium(r: f32) -> AtmosphereMedium {
    let height = max(r - atmosphere_bottom(), 0.0);
    let rayleigh_density = exp(-height / max(atmosphere.rayleigh.w, 1e-3));
    let mie_density = exp(-height / max(atmosphere.mie_scattering.w, 1e-3));
    let ozone_density = max(
        1.0 - abs(height - atmosphere.mie_absorption.w) / max(atmosphere.ozone.w, 1e-3),
        0.0,
    );
    var medium: AtmosphereMedium;
    medium.rayleigh = atmosphere.rayleigh.rgb * rayleigh_density;
    medium.mie = atmosphere.mie_scattering.rgb * mie_density;
    medium.scattering = medium.rayleigh + medium.mie;
    medium.extinction = medium.scattering
        + atmosphere.mie_absorption.rgb * mie_density
        + atmosphere.ozone.rgb * ozone_density;
    return medium;
}

fn atmosphere_rayleigh_phase(nu: f32) -> f32 {
    return 0.05968310365 * (1.0 + nu * nu);
}

fn atmosphere_mie_phase(nu: f32, g: f32) -> f32 {
    let gg = g * g;
    let denominator = pow(max(1.0 + gg - 2.0 * g * nu, 1e-4), 1.5);
    return 0.11936620731 * (1.0 - gg) * (1.0 + nu * nu) / ((2.0 + gg) * denominator);
}


fn atmosphere_distance_to_sphere(r: f32, mu: f32, radius: f32) -> f32 {
    let discriminant = max(r * r * (mu * mu - 1.0) + radius * radius, 0.0);
    return max(-r * mu + sqrt(discriminant), 0.0);
}

fn atmosphere_distance_to_top(r: f32, mu: f32) -> f32 {
    return atmosphere_distance_to_sphere(r, mu, atmosphere_top());
}

fn atmosphere_distance_to_ground(r: f32, mu: f32) -> f32 {
    let bottom = atmosphere_bottom();
    let discriminant = max(r * r * (mu * mu - 1.0) + bottom * bottom, 0.0);
    return max(-r * mu - sqrt(discriminant), 0.0);
}

fn atmosphere_hits_ground(r: f32, mu: f32) -> bool {
    let bottom = atmosphere_bottom();
    return mu < 0.0 && r * r * (mu * mu - 1.0) + bottom * bottom >= 0.0;
}

fn atmosphere_ray_length(r: f32, mu: f32) -> f32 {
    return select(
        atmosphere_distance_to_top(r, mu),
        atmosphere_distance_to_ground(r, mu),
        atmosphere_hits_ground(r, mu),
    );
}

fn atmosphere_horizon_mu(r: f32) -> f32 {
    let ratio = atmosphere_bottom() / max(r, atmosphere_bottom());
    return -sqrt(max(1.0 - ratio * ratio, 0.0));
}

fn atmosphere_disc_visibility(r: f32, mu: f32, angular_radius: f32) -> f32 {
    let horizon = atmosphere_horizon_mu(r);
    let width = max(sin(max(angular_radius, 0.004)), 1e-3);
    return smoothstep(horizon - width, horizon + width, mu);
}


fn atmosphere_unit_to_sub_uv(value: vec2<f32>, size: vec2<f32>) -> vec2<f32> {
    return (value + 0.5 / size) * (size / (size + 1.0));
}

fn atmosphere_sub_uv_to_unit(value: vec2<f32>, size: vec2<f32>) -> vec2<f32> {
    return (value - 0.5 / size) * (size / (size - 1.0));
}

fn atmosphere_transmittance_uv(r: f32, mu: f32) -> vec2<f32> {
    let bottom = atmosphere_bottom();
    let top = atmosphere_top();
    let horizon_length = sqrt(max(top * top - bottom * bottom, 0.0));
    let rho = sqrt(max(r * r - bottom * bottom, 0.0));
    let d = atmosphere_distance_to_top(r, mu);
    let d_min = top - r;
    let d_max = rho + horizon_length;
    let x = (d - d_min) / max(d_max - d_min, 1e-4);
    let y = rho / max(horizon_length, 1e-4);
    return atmosphere_unit_to_sub_uv(vec2<f32>(x, y), ATMOSPHERE_TRANSMITTANCE_SIZE);
}

fn atmosphere_transmittance_r_mu(uv: vec2<f32>) -> vec2<f32> {
    let unit = atmosphere_sub_uv_to_unit(uv, ATMOSPHERE_TRANSMITTANCE_SIZE);
    let bottom = atmosphere_bottom();
    let top = atmosphere_top();
    let horizon_length = sqrt(max(top * top - bottom * bottom, 0.0));
    let rho = horizon_length * unit.y;
    let r = sqrt(rho * rho + bottom * bottom);
    let d_min = top - r;
    let d_max = rho + horizon_length;
    let d = d_min + unit.x * (d_max - d_min);
    var mu = 1.0;
    if d > 0.0 {
        mu = (horizon_length * horizon_length - rho * rho - d * d) / (2.0 * r * d);
    }
    return vec2<f32>(r, clamp(mu, -1.0, 1.0));
}

fn atmosphere_sample_transmittance(r: f32, mu: f32) -> vec3<f32> {
    let clamped_r = clamp(r, atmosphere_bottom(), atmosphere_top());
    let uv = atmosphere_transmittance_uv(clamped_r, mu);
    return textureSampleLevel(atmosphere_transmittance_lut, atmosphere_clamp_sampler, uv, 0.0).rgb;
}

fn atmosphere_multiscattering_uv(r: f32, mu: f32) -> vec2<f32> {
    let x = 0.5 + 0.5 * mu;
    let y = clamp(
        (r - atmosphere_bottom()) / max(atmosphere_top() - atmosphere_bottom(), 1e-3),
        0.0,
        1.0,
    );
    return atmosphere_unit_to_sub_uv(vec2<f32>(x, y), ATMOSPHERE_MULTISCATTERING_SIZE);
}

fn atmosphere_sample_multiscattering(r: f32, mu: f32) -> vec3<f32> {
    let uv = atmosphere_multiscattering_uv(r, mu);
    return textureSampleLevel(atmosphere_multiscattering_lut, atmosphere_clamp_sampler, uv, 0.0).rgb;
}

fn atmosphere_sky_view_uv(r: f32, direction: vec3<f32>) -> vec2<f32> {
    let azimuth = atan2(direction.x, -direction.z);
    let x = azimuth / ATMOSPHERE_TAU + 0.5;
    let horizon_zenith = acos(clamp(atmosphere_horizon_mu(r), -1.0, 1.0));
    let view_zenith = acos(clamp(direction.y, -1.0, 1.0));
    let latitude = view_zenith - horizon_zenith;
    let y = 0.5 + 0.5 * sign(latitude) * sqrt(abs(latitude) / ATMOSPHERE_HALF_PI);
    let uv = atmosphere_unit_to_sub_uv(vec2<f32>(x, y), ATMOSPHERE_SKY_VIEW_SIZE);
    return vec2<f32>(uv.x, 1.0 - uv.y);
}

fn atmosphere_sky_view_direction(r: f32, uv: vec2<f32>) -> vec3<f32> {
    let unit = atmosphere_sub_uv_to_unit(vec2<f32>(uv.x, 1.0 - uv.y), ATMOSPHERE_SKY_VIEW_SIZE);
    let azimuth = (unit.x - 0.5) * ATMOSPHERE_TAU;
    let horizon_zenith = acos(clamp(atmosphere_horizon_mu(r), -1.0, 1.0));
    let t = abs(2.0 * (unit.y - 0.5));
    let latitude = sign(unit.y - 0.5) * ATMOSPHERE_HALF_PI * t * t;
    let zenith = clamp(horizon_zenith + latitude, 0.0, ATMOSPHERE_PI);
    let sin_zenith = sin(zenith);
    return vec3<f32>(sin(azimuth) * sin_zenith, cos(zenith), -cos(azimuth) * sin_zenith);
}

fn atmosphere_aerial_uv(direction: vec3<f32>) -> vec2<f32> {
    let azimuth = atan2(direction.x, -direction.z);
    let elevation = asin(clamp(direction.y, -1.0, 1.0));
    let y = 0.5 - 0.5 * sign(elevation) * sqrt(abs(elevation) / ATMOSPHERE_HALF_PI);
    return vec2<f32>(azimuth / ATMOSPHERE_TAU + 0.5, y);
}

fn atmosphere_aerial_direction(uv: vec2<f32>) -> vec3<f32> {
    let azimuth = (uv.x - 0.5) * ATMOSPHERE_TAU;
    let t = abs(2.0 * (0.5 - uv.y));
    let elevation = sign(0.5 - uv.y) * ATMOSPHERE_HALF_PI * t * t;
    let cos_elevation = cos(elevation);
    return vec3<f32>(sin(azimuth) * cos_elevation, sin(elevation), -cos(azimuth) * cos_elevation);
}

fn atmosphere_aerial_slice_distance(slice: f32) -> f32 {
    let fraction = (slice + 1.0) / ATMOSPHERE_AERIAL_SIZE.z;
    return atmosphere.settings.x * fraction * fraction;
}


fn atmosphere_inscattering(position: vec3<f32>, ray: vec3<f32>, medium: AtmosphereMedium) -> vec3<f32> {
    let r = length(position);
    let up = position / max(r, 1e-4);
    var light = vec3<f32>(0.0);
    let g = atmosphere.planet.z;

    let sun = atmosphere.sun_direction.xyz;
    let mu_sun = dot(sun, up);
    let nu_sun = dot(sun, ray);
    let sun_visible = atmosphere_disc_visibility(r, mu_sun, atmosphere.sun_direction.w);
    let sun_transmittance = atmosphere_sample_transmittance(r, mu_sun) * sun_visible;
    let sun_single = medium.rayleigh * atmosphere_rayleigh_phase(nu_sun)
        + medium.mie * atmosphere_mie_phase(nu_sun, g);
    let sun_multiple = atmosphere_sample_multiscattering(r, mu_sun) * medium.scattering;
    light += atmosphere.sun_illuminance.rgb * (sun_transmittance * sun_single + sun_multiple);

    let moon_light = atmosphere.moon_illuminance.rgb;
    if max(moon_light.r, max(moon_light.g, moon_light.b)) > 0.0 {
        let moon = atmosphere.moon_direction.xyz;
        let mu_moon = dot(moon, up);
        let nu_moon = dot(moon, ray);
        let moon_visible = atmosphere_disc_visibility(r, mu_moon, atmosphere.moon_direction.w);
        let moon_transmittance = atmosphere_sample_transmittance(r, mu_moon) * moon_visible;
        let moon_single = medium.rayleigh * atmosphere_rayleigh_phase(nu_moon)
            + medium.mie * atmosphere_mie_phase(nu_moon, g);
        let moon_multiple = atmosphere_sample_multiscattering(r, mu_moon) * medium.scattering;
        light += moon_light * (moon_transmittance * moon_single + moon_multiple);
    }
    return light;
}

struct AtmosphereMarch {
    inscattering: vec3<f32>,
    transmittance: vec3<f32>,
}

fn atmosphere_march(
    origin: vec3<f32>,
    ray: vec3<f32>,
    reach: f32,
    samples: f32,
    ground: bool,
) -> AtmosphereMarch {
    var result: AtmosphereMarch;
    result.inscattering = vec3<f32>(0.0);
    result.transmittance = vec3<f32>(1.0);

    var r = length(origin);
    var mu = dot(ray, origin / max(r, 1e-4));
    var start = origin;
    let top = atmosphere_top();
    if r > top {
        let b = r * mu;
        let discriminant = b * b - r * r + top * top;
        if discriminant < 0.0 || b > 0.0 {
            return result;
        }
        let entry = -b - sqrt(discriminant);
        start = origin + ray * entry;
        r = top;
        mu = dot(ray, start / r);
    }
    let hits_ground = atmosphere_hits_ground(r, mu);
    let length_in_air = min(atmosphere_ray_length(r, mu), reach);
    if length_in_air <= 0.0 {
        return result;
    }
    var previous = 0.0;
    var optical_depth = vec3<f32>(0.0);
    let count = max(samples, 1.0);
    for (var step = 0.0; step < count; step += 1.0) {
        let t = length_in_air * (step + ATMOSPHERE_SAMPLE_OFFSET) / count;
        let dt = t - previous;
        previous = t;
        let position = start + ray * t;
        let medium = atmosphere_medium(length(position));
        let step_depth = medium.extinction * dt;
        optical_depth += step_depth;
        let step_transmittance = exp(-step_depth);
        let source = atmosphere_inscattering(position, ray, medium);
        let integrated = (source - source * step_transmittance)
            / max(medium.extinction, ATMOSPHERE_MIN_EXTINCTION);
        result.inscattering += result.transmittance * integrated;
        result.transmittance *= step_transmittance;
    }
    if ground && hits_ground && reach >= atmosphere_ray_length(r, mu) {
        let surface = start + ray * length_in_air;
        let normal = normalize(surface);
        let albedo = atmosphere.planet.w;
        let sun = atmosphere.sun_direction.xyz;
        let mu_sun = dot(sun, normal);
        let sunlight = atmosphere_sample_transmittance(atmosphere_bottom(), mu_sun)
            * max(mu_sun, 0.0) * atmosphere.sun_illuminance.rgb;
        let moon = atmosphere.moon_direction.xyz;
        let mu_moon = dot(moon, normal);
        let moonlight = atmosphere_sample_transmittance(atmosphere_bottom(), mu_moon)
            * max(mu_moon, 0.0) * atmosphere.moon_illuminance.rgb;
        result.inscattering += result.transmittance * albedo * (sunlight + moonlight) / ATMOSPHERE_PI;
    }
    return result;
}


fn atmosphere_camera_radius() -> f32 {
    return length(atmosphere.camera.xyz);
}

fn atmosphere_marches_sky() -> bool {
    return atmosphere.settings.z > 0.5;
}

fn atmosphere_sky(direction: vec3<f32>) -> vec3<f32> {
    let r = atmosphere_camera_radius();
    if atmosphere_marches_sky() {
        let march = atmosphere_march(
            atmosphere.camera.xyz,
            direction,
            1e9,
            atmosphere.settings.y,
            true,
        );
        return march.inscattering;
    }
    let uv = atmosphere_sky_view_uv(r, direction);
    return textureSampleLevel(atmosphere_sky_view_lut, atmosphere_wrap_sampler, uv, 0.0).rgb;
}

fn atmosphere_skylight() -> vec3<f32> {
    let r = atmosphere_camera_radius();
    var ring = vec3<f32>(0.0);
    for (var quarter = 0.0; quarter < 4.0; quarter += 1.0) {
        let azimuth = quarter * ATMOSPHERE_HALF_PI + 0.4;
        let direction = vec3<f32>(sin(azimuth) * 0.94, 0.34, -cos(azimuth) * 0.94);
        let uv = atmosphere_sky_view_uv(r, direction);
        ring += textureSampleLevel(atmosphere_sky_view_lut, atmosphere_wrap_sampler, uv, 0.0).rgb;
    }
    let zenith_uv = atmosphere_sky_view_uv(r, vec3<f32>(0.0, 1.0, 0.0));
    let zenith = textureSampleLevel(atmosphere_sky_view_lut, atmosphere_wrap_sampler, zenith_uv, 0.0).rgb;
    return ring * 0.2 + zenith * 0.2;
}

fn planet_ground_weight() -> f32 {
    let altitude = atmosphere_camera_radius() - atmosphere_bottom();
    return smoothstep(0.03, 0.3, altitude);
}

fn atmosphere_meets_ground(direction: vec3<f32>) -> bool {
    let r = atmosphere_camera_radius();
    let mu = dot(direction, atmosphere.camera.xyz / max(r, 1e-4));
    return r <= atmosphere_top() && atmosphere_hits_ground(r, mu);
}

fn atmosphere_sky_transmittance(direction: vec3<f32>) -> vec3<f32> {
    let r = atmosphere_camera_radius();
    let mu = dot(direction, atmosphere.camera.xyz / max(r, 1e-4));
    if r > atmosphere_top() {
        let b = r * mu;
        let top = atmosphere_top();
        if b * b - r * r + top * top < 0.0 || b > 0.0 {
            return vec3<f32>(1.0);
        }
        return atmosphere_march(atmosphere.camera.xyz, direction, 1e9, 12.0, false).transmittance;
    }
    if atmosphere_hits_ground(r, mu) {
        return vec3<f32>(0.0);
    }
    return atmosphere_sample_transmittance(r, mu);
}

fn atmosphere_aerial_perspective(direction: vec3<f32>, distance_km: f32) -> vec4<f32> {
    let reach = max(atmosphere.settings.x, 1e-3);
    let first = atmosphere_aerial_slice_distance(0.0);
    let index = sqrt(clamp(distance_km, 0.0, reach) / reach) * ATMOSPHERE_AERIAL_SIZE.z - 1.0;
    let w = (max(index, 0.0) + 0.5) / ATMOSPHERE_AERIAL_SIZE.z;
    let uv = atmosphere_aerial_uv(direction);
    let value = textureSampleLevel(atmosphere_aerial_lut, atmosphere_wrap_sampler, vec3<f32>(uv, w), 0.0);
    let fade = clamp(distance_km / max(first, 1e-5), 0.0, 1.0);
    return vec4<f32>(value.rgb * fade, mix(1.0, value.a, fade));
}



fn atmosphere_night() -> f32 {
    return (1.0 - smoothstep(-0.13, 0.03, normalize(atmosphere.sun_direction.xyz).y)) * atmosphere.sky_key.w;
}


/// Must match `CLOUD_PANORAMA_SIZE` in `render/sky/clouds.rs`.
const CLOUD_PANORAMA_SIZE: vec2<f32> = vec2<f32>(512.0, 256.0);

fn cloud_panorama_uv(direction: vec3<f32>) -> vec2<f32> {
    let azimuth = atan2(direction.x, -direction.z);
    let elevation = asin(clamp(direction.y, -1.0, 1.0));
    let v = 0.5 + 0.5 * sign(elevation) * sqrt(abs(elevation) / ATMOSPHERE_HALF_PI);
    return vec2<f32>(azimuth / ATMOSPHERE_TAU + 0.5, 1.0 - v);
}

fn cloud_panorama_direction(uv: vec2<f32>) -> vec3<f32> {
    let azimuth = (uv.x - 0.5) * ATMOSPHERE_TAU;
    let v = (1.0 - uv.y) * 2.0 - 1.0;
    let elevation = sign(v) * v * v * ATMOSPHERE_HALF_PI;
    let c = cos(elevation);
    return vec3<f32>(sin(azimuth) * c, sin(elevation), -cos(azimuth) * c);
}


const CLOUD_VIEW_REACH: f32 = 80.0;

fn cloud_view_sample(pixel: vec2<f32>, distance_km: f32) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(cloud_view_texture).xy);
    let position = pixel / max(atmosphere.cloud_view.z, 1.0) - vec2<f32>(0.5);
    let base = vec2<i32>(floor(position));
    let blend = position - floor(position);
    let wanted = min(distance_km, CLOUD_VIEW_REACH) * 0.9;
    var total = vec4<f32>(0.0);
    var weight = 0.0;
    for (var corner = 0u; corner < 4u; corner += 1u) {
        let offset = vec2<i32>(i32(corner & 1u), i32(corner >> 1u));
        let texel = clamp(base + offset, vec2<i32>(0), size - vec2<i32>(1));
        let clouds = textureLoad(cloud_view_texture, texel, 0, 0);
        let span = textureLoad(cloud_view_texture, texel, 1, 0);
        let bilinear = select(1.0 - blend.x, blend.x, offset.x == 1)
            * select(1.0 - blend.y, blend.y, offset.y == 1);
        let w = bilinear * select(0.02, 1.0, span.z >= wanted) + 1e-4;
        let margin = 0.02 + span.x * 0.03;
        let in_front = smoothstep(span.x - margin, span.x + margin, distance_km);
        total += mix(vec4<f32>(0.0, 0.0, 0.0, 1.0), clouds, in_front) * w;
        weight += w;
    }
    return total / weight;
}



fn fog_layer_skylight() -> vec3<f32> {
    if atmosphere.sun_illuminance.w < 0.5 {
        return atmosphere.ambient.rgb;
    }
    let sky = atmosphere_skylight();
    let ground = 0.2 * (atmosphere.key.rgb * max(normalize(atmosphere.sun_direction.xyz).y, 0.0) + sky);
    return 0.5 * (sky + ground) + atmosphere.ambient.rgb * 0.1;
}

fn volumetric_fog_active() -> bool {
    return atmosphere.fog.y > 0.5;
}

fn volumetric_fog(direction: vec3<f32>, distance: f32) -> vec4<f32> {
    let clip = atmosphere.fog_ray_to_clip * vec4<f32>(direction, 1.0);
    if clip.w <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let ndc = clip.xy / clip.w;
    let uv = clamp(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let reach = max(atmosphere.fog.x, 1e-3);
    let slices = f32(textureDimensions(volumetric_fog_volume).z);
    let index = fog_coordinate(distance, reach) * slices - 1.0;
    let w = (max(index, 0.0) + 0.5) / slices;
    let value = fog_froxels_at(volumetric_fog_volume, atmosphere_clamp_sampler, uv, w);
    let first = fog_distance(1.0 / slices, reach);
    let fade = clamp(distance / first, 0.0, 1.0);
    return vec4<f32>(value.rgb * fade, mix(1.0, value.a, fade));
}
