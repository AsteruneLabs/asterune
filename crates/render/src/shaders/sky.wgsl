struct SkyUniforms {
    ndc_to_ray:    mat4x4<f32>,
    sun_dir:       vec4<f32>,
    settings:      vec4<f32>,
    cloud_params:  vec4<f32>,
    cloud_color:   vec4<f32>,
    cloud_wind:    vec4<f32>,
    cloud_pattern: vec4<f32>,
    cloud_motion:  vec4<f32>,
    atmosphere_color:  vec4<f32>,
    atmosphere_decay:  vec4<f32>,
    atmosphere_params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sky: SkyUniforms;
@group(0) @binding(1) var skybox: texture_cube<f32>;
@group(0) @binding(2) var sky_sampler: sampler;

var<private> sky_pixel: vec2<f32>;
var<private> sky_pixel_angle: f32 = 0.0;

struct VertOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}



fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    return fract((q.x + q.y) * (q.x + q.y + 45.32));
}

fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let local = fract(p);
    let s = local * local * (vec2<f32>(3.0) - 2.0 * local);
    return mix(mix(hash21(cell), hash21(cell + vec2<f32>(1.0, 0.0)), s.x),
               mix(hash21(cell + vec2<f32>(0.0, 1.0)), hash21(cell + vec2<f32>(1.0, 1.0)), s.x), s.y);
}

fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031 + vec3<f32>(0.1031, 0.11369, 0.13787));
    q += vec3<f32>(dot(q, q.yzx + 33.33));
    return fract((q.x + q.y) * q.z);
}

fn value_noise3(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let local = fract(p);
    let s = local * local * (vec3<f32>(3.0) - 2.0 * local);
    let x00 = mix(hash31(cell), hash31(cell + vec3<f32>(1.0, 0.0, 0.0)), s.x);
    let x10 = mix(hash31(cell + vec3<f32>(0.0, 1.0, 0.0)), hash31(cell + vec3<f32>(1.0, 1.0, 0.0)), s.x);
    let x01 = mix(hash31(cell + vec3<f32>(0.0, 0.0, 1.0)), hash31(cell + vec3<f32>(1.0, 0.0, 1.0)), s.x);
    let x11 = mix(hash31(cell + vec3<f32>(0.0, 1.0, 1.0)), hash31(cell + vec3<f32>(1.0, 1.0, 1.0)), s.x);
    return mix(mix(x00, x10, s.y), mix(x01, x11, s.y), s.z);
}


const RAYLEIGH_DEPTH: vec3<f32> = vec3<f32>(0.0464, 0.1085, 0.2648);
const OZONE_DEPTH: vec3<f32> = vec3<f32>(0.0098, 0.0282, 0.0013);
const MIE_DEPTH: f32 = 0.0210;

const RAYLEIGH_HORIZON: f32 = 38.0;
const MIE_HORIZON: f32 = 90.0;
const OZONE_HORIZON: f32 = 22.0;

const AEROSOL_FORWARD: f32 = 0.15;
const AEROSOL_FORWARD_G: f32 = 0.955;

const SUNLIGHT: f32 = 54.0;

const SUN_RADIUS: f32 = 0.0130;

const SUN_RADIANCE: f32 = 9000.0;

fn air_mass(cosine: f32, horizon: f32) -> f32 {
    let inverse = 1.0 / horizon;
    return (1.0 + inverse) / max(cosine + inverse, inverse * 0.08);
}

fn optical_depth(cosine: f32) -> vec3<f32> {
    return RAYLEIGH_DEPTH * air_mass(cosine, RAYLEIGH_HORIZON)
        + vec3<f32>(MIE_DEPTH * air_mass(cosine, MIE_HORIZON))
        + OZONE_DEPTH * air_mass(cosine, OZONE_HORIZON);
}

fn rayleigh_phase(mu: f32) -> f32 {
    return 0.05968310365 * (1.0 + mu * mu);
}

