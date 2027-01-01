@group(0) @binding(44) var cloud_base_noise: texture_3d<f32>;
@group(0) @binding(45) var cloud_detail_noise: texture_3d<f32>;
@group(0) @binding(46) var cloud_noise_sampler: sampler;
@group(0) @binding(47) var cloud_previous: texture_2d<f32>;
@group(0) @binding(48) var cloud_panorama_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(49) var cloud_shadow_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(50) var cloud_base_noise_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(51) var cloud_detail_noise_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(52) var cloud_noise_mip_in: texture_3d<f32>;
@group(0) @binding(53) var cloud_noise_mip_out: texture_storage_3d<rgba16float, write>;
@group(0) @binding(54) var cloud_slices: texture_2d_array<f32>;
@group(0) @binding(55) var cloud_slices_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(60) var<uniform> cloud_frame: CloudFrame;
@group(0) @binding(61) var cloud_depth: texture_2d<f32>;
@group(0) @binding(62) var cloud_fresh_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(63) var cloud_fresh: texture_2d_array<f32>;
@group(0) @binding(64) var cloud_history: texture_2d_array<f32>;
@group(0) @binding(65) var cloud_view_out: texture_storage_2d_array<rgba16float, write>;

// Must match `CloudFrameUniforms` in `render/sky/clouds.rs`.
struct CloudFrame {
    ndc_to_ray: mat4x4<f32>,
    previous_ray_to_clip: mat4x4<f32>,
    movement: vec4<f32>,
    rect: vec4<f32>,
    depth: vec4<f32>,
    frame: vec4<f32>,
}

const CLOUD_MOONLIGHT_LIFT: f32 = 3.3;

const CLOUD_BASE_NOISE_SIZE: u32 = 128u;
const CLOUD_DETAIL_NOISE_SIZE: u32 = 32u;
const CLOUD_DETAIL_SCALE_KM: f32 = 0.8;
const CLOUD_DETAIL_FINER: f32 = 0.27;
const CLOUD_FULL_PRESENCE: f32 = 0.4;
const CLOUD_TAPER: f32 = 1.5;


fn cloud_hash3(p: vec3<u32>) -> vec3<f32> {
    var v = p * vec3<u32>(1664525u, 1013904223u, 2654435761u) + vec3<u32>(0x9e3779b9u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3<u32>(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3<f32>(v & vec3<u32>(0xffffffu)) / 16777215.0;
}

fn cloud_worley(p: vec3<f32>, cells: u32) -> f32 {
    let scaled = p * f32(cells);
    let cell = floor(scaled);
    var nearest = 1e9;
    for (var z = -1; z <= 1; z += 1) {
        for (var y = -1; y <= 1; y += 1) {
            for (var x = -1; x <= 1; x += 1) {
                let neighbour = cell + vec3<f32>(f32(x), f32(y), f32(z));
                let wrapped = vec3<u32>(
                    (vec3<i32>(neighbour) % i32(cells) + i32(cells)) % i32(cells),
                );
                let feature = neighbour + cloud_hash3(wrapped);
                nearest = min(nearest, length(feature - scaled));
            }
        }
    }
    return clamp(1.0 - nearest, 0.0, 1.0);
}

fn cloud_gradient(cell: vec3<u32>) -> vec3<f32> {
    return normalize(cloud_hash3(cell) * 2.0 - 1.0 + vec3<f32>(1e-4));
}

fn cloud_perlin(p: vec3<f32>, cells: u32) -> f32 {
    let scaled = p * f32(cells);
    let cell = floor(scaled);
    let f = scaled - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var corners: array<f32, 8>;
    for (var i = 0u; i < 8u; i += 1u) {
        let offset = vec3<f32>(f32(i & 1u), f32((i >> 1u) & 1u), f32((i >> 2u) & 1u));
        let wrapped = vec3<u32>((vec3<i32>(cell + offset) % i32(cells) + i32(cells)) % i32(cells));
        corners[i] = dot(cloud_gradient(wrapped), f - offset);
    }
    let x0 = mix(corners[0], corners[1], u.x);
    let x1 = mix(corners[2], corners[3], u.x);
    let x2 = mix(corners[4], corners[5], u.x);
    let x3 = mix(corners[6], corners[7], u.x);
    return clamp(mix(mix(x0, x1, u.y), mix(x2, x3, u.y), u.z) * 0.9 + 0.5, 0.0, 1.0);
}

fn cloud_remap(value: f32, low: f32, high: f32, new_low: f32, new_high: f32) -> f32 {
    return new_low + (value - low) / max(high - low, 1e-5) * (new_high - new_low);
}

@compute @workgroup_size(4, 4, 4)
fn build_base_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= vec3<u32>(CLOUD_BASE_NOISE_SIZE)) {
        return;
    }
    let p = (vec3<f32>(id) + 0.5) / f32(CLOUD_BASE_NOISE_SIZE);
    let perlin = cloud_perlin(p, 4u) * 0.625 + cloud_perlin(p, 8u) * 0.25 + cloud_perlin(p, 16u) * 0.125;
    let worley_low = cloud_worley(p, 4u) * 0.625 + cloud_worley(p, 8u) * 0.25 + cloud_worley(p, 16u) * 0.125;
    let perlin_worley = clamp(cloud_remap(perlin, worley_low - 1.0, 1.0, 0.0, 1.0), 0.0, 1.0);
    let worley_mid = cloud_worley(p, 8u) * 0.625 + cloud_worley(p, 16u) * 0.25 + cloud_worley(p, 32u) * 0.125;
    let worley_high = cloud_worley(p, 16u) * 0.625 + cloud_worley(p, 32u) * 0.25 + cloud_worley(p, 64u) * 0.125;
    textureStore(cloud_base_noise_out, id, vec4<f32>(perlin_worley, worley_low, worley_mid, worley_high));
}

