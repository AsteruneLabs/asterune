struct GpuFogVolume {
    world_to_local: mat4x4<f32>,
    albedo_density: vec4<f32>,
    emission: vec4<f32>,
    shape: vec4<f32>,
    noise: vec4<f32>,
    noise_offset: vec4<f32>,
    texture: vec4<u32>,
}

struct FogVolumes { volumes: array<GpuFogVolume> }

@group(1) @binding(0) var<uniform> fog: FogUniforms;
@group(1) @binding(1) var<storage, read> fog_volumes: FogVolumes;
@group(1) @binding(2) var fog_history: texture_3d<f32>;
@group(1) @binding(3) var fog_ambient_out: texture_storage_3d<rgba16float, write>;
@group(1) @binding(12) var fog_ambient_tex: texture_3d<f32>;
@group(1) @binding(4) var fog_inject_out: texture_storage_3d<rgba16float, write>;
@group(1) @binding(5) var<storage, read> fog_particle_emission: array<u32>;
@group(1) @binding(6) var fog_particle_tex: texture_3d<f32>;
@group(1) @binding(8) var fog_density_0: texture_3d<f32>;
@group(1) @binding(9) var fog_density_1: texture_3d<f32>;
@group(1) @binding(10) var fog_density_2: texture_3d<f32>;
@group(1) @binding(11) var fog_density_3: texture_3d<f32>;
@group(1) @binding(7) var fog_particle_tex_out: texture_storage_3d<rgba16float, write>;
const PARTICLE_EMISSION_CELLS: vec3<u32> = vec3<u32>(40u, 23u, 16u);

@compute @workgroup_size(4, 4, 4)
fn bake_particle_glow(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= PARTICLE_EMISSION_CELLS) {
        return;
    }
    let index = ((id.z * PARTICLE_EMISSION_CELLS.y + id.y) * PARTICLE_EMISSION_CELLS.x + id.x) * 3u;
    let rgb = vec3<f32>(
        f32(fog_particle_emission[index]),
        f32(fog_particle_emission[index + 1u]),
        f32(fog_particle_emission[index + 2u]),
    ) / 1024.0;
    textureStore(fog_particle_tex_out, id, vec4<f32>(rgb, 0.0));
}

fn fog_particle_glow(uv: vec2<f32>, distance: f32) -> vec3<f32> {
    let uvw = vec3<f32>(uv, sqrt(distance / fog.params.x));
    return textureSampleLevel(fog_particle_tex, atmosphere_clamp_sampler, uvw, 0.0).rgb;
}

const FOG_PI: f32 = 3.14159265359;
const FOG_SHADOW_TEXELS: f32 = 0.25;

fn fog_hg(cosine: f32, g: f32) -> f32 {
    let gg = g * g;
    return (1.0 - gg) / (4.0 * FOG_PI * pow(max(1.0 + gg - 2.0 * g * cosine, 1e-4), 1.5));
}

fn fog_slice_distance(slice: f32, slices: f32) -> f32 {
    let fraction = clamp(slice / slices, 0.0, 1.0);
    return fog_distance(fraction, fog.params.x);
}

fn fog_noise_hash(cell: vec3<f32>) -> f32 {
    let wrapped = cell - 4096.0 * floor(cell / 4096.0);
    var p = fract(wrapped * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yxz + 33.33);
    return fract((p.x + p.y) * p.z);
}

fn fog_volume_noise(position: vec3<f32>) -> f32 {
    var p = position;
    var total = 0.0;
    var amplitude = 0.5;
    for (var octave = 0; octave < 3; octave += 1) {
        let cell = floor(p);
        let f = fract(p);
        let u = f * f * (3.0 - 2.0 * f);
        let x00 = mix(fog_noise_hash(cell), fog_noise_hash(cell + vec3<f32>(1.0, 0.0, 0.0)), u.x);
        let x10 = mix(fog_noise_hash(cell + vec3<f32>(0.0, 1.0, 0.0)), fog_noise_hash(cell + vec3<f32>(1.0, 1.0, 0.0)), u.x);
        let x01 = mix(fog_noise_hash(cell + vec3<f32>(0.0, 0.0, 1.0)), fog_noise_hash(cell + vec3<f32>(1.0, 0.0, 1.0)), u.x);
        let x11 = mix(fog_noise_hash(cell + vec3<f32>(0.0, 1.0, 1.0)), fog_noise_hash(cell + vec3<f32>(1.0, 1.0, 1.0)), u.x);
        total += amplitude * mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
        p = p * 2.0 + vec3<f32>(17.1, 31.7, 5.3);
        amplitude *= 0.5;
    }
    return total / 0.875;
}