fn mie_phase(mu: f32, g: f32) -> f32 {
    let gg = g * g;
    let denominator = 1.0 + gg - 2.0 * g * mu;
    return 0.0795774715 * (1.0 - gg) / pow(max(denominator, 1e-4), 1.5);
}

fn aerosol_phase(mu: f32) -> f32 {
    return mix(mie_phase(mu, 0.76), mie_phase(mu, AEROSOL_FORWARD_G), AEROSOL_FORWARD);
}

fn sunlight_low(elevation: f32) -> vec3<f32> {
    let gate = smoothstep(-0.19, -0.03, elevation);
    if gate <= 0.0 { return vec3<f32>(0.0); }
    return exp(-optical_depth(max(elevation + 0.055, 0.010))) * gate;
}

fn sunlight_high(elevation: f32) -> vec3<f32> {
    let gate = smoothstep(-0.34, -0.06, elevation);
    if gate <= 0.0 { return vec3<f32>(0.0); }
    let cosine = max(elevation + 0.26, 0.012);
    let depth = RAYLEIGH_DEPTH * air_mass(cosine, RAYLEIGH_HORIZON) * 0.45
        + OZONE_DEPTH * air_mass(cosine, OZONE_HORIZON) * 2.4;
    return exp(-depth) * gate;
}

fn scattered_daylight(dir: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let mu = dot(dir, sun);
    let view_up = max(dir.y, 0.0);
    let rayleigh_view = RAYLEIGH_DEPTH * air_mass(view_up, RAYLEIGH_HORIZON);
    let mie_view = MIE_DEPTH * air_mass(view_up, MIE_HORIZON);
    let ozone_view = OZONE_DEPTH * air_mass(view_up, OZONE_HORIZON);
    let total = rayleigh_view + vec3<f32>(mie_view) + ozone_view;
    let scattered_fraction = vec3<f32>(1.0) - exp(-total);
    let weighted = rayleigh_view * rayleigh_phase(mu) + vec3<f32>(mie_view * aerosol_phase(mu));
    let single = weighted / max(total, vec3<f32>(1e-4)) * scattered_fraction;
    let ambient = (rayleigh_view + vec3<f32>(mie_view * 0.4))
        / max(total, vec3<f32>(1e-4)) * scattered_fraction;
    let low = sunlight_low(sun.y);
    var color = single * low + ambient * 0.020 * (low * 0.55 + sunlight_high(sun.y));
    color *= SUNLIGHT;
    color *= mix(1.0, 0.30, 1.0 - smoothstep(-0.12, 0.0, dir.y));
    return color;
}


const AIRGLOW: vec3<f32> = vec3<f32>(0.0060, 0.0105, 0.0080);

const GALACTIC_POLE: vec3<f32> = vec3<f32>(0.3506, 0.6210, -0.7011);
const GALACTIC_CORE: vec3<f32> = vec3<f32>(0.8578, 0.0953, 0.5051);

fn milky_way(dir: vec3<f32>) -> vec3<f32> {
    let latitude = dot(dir, GALACTIC_POLE);
    let core_band = exp(-latitude * latitude * 150.0);
    let wide_band = exp(-latitude * latitude * 20.0);
    var band = core_band * 0.72 + wide_band * 0.34;
    if band < 0.004 { return vec3<f32>(0.0); }
    let longitude = dot(dir, GALACTIC_CORE);
    band *= mix(0.40, 1.45, smoothstep(-0.75, 0.85, longitude));
    let coarse = value_noise3(dir * 4.5);
    let medium = value_noise3(dir * 11.0 + 17.0);
    let fine = value_noise3(dir * 26.0 + 41.0);
    band *= mix(0.18, 1.25, coarse * 0.62 + medium * 0.38);
    band *= 0.70 + 0.66 * fine;
    let grain = value_noise3(dir * 85.0);
    band *= 0.84 + 0.52 * grain * grain;
    band *= 1.0 - 0.82 * smoothstep(0.44, 0.78, medium * 0.7 + coarse * 0.3);
    let warmth = smoothstep(-0.1, 0.75, longitude) * core_band;
    let tint = mix(vec3<f32>(0.72, 0.80, 1.00), vec3<f32>(1.00, 0.90, 0.78), warmth * 0.8);
    return tint * band * 0.048;
}