@compute @workgroup_size(4, 4, 4)
fn build_detail_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= vec3<u32>(CLOUD_DETAIL_NOISE_SIZE)) {
        return;
    }
    let p = (vec3<f32>(id) + 0.5) / f32(CLOUD_DETAIL_NOISE_SIZE);
    let a = cloud_worley(p, 2u);
    let b = cloud_worley(p, 4u);
    let c = cloud_worley(p, 8u);
    textureStore(cloud_detail_noise_out, id, vec4<f32>(a, b, c, a * 0.625 + b * 0.25 + c * 0.125));
}

@compute @workgroup_size(4, 4, 4)
fn downsample_noise(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= textureDimensions(cloud_noise_mip_out)) {
        return;
    }
    var sum = vec4<f32>(0.0);
    for (var i = 0u; i < 8u; i += 1u) {
        let offset = vec3<u32>(i & 1u, (i >> 1u) & 1u, (i >> 2u) & 1u);
        sum += textureLoad(cloud_noise_mip_in, id * 2u + offset, 0);
    }
    textureStore(cloud_noise_mip_out, id, sum * 0.125);
}

var<private> cloud_footprint: f32 = 0.0;

fn cloud_lod(texel_km: f32) -> f32 {
    return max(log2(max(cloud_footprint, 1e-6) / texel_km), 0.0);
}

fn cloud_base_radius() -> f32 {
    return atmosphere_bottom() + atmosphere.cloud_layer.x;
}

fn cloud_top_radius() -> f32 {
    return atmosphere_bottom() + atmosphere.cloud_layer.x + atmosphere.cloud_layer.y;
}

fn cloud_field_position(position: vec3<f32>) -> vec3<f32> {
    let offset = atmosphere.cloud_wind.xyz;
    return vec3<f32>(position.x + offset.x, length(position) - atmosphere_bottom(), position.z + offset.z);
}

const CLOUD_DEFAULT_THICKNESS_KM: f32 = 1.12;

fn cloud_formation_scale() -> f32 {
    return clamp(sqrt(atmosphere.cloud_layer.y / CLOUD_DEFAULT_THICKNESS_KM), 0.25, 1.5);
}

fn cloud_spread(value: f32, low: f32, high: f32) -> f32 {
    return clamp((value - low) / (high - low), 0.0, 1.0);
}

const CLOUD_NOISE_MEAN: vec2<f32> = vec2<f32>(0.67, 0.477);
const CLOUD_NOISE_DEVIATION: vec2<f32> = vec2<f32>(0.081, 0.12);
const CLOUD_WEATHER_SCALE: f32 = 0.2317;
const CLOUD_FINE_SCALE: f32 = 1.93;
const CLOUD_WEATHER_TURN: mat2x2<f32> = mat2x2<f32>(-0.5048, 0.8632, -0.8632, -0.5048);
const CLOUD_FINE_TURN: mat2x2<f32> = mat2x2<f32>(0.2675, -0.9636, 0.9636, 0.2675);
const CLOUD_WARP: f32 = 0.09;
const CLOUD_FINE_REACH: f32 = 0.07;

fn cloud_sample(p: vec2<f32>, slice: f32) -> vec4<f32> {
    return textureSampleLevel(cloud_base_noise, cloud_noise_sampler, vec3<f32>(p.x, slice, p.y), 0.0);
}

fn cloud_sample_smooth(p: vec2<f32>, slice: f32) -> vec4<f32> {
    let size = f32(textureDimensions(cloud_base_noise).y);
    let layer = slice * size - 0.5;
    let below = floor(layer);
    let low = cloud_sample(p, (below + 0.5) / size);
    let high = cloud_sample(p, (below + 1.5) / size);
    return mix(low, high, layer - below);
}

@compute @workgroup_size(8, 8, 1)
fn bake_presence_slices(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2<u32>(CLOUD_BASE_NOISE_SIZE)) || id.z >= 3u {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / f32(CLOUD_BASE_NOISE_SIZE);
    let motion_z = atmosphere.cloud_motion.z;
    var value: vec4<f32>;
    if id.z == 0u {
        value = cloud_sample_smooth(uv, motion_z);
    } else if id.z == 1u {
        value = cloud_sample(uv, fract(motion_z + 0.5));
    } else {
        value = cloud_sample(uv, fract(motion_z + 0.25));
    }
    textureStore(cloud_slices_out, id.xy, i32(id.z), value);
}

fn cloud_presence(field: vec2<f32>, detailed: bool) -> f32 {
    let pattern = atmosphere.cloud_pattern;
    let motion = atmosphere.cloud_motion;
    let turn = mat2x2<f32>(pattern.z, pattern.w, -pattern.w, pattern.z);
    let p = turn * (field * motion.x) + pattern.xy;
    let weather = textureSampleLevel(cloud_slices, cloud_noise_sampler, CLOUD_WEATHER_TURN * p * CLOUD_WEATHER_SCALE, 1, 0.0);
    let low = (weather.rg - CLOUD_NOISE_MEAN) / CLOUD_NOISE_DEVIATION;
    let warp = vec2<f32>(low.y, (low.x + 0.45 * low.y) / 0.893) * CLOUD_WARP;
    let q = p + warp;
    let broad = textureSampleLevel(cloud_slices, cloud_noise_sampler, q, 0, 0.0);
    let mean = CLOUD_NOISE_MEAN.x * 0.6 + CLOUD_NOISE_MEAN.y * 0.4;
    let bias = low.x * CLOUD_NOISE_DEVIATION.x * motion.y * 1.6;
    var shape = mean + (broad.r * 0.6 + broad.g * 0.4 - mean) * (0.85 / 0.8631) + bias;
    let clear = 1.0 - atmosphere.cloud_layer.z;
    if detailed && cloud_spread(shape + CLOUD_FINE_REACH, 0.46, 0.74) > clear {
        let fine = textureSampleLevel(cloud_slices, cloud_noise_sampler, CLOUD_FINE_TURN * q * CLOUD_FINE_SCALE, 2, 0.0);
        shape += (fine.r * 0.6 + fine.g * 0.4 - mean) * (0.15 / 0.8631);
    }
    return max((cloud_spread(shape, 0.46, 0.74) - clear) / 0.18, 0.0);
}

