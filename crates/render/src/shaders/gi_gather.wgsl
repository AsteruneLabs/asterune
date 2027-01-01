@group(0) @binding(67) var t_gi_irradiance: texture_2d<f32>;
@group(0) @binding(68) var t_gi_visibility: texture_2d<f32>;
@group(0) @binding(69) var<storage, read> gi_probe_states: array<vec4<f32>>;

fn gi_facing_axes() -> mat3x3<f32> {
    let m = camera.view_proj;
    let right = normalize(vec3<f32>(m[0].x, m[1].x, m[2].x));
    let back = normalize(cross(right, vec3<f32>(m[0].y, m[1].y, m[2].y)));
    return mat3x3<f32>(right, cross(back, right), back);
}

fn gi_facing(axes: mat3x3<f32>, n: vec3<f32>) -> vec2<f32> {
    let local = n * axes;
    return local.xy / (1.0 + max(local.z, -0.5));
}

fn gi_facing_normal(axes: mat3x3<f32>, facing: vec2<f32>) -> vec3<f32> {
    let k = 2.0 / (1.0 + dot(facing, facing));
    return axes * vec3<f32>(facing * k, k - 1.0);
}

const GI_FACING_RANGE: f32 = 2.0;
const GI_SLOPE_RANGE: f32 = 4.0;
const GI_SLOPE_REACH: f32 = 0.36;

struct GiLight {
    light: vec4<f32>,
    second: vec3<f32>,
    weight: f32,
    cascade: f32,
    valid: f32,
    nearest: vec3<f32>,
    diag: vec3<f32>,
    dominant_light: vec3<f32>,
    dominant: vec4<f32>,
    sky_from: vec3<f32>,
}

fn gi_atlas_uv(slot: u32, direction: vec3<f32>, atlas: vec2<f32>) -> vec2<f32> {
    let oct = gi_oct_encode(direction) * 0.5 + 0.5;
    return (gi_tile_origin(slot) + vec2<f32>(1.0) + oct * GI_INTERIOR) / atlas;
}

fn gi_vis_atlas_uv(slot: u32, direction: vec3<f32>, atlas: vec2<f32>) -> vec2<f32> {
    let oct = gi_oct_encode(direction) * 0.5 + 0.5;
    return (gi_vis_tile_origin(slot) + vec2<f32>(1.0) + oct * GI_VIS_INTERIOR) / atlas;
}

const GI_CASCADE_BLEND: f32 = 1.5;

fn gi_cascade_weight(c: u32, p: vec3<f32>) -> f32 {
    let spacing = gi_probe_spacing(c);
    let g = p / spacing - vec3<f32>(0.5) - vec3<f32>(gi.cascades[c].probe_base.xyz);
    let last = vec3<f32>(gi.probes.xyz) - vec3<f32>(1.0);
    let lattice_room = min(g, last - g);
    let lattice = clamp(min(min(lattice_room.x, lattice_room.y), lattice_room.z) - 0.5, 0.0, 1.0);
    let half = vec3<f32>(gi.probes.xyz) * 0.5 - vec3<f32>(1.5);
    let band = clamp(half * 0.5, vec3<f32>(1.0), vec3<f32>(GI_CASCADE_BLEND));
    let room = (half - abs(p - gi.cascades[c].focus.xyz) / spacing) / band;
    let glide = smoothstep(0.0, 1.0, clamp(min(min(room.x, room.y), room.z), 0.0, 1.0));
    return min(lattice, glide);
}

struct GiCascadeLight {
    light: vec4<f32>,
    second: vec3<f32>,
    valid: bool,
    used: f32,
    nearest: vec3<f32>,
    diag: vec3<f32>,
    dominant_light: vec3<f32>,
    dominant: vec4<f32>,
    sky_from: vec3<f32>,
}

const GI_WEIGHT_SHARE: f32 = 1e-3;

fn gi_nearest_corner(alpha: vec3<f32>) -> u32 {
    let far = vec3<u32>(step(vec3<f32>(0.5), alpha));
    return far.x | (far.y << 1u) | (far.z << 2u);
}

fn gi_crushed_weight(weight: f32) -> f32 {
    return select(weight, weight * weight * weight * 25.0, weight < 0.2);
}