fn night_dome(dir: vec3<f32>, moon: vec3<f32>) -> vec3<f32> {
    let elevation = clamp(dir.y, -1.0, 1.0);
    let toward_horizon = pow(1.0 - clamp(elevation, 0.0, 1.0), 2.6);
    var color = mix(NIGHT_ZENITH, NIGHT_HORIZON, toward_horizon);
    color += AIRGLOW * clamp((air_mass(elevation, 14.0) - 1.0) * 0.075, 0.0, 1.4);
    color += milky_way(dir);
    let moon_up = smoothstep(-0.12, 0.16, moon.y);
    if moon_up > 0.0 {
        let mu = dot(dir, moon);
        let halo = mie_phase(mu, 0.62) * 0.60 + rayleigh_phase(mu) * 1.30;
        color += vec3<f32>(0.62, 0.72, 1.00) * halo * moon_up * 0.055
            * mix(1.0, 2.2, toward_horizon);
    }
    color *= mix(1.0, 0.22, 1.0 - smoothstep(-0.10, 0.0, dir.y));
    return color;
}

const STAR_POINT_PIXELS: f32 = 0.6;

fn star_layer(dir: vec3<f32>, point: bool) -> vec3<f32> {
    if sky.settings.y <= 0.0 || sky.settings.z < 0.5 { return vec3<f32>(0.0); }
    let visibility = 1.0 - smoothstep(-0.20, 0.04, sky.sun_dir.y);
    if visibility <= 0.002 { return vec3<f32>(0.0); }

    let a = abs(dir);
    var face = 0.0;
    var face_uv = dir.zy / a.x;
    if a.y >= a.x && a.y >= a.z {
        face = select(3.0, 2.0, dir.y >= 0.0);
        face_uv = dir.xz / a.y;
    } else if a.z >= a.x {
        face = select(5.0, 4.0, dir.z >= 0.0);
        face_uv = dir.xy / a.z;
    } else {
        face = select(1.0, 0.0, dir.x >= 0.0);
    }
    let uv = (face_uv * 0.5 + 0.5) * 64.0;
    let cell = floor(uv) + vec2<f32>(face * 41.0, face * 73.0);
    let local = fract(uv) - 0.5;
    let seed = hash21(cell);
    let population = clamp(sky.settings.y / 24576.0, 0.0, 1.0);
    if seed > population { return vec3<f32>(0.0); }

    let draw = hash21(cell + 7.0);
    let magnitude = draw * draw * draw;
    let brightness = mix(0.035, 1.75, magnitude);
    let radius = mix(0.060, 0.165, magnitude);
    let offset = vec2<f32>(hash21(cell + 17.0), hash21(cell + 31.0)) - 0.5;
    let d = length(local - offset * 0.88) / radius;
    var intensity = (exp(-d * d * 11.0) + exp(-d * d * 3.0) * 0.13) * brightness;
    if point && sky_pixel_angle > 0.0 {
        let flux = brightness * radius * radius * 3.14159265 * (1.0 / 11.0 + 0.13 / 3.0);
        let cell_angle = (2.0 / 64.0) / (1.0 + dot(face_uv, face_uv));
        let star_uv = face_uv + (offset * 0.88 - local) * (2.0 / 64.0);
        var star = vec3<f32>(sign(dir.x), star_uv.y, star_uv.x);
        if a.y >= a.x && a.y >= a.z {
            star = vec3<f32>(star_uv.x, sign(dir.y), star_uv.y);
        } else if a.z >= a.x {
            star = vec3<f32>(star_uv.x, star_uv.y, sign(dir.z));
        }
        let away = length(cross(normalize(dir), normalize(star)));
        let sigma = STAR_POINT_PIXELS * sky_pixel_angle;
        let flux_sr = flux * cell_angle * cell_angle;
        intensity = flux_sr / (6.2831853 * sigma * sigma) * exp(-away * away / (2.0 * sigma * sigma));
    } else if !point && magnitude > 0.55 {
        let spikes = exp(-abs(local.x - offset.x * 0.88) / (radius * 0.30))
            + exp(-abs(local.y - offset.y * 0.88) / (radius * 0.30));
        intensity += spikes * exp(-d * d * 0.22) * brightness * 0.10;
    }
    let air = clamp((air_mass(dir.y, RAYLEIGH_HORIZON) - 1.0) * 0.25, 0.0, 1.0);
    let phase = seed * 91.0;
    intensity *= 1.0 + air * 0.55
        * (sin(sky.settings.w * 3.1 + phase) * 0.6 + sin(sky.settings.w * 7.3 + phase * 2.7) * 0.4);
    intensity *= exp(-(air_mass(dir.y, RAYLEIGH_HORIZON) - 1.0) * 0.085);

    let pick = hash21(cell + 79.0);
    var tint = vec3<f32>(1.00, 0.97, 0.92);
    if pick < 0.10 { tint = vec3<f32>(0.72, 0.82, 1.00); }
    else if pick < 0.30 { tint = vec3<f32>(0.88, 0.93, 1.00); }
    else if pick < 0.72 { tint = vec3<f32>(1.00, 0.98, 0.94); }
    else if pick < 0.92 { tint = vec3<f32>(1.00, 0.92, 0.74); }
    else { tint = vec3<f32>(1.00, 0.78, 0.60); }
    return tint * max(intensity, 0.0) * visibility * 0.85;
}