var<private> cloud_column: f32 = 0.0;

fn cloud_density(position: vec3<f32>, detailed: bool) -> f32 {
    cloud_column = 0.0;
    let unscaled = cloud_field_position(position);
    let height = (unscaled.y - atmosphere.cloud_layer.x) / max(atmosphere.cloud_layer.y, 1e-3);
    if height <= 0.0 || height >= 1.0 {
        return 0.0;
    }
    let field_km = cloud_formation_scale();
    let field = unscaled / field_km;
    let stand = cloud_presence(field.xz, detailed);
    cloud_column = stand;
    if stand <= 0.0 {
        return 0.0;
    }
    let presence = min(stand, 1.0);
    let top = mix(CLOUD_LOWEST_TOP, 1.0, presence);
    let profile = smoothstep(0.0, 0.06, height) * (1.0 - smoothstep(top * 0.45, top, height));
    let envelope = clamp(stand - CLOUD_TAPER * height * height, 0.0, 1.0) * profile;
    if envelope <= 0.0 {
        return 0.0;
    }
    let lean = vec3<f32>(atmosphere.cloud_wind.w, 0.0, 0.0) * height * 0.4;
    let turn = mat2x2<f32>(atmosphere.cloud_pattern.z, atmosphere.cloud_pattern.w, -atmosphere.cloud_pattern.w, atmosphere.cloud_pattern.z);
    let billowed = field + lean;
    let leaned = billowed * atmosphere.cloud_shape.z;
    let shape_at = vec3<f32>(0.0, -atmosphere.cloud_motion.w, 0.0)
        + vec3<f32>(atmosphere.cloud_pattern.y, 0.0, atmosphere.cloud_pattern.x);
    let turned = turn * leaned.xz;
    let base_lod = cloud_lod(field_km / (atmosphere.cloud_shape.z * f32(CLOUD_BASE_NOISE_SIZE)));
    let base = textureSampleLevel(cloud_base_noise, cloud_noise_sampler, vec3<f32>(turned.x, leaned.y, turned.y) + shape_at, base_lod);
    let billow = cloud_spread(base.r, 0.54, 0.80) * 0.6
        + cloud_spread(base.g * 0.625 + base.b * 0.25 + base.a * 0.125, 0.30, 0.68) * 0.4;
    var shape = clamp((billow - (1.0 - envelope)) / max(envelope, 0.05), 0.0, 1.0);
    if shape <= 0.0 {
        return 0.0;
    }
    shape *= sqrt(presence);
    if detailed {
        let risen = vec3<f32>(0.0, atmosphere.cloud_wind.y, 0.0);
        let detail_texel = field_km * CLOUD_DETAIL_SCALE_KM / f32(CLOUD_DETAIL_NOISE_SIZE);
        let coarse = textureSampleLevel(
            cloud_detail_noise,
            cloud_noise_sampler,
            billowed / CLOUD_DETAIL_SCALE_KM - risen,
            cloud_lod(detail_texel),
        ).a;
        let fine = textureSampleLevel(
            cloud_detail_noise,
            cloud_noise_sampler,
            (billowed / CLOUD_DETAIL_SCALE_KM - risen) / CLOUD_DETAIL_FINER + vec3<f32>(0.31, 0.17, 0.53),
            cloud_lod(detail_texel * CLOUD_DETAIL_FINER),
        ).a;
        let detail = cloud_spread(coarse * 0.7 + fine * 0.3, 0.30, 0.68);
        let erosion = mix(detail, 1.0 - detail, clamp(height * 3.0, 0.0, 1.0)) * atmosphere.cloud_shape.x;
        shape = clamp((shape - erosion) / max(1.0 - erosion, 0.05), 0.0, 1.0);
        shape = pow(shape, mix(1.5, 0.5, smoothstep(0.0, CLOUD_FULL_PRESENCE, presence)));
    }
    let thin = min(presence / CLOUD_FULL_PRESENCE, 1.0);
    return shape * thin * thin * atmosphere.cloud_layer.w;
}

const CLOUD_DIFFUSE_GAIN: f32 = 2.66;
const CLOUD_DIFFUSE_FALLOFF: f32 = 0.426;
const CLOUD_SECOND_ORDER: f32 = 0.138;
const CLOUD_SECOND_ORDER_FALLOFF: f32 = 0.082;

/// The light a cloud scatters toward the eye per unit of light arriving,
/// `depth` optical depths inside it toward the light.
fn cloud_scattering(depth: f32, phase: f32) -> f32 {
    let isotropic = 0.07957747;
    let single = phase * exp(-depth);
    let second = CLOUD_SECOND_ORDER * mix(isotropic, phase, 0.5) * exp(-depth * CLOUD_SECOND_ORDER_FALLOFF);
    let diffuse = CLOUD_DIFFUSE_GAIN * isotropic / (1.0 + CLOUD_DIFFUSE_FALLOFF * depth);
    return single + second + diffuse;
}