fn gi_cascade_light(
    c: u32,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    to_eye: vec3<f32>,
    second_direction: vec3<f32>,
) -> GiCascadeLight {
    var result = GiCascadeLight(vec4<f32>(0.0), vec3<f32>(0.0), false, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0));
    var heaviest = 0.0;
    var behind = 0.0;
    var used = 0.0;
    var nearest = 0.0;
    let spacing = gi_probe_spacing(c);
    let p = world_pos + n * (0.2 * spacing) + to_eye * (0.3 * spacing);
    let g = p / spacing - vec3<f32>(0.5);
    let base = floor(g);
    let alpha = g - base;
    let low = gi.cascades[c].probe_base.xyz;
    let high = low + vec3<i32>(gi.probes.xyz) - vec3<i32>(1);
    let inv_irradiance_size = 1.0 / vec2<f32>(textureDimensions(t_gi_irradiance));
    let inv_visibility_size = 1.0 / vec2<f32>(textureDimensions(t_gi_visibility));
    let size = vec3<i32>(gi.probes.xyz);
    let base_k = vec3<i32>(base);
    let wrapped_base = vec3<i32>(gi_wrap(base_k.x, size.x), gi_wrap(base_k.y, size.y), gi_wrap(base_k.z, size.z));
    let first_slot = c * gi_probe_count();
    let normal_texel = vec2<f32>(1.0) + (gi_oct_encode(n) * 0.5 + 0.5) * GI_INTERIOR;
    let same_second = dot(n, second_direction) > 0.995;
    let second_texel = vec2<f32>(1.0) + (gi_oct_encode(second_direction) * 0.5 + 0.5) * GI_INTERIOR;
    let nearest_corner = gi_nearest_corner(alpha);
    var sum = vec4<f32>(0.0);
    var second = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = i ^ nearest_corner;
        let step = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let offset = vec3<f32>(step);
        let k = base_k + step;
        if any(k < low) || any(k > high) {
            continue;
        }
        let tri = mix(vec3<f32>(1.0) - alpha, alpha, offset);
        let near = tri.x * tri.y * tri.z;
        let stepped = wrapped_base + step;
        let wrapped = vec3<u32>(select(stepped, stepped - size, stepped >= size));
        let slot = first_slot + (wrapped.z * gi.probes.y + wrapped.y) * gi.probes.x + wrapped.x;
        let state = gi_probe_states[slot];
        if state.w < 0.5 {
            if world_has(OFF_DEBUG_VIEWS) {
                result.diag.z += near;
            }
            continue;
        }
        let probe = gi_probe_position(c, k) + state.xyz;
        let to_probe = probe - p;
        let distance = max(length(to_probe), 1e-4);
        let direction = to_probe / distance;
        let wrap = (dot(direction, n) + 1.0) * 0.5;
        var weight = wrap * wrap + 0.02;
        if !world_has(OFF_DEBUG_VIEWS) && gi_crushed_weight(weight) * near < total * GI_WEIGHT_SHARE {
            continue;
        }
        let vis_oct = gi_oct_encode(-direction) * 0.5 + 0.5;
        let vis_uv = (gi_vis_tile_origin(slot) + vec2<f32>(1.0) + vis_oct * GI_VIS_INTERIOR) * inv_visibility_size;
        let moments = textureSampleLevel(
            t_gi_visibility,
            s_environment,
            vis_uv,
            0.0,
        ).xy;
        let variance = abs(moments.y - moments.x * moments.x);
        let slack = gi_visibility_slack(c, variance);
        var seen = 1.0;
        if distance > moments.x + slack {
            let difference = distance - moments.x - slack;
            let chebyshev = variance / max(variance + difference * difference, 1e-6);
            seen = chebyshev * chebyshev * chebyshev;
            let behind_by = clamp(moments.x / distance, 0.0, 1.0);
            let near_miss = behind_by * behind_by;
            weight *= max(seen, 0.02 * near_miss * near_miss);
        }
        if world_has(OFF_DEBUG_VIEWS) {
            used += 0.125;
            result.diag.x += near;
            if seen > 0.5 && wrap > 0.3 {
                result.diag.y += near;
            }
        }
        weight = gi_crushed_weight(max(weight, 1e-6)) * near;
        if !world_has(OFF_DEBUG_VIEWS) && weight < total * GI_WEIGHT_SHARE {
            continue;
        }
        let tile = gi_tile_origin(slot);
        let probe_light = textureSampleLevel(
            t_gi_irradiance,
            s_environment,
            (tile + normal_texel) * inv_irradiance_size,
            0.0,
        );
        var probe_second = probe_light.rgb;
        if !same_second {
            probe_second = textureSampleLevel(
                t_gi_irradiance,
                s_environment,
                (tile + second_texel) * inv_irradiance_size,
                0.0,
            ).rgb;
        }
        sum += probe_light * weight;
        second += probe_second * weight;
        total += weight;
        if world_has(OFF_DEBUG_VIEWS) {
            if near > nearest {
                nearest = near;
                result.nearest = probe_light.rgb;
            }
            if dot(direction, n) < 0.0 {
                behind += weight;
            }
            result.sky_from += direction * weight * probe_light.a;
            if weight > heaviest {
                heaviest = weight;
                result.dominant_light = probe_light.rgb;
                result.dominant = vec4<f32>(direction, 0.0);
            }
        }
    }
    if total > 0.0 {
        result.light = sum / total;
        result.second = second / total;
        result.valid = true;
        if world_has(OFF_DEBUG_VIEWS) {
            result.dominant.w = behind / total;
        }
    }
    if world_has(OFF_DEBUG_VIEWS) {
        result.used = used;
    }
    return result;
}