fn cloud_fbm(p: vec2<f32>, evolution: f32, footprint: f32) -> f32 {
    let churn = vec2<f32>(0.7, 0.4) * evolution;
    let warp_detail = 1.0 - smoothstep(0.25, 1.0, footprint * 0.5);
    let warp = (vec2<f32>(value_noise(p * 0.5 + 4.7 + churn), value_noise(p * 0.5 + 19.3 - churn)) - 0.5)
        * warp_detail;
    let q = p + warp * 1.6;
    var value = 0.0;
    var amplitude = 0.5;
    var frequency = 1.0;
    for (var octave = 0; octave < 5; octave += 1) {
        let detail = 1.0 - smoothstep(0.25, 1.0, footprint * frequency);
        value += amplitude * mix(0.5, value_noise(q * frequency + f32(octave) * 13.1), detail);
        frequency *= 2.07;
        amplitude *= 0.5;
    }
    return value / 0.96875;
}

fn cloud_shading(thickness: f32, toward_sun: f32, sun_elevation: f32, dome: vec3<f32>) -> vec3<f32> {
    let transmitted = mix(1.0, 0.16, thickness);
    let rim = pow(clamp(toward_sun, 0.0, 1.0), 7.0) * (1.0 - thickness * 0.85);
    if physical_sky_active() {
        return atmosphere.sky_key.rgb * (transmitted * 0.85 + rim * 1.6) + dome * 0.85;
    }
    let sun_color = sunlight_low(sun_elevation) * SUNLIGHT;
    return sun_color * (transmitted * 0.030 + rim * 0.055) + dome * 0.85;
}

const CLOUD_LAYER_FREQUENCY: f32 = 2.0;