fn skybox_side(ray: vec3<f32>) -> vec3<f32> {
    let along = ray.xz * ray.xz / max(dot(ray.xz, ray.xz), 1e-6);
    let sides = atmosphere.skybox_sides;
    return select(sides[1], sides[0], ray.x > 0.0).rgb * along.x
        + select(sides[3], sides[2], ray.z > 0.0).rgb * along.y;
}

fn cloud_ground_light(sun: vec3<f32>, sky_top: vec3<f32>, sky_side: vec3<f32>) -> vec3<f32> {
    let ground = atmosphere_bottom();
    let sunlight = atmosphere.sun_illuminance.rgb * atmosphere_sample_transmittance(ground, sun.y)
        * max(sun.y, 0.0) * 0.31830988618;
    let open = 1.0 - 0.5 * clamp(atmosphere.cloud_layer.z, 0.0, 1.0);
    return atmosphere.planet.w * (sunlight * open + 0.5 * (sky_top + sky_side));
}

const CLOUD_EXTINCTION: f32 = 80.0;
const CLOUD_SHADOW_DEPTH: f32 = 0.3;
const CLOUD_REFINE: f32 = 2.0;
const CLOUD_HALVINGS: i32 = 4;
const CLOUD_STEP_DEPTH: f32 = 2.0;

const CLOUD_LOWEST_TOP: f32 = 0.3;
const CLOUD_SKY_FALLOFF: f32 = 0.11;
const CLOUD_SKY_BASE: f32 = 0.5;
const CLOUD_GROUND_REACH: f32 = 0.2;

struct CloudSpan {
    start: f32,
    end: f32,
}

fn cloud_span(origin: vec3<f32>, ray: vec3<f32>, reach: f32) -> CloudSpan {
    var span: CloudSpan;
    let r = length(origin);
    let mu = dot(ray, origin / r);
    let base = cloud_base_radius();
    let top = cloud_top_radius();
    let to_base = atmosphere_distance_to_sphere(r, mu, base);
    let to_top = atmosphere_distance_to_sphere(r, mu, top);
    if r < base {
        if atmosphere_hits_ground(r, mu) {
            span.start = 0.0;
            span.end = 0.0;
            return span;
        }
        span.start = to_base;
        span.end = to_top;
    } else if r < top {
        span.start = 0.0;
        let b = r * mu;
        let below = b * b - r * r + base * base;
        span.end = select(to_top, -b - sqrt(max(below, 0.0)), mu < 0.0 && below >= 0.0);
    } else {
        let b = r * mu;
        let into_top = b * b - r * r + top * top;
        if mu >= 0.0 || into_top < 0.0 {
            span.start = 0.0;
            span.end = 0.0;
            return span;
        }
        span.start = -b - sqrt(into_top);
        let into_base = b * b - r * r + base * base;
        span.end = select(-b + sqrt(into_top), -b - sqrt(into_base), into_base >= 0.0);
    }
    span.end = min(span.end, reach);
    return span;
}

fn cloud_phase(nu: f32) -> f32 {
    return mix(atmosphere_mie_phase(nu, -0.2), atmosphere_mie_phase(nu, 0.8), 0.7);
}

fn cloud_light_depth(position: vec3<f32>, sun: vec3<f32>, jitter: f32) -> f32 {
    var depth = 0.0;
    var travelled = 0.0;
    var step = atmosphere.cloud_layer.y * 0.07;
    for (var i = 0; i < 5; i += 1) {
        travelled += step;
        let sample_position = position + sun * (travelled - step * (0.8 - 0.6 * jitter));
        depth += cloud_density(sample_position, i < 2) * step;
        step *= 1.75;
    }
    return depth * CLOUD_EXTINCTION;
}

struct CloudSample {
    radiance: vec3<f32>,
    transmittance: f32,
    front: f32,
    mean: f32,
}

fn cloud_stride(along: f32, length: f32, share: f32, crowd: f32) -> f32 {
    let slope = 1.0 - crowd;
    return length * share * (sqrt(slope * slope + 4.0 * crowd * along) + crowd * share);
}