fn gi_cascade_light_diffuse(
    c: u32,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    to_eye: vec3<f32>,
) -> GiCascadeLight {
    var result = GiCascadeLight(vec4<f32>(0.0), vec3<f32>(0.0), false, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0));
    let spacing = gi_probe_spacing(c);
    let p = world_pos + n * (0.2 * spacing) + to_eye * (0.3 * spacing);
    let g = p / spacing - vec3<f32>(0.5);
    let base = floor(g);
    let alpha = g - base;
    let low = gi.cascades[c].probe_base.xyz;
    let high = low + vec3<i32>(gi.probes.xyz) - vec3<i32>(1);
    let inv_irradiance_size = 1.0 / vec2<f32>(textureDimensions(t_gi_irradiance));
    let inv_visibility_size = 1.0 / vec2<f32>(textureDimensions(t_gi_visibility));
    let size = vec3<i32>(gi.probes.xyz);
    let base_k = vec3<i32>(base);
    let wrapped_base = vec3<i32>(gi_wrap(base_k.x, size.x), gi_wrap(base_k.y, size.y), gi_wrap(base_k.z, size.z));
    let first_slot = c * gi_probe_count();
    let normal_texel = vec2<f32>(1.0) + (gi_oct_encode(n) * 0.5 + 0.5) * GI_INTERIOR;
    let nearest_corner = gi_nearest_corner(alpha);
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = i ^ nearest_corner;
        let step = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let offset = vec3<f32>(step);
        let k = base_k + step;
        if any(k < low) || any(k > high) {
            continue;
        }
        let tri = mix(vec3<f32>(1.0) - alpha, alpha, offset);
        let near = tri.x * tri.y * tri.z;
        let stepped = wrapped_base + step;
        let wrapped = vec3<u32>(select(stepped, stepped - size, stepped >= size));
        let slot = first_slot + (wrapped.z * gi.probes.y + wrapped.y) * gi.probes.x + wrapped.x;
        let state = gi_probe_states[slot];
        if state.w < 0.5 {
            continue;
        }
        let probe = gi_probe_position(c, k) + state.xyz;
        let to_probe = probe - p;
        let distance = max(length(to_probe), 1e-4);
        let direction = to_probe / distance;
        let wrap = (dot(direction, n) + 1.0) * 0.5;
        var weight = wrap * wrap + 0.02;
        if gi_crushed_weight(weight) * near < total * GI_WEIGHT_SHARE {
            continue;
        }
        let vis_oct = gi_oct_encode(-direction) * 0.5 + 0.5;
        let vis_uv = (gi_vis_tile_origin(slot) + vec2<f32>(1.0) + vis_oct * GI_VIS_INTERIOR) * inv_visibility_size;
        let moments = textureSampleLevel(
            t_gi_visibility,
            s_environment,
            vis_uv,
            0.0,
        ).xy;
        let variance = abs(moments.y - moments.x * moments.x);
        let slack = gi_visibility_slack(c, variance);
        if distance > moments.x + slack {
            let difference = distance - moments.x - slack;
            let chebyshev = variance / max(variance + difference * difference, 1e-6);
            let seen = chebyshev * chebyshev * chebyshev;
            let behind_by = clamp(moments.x / distance, 0.0, 1.0);
            let near_miss = behind_by * behind_by;
            weight *= max(seen, 0.02 * near_miss * near_miss);
        }
        weight = gi_crushed_weight(max(weight, 1e-6)) * near;
        if weight < total * GI_WEIGHT_SHARE {
            continue;
        }
        let probe_light = textureSampleLevel(
            t_gi_irradiance,
            s_environment,
            (gi_tile_origin(slot) + normal_texel) * inv_irradiance_size,
            0.0,
        );
        sum += probe_light * weight;
        total += weight;
    }
    if total > 0.0 {
        result.light = sum / total;
        result.valid = true;
    }
    return result;
}