fn fog_density_texture(slot: u32, uvw: vec3<f32>) -> f32 {
    switch slot {
        case 1u: { return textureSampleLevel(fog_density_0, atmosphere_clamp_sampler, uvw, 0.0).r; }
        case 2u: { return textureSampleLevel(fog_density_1, atmosphere_clamp_sampler, uvw, 0.0).r; }
        case 3u: { return textureSampleLevel(fog_density_2, atmosphere_clamp_sampler, uvw, 0.0).r; }
        case 4u: { return textureSampleLevel(fog_density_3, atmosphere_clamp_sampler, uvw, 0.0).r; }
        default: { return 1.0; }
    }
}

fn fog_volume_density(volume: GpuFogVolume, position: vec3<f32>) -> f32 {
    let local = (volume.world_to_local * vec4<f32>(position, 1.0)).xyz;
    var distance = 0.0;
    let shape = u32(volume.shape.x);
    if shape == 1u {
        distance = length(local);
    } else if shape == 2u {
        distance = max(length(local.xz), abs(local.y));
    } else {
        distance = max(abs(local.x), max(abs(local.y), abs(local.z)));
    }
    if distance >= 1.0 {
        return 0.0;
    }
    let fade = volume.shape.y;
    var density = volume.albedo_density.w;
    if fade > 0.0 {
        density *= smoothstep(1.0, 1.0 - fade, distance);
    }
    if volume.shape.z > 0.0 {
        density *= exp(-clamp(local.y + 1.0, 0.0, 2.0) * volume.shape.w * volume.shape.z);
    }
    if volume.noise.x > 0.0 {
        let noise = fog_volume_noise(position * volume.noise.y + volume.noise_offset.xyz);
        density *= 1.0 - volume.noise.x * (1.0 - noise);
    }
    if volume.texture.z != 0u {
        let uvw = vec3<f32>(local.x * 0.5 + 0.5, 0.5 - local.y * 0.5, local.z * 0.5 + 0.5);
        density *= select(
            bitcast<f32>(volume.texture.w),
            fog_density_texture(volume.texture.x, uvw),
            volume.texture.x != 0u,
        );
    }
    return density;
}

fn fog_volume_box_path(volume: GpuFogVolume, position: vec3<f32>, direction: vec3<f32>, limit: f32) -> f32 {
    if u32(volume.shape.x) != 0u || volume.shape.y > 0.0 || volume.shape.z > 0.0 || volume.noise.x > 0.0
        || volume.texture.z != 0u {
        return -1.0;
    }
    let origin = (volume.world_to_local * vec4<f32>(position, 1.0)).xyz;
    let local = (volume.world_to_local * vec4<f32>(direction, 0.0)).xyz;
    let inverse = 1.0 / select(local, vec3<f32>(1e-8), abs(local) < vec3<f32>(1e-8));
    let a = (vec3<f32>(-1.0) - origin) * inverse;
    let b = (vec3<f32>(1.0) - origin) * inverse;
    let entry = max(max(min(a.x, b.x), min(a.y, b.y)), max(min(a.z, b.z), 0.0));
    let exit = min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z));
    return max(min(exit, limit) - entry, 0.0);
}

fn fog_volume_sun_depth(position: vec3<f32>, count: u32) -> f32 {
    let sun = normalize(camera.sun_dir.xyz);
    var depth = 0.0;
    for (var index = 0u; index < count; index += 1u) {
        let volume = fog_volumes.volumes[index];
        let path = fog_volume_box_path(volume, position, sun, 1e30);
        if path >= 0.0 {
            depth += volume.albedo_density.w * path;
            continue;
        }
        var travelled = 0.0;
        var step = 1.0;
        for (var i = 0; i < 6; i += 1) {
            depth += fog_volume_density(volume, position + sun * (travelled + step * 0.5)) * step;
            travelled += step;
            step *= 2.0;
        }
    }
    return depth;
}