fn cloud_march(origin: vec3<f32>, ray: vec3<f32>, jitter: f32, steps: f32, reach: f32, spread: f32) -> CloudSample {
    var result: CloudSample;
    result.radiance = vec3<f32>(0.0);
    result.transmittance = 1.0;
    result.front = reach;
    result.mean = reach;
    let span = cloud_span(origin, ray, reach);
    if span.end <= span.start {
        return result;
    }
    result.mean = 0.5 * (span.start + span.end);
    let sun = normalize(atmosphere.sun_direction.xyz);
    let moon = normalize(atmosphere.moon_direction.xyz);
    let nu_sun = dot(ray, sun);
    let nu_moon = dot(ray, moon);
    let phase_sun = cloud_phase(nu_sun);
    let phase_moon = cloud_phase(nu_moon);
    let albedo = atmosphere.cloud_color.rgb;
    let night = atmosphere_night();
    var ambient_top: vec3<f32>;
    var ambient_side: vec3<f32>;
    let skybox = atmosphere.skybox_top.w;
    if skybox > 0.5 {
        ambient_top = atmosphere.skybox_top.rgb;
        ambient_side = skybox_side(ray);
    } else {
        ambient_top = atmosphere_sky(vec3<f32>(0.0, 1.0, 0.0));
        ambient_side = atmosphere_sky(normalize(vec3<f32>(ray.x, 0.1, ray.z)));
    }
    if skybox > 1.5 {
        let day = environment_map_daylight(sun.y);
        ambient_top *= day;
        ambient_side *= day;
    }
    if skybox < 0.5 || skybox > 1.5 {
        ambient_top += NIGHT_ZENITH * night;
        ambient_side += NIGHT_HORIZON * night;
    }
    let ground_light = cloud_ground_light(sun, ambient_top, ambient_side);
    let length_total = span.end - span.start;
    let step_count = clamp(ceil(length_total / 0.06), 8.0, max(steps, 8.0));
    let crowd = clamp((length_total - 2.0) / 20.0, 0.0, 1.0);
    var weighted_distance = 0.0;
    var weight = 0.0;
    var found = false;
    let share = 1.0 / step_count;
    var budget = step_count * CLOUD_REFINE + 32.0;
    var clear = span.start;
    var at = span.start;
    var pace = jitter;
    if span.start > 0.0 {
        at += jitter * cloud_stride(0.0, length_total, share, crowd);
        pace = 1.0;
    }
    var turn = jitter;
    while budget > 0.0 && at < span.end && result.transmittance >= 0.01 {
        var met = false;
        while budget > 0.0 && at < span.end {
            budget -= 1.0;
            cloud_footprint = at * spread;
            if cloud_density(origin + ray * at, true) > 0.001 {
                met = true;
                break;
            }
            clear = at;
            let wide = cloud_stride((at - span.start) / length_total, length_total, share, crowd);
            at += pace * select(wide, wide / CLOUD_REFINE, cloud_column > 0.0);
            pace = 1.0;
        }
        if !met {
            break;
        }
        for (var halving = 0; halving < CLOUD_HALVINGS; halving += 1) {
            let middle = 0.5 * (clear + at);
            if cloud_density(origin + ray * middle, true) > 0.001 {
                at = middle;
            } else {
                clear = middle;
            }
        }
        if !found {
            found = true;
            result.front = at;
        }
        let narrow = cloud_stride((at - span.start) / length_total, length_total, share, crowd) / CLOUD_REFINE;
        var stride = narrow * 0.5;
        var clear_run = 0.0;
        while budget > 0.0 && at < span.end && clear_run < narrow {
            budget -= 1.0;
            turn = fract(turn + 0.618034);
            let t = at + stride * turn;
            let step = stride;
            at += stride;
            cloud_footprint = t * spread;
            let position = origin + ray * t;
            let density = cloud_density(position, true);
            if density <= 0.001 {
                clear_run += stride;
                stride = narrow;
                continue;
            }
            clear_run = 0.0;
            stride = clamp(CLOUD_STEP_DEPTH / (density * CLOUD_EXTINCTION), narrow * 0.25, narrow);
            let extinction = density * CLOUD_EXTINCTION;
            let r = length(position);
            let up = position / r;
            let height = clamp(
                (r - cloud_base_radius()) / max(atmosphere.cloud_layer.y, 1e-3),
                0.0,
                1.0,
            );
            let mu_sun = dot(sun, up);
            let sunlight = atmosphere.sun_illuminance.rgb
                * atmosphere_sample_transmittance(r, mu_sun)
                * atmosphere_disc_visibility(r, mu_sun, atmosphere.sun_direction.w);
            var depth = 0.0;
            var scattered = vec3<f32>(0.0);
            if max(max(sunlight.r, sunlight.g), sunlight.b) > 1e-5 {
                depth = cloud_light_depth(position, sun, turn);
                scattered = sunlight * cloud_scattering(depth, phase_sun);
            }
            if night > 0.001 {
                let mu_moon = dot(moon, up);
                let moonlight = atmosphere.moon_illuminance.rgb
                    * atmosphere_sample_transmittance(r, mu_moon)
                    * atmosphere_disc_visibility(r, mu_moon, atmosphere.moon_direction.w);
                if max(max(moonlight.r, moonlight.g), moonlight.b) > 1e-5 {
                    let moon_depth = cloud_light_depth(position, moon, turn);
                    scattered += moonlight * cloud_scattering(moon_depth, phase_moon) * CLOUD_MOONLIGHT_LIFT;
                }
            }
            let probe = atmosphere.cloud_layer.y;
            let above = (cloud_density(position + up * probe * 0.12, false) * 0.24
                + cloud_density(position + up * probe * 0.45, false) * 0.42) * probe * CLOUD_EXTINCTION;
            let sky_through = clamp(CLOUD_SKY_BASE + height, 0.0, 1.0)
                / (1.0 + CLOUD_SKY_FALLOFF * (above + 0.25 * depth));
            let ground_through = exp(-height / CLOUD_GROUND_REACH);
            let ambient = mix(
                mix(ground_light * ground_through, ambient_side * sky_through, 0.5),
                ambient_top * sky_through,
                height,
            );
            let source = albedo * (scattered + ambient);
            let step_transmittance = exp(-extinction * step);
            result.radiance += result.transmittance * source * (1.0 - step_transmittance);
            let contribution = result.transmittance * (1.0 - step_transmittance);
            weighted_distance += t * contribution;
            weight += contribution;
            result.transmittance *= step_transmittance;
            if result.transmittance < 0.01 {
                break;
            }
        }
        clear = at;
    }
    if weight > 0.0 {
        result.mean = weighted_distance / weight;
        let aerial = atmosphere_aerial_perspective(ray, result.mean);
        let covered = 1.0 - result.transmittance;
        result.radiance = result.radiance * aerial.a + aerial.rgb * covered;
        let fade = 1.0 - smoothstep(CLOUD_VIEW_REACH * 0.7, CLOUD_VIEW_REACH, result.mean);
        result.radiance *= fade;
        result.transmittance = mix(1.0, result.transmittance, fade);
    }
    if result.transmittance > 0.999 {
        result.radiance = vec3<f32>(0.0);
        result.transmittance = 1.0;
        result.front = reach;
    }
    return result;
}