fn cloud_layer(dir: vec3<f32>, dome: vec3<f32>) -> vec4<f32> {
    if sky.cloud_params.w < 0.5 || dir.y <= 0.0 { return vec4<f32>(0.0); }
    let cover = sky.cloud_params.x;
    let density = sky.cloud_params.y;
    if cover <= 0.001 { return vec4<f32>(0.0); }
    let wind = vec2<f32>(sky.cloud_color.w, sky.cloud_wind.x);
    let drift = wind * sky.cloud_params.z * sky.settings.w * 0.004;
    let authored = dot(sky.cloud_pattern.zw, sky.cloud_pattern.zw) > 0.5;
    let turn = select(vec2<f32>(1.0, 0.0), sky.cloud_pattern.zw, authored);
    let inverse_scale = select(1.0, sky.cloud_motion.x, authored);
    let height = dir.y + 0.02;
    let ground = dir.xz / height * CLOUD_LAYER_FREQUENCY + drift;
    let p = mat2x2<f32>(turn.x, turn.y, -turn.y, turn.x) * ground * inverse_scale + sky.cloud_pattern.xy;
    let footprint = 0.0015 * CLOUD_LAYER_FREQUENCY * inverse_scale / (height * height);
    let noise = cloud_fbm(p, sky.cloud_motion.z, footprint);
    let banks = (value_noise(p * 0.45 + 31.7) - 0.5) * sky.cloud_motion.y * 0.25;
    let fitted = ((1.1949 * cover - 1.4993) * cover - 0.1335) * cover + 0.6494;
    let thinning = (1.0 - smoothstep(0.04, 0.6, dir.y)) * 0.15 * (1.0 - smoothstep(0.85, 1.0, cover));
    let threshold = mix(fitted, -0.3, smoothstep(0.92, 1.0, cover)) - banks + thinning;
    let edge = mix(0.12, 0.3, smoothstep(0.1, 1.0, footprint));
    var coverage = smoothstep(threshold, threshold + edge, noise);
    coverage *= smoothstep(0.0, 0.14, dir.y);
    coverage *= mix(1.0, 0.86, smoothstep(0.75, 1.0, dir.y));
    coverage *= 1.0 - exp(-4.0 * density);
    if coverage <= 0.002 { return vec4<f32>(0.0); }
    let sun = normalize(sky.sun_dir.xyz);
    let thickness = clamp((noise - threshold) / 0.4, 0.0, 1.0);
    let color = sky.cloud_color.rgb
        * cloud_shading(thickness, dot(normalize(dir), sun), sun.y, dome);
    return vec4<f32>(color * coverage, coverage);
}

fn cloud_body_transmission(coverage: f32) -> f32 {
    let clear = 1.0 - clamp(coverage, 0.0, 1.0);
    return clear * clear * clear * clear;
}

fn default_cirrus(dir: vec3<f32>, sun: vec3<f32>, dome: vec3<f32>) -> vec4<f32> {
    if dir.y <= 0.005 { return vec4<f32>(0.0); }
    let p = dir.xz / max(dir.y + 0.16, 0.16) * vec2<f32>(1.5, 3.2) + vec2<f32>(sky.settings.w * 0.004, 0.0);
    let noise = cloud_fbm(p, 0.0, 0.0);
    var coverage = smoothstep(0.52, 0.76, noise) * 0.70;
    coverage *= smoothstep(0.02, 0.22, dir.y) * (1.0 - smoothstep(0.72, 1.0, dir.y) * 0.55);
    if coverage <= 0.002 { return vec4<f32>(0.0); }
    let thickness = clamp((noise - 0.52) / 0.30, 0.0, 1.0) * 0.55;
    let color = vec3<f32>(1.0) * cloud_shading(thickness, dot(dir, sun), sun.y, dome);
    return vec4<f32>(color * coverage, coverage);
}


fn procedural_sky(dir: vec3<f32>) -> vec3<f32> {
    let sun = normalize(sky.sun_dir.xyz);
    let day_gain = clamp(sky.sun_dir.w, 0.0, 1.0);
    var color = scattered_daylight(dir, sun) * day_gain;
    let night = 1.0 - smoothstep(-0.13, 0.03, sun.y);
    if night > 0.001 {
        color += night_dome(dir, -sun) * night;
    }
    if sky.cloud_params.w < 0.5 {
        let cirrus = default_cirrus(dir, sun, color);
        color = color * (1.0 - cirrus.w) + cirrus.rgb;
    }
    return color;
}

fn custom_sky(dir: vec3<f32>, level: f32) -> vec3<f32> {
    let color = textureSampleLevel(skybox, sky_sampler, dir, level).rgb;
    if sky.settings.x < 1.5 {
        return color;
    }
    let sun = normalize(sky.sun_dir.xyz);
    let night = 1.0 - smoothstep(-0.13, 0.03, sun.y);
    return color * environment_map_daylight(sun.y) + night_dome(dir, -sun) * night;
}

