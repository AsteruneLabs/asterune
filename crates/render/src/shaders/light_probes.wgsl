// Keep buffer layouts in sync with `render/lighting/probes.rs` and baked octahedral maps.

struct ReflectionProbe {
    world_to_local: mat4x4<f32>,
    extent: vec4<f32>,
    params: vec4<f32>,
    projection: vec4<f32>,
    projection_extent: vec4<f32>,
}

struct ProbeVolume {
    world_to_local: mat4x4<f32>,
    extent: vec4<f32>,
    grid: vec4<f32>,
    params: vec4<f32>,
    spacing: vec4<f32>,
}

struct LightProbes {
    counts: vec4<u32>,
    cells_origin: vec4<f32>,
    cells_size: vec4<u32>,
    reflection: array<ReflectionProbe, 32>,
    volumes: array<ProbeVolume, 32>,
}

@group(0) @binding(41) var t_probe_cubes: texture_cube_array<f32>;
@group(0) @binding(42) var<uniform> light_probes: LightProbes;
@group(0) @binding(45) var t_probe_irradiance: texture_2d<f32>;
@group(0) @binding(54) var t_probe_visibility: texture_2d<f32>;
@group(0) @binding(55) var t_probe_data: texture_2d<f32>;
@group(0) @binding(56) var t_probe_cells: texture_3d<u32>;

const PROBE_TILES_PER_ROW: u32 = 128u;
const PROBE_IRRADIANCE_INTERIOR: f32 = 6.0;
const PROBE_IRRADIANCE_TILE: f32 = 8.0;
const PROBE_VISIBILITY_INTERIOR: f32 = 8.0;
const PROBE_VISIBILITY_TILE: f32 = 10.0;

fn box_weight(local: vec3<f32>, extent: vec4<f32>) -> f32 {
    let outside = length(max(abs(local) - extent.xyz, vec3<f32>(0.0)));
    return clamp(1.0 - outside / max(extent.w, 1e-3), 0.0, 1.0);
}

fn probe_cell_masks(world_pos: vec3<f32>) -> vec2<u32> {
    let all = light_probes.counts.zw;
    let cell_size = light_probes.cells_origin.w;
    if cell_size <= 0.0 {
        return all;
    }
    let cell = floor((world_pos - light_probes.cells_origin.xyz) / cell_size);
    let size = vec3<f32>(light_probes.cells_size.xyz);
    if any(cell < vec3<f32>(0.0)) || any(cell >= size) {
        return all;
    }
    return textureLoad(t_probe_cells, vec3<i32>(cell), 0).xy;
}

fn probe_sign_not_zero(value: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), value >= vec2<f32>(0.0));
}

fn probe_oct_encode(direction: vec3<f32>) -> vec2<f32> {
    let length_l1 = abs(direction.x) + abs(direction.y) + abs(direction.z);
    var point = direction.xy / max(length_l1, 1e-6);
    if direction.z < 0.0 {
        point = (vec2<f32>(1.0) - abs(point.yx)) * probe_sign_not_zero(point);
    }
    return point;
}

fn probe_atlas_uv(
    slot: u32,
    direction: vec3<f32>,
    interior: f32,
    tile: f32,
    atlas: vec2<f32>,
) -> vec2<f32> {
    let origin = vec2<f32>(f32(slot % PROBE_TILES_PER_ROW), f32(slot / PROBE_TILES_PER_ROW)) * tile;
    let oct = probe_oct_encode(direction) * 0.5 + 0.5;
    return (origin + vec2<f32>(1.0) + oct * interior) / atlas;
}

fn probe_light_texel(direction: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(1.0) + (probe_oct_encode(direction) * 0.5 + 0.5) * PROBE_IRRADIANCE_INTERIOR;
}

fn probe_slot_light(slot: u32, texel: vec2<f32>) -> vec4<f32> {
    let atlas = vec2<f32>(textureDimensions(t_probe_irradiance));
    let origin = vec2<f32>(f32(slot % PROBE_TILES_PER_ROW), f32(slot / PROBE_TILES_PER_ROW)) * PROBE_IRRADIANCE_TILE;
    return textureSampleLevel(t_probe_irradiance, s_environment, (origin + texel) / atlas, 0.0);
}

fn probe_slot_distance(slot: u32, direction: vec3<f32>) -> vec2<f32> {
    let atlas = vec2<f32>(textureDimensions(t_probe_visibility));
    let uv = probe_atlas_uv(slot, direction, PROBE_VISIBILITY_INTERIOR, PROBE_VISIBILITY_TILE, atlas);
    return textureSampleLevel(t_probe_visibility, s_environment, uv, 0.0).xy;
}

fn probe_slot_data(slot: u32) -> vec4<f32> {
    return textureLoad(
        t_probe_data,
        vec2<i32>(i32(slot % PROBE_TILES_PER_ROW), i32(slot / PROBE_TILES_PER_ROW)),
        0,
    );
}

