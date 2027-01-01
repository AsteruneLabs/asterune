@group(0) @binding(36) var cloud_panorama: texture_2d<f32>;
@group(0) @binding(37) var sky_cloud_shadow_map: texture_2d<f32>;

fn volumetric_clouds_active() -> bool {
    return atmosphere.cloud_shape.y > 0.5;
}

fn volumetric_clouds(color: vec3<f32>, dir: vec3<f32>, in_view: bool) -> vec3<f32> {
    var clouds: vec4<f32>;
    if in_view && sky.cloud_wind.z > 0.5 {
        clouds = cloud_view_sample(sky_pixel, 1e9);
    } else {
        clouds = textureSampleLevel(cloud_panorama, atmosphere_wrap_sampler, cloud_panorama_uv(dir), 0.0);
    }
    return color * clouds.a + clouds.rgb;
}

fn physical_sky_active() -> bool {
    return atmosphere.sun_illuminance.w > 0.5;
}

fn celestial_frame(dir: vec3<f32>) -> vec3<f32> {
    let pole = atmosphere.celestial.xyz;
    if dot(pole, pole) < 0.5 {
        return dir;
    }
    let angle = atmosphere.celestial.w;
    let c = cos(angle);
    let s = sin(angle);
    return dir * c + cross(pole, dir) * s + pole * dot(pole, dir) * (1.0 - c);
}

fn physical_sun_body(dir: vec3<f32>, beyond: vec3<f32>) -> vec3<f32> {
    let sun = normalize(atmosphere.sun_direction.xyz);
    let radius = max(sun_radius(), 1e-4);
    let flattening = 1.0 + 0.22 * (1.0 - smoothstep(0.0, 0.09, sun.y));
    let offset = body_offset(dir, sun);
    let r = length(vec2<f32>(offset.x, offset.y * flattening)) / radius;
    let feather = max(fwidth(r) * 0.5, 1e-4);
    if r >= 1.0 + feather || dot(dir, sun) <= 0.0 { return vec3<f32>(0.0); }
    let edge = sqrt(max(1.0 - r * r, 0.0));
    let limb_coefficients = vec3<f32>(0.42, 0.52, 0.64);
    let limb = vec3<f32>(1.0) - limb_coefficients * (1.0 - edge);
    let limb_mean = vec3<f32>(1.0) - limb_coefficients / 3.0;
    let disc = 1.0 - smoothstep(1.0 - feather, 1.0 + feather, r);
    let solid_angle = ATMOSPHERE_PI * radius * radius;
    var radiance = min(atmosphere.sun_illuminance.rgb / solid_angle, vec3<f32>(30000.0)) * beyond;
    let around = atmosphere_sky(sun) + sun_aureole(sun, atmosphere_sky_transmittance(sun));
    let ceiling = SUN_DISC_CONTRAST * max(max(around.r, max(around.g, around.b)), 1e-4);
    let peak = max(radiance.r, max(radiance.g, radiance.b));
    radiance *= min(1.0, ceiling / max(peak, 1e-6));
    return radiance * limb / limb_mean * disc;
}

const SUN_DISC_CONTRAST: f32 = 6.0;

fn sun_aureole(dir: vec3<f32>, beyond: vec3<f32>) -> vec3<f32> {
    let sun = normalize(atmosphere.sun_direction.xyz);
    let mu = dot(dir, sun);
    if mu < 0.5 {
        return vec3<f32>(0.0);
    }
    let r = atmosphere_camera_radius();
    let visible = atmosphere_disc_visibility(r, sun.y, atmosphere.sun_direction.w);
    let scale_height = max(atmosphere.mie_scattering.w, 1e-3);
    let column = atmosphere.mie_scattering.r * scale_height
        * exp(-max(r - atmosphere_bottom(), 0.0) / scale_height);
    let scattered = 1.0 - exp(-column * air_mass(max(dir.y, 0.0), MIE_HORIZON));
    let glare = 1.0 + max(sky.atmosphere_color.a, 0.0) * 0.4;
    let phase = mie_phase(mu, AEROSOL_FORWARD_G) * AEROSOL_FORWARD * glare;
    return atmosphere.sun_illuminance.rgb * beyond * (scattered * phase * visible);
}

fn physical_night_glow(dir: vec3<f32>, beyond: vec3<f32>) -> vec3<f32> {
    let elevation = clamp(dir.y, -1.0, 1.0);
    let toward_horizon = pow(1.0 - clamp(elevation, 0.0, 1.0), 2.6);
    var color = mix(NIGHT_ZENITH, NIGHT_HORIZON, toward_horizon) * 0.55;
    color += AIRGLOW * clamp((air_mass(elevation, 14.0) - 1.0) * 0.075, 0.0, 1.4);
    color += milky_way(celestial_frame(dir)) * beyond;
    color *= mix(1.0, 0.22, 1.0 - smoothstep(-0.10, 0.0, dir.y));
    return color;
}