fn fog_sun_visibility(position: vec3<f32>, footprint: f32) -> f32 {
    return sun_shadow_fast(position, footprint) * cloud_shadow(position);
}

struct FogSegment {
    center: vec3<f32>,
    ray: vec3<f32>,
    half_depth: f32,
    width: f32,
    distance: f32,
}

fn fog_local_lights(segment: FogSegment, g: f32, air: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    if fog.haze.w >= 0.0 {
        let count = u32(fog.haze.w);
        for (var i = 0u; i < count; i += 1u) {
            light += fog_lamp(fog.lamps[i / 4u][i % 4u], segment, g, air);
        }
        return light;
    }
    let local_count = u32(camera.local_meta.x);
    let node_count = select(0u, local_count * 2u - 1u, local_count > 0u);
    let extent = abs(segment.ray) * segment.half_depth;
    let low = segment.center - extent;
    let high = segment.center + extent;
    var node_index = 0u;
    loop {
        if node_index >= node_count { break; }
        let node = t_light_tree.nodes[node_index];
        if any(high < node.low) || any(low > node.high) {
            node_index = node.escape;
            continue;
        }
        node_index += 1u;
        if node.light == 0u { continue; }
        light += fog_lamp(node.light - 1u, segment, g, air);
    }
    return light;
}

fn fog_clip_cone(angles: vec2<f32>, projected: vec2<f32>, outer: f32, distance: f32, radius: f32) -> vec2<f32> {
    let magnitude = length(projected);
    if magnitude <= outer { return vec2<f32>(0.0); }
    let aim = atan2(projected.y, projected.x);
    let spread = acos(outer / magnitude);
    let half_pi = vec2<f32>(0.5 * FOG_PI);
    var bounds = clamp(aim + vec2<f32>(-spread, spread), -half_pi, half_pi);
    if distance < radius {
        bounds = atan2(distance * sin(bounds), radius * cos(bounds));
    }
    return vec2<f32>(max(angles.x, bounds.x), min(angles.y, bounds.y));
}

fn fog_air_fade(segment: FogSegment, lamp_distance: f32, range: f32) -> f32 {
    let reach = min(AIR_FADE_RANGE * range, AIR_FADE_LAMP * lamp_distance);
    return smoothstep(0.0, max(reach, 1e-3), segment.distance);
}