fn probe_volume_rotation(volume: ProbeVolume) -> mat3x3<f32> {
    return mat3x3<f32>(
        volume.world_to_local[0].xyz,
        volume.world_to_local[1].xyz,
        volume.world_to_local[2].xyz,
    );
}

struct VolumeSample {
    light: vec4<f32>,
    seen: f32,
}

fn probe_volume_sample(
    index: u32,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    to_eye: vec3<f32>,
) -> VolumeSample {
    let volume = light_probes.volumes[index];
    let rotation = probe_volume_rotation(volume);
    let local_n = normalize(rotation * n);
    let local = (volume.world_to_local * vec4<f32>(world_pos, 1.0)).xyz
        + local_n * volume.params.y
        + rotation * to_eye * volume.params.z;
    let half_size = volume.extent.xyz;
    let steps = max(volume.grid.xyz - vec3<f32>(1.0), vec3<f32>(1.0));
    let grid = clamp((local + half_size) / (half_size * 2.0) * steps, vec3<f32>(0.0), steps);
    let base = min(floor(grid), steps - vec3<f32>(1.0));
    let alpha = grid - base;
    let first = u32(volume.params.x);
    let row = u32(volume.grid.x);
    let layer = u32(volume.grid.x * volume.grid.y);
    let inv_irradiance_size = 1.0 / vec2<f32>(textureDimensions(t_probe_irradiance));
    let inv_visibility_size = 1.0 / vec2<f32>(textureDimensions(t_probe_visibility));
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    var seen = 0.0;
    var near = 0.0;
    let light_texel = probe_light_texel(local_n);
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let offset = vec3<f32>(f32(corner & 1u), f32((corner >> 1u) & 1u), f32((corner >> 2u) & 1u));
        let trilinear = mix(vec3<f32>(1.0) - alpha, alpha, offset);
        let nearness = trilinear.x * trilinear.y * trilinear.z;
        if nearness < 1e-6 {
            continue;
        }
        let coordinate = base + offset;
        let slot = first + u32(coordinate.x) + u32(coordinate.y) * row + u32(coordinate.z) * layer;
        let tile_coord = vec2<i32>(i32(slot & 127u), i32(slot >> 7u));
        let data = textureLoad(t_probe_data, tile_coord, 0);
        if data.w < 0.5 {
            continue;
        }
        let tile_f = vec2<f32>(tile_coord);
        let probe = -half_size + coordinate * volume.spacing.xyz + data.xyz;
        let to_probe = probe - local;
        let distance = max(length(to_probe), 1e-4);
        let direction = to_probe / distance;
        let wrap = (dot(direction, local_n) + 1.0) * 0.5;
        var weight = wrap * wrap + 0.2;
        var visible = 1.0;
        let vis_oct = probe_oct_encode(-direction) * 0.5 + 0.5;
        let vis_uv = (tile_f * PROBE_VISIBILITY_TILE + vec2<f32>(1.0) + vis_oct * PROBE_VISIBILITY_INTERIOR)
            * inv_visibility_size;
        let moments = textureSampleLevel(t_probe_visibility, s_environment, vis_uv, 0.0).xy;
        if distance > moments.x {
            let variance = abs(moments.y - moments.x * moments.x);
            let difference = distance - moments.x;
            let chebyshev = variance / max(variance + difference * difference, 1e-6);
            visible = chebyshev * chebyshev * chebyshev;
            weight *= max(visible, 0.05);
        }
        weight = max(weight, 1e-6);
        if weight < 0.2 {
            weight = weight * weight * weight / 0.04;
        }
        weight *= nearness;
        let irr_uv = (tile_f * PROBE_IRRADIANCE_TILE + light_texel) * inv_irradiance_size;
        sum += textureSampleLevel(t_probe_irradiance, s_environment, irr_uv, 0.0) * weight;
        total += weight;
        seen += visible * nearness;
        near += nearness;
    }
    if total <= 1e-6 {
        return VolumeSample(vec4<f32>(0.0, 0.0, 0.0, -1.0), 0.0);
    }
    return VolumeSample(sum / total, seen / max(near, 1e-6));
}

fn probe_volume_fade(volume: ProbeVolume, local: vec3<f32>, seen: f32) -> f32 {
    let outside = length(max(abs(local) - volume.extent.xyz, vec3<f32>(0.0)));
    let spacing = max(max(volume.spacing.x, volume.spacing.y), volume.spacing.z);
    let ramp = clamp(outside / max(spacing * 0.5, 1e-3), 0.0, 1.0);
    return box_weight(local, volume.extent) * mix(1.0, seen, ramp);
}

struct VolumeLight {
    irradiance: vec3<f32>,
    sky: f32,
    weight: f32,
}