fn sky_atmosphere(color: vec3<f32>, direction: vec3<f32>) -> vec3<f32> {
    let sigma = sky.atmosphere_params.x;
    if sigma <= 0.0 { return color; }
    let thickness = clamp(sigma * 67.2, 0.0, 0.92);
    let horizon = pow(clamp(1.0 - abs(direction.y), 0.0, 1.0), 2.5);
    var haze_amount = thickness * horizon;
    let haze = sky.atmosphere_decay.a;
    if haze > 0.0 {
        haze_amount = clamp(haze_amount + thickness * haze * 0.08 * horizon, 0.0, 0.97);
    }
    var scattered = sky.atmosphere_color.rgb;
    let glare = sky.atmosphere_color.a;
    if glare > 0.0 {
        let cos_sun = dot(direction, normalize(sky.sun_dir.xyz));
        let g = 0.72;
        let denominator = 1.0 + g * g - 2.0 * g * cos_sun;
        let lobe = (1.0 - g * g) / pow(max(denominator, 1e-4), 1.5);
        let peak = (1.0 - g * g) / pow((1.0 - g) * (1.0 - g), 1.5);
        scattered += sky.atmosphere_color.rgb * glare * (lobe / peak) * thickness * 0.9;
    }
    let daylight = mix(0.03, 1.0, smoothstep(-0.18, 0.15, sky.sun_dir.y));
    return mix(color, scattered * daylight, haze_amount);
}


fn body_offset(dir: vec3<f32>, body: vec3<f32>) -> vec2<f32> {
    let right = normalize(cross(select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(body.y) > 0.95), body));
    let up = cross(body, right);
    return vec2<f32>(dot(dir, right), dot(dir, up));
}

fn body_uv(dir: vec3<f32>, body: vec3<f32>, radius: f32) -> vec2<f32> {
    return select(vec2<f32>(1e6), body_offset(dir, body) / radius, dot(dir, body) > 0.0);
}

fn sun_radius() -> f32 {
    return select(SUN_RADIUS, atmosphere.sun_direction.w, atmosphere.sun_direction.w > 0.0);
}

fn moon_radius() -> f32 {
    return select(sin(atan(250.0 / 2700.0)), atmosphere.moon_direction.w, atmosphere.moon_direction.w > 0.0);
}

fn moon_direction() -> vec3<f32> {
    let moon = atmosphere.moon_direction.xyz;
    return select(-normalize(sky.sun_dir.xyz), normalize(moon), dot(moon, moon) > 0.5);
}

fn sun_body(dir: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let visible = smoothstep(-0.14, 0.02, sun.y);
    if visible <= 0.0 { return vec3<f32>(0.0); }
    let flattening = 1.0 + 0.22 * (1.0 - smoothstep(0.0, 0.09, sun.y));
    let offset = body_offset(dir, sun);
    let r = length(vec2<f32>(offset.x, offset.y * flattening)) / sun_radius();
    let feather = max(fwidth(r) * 0.5, 1e-4);
    if r >= 1.0 + feather || dot(dir, sun) <= 0.0 { return vec3<f32>(0.0); }
    let refracted = sun.y + 0.0100 * (1.0 - smoothstep(0.0, 0.14, sun.y));
    let transmitted = exp(-optical_depth(refracted));
    let limb = 0.35 + 0.65 * sqrt(max(1.0 - r * r, 0.0));
    let disc = (1.0 - smoothstep(1.0 - feather, 1.0 + feather, r)) * limb;
    return transmitted * (SUN_RADIANCE * disc * visible * clamp(sky.sun_dir.w, 0.0, 1.0));
}

const MOON_GLOW_REACH: f32 = 19.0;