fn cloud_interleaved_noise(pixel: vec2<f32>, frame: f32) -> f32 {
    let p = pixel + vec2<f32>(frame * 5.588238, frame * 3.123);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}


fn cloud_view_ray(pixel: vec2<f32>) -> vec3<f32> {
    let uv = (pixel - cloud_frame.rect.xy) / cloud_frame.rect.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let near = cloud_frame.ndc_to_ray * vec4<f32>(ndc, 1.0, 1.0);
    let far = cloud_frame.ndc_to_ray * vec4<f32>(ndc, 0.0, 1.0);
    return normalize(far.xyz * near.w - near.xyz * far.w);
}

fn cloud_view_divisor() -> i32 {
    return clamp(i32(cloud_frame.depth.w), 1, 2);
}

fn cloud_view_reach(texel: vec2<i32>) -> f32 {
    let rect_start = vec2<i32>(cloud_frame.rect.xy);
    let rect_end = rect_start + vec2<i32>(cloud_frame.rect.zw);
    let divisor = cloud_view_divisor();
    var deepest = 2.0;
    for (var corner = 0u; corner < 4u; corner += 1u) {
        let offset = vec2<i32>(i32(corner & 1u), i32(corner >> 1u));
        if any(offset >= vec2<i32>(divisor)) {
            continue;
        }
        let pixel = texel * divisor + offset;
        if all(pixel >= rect_start) && all(pixel < rect_end) {
            deepest = min(deepest, textureLoad(cloud_depth, pixel, 0).r);
        }
    }
    if deepest <= 0.0 || deepest > 1.5 {
        return CLOUD_VIEW_REACH;
    }
    let metres = cloud_frame.depth.y / max(deepest + cloud_frame.depth.x, 1e-9);
    return clamp(metres * atmosphere.camera.w, 0.0, CLOUD_VIEW_REACH);
}

fn cloud_view_in_world(texel: vec2<i32>) -> bool {
    let divisor = cloud_view_divisor();
    let pixel = vec2<f32>(texel * divisor);
    return all(pixel + vec2<f32>(f32(divisor)) > cloud_frame.rect.xy)
        && all(pixel < cloud_frame.rect.xy + cloud_frame.rect.zw);
}

fn cloud_view_marched(texel: vec2<i32>) -> bool {
    let pattern = vec2<i32>(i32(cloud_frame.frame.y), i32(cloud_frame.frame.z));
    return cloud_frame.frame.w > 0.5 || all((texel & vec2<i32>(1)) == pattern);
}

fn cloud_min_distance() -> f32 {
    let r = length(atmosphere.camera.xyz);
    let base = cloud_base_radius();
    let top = cloud_top_radius();
    return select(select(0.0, r - top, r > top), base - r, r < base);
}