fn gi_cascade_light_two_sided(c: u32, world_pos: vec3<f32>, n: vec3<f32>) -> GiCascadeLight {
    var result = GiCascadeLight(vec4<f32>(0.0), vec3<f32>(0.0), false, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0));
    let spacing = gi_probe_spacing(c);
    let p = world_pos + n * (0.2 * spacing);
    let g = p / spacing - vec3<f32>(0.5);
    let base = floor(g);
    let alpha = g - base;
    let low = gi.cascades[c].probe_base.xyz;
    let high = low + vec3<i32>(gi.probes.xyz) - vec3<i32>(1);
    let inv_irradiance_size = 1.0 / vec2<f32>(textureDimensions(t_gi_irradiance));
    let inv_visibility_size = 1.0 / vec2<f32>(textureDimensions(t_gi_visibility));
    let size = vec3<i32>(gi.probes.xyz);
    let base_k = vec3<i32>(base);
    let wrapped_base = vec3<i32>(gi_wrap(base_k.x, size.x), gi_wrap(base_k.y, size.y), gi_wrap(base_k.z, size.z));
    let first_slot = c * gi_probe_count();
    let normal_texel = vec2<f32>(1.0) + (gi_oct_encode(n) * 0.5 + 0.5) * GI_INTERIOR;
    let second_texel = vec2<f32>(1.0) + (gi_oct_encode(-n) * 0.5 + 0.5) * GI_INTERIOR;
    let nearest_corner = gi_nearest_corner(alpha);
    var slots: array<u32, 8>;
    var states: array<vec4<f32>, 8>;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = i ^ nearest_corner;
        let step = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let stepped = wrapped_base + step;
        let wrapped = vec3<u32>(select(stepped, stepped - size, stepped >= size));
        slots[i] = first_slot + (wrapped.z * gi.probes.y + wrapped.y) * gi.probes.x + wrapped.x;
        states[i] = gi_probe_states[slots[i]];
    }
    var distances: array<f32, 8>;
    var wraps: array<f32, 8>;
    var moments: array<vec2<f32>, 8>;
    var lights: array<vec4<f32>, 8>;
    var seconds: array<vec3<f32>, 8>;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = i ^ nearest_corner;
        let step = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let to_probe = gi_probe_position(c, base_k + step) + states[i].xyz - p;
        distances[i] = max(length(to_probe), 1e-4);
        let direction = to_probe / distances[i];
        wraps[i] = (dot(direction, n) + 1.0) * 0.5;
        let vis_oct = gi_oct_encode(-direction) * 0.5 + 0.5;
        let vis_uv = (gi_vis_tile_origin(slots[i]) + vec2<f32>(1.0) + vis_oct * GI_VIS_INTERIOR) * inv_visibility_size;
        moments[i] = textureSampleLevel(t_gi_visibility, s_environment, vis_uv, 0.0).xy;
        let tile = gi_tile_origin(slots[i]);
        lights[i] = textureSampleLevel(t_gi_irradiance, s_environment, (tile + normal_texel) * inv_irradiance_size, 0.0);
        seconds[i] = textureSampleLevel(t_gi_irradiance, s_environment, (tile + second_texel) * inv_irradiance_size, 0.0).rgb;
    }
    var sum = vec4<f32>(0.0);
    var second = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = i ^ nearest_corner;
        let step = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let k = base_k + step;
        if any(k < low) || any(k > high) || states[i].w < 0.5 {
            continue;
        }
        let tri = mix(vec3<f32>(1.0) - alpha, alpha, vec3<f32>(step));
        let near = tri.x * tri.y * tri.z;
        var weight = wraps[i] * wraps[i] + 0.02;
        if gi_crushed_weight(weight) * near < total * GI_WEIGHT_SHARE {
            continue;
        }
        let variance = abs(moments[i].y - moments[i].x * moments[i].x);
        let slack = gi_visibility_slack(c, variance);
        if distances[i] > moments[i].x + slack {
            let difference = distances[i] - moments[i].x - slack;
            let chebyshev = variance / max(variance + difference * difference, 1e-6);
            let seen = chebyshev * chebyshev * chebyshev;
            let behind_by = clamp(moments[i].x / distances[i], 0.0, 1.0);
            let near_miss = behind_by * behind_by;
            weight *= max(seen, 0.02 * near_miss * near_miss);
        }
        weight = gi_crushed_weight(max(weight, 1e-6)) * near;
        if weight < total * GI_WEIGHT_SHARE {
            continue;
        }
        sum += lights[i] * weight;
        second += seconds[i] * weight;
        total += weight;
    }
    if total > 0.0 {
        result.light = sum / total;
        result.second = second / total;
        result.valid = true;
    }
    return result;
}