fn fog_lamp(index: u32, segment: FogSegment, g: f32, air: f32) -> vec3<f32> {
    let extra = t_local_lights.lights[index].extra;
    if extra.z <= 0.0 { return vec3<f32>(0.0); }
    let local = t_local_lights.lights[index].data;
    let delta = local[0].xyz - segment.center;
    let range = max(local[3].x, 0.001);
    let reach = range + segment.half_depth;
    let center_squared = dot(delta, delta);
    if center_squared >= reach * reach { return vec3<f32>(0.0); }

    let kind = local[0].w;
    let outer = local[2].w;
    let spot = kind > 0.5 && kind < 2.5 && outer > 0.0;
    let axis = local[2].xyz * inverseSqrt(max(dot(local[2].xyz, local[2].xyz), 1e-8));
    if spot && -dot(delta, axis) + segment.half_depth < outer * (sqrt(center_squared) - segment.half_depth) {
        return vec3<f32>(0.0);
    }
    let depth = 2.0 * segment.half_depth;
    let along = dot(delta, segment.ray);
    let across = delta - segment.ray * along;
    let distance = length(across);
    let radius = max(distance, max(0.14, 0.35 * segment.width));

    var samples = 1u;
    var angle = 0.0;
    var step = 0.0;
    var attenuation = 1.0 / max(center_squared, radius * radius);
    if center_squared < 25.0 * depth * depth || (spot && outer > 0.97) {
        let limit = sqrt(max(range * range - dot(across, across), 0.0));
        let begin = max(-segment.half_depth - along, -limit);
        let end = min(segment.half_depth - along, limit);
        if begin >= end { return vec3<f32>(0.0); }

        var angles = atan(vec2<f32>(begin, end) / radius);
        if spot && distance > 1e-5 {
            let projected = vec2<f32>(-dot(across, axis) / distance, dot(segment.ray, axis));
            angles = fog_clip_cone(angles, projected, outer, distance, radius);
            if angles.x >= angles.y { return vec3<f32>(0.0); }
        }
        samples = 4u;
        step = (angles.y - angles.x) / f32(samples);
        angle = angles.x + 0.5 * step;
        attenuation = step / (radius * depth);
    }
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < samples; i += 1u) {
        var offset = delta;
        if samples > 1u {
            let t = radius * tan(angle + f32(i) * step);
            offset = across - segment.ray * t;
        }
        let distance_squared = dot(offset, offset);
        if distance_squared >= range * range { continue; }
        let to_light = offset * inverseSqrt(max(distance_squared, 1e-6));
        var cone = 1.0;
        if kind > 2.5 {
            let facing = dot(-to_light, axis);
            cone = select(clamp(facing, 0.0, 1.0), clamp(abs(facing), 0.0, 1.0), kind > 3.5);
        } else if kind > 0.5 {
            let axis_cosine = dot(-to_light, axis);
            cone = smoothstep(outer, mix(outer, 1.0, 0.35), axis_cosine);
        }
        if cone <= 0.0 { continue; }
        let r2 = distance_squared / (range * range);
        let window = 1.0 - r2 * r2;
        let position = local[0].xyz - offset;
        let visibility = lamp_visibility_fast(index, position);
        let phase = fog_hg(dot(segment.ray, to_light), g);
        sum += filtered_light_texture(index, position, segment.width) * (window * window * cone * visibility * phase);
    }
    let fade = mix(1.0, fog_air_fade(segment, sqrt(center_squared), range), air);
    return local[1].rgb * local[1].w * extra.z * FOG_PI * 1.96 * attenuation * fade * sum;
}

fn fog_ambient(position: vec3<f32>) -> vec3<f32> {
    let up = vec3<f32>(0.0, 1.0, 0.0);
    return fog_ambient_lit(position, gi_light(position, up, vec3<f32>(0.0), -up));
}

fn fog_ambient_lit(position: vec3<f32>, traced: GiLight) -> vec3<f32> {
    var open = max(environment_sh.live[0].rgb * 0.282095, vec3<f32>(0.0)) * camera.lighting_params.z
        + camera.ambient.rgb * 0.5;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    if traced.weight > 0.0 {
        let sky = traced.light.a;
        let lit = (0.5 * (traced.light.rgb + traced.second)
            + camera.indoor_ambient.rgb * (1.0 - sky)) * gi.tune.x;
        open = mix(open, lit, traced.weight);
    }
    let above = probe_volume_light(position, up, vec3<f32>(0.0));
    if above.weight <= 0.0 {
        return open;
    }
    let below = probe_volume_light(position, -up, vec3<f32>(0.0));
    let sky = 0.5 * (above.sky + below.sky);
    let baked = 0.5 * (above.irradiance + below.irradiance)
        + open * sky + camera.indoor_ambient.rgb * (1.0 - sky);
    return mix(open, baked, above.weight);
}

const VOLUMETRIC_AIR_DENSITY: f32 = 0.0357;
const VOLUMETRIC_AIR_ANISOTROPY: f32 = 0.3;
const AIR_FADE_RANGE: f32 = 0.4;
const AIR_FADE_LAMP: f32 = 4.0;

const HAZE_CEILING: f32 = 7.0;

fn fog_haze_density(ray: vec3<f32>, begin: f32, end: f32) -> f32 {
    let start = max(begin, camera.atmosphere_params.y);
    if end <= start {
        return 0.0;
    }
    var inverse_height = camera.atmosphere_params.z;
    var ground = camera.atmosphere_params.w;
    if inverse_height <= 0.0 {
        inverse_height = 1.0 / HAZE_CEILING;
        ground = camera.camera_pos.y;
    }
    let from_height = camera.camera_pos.y + ray.y * start - ground;
    let to_height = camera.camera_pos.y + ray.y * end - ground;
    let low = min(from_height, to_height);
    let high = max(from_height, to_height);
    let span = high - low;
    var mean = exp(-max(0.5 * (low + high), 0.0) * inverse_height);
    if span >= 1e-3 {
        let below = clamp(-low / span, 0.0, 1.0);
        let above = (exp(-max(low, 0.0) * inverse_height) - exp(-max(high, 0.0) * inverse_height))
            / (inverse_height * span);
        mean = below + above;
    }
    return mean * (end - start) / (end - begin);
}