fn physical_sky_haze(color: vec3<f32>, direction: vec3<f32>) -> vec3<f32> {
    return physical_sky_haze_beyond(color, direction, 1.0);
}

fn physical_sky_haze_beyond(color: vec3<f32>, direction: vec3<f32>, near: f32) -> vec3<f32> {
    let sigma = sky.atmosphere_params.x;
    if sigma <= 0.0 { return color; }
    let ground = select(0.0, planet_ground_weight(), atmosphere_meets_ground(direction));
    let thickness = clamp(sigma * 67.2, 0.0, 0.92) * ground_layers_weight() * (1.0 - ground);
    let horizon = pow(clamp(1.0 - abs(direction.y), 0.0, 1.0), 2.5);
    var amount = thickness * horizon;
    let haze = sky.atmosphere_decay.a;
    if haze > 0.0 {
        amount = clamp(amount + thickness * haze * 0.08 * horizon, 0.0, 0.97);
    }
    let albedo = sky.atmosphere_color.rgb;
    let glare = sky.atmosphere_color.a;
    let sun = normalize(sky.sun_dir.xyz);
    let g = 0.72;
    let cos_sun = dot(direction, sun);
    let lobe = (1.0 - g * g) / pow(max(1.0 + g * g - 2.0 * g * cos_sun, 1e-4), 1.5);
    let peak = (1.0 - g * g) / pow((1.0 - g) * (1.0 - g), 1.5);
    let key = atmosphere.key.rgb;
    let glow = albedo * (key * (0.7 + glare * 0.5 * lobe / peak)
        + atmosphere_skylight() + atmosphere.ambient.rgb * 0.1);
    let beyond = clamp(1.0 - (1.0 - amount) / max(near, 1e-3), 0.0, 1.0);
    return mix(color, glow, beyond);
}

fn sky_near_haze_transmittance(direction: vec3<f32>) -> f32 {
    if atmosphere.fog.z < 0.5 { return 1.0; }
    let begin = max(sky.atmosphere_params.y, 0.0);
    let travelled = max(atmosphere.fog.x - begin, 0.0);
    var inverse_height = sky.atmosphere_params.z;
    var ground = sky.atmosphere_params.w;
    if inverse_height <= 0.0 {
        inverse_height = 1.0 / 7.0;
        ground = atmosphere.fog.w;
    }
    let from_height = atmosphere.fog.w + direction.y * begin - ground;
    let to_height = from_height + direction.y * travelled;
    let low = min(from_height, to_height);
    let high = max(from_height, to_height);
    let span = high - low;
    var mean = exp(-max(low, 0.0) * inverse_height);
    if span >= 1e-3 {
        let below = clamp(-low / span, 0.0, 1.0);
        let above = (exp(-max(low, 0.0) * inverse_height) - exp(-max(high, 0.0) * inverse_height))
            / (inverse_height * span);
        mean = below + above;
    }
    let absorption = mix(vec3<f32>(1.0), sky.atmosphere_decay.rgb, 0.85);
    let extinction = dot(vec3<f32>(2.0) - absorption, vec3<f32>(1.0 / 3.0));
    return exp(-max(sky.atmosphere_params.x, 0.0) * mean * travelled * extinction);
}

fn sky_hazed(color: vec3<f32>, dir: vec3<f32>, bodies: bool) -> vec3<f32> {
    if !bodies || !scene_fog_active() {
        return physical_sky_haze(color, dir);
    }
    var near = 1.0;
    if volumetric_fog_active() {
        near = sky_near_haze_transmittance(dir);
    }
    let hazed = physical_sky_haze_beyond(color, dir, near);
    let fog = scene_fog(dir, 1e9);
    return hazed * fog.a + fog.rgb;
}

fn ground_layers_weight() -> f32 {
    let altitude = atmosphere_camera_radius() - atmosphere.planet.x;
    return 1.0 - smoothstep(3.0, 15.0, altitude);
}

const BELOW_HORIZON_FLOOR: f32 = 0.45;

fn sky_below_horizon(dir: vec3<f32>, color: vec3<f32>) -> vec3<f32> {
    let weight = ground_layers_weight() * (1.0 - planet_ground_weight());
    if weight <= 0.0 || dir.y >= 0.0 {
        return color;
    }
    let reflected = vec3<f32>(dir.x, -dir.y, dir.z);
    let aureole = sun_aureole(reflected, atmosphere_sky_transmittance(reflected))
        * (1.0 - smoothstep(0.0, 0.06, -dir.y));
    let mirrored = atmosphere_sky(reflected) + aureole;
    let depth = smoothstep(0.0, 0.9, -dir.y);
    return mix(color, mirrored * mix(1.0, BELOW_HORIZON_FLOOR, depth), weight);
}