@compute @workgroup_size(8, 8, 1)
fn march_view(@builtin(global_invocation_id) id: vec3<u32>) {
    var texel = vec2<i32>(id.xy);
    if cloud_frame.frame.w <= 0.5 {
        texel = texel * 2 + vec2<i32>(i32(cloud_frame.frame.y), i32(cloud_frame.frame.z));
    }
    if any(texel >= vec2<i32>(textureDimensions(cloud_fresh_out).xy)) {
        return;
    }
    if !cloud_view_in_world(texel) {
        textureStore(cloud_fresh_out, texel, 0, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(cloud_fresh_out, texel, 1, vec4<f32>(CLOUD_VIEW_REACH, CLOUD_VIEW_REACH, CLOUD_VIEW_REACH, 0.0));
        return;
    }
    let reach = cloud_view_reach(texel);
    if reach <= cloud_min_distance() {
        textureStore(cloud_fresh_out, texel, 0, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(cloud_fresh_out, texel, 1, vec4<f32>(reach, reach, reach, 1.0));
        return;
    }
    let round = u32(cloud_frame.frame.x) >> 2u;
    let sub = fract(vec2<f32>(f32(round) * 0.7548777, f32(round) * 0.5698403));
    let divisor = cloud_view_divisor();
    let pixel = vec2<f32>(texel * divisor) + 0.5 * f32(divisor - 1) + sub;
    let jitter = fract(cloud_interleaved_noise(vec2<f32>(texel), 0.0) + f32(round) * 0.618034);
    let ray = cloud_view_ray(pixel);
    let spread = length(cloud_view_ray(pixel + vec2<f32>(f32(divisor), 0.0)) - ray);
    let march = cloud_march(atmosphere.camera.xyz, ray, jitter, cloud_frame.depth.z, reach, spread);
    textureStore(cloud_fresh_out, texel, 0, vec4<f32>(march.radiance, march.transmittance));
    textureStore(cloud_fresh_out, texel, 1, vec4<f32>(march.front, march.mean, reach, 1.0));
}

fn cloud_view_alike(a: f32, b: f32) -> bool {
    return abs(a - b) <= 0.1 * max(a, b) + 0.01;
}

const CLOUD_HISTORY_MOST: f32 = 16.0;
const CLOUD_HISTORY_FEWEST: f32 = 4.0;

fn cloud_history_marches(distance: f32) -> f32 {
    let unchanged = cloud_frame.movement.w * distance;
    let passing = length(cloud_frame.movement.xyz) / max(distance, 0.05);
    let steady = mix(CLOUD_HISTORY_MOST, CLOUD_HISTORY_FEWEST, smoothstep(0.001, 0.01, passing));
    return clamp(unchanged, CLOUD_HISTORY_FEWEST, steady);
}

struct CloudHistory {
    clouds: vec4<f32>,
    marches: f32,
    weight: f32,
}

fn cloud_history_sharp(position: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let centre = floor(position - 0.5) + 0.5;
    let f = position - centre;
    let before = f * (-0.5 + f * (1.0 - 0.5 * f));
    let near = 1.0 + f * f * (-2.5 + 1.5 * f);
    let far = f * (0.5 + f * (2.0 - 1.5 * f));
    let after = f * f * (-0.5 + 0.5 * f);
    let middle = near + far;
    let at_before = (centre - 1.0) / size;
    let at_middle = (centre + far / middle) / size;
    let at_after = (centre + 2.0) / size;
    var taps = array<vec4<f32>, 5>(
        vec4<f32>(at_middle, middle.x * middle.y, 0.0),
        vec4<f32>(at_middle.x, at_before.y, middle.x * before.y, 0.0),
        vec4<f32>(at_before.x, at_middle.y, before.x * middle.y, 0.0),
        vec4<f32>(at_after.x, at_middle.y, after.x * middle.y, 0.0),
        vec4<f32>(at_middle.x, at_after.y, middle.x * after.y, 0.0),
    );
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0; i < 5; i += 1) {
        sum += textureSampleLevel(cloud_history, atmosphere_clamp_sampler, taps[i].xy, 0, 0.0) * taps[i].z;
        total += taps[i].z;
    }
    return sum / total;
}

fn cloud_view_history(position: vec2<f32>, reach: f32, size: vec2<i32>) -> CloudHistory {
    let corner_position = position - vec2<f32>(0.5);
    let base = vec2<i32>(floor(corner_position));
    let blend = corner_position - floor(corner_position);
    var result = CloudHistory(vec4<f32>(0.0), 0.0, 0.0);
    var low = vec4<f32>(1e9);
    var high = vec4<f32>(-1e9);
    for (var corner = 0u; corner < 4u; corner += 1u) {
        let offset = vec2<i32>(i32(corner & 1u), i32(corner >> 1u));
        let bilinear = select(1.0 - blend.x, blend.x, offset.x == 1)
            * select(1.0 - blend.y, blend.y, offset.y == 1);
        if bilinear < 1e-3 {
            continue;
        }
        let texel = clamp(base + offset, vec2<i32>(0), size - vec2<i32>(1));
        let span = textureLoad(cloud_history, texel, 1, 0);
        if !cloud_view_alike(span.z, reach) {
            continue;
        }
        let clouds = textureLoad(cloud_history, texel, 0, 0);
        low = min(low, clouds);
        high = max(high, clouds);
        result.clouds += clouds * bilinear;
        result.marches += span.w * bilinear;
        result.weight += bilinear;
    }
    let still = all(blend < vec2<f32>(1e-3)) || all(blend > vec2<f32>(0.999));
    if result.weight > 0.995 && !still {
        result.clouds = clamp(cloud_history_sharp(position, vec2<f32>(size)), low, high);
    } else {
        result.clouds /= max(result.weight, 1e-5);
    }
    result.marches /= max(result.weight, 1e-5);
    return result;
}

@compute @workgroup_size(8, 8, 1)
fn resolve_view(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(cloud_view_out).xy);
    let texel = vec2<i32>(id.xy);
    if any(texel >= size) {
        return;
    }
    if !cloud_view_in_world(texel) {
        textureStore(cloud_view_out, texel, 0, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(cloud_view_out, texel, 1, vec4<f32>(CLOUD_VIEW_REACH, CLOUD_VIEW_REACH, CLOUD_VIEW_REACH, 0.0));
        return;
    }
    let everything = cloud_frame.frame.w > 0.5;
    let pattern = select(vec2<i32>(i32(cloud_frame.frame.y), i32(cloud_frame.frame.z)), vec2<i32>(0), everything);
    let spacing = select(2, 1, everything);
    let reach = cloud_view_reach(texel);
    if reach <= cloud_min_distance() {
        textureStore(cloud_view_out, texel, 0, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(cloud_view_out, texel, 1, vec4<f32>(reach, reach, reach, 1.0));
        return;
    }

    let nearest = (texel - pattern + vec2<i32>(spacing / 2)) / spacing;
    var low = vec4<f32>(1e9);
    var high = vec4<f32>(-1e9);
    var sum = vec4<f32>(0.0);
    var sum_span = vec4<f32>(0.0);
    var total = 0.0;
    var any_low = vec4<f32>(1e9);
    var any_high = vec4<f32>(-1e9);
    var any_sum = vec4<f32>(0.0);
    var any_span = vec4<f32>(0.0);
    var any_total = 0.0;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let sample_texel = (nearest + vec2<i32>(x, y)) * spacing + pattern;
            if any(sample_texel < vec2<i32>(0)) || any(sample_texel >= size) {
                continue;
            }
            let clouds = textureLoad(cloud_fresh, sample_texel, 0, 0);
            let span = textureLoad(cloud_fresh, sample_texel, 1, 0);
            let away = abs(vec2<f32>(sample_texel - texel)) / f32(spacing);
            let tent = max(1.0 - away.x, 0.0) * max(1.0 - away.y, 0.0) + 0.01;
            any_low = min(any_low, clouds);
            any_high = max(any_high, clouds);
            any_sum += clouds * tent;
            any_span += span * tent;
            any_total += tent;
            if cloud_view_alike(span.z, reach) {
                low = min(low, clouds);
                high = max(high, clouds);
                sum += clouds * tent;
                sum_span += span * tent;
                total += tent;
            }
        }
    }
    if total <= 0.0 {
        low = any_low;
        high = any_high;
        sum = any_sum;
        sum_span = any_span;
        total = any_total;
    }
    var estimate = sum / max(total, 1e-5);
    var span = sum_span / max(total, 1e-5);
    let marched = cloud_view_marched(texel);
    if marched {
        estimate = textureLoad(cloud_fresh, texel, 0, 0);
        span = textureLoad(cloud_fresh, texel, 1, 0);
    }
    span.z = reach;
    span.w = select(0.0, 1.0, marched);

    var resolved = estimate;
    if !everything {
        let divisor = cloud_view_divisor();
        let ray = cloud_view_ray(vec2<f32>(texel * divisor) + 0.5 * f32(divisor));
        let point = ray * span.y + cloud_frame.movement.xyz;
        let clip = cloud_frame.previous_ray_to_clip * vec4<f32>(normalize(point), 0.0);
        if clip.w > 1e-6 {
            let ndc = clip.xy / clip.w;
            let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            if all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0)) {
                let previous = (cloud_frame.rect.xy + uv * cloud_frame.rect.zw) / f32(divisor);
                let history = cloud_view_history(previous, reach, size);
                if history.weight > 0.1 {
                    let margin = (high - low) * 0.25 + vec4<f32>(0.002);
                    let kept = clamp(history.clouds, low - margin, high + margin);
                    let most = cloud_history_marches(span.y);
                    let blend = max(1.0 / most, 1.0 / (history.marches + 1.0));
                    resolved = select(kept, mix(kept, estimate, blend), marched);
                    span.w = min(history.marches + span.w, CLOUD_HISTORY_MOST);
                }
            }
        }
    }
    textureStore(cloud_view_out, texel, 0, resolved);
    textureStore(cloud_view_out, texel, 1, span);
}