fn share_over_water(ray: vec3<f32>, begin: f32, end: f32) -> f32 {
    if camera.submerged_water.w < 0.5 {
        return 1.0;
    }
    let eye = camera.camera_pos.y - camera.submerged_water.x;
    let from_height = eye + ray.y * begin;
    let to_height = eye + ray.y * end;
    let span = max(abs(to_height - from_height), 1e-3);
    return clamp(max(from_height, to_height) / span, 0.0, 1.0);
}

fn fog_froxel_ray(ndc: vec2<f32>) -> vec3<f32> {
    let near = fog.clip_to_ray * vec4<f32>(ndc, 1.0, 1.0);
    let far = fog.clip_to_ray * vec4<f32>(ndc, 0.0, 1.0);
    return normalize(far.xyz * near.w - near.xyz * far.w);
}

fn fog_round_half(value: vec4<f32>, noise: f32) -> vec4<f32> {
    let exponent = max(floor(log2(max(abs(value), vec4<f32>(1e-30)))), vec4<f32>(-14.0));
    let rounded = value + (noise - 0.5) * exp2(exponent - 10.0);
    return clamp(rounded, vec4<f32>(0.0), vec4<f32>(65000.0));
}

fn fog_volumes_in_slice(begin: f32, end: f32) -> bool {
    return fog.params.w > 0.0 && end >= fog.layer_noise.z && begin <= fog.layer_noise.w;
}

fn fog_ambient_everywhere() -> bool {
    return fog_layer_in_froxels() && atmosphere.fog_layer_light.y > 0.0;
}

fn fog_volume_contains(position: vec3<f32>) -> bool {
    for (var index = 0u; index < u32(fog.params.w); index += 1u) {
        let local = (fog_volumes.volumes[index].world_to_local * vec4<f32>(position, 1.0)).xyz;
        if all(abs(local) <= vec3<f32>(1.0)) {
            return true;
        }
    }
    return false;
}

@compute @workgroup_size(8, 8, 1)
fn bake_fog_ambient(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(fog_ambient_out);
    if any(id >= size) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size.xy);
    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let ray = fog_froxel_ray(ndc);
    let begin = fog_slice_distance(f32(id.z), f32(size.z));
    let end = fog_slice_distance(f32(id.z) + 1.0, f32(size.z));
    var position = camera.camera_pos.xyz + ray * begin;
    if !fog_ambient_everywhere() {
        var inside = fog_volumes_in_slice(begin, end);
        if inside {
            position = camera.camera_pos.xyz + ray * (0.5 * (begin + end));
            if !fog_volume_contains(position) {
                position = camera.camera_pos.xyz + ray * begin;
                if !fog_volume_contains(position) {
                    position = camera.camera_pos.xyz + ray * end;
                    inside = fog_volume_contains(position);
                }
            }
        }
        if !inside {
            textureStore(fog_ambient_out, id, vec4<f32>(0.0));
            return;
        }
    }
    let traced = gi_light_two_sided(position, vec3<f32>(0.0, 1.0, 0.0));
    textureStore(fog_ambient_out, id, vec4<f32>(fog_ambient_lit(position, traced), 1.0));
}