const CIRRUS_ALTITUDE_KM: f32 = 8.5;
const CIRRUS_BANK_KM: f32 = 22.0;
const CIRRUS_FIBRE_KM: f32 = 3.0;
const CIRRUS_FIBRE_STRETCH: f32 = 7.0;
const CIRRUS_WIND: vec2<f32> = vec2<f32>(0.8660254, 0.5);
const CIRRUS_DRIFT_KM_PER_SECOND: f32 = 0.012;

fn cirrus_fbm(p: vec2<f32>, footprint: f32, octaves: i32) -> f32 {
    var value = 0.0;
    var amplitude = 0.5;
    var frequency = 1.0;
    var total = 0.0;
    for (var octave = 0; octave < octaves; octave += 1) {
        let sample_footprint = footprint * frequency;
        if sample_footprint >= 1.0 {
            value += amplitude * 0.5;
        } else {
            let detail = 1.0 - smoothstep(0.25, 1.0, sample_footprint);
            value += amplitude * mix(0.5, value_noise(p * frequency + f32(octave) * 17.3), detail);
        }
        total += amplitude;
        frequency *= 2.13;
        amplitude *= 0.5;
    }
    return value / total;
}

fn cirrus_density(dir: vec3<f32>, mu: f32, distance: f32) -> f32 {
    let drift = CIRRUS_WIND * sky.settings.w * CIRRUS_DRIFT_KM_PER_SECOND;
    let ground = dir.xz * distance + drift;
    let along = vec2<f32>(dot(ground, CIRRUS_WIND), dot(ground, vec2<f32>(-CIRRUS_WIND.y, CIRRUS_WIND.x)));
    let pixel = select(0.0015, sky_pixel_angle, sky_pixel_angle > 0.0);
    let footprint_km = pixel * distance / max(mu, 0.02);

    let banks = cirrus_fbm(along / CIRRUS_BANK_KM + vec2<f32>(3.7, 1.9), footprint_km / CIRRUS_BANK_KM, 4);
    let body = smoothstep(0.45, 0.68, banks);
    if body <= 0.0 {
        return 0.0;
    }
    let bend = cirrus_fbm(along / (CIRRUS_BANK_KM * 0.4) + vec2<f32>(9.1, 4.4), footprint_km / (CIRRUS_BANK_KM * 0.4), 3) - 0.5;
    let fibre_at = vec2<f32>(along.x / CIRRUS_FIBRE_KM, (along.y / CIRRUS_FIBRE_KM + bend * 1.2) * CIRRUS_FIBRE_STRETCH);
    let fibre_footprint = footprint_km / CIRRUS_FIBRE_KM * CIRRUS_FIBRE_STRETCH;
    let fibres = cirrus_fbm(fibre_at, fibre_footprint, 5);
    return body * smoothstep(0.38, 0.78, fibres);
}

fn physical_cirrus(dir: vec3<f32>, sun: vec3<f32>) -> vec4<f32> {
    let r = atmosphere_camera_radius();
    let layer = atmosphere_bottom() + CIRRUS_ALTITUDE_KM;
    if dir.y <= 0.0 || r >= layer {
        return vec4<f32>(0.0);
    }
    let up = atmosphere.camera.xyz / r;
    let mu = dot(dir, up);
    let distance = atmosphere_distance_to_sphere(r, mu, layer);
    let amount = select(1.0, sky.cloud_motion.w, sky.cloud_params.w > 0.5);
    var depth = 0.0;
    if sky.settings.x < -0.5 {
        let shown = textureSampleLevel(skybox, sky_sampler, dir, 0.0).r * amount;
        depth = -log(1.0 - min(shown, 0.98));
    } else {
        depth = cirrus_density(dir, mu, distance) * amount * 1.6 / max(mu, 0.12);
    }
    if depth <= 0.0 {
        return vec4<f32>(0.0);
    }
    let alpha = 1.0 - exp(-depth);

    let mu_sun = dot(sun, up);
    var light = vec3<f32>(0.0);
    if !atmosphere_hits_ground(layer, mu_sun) {
        let sunlight = atmosphere.sun_illuminance.rgb * atmosphere_sample_transmittance(layer, mu_sun);
        let nu = dot(dir, sun);
        let phase = mix(0.07957747, atmosphere_mie_phase(nu, 0.78), 0.55);
        light += sunlight * phase * (1.0 + 0.4 * depth);
    }
    let night = atmosphere_night();
    if night > 0.001 {
        let moon = normalize(atmosphere.moon_direction.xyz);
        let mu_moon = dot(moon, up);
        if !atmosphere_hits_ground(layer, mu_moon) {
            let moonlight = atmosphere.moon_illuminance.rgb * atmosphere_sample_transmittance(layer, mu_moon);
            light += moonlight * mix(0.07957747, atmosphere_mie_phase(dot(dir, moon), 0.78), 0.55);
        }
        light += NIGHT_ZENITH * night;
    }
    light += atmosphere_skylight() * 0.9;
    let air = atmosphere_aerial_perspective(dir, distance);
    let seen = light * air.a + air.rgb;
    let horizon = smoothstep(0.0, 0.10, mu);
    let cover = alpha * horizon * ground_layers_weight();
    return vec4<f32>(seen * cover, cover);
}