fn probe_volume_light(world_pos: vec3<f32>, n: vec3<f32>, to_eye: vec3<f32>) -> VolumeLight {
    var result = VolumeLight(vec3<f32>(0.0), 0.0, 0.0);
    if !world_has(OFF_IRRADIANCE_VOLUMES) || light_probes.counts.y == 0u {
        return result;
    }
    var bits = probe_cell_masks(world_pos).x;
    var remaining = 1.0;
    var light = vec3<f32>(0.0);
    var sky = 0.0;
    loop {
        if bits == 0u || remaining <= 0.001 {
            break;
        }
        let index = firstTrailingBit(bits);
        bits &= bits - 1u;
        if index >= light_probes.counts.y {
            continue;
        }
        let volume = light_probes.volumes[index];
        let local = (volume.world_to_local * vec4<f32>(world_pos, 1.0)).xyz;
        if box_weight(local, volume.extent) <= 0.0 {
            continue;
        }
        let sampled = probe_volume_sample(index, world_pos, n, to_eye);
        if sampled.light.a < 0.0 {
            continue;
        }
        let weight = probe_volume_fade(volume, local, sampled.seen) * remaining;
        light += sampled.light.rgb * volume.grid.w * weight;
        sky += select(0.0, sampled.light.a, volume.params.w > 0.5) * weight;
        remaining -= weight;
    }
    let weight = 1.0 - remaining;
    if weight > 0.0 {
        result.irradiance = light / weight;
        result.sky = clamp(sky / weight, 0.0, 1.0);
        result.weight = weight;
    }
    return result;
}

fn probe_direction(probe: ReflectionProbe, local: vec3<f32>, direction: vec3<f32>) -> vec3<f32> {
    if probe.params.z < 0.5 {
        return direction;
    }
    let from_centre = local - probe.projection.xyz;
    let safe = select(direction, vec3<f32>(1e-6), abs(direction) < vec3<f32>(1e-6));
    let to_positive = (probe.projection_extent.xyz - from_centre) / safe;
    let to_negative = (-probe.projection_extent.xyz - from_centre) / safe;
    let exits = max(to_positive, to_negative);
    let distance_out = min(min(exits.x, exits.y), exits.z);
    return local + direction * max(distance_out, 0.0);
}

struct ProbeLight {
    specular: vec3<f32>,
    specular_weight: f32,
    diffuse: vec3<f32>,
    diffuse_weight: f32,
}

fn reflection_probe_light(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    reflected: vec3<f32>,
    roughness: f32,
) -> ProbeLight {
    var result = ProbeLight(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0);
    let count = min(light_probes.counts.x, 32u);
    if !world_has(OFF_REFLECTION_PROBES) || count == 0u {
        return result;
    }
    var bits = probe_cell_masks(world_pos).y;
    let lod = clamp(roughness * roughness * 8.0, 0.0, 8.0);
    var remaining = 1.0;
    var diffuse_remaining = 1.0;
    var taken = 0u;
    loop {
        if bits == 0u || remaining <= 0.001 || taken >= 2u {
            break;
        }
        let index = firstTrailingBit(bits);
        bits &= bits - 1u;
        if index >= count {
            continue;
        }
        let probe = light_probes.reflection[index];
        let local = (probe.world_to_local * vec4<f32>(world_pos, 1.0)).xyz;
        let fade = box_weight(local, probe.extent);
        if fade <= 0.0 {
            continue;
        }
        taken += 1u;
        let weight = fade * remaining;
        remaining -= weight;
        let rotation = mat3x3<f32>(
            probe.world_to_local[0].xyz,
            probe.world_to_local[1].xyz,
            probe.world_to_local[2].xyz,
        );
        let local_direction = probe_direction(probe, local, rotation * reflected);
        let world_direction = transpose(rotation) * local_direction;
        let layer = i32(probe.params.x);
        let intensity = probe.params.y;
        var level = lod;
        if probe.params.z >= 0.5 {
            let magnified = length(local_direction) / max(distance(local_direction, local), 1e-3);
            level = max(lod, clamp(log2(magnified), 0.0, 1.0));
        }
        result.specular += textureSampleLevel(t_probe_cubes, s_environment, world_direction, layer, level).rgb
            * intensity * weight;
        if probe.params.w < 0.5 {
            let diffuse_weight = fade * diffuse_remaining;
            diffuse_remaining -= diffuse_weight;
            result.diffuse += textureSampleLevel(t_probe_cubes, s_environment, n, layer, 8.0).rgb
                * intensity * diffuse_weight;
        }
    }
    result.specular_weight = 1.0 - remaining;
    result.diffuse_weight = 1.0 - diffuse_remaining;
    return result;
}

fn reflection_normalization(probes: ProbeLight, volume: VolumeLight, volume_light: vec3<f32>) -> f32 {
    if volume.weight <= 0.0 || probes.diffuse_weight <= 0.0 {
        return 1.0;
    }
    let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
    let captured = dot(probes.diffuse, luma) / probes.diffuse_weight;
    let ratio = clamp(dot(volume_light, luma) / max(captured, 1e-4), 0.0, 1.5);
    return mix(1.0, ratio, volume.weight);
}