@compute @workgroup_size(8, 8, 1)
fn inject(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(fog_inject_out);
    if any(id >= size) {
        return;
    }
    let slices = f32(size.z);
    let frame = fog.params.z;
    let start = fract(f32(id.x) * 0.7548777 + f32(id.y) * 0.5698403);
    let jitter = fract(frame * 0.618034 + start + f32(id.z) * 0.414214);
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size.xy);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let near_base = fog.clip_to_ray * vec4<f32>(ndc, 1.0, 1.0);
    let far_base = fog.clip_to_ray * vec4<f32>(ndc, 0.0, 1.0);
    let ray = normalize(far_base.xyz * near_base.w - near_base.xyz * far_base.w);
    let begin = fog_slice_distance(f32(id.z), slices);
    let end = fog_slice_distance(f32(id.z) + 1.0, slices);
    let distance = mix(begin, end, jitter);
    let phase = frame * vec2<f32>(0.7548777, 0.5698403) + f32(id.z) * vec2<f32>(0.37, 0.73);
    let offset = (fract(phase) - 0.5) * fog.history.w;
    let delta_ndc = offset * vec2<f32>(2.0, -2.0) / vec2<f32>(size.xy);
    let shift = fog.clip_to_ray[0] * delta_ndc.x + fog.clip_to_ray[1] * delta_ndc.y;
    let s_near = near_base + shift;
    let s_far = far_base + shift;
    let sample_ray = normalize(s_far.xyz * s_near.w - s_near.xyz * s_far.w);
    let position = camera.camera_pos.xyz + sample_ray * distance;
    let col_shift = fog.clip_to_ray[0] * (2.0 / f32(size.x));
    let c_near = near_base + col_shift;
    let c_far = far_base + col_shift;
    let column = normalize(c_far.xyz * c_near.w - c_near.xyz * c_far.w);
    let column_angle = length(column - ray);
    let footprint = distance * column_angle * FOG_SHADOW_TEXELS;
    let middle = 0.5 * (begin + end);
    let segment = FogSegment(camera.camera_pos.xyz + ray * middle, ray, 0.5 * (end - begin), middle * column_angle, middle);

    var scattering = vec3<f32>(0.0);
    var extinction = 0.0;
    let sun = normalize(camera.sun_dir.xyz);
    let sun_cosine = dot(ray, sun);
    var sun_visibility = -1.0;

    var haze_scattering = vec3<f32>(0.0);
    if fog.params.y > 0.5 && camera.atmosphere_params.x > 0.0 {
        let sigma = camera.atmosphere_params.x * fog_haze_density(ray, begin, end)
            * share_over_water(ray, begin, end);
        if sigma > 0.0 {
            let absorption = mix(vec3<f32>(1.0), camera.atmosphere_decay.rgb, 0.85);
            let haze_extinction = sigma * dot(vec3<f32>(2.0) - absorption, vec3<f32>(1.0 / 3.0));
            sun_visibility = fog_sun_visibility(position, footprint);
            let albedo = camera.atmosphere_color.rgb;
            let sunlit = camera.key_color.rgb * sun_visibility * haze_sun_phase(ray);
            scattering += albedo * (sunlit + physical_haze_fill()) * haze_extinction;
            extinction += haze_extinction;
            haze_scattering = albedo * haze_extinction;
        }
    }

    let count = u32(fog.params.w);
    let local_count = select(0u, count, fog_volumes_in_slice(begin, end));
    var volume_depth = -1.0;
    var ambient = vec3<f32>(0.0);
    var has_ambient = false;
    if fog.layer_noise_offset.w > 0.5 && (local_count > 0u || fog_ambient_everywhere()) {
        let uvw = vec3<f32>(uv, (f32(id.z) + 0.5) / slices);
        let baked = textureSampleLevel(fog_ambient_tex, atmosphere_clamp_sampler, uvw, 0.0);
        if baked.a > 1e-3 {
            ambient = baked.rgb / baked.a;
            has_ambient = true;
        }
    }
    let multiple = atmosphere.fog_layer_emission.w;
    for (var index = 0u; index < local_count; index += 1u) {
        let volume = fog_volumes.volumes[index];
        let path = fog_volume_box_path(volume, camera.camera_pos.xyz + sample_ray * begin, sample_ray, end - begin);
        var density = path * volume.albedo_density.w / (end - begin);
        if path < 0.0 {
            density = fog_volume_density(volume, position);
        }
        if density <= 0.0 {
            continue;
        }
        if !has_ambient {
            ambient = fog_ambient(position);
            has_ambient = true;
        }
        if sun_visibility < 0.0 {
            sun_visibility = fog_sun_visibility(position, footprint);
        }
        if volume_depth < 0.0 {
            volume_depth = fog_volume_sun_depth(position, count);
        }
        let g = volume.emission.w;
        let sunlit = camera.key_color.rgb * sun_visibility
            * (fog_sun_scattering(sun_cosine, g, volume_depth, multiple) + 0.35 * exp(-volume_depth));
        let lamps = fog_local_lights(segment, g, 0.0);
        scattering += (volume.albedo_density.rgb * (sunlit + lamps + ambient) + volume.emission.rgb) * density;
        extinction += density;
    }

    if fog_layer_in_froxels() {
        var sigma = fog_layer_depth(ray.y, begin, end) / max(end - begin, 1e-4);
        if fog.layer_noise.x > 0.0 && sigma > 0.0 {
            let noise = fog_volume_noise(position * fog.layer_noise.y + fog.layer_noise_offset.xyz);
            sigma *= 1.0 - fog.layer_noise.x * (1.0 - noise);
        }
        if sigma > 0.0 {
            if sun_visibility < 0.0 {
                sun_visibility = fog_sun_visibility(position, footprint);
            }
            if !has_ambient && atmosphere.fog_layer_light.y > 0.0 {
                ambient = fog_ambient(position);
            }
            var shadow = 1.0;
            if count > 0u {
                if volume_depth < 0.0 {
                    volume_depth = fog_volume_sun_depth(position, count);
                }
                shadow = exp(-volume_depth);
            }
            let g = atmosphere.fog_layer_color.w;
            var lamps = vec3<f32>(0.0);
            if atmosphere.fog_layer_light.z > 0.0 {
                lamps = fog_local_lights(segment, g, 0.0) * atmosphere.fog_layer_light.z;
            }
            let source = fog_layer_source(ray, position.y - atmosphere.fog_layer.y, sun_visibility * shadow, ambient);
            scattering += (source + atmosphere.fog_layer_color.rgb * lamps) * sigma;
            extinction += sigma;
        }
    }

    if fog.haze.y > 0.5 {
        let air = max(VOLUMETRIC_AIR_DENSITY - extinction, 0.0);
        let medium = vec3<f32>(air) + haze_scattering;
        if any(medium > vec3<f32>(0.0)) {
            let share = air / dot(medium, vec3<f32>(1.0 / 3.0));
            scattering += fog_local_lights(segment, VOLUMETRIC_AIR_ANISOTROPY, share) * medium;
        }
    }

    if fog.haze.z > 0.5 {
        scattering += fog_particle_glow(uv, fog_slice_distance(f32(id.z) + 0.5, slices)) * (extinction + VOLUMETRIC_AIR_DENSITY);
    }

    var result = vec4<f32>(scattering, extinction);
    if fog.history.w > 0.0 && fog.haze.x > 0.5 {
        result = mix(result, textureLoad(fog_history, id, 0), fog.history.w);
    } else if fog.history.w > 0.0 {
        let previous_offset = ray * fog_slice_distance(f32(id.z) + 0.5, slices) - fog.history.xyz;
        let previous_distance = length(previous_offset);
        let previous_ray = previous_offset / max(previous_distance, 1e-4);
        let clip = fog.previous_ray_to_clip * vec4<f32>(previous_ray, 1.0);
        if clip.w > 0.0 {
            let previous_ndc = clip.xy / clip.w;
            let previous_uv = vec2<f32>(previous_ndc.x * 0.5 + 0.5, 0.5 - previous_ndc.y * 0.5);
            let w = fog_coordinate(previous_distance, fog.params.x);
            if all(previous_uv >= vec2<f32>(0.0)) && all(previous_uv <= vec2<f32>(1.0)) && w < 1.0 {
                let previous = textureSampleLevel(fog_history, atmosphere_clamp_sampler, vec3<f32>(previous_uv, w), 0.0);
                result = mix(result, previous, fog.history.w);
            }
        }
    }
    let noise = fract(52.9829189 * fract(dot(vec2<f32>(id.xy), vec2<f32>(0.06711056, 0.00583715))) + f32(id.z) * 0.414214 + frame * 0.618034);
    textureStore(fog_inject_out, id, fog_round_half(result, noise));
}