fn planet_cloud_shade(dir: vec3<f32>) -> vec3<f32> {
    let weight = planet_ground_weight();
    if weight <= 0.0 || atmosphere.cloud_shape.y < 0.5 || !atmosphere_meets_ground(dir) {
        return vec3<f32>(0.0);
    }
    let sun = normalize(atmosphere.sun_direction.xyz);
    if sun.y <= 0.0 {
        return vec3<f32>(0.0);
    }
    let r = atmosphere_camera_radius();
    let up = atmosphere.camera.xyz / max(r, 1e-4);
    let mu = dot(dir, up);
    let reach = atmosphere_distance_to_ground(r, mu);
    let hit = atmosphere.camera.xyz + dir * reach;
    let normal = hit / max(length(hit), 1e-4);
    let ground = dir.xz * reach;
    let uv = (ground - atmosphere.cloud_shadow.xy) / atmosphere.cloud_color.w + vec2<f32>(0.5);
    let edge = max(abs(uv.x - 0.5), abs(uv.y - 0.5));
    if edge >= 0.5 {
        return vec3<f32>(0.0);
    }
    let depth = textureSampleLevel(sky_cloud_shadow_map, atmosphere_clamp_sampler, uv, 0.0).x;
    let shadow = mix(mix(0.4, 1.0, exp(-depth)), 1.0, smoothstep(0.4, 0.5, edge));
    let bottom = atmosphere_bottom();
    let through = clamp(
        atmosphere_sample_transmittance(bottom, -dot(dir, normal))
            / max(atmosphere_sample_transmittance(r, -mu), vec3<f32>(1e-6)),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    let sun_mu = dot(sun, normal);
    let direct = atmosphere_sample_transmittance(bottom, sun_mu) * max(sun_mu, 0.0)
        * atmosphere.sun_illuminance.rgb * atmosphere.planet.w / ATMOSPHERE_PI;
    return through * direct * (1.0 - shadow) * weight;
}

fn physical_sky(dir: vec3<f32>, bodies: bool) -> vec3<f32> {
    let sun = normalize(atmosphere.sun_direction.xyz);
    let beyond = atmosphere_sky_transmittance(dir);
    var color = max(atmosphere_sky(dir) - planet_cloud_shade(dir), vec3<f32>(0.0));
    if bodies {
        color = sky_below_horizon(dir, color + sun_aureole(dir, beyond));
    }
    let night = atmosphere_night();
    if night > 0.001 {
        color += physical_night_glow(dir, beyond) * night;
    }
    let stars_out = 1.0 - smoothstep(-0.20, -0.08, sun.y);
    color += star_layer(celestial_frame(dir), true) * beyond * stars_out * atmosphere.sky_key.w;
    if sky.cloud_params.w < 0.5 || sky.cloud_motion.w > 0.0 {
        let cirrus = physical_cirrus(dir, sun);
        color = color * (1.0 - cirrus.w) + cirrus.rgb;
    }
    if volumetric_clouds_active() {
        if bodies && sky.settings.z > 0.5 {
            color += physical_sun_body(dir, beyond);
            color += moon_body(dir, moon_direction(), 1.0) * beyond;
        }
        color = volumetric_clouds(color, dir, bodies);
        return sky_hazed(color, dir, bodies);
    }
    let clouds = cloud_layer(dir, color) * ground_layers_weight();
    color = color * (1.0 - clouds.w) + clouds.rgb;
    if bodies && sky.settings.z > 0.5 {
        let through = cloud_body_transmission(clouds.w);
        color += physical_sun_body(dir, beyond) * through;
        color += moon_body(dir, moon_direction(), through) * beyond;
    }
    return sky_hazed(color, dir, bodies);
}