fn moon_body(dir: vec3<f32>, moon: vec3<f32>, occlusion: f32) -> vec3<f32> {
    let visible = smoothstep(-0.24, -0.02, moon.y);
    if visible <= 0.0 { return vec3<f32>(0.0); }
    let radius = moon_radius();
    let uv = body_uv(dir, moon, radius);
    let r = length(uv);
    if r > MOON_GLOW_REACH { return vec3<f32>(0.0); }
    var color = vec3<f32>(0.0);
    let sun_toward = normalize(sky.sun_dir.xyz);
    let right = normalize(cross(select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(moon.y) > 0.95), moon));
    let up = cross(moon, right);
    let surface_normal = right * uv.x + up * uv.y - moon * sqrt(max(1.0 - r * r, 0.0));
    let terminator = smoothstep(-0.06, 0.06, dot(surface_normal, sun_toward));
    let lit_fraction = select(
        1.0,
        atmosphere.moon_illuminance.w,
        dot(atmosphere.moon_direction.xyz, atmosphere.moon_direction.xyz) > 0.5,
    );
    let lit = select(mix(0.015, 1.0, terminator), 1.0, lit_fraction >= 0.999);
    if r < 1.02 {
        var albedo = 0.74;
        albedo *= 0.88 + 0.26 * value_noise(uv * 2.3 + 4.0);
        albedo -= 0.32 * (1.0 - smoothstep(0.10, 0.44, length(uv - vec2<f32>(-0.30, 0.30))));
        albedo -= 0.26 * (1.0 - smoothstep(0.08, 0.34, length(uv - vec2<f32>(0.12, 0.46))));
        albedo -= 0.30 * (1.0 - smoothstep(0.10, 0.40, length(uv - vec2<f32>(0.38, -0.14))));
        albedo -= 0.21 * (1.0 - smoothstep(0.06, 0.26, length(uv - vec2<f32>(-0.46, -0.18))));
        albedo -= 0.16 * (1.0 - smoothstep(0.05, 0.22, length(uv - vec2<f32>(-0.04, -0.04))));
        albedo += 0.09 * (value_noise(uv * 9.0 + 13.0) - 0.5);
        albedo += 0.06 * (value_noise(uv * 21.0 + 31.0) - 0.5);
        let ray_crater = length(uv - vec2<f32>(-0.16, -0.60));
        albedo += 0.20 * exp(-ray_crater * ray_crater * 240.0);
        albedo += 0.09 * exp(-ray_crater * 7.0)
            * (0.5 + 0.5 * sin(atan2(uv.y + 0.60, uv.x + 0.16) * 13.0));
        let limb = pow(clamp(1.0 - r * r, 0.0, 1.0), 0.16);
        let mask = 1.0 - smoothstep(0.975, 1.02, r);
        color += vec3<f32>(0.98, 0.97, 0.94) * max(albedo, 0.0) * limb * mask * 0.82 * lit;
    }
    color += vec3<f32>(0.70, 0.78, 1.00) * exp(-max(r - 1.0, 0.0) * 1.1) * 0.030 * lit_fraction;
    return color * visible * occlusion;
}


@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertOut {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    var out: VertOut;
    out.clip_pos = vec4<f32>(positions[index], 0.0, 1.0);
    out.ndc = positions[index];
    return out;
}


fn sky_volumetric_fog(color: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    if !scene_fog_active() {
        return color;
    }
    let fog = scene_fog(dir, 1e9);
    return color * fog.a + fog.rgb;
}

const IN_WATER_HORIZON: f32 = 0.02;

@fragment
fn fs_main(in: VertOut) -> @location(0) vec4<f32> {
    let near = sky.ndc_to_ray * vec4<f32>(in.ndc, 1.0, 1.0);
    let far = sky.ndc_to_ray * vec4<f32>(in.ndc, 0.0, 1.0);
    let dir = normalize(far.xyz * near.w - near.xyz * far.w);
    sky_pixel = in.clip_pos.xy;
    sky_pixel_angle = max(length(dpdx(dir)), length(dpdy(dir)));
    var above = 1.0;
    if sky.cloud_wind.y > 0.5 {
        above = smoothstep(-IN_WATER_HORIZON, 0.0, dir.y) * (2.0 - sky.cloud_wind.y);
    }
    var color = vec3<f32>(0.0);
    if above > 0.0 {
        color = sky_seen(dir);
    }
    if above < 1.0 {
        color = mix(sky_volumetric_fog(vec3<f32>(0.0), dir), color, above);
    }
    return vec4<f32>(color, 1.0);
}