fn gi_light_two_sided(world_pos: vec3<f32>, n: vec3<f32>) -> GiLight {
    var result = GiLight(vec4<f32>(0.0), vec3<f32>(0.0), 0.0, -1.0, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0));
    if !world_has(OFF_DYNAMIC_GI) || !gi_on() || camera.effects.y > 0.5 {
        return result;
    }
    var remaining = 1.0;
    for (var c = 0u; c < gi_cascade_count(); c += 1u) {
        let reach = gi_cascade_weight(c, world_pos);
        if reach <= 0.0 {
            continue;
        }
        let sampled = gi_cascade_light_two_sided(c, world_pos, n);
        if !sampled.valid {
            continue;
        }
        let weight = reach * remaining;
        result.light += sampled.light * weight;
        result.second += sampled.second * weight;
        remaining -= weight;
        if remaining <= 0.001 {
            break;
        }
    }
    let weight = 1.0 - remaining;
    if weight > 0.0 {
        result.light /= weight;
        result.second /= weight;
        result.weight = weight;
    }
    return result;
}

fn gi_light(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    to_eye: vec3<f32>,
    second_direction: vec3<f32>,
) -> GiLight {
    var result = GiLight(vec4<f32>(0.0), vec3<f32>(0.0), 0.0, -1.0, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0));
    if !world_has(OFF_DYNAMIC_GI) || !gi_on() || camera.effects.y > 0.5 {
        return result;
    }
    var remaining = 1.0;
    for (var c = 0u; c < gi_cascade_count(); c += 1u) {
        let reach = gi_cascade_weight(c, world_pos);
        if reach <= 0.0 {
            continue;
        }
        let sampled = gi_cascade_light(c, world_pos, n, to_eye, second_direction);
        if !sampled.valid {
            continue;
        }
        if world_has(OFF_DEBUG_VIEWS) && result.cascade < 0.0 {
            result.cascade = f32(c);
            result.valid = sampled.used;
            result.nearest = sampled.nearest;
            result.diag = sampled.diag;
            result.dominant_light = sampled.dominant_light;
            result.dominant = sampled.dominant;
            result.sky_from = sampled.sky_from;
        }
        let weight = reach * remaining;
        result.light += sampled.light * weight;
        result.second += sampled.second * weight;
        remaining -= weight;
        if remaining <= 0.001 {
            break;
        }
    }
    let weight = 1.0 - remaining;
    if weight > 0.0 {
        result.light /= weight;
        result.second /= weight;
        result.weight = weight;
    }
    return result;
}

fn gi_light_diffuse(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    to_eye: vec3<f32>,
) -> GiLight {
    var result = GiLight(vec4<f32>(0.0), vec3<f32>(0.0), 0.0, -1.0, 0.0, vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0));
    if !world_has(OFF_DYNAMIC_GI) || !gi_on() || camera.effects.y > 0.5 {
        return result;
    }
    var remaining = 1.0;
    for (var c = 0u; c < gi_cascade_count(); c += 1u) {
        let reach = gi_cascade_weight(c, world_pos);
        if reach <= 0.0 {
            continue;
        }
        let sampled = gi_cascade_light_diffuse(c, world_pos, n, to_eye);
        if !sampled.valid {
            continue;
        }
        let weight = reach * remaining;
        result.light += sampled.light * weight;
        remaining -= weight;
        if remaining <= 0.001 {
            break;
        }
    }
    let weight = 1.0 - remaining;
    if weight > 0.0 {
        result.light /= weight;
        result.weight = weight;
    }
    return result;
}