fn cloud_panorama_block() -> u32 {
    return select(2u, 4u, atmosphere.cloud_view.w > 3.5);
}

@compute @workgroup_size(8, 8, 1)
fn march_panorama(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(CLOUD_PANORAMA_SIZE);
    let frame = u32(atmosphere.cloud_shadow.z);
    let first = atmosphere.cloud_shadow.w > 0.5;
    var texel = id.xy;
    if !first {
        let block_size = cloud_panorama_block();
        let block = id.xy * block_size;
        if any(block >= size) {
            return;
        }
        let turn = frame % (block_size * block_size);
        let pattern = vec2<u32>(turn % block_size, turn / block_size);
        for (var y = 0u; y < block_size; y += 1u) {
            for (var x = 0u; x < block_size; x += 1u) {
                let offset = vec2<u32>(x, y);
                if any(offset != pattern) {
                    textureStore(cloud_panorama_out, block + offset, textureLoad(cloud_previous, block + offset, 0));
                }
            }
        }
        texel = block + pattern;
    }
    if any(texel >= size) {
        return;
    }
    let previous = textureLoad(cloud_previous, texel, 0);
    let uv = (vec2<f32>(texel) + 0.5) / CLOUD_PANORAMA_SIZE;
    let ray = cloud_panorama_direction(uv);
    let jitter = cloud_interleaved_noise(vec2<f32>(texel), f32(frame / (cloud_panorama_block() * cloud_panorama_block())));
    let march = cloud_march(atmosphere.camera.xyz, ray, jitter, atmosphere.cloud_shape.w * 0.5, CLOUD_VIEW_REACH, 6.2831853 / CLOUD_PANORAMA_SIZE.x);
    let current = vec4<f32>(march.radiance, march.transmittance);
    textureStore(cloud_panorama_out, texel, select(mix(previous, current, 0.35), current, first));
}

/// Must match `CLOUD_SHADOW_SIZE` in `render/sky/clouds.rs`.
const CLOUD_SHADOW_SIZE: f32 = 512.0;

@compute @workgroup_size(8, 8, 1)
fn march_shadow(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(vec2<f32>(id.xy) >= vec2<f32>(CLOUD_SHADOW_SIZE)) {
        return;
    }
    let extent = atmosphere.cloud_color.w;
    let uv = (vec2<f32>(id.xy) + 0.5) / CLOUD_SHADOW_SIZE;
    let offset = (uv - 0.5) * extent + atmosphere.cloud_shadow.xy;
    let ground = vec3<f32>(offset.x, atmosphere_bottom(), offset.y);
    let sun = normalize(atmosphere.sun_direction.xyz);
    var depths = vec3<f32>(0.0);
    cloud_footprint = extent / CLOUD_SHADOW_SIZE;
    if sun.y > 0.0 {
        let span = cloud_span(ground, sun, 60.0);
        if span.end > span.start {
            let steps = 16.0;
            let step = (span.end - span.start) / steps;
            for (var i = 0.0; i < steps; i += 1.0) {
                let position = ground + sun * (span.start + (i + 0.5) * step);
                let depth = cloud_density(position, false) * step;
                let height = (length(position) - cloud_base_radius()) / max(atmosphere.cloud_layer.y, 1e-3);
                depths += depth * vec3<f32>(1.0, select(0.0, 1.0, height > 1.0 / 3.0), select(0.0, 1.0, height > 2.0 / 3.0));
            }
        }
    }
    textureStore(cloud_shadow_out, id.xy, vec4<f32>(depths * CLOUD_EXTINCTION * CLOUD_SHADOW_DEPTH, 1.0));
}