fn sky_seen(dir: vec3<f32>) -> vec3<f32> {
    let custom = sky.settings.x > 0.5;
    if !custom && physical_sky_active() {
        return physical_sky(dir, true);
    }
    var color = vec3<f32>(0.0);
    if custom {
        color = custom_sky(dir, 0.0);
    } else {
        color = procedural_sky(dir);
    }
    color += star_layer(dir, false);
    let volumetric = volumetric_clouds_active();
    var through = 1.0;
    if !volumetric {
        let clouds = cloud_layer(dir, color);
        color = color * (1.0 - clouds.w) + clouds.rgb;
        through = cloud_body_transmission(clouds.w);
    }
    if sky.settings.z > 0.5 {
        let sun = normalize(sky.sun_dir.xyz);
        color += sun_body(dir, sun) * through;
        color += moon_body(dir, moon_direction(), through);
    }
    if volumetric {
        color = volumetric_clouds(color, dir, true);
    }
    return sky_volumetric_fog(sky_atmosphere(color, dir), dir);
}


struct CaptureFace {
    face: vec4<u32>,
}

@group(1) @binding(0) var<uniform> capture: CaptureFace;

fn capture_face_direction(face: u32, s: f32, t: f32) -> vec3<f32> {
    switch face {
        case 0u: { return normalize(vec3<f32>(1.0, -t, -s)); }
        case 1u: { return normalize(vec3<f32>(-1.0, -t, s)); }
        case 2u: { return normalize(vec3<f32>(s, 1.0, t)); }
        case 3u: { return normalize(vec3<f32>(s, -1.0, -t)); }
        case 4u: { return normalize(vec3<f32>(s, -t, 1.0)); }
        default: { return normalize(vec3<f32>(-s, -t, -1.0)); }
    }
}

fn classic_environment_sun(dir: vec3<f32>) -> vec3<f32> {
    let sun = normalize(sky.sun_dir.xyz);
    let alignment = max(dot(dir, sun), 0.0);
    let low = sunlight_low(sun.y);
    let peak = max(low.r, max(low.g, low.b));
    if peak <= 0.0 {
        return vec3<f32>(0.0);
    }
    let refracted = sun.y + 0.0100 * (1.0 - smoothstep(0.0, 0.14, sun.y));
    let disc = exp(-optical_depth(refracted)) * SUN_RADIANCE;
    return disc * pow(alignment, 900.0) + low / max(peak, 0.02) * pow(alignment, 14.0) * 0.22;
}

@vertex
fn vs_capture(@builtin(vertex_index) index: u32) -> VertOut {
    var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    var out: VertOut;
    out.clip_pos = vec4<f32>(positions[index], 0.0, 1.0);
    out.ndc = positions[index];
    return out;
}

@fragment
fn fs_capture(in: VertOut) -> @location(0) vec4<f32> {
    let dir = capture_face_direction(capture.face.x, in.ndc.x, -in.ndc.y);
    sky_pixel_angle = max(length(dpdx(dir)), length(dpdy(dir)));
    if sky.settings.x > 0.5 {
        let picture = custom_sky(dir, 0.0);
        if volumetric_clouds_active() {
            return vec4<f32>(volumetric_clouds(picture, dir, false), 1.0);
        }
        return vec4<f32>(picture, 1.0);
    }
    if physical_sky_active() {
        return vec4<f32>(physical_sky(dir, false), 1.0);
    }
    var color = procedural_sky(dir);
    let clouds = cloud_layer(dir, color);
    color = color * (1.0 - clouds.w) + clouds.rgb;
    color += classic_environment_sun(dir) * cloud_body_transmission(clouds.w);
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