fn gi_rain_top(c: u32, column: vec2<i32>) -> f32 {
    let n = i32(gi_res());
    let clamped = vec2<u32>(clamp(column, vec2<i32>(0), vec2<i32>(n - 1)));
    return gi_probe_states[gi_rain_column(c, clamped)].x;
}

fn gi_rain_open(p: vec3<f32>) -> vec2<f32> {
    if !world_has(OFF_DYNAMIC_GI) || !gi_on() || camera.effects.y > 0.5 {
        return vec2<f32>(0.0);
    }
    let n = f32(gi_res());
    var first = 99u;
    for (var c = 0u; c < gi_cascade_count(); c += 1u) {
        let local = gi_local(c, p);
        if all(local.xz >= vec2<f32>(1.0)) && all(local.xz <= vec2<f32>(n - 1.0)) {
            first = c;
            break;
        }
    }
    if first == 99u {
        return vec2<f32>(0.0);
    }
    let voxel = gi_voxel_size(first);
    let g = gi_local(first, p).xz - vec2<f32>(0.5);
    let base = vec2<i32>(floor(g));
    let f = g - floor(g);
    var open = 0.0;
    for (var corner = 0u; corner < 4u; corner += 1u) {
        let offset = vec2<i32>(i32(corner & 1u), i32(corner >> 1u));
        var top = gi_rain_top(first, base + offset);
        var ceiling = gi.cascades[first].origin.y + n * voxel;
        let world = gi.cascades[first].origin.xz + (vec2<f32>(base + offset) + vec2<f32>(0.5)) * voxel;
        for (var c = first + 1u; c < gi_cascade_count(); c += 1u) {
            let column = vec2<i32>(floor((world - gi.cascades[c].origin.xz) / gi_voxel_size(c)));
            let coarse = gi_rain_top(c, column);
            if coarse > ceiling {
                top = max(top, coarse);
            }
            ceiling = gi.cascades[c].origin.y + n * gi_voxel_size(c);
        }
        let lit = smoothstep(-1.5 * voxel, -0.75 * voxel, p.y - top);
        let w = mix(1.0 - f.x, f.x, f32(offset.x)) * mix(1.0 - f.y, f.y, f32(offset.y));
        open += lit * w;
    }
    return vec2<f32>(open, 1.0);
}

fn gi_debug_probes(c: u32, eye: vec3<f32>, surface: vec3<f32>, sky: bool) -> vec4<f32> {
    if !gi_on() || c >= gi_cascade_count() {
        return vec4<f32>(0.0);
    }
    let spacing = gi_probe_spacing(c);
    let radius = 0.1 * spacing;
    let to_surface = surface - eye;
    let length_to_surface = length(to_surface);
    let direction = to_surface / max(length_to_surface, 1e-4);
    let low = gi.cascades[c].probe_base.xyz;
    let high = low + vec3<i32>(gi.probes.xyz) - vec3<i32>(1);
    let irradiance_size = vec2<f32>(textureDimensions(t_gi_irradiance));
    var best = length_to_surface;
    var color = vec4<f32>(0.0);
    let steps = min(u32(length_to_surface / (spacing * 0.5)) + 1u, 256u);
    for (var step = 0u; step < steps; step += 1u) {
        let p = eye + direction * (f32(step) * spacing * 0.5);
        let around = vec3<i32>(floor(p / spacing - vec3<f32>(0.5)));
        for (var corner = 0u; corner < 8u; corner += 1u) {
            let k = around + vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
            if any(k < low) || any(k > high) {
                continue;
            }
            let slot = gi_probe_slot(c, k);
            let state = gi_probe_states[slot];
            let centre = gi_probe_position(c, k) + state.xyz;
            let offset = eye - centre;
            let b = dot(offset, direction);
            let q = dot(offset, offset) - radius * radius;
            let h = b * b - q;
            if h < 0.0 {
                continue;
            }
            let t = -b - sqrt(h);
            if t <= 0.0 || t >= best {
                continue;
            }
            best = t;
            let normal = normalize(eye + direction * t - centre);
            if state.w < 0.5 {
                color = vec4<f32>(1.0, 0.0, 1.0, 1.0);
            } else {
                let held = textureSampleLevel(
                    t_gi_irradiance,
                    s_environment,
                    gi_atlas_uv(slot, normal, irradiance_size),
                    0.0,
                );
                color = vec4<f32>(select(held.rgb, vec3<f32>(held.a), sky), 1.0);
            }
        }
    }
    return color;
}
